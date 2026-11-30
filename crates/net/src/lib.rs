//! Quasar network layer shared by the agent and the apps: the encrypted,
//! mutually authenticated transport ([`transport`], Noise XX) and client
//! sessions ([`client`]), plus LAN discovery ([`discovery`]).
#![forbid(unsafe_code)]

pub mod client;
pub mod discovery;
pub mod transport;
