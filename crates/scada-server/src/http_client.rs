//! The HTTP [`ServerClient`] of a shared terminal (design §3-6, §3-10;
//! S9b-3).
//!
//! Before it sends an enrollment code or its terminal key, the client asks
//! the server's status (which needs neither) and refuses with
//! `wrong_service` when the `serviceId` is not the configured one.
//!
//! How a revocation reaches the terminal (#485 owner): an open subscription
//! ends with `unknown_terminal` when the server could send the close frame
//! 4401. When it could not (the terminal was not reading, or the connection
//! broke first), the subscription ends with `unreachable`, like any lost
//! connection. A terminal therefore subscribes again after `unreachable`,
//! and treats `unknown_terminal` from `subscribe` (HTTP 401) as the
//! revocation confirmed: it stops reconnecting with that key and asks for a
//! new registration (the terminal's connection state, S9b-3b).
//!
//! S9b-3 talks plain HTTP to a loopback address only. Plain HTTP to another
//! host, and HTTPS, are refused until S9b-4 brings the TLS route with the
//! certificate fingerprint (design §5.1): a code or a key is never sent over
//! an unauthenticated LAN route.

use std::net::IpAddr;
use std::time::Duration;

use futures_util::StreamExt;
use reqwest::StatusCode;
use serde::de::DeserializeOwned;
use serde::Serialize;
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_tungstenite::tungstenite::{self, Message};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};
use url::{Host, Url};

use crate::api::{ServerEvent, StatusResponse};
use crate::client::{EventStream, ServerClient};
use crate::error::{ErrorBody, ErrorCode, ServerError};
use crate::http::{
    CLOSE_UNKNOWN_TERMINAL, EVENTS_PATH, REGISTER_PATH, STATUS_PATH, TAGOUT_CHECK_PATH,
    TAGOUT_HISTORY_PATH, TAGOUT_PATH, TAGOUT_PLACE_PATH, TAGOUT_REMOVE_PATH,
};
use crate::ids::ServiceId;
use crate::launch::SharedTarget;
use crate::tagout::{CheckWrite, EquipmentTag, PlaceTag, RemoveTag, TagEvent, TagList, WriteCheck};
use crate::terminals::{
    unknown_terminal, EnrollmentCode, RegisterRequest, RegisterResponse, TerminalKey,
};

/// The longest one request may take: status, register, or establishing a
/// subscription (status and the WebSocket handshake together). After it the
/// request is `unreachable`, so a server that accepts but never answers
/// holds neither the host nor the reconnection loop (#486 owner, Codex).
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

/// The client of a server reached over HTTP.
#[derive(Debug, Clone)]
pub struct HttpClient {
    base: Url,
    service_id: ServiceId,
    key: Option<TerminalKey>,
    http: reqwest::Client,
    timeout: Duration,
}

