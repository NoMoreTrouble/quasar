//! Encrypted, mutually authenticated framed transport (Noise XX, ADR-0011).
//!
//! On the wire every message is `[u16 BE length][Noise message]`. The
//! handshake (`XX_25519_ChaChaPoly_BLAKE2s`) exchanges the static keys of both
//! sides; afterwards each frame carries one encrypted postcard [`Envelope`].
//!
//! Reader and writer halves are independent (stateless Noise transport with
//! a per-direction counter), so they can live in different tasks. The
//! receive counter must match exactly: replayed, dropped or reordered
//! messages fail decryption and end the session.

use std::sync::Arc;
use std::time::Duration;

use quasar_core::protocol::{
    CodecError, Envelope, LEN_PREFIX, MAX_FRAME_LEN, Payload, decode, encode,
};
use quasar_security::{DeviceIdentity, PublicKey};
use snow::{HandshakeState, StatelessTransportState};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};

/// The only suite spoken by this protocol version: no negotiation, no downgrade.
pub const NOISE_PARAMS: &str = "Noise_XX_25519_ChaChaPoly_BLAKE2s";
/// AEAD tag added to every encrypted message.
const TAG_LEN: usize = 16;
/// Largest encrypted message: one maximal frame plus its tag.
pub const MAX_MESSAGE_LEN: usize = MAX_FRAME_LEN + TAG_LEN;
/// Largest handshake message accepted (XX messages are ≤ 96 bytes here).
const MAX_HANDSHAKE_LEN: usize = 1024;

/// Errors on a secure stream.
#[derive(Debug, thiserror::Error)]
pub enum TransportError {
    /// Socket error, including EOF in the middle of a message.
    #[error("i/o: {0}")]
    Io(#[from] std::io::Error),
    /// The decrypted frame is invalid.
    #[error("codec: {0}")]
    Codec(#[from] CodecError),
    /// Handshake or decryption failure (wrong peer, tampering, replay).
    #[error("noise: {0}")]
    Noise(String),
    /// The peer closed the connection cleanly between messages.
    #[error("connection closed")]
    Closed,
    /// The handshake did not complete in time.
    #[error("handshake timeout")]
    HandshakeTimeout,
}

fn noise(e: impl std::fmt::Display) -> TransportError {
    TransportError::Noise(e.to_string())
}

/// What the handshake established about the peer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PeerInfo {
    /// The peer's static public key (its device identity).
    pub remote_key: PublicKey,
    /// Noise handshake hash, used to bind pairing to this session.
    pub handshake_hash: [u8; 32],
}

/// Receiving half of a secure session.
pub struct SecureReader {
    rd: OwnedReadHalf,
    noise: Arc<StatelessTransportState>,
    nonce: u64,
    buf: Vec<u8>,
}

/// Sending half of a secure session.
pub struct SecureWriter {
    wr: OwnedWriteHalf,
    noise: Arc<StatelessTransportState>,
    nonce: u64,
    buf: Vec<u8>,
}

async fn read_message<R: AsyncRead + Unpin>(
    r: &mut R,
    max: usize,
    buf: &mut Vec<u8>,
) -> Result<(), TransportError> {
    let mut prefix = [0u8; LEN_PREFIX];
    match r.read_exact(&mut prefix).await {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
            return Err(TransportError::Closed);
        }
        Err(e) => return Err(e.into()),
    }
    let len = usize::from(u16::from_be_bytes(prefix));
    if len == 0 {
        return Err(CodecError::Empty.into());
    }
    if len > max {
        return Err(CodecError::TooLarge { len, max }.into());
    }
    buf.resize(len, 0);
    r.read_exact(buf).await?;
    Ok(())
}

async fn write_message<W: AsyncWrite + Unpin>(w: &mut W, msg: &[u8]) -> Result<(), TransportError> {
    let len = u16::try_from(msg.len()).map_err(|_| CodecError::TooLarge {
        len: msg.len(),
        max: usize::from(u16::MAX),
    })?;
    let mut out = Vec::with_capacity(LEN_PREFIX + msg.len());
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(msg);
    w.write_all(&out).await?;
    w.flush().await?;
    Ok(())
}

