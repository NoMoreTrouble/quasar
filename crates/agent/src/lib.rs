//! Quasar agent library: metrics collection and the session server. The
//! client and transport live in `quasar-net` and are re-exported here. The
//! `quasar-agent` binary is a thin CLI over these modules.
//!
//! Every session runs over Noise XX with mutual authentication; only paired
//! devices get data, and only from LAN addresses (ADR-0011).
#![forbid(unsafe_code)]

pub mod audit;
pub mod collector;
pub mod container_session;
pub mod docker;
pub mod render;
pub mod server;

pub use quasar_net::{client, transport};
