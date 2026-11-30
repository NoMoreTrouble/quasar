//! Session server over the secure transport (ADR-0011).
//!
//! One blocking sampler thread publishes snapshots on a `watch` channel. Each
//! connection: LAN-only address check → Noise XX handshake → the peer's static
//! key decides everything, before any application message is parsed:
//!
//! - **paired** → `Hello` → `Welcome { role }` → optional `Subscribe` stream;
//! - **unpaired** → only the SPAKE2 pairing exchange, and only while a local
//!   pairing window is open (`quasar-agent pair`).
//!
//! The peer store is re-read when its file changes, so revocations made with
//! `quasar-agent peers revoke` apply to running sessions too.

use std::future::Future;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use quasar_core::auth::{Action, Role, authorize};
use quasar_core::metrics::{HostInfo, MetricsSnapshot};
use quasar_core::protocol::{
    ErrorCode, MAX_INTERVAL_MS, MIN_INTERVAL_MS, PairReply, Payload, Subscribe, Welcome,
};
use quasar_net::discovery::is_lan_ip;
use quasar_net::transport::{self, PeerInfo, SecureReader, SecureWriter, TransportError};
use quasar_security::pairing::AgentPairing;
use quasar_security::store::{MAX_PAIRING_FAILURES, PairingWindow, PeerStore, StatePaths};
use quasar_security::{DeviceIdentity, PublicKey};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Semaphore, mpsc, watch};
use tokio::time::{Instant, sleep_until, timeout};

use crate::audit::{AuditEvent, AuditLog};
use crate::collector::MetricsSource;
use crate::container_session::{ContainerCtx, ContainerSession, Requester};
use crate::docker::{ContainerEngine, ContainerMonitor};
use quasar_core::containers::{ActionRequest, ContainerId, ContainerList};

/// Default TCP port.
pub const DEFAULT_PORT: u16 = 7878;

/// Tunables of the server.
#[derive(Debug, Clone)]
pub struct ServerConfig {
    /// How often the sampler takes a snapshot.
    pub sample_interval: Duration,
    /// Maximum number of concurrent sessions.
    pub max_connections: usize,
    /// Time allowed for the Noise handshake and for each pairing/greeting step.
    pub handshake_timeout: Duration,
    /// An unsubscribed session silent for this long is closed.
    pub idle_timeout: Duration,
    /// Protocol violations tolerated per session before it is closed.
    pub max_violations: u32,
    /// Accept connections from non-LAN addresses (tests only; never in production).
    pub allow_non_lan: bool,
    /// How often the container list is refreshed.
    pub container_poll: Duration,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            sample_interval: Duration::from_secs(1),
            max_connections: 32,
            handshake_timeout: Duration::from_secs(5),
            idle_timeout: Duration::from_secs(120),
            max_violations: 8,
            allow_non_lan: false,
            container_poll: Duration::from_secs(2),
        }
    }
}

