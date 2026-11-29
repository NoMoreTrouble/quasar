//! Wire protocol: versioned envelope serialised with `postcard`.
//!
//! **Status: v0, unstable.** The full specification lives in
//! `docs/protocol.md`. Every frame received from the network goes through
//! [`decode`], which enforces the size limit, rejects trailing bytes and
//! checks the protocol version before the payload is handed to the caller.

use alloc::vec::Vec;
use serde::{Deserialize, Serialize};

/// Current protocol version. Bumped on every incompatible change; v0 makes
/// no compatibility promise (see `docs/protocol.md`).
pub const PROTOCOL_VERSION: u16 = 0;

/// Maximum size in bytes of an encoded frame. Chosen to fit comfortably in
/// the ESP32-S3 internal RAM; larger objects (layouts, firmware) are chunked.
pub const MAX_FRAME_LEN: usize = 16 * 1024;

/// Top-level frame exchanged between nodes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Envelope {
    /// Protocol version of the sender.
    pub version: u16,
    /// The actual message.
    pub payload: Payload,
}

impl Envelope {
    /// Builds an envelope stamped with the current [`PROTOCOL_VERSION`].
    pub fn new(payload: Payload) -> Self {
        Self {
            version: PROTOCOL_VERSION,
            payload,
        }
    }
}

/// Messages of the protocol. Variants are only ever *appended*: postcard
/// encodes the variant index, so reordering would break the wire format.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Payload {
    /// Liveness probe; the peer answers with [`Payload::Pong`] and the same nonce.
    Ping {
        /// Opaque value echoed back by the peer.
        nonce: u64,
    },
    /// Answer to [`Payload::Ping`].
    Pong {
        /// Nonce copied from the corresponding ping.
        nonce: u64,
    },
}

/// Errors produced by the frame codec.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CodecError {
    /// The frame is larger than [`MAX_FRAME_LEN`].
    #[error("frame too large: {len} bytes (max {max})")]
    TooLarge {
        /// Actual length.
        len: usize,
        /// Allowed maximum.
        max: usize,
    },
    /// The bytes are not a valid postcard encoding of an [`Envelope`].
    #[error("malformed frame")]
    Malformed,
    /// The frame decoded correctly but has bytes left over.
    #[error("trailing bytes after frame")]
    TrailingBytes,
    /// The frame decodes, but is not the canonical encoding of its value
    /// (e.g. overlong varints). Rejected so that one message has exactly one
    /// byte representation, which matters once frames are signed or hashed.
    #[error("non-canonical frame encoding")]
    NonCanonical,
    /// The peer speaks a protocol version we do not support.
    #[error("unsupported protocol version {0}")]
    UnsupportedVersion(u16),
}

/// Serialises an envelope, refusing to produce frames over [`MAX_FRAME_LEN`].
///
/// # Errors
/// [`CodecError::TooLarge`] if the encoded frame exceeds the limit,
/// [`CodecError::Malformed`] if serialisation fails.
pub fn encode(envelope: &Envelope) -> Result<Vec<u8>, CodecError> {
    let bytes = postcard::to_allocvec(envelope).map_err(|_| CodecError::Malformed)?;
    check_len(bytes.len())?;
    Ok(bytes)
}

/// Parses an untrusted frame.
///
/// # Errors
/// Returns a [`CodecError`] if the frame is oversize, malformed, has trailing
/// bytes, is not canonically encoded or carries an unsupported protocol version.
pub fn decode(bytes: &[u8]) -> Result<Envelope, CodecError> {
    check_len(bytes.len())?;
    let (envelope, rest): (Envelope, _) =
        postcard::take_from_bytes(bytes).map_err(|_| CodecError::Malformed)?;
    if !rest.is_empty() {
        return Err(CodecError::TrailingBytes);
    }
    if envelope.version != PROTOCOL_VERSION {
        return Err(CodecError::UnsupportedVersion(envelope.version));
    }
    // postcard accepts overlong varints: re-encode to enforce canonical form.
    let canonical = postcard::to_allocvec(&envelope).map_err(|_| CodecError::Malformed)?;
    if canonical != bytes {
        return Err(CodecError::NonCanonical);
    }
    Ok(envelope)
}

fn check_len(len: usize) -> Result<(), CodecError> {
    if len > MAX_FRAME_LEN {
        Err(CodecError::TooLarge {
            len,
            max: MAX_FRAME_LEN,
        })
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    #[test]
    fn roundtrip_ping() {
        let env = Envelope::new(Payload::Ping { nonce: 42 });
        let bytes = encode(&env).unwrap();
        assert_eq!(decode(&bytes).unwrap(), env);
    }

    #[test]
    fn rejects_oversize_frame() {
        let big = vec![0u8; MAX_FRAME_LEN + 1];
        assert_eq!(
            decode(&big),
            Err(CodecError::TooLarge {
                len: MAX_FRAME_LEN + 1,
                max: MAX_FRAME_LEN
            })
        );
    }

    #[test]
    fn rejects_empty_and_garbage() {
        assert_eq!(decode(&[]), Err(CodecError::Malformed));
        assert_eq!(decode(&[0x00, 0xFF, 0xFF]), Err(CodecError::Malformed));
    }

    #[test]
    fn rejects_trailing_bytes() {
        let mut bytes = encode(&Envelope::new(Payload::Pong { nonce: 1 })).unwrap();
        bytes.push(0);
        assert_eq!(decode(&bytes), Err(CodecError::TrailingBytes));
    }

    #[test]
    fn rejects_overlong_varint() {
        // version = 0 encoded as the overlong varint [0x80, 0x00], then Ping { nonce: 0 }.
        assert_eq!(
            decode(&[0x80, 0x00, 0x00, 0x00]),
            Err(CodecError::NonCanonical)
        );
        assert!(decode(&[0x00, 0x00, 0x00]).is_ok());
    }

    #[test]
    fn rejects_unknown_version() {
        let env = Envelope {
            version: PROTOCOL_VERSION + 1,
            payload: Payload::Ping { nonce: 0 },
        };
        let bytes = postcard::to_allocvec(&env).unwrap();
        assert_eq!(
            decode(&bytes),
            Err(CodecError::UnsupportedVersion(PROTOCOL_VERSION + 1))
        );
    }
}
