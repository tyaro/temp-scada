//! Supplied once by the embedded Runtime, never by an Editor or remote caller.
use crate::ServerCore;
use axum::body::Bytes;
use serde_json::Value;

pub(crate) struct BrowserView {
    pub project: Bytes,
    pub js: Bytes,
    pub css: Bytes,
    pub operations: std::sync::OnceLock<Operations>,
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
                operations: Default::default(),
                read: Box::new(read),
            })
            .is_ok()
    }
}

use crate::{
    core::Shared, Caller, InProcessClient, ServerError, TerminalId, WriteRequest, WriteResult,
};
use std::{future::Future, pin::Pin, sync::Arc};

/// Only the embedded host can turn an equipment/slot selection into a write.
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BrowserCommand {
    View,
    Write,
    History,
}

pub(crate) struct Operations {
    pub digest: String,
    pub invoke: Box<
        dyn Fn(
                BrowserOperator,
                BrowserCommand,
                Value,
            ) -> Pin<Box<dyn Future<Output = Option<Value>> + Send>>
            + Send
            + Sync,
    >,
}
impl ServerCore {
    pub fn install_browser_operations<F, Fut>(&self, digest: String, invoke: F) -> bool
    where
        F: Fn(BrowserOperator, BrowserCommand, Value) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Option<Value>> + Send + 'static,
    {
        self.shared.browser_view.get().is_some_and(|view| {
            view.operations
                .set(Operations {
                    digest,
                    invoke: Box::new(move |op, cmd, v| Box::pin(invoke(op, cmd, v))),
                })
                .is_ok()
        })
    }
}

/// A request-scoped authority. Cannot be deserialized or provided by a WebView.
#[derive(Clone)]
pub struct BrowserOperator {
    pub(crate) shared: Arc<Shared>,
    pub(crate) id: TerminalId,
    pub(crate) user: String,
    pub(crate) terminal: String,
    pub(crate) current: Arc<dyn Fn() -> Result<(), ServerError> + Send + Sync>,
    pub(crate) account: Option<(Arc<dyn crate::ack_access::Account>, String, String)>,
}
impl BrowserOperator {
    pub fn record_name(&self) -> String {
        format!("{}（{}）", self.user, self.terminal)
    }
    pub fn current(&self) -> bool {
        (self.current)().is_ok()
    }
    pub fn reader(&self) -> InProcessClient {
        InProcessClient::new(self.shared.clone())
    }
    pub(crate) async fn authorize(&self) -> Result<(), ServerError> {
        use crate::alarm_server::session::permission_denied;
        (self.current)()?;
        if let Some((account, issuer, sub)) = &self.account {
            let identity = account.desktop().await?;
            identity.validate()?;
            if identity.issuer != *issuer
                || identity.sub != *sub
                || identity.username != self.user
                || !(identity.operate || matches!(identity.role.as_str(), "admin" | "editor"))
            {
                return Err(permission_denied());
            }
        }
        (self.current)()
    }
    pub async fn relay(&self, mut request: WriteRequest) -> Result<WriteResult, ServerError> {
        if request.user != self.record_name() {
            return Err(crate::alarm_server::session::permission_denied());
        }
        request.user = self.user.clone();
        crate::relay::authorized_write(
            self.shared.clone(),
            &Caller::Terminal(self.id),
            request,
            crate::relay::Authority::Browser(self.clone()),
        )
        .await
    }
}
