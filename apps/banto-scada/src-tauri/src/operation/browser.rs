//! Connect the browser to this Runtime's startup Project and live subscription.
use super::*;
use scada_server::ServerCore;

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
    let revision = native.read_revision.clone();
    operation_write::install_browser_operations(
        core,
        applied.project.clone(),
        applied.digest.to_owned(),
        &log,
        auth,
        move || revision.get(),
    );
}
