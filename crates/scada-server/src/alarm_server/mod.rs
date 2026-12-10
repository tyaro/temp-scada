//! The client side of the alarm server (banto-industrial
//! `banto-alarm-server`, #480 P6b, design
//! `docs/design/runtime/alarm-server-connection.md`).
//!
//! P6b-1a holds the pure part only, without HTTP, WebSocket or tasks:
//! the wire types read from upstream ([`wire`]), the order rules of the
//! stream ([`order`]), the canonical JSON and hash of a definitions list
//! ([`jcs`]), the list sent to the alarm server ([`sending`]) and the
//! catch-up cursor of `/events` ([`catchup`]). The connection that uses
//! them comes in later stages.

pub(crate) mod catchup;
pub(crate) mod jcs;
pub(crate) mod order;
pub(crate) mod sending;
pub(crate) mod wire;
