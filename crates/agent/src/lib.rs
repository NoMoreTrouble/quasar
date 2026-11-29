//! Quasar agent library: metrics collection, the session server and a debug
//! client. The `quasar-agent` binary is a thin CLI over these modules.
//!
//! **Milestone 1 security posture**: there is no encrypted channel yet (it
//! arrives in Milestone 3), so the server refuses to listen on anything but
//! a loopback address. See `docs/adr/0008-transport-framing-and-loopback.md`.
#![forbid(unsafe_code)]

pub mod client;
pub mod collector;
pub mod render;
pub mod server;
pub mod transport;