fn builder() -> Result<snow::Builder<'static>, TransportError> {
    let params = NOISE_PARAMS.parse().map_err(noise)?;
    Ok(snow::Builder::new(params))
}

async fn handshake(
    stream: TcpStream,
    identity: &DeviceIdentity,
    initiator: bool,
) -> Result<(SecureReader, SecureWriter, PeerInfo), TransportError> {
    stream.set_nodelay(true)?;
    let (mut rd, mut wr) = stream.into_split();
    let secret = identity.secret_bytes();
    let b = builder()?
        .local_private_key(secret.as_ref())
        .map_err(noise)?;
    let mut hs: HandshakeState = if initiator {
        b.build_initiator()
    } else {
        b.build_responder()
    }
    .map_err(noise)?;

    let mut msg = vec![0u8; MAX_HANDSHAKE_LEN];
    let mut payload = vec![0u8; MAX_HANDSHAKE_LEN];
    let mut inbound = Vec::new();
    // XX: -> e ; <- e, ee, s, es ; -> s, se
    let mut my_turn = initiator;
    while !hs.is_handshake_finished() {
        if my_turn {
            let n = hs.write_message(&[], &mut msg).map_err(noise)?;
            write_message(&mut wr, msg.get(..n).unwrap_or_default()).await?;
        } else {
            read_message(&mut rd, MAX_HANDSHAKE_LEN, &mut inbound).await?;
            hs.read_message(&inbound, &mut payload).map_err(noise)?;
        }
        my_turn = !my_turn;
    }

    let remote_key = hs
        .get_remote_static()
        .and_then(PublicKey::from_slice)
        .ok_or_else(|| noise("missing remote static key"))?;
    let handshake_hash: [u8; 32] = hs
        .get_handshake_hash()
        .try_into()
        .map_err(|_| noise("unexpected handshake hash length"))?;
    let transport = Arc::new(hs.into_stateless_transport_mode().map_err(noise)?);
    Ok((
        SecureReader {
            rd,
            noise: Arc::clone(&transport),
            nonce: 0,
            buf: Vec::new(),
        },
        SecureWriter {
            wr,
            noise: transport,
            nonce: 0,
            buf: Vec::new(),
        },
        PeerInfo {
            remote_key,
            handshake_hash,
        },
    ))
}

/// Runs the handshake as initiator (client side).
///
/// # Errors
/// Socket errors, handshake failure or timeout.
pub async fn connect(
    stream: TcpStream,
    identity: &DeviceIdentity,
    within: Duration,
) -> Result<(SecureReader, SecureWriter, PeerInfo), TransportError> {
    tokio::time::timeout(within, handshake(stream, identity, true))
        .await
        .map_err(|_| TransportError::HandshakeTimeout)?
}

/// Runs the handshake as responder (agent side).
///
/// # Errors
/// Socket errors, handshake failure or timeout.
pub async fn accept(
    stream: TcpStream,
    identity: &DeviceIdentity,
    within: Duration,
) -> Result<(SecureReader, SecureWriter, PeerInfo), TransportError> {
    tokio::time::timeout(within, handshake(stream, identity, false))
        .await
        .map_err(|_| TransportError::HandshakeTimeout)?
}

impl SecureReader {
    /// Reads and decrypts one frame. Not cancel-safe: callers that need
    /// `select!` run it in a dedicated task.
    ///
    /// # Errors
    /// [`TransportError::Closed`] on a clean EOF; any decryption, replay or
    /// decoding failure ends the session.
    pub async fn read_envelope(&mut self) -> Result<Envelope, TransportError> {
        let mut msg = std::mem::take(&mut self.buf);
        let result = async {
            read_message(&mut self.rd, MAX_MESSAGE_LEN, &mut msg).await?;
            let mut plain = vec![0u8; msg.len()];
            let n = self
                .noise
                .read_message(self.nonce, &msg, &mut plain)
                .map_err(noise)?;
            self.nonce = self
                .nonce
                .checked_add(1)
                .ok_or_else(|| noise("nonce exhausted"))?;
            Ok(decode(plain.get(..n).unwrap_or_default())?)
        }
        .await;
        self.buf = msg;
        result
    }
}

