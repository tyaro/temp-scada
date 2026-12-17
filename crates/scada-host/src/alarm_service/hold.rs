//! Holding the provisional Engine stopped for the alarm server (#480
//! P6b-5a, design `docs/design/runtime/alarm-server-connection.md` §7).
//!
//! While held, no start happens (a resume, an apply, a Hub reconnect): the
//! snapshot's `status` is the hold's reason. The terminal host decides when
//! to hold and release (the alarm server's definitions `GET` and the
//! server's alarm source); this only keeps one Engine from running beside
//! the alarm server.
use super::*;

/// The hold's reason when the alarm server was confirmed judging the Hub
/// (its definitions `GET` answered a version applied): the handover is
/// confirmed, so the Engine's old unacked no longer block the switch.
pub const HELD_ALARM_SERVER_JUDGING: &str = "alarmServerJudging";

impl AlarmService {
    /// Why the Engine is held, if it is.
    pub fn held(&self) -> Option<String> {
        self.held
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    fn set_held(&self, reason: Option<&str>) {
        *self
            .held
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = reason.map(str::to_owned);
    }

    /// Holds the Engine stopped with `reason` as its status, stopping a
    /// running one. Held even when the stop fails (its error is returned).
    pub async fn hold(&self, reason: &str) -> Result<(), AlarmServiceError> {
        let mut active = self.active.lock().await;
        let result = self.hold_locked(&mut active, reason).await;
        let _ = self.lagged.send(());
        result
    }

    async fn hold_locked(
        &self,
        active: &mut Active,
        reason: &str,
    ) -> Result<(), AlarmServiceError> {
        self.set_held(Some(reason));
        let result = if active.runtime.is_some() {
            Self::stop_locked(active).await
        } else {
            Ok(())
        };
        active.reason = reason.into();
        if reason == HELD_ALARM_SERVER_JUDGING {
            active.unhanded = false;
        }
        result
    }

    /// Holds the Engine (as [`Self::hold`]) and then, under the same lock,
    /// counts the unacked occurrences its store keeps for the monitored
    /// Project: the switch to the alarm server is refused while any is left
    /// (design §7 ②). Counted only after the stop, so an occurrence raised
    /// while stopping is counted too. Counted when the Engine ran since the
    /// last confirmed handover: running until this hold, or held since for
    /// an unconfirmed reason (unreachable alarm server and the like), whose
    /// unacked would otherwise be lost. `None` when it never ran or was
    /// held as [`HELD_ALARM_SERVER_JUDGING`] since: the alarm server already
    /// judges then (#551, owner's decision). A count of 0 confirms the
    /// handover.
    pub async fn hold_and_count_unacked(
        &self,
        reason: &str,
    ) -> Result<Option<usize>, AlarmServiceError> {
        let mut active = self.active.lock().await;
        let ran = active.runtime.is_some() || active.unhanded;
        let held = self.hold_locked(&mut active, reason).await;
        let counted = match held {
            Ok(()) if ran => self.unacked_locked().await.map(Some),
            Ok(()) => Ok(None),
            Err(error) => Err(error),
        };
        if let Ok(Some(0)) = counted {
            active.unhanded = false;
        }
        let _ = self.lagged.send(());
        counted
    }

    async fn unacked_locked(&self) -> Result<usize, AlarmServiceError> {
        let Some(monitored) = self.terminal.monitored()? else {
            return Ok(0);
        };
        let db = AlarmDb::open(self.terminal.clone(), &monitored.project_id).await?;
        let rows = db.last_states().await;
        db.close().await;
        Ok(all_unacked(&rows?)?.len())
    }

    /// The running Engine cannot write its history: an apply is refused
    /// before any stop (design §5.3), so a hold for the apply must not stop
    /// it either (#551).
    pub async fn history_unwritable(&self) -> bool {
        Self::history_unwritable_locked(&*self.active.lock().await)
    }

    pub(super) fn history_unwritable_locked(active: &Active) -> bool {
        active.runtime.as_ref().is_some_and(|runtime| {
            matches!(*runtime.status().borrow(), AlarmRuntimeStatus::Running)
                && runtime.history().borrow().is_some()
        })
    }

    /// Ends the hold. Nothing starts here: the caller resumes the Engine
    /// with the Hub's context (as at start-up).
    pub fn release(&self) {
        self.set_held(None);
    }

    /// The Project the Engine monitors (whose store keeps its occurrences).
    pub fn monitored_project_id(&self) -> Result<Option<String>, AlarmServiceError> {
        Ok(self
            .terminal
            .monitored()?
            .map(|monitored| monitored.project_id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recording_runtime::setup_tests::Hub;
    use serde_json::{json, Value};

    fn project(id: &str) -> Value {
        let mut value: Value = serde_json::from_str(include_str!(
            "../../../../examples/read-presentation.project.json"
        ))
        .unwrap();
        value["manifest"]["projectId"] = json!(id);
        value["alarms"] = json!({"definitions": [{
            "id":"0199f6a1-0000-7000-8000-000000000001", "name":"A", "enabled":true,
            "source":{"kind":"bit","tag":"PLANT.FLAG","activeWhen":true},
            "severity":"high", "message":"running", "ackMode":"manual"
        }]});
        value
    }

    async fn running(service: &AlarmService) {
        for _ in 0..200 {
            if service
                .snapshot()
                .await
                .unwrap()
                .engine
                .is_some_and(|engine| engine.conditions.values().any(|state| !state.acked))
            {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        panic!("the Engine did not raise its occurrence");
    }

    #[tokio::test]
    async fn a_held_engine_counts_its_unacked_after_the_stop_and_never_starts_until_released() {
        let hub = Hub::new(&[("PLANT.FLAG", "bit")]).await;
        let dir = std::env::temp_dir().join(format!("alarm-hold-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.json");
        let id = uuid::Uuid::now_v7().to_string();
        std::fs::write(&path, serde_json::to_vec(&project(&id)).unwrap()).unwrap();
        let service = AlarmService::open(&dir).await.unwrap();
        // Just opened (what ran before is not known): counted once; no
        // Project is monitored, so 0, and then nothing is owed.
        assert_eq!(
            service.hold_and_count_unacked("alarmServer").await.unwrap(),
            Some(0)
        );
        assert_eq!(
            service.hold_and_count_unacked("alarmServer").await.unwrap(),
            None
        );
        service.release();
        assert!(matches!(
            service
                .apply(
                    &path,
                    &hub.url,
                    hub.clients(),
                    "未ログイン",
                    &[],
                    ApplyMode::Saved
                )
                .await
                .unwrap(),
            ApplyResult::Applied { .. }
        ));
        running(&service).await;
        assert_eq!(service.monitored_project_id().unwrap(), Some(id.clone()));

        // Stopped first, then counted: the raised occurrence is unacked.
        assert_eq!(
            service.hold_and_count_unacked("alarmServer").await.unwrap(),
            Some(1)
        );
        // Held for a reason other than the alarm server judging: still
        // counted, so its unacked are not lost (#551).
        assert_eq!(
            service.hold_and_count_unacked("alarmServer").await.unwrap(),
            Some(1)
        );
        let held = service.snapshot().await.unwrap();
        assert_eq!(held.status, "alarmServer");
        assert!(held.engine.is_none());
        assert_eq!(service.held().as_deref(), Some("alarmServer"));

        // An apply while held stores the new definitions and the snapshot
        // shows them, though nothing starts (#551).
        let before = service.snapshot().await.unwrap().applied.unwrap();
        let mut changed = project(&id);
        changed["alarms"]["definitions"][0]["message"] = json!("changed");
        std::fs::write(&path, serde_json::to_vec(&changed).unwrap()).unwrap();
        service
            .apply(
                &path,
                &hub.url,
                hub.clients(),
                "未ログイン",
                &[],
                ApplyMode::Saved,
            )
            .await
            .unwrap();
        let after = service.snapshot().await.unwrap();
        assert!(after.engine.is_none());
        assert_ne!(after.applied.unwrap().applied_at_ms, before.applied_at_ms);

        // Nothing starts while held: a resume keeps the hold's status.
        let resumed = service
            .resume(Some(&hub.url), Some(hub.clients()))
            .await
            .unwrap();
        assert_eq!(resumed.status, "alarmServer");
        assert!(resumed.engine.is_none());
        service.hold("alarmServerJudging").await.unwrap();
        assert_eq!(
            service.snapshot().await.unwrap().status,
            "alarmServerJudging"
        );

        // Released, the next resume starts it once; another resume keeps it.
        service.release();
        let started = service
            .resume(Some(&hub.url), Some(hub.clients()))
            .await
            .unwrap();
        assert_eq!(started.status, "running");
        let session = started.engine.as_ref().unwrap().session.clone();
        let again = service
            .resume(Some(&hub.url), Some(hub.clients()))
            .await
            .unwrap();
        assert_eq!(again.engine.unwrap().session, session);
        service.stop().await.unwrap();
        drop(service);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The way out of a pending switch when the terminal still monitors
    /// another Project (the gate compares it with the one applied at the
    /// alarm server).
    #[tokio::test]
    async fn a_confirmed_apply_switches_the_monitored_project_while_held_without_starting() {
        let hub = Hub::new(&[("PLANT.FLAG", "bit")]).await;
        let dir = std::env::temp_dir().join(format!("alarm-hold-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let service = AlarmService::open(&dir).await.unwrap();
        service.hold("alarmServer").await.unwrap();
        let [old, new] = ["old", "new"].map(|name| {
            let id = uuid::Uuid::now_v7().to_string();
            let path = dir.join(format!("{name}.json"));
            std::fs::write(&path, serde_json::to_vec(&project(&id)).unwrap()).unwrap();
            (id, path)
        });
        let apply = |path: std::path::PathBuf, confirmed: Option<String>| {
            let (service, hub) = (&service, &hub);
            async move {
                service
                    .apply(
                        &path,
                        &hub.url,
                        hub.clients(),
                        "未ログイン",
                        &[],
                        ApplyMode::Explicit {
                            confirmed_switch_from: confirmed.as_deref(),
                        },
                    )
                    .await
                    .unwrap()
            }
        };
        apply(old.1, None).await;
        assert_eq!(service.monitored_project_id().unwrap(), Some(old.0.clone()));
        assert!(matches!(
            apply(new.1.clone(), None).await,
            ApplyResult::SwitchConfirmationRequired { monitored_project_id } if monitored_project_id == old.0
        ));
        assert!(matches!(
            apply(new.1, Some(old.0)).await,
            ApplyResult::Applied { .. }
        ));
        assert_eq!(service.monitored_project_id().unwrap(), Some(new.0));
        let held = service.snapshot().await.unwrap();
        assert_eq!(held.status, "alarmServer");
        assert!(held.engine.is_none());
        drop(service);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn an_engine_held_unconfirmed_keeps_its_unacked_counted_until_the_alarm_server_judges() {
        let hub = Hub::new(&[("PLANT.FLAG", "bit")]).await;
        let dir = std::env::temp_dir().join(format!("alarm-hold-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.json");
        let id = uuid::Uuid::now_v7().to_string();
        std::fs::write(&path, serde_json::to_vec(&project(&id)).unwrap()).unwrap();
        let service = AlarmService::open(&dir).await.unwrap();
        assert!(matches!(
            service
                .apply(
                    &path,
                    &hub.url,
                    hub.clients(),
                    "未ログイン",
                    &[],
                    ApplyMode::Saved
                )
                .await
                .unwrap(),
            ApplyResult::Applied { .. }
        ));
        running(&service).await;

        // Ran, then held unconfirmed (the alarm server unreachable): the
        // switch still counts what it judged.
        service.hold("pendingUnverified").await.unwrap();
        assert!(service.snapshot().await.unwrap().engine.is_none());
        assert_eq!(
            service
                .hold_and_count_unacked("switchPending")
                .await
                .unwrap(),
            Some(1)
        );

        // Restarted while held unconfirmed: still counted (#551).
        service.stop().await.unwrap();
        drop(service);
        let service = AlarmService::open(&dir).await.unwrap();
        service.hold("pendingUnverified").await.unwrap();
        assert_eq!(
            service
                .hold_and_count_unacked("switchPending")
                .await
                .unwrap(),
            Some(1)
        );

        // Held as the alarm server judging: the handover is confirmed.
        service.hold(HELD_ALARM_SERVER_JUDGING).await.unwrap();
        assert_eq!(
            service
                .hold_and_count_unacked("switchPending")
                .await
                .unwrap(),
            None
        );
        service.stop().await.unwrap();
        drop(service);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
