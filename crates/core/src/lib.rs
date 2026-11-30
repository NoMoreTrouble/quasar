//! Quasar shared core.
//!
//! This crate is `no_std` + `alloc` so that the very same code runs on the
//! desktop agent, the apps and the ESP32 firmware. It will host the metric
//! models, the layout/theme schema, the grid layout engine and the protocol
//! messages.
//!
//! - [`metrics`]: fixed-point metric models with hard limits and validation;
//! - [`protocol`]: versioned, canonical, length-prefixed frame codec.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

#[cfg(any(test, feature = "std"))]
extern crate std;

pub mod metrics;
pub mod protocol;
