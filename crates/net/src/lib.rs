//! Quasar network layer shared by the agent and the apps: length-prefixed
//! frame I/O ([`transport`]) and the client session ([`client`]).
//!
//! The encrypted, mutually authenticated channel (Milestone 3) will be
//! inserted here, below the same API.
#![forbid(unsafe_code)]

pub mod client;
pub mod transport;