/// Server errors.
#[derive(Debug, thiserror::Error)]
pub enum ServerError {
    /// Socket error.
    #[error("i/o: {0}")]
    Io(#[from] std::io::Error),
    /// Invalid peer store.
    #[error("peer store: {0}")]
    Store(#[from] quasar_security::store::StoreError),
}

/// Binds the listener.
///
/// # Errors
/// Bind errors.
pub async fn bind(addr: SocketAddr) -> Result<TcpListener, ServerError> {
    Ok(TcpListener::bind(addr).await?)
}

type Snapshot = Option<Arc<MetricsSnapshot>>;

/// Paired devices, re-read when the file changes.
struct PeersCache {
    store: PeerStore,
    mtime: Option<SystemTime>,
}

/// State shared by all sessions.
struct Shared {
    identity: DeviceIdentity,
    paths: StatePaths,
    peers: Mutex<PeersCache>,
    pairing_failures: Mutex<u32>,
    host: HostInfo,
    config: ServerConfig,
    containers: ContainerCtx,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Shared {
    fn mtime(&self) -> Option<SystemTime> {
        std::fs::metadata(self.paths.peers())
            .and_then(|m| m.modified())
            .ok()
    }

    /// Current role of `key`, reloading the store if the file changed.
    fn role_of(&self, key: &PublicKey) -> Option<Role> {
        let mut cache = lock(&self.peers);
        let mtime = self.mtime();
        if mtime != cache.mtime {
            match PeerStore::load(&self.paths.peers()) {
                Ok(store) => {
                    cache.store = store;
                    cache.mtime = mtime;
                }
                Err(e) => {
                    tracing::error!(error = %e, "cannot reload peer store; keeping the previous one");
                }
            }
        }
        cache.store.get(key).map(|p| p.role)
    }

    /// Name the device gave when pairing.
    fn peer_name(&self, key: &PublicKey) -> String {
        lock(&self.peers)
            .store
            .get(key)
            .map(|p| p.name.clone())
            .unwrap_or_default()
    }

    fn add_peer(&self, key: PublicKey, name: &str, role: Role) -> Result<(), ServerError> {
        let mut cache = lock(&self.peers);
        // Start from the file, so concurrent CLI edits are not lost.
        let mut store =
            PeerStore::load(&self.paths.peers()).unwrap_or_else(|_| cache.store.clone());
        store.insert(key, name, role)?;
        store.save(&self.paths.peers())?;
        cache.store = store;
        cache.mtime = self.mtime();
        Ok(())
    }
}

/// Runs the server until `shutdown` resolves.
///
/// `make_source` is called on the sampler thread, so the source itself need
/// not be `Send`.
///
/// # Errors
/// An unreadable peer store or a fatal socket error.
pub async fn serve<S, F>(
    listener: TcpListener,
    identity: DeviceIdentity,
    paths: StatePaths,
    make_source: F,
    engine: Option<Arc<dyn ContainerEngine>>,
    config: ServerConfig,
    shutdown: impl Future<Output = ()>,
) -> Result<(), ServerError>
where
    S: MetricsSource,
    F: FnOnce() -> S + Send + 'static,
{
    let store = PeerStore::load(&paths.peers())?;
    let (metrics_tx, metrics_rx) = watch::channel::<Snapshot>(None);
    let (stop_tx, stop_rx) = watch::channel(false);
    let (host_tx, host_rx) = tokio::sync::oneshot::channel();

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
    let host = host_rx
        .await
        .map_err(|_| std::io::Error::other("sampler thread failed to start"))?;

    let mtime = std::fs::metadata(paths.peers())
        .and_then(|m| m.modified())
        .ok();
    let containers_rx =
        ContainerMonitor::spawn(engine.clone(), config.container_poll, stop_rx.clone());
    let audit = AuditLog::new(paths.root().join("audit.log"));
    let shared = Arc::new(Shared {
        peers: Mutex::new(PeersCache { store, mtime }),
        identity,
        paths,
        pairing_failures: Mutex::new(0),
        host,
        config,
        containers: ContainerCtx { engine, audit },
    });
    let permits = Arc::new(Semaphore::new(shared.config.max_connections));
    tracing::info!(
        addr = %listener.local_addr()?,
        fingerprint = %shared.identity.fingerprint(),
        "agent listening (Noise XX, LAN only)"
    );

    tokio::pin!(shutdown);
    loop {
        tokio::select! {
            () = &mut shutdown => break,
            accepted = listener.accept() => {
                let (stream, peer) = match accepted {
                    Ok(a) => a,
                    Err(e) => {
                        tracing::warn!(error = %e, "accept failed");
                        tokio::time::sleep(Duration::from_millis(100)).await;
                        continue;
                    }
                };
                if !shared.config.allow_non_lan && !is_lan_ip(peer.ip()) {
                    tracing::warn!(%peer, "refused: not a LAN address");
                    continue; // dropping the stream closes it
                }
                let Ok(permit) = Arc::clone(&permits).try_acquire_owned() else {
                    tracing::warn!(%peer, "connection limit reached");
                    continue;
                };
                let session = Session {
                    shared: Arc::clone(&shared),
                    metrics: metrics_rx.clone(),
                    containers: containers_rx.clone(),
                    stop: stop_rx.clone(),
                    peer,
                };
                tokio::spawn(async move {
                    session.run(stream).await;
                    drop(permit);
                });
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
    shared: Arc<Shared>,
    metrics: watch::Receiver<Snapshot>,
    containers: watch::Receiver<Option<Arc<ContainerList>>>,
    stop: watch::Receiver<bool>,
    peer: SocketAddr,
}

/// What to do after handling one inbound message.
enum Step {
    Continue(Option<Payload>),
    Action(ActionRequest),
    FollowLogs(ContainerId, u16),
    Close,
}

async fn reject(wr: &mut SecureWriter, code: ErrorCode, peer: SocketAddr, why: &str) {
    tracing::info!(%peer, reason = why, "session rejected");
    let _ = wr.write_payload(Payload::Error(code)).await;
}

impl Session {
    async fn run(self, stream: TcpStream) {
        let peer = self.peer;
        let within = self.shared.config.handshake_timeout;
        let (mut rd, mut wr, info) =
            match transport::accept(stream, &self.shared.identity, within).await {
                Ok(t) => t,
                Err(e) => {
                    tracing::info!(%peer, error = %e, "handshake failed");
                    return;
                }
            };
        let key = info.remote_key;
        let role = if let Some(role) = self.shared.role_of(&key) {
            role
        } else {
            match self.pair(&mut rd, &mut wr, &info).await {
                Some(role) => role,
                None => return,
            }
        };
        self.paired_session(rd, wr, key, role).await;
    }

    /// Runs the pairing exchange with an unpaired device. Returns its role on success.
    async fn pair(
        &self,
        rd: &mut SecureReader,
        wr: &mut SecureWriter,
        info: &PeerInfo,
    ) -> Option<Role> {
        let peer = self.peer;
        let within = self.shared.config.handshake_timeout;
        let Ok(Ok(first)) = timeout(within, rd.read_envelope()).await else {
            return None;
        };
        let Payload::PairStart(start) = first.payload else {
            reject(wr, ErrorCode::NotPaired, peer, "unpaired device").await;
            return None;
        };
        let window_path = self.shared.paths.pairing();
        let Some((window, code)) = PairingWindow::load_active(&window_path) else {
            reject(wr, ErrorCode::PairingClosed, peer, "no pairing window").await;
            return None;
        };
        let me = self.shared.identity.public_key();
        let Ok((pending, spake2, confirm)) = AgentPairing::respond(
            &code,
            &info.remote_key,
            &me,
            &info.handshake_hash,
            &start.spake2,
        ) else {
            self.pairing_failed(wr, "malformed pairing message").await;
            return None;
        };
        if wr
            .write_payload(Payload::PairReply(PairReply { spake2, confirm }))
            .await
            .is_err()
        {
            return None;
        }
        let Ok(Ok(finish)) = timeout(within, rd.read_envelope()).await else {
            // A client that gives up after our reply (its check of our
            // confirmation failed: wrong code) counts as a failed attempt.
            self.count_failure();
            return None;
        };
        let Payload::PairFinish(finish) = finish.payload else {
            self.pairing_failed(wr, "unexpected pairing message").await;
            return None;
        };
        if pending.verify(&finish.confirm).is_err() {
            self.pairing_failed(wr, "wrong code or confirmation").await;
            return None;
        }
        // Success: the code is single-use.
        PairingWindow::close(&window_path);
        *lock(&self.shared.pairing_failures) = 0;
        if let Err(e) = self
            .shared
            .add_peer(info.remote_key, &start.client_name, window.role)
        {
            tracing::error!(error = %e, "cannot save the new peer");
            let _ = wr
                .write_payload(Payload::Error(ErrorCode::PairingFailed))
                .await;
            return None;
        }
        let fp = info.remote_key.fingerprint().to_string();
        self.shared.containers.audit.record(&AuditEvent {
            ts: quasar_security::store::now_unix(),
            device: &fp,
            name: &start.client_name,
            role: window.role.as_str(),
            event: "device.paired",
            target: None,
            outcome: "ok",
        });
        wr.write_payload(Payload::Paired { role: window.role })
            .await
            .ok()
            .map(|()| window.role)
    }

    fn count_failure(&self) {
        let mut failures = lock(&self.shared.pairing_failures);
        *failures += 1;
        if *failures >= MAX_PAIRING_FAILURES {
            PairingWindow::close(&self.shared.paths.pairing());
            *failures = 0;
            tracing::warn!("too many failed pairing attempts: pairing window closed");
        }
    }

    async fn pairing_failed(&self, wr: &mut SecureWriter, why: &str) {
        self.count_failure();
        reject(wr, ErrorCode::PairingFailed, self.peer, why).await;
    }

    async fn greet(&self, rd: &mut SecureReader, wr: &mut SecureWriter, role: Role) -> bool {
        let peer = self.peer;
        let within = self.shared.config.handshake_timeout;
        match timeout(within, rd.read_envelope()).await {
            Ok(Ok(env)) => {
                let Payload::Hello(h) = env.payload else {
                    reject(wr, ErrorCode::HelloRequired, peer, "no hello").await;
                    return false;
                };
                tracing::info!(%peer, client = %h.client_name, role = role.as_str(), "session started");
            }
            Ok(Err(TransportError::Codec(_))) => {
                reject(wr, ErrorCode::InvalidFrame, peer, "invalid frame").await;
                return false;
            }
            Ok(Err(_)) => return false,
            Err(_) => {
                reject(wr, ErrorCode::Timeout, peer, "hello timeout").await;
                return false;
            }
        }
        let welcome = Payload::Welcome(Welcome {
            host: self.shared.host.clone(),
            role,
        });
        wr.write_payload(welcome).await.is_ok()
    }

    /// Handles one inbound frame; returns `false` when the session must end.
    async fn handle_inbound(
        &mut self,
        msg: Option<Result<quasar_core::protocol::Envelope, TransportError>>,
        state: &mut SessionState,
        csess: &mut ContainerSession,
        cfg: &ServerConfig,
        who: &Who<'_>,
        wr: &mut SecureWriter,
    ) -> bool {
        let peer = self.peer;
        let step = match msg {
            None | Some(Err(TransportError::Closed | TransportError::Io(_))) => Step::Close,
            Some(Err(e)) => {
                tracing::info!(%peer, error = %e, "invalid or tampered frame");
                let _ = wr
                    .write_payload(Payload::Error(ErrorCode::InvalidFrame))
                    .await;
                Step::Close
            }
            Some(Ok(env)) => state.on_message(
                &env.payload,
                &mut self.metrics,
                &mut self.containers,
                csess,
                cfg,
                peer,
            ),
        };
        let requester = Requester {
            device: who.device,
            name: who.name,
            role: state.role,
        };
        let reply = match step {
            Step::Close => return false,
            Step::Continue(reply) => reply,
            Step::Action(req) => Some(
                csess
                    .action(req, &requester, &self.shared.containers, &self.containers)
                    .await,
            ),
            Step::FollowLogs(id, tail) => csess.follow_logs(
                id,
                tail,
                &requester,
                &self.shared.containers,
                &self.containers,
            ),
        };
        match reply {
            Some(p) => wr.write_payload(p).await.is_ok(),
            None => true,
        }
    }

    async fn paired_session(
        mut self,
        mut rd: SecureReader,
        mut wr: SecureWriter,
        key: PublicKey,
        role: Role,
    ) {
        let peer = self.peer;
        if !self.greet(&mut rd, &mut wr, role).await {
            return;
        }
        let cfg = self.shared.config.clone();

        // Reads are not cancel-safe: they run in their own task and arrive
        // through a channel that `select!` can poll safely.
        let (in_tx, mut in_rx) = mpsc::channel(8);
        let reader = tokio::spawn(async move {
            loop {
                let r = rd.read_envelope().await;
                let last = r.is_err();
                if in_tx.send(r).await.is_err() || last {
                    break;
                }
            }
        });

        let mut state = SessionState {
            role,
            subscription: None,
            last_sent: None,
            violations: 0,
        };
        let (log_tx, mut log_rx) = mpsc::channel::<Payload>(4);
        let mut csess = ContainerSession::new(log_tx);
        let device = key.fingerprint().to_string();
        let name = self.shared.peer_name(&key);
        let mut idle_deadline = Instant::now() + cfg.idle_timeout;
        let mut containers_open = true;
        loop {
            let idle = state.subscription.is_none() && !csess.watching();
            tokio::select! {
                _ = self.stop.changed() => break,
                () = sleep_until(idle_deadline), if idle => {
                    let _ = wr.write_payload(Payload::Error(ErrorCode::Timeout)).await;
                    tracing::info!(%peer, "idle session closed");
                    break;
                }
                msg = in_rx.recv() => {
                    idle_deadline = Instant::now() + cfg.idle_timeout;
                    let who = Who { device: &device, name: &name };
                    if !self.handle_inbound(msg, &mut state, &mut csess, &cfg, &who, &mut wr).await {
                        break;
                    }
                }
                changed = self.metrics.changed() => {
                    if changed.is_err() {
                        break;
                    }
                    // Revocation or role change made while connected.
                    let Some(current) = self.shared.role_of(&key) else {
                        let _ = wr.write_payload(Payload::Error(ErrorCode::NotPaired)).await;
                        tracing::info!(%peer, "device revoked: session closed");
                        break;
                    };
                    state.role = current;
                    if let Some(m) = state.due_metrics(&mut self.metrics, cfg.sample_interval)
                        && wr.write_payload(m).await.is_err()
                    {
                        break;
                    }
                }
                changed = self.containers.changed(), if containers_open => {
                    if changed.is_err() {
                        containers_open = false; // monitor gone: no more updates
                        continue;
                    }
                    if let Some(list) = csess.due(&mut self.containers, cfg.container_poll)
                        && wr.write_payload(list).await.is_err()
                    {
                        break;
                    }
                }
                Some(batch) = log_rx.recv() => {
                    if wr.write_payload(batch).await.is_err() {
                        break;
                    }
                }
            }
        }
        reader.abort();
        tracing::info!(%peer, "session ended");
    }
}

/// Identity of the device behind a session (for the audit log).
struct Who<'a> {
    device: &'a str,
    name: &'a str,
}

struct SessionState {
    role: Role,
    subscription: Option<Duration>,
    last_sent: Option<Instant>,
    violations: u32,
}

impl SessionState {
    fn on_message(
        &mut self,
        payload: &Payload,
        metrics: &mut watch::Receiver<Snapshot>,
        containers: &mut watch::Receiver<Option<Arc<ContainerList>>>,
        csess: &mut ContainerSession,
        cfg: &ServerConfig,
        peer: SocketAddr,
    ) -> Step {
        match payload {
            Payload::WatchContainers { interval_ms } => {
                if !authorize(self.role, Action::ReadMetrics) {
                    return Step::Continue(Some(Payload::Error(ErrorCode::Forbidden)));
                }
                let iv = effective_interval(
                    Subscribe {
                        interval_ms: *interval_ms,
                    },
                    cfg.container_poll,
                );
                Step::Continue(csess.start_watch(iv, containers))
            }
            Payload::UnwatchContainers => {
                csess.stop_watch();
                Step::Continue(None)
            }
            Payload::ContainerAction(req) => Step::Action(*req),
            Payload::FollowLogs { container, tail } => Step::FollowLogs(*container, *tail),
            Payload::StopLogs => {
                csess.stop_logs();
                Step::Continue(None)
            }
            Payload::Ping { nonce } => Step::Continue(Some(Payload::Pong { nonce: *nonce })),
            Payload::Subscribe(req) => {
                if !authorize(self.role, Action::ReadMetrics) {
                    return Step::Continue(Some(Payload::Error(ErrorCode::Forbidden)));
                }
                let iv = effective_interval(*req, cfg.sample_interval);
                tracing::debug!(%peer, interval_ms = iv.as_millis(), "subscribed");
                self.subscription = Some(iv);
                let latest = metrics.borrow_and_update().clone();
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
            _ => {
                self.violations += 1;
                if self.violations > cfg.max_violations {
                    tracing::info!(%peer, "too many protocol violations");
                    Step::Close
                } else {
                    Step::Continue(Some(Payload::Error(ErrorCode::UnexpectedMessage)))
                }
            }
        }
    }

    fn due_metrics(
        &mut self,
        metrics: &mut watch::Receiver<Snapshot>,
        sample_interval: Duration,
    ) -> Option<Payload> {
        let iv = self.subscription?;
        if self
            .last_sent
            .is_some_and(|t| t.elapsed() + sample_interval / 2 < iv)
        {
            return None;
        }
        let latest = metrics.borrow_and_update().clone()?;
        self.last_sent = Some(Instant::now());
        Some(Payload::Metrics(Box::new((*latest).clone())))
    }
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
    }
}
