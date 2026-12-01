//! Quasar shared core.
//!
//! This crate is `no_std` + `alloc` so that the very same code runs on the
//! desktop agent, the apps and the ESP32 firmware. It will host the metric
//! models, the layout/theme schema, the grid layout engine and the protocol
//! messages.
//!
//! - [`auth`]: roles and the authorisation rule;
//! - [`containers`]: container models and the Docker allowlist;
//! - [`metrics`]: fixed-point metric models with hard limits and validation;
//! - [`protocol`]: versioned, canonical, length-prefixed frame codec;
//! - [`layout`]: declarative layouts and the grid layout engine;
//! - [`theme`]: theme tokens.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

#[cfg(any(test, feature = "std"))]
extern crate std;

pub mod auth;
pub mod containers;
pub mod layout;
pub mod metrics;
pub mod protocol;
pub mod theme;
