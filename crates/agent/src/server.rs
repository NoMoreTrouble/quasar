//! Session server: serves metrics to clients over length-prefixed frames.
//!
//! One blocking sampler thread publishes snapshots on a `watch` channel; each
//! connection runs a small state machine (`Hello` → `Welcome` → optional
//! `Subscribe`) and forwards snapshots at the interval the client asked for.
//!
//! Defensive limits: loopback-only listening until Milestone 3, a maximum
//! number of concurrent connections, a handshake timeout, an idle timeout for
//! unsubscribed sessions, a cap on protocol violations per session, and the
//! frame limits enforced by `quasar-core`.

use std::future::Future;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use quasar_core::metrics::{HostInfo, MetricsSnapshot};
use quasar_core::protocol::{
    ErrorCode, MAX_INTERVAL_MS, MIN_INTERVAL_MS, Payload, Subscribe, Welcome,
};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Semaphore, mpsc, watch};
use tokio::time::{Instant, sleep_until, timeout};

use crate::collector::MetricsSource;
use quasar_net::transport::{TransportError, read_envelope, write_payload};

/// Default TCP port (provisional until the transport is finalised in M3).
pub const DEFAULT_PORT: u16 = 7878;

/// Tunables of the server.
#[derive(Debug, Clone)]
pub struct ServerConfig {
    /// How often the sampler takes a snapshot.
    pub sample_interval: Duration,
    /// Maximum number of concurrent sessions.
    pub max_connections: usize,
    /// Time allowed between connect and `Hello`.
    pub handshake_timeout: Duration,
    /// An unsubscribed session silent for this long is closed.
    pub idle_timeout: Duration,
    /// Protocol violations tolerated per session before it is closed.
    pub max_violations: u32,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            sample_interval: Duration::from_secs(1),
            max_connections: 32,
            handshake_timeout: Duration::from_secs(5),
            idle_timeout: Duration::from_secs(120),
            max_violations: 8,
        }
    }
}

/// Server start-up errors.
#[derive(Debug, thiserror::Error)]
pub enum ServerError {
    /// Listening outside loopback is refused until the encrypted channel exists.
    #[error(
        "refusing to listen on {0}: until the encrypted channel (Milestone 3) only loopback \
         addresses are allowed"
    )]
    NotLoopback(SocketAddr),
    /// Socket error.
    #[error("i/o: {0}")]
    Io(#[from] std::io::Error),
}

/// Fails unless `addr` is a loopback address.
///
/// # Errors
/// [`ServerError::NotLoopback`].
pub fn ensure_loopback(addr: SocketAddr) -> Result<(), ServerError> {
    if addr.ip().is_loopback() {
        Ok(())
    } else {
        Err(ServerError::NotLoopback(addr))
    }
}

/// Binds a listener after checking the address policy.
///
/// # Errors
/// [`ServerError::NotLoopback`] or a bind error.
pub async fn bind(addr: SocketAddr) -> Result<TcpListener, ServerError> {
    ensure_loopback(addr)?;
    Ok(TcpListener::bind(addr).await?)
}

type Snapshot = Option<Arc<MetricsSnapshot>>;

/// Runs the server until `shutdown` resolves.
///
/// `make_source` is called on the sampler thread, so the source itself need
/// not be `Send`.
///
/// # Errors
/// [`ServerError::NotLoopback`] if the listener is not bound to loopback
/// (checked again here as defence in depth), or a fatal socket error.
pub async fn serve<S, F>(
    listener: TcpListener,
    make_source: F,
    config: ServerConfig,
    shutdown: impl Future<Output = ()>,
) -> Result<(), ServerError>
where
    S: MetricsSource,
    F: FnOnce() -> S + Send + 'static,
{
    ensure_loopback(listener.local_addr()?)?;
    let (metrics_tx, metrics_rx) = watch::channel::<Snapshot>(None);
    let (stop_tx, stop_rx) = watch::channel(false);
    let (host_tx, host_rx) = tokio::sync::oneshot::channel();

    // Sampler thread: exits when the server stops (stop flag) or every
    // receiver is gone.
    let interval = config.sample_interval;
    let sampler_stop = stop_rx.clone();
    std::thread::Builder::new()
        .name("quasar-sampler".into())
        .spawn(move || {
            let mut source = make_source();
            if host_tx.send(source.host_info()).is_err() {
                return;
            }
            loop {
                std::thread::sleep(interval);
                if *sampler_stop.borrow() {
                    break;
                }
                let snap = source.sample();
                if let Err(e) = snap.validate() {
                    tracing::error!(error = %e, "collector produced an invalid snapshot; dropped");
                    continue;
                }
                if metrics_tx.send(Some(Arc::new(snap))).is_err() {
                    break;
                }
            }
        })?;

    let host = Arc::new(
        host_rx
            .await
            .map_err(|_| std::io::Error::other("sampler thread failed to start"))?,
    );
    let permits = Arc::new(Semaphore::new(config.max_connections));
    let config = Arc::new(config);
    tracing::info!(addr = %listener.local_addr()?, "agent listening (loopback only)");

    tokio::pin!(shutdown);
    loop {
        tokio::select! {
            () = &mut shutdown => break,
            accepted = listener.accept() => {
                let (stream, peer) = match accepted {
                    Ok(a) => a,
                    Err(e) => {
                        // e.g. EMFILE: back off instead of spinning.
                        tracing::warn!(error = %e, "accept failed");
                        tokio::time::sleep(Duration::from_millis(100)).await;
                        continue;
                    }
                };
                if let Ok(permit) = Arc::clone(&permits).try_acquire_owned() {
                    let session = Session::new(
                        Arc::clone(&host),
                        metrics_rx.clone(),
                        stop_rx.clone(),
                        Arc::clone(&config),
                        peer,
                    );
                    tokio::spawn(async move {
                        session.run(stream).await;
                        drop(permit);
                    });
                } else {
                    tracing::warn!(%peer, "connection limit reached");
                    tokio::spawn(async move {
                        let (_, mut wr) = stream.into_split();
                        let _ = write_payload(&mut wr, Payload::Error(ErrorCode::TooManyConnections)).await;
                    });
                }
            }
        }
    }
    let _ = stop_tx.send(true);
    tracing::info!("agent stopped");
    Ok(())
}

