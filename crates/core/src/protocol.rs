//! Wire protocol: versioned envelope serialised with `postcard`.
//!
//! **Status: v0, unstable.** The full specification lives in
//! `docs/protocol.md`. Every frame received from the network goes through
//! [`decode`], which enforces the size limit, rejects trailing bytes and
//! checks the protocol version before the payload is handed to the caller.

use alloc::string::String;
use alloc::vec::Vec;
use serde::{Deserialize, Serialize};

use crate::auth::Role;
use crate::containers::{
    ActionOutcome, ActionRequest, ContainerId, ContainerList, LogLine, limits::MAX_ERROR_LEN,
    limits::MAX_LOG_TAIL, validate_logs,
};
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
/// Every frame travels inside an authenticated Noise session (ADR-0011).
/// Paired devices start with [`Payload::Hello`] → [`Payload::Welcome`] and may
/// then [`Payload::Subscribe`]; unpaired devices may only run the pairing
/// exchange ([`Payload::PairStart`] … [`Payload::Paired`]). See `docs/protocol.md`.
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
    /// Pairing step 1 (client → agent).
    PairStart(PairStart),
    /// Pairing step 2 (agent → client).
    PairReply(PairReply),
    /// Pairing step 3 (client → agent).
    PairFinish(PairFinish),
    /// Pairing succeeded (agent → client); a normal session follows.
    Paired {
        /// Role granted to the new device.
        role: Role,
    },
    /// Start (or retune) the container list stream.
    WatchContainers {
        /// Desired interval, clamped like [`Subscribe`].
        interval_ms: u32,
    },
    /// Stop the container list stream.
    UnwatchContainers,
    /// Container list (agent → client).
    Containers(ContainerList),
    /// Container action (client → agent).
    ContainerAction(ActionRequest),
    /// The action is destructive: resend it with this token to confirm.
    ConfirmRequired {
        /// The request being confirmed.
        request_id: u32,
        /// One-time token, bound to session, container and operation.
        token: [u8; 16],
        /// Validity of the token.
        expires_in_s: u16,
    },
    /// Result of a container action (agent → client).
    ActionResult {
        /// The request this answers.
        request_id: u32,
        /// Outcome.
        outcome: ActionOutcome,
    },
    /// Follow the logs of one container (replaces any previous one).
    FollowLogs {
        /// Container.
        container: ContainerId,
        /// Past lines to send first (≤ 500).
        tail: u16,
    },
    /// Stop following logs.
    StopLogs,
    /// A batch of log lines (agent → client).
    Logs {
        /// Container.
        container: ContainerId,
        /// Lines (≤ 64, each ≤ 200 bytes).
        lines: Vec<LogLine>,
    },
}

/// Maximum size of a SPAKE2 message (the Ed25519 group uses 33 bytes).
pub const MAX_SPAKE2_LEN: usize = 64;

/// Pairing step 1.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairStart {
    /// Human-readable name of the device being paired.
    pub client_name: String,
    /// SPAKE2 message (side A).
    pub spake2: Vec<u8>,
}

/// Pairing step 2.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairReply {
    /// SPAKE2 message (side B).
    pub spake2: Vec<u8>,
    /// Agent key confirmation, bound to the Noise handshake hash.
    pub confirm: [u8; 32],
}

/// Pairing step 3.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairFinish {
    /// Client key confirmation, bound to the Noise handshake hash.
    pub confirm: [u8; 32],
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
    /// Role of the connected device.
    pub role: Role,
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
    /// The device is not paired with this agent.
    NotPaired,
    /// No pairing window is open (or it expired).
    PairingClosed,
    /// The pairing code or confirmation was wrong.
    PairingFailed,
    /// The device's role does not allow the request.
    Forbidden,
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
            Self::PairStart(p) if p.client_name.len() > MAX_LABEL_LEN => {
                Err(ValidationError::LabelTooLong {
                    field: "pair.client_name",
                })
            }
            Self::PairStart(PairStart { spake2, .. })
            | Self::PairReply(PairReply { spake2, .. })
                if spake2.len() > MAX_SPAKE2_LEN =>
            {
                Err(ValidationError::TooMany {
                    field: "pair.spake2",
                    len: spake2.len(),
                    max: MAX_SPAKE2_LEN,
                })
            }
            Self::Metrics(m) => m.validate(),
            Self::Containers(list) => list.validate(),
            Self::Logs { lines, .. } => validate_logs(lines),
            Self::FollowLogs { tail, .. } if *tail > MAX_LOG_TAIL => {
                Err(ValidationError::OutOfRange { field: "logs.tail" })
            }
            Self::ActionResult {
                outcome: ActionOutcome::Failed(msg),
                ..
            } if msg.len() > MAX_ERROR_LEN => Err(ValidationError::LabelTooLong {
                field: "action.error",
            }),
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