impl HttpClient {
    /// A client for `target`, without a terminal key yet. Refuses a URL that
    /// is not plain HTTP to a loopback IP address (S9b-3). Redirects are not
    /// followed, so every request (status, register, events) goes to that
    /// address.
    pub fn new(target: &SharedTarget) -> Result<Self, ServerError> {
        let base = Url::parse(&target.url).map_err(|e| invalid(format!("{}: {e}", target.url)))?;
        if base.scheme() != "http" {
            return Err(invalid(format!(
                "{}: only http to this computer is supported until the TLS route (S9b-4)",
                target.url
            )));
        }
        let loopback = match base.host() {
            Some(Host::Ipv4(ip)) => IpAddr::V4(ip).is_loopback(),
            Some(Host::Ipv6(ip)) => IpAddr::V6(ip).is_loopback(),
            // A name, `localhost` included, may resolve elsewhere (hosts
            // file, DNS): only a loopback address is a loopback route
            // (#485 owner).
            Some(Host::Domain(_)) | None => false,
        };
        if !loopback {
            return Err(invalid(format!(
                "{}: another computer needs the TLS route (S9b-4); plain http is for this computer only",
                target.url
            )));
        }
        // No redirects: a redirect would resend a code or a key to a
        // destination whose address and serviceId were never checked
        // (#485 Codex).
        let http = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| ServerError::new(ErrorCode::Internal, format!("http client: {e}")))?;
        Ok(Self {
            base,
            service_id: target.service_id,
            key: None,
            http,
            timeout: REQUEST_TIMEOUT,
        })
    }

    /// The same client with another request time limit (tests).
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// The same client sending `key`.
    pub fn with_key(mut self, key: TerminalKey) -> Self {
        self.key = Some(key);
        self
    }

    pub fn service_id(&self) -> ServiceId {
        self.service_id
    }

    /// Registers this terminal with a one-time enrollment code. The code is
    /// sent only after the server's `serviceId` matched.
    pub async fn register(
        &self,
        code: &EnrollmentCode,
        name: &str,
    ) -> Result<RegisterResponse, ServerError> {
        self.bounded(async {
            self.verified_status().await?;
            let request = RegisterRequest {
                enrollment_code: code.clone(),
                name: name.to_owned(),
            };
            let response = self
                .http
                .post(self.url(REGISTER_PATH))
                .json(&request)
                .send()
                .await
                .map_err(unreachable)?;
            read_json(response).await
        })
        .await
    }

    /// Runs `request` within the time limit; past it, `unreachable`.
    async fn bounded<T>(
        &self,
        request: impl std::future::Future<Output = Result<T, ServerError>>,
    ) -> Result<T, ServerError> {
        tokio::time::timeout(self.timeout, request)
            .await
            .unwrap_or_else(|_| {
                Err(ServerError::new(
                    ErrorCode::Unreachable,
                    format!("the server at {} did not answer in time", self.base),
                ))
            })
    }

    /// The status, refused with `wrong_service` when it is another server.
    async fn verified_status(&self) -> Result<StatusResponse, ServerError> {
        let response = self
            .http
            .get(self.url(STATUS_PATH))
            .send()
            .await
            .map_err(unreachable)?;
        let status: StatusResponse = read_json(response).await?;
        if status.service_id != self.service_id {
            return Err(ServerError::new(
                ErrorCode::WrongService,
                format!(
                    "the server at {} is service {}, not the configured {}",
                    self.base, status.service_id, self.service_id
                ),
            ));
        }
        Ok(status)
    }

    fn url(&self, path: &str) -> Url {
        let mut url = self.base.clone();
        url.set_path(path);
        url.set_query(None);
        url.set_fragment(None);
        url
    }
}

impl ServerClient for HttpClient {
    type Events = HttpEvents;

    async fn status(&self) -> Result<StatusResponse, ServerError> {
        self.bounded(self.verified_status()).await
    }

    async fn subscribe(&self) -> Result<HttpEvents, ServerError> {
        let key = self.key.as_ref().ok_or_else(unknown_terminal)?;
        self.bounded(self.open_events(key)).await
    }

    async fn tags(&self) -> Result<TagList, ServerError> {
        self.keyed(reqwest::Method::GET, self.url(TAGOUT_PATH), None::<&()>)
            .await
    }

    async fn place_tag(&self, request: &PlaceTag) -> Result<EquipmentTag, ServerError> {
        self.keyed(
            reqwest::Method::POST,
            self.url(TAGOUT_PLACE_PATH),
            Some(request),
        )
        .await
    }

    async fn remove_tag(&self, request: &RemoveTag) -> Result<EquipmentTag, ServerError> {
        self.keyed(
            reqwest::Method::POST,
            self.url(TAGOUT_REMOVE_PATH),
            Some(request),
        )
        .await
    }

    async fn check_write(&self, request: &CheckWrite) -> Result<WriteCheck, ServerError> {
        self.keyed(
            reqwest::Method::POST,
            self.url(TAGOUT_CHECK_PATH),
            Some(request),
        )
        .await
    }

    async fn tag_history(&self, limit: u32) -> Result<Vec<TagEvent>, ServerError> {
        let mut url = self.url(TAGOUT_HISTORY_PATH);
        url.set_query(Some(&format!("limit={limit}")));
        self.keyed(reqwest::Method::GET, url, None::<&()>).await
    }
}

