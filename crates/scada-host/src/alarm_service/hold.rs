//! Holding the provisional Engine stopped for the alarm server (#480
//! P6b-5a, design `docs/design/runtime/alarm-server-connection.md` §7).
//!
//! While held, no start happens (a resume, an apply, a Hub reconnect): the
//! snapshot's `status` is the hold's reason. The terminal host decides when
//! to hold and release (the alarm server's definitions `GET` and the
//! server's alarm source); this only keeps one Engine from running beside
//! the alarm server.
use super::*;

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
        result
    }

    /// Holds the Engine (as [`Self::hold`]) and then, under the same lock,
    /// counts the unacked occurrences its store keeps for the monitored
    /// Project: the switch to the alarm server is refused while any is left
    /// (design §7 ②). Counted only after the stop, so an occurrence raised
    /// while stopping is counted too. Counted only when the Engine was
    /// running until this hold (`None` otherwise): a held or never-started
    /// Engine cannot acknowledge, and the alarm server already judges then
    /// (#551, owner's decision).
    pub async fn hold_and_count_unacked(
        &self,
        reason: &str,
    ) -> Result<Option<usize>, AlarmServiceError> {
        let mut active = self.active.lock().await;
        let was_running = active.runtime.is_some();
        let held = self.hold_locked(&mut active, reason).await;
        let counted = match held {
            Ok(()) if was_running => self.unacked_locked().await.map(Some),
            Ok(()) => Ok(None),
            Err(error) => Err(error),
        };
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
        // Never started: nothing is counted.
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
        // Already held (it cannot acknowledge): not counted again (#551).
        assert_eq!(
            service.hold_and_count_unacked("alarmServer").await.unwrap(),
            None
        );
        let held = service.snapshot().await.unwrap();
        assert_eq!(held.status, "alarmServer");
        assert!(held.engine.is_none());
        assert_eq!(service.held().as_deref(), Some("alarmServer"));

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
}
