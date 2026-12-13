//! Reuse the Runtime slot resolver, conditions, tag-out gate and operation log.
//! A browser never supplies a Hub tag, the user, terminal or the write key.
use super::*;
use scada_server::{BrowserCommand, BrowserOperator, ServerCore};

struct BrowserEnv(Arc<BrowserOperator>);
impl OperationEnv for BrowserEnv {
    fn now_ms(&self) -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_millis() as i64)
            .unwrap_or_default()
    }
    fn is_runtime(&self) -> bool {
        true
    }
    fn browser(&self) -> Option<&BrowserOperator> {
        Some(&self.0)
    }
}

/// Install once, with the immutable Runtime startup project and its operation log.
pub fn install_browser_operations(
    core: &ServerCore,
    project: scada_model::Project,
    digest: String,
    log: &Arc<OperationLog>,
    auth: Arc<AuthHost>,
    revision: impl Fn() -> Option<u64> + Send + Sync + 'static,
) -> bool {
    // OperationState must be able to close SQLite while the server still exists.
    // Only an in-flight operation may keep the log alive.
    let log = Arc::downgrade(log);
    let project = Arc::new(project);
    let revision = Arc::new(revision);
    core.install_browser_operations(digest.clone(), move |operator, command, input| {
        let project = project.clone();
        let digest = digest.clone();
        let log = log.clone();
        let auth = Some(auth.clone());
        let revision = revision.clone();
        async move {
            let log = log.upgrade()?;
            let operator = Arc::new(operator);
            let env = Arc::new(BrowserEnv(operator.clone()));
            let hub = HubAccess {
                reader: Arc::new(operator.reader()),
                subscribed_revision: revision(),
                min_interval: None,
                relay: Some(operator),
                timeout: if matches!(command, BrowserCommand::View) {
                    Duration::from_secs(3)
                } else {
                    WRITE_TIMEOUT
                },
            };
            let project = Some(super::AppliedProject {
                id: project.id(),
                project: &project,
                digest: &digest,
            });
            match command {
                BrowserCommand::View => {
                    let request = serde_json::from_value(input).ok()?;
                    let ctx = ViewContext {
                        env,
                        auth,
                        log: Some(log),
                        project,
                        hub,
                    };
                    serde_json::to_value(super::operation_view(&ctx, &request).await.ok()?).ok()
                }
                BrowserCommand::Write => {
                    let request = serde_json::from_value(input).ok()?;
                    let ctx = OperationWrite {
                        env,
                        auth,
                        log,
                        project,
                        hub,
                    };
                    serde_json::to_value(super::operation_write(&ctx, &request).await).ok()
                }
                BrowserCommand::History => {
                    let query = OperationHistoryRequest {
                        limit: Some(30),
                        ..Default::default()
                    };
                    let history = super::operation_history(Some(&log), Some(project?.id), &query)
                        .await
                        .ok()?;
                    serde_json::to_value(history).ok()
                }
            }
        }
    })
}
