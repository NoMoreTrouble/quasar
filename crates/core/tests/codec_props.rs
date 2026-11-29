//! Property tests for the frame codec: decoding arbitrary bytes never panics,
//! and every encodable envelope round-trips.
use proptest::prelude::*;
use quasar_core::protocol::{Envelope, MAX_FRAME_LEN, Payload, decode, encode};

fn payload() -> impl Strategy<Value = Payload> {
    prop_oneof![
        any::<u64>().prop_map(|nonce| Payload::Ping { nonce }),
        any::<u64>().prop_map(|nonce| Payload::Pong { nonce }),
    ]
}

proptest! {
    #[test]
    fn decode_never_panics(bytes in proptest::collection::vec(any::<u8>(), 0..=MAX_FRAME_LEN + 8)) {
        let _ = decode(&bytes);
    }

    #[test]
    fn roundtrip(p in payload()) {
        let env = Envelope::new(p);
        let bytes = encode(&env).unwrap();
        prop_assert_eq!(decode(&bytes).unwrap(), env);
    }
}
