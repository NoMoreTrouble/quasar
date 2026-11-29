//! Fuzz the network frame decoder: it must never panic, and every frame it
//! accepts must re-encode to the exact same bytes (canonical encoding).
#![no_main]

use libfuzzer_sys::fuzz_target;
use quasar_core::protocol::{decode, encode};

fuzz_target!(|data: &[u8]| {
    if let Ok(env) = decode(data) {
        let again = encode(&env).expect("accepted frame must re-encode");
        assert_eq!(again, data, "non-canonical frame accepted");
    }
});
