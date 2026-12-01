//! Device identity, pairing and key management (ADR-0011).
//!
//! - [`identity`]: the device's static X25519 key (its identity on the
//!   Noise channel) and its human-comparable [`Fingerprint`];
//! - [`pairing`]: SPAKE2 pairing bound to the Noise handshake hash;
//! - [`store`]: paired devices, the pairing window and key files.
#![forbid(unsafe_code)]

pub mod identity;
pub mod pairing;
pub mod store;

pub use identity::{DeviceIdentity, Fingerprint, PublicKey};
