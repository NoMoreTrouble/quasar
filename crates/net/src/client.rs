//! Client sessions over the secure transport: connect to a paired agent
//! (optionally pinning its key) and pair with a new one.

use std::time::Duration;

use quasar_core::auth::Role;
use quasar_core::metrics::{HostInfo, MetricsSnapshot, truncate_label};
use quasar_core::protocol::{ErrorCode, Hello, PairFinish, PairStart, Payload, Subscribe};
use quasar_security::pairing::{ClientPairing, PairingCode, PairingError};
use quasar_security::{DeviceIdentity, PublicKey};
use tokio::net::{TcpStream, ToSocketAddrs};
use tokio::time::timeout;

use crate::transport::{self, SecureReader, SecureWriter, TransportError};

/// How long the client waits for each handshake/greeting step.
pub const STEP_TIMEOUT: Duration = Duration::from_secs(5);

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
    /// The agent's key is not the one we paired with (possible impersonation).
    #[error("agent key mismatch: expected {expected}, got {actual}")]
    AgentKeyMismatch {
        /// Fingerprint we trust.
        expected: String,
        /// Fingerprint presented.
        actual: String,
    },
    /// Pairing failed locally (wrong code or man in the middle).
    #[error("pairing failed: {0}")]
    Pairing(#[from] PairingError),
}

async fn open(
    addr: impl ToSocketAddrs,
    identity: &DeviceIdentity,
) -> Result<(SecureReader, SecureWriter, transport::PeerInfo), ClientError> {
    let stream = timeout(STEP_TIMEOUT, TcpStream::connect(addr))
        .await
        .map_err(|_| ClientError::Timeout)?
        .map_err(TransportError::from)?;
    Ok(transport::connect(stream, identity, STEP_TIMEOUT).await?)
}

async fn next(rd: &mut SecureReader) -> Result<Payload, ClientError> {
    Ok(timeout(STEP_TIMEOUT, rd.read_envelope())
        .await
        .map_err(|_| ClientError::Timeout)??
        .payload)
}

/// A connected, greeted session with a paired agent.
pub struct Client {
    rd: SecureReader,
    wr: SecureWriter,
    host: HostInfo,
    role: Role,
    agent_key: PublicKey,
}

impl Client {
    /// Connects, checks the agent key against `expected` (if given) and
    /// performs the `Hello`/`Welcome` exchange.
    ///
    /// # Errors
    /// [`ClientError::AgentKeyMismatch`] if the agent is not the pinned one,
    /// [`ClientError::Rejected`] with [`ErrorCode::NotPaired`] if this device
    /// is not paired, or any transport error.
    pub async fn connect(
        addr: impl ToSocketAddrs,
        identity: &DeviceIdentity,
        expected: Option<PublicKey>,
        client_name: &str,
    ) -> Result<Self, ClientError> {
        let (mut rd, mut wr, peer) = open(addr, identity).await?;
        if let Some(want) = expected
            && want != peer.remote_key
        {
            return Err(ClientError::AgentKeyMismatch {
                expected: want.fingerprint().to_string(),
                actual: peer.remote_key.fingerprint().to_string(),
            });
        }
        wr.write_payload(Payload::Hello(Hello {
            client_name: truncate_label(client_name),
        }))
        .await?;
        match next(&mut rd).await? {
            Payload::Welcome(w) => Ok(Self {
                rd,
                wr,
                host: w.host,
                role: w.role,
                agent_key: peer.remote_key,
            }),
            Payload::Error(code) => Err(ClientError::Rejected(code)),
            _ => Err(ClientError::Unexpected),
        }
    }

    /// Pairs this device with the agent at `addr` using the code shown by the
    /// agent. Returns the agent key (to pin) and the granted role.
    ///
    /// # Errors
    /// [`ClientError::Rejected`] (`PairingClosed`, `PairingFailed`),
    /// [`ClientError::Pairing`] if the agent's confirmation does not verify.
    pub async fn pair(
        addr: impl ToSocketAddrs,
        identity: &DeviceIdentity,
        code: &PairingCode,
        client_name: &str,
    ) -> Result<(PublicKey, Role), ClientError> {
        let (mut rd, mut wr, peer) = open(addr, identity).await?;
        let (state, spake2) = ClientPairing::start(
            code,
            &identity.public_key(),
            &peer.remote_key,
            &peer.handshake_hash,
        );
        wr.write_payload(Payload::PairStart(PairStart {
            client_name: truncate_label(client_name),
            spake2,
        }))
        .await?;
        let reply = match next(&mut rd).await? {
            Payload::PairReply(r) => r,
            Payload::Error(code) => return Err(ClientError::Rejected(code)),
            _ => return Err(ClientError::Unexpected),
        };
        let confirm = state.finish(&reply.spake2, &reply.confirm)?;
        wr.write_payload(Payload::PairFinish(PairFinish { confirm }))
            .await?;
        match next(&mut rd).await? {
            Payload::Paired { role } => Ok((peer.remote_key, role)),
            Payload::Error(code) => Err(ClientError::Rejected(code)),
            _ => Err(ClientError::Unexpected),
        }
    }

    /// Host description received in `Welcome`.
    pub fn host(&self) -> &HostInfo {
        &self.host
    }

    /// Role granted to this device.
    pub fn role(&self) -> Role {
        self.role
    }

    /// The agent's static key.
    pub fn agent_key(&self) -> PublicKey {
        self.agent_key
    }

    /// Starts (or retunes) the metrics stream.
    ///
    /// # Errors
    /// Transport errors.
    pub async fn subscribe(&mut self, interval: Duration) -> Result<(), ClientError> {
        let interval_ms = u32::try_from(interval.as_millis()).unwrap_or(u32::MAX);
        self.wr
            .write_payload(Payload::Subscribe(Subscribe { interval_ms }))
            .await?;
        Ok(())
    }

    /// Waits for the next snapshot, answering keep-alives.
    ///
    /// # Errors
    /// Transport errors, or [`ClientError::Rejected`] if the agent sends an error.
    pub async fn next_metrics(&mut self) -> Result<MetricsSnapshot, ClientError> {
        loop {
            match self.rd.read_envelope().await?.payload {
                Payload::Metrics(m) => return Ok(*m),
                Payload::Pong { .. } => {}
                Payload::Ping { nonce } => {
                    self.wr.write_payload(Payload::Pong { nonce }).await?;
                }
                Payload::Error(code) => return Err(ClientError::Rejected(code)),
                _ => return Err(ClientError::Unexpected),
            }
        }
    }

    /// Sends a raw payload (tests and tools).
    ///
    /// # Errors
    /// Transport errors.
    pub async fn send(&mut self, payload: Payload) -> Result<(), ClientError> {
        Ok(self.wr.write_payload(payload).await?)
    }

    /// Receives a raw payload (tests and tools).
    ///
    /// # Errors
    /// Transport errors or timeout.
    pub async fn recv(&mut self) -> Result<Payload, ClientError> {
        next(&mut self.rd).await
    }
}
