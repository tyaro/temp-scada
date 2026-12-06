//! The loopback listener of host 1 (S9b-3b, design §3-5): the embedded
//! core's router on `127.0.0.1` only. The LAN listener with TLS is S9b-4.

use std::net::{Ipv4Addr, SocketAddr};

use tokio::net::TcpListener;
use tokio::task::JoinHandle;

use crate::core::ServerCore;
use crate::error::{ErrorCode, ServerError};
use crate::http;

/// The loopback port host 1 listens on unless told otherwise.
pub const DEFAULT_LOOPBACK_PORT: u16 = 8731;

/// The running listener. Dropping it stops accepting; open subscriptions end
/// when the core stops.
#[derive(Debug)]
pub(crate) struct Listener {
    url: String,
    task: JoinHandle<()>,
}

impl Listener {
    /// Binds `127.0.0.1:port` (`0` picks a free port) and serves the router
    /// of `core` there. Records the URL in the core's status.
    pub(crate) async fn bind(core: &ServerCore, port: u16) -> Result<Self, ServerError> {
        let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
        let listener = TcpListener::bind(addr).await.map_err(|e| {
            ServerError::new(
                ErrorCode::ListenFailed,
                format!("cannot listen on {addr}: {e}"),
            )
        })?;
        let bound = listener.local_addr().map_err(|e| {
            ServerError::new(ErrorCode::ListenFailed, format!("cannot listen: {e}"))
        })?;
        let url = format!("http://{bound}");
        let router = http::router(core);
        let task = tokio::spawn(async move {
            let _ = axum::serve(listener, router).await;
        });
        core.set_listen(vec![url.clone()]);
        Ok(Self { url, task })
    }

    pub(crate) fn url(&self) -> &str {
        &self.url
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.task.abort();
    }
}