impl HttpClient {
    /// One request with the terminal key, after the `serviceId` matched,
    /// within the time limit (#315 T1b).
    ///
    /// A placement or removal that runs out of time or loses its connection
    /// after it was sent is `unreachable` although the server may have
    /// recorded it: the terminal reads the tags again ([`ServerClient::tags`]
    /// or the subscription) before it says whether the tag holds.
    async fn keyed<B: Serialize + ?Sized, T: DeserializeOwned>(
        &self,
        method: reqwest::Method,
        url: Url,
        body: Option<&B>,
    ) -> Result<T, ServerError> {
        let key = self.key.as_ref().ok_or_else(unknown_terminal)?;
        self.bounded(async {
            self.verified_status().await?;
            let mut request = self.http.request(method, url).bearer_auth(key.as_str());
            if let Some(body) = body {
                request = request.json(body);
            }
            let response = request.send().await.map_err(unreachable)?;
            read_json(response).await
        })
        .await
    }

    async fn open_events(&self, key: &TerminalKey) -> Result<HttpEvents, ServerError> {
        self.verified_status().await?;

        let mut url = self.url(EVENTS_PATH);
        url.set_scheme("ws")
            .map_err(|()| ServerError::new(ErrorCode::Internal, "cannot form the ws URL"))?;
        let mut request = url
            .as_str()
            .into_client_request()
            .map_err(|e| invalid(e.to_string()))?;
        let bearer = HeaderValue::from_str(&format!("Bearer {}", key.as_str()))
            .map_err(|_| invalid("the terminal key is not a valid header value"))?;
        request
            .headers_mut()
            .insert(tungstenite::http::header::AUTHORIZATION, bearer);
        match tokio_tungstenite::connect_async(request).await {
            Ok((stream, _)) => Ok(HttpEvents {
                stream: Some(stream),
            }),
            Err(tungstenite::Error::Http(response)) => Err(error_from_body(
                response.status().as_u16(),
                response.body().as_deref().unwrap_or_default(),
            )),
            Err(e) => Err(unreachable(e)),
        }
    }
}

/// The events of an HTTP subscription.
#[derive(Debug)]
pub struct HttpEvents {
    stream: Option<WebSocketStream<MaybeTlsStream<TcpStream>>>,
}

impl EventStream for HttpEvents {
    async fn next_event(&mut self) -> Result<Option<ServerEvent>, ServerError> {
        loop {
            let Some(stream) = self.stream.as_mut() else {
                return Ok(None);
            };
            let message = match stream.next().await {
                Some(Ok(message)) => message,
                Some(Err(e)) => {
                    self.stream = None;
                    return Err(unreachable(e));
                }
                None => {
                    self.stream = None;
                    return Err(ServerError::new(
                        ErrorCode::Unreachable,
                        "the subscription closed without a close frame",
                    ));
                }
            };
            match message {
                Message::Text(text) => {
                    return serde_json::from_str(text.as_str()).map(Some).map_err(|e| {
                        ServerError::new(ErrorCode::Internal, format!("bad event: {e}"))
                    });
                }
                Message::Close(frame) => {
                    self.stream = None;
                    let revoked =
                        frame.is_some_and(|f| f.code == CloseCode::from(CLOSE_UNKNOWN_TERMINAL));
                    return if revoked {
                        Err(unknown_terminal())
                    } else {
                        Ok(None)
                    };
                }
                Message::Binary(_) | Message::Ping(_) | Message::Pong(_) | Message::Frame(_) => {}
            }
        }
    }
}

async fn read_json<T: DeserializeOwned>(response: reqwest::Response) -> Result<T, ServerError> {
    let status = response.status();
    let body = response.bytes().await.map_err(unreachable)?;
    if status == StatusCode::OK {
        serde_json::from_slice(&body)
            .map_err(|e| ServerError::new(ErrorCode::Internal, format!("bad response: {e}")))
    } else {
        Err(error_from_body(status.as_u16(), &body))
    }
}

/// The error envelope of a refused request, or `internal` when the body is
/// not one (another program answering on the port).
fn error_from_body(status: u16, body: &[u8]) -> ServerError {
    match serde_json::from_slice::<ErrorBody>(body) {
        Ok(ErrorBody { error }) => error,
        Err(_) => ServerError::new(
            ErrorCode::Internal,
            format!("HTTP {status} without the server's error envelope"),
        ),
    }
}

fn invalid(message: impl Into<String>) -> ServerError {
    ServerError::new(ErrorCode::InvalidSetting, message)
}

fn unreachable(e: impl std::fmt::Display) -> ServerError {
    ServerError::new(ErrorCode::Unreachable, e.to_string())
}
