//! Supplied once by the embedded Runtime, never by an Editor or remote caller.
use crate::ServerCore;
use axum::body::Bytes;
use serde_json::Value;

pub(crate) struct BrowserView {
    pub project: Bytes,
    pub js: Bytes,
    pub css: Bytes,
    pub read: Box<dyn Fn() -> Option<Value> + Send + Sync>,
}

impl std::fmt::Debug for BrowserView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("BrowserView(..)")
    }
}

impl ServerCore {
    /// Install only the validated startup project and the standalone operator bundle.
    /// The read callback returns one complete display frame with no command capability.
    pub fn install_browser_view(
        &self,
        project: Vec<u8>,
        js: Vec<u8>,
        css: Vec<u8>,
        read: impl Fn() -> Option<Value> + Send + Sync + 'static,
    ) -> bool {
        self.shared
            .browser_view
            .set(BrowserView {
                project: project.into(),
                js: js.into(),
                css: css.into(),
                read: Box::new(read),
            })
            .is_ok()
    }
}
