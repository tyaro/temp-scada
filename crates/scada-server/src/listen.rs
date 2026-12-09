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
use tokio::sync::{mpsc, watch, Semaphore};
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
/// The most LAN connections between the accept and the router: in their TLS
/// handshake or waiting for the router's queue (#496 owner). A site has a
/// few dozen terminals at most and a handshake takes milliseconds, so all of
/// them reconnecting at once after a restart still proceed side by side;
/// a peer that opens connections and never finishes a handshake holds at
/// most this many tasks and sockets, each for at most [`HANDSHAKE_TIMEOUT`].
///
/// At the limit the listener stops accepting until a slot frees, rather
/// than closing new connections: they wait in the system's backlog, so a
/// terminal that connects while slow handshakes hold every slot is served
/// within [`HANDSHAKE_TIMEOUT`] instead of being refused and left to retry.
const HANDSHAKE_LIMIT: usize = 32;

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
    bound: SocketAddr,
    shared: Arc<Shared>,
    accept: JoinHandle<()>,
    serve: JoinHandle<()>,
    // Dropped with the listener: its connections and the handshakes in
    // progress see the channel close.
    _closing: watch::Sender<()>,
    #[cfg(test)]
    slots: Arc<Semaphore>,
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
        let slots = Arc::new(Semaphore::new(HANDSHAKE_LIMIT));
        let accept = tokio::spawn(accept_tls(
            listener,
            Arc::clone(&shared),
            closed,
            sender,
            Arc::clone(&slots),
        ));
        let router = http::lan_router(core);
        let incoming = TlsIncoming {
            receiver,
            local: bound,
        };
        let serve = tokio::spawn(async move {
            let _ = axum::serve(
                incoming,
                router.into_make_service_with_connect_info::<LanPeer>(),
            )
            .await;
        });
        shared.add_listen(&url);
        Ok(Self {
            url,
            bound,
            shared,
            accept,
            serve,
            _closing: closing,
            #[cfg(test)]
            slots,
        })
    }

    /// The `https://` URL (address and port as bound).
    /// Stops listening and waits until the tasks holding the socket have
    /// ended, so the address can be bound again at once (#497 Codex). A plain
    /// drop only aborts them; the socket may stay bound for a moment.
    pub async fn close(mut self) {
        self.accept.abort();
        self.serve.abort();
        let _ = (&mut self.accept).await;
        let _ = (&mut self.serve).await;
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    /// The address and port as bound.
    pub fn local_addr(&self) -> SocketAddr {
        self.bound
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
/// Each connection holds one of `slots` until the router takes it, and the
/// loop accepts only with a slot free ([`HANDSHAKE_LIMIT`]). Ends, with the
/// handshakes in progress, when the listener is dropped (`closed`).
async fn accept_tls(
    listener: TcpListener,
    shared: Arc<Shared>,
    mut closed: watch::Receiver<()>,
    sender: mpsc::Sender<Handshaken>,
    slots: Arc<Semaphore>,
) {
    loop {
        let slot = tokio::select! {
            slot = Arc::clone(&slots).acquire_owned() => match slot {
                Ok(slot) => slot,
                Err(_) => return,
            },
            _ = closed.changed() => return,
        };
        let accepted = tokio::select! {
            accepted = listener.accept() => accepted,
            _ = closed.changed() => return,
        };
        let (stream, peer) = match accepted {
            Ok(accepted) => accepted,
            Err(_) => {
                // Out of descriptors and the like: wait instead of spinning.
                tokio::time::sleep(Duration::from_millis(50)).await;
                continue;
            }
        };
        // The config and the watcher of its certificate come together: a
        // certificate replaced from here on, during the handshake included,
        // cuts this connection (#496 owner, Codex).
        let Ok((config, certificates)) = shared.lan_tls_config() else {
            // The core stopped or the certificate became unusable.
            continue;
        };
        let connection_closed = closed.clone();
        let mut stop = closed.clone();
        let sender = sender.clone();
        tokio::spawn(async move {
            let _slot = slot;
            let _ = stream.set_nodelay(true);
            let handshake = async move {
                let accept = TlsAcceptor::from(config).accept(stream);
                let Ok(Ok(tls)) = tokio::time::timeout(HANDSHAKE_TIMEOUT, accept).await else {
                    return;
                };
                let stream = CutStream::new(tls, connection_closed, certificates);
                let _ = sender.send((stream, peer)).await;
            };
            tokio::select! {
                _ = handshake => {}
                _ = stop.changed() => {}
            }
        });
    }
}

/// The TCP peer of a LAN connection, as the router's `ConnectInfo`: the
/// pairing limits count by its address (段階 3, design §5.4.6).
#[derive(Debug, Clone, Copy)]
pub(crate) struct LanPeer(pub SocketAddr);

impl axum::extract::connect_info::Connected<axum::serve::IncomingStream<'_, TlsIncoming>>
    for LanPeer
{
    fn connect_info(stream: axum::serve::IncomingStream<'_, TlsIncoming>) -> Self {
        Self(*stream.remote_addr())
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::ServerConfig;
    use crate::lan::LanListen;

    /// Waits up to `limit` for `done`.
    async fn eventually(limit: Duration, done: impl Fn() -> bool) -> bool {
        let started = std::time::Instant::now();
        while started.elapsed() < limit {
            if done() {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        done()
    }

    /// Connections that never start their handshake hold at most
    /// [`HANDSHAKE_LIMIT`] slots, the rest wait unaccepted, and dropping the
    /// listener ends the handshakes in progress well before their time
    /// limit (#496 owner).
    #[tokio::test]
    async fn stalled_handshakes_stay_within_the_limit_and_end_with_the_listener() {
        let dir = std::env::temp_dir().join(format!(
            "scada-server-listen-{}",
            crate::ids::InstanceId::generate()
        ));
        let core = ServerCore::start(ServerConfig::new(&dir)).unwrap();
        core.set_lan_listen(LanListen {
            enabled: true,
            address: Ipv4Addr::LOCALHOST.into(),
            port: 0,
        })
        .unwrap();
        let listener = LanListener::bind(&core).await.unwrap();
        let slots = Arc::clone(&listener.slots);
        let addr = listener.url().trim_start_matches("https://").to_owned();

        let mut stalled = Vec::new();
        for _ in 0..HANDSHAKE_LIMIT + 8 {
            stalled.push(TcpStream::connect(&addr).await.unwrap());
        }
        assert!(
            eventually(Duration::from_secs(5), || slots.available_permits() == 0).await,
            "the stalled connections did not take every slot"
        );
        // The ones past the limit stay unaccepted: no slot is taken twice.
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(slots.available_permits(), 0);

        let started = std::time::Instant::now();
        drop(listener);
        assert!(
            eventually(Duration::from_secs(3), || {
                slots.available_permits() == HANDSHAKE_LIMIT
            })
            .await,
            "the handshakes in progress did not end with the listener"
        );
        assert!(started.elapsed() < HANDSHAKE_TIMEOUT);
        drop(stalled);
        core.stop();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
