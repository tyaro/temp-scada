//! The listeners of host 1: the embedded core's router on loopback
//! (S9b-3b, design §3-5, plain HTTP for this computer) and on the LAN
//! (S9b-4a, design §5.1, HTTPS and WSS only, with the server's self-signed
//! certificate).

use std::future::Future;
use std::io;
use std::net::{Ipv4Addr, SocketAddr};
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use tokio_rustls::server::TlsStream;
use tokio_rustls::TlsAcceptor;

use crate::core::{ServerCore, Shared};
use crate::error::{ErrorCode, ServerError};
use crate::http;

/// The loopback port host 1 listens on unless told otherwise.
pub const DEFAULT_LOOPBACK_PORT: u16 = 8731;
/// The longest a LAN client may take over its TLS handshake. Handshakes run
/// side by side, so a slow one holds only itself.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
/// Handshaken connections waiting for the router.
const ACCEPT_QUEUE: usize = 16;

/// The running loopback listener. Dropping it stops accepting; open
/// subscriptions end when the core stops.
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
        let listener = bind_tcp(addr).await?;
        let bound = local_addr(&listener)?;
        let url = format!("http://{bound}");
        let router = http::router(core);
        let task = tokio::spawn(async move {
            let _ = axum::serve(listener, router).await;
        });
        core.shared().add_listen(&url);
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

/// The running LAN listener: the same router as loopback, behind TLS with
/// the profile's certificate. Dropping it stops accepting and cuts its open
/// connections (subscriptions included); so does replacing the certificate
/// ([`ServerCore::regenerate_lan_certificate`]), so no terminal stays on the
/// old one.
#[derive(Debug)]
pub struct LanListener {
    url: String,
    shared: Arc<Shared>,
    accept: JoinHandle<()>,
    serve: JoinHandle<()>,
    // Dropped with the listener: its connections see the channel close.
    _closing: watch::Sender<()>,
}

impl LanListener {
    /// Binds the LAN address and port of the core's setting
    /// ([`ServerCore::lan_listen`]) and serves the router over TLS there.
    /// Refused with `invalid_setting` while the setting is off; a port that
    /// cannot be bound is `listen_failed`. Records the `https://` URL in the
    /// core's status until dropped.
    pub async fn bind(core: &ServerCore) -> Result<Self, ServerError> {
        let shared = core.shared();
        let setting = shared.lan_listen()?;
        if !setting.enabled {
            return Err(ServerError::new(
                ErrorCode::InvalidSetting,
                "the LAN listener is not enabled",
            ));
        }
        // The certificate is made (or found unusable) before the port is
        // taken.
        shared.lan_tls_config()?;
        let listener = bind_tcp(SocketAddr::new(setting.address, setting.port)).await?;
        let bound = local_addr(&listener)?;
        let url = format!("https://{bound}");

        let (closing, closed) = watch::channel(());
        let (sender, receiver) = mpsc::channel(ACCEPT_QUEUE);
        let accept = tokio::spawn(accept_tls(listener, Arc::clone(&shared), closed, sender));
        let router = http::router(core);
        let incoming = TlsIncoming {
            receiver,
            local: bound,
        };
        let serve = tokio::spawn(async move {
            let _ = axum::serve(incoming, router).await;
        });
        shared.add_listen(&url);
        Ok(Self {
            url,
            shared,
            accept,
            serve,
            _closing: closing,
        })
    }

    /// The `https://` URL (address and port as bound).
    pub fn url(&self) -> &str {
        &self.url
    }
}

impl Drop for LanListener {
    fn drop(&mut self) {
        self.accept.abort();
        self.serve.abort();
        self.shared.remove_listen(&self.url);
    }
}

async fn bind_tcp(addr: SocketAddr) -> Result<TcpListener, ServerError> {
    TcpListener::bind(addr).await.map_err(|e| {
        ServerError::new(
            ErrorCode::ListenFailed,
            format!("cannot listen on {addr}: {e}"),
        )
    })
}

