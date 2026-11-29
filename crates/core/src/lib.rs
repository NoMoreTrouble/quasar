//! Quasar shared core.
//!
//! This crate is `no_std` + `alloc` so that the very same code runs on the
//! desktop agent, the apps and the ESP32 firmware. It will host the metric
//! models, the layout/theme schema, the grid layout engine and the protocol
//! messages. At Milestone 0 it only contains the versioned frame codec, which
//! is the first piece of untrusted-input parsing and therefore the first
//! fuzzing target.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

#[cfg(any(test, feature = "std"))]
extern crate std;

pub mod protocol;
