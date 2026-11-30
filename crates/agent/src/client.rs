//! Debug client: connects to an agent, greets it and streams metrics.

use std::time::Duration;

use quasar_core::metrics::{HostInfo, MetricsSnapshot};
use quasar_core::protocol::{ErrorCode, Hello, Payload, Subscribe};
use tokio::net::TcpStream;
use tokio::net::ToSocketAddrs;
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::time::timeout;

use crate::transport::{TransportError, read_envelope, write_payload};

/// How long the client waits for `Welcome`.
pub const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);

/// Client-side errors.
#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    /// Transport failure.
    #[error(transparent)]
    Transport(#[from] TransportError),
    /// The agent sent a protocol error.
    #[error("agent rejected the request: {0:?}")]
    Rejected(ErrorCode),
    /// The agent sent something the client did not expect.
    #[error("unexpected message from agent")]
    Unexpected,
    /// No answer in time.
    #[error("timed out waiting for the agent")]
    Timeout,
}

/// A connected, greeted session.
pub struct Client {
    rd: OwnedReadHalf,
    wr: OwnedWriteHalf,
    host: HostInfo,
}

impl Client {
    /// Connects and performs the `Hello`/`Welcome` exchange.
    ///
    /// # Errors
    /// Connection, protocol or timeout errors.
    pub async fn connect(addr: impl ToSocketAddrs, client_name: &str) -> Result<Self, ClientError> {
        let stream = TcpStream::connect(addr)
            .await
            .map_err(TransportError::from)?;
        stream.set_nodelay(true).map_err(TransportError::from)?;
        let (mut rd, mut wr) = stream.into_split();
        write_payload(
            &mut wr,
            Payload::Hello(Hello {
                client_name: quasar_core::metrics::truncate_label(client_name),
            }),
        )
        .await?;
        let env = timeout(HANDSHAKE_TIMEOUT, read_envelope(&mut rd))
            .await
            .map_err(|_| ClientError::Timeout)??;
        match env.payload {
            Payload::Welcome(w) => Ok(Self {
                rd,
                wr,
                host: w.host,
            }),
            Payload::Error(code) => Err(ClientError::Rejected(code)),
            _ => Err(ClientError::Unexpected),
        }
    }

    /// Host description received in `Welcome`.
    pub fn host(&self) -> &HostInfo {
        &self.host
    }

    /// Starts (or retunes) the metrics stream.
    ///
    /// # Errors
    /// Transport errors.
    pub async fn subscribe(&mut self, interval: Duration) -> Result<(), ClientError> {
        let interval_ms = u32::try_from(interval.as_millis()).unwrap_or(u32::MAX);
        write_payload(&mut self.wr, Payload::Subscribe(Subscribe { interval_ms })).await?;
        Ok(())
    }

    /// Waits for the next snapshot, ignoring keep-alive traffic.
    ///
    /// # Errors
    /// Transport errors, or [`ClientError::Rejected`] if the agent sends an error.
    pub async fn next_metrics(&mut self) -> Result<MetricsSnapshot, ClientError> {
        loop {
            match read_envelope(&mut self.rd).await?.payload {
                Payload::Metrics(m) => return Ok(*m),
                Payload::Pong { .. } => {}
                Payload::Ping { nonce } => {
                    write_payload(&mut self.wr, Payload::Pong { nonce }).await?;
                }
                Payload::Error(code) => return Err(ClientError::Rejected(code)),
                _ => return Err(ClientError::Unexpected),
            }
        }
    }
}
