//! Wire protocol: versioned envelope serialised with `postcard`.
//!
//! **Status: v0, unstable.** The full specification lives in
//! `docs/protocol.md`. Every frame received from the network goes through
//! [`decode`], which enforces the size limit, rejects trailing bytes and
//! checks the protocol version before the payload is handed to the caller.

use alloc::string::String;
use alloc::vec::Vec;
use serde::{Deserialize, Serialize};

use crate::metrics::{HostInfo, MetricsSnapshot, ValidationError, limits::MAX_LABEL_LEN};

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
///
/// Session flow (see `docs/protocol.md`): the client sends [`Payload::Hello`]
/// first, the agent answers [`Payload::Welcome`]; then the client may
/// [`Payload::Subscribe`] to receive [`Payload::Metrics`] periodically.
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
    /// First message of a client session.
    Hello(Hello),
    /// Agent answer to [`Payload::Hello`].
    Welcome(Welcome),
    /// Start (or change the interval of) the metrics stream.
    Subscribe(Subscribe),
    /// Stop the metrics stream.
    Unsubscribe,
    /// One metrics sample (agent → client).
    Metrics(alloc::boxed::Box<MetricsSnapshot>),
    /// The peer violated the protocol; the sender closes the connection
    /// after sending it, except for [`ErrorCode::UnexpectedMessage`].
    Error(ErrorCode),
}

/// Client greeting.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hello {
    /// Human-readable client name (for logs and, later, the audit log).
    pub client_name: String,
}

/// Agent greeting.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Welcome {
    /// Static description of the agent host.
    pub host: HostInfo,
}

/// Metrics subscription.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Subscribe {
    /// Desired interval between samples. The agent clamps it to
    /// [`MIN_INTERVAL_MS`]..=[`MAX_INTERVAL_MS`] and to its own sampling rate.
    pub interval_ms: u32,
}

/// Shortest metrics interval an agent accepts.
pub const MIN_INTERVAL_MS: u32 = 250;
/// Longest metrics interval an agent accepts.
pub const MAX_INTERVAL_MS: u32 = 60_000;

/// Protocol error codes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ErrorCode {
    /// The first message of a session was not [`Payload::Hello`].
    HelloRequired,
    /// The message is valid but not expected in this direction or state.
    UnexpectedMessage,
    /// The frame failed to decode or validate.
    InvalidFrame,
    /// The agent refuses new connections (limit reached).
    TooManyConnections,
    /// The peer was silent for too long.
    Timeout,
}

impl Payload {
    /// Semantic validation of the payload content (limits, ranges).
    ///
    /// # Errors
    /// The first violated rule.
    pub fn validate(&self) -> Result<(), ValidationError> {
        match self {
            Self::Hello(h) if h.client_name.len() > MAX_LABEL_LEN => {
                Err(ValidationError::LabelTooLong {
                    field: "hello.client_name",
                })
            }
            Self::Welcome(w) => w.host.validate(),
            Self::Metrics(m) => m.validate(),
            _ => Ok(()),
        }
    }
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
    /// The frame decodes but its content violates the limits.
    #[error("invalid content: {0}")]
    Invalid(ValidationError),
    /// A length prefix announces an empty frame.
    #[error("empty frame")]
    Empty,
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
/// bytes, is not canonically encoded, carries an unsupported protocol version
/// or violates the content limits ([`Payload::validate`]).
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
    envelope.payload.validate().map_err(CodecError::Invalid)?;
    Ok(envelope)
}

/// Size of the big-endian `u16` length prefix that delimits frames on a
/// byte stream (TCP). The same framing carries Noise messages in M3.
pub const LEN_PREFIX: usize = 2;

/// Encodes an envelope with its length prefix, ready to be written to a stream.
///
/// # Errors
/// Same as [`encode`].
pub fn encode_prefixed(envelope: &Envelope) -> Result<Vec<u8>, CodecError> {
    let frame = encode(envelope)?;
    // MAX_FRAME_LEN < u16::MAX, checked at compile time below.
    let len = u16::try_from(frame.len()).map_err(|_| CodecError::TooLarge {
        len: frame.len(),
        max: MAX_FRAME_LEN,
    })?;
    let mut out = Vec::with_capacity(LEN_PREFIX + frame.len());
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(&frame);
    Ok(out)
}

/// Parses a length prefix read from an untrusted stream, *before* allocating
/// or reading the frame body.
///
/// # Errors
/// [`CodecError::Empty`] for a zero length, [`CodecError::TooLarge`] above
/// [`MAX_FRAME_LEN`].
pub fn parse_len_prefix(prefix: [u8; LEN_PREFIX]) -> Result<usize, CodecError> {
    let len = usize::from(u16::from_be_bytes(prefix));
    if len == 0 {
        return Err(CodecError::Empty);
    }
    check_len(len)?;
    Ok(len)
}

const _: () = assert!(MAX_FRAME_LEN <= u16::MAX as usize);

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
    fn prefixed_roundtrip_and_prefix_checks() {
        let env = Envelope::new(Payload::Subscribe(Subscribe { interval_ms: 1000 }));
        let bytes = encode_prefixed(&env).unwrap();
        let len = parse_len_prefix([bytes[0], bytes[1]]).unwrap();
        assert_eq!(len, bytes.len() - LEN_PREFIX);
        assert_eq!(decode(&bytes[LEN_PREFIX..]).unwrap(), env);

        assert_eq!(parse_len_prefix([0, 0]), Err(CodecError::Empty));
        assert!(matches!(
            parse_len_prefix([0xFF, 0xFF]),
            Err(CodecError::TooLarge { .. })
        ));
    }

    #[test]
    fn rejects_invalid_content() {
        use alloc::string::String;
        let env = Envelope::new(Payload::Hello(Hello {
            client_name: "a".repeat(MAX_LABEL_LEN + 1),
        }));
        let bytes = encode(&env).unwrap();
        assert!(matches!(decode(&bytes), Err(CodecError::Invalid(_))));
        let ok = Envelope::new(Payload::Hello(Hello {
            client_name: String::from("cli"),
        }));
        assert!(decode(&encode(&ok).unwrap()).is_ok());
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