/// Effective interval for a subscription request.
fn effective_interval(req: Subscribe, sample_interval: Duration) -> Duration {
    let ms = req.interval_ms.clamp(MIN_INTERVAL_MS, MAX_INTERVAL_MS);
    Duration::from_millis(u64::from(ms)).max(sample_interval)
}

struct Session {
    host: Arc<HostInfo>,
    metrics: watch::Receiver<Snapshot>,
    stop: watch::Receiver<bool>,
    config: Arc<ServerConfig>,
    peer: SocketAddr,
    subscription: Option<Duration>,
    last_sent: Option<Instant>,
    violations: u32,
}

/// What to do after handling one inbound message.
enum Step {
    /// Keep the session, optionally sending a reply.
    Continue(Option<Payload>),
    /// Close the session.
    Close,
}

impl Session {
    fn new(
        host: Arc<HostInfo>,
        metrics: watch::Receiver<Snapshot>,
        stop: watch::Receiver<bool>,
        config: Arc<ServerConfig>,
        peer: SocketAddr,
    ) -> Self {
        Self {
            host,
            metrics,
            stop,
            config,
            peer,
            subscription: None,
            last_sent: None,
            violations: 0,
        }
    }

    async fn run(mut self, stream: TcpStream) {
        let peer = self.peer;
        let (mut rd, mut wr) = stream.into_split();
        if !self.handshake(&mut rd, &mut wr).await {
            return;
        }

        // Reads are not cancel-safe, so they run in their own task and are
        // delivered through a channel that `select!` can poll safely.
        let (in_tx, mut in_rx) = mpsc::channel(8);
        let reader = tokio::spawn(async move {
            loop {
                let r = read_envelope(&mut rd).await;
                let last = r.is_err();
                if in_tx.send(r).await.is_err() || last {
                    break;
                }
            }
        });

        let mut idle_deadline = Instant::now() + self.config.idle_timeout;
        loop {
            tokio::select! {
                _ = self.stop.changed() => break,
                () = sleep_until(idle_deadline), if self.subscription.is_none() => {
                    let _ = write_payload(&mut wr, Payload::Error(ErrorCode::Timeout)).await;
                    tracing::info!(%peer, "idle session closed");
                    break;
                }
                msg = in_rx.recv() => {
                    idle_deadline = Instant::now() + self.config.idle_timeout;
                    let step = match msg {
                        None | Some(Err(TransportError::Closed | TransportError::Io(_))) => Step::Close,
                        Some(Err(TransportError::Codec(e))) => {
                            tracing::debug!(%peer, error = %e, "invalid frame");
                            let _ = write_payload(&mut wr, Payload::Error(ErrorCode::InvalidFrame)).await;
                            Step::Close
                        }
                        Some(Ok(env)) => self.on_message(&env.payload),
                    };
                    match step {
                        Step::Close => break,
                        Step::Continue(Some(reply)) => {
                            if write_payload(&mut wr, reply).await.is_err() {
                                break;
                            }
                        }
                        Step::Continue(None) => {}
                    }
                }
                changed = self.metrics.changed() => {
                    if changed.is_err() {
                        break;
                    }
                    if let Some(m) = self.due_metrics()
                        && write_payload(&mut wr, m).await.is_err()
                    {
                        break;
                    }
                }
            }
        }
        reader.abort();
        tracing::info!(%peer, "session ended");
    }