fn local_addr(listener: &TcpListener) -> Result<SocketAddr, ServerError> {
    listener
        .local_addr()
        .map_err(|e| ServerError::new(ErrorCode::ListenFailed, format!("cannot listen: {e}")))
}

type Handshaken = (CutStream<TlsStream<TcpStream>>, SocketAddr);

/// Accepts TCP connections and runs each TLS handshake in its own task, with
/// the certificate current at that moment; finished ones go to the router.
async fn accept_tls(
    listener: TcpListener,
    shared: Arc<Shared>,
    closed: watch::Receiver<()>,
    sender: mpsc::Sender<Handshaken>,
) {
    loop {
        let (stream, peer) = match listener.accept().await {
            Ok(accepted) => accepted,
            Err(_) => {
                // Out of descriptors and the like: wait instead of spinning.
                tokio::time::sleep(Duration::from_millis(50)).await;
                continue;
            }
        };
        let Ok(config) = shared.lan_tls_config() else {
            // The core stopped or the certificate became unusable.
            continue;
        };
        // Taken before the handshake: a certificate replaced during it cuts
        // this connection too.
        let mut certificates = shared.certificate_changes();
        certificates.borrow_and_update();
        let closed = closed.clone();
        let sender = sender.clone();
        tokio::spawn(async move {
            let _ = stream.set_nodelay(true);
            let handshake = TlsAcceptor::from(config).accept(stream);
            let Ok(Ok(tls)) = tokio::time::timeout(HANDSHAKE_TIMEOUT, handshake).await else {
                return;
            };
            let stream = CutStream::new(tls, closed, certificates);
            let _ = sender.send((stream, peer)).await;
        });
    }
}

/// The handshaken connections, as axum's listener.
struct TlsIncoming {
    receiver: mpsc::Receiver<Handshaken>,
    local: SocketAddr,
}

impl axum::serve::Listener for TlsIncoming {
    type Io = CutStream<TlsStream<TcpStream>>;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        match self.receiver.recv().await {
            Some(accepted) => accepted,
            // The accepting task ended: nothing more will come.
            None => std::future::pending().await,
        }
    }

    fn local_addr(&self) -> io::Result<SocketAddr> {
        Ok(self.local)
    }
}

/// A connection that fails its reads and writes once the listener is
/// dropped or the certificate is replaced. A WebSocket upgraded from it
/// lives outside the router's connection task, so cutting the stream itself
/// is what ends it.
struct CutStream<S> {
    inner: S,
    cut: Pin<Box<dyn Future<Output = ()> + Send>>,
    is_cut: bool,
}

impl<S> CutStream<S> {
    fn new(
        inner: S,
        mut closed: watch::Receiver<()>,
        mut certificates: watch::Receiver<u64>,
    ) -> Self {
        let cut = Box::pin(async move {
            tokio::select! {
                _ = closed.changed() => {}
                _ = certificates.changed() => {}
            }
        });
        Self {
            inner,
            cut,
            is_cut: false,
        }
    }

    /// Polls the cut, registering the task to be woken by it.
    fn poll_cut(&mut self, cx: &mut Context<'_>) -> bool {
        if !self.is_cut && self.cut.as_mut().poll(cx).is_ready() {
            self.is_cut = true;
        }
        self.is_cut
    }
}

fn cut_error() -> io::Error {
    io::Error::new(
        io::ErrorKind::ConnectionAborted,
        "the LAN listener stopped or its certificate was replaced",
    )
}

impl<S: AsyncRead + Unpin> AsyncRead for CutStream<S> {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        if this.poll_cut(cx) {
            return Poll::Ready(Err(cut_error()));
        }
        Pin::new(&mut this.inner).poll_read(cx, buf)
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for CutStream<S> {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        if this.poll_cut(cx) {
            return Poll::Ready(Err(cut_error()));
        }
        Pin::new(&mut this.inner).poll_write(cx, buf)
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        if this.poll_cut(cx) {
            return Poll::Ready(Err(cut_error()));
        }
        Pin::new(&mut this.inner).poll_flush(cx)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().inner).poll_shutdown(cx)
    }
}
