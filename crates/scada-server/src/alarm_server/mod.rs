//! The client side of the alarm server (banto-industrial
//! `banto-alarm-server`, #480 P6b, design
//! `docs/design/runtime/alarm-server-connection.md`).
//!
//! P6b-1a holds the pure part, without tasks:
//! the wire types read from upstream ([`wire`]), the order rules of the
//! stream ([`order`]), the canonical JSON and hash of a definitions list
//! ([`jcs`]), the list sent to the alarm server ([`sending`]) and the
//! catch-up cursor of `/events` ([`catchup`]), and the read-key client
//! over HTTP and WebSocket ([`client`]). P6b-1b adds the task that keeps
//! the stream and the server's copy ([`mirror`]), and the relays of the
//! history, the status, the definitions and the session requests
//! ([`relay`]). #607 L5b adds the applied translations ([`texts`]).

pub(crate) mod apply;
pub(crate) mod catchup;
pub(crate) mod client;
pub(crate) mod jcs;
pub(crate) mod mirror;
pub(crate) mod order;
pub(crate) mod relay;
pub(crate) mod sending;
pub(crate) mod session;
pub(crate) mod texts;
pub(crate) mod wire;