    /// The very first frame must be `Hello`, within the handshake timeout.
    /// Returns `false` if the session must end.
    async fn handshake(&self, rd: &mut OwnedReadHalf, wr: &mut OwnedWriteHalf) -> bool {
        let peer = self.peer;
        let hello = match timeout(self.config.handshake_timeout, read_envelope(rd)).await {
            Err(_) => {
                reject(wr, ErrorCode::Timeout, peer, "handshake timeout").await;
                return false;
            }
            Ok(Err(TransportError::Codec(e))) => {
                tracing::debug!(%peer, error = %e, "invalid first frame");
                reject(wr, ErrorCode::InvalidFrame, peer, "invalid frame").await;
                return false;
            }
            Ok(Err(_)) => return false,
            Ok(Ok(env)) => {
                let Payload::Hello(h) = env.payload else {
                    reject(wr, ErrorCode::HelloRequired, peer, "no hello").await;
                    return false;
                };
                h
            }
        };
        tracing::info!(%peer, client = %hello.client_name, "session started");
        let welcome = Payload::Welcome(Welcome {
            host: (*self.host).clone(),
        });
        write_payload(wr, welcome).await.is_ok()
    }

    /// Session state machine for one valid inbound message.
    fn on_message(&mut self, payload: &Payload) -> Step {
        let peer = self.peer;
        match payload {
            Payload::Ping { nonce } => Step::Continue(Some(Payload::Pong { nonce: *nonce })),
            Payload::Subscribe(req) => {
                let iv = effective_interval(*req, self.config.sample_interval);
                tracing::debug!(%peer, interval_ms = iv.as_millis(), "subscribed");
                self.subscription = Some(iv);
                // Send the latest snapshot right away, if any.
                let latest = self.metrics.borrow_and_update().clone();
                self.last_sent = latest.as_ref().map(|_| Instant::now());
                Step::Continue(latest.map(|s| Payload::Metrics(Box::new((*s).clone()))))
            }
            Payload::Unsubscribe => {
                self.subscription = None;
                Step::Continue(None)
            }
            Payload::Error(code) => {
                tracing::info!(%peer, ?code, "client reported an error");
                Step::Close
            }
            Payload::Pong { .. } => Step::Continue(None),
            Payload::Hello(_) | Payload::Welcome(_) | Payload::Metrics(_) => {
                self.violations += 1;
                if self.violations > self.config.max_violations {
                    tracing::info!(%peer, "too many protocol violations");
                    Step::Close
                } else {
                    Step::Continue(Some(Payload::Error(ErrorCode::UnexpectedMessage)))
                }
            }
        }
    }

    /// The latest snapshot, if subscribed and the interval has elapsed.
    fn due_metrics(&mut self) -> Option<Payload> {
        let iv = self.subscription?;
        let half_tick = self.config.sample_interval / 2;
        if self.last_sent.is_some_and(|t| t.elapsed() + half_tick < iv) {
            return None;
        }
        let latest = self.metrics.borrow_and_update().clone()?;
        self.last_sent = Some(Instant::now());
        Some(Payload::Metrics(Box::new((*latest).clone())))
    }
}

async fn reject(wr: &mut OwnedWriteHalf, code: ErrorCode, peer: SocketAddr, why: &str) {
    tracing::info!(%peer, reason = why, "session rejected");
    let _ = write_payload(wr, Payload::Error(code)).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interval_is_clamped() {
        let tick = Duration::from_secs(1);
        let iv = |ms| effective_interval(Subscribe { interval_ms: ms }, tick);
        assert_eq!(iv(0), tick);
        assert_eq!(iv(5_000), Duration::from_secs(5));
        assert_eq!(
            iv(u32::MAX),
            Duration::from_millis(u64::from(MAX_INTERVAL_MS))
        );
        let fast = Duration::from_millis(10);
        assert_eq!(
            effective_interval(Subscribe { interval_ms: 0 }, fast),
            Duration::from_millis(u64::from(MIN_INTERVAL_MS))
        );
    }

    #[test]
    fn loopback_policy() {
        assert!(ensure_loopback("127.0.0.1:1".parse().unwrap()).is_ok());
        assert!(ensure_loopback("[::1]:1".parse().unwrap()).is_ok());
        assert!(ensure_loopback("0.0.0.0:1".parse().unwrap()).is_err());
        assert!(ensure_loopback("192.168.1.10:1".parse().unwrap()).is_err());
        assert!(ensure_loopback("[::]:1".parse().unwrap()).is_err());
    }
}
