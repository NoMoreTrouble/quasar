//! Length-prefixed frame I/O over async byte streams.
//!
//! The length prefix is validated *before* the body is allocated or read,
//! so a hostile peer cannot make the agent allocate more than
//! [`MAX_FRAME_LEN`](quasar_core::protocol::MAX_FRAME_LEN) bytes per frame.

use quasar_core::protocol::{
    CodecError, Envelope, LEN_PREFIX, Payload, decode, encode_prefixed, parse_len_prefix,
};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// Errors on a framed stream.
#[derive(Debug, thiserror::Error)]
pub enum TransportError {
    /// Socket error, including EOF in the middle of a frame.
    #[error("i/o: {0}")]
    Io(#[from] std::io::Error),
    /// The peer sent an invalid frame.
    #[error("codec: {0}")]
    Codec(#[from] CodecError),
    /// The peer closed the connection cleanly between frames.
    #[error("connection closed")]
    Closed,
}

/// Reads one frame. Not cancel-safe: callers that need `select!` run it in
/// a dedicated task (see `server`).
///
/// # Errors
/// [`TransportError::Closed`] on a clean EOF before a frame starts.
pub async fn read_envelope<R: AsyncRead + Unpin>(r: &mut R) -> Result<Envelope, TransportError> {
    let mut prefix = [0u8; LEN_PREFIX];
    match r.read_exact(&mut prefix).await {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
            return Err(TransportError::Closed);
        }
        Err(e) => return Err(e.into()),
    }
    let len = parse_len_prefix(prefix)?;
    let mut body = vec![0u8; len];
    r.read_exact(&mut body).await?;
    Ok(decode(&body)?)
}

/// Writes one frame.
///
/// # Errors
/// I/O failures, or [`CodecError`] if the envelope cannot be encoded.
pub async fn write_envelope<W: AsyncWrite + Unpin>(
    w: &mut W,
    envelope: &Envelope,
) -> Result<(), TransportError> {
    let bytes = encode_prefixed(envelope)?;
    w.write_all(&bytes).await?;
    w.flush().await?;
    Ok(())
}

/// Convenience: wraps `payload` in an envelope with the current version.
///
/// # Errors
/// Same as [`write_envelope`].
pub async fn write_payload<W: AsyncWrite + Unpin>(
    w: &mut W,
    payload: Payload,
) -> Result<(), TransportError> {
    write_envelope(w, &Envelope::new(payload)).await
}
