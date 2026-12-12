//! Reuse the Runtime slot resolver, conditions, tag-out gate and operation log.
//! A browser never supplies a Hub tag, the user, terminal or the write key.
use super::*;
use scada_server::{BrowserCommand, BrowserOperator, ServerCore};

struct BrowserEnv(Arc<BrowserOperator>);
impl OperationEnv for BrowserEnv {
    fn now_ms(&self) -> i64 {
        now_ms()
    }
    fn is_runtime(&self) -> bool {
        true
    }
    fn browser(&self) -> Option<&BrowserOperator> {
        Some(&self.0)
    }
}

pub(crate) fn install_browser_operations(
    core: &ServerCore,
    startup: &StartupProject,
    operations: &OperationState,
    auth: &AuthState,
    native: &NativeHost,
) {
    let (Some(applied), Ok(log), Some(auth)) =
        (startup.applied(), operations.log(), auth.auth_host())
    else {
        return;
    };
    let project = Arc::new(applied.project.clone());
    let revision = native.read_revision.clone();
    let digest = applied.digest.to_owned();
    core.install_browser_operations(digest.clone(), move |operator, command, input| {
        let project = project.clone();
        let digest = digest.clone();
        let log = log.clone();
        let auth = Some(auth.clone());
        let revision = revision.clone();
        async move {
            let operator = Arc::new(operator);
            let env = Arc::new(BrowserEnv(operator.clone()));
            let hub = HubAccess {
                reader: Arc::new(operator.reader()),
                subscribed_revision: revision.get(),
                min_interval: None,
                relay: Some(operator),
                timeout: if matches!(command, BrowserCommand::View) {
                    VIEW_TIMEOUT
                } else {
                    WRITE_TIMEOUT
                },
            };
            let project = Some(operation_write::AppliedProject {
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
                    serde_json::to_value(
                        operation_write::operation_view(&ctx, &request).await.ok()?,
                    )
                    .ok()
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
                    serde_json::to_value(operation_write::operation_write(&ctx, &request).await)
                        .ok()
                }
                BrowserCommand::History => {
                    let query = OperationHistoryRequest {
                        limit: Some(30),
                        ..Default::default()
                    };
                    let history =
                        operation_write::operation_history(Some(&log), Some(project?.id), &query)
                            .await
                            .ok()?;
                    serde_json::to_value(history).ok()
                }
            }
        }
    });
}
