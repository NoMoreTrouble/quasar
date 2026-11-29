//! Quasar agent library: metrics collection and the session server. The
//! client and transport live in `quasar-net` and are re-exported here. The
//! `quasar-agent` binary is a thin CLI over these modules.
//!
//! **Milestone 1 security posture**: there is no encrypted channel yet (it
//! arrives in Milestone 3), so the server refuses to listen on anything but
//! a loopback address. See `docs/adr/0008-transport-framing-and-loopback.md`.
#![forbid(unsafe_code)]

pub mod collector;
pub mod render;
pub mod server;

pub use quasar_net::{client, transport};