impl SecureWriter {
    /// Encrypts and writes one frame.
    ///
    /// # Errors
    /// Encoding, encryption or socket errors.
    pub async fn write_envelope(&mut self, envelope: &Envelope) -> Result<(), TransportError> {
        let frame = encode(envelope)?;
        self.buf.resize(frame.len() + TAG_LEN, 0);
        let n = self
            .noise
            .write_message(self.nonce, &frame, &mut self.buf)
            .map_err(noise)?;
        self.nonce = self
            .nonce
            .checked_add(1)
            .ok_or_else(|| noise("nonce exhausted"))?;
        let out = self.buf.get(..n).unwrap_or_default().to_vec();
        write_message(&mut self.wr, &out).await
    }

    /// Convenience: wraps `payload` in an envelope with the current version.
    ///
    /// # Errors
    /// Same as [`SecureWriter::write_envelope`].
    pub async fn write_payload(&mut self, payload: Payload) -> Result<(), TransportError> {
        self.write_envelope(&Envelope::new(payload)).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;

    async fn pair() -> (
        (SecureReader, SecureWriter, PeerInfo),
        (SecureReader, SecureWriter, PeerInfo),
        PublicKey,
        PublicKey,
    ) {
        let a = DeviceIdentity::generate().unwrap();
        let b = DeviceIdentity::generate().unwrap();
        let (ka, kb) = (a.public_key(), b.public_key());
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (s, _) = l.accept().await.unwrap();
            accept(s, &b, Duration::from_secs(5)).await.unwrap()
        });
        let c = connect(
            TcpStream::connect(addr).await.unwrap(),
            &a,
            Duration::from_secs(5),
        )
        .await
        .unwrap();
        (c, server.await.unwrap(), ka, kb)
    }

    #[tokio::test]
    async fn handshake_authenticates_both_sides_and_frames_roundtrip() {
        let ((mut cr, mut cw, ci), (mut sr, mut sw, si), ka, kb) = pair().await;
        assert_eq!(ci.remote_key, kb);
        assert_eq!(si.remote_key, ka);
        assert_eq!(ci.handshake_hash, si.handshake_hash);
        for n in 0..20 {
            cw.write_payload(Payload::Ping { nonce: n }).await.unwrap();
            assert_eq!(
                sr.read_envelope().await.unwrap().payload,
                Payload::Ping { nonce: n }
            );
            sw.write_payload(Payload::Pong { nonce: n }).await.unwrap();
            assert_eq!(
                cr.read_envelope().await.unwrap().payload,
                Payload::Pong { nonce: n }
            );
        }
    }

    #[tokio::test]
    async fn plaintext_client_is_rejected() {
        let b = DeviceIdentity::generate().unwrap();
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (s, _) = l.accept().await.unwrap();
            accept(s, &b, Duration::from_secs(2)).await
        });
        let mut s = TcpStream::connect(addr).await.unwrap();
        // A v0 plaintext Ping frame instead of a Noise handshake message.
        s.write_all(&[0x00, 0x03, 0x00, 0x00, 0x00]).await.unwrap();
        let r = server.await.unwrap();
        assert!(r.is_err(), "plaintext must not complete a handshake");
    }

    #[tokio::test]
    async fn silent_peer_times_out() {
        let b = DeviceIdentity::generate().unwrap();
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        let _client = TcpStream::connect(addr).await.unwrap();
        let (s, _) = l.accept().await.unwrap();
        let r = accept(s, &b, Duration::from_millis(200)).await;
        assert!(matches!(r, Err(TransportError::HandshakeTimeout)));
    }
}
