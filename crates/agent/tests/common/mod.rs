//! Shared helpers for the agent end-to-end tests: a fake metrics source, a
//! fake Docker engine and a real agent on loopback with a temp state dir.
#![allow(
    dead_code,
    unreachable_pub,
    missing_docs,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic
)]

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::future::BoxFuture;
use futures_util::stream::{self, BoxStream, StreamExt};
use quasar_agent::collector::MetricsSource;
use quasar_agent::docker::{ContainerEngine, EngineError, RawContainer, RawStats};
use quasar_agent::server::{self, ServerConfig, ServerError};
use quasar_core::auth::Role;
use quasar_core::containers::{ContainerId, ContainerOp, ContainerState, LogLine};
use quasar_core::metrics::{CpuMetrics, HostInfo, MemoryMetrics, MetricsSnapshot};
use quasar_security::DeviceIdentity;
use quasar_security::pairing::PairingCode;
use quasar_security::store::{PairingWindow, PeerStore, StatePaths};
use tokio::sync::oneshot;
use tokio::time::timeout;

pub const WAIT: Duration = Duration::from_secs(5);

pub struct FakeSource {
    pub n: u64,
}

impl MetricsSource for FakeSource {
    fn host_info(&self) -> HostInfo {
        HostInfo {
            hostname: "fake-host".into(),
            os: "TestOS 1".into(),
            kernel: "1.0".into(),
            cpu_brand: "FakeCPU".into(),
            cpu_arch: "x86_64".into(),
            logical_cores: 2,
            physical_cores: Some(1),
            agent_version: "test".into(),
        }
    }

    fn sample(&mut self) -> MetricsSnapshot {
        self.n += 1;
        MetricsSnapshot {
            timestamp_ms: self.n,
            uptime_s: self.n,
            cpu: CpuMetrics {
                total_permille: 500,
                per_core_permille: vec![400, 600],
                per_core_mhz: vec![3000, 3000],
            },
            load: None,
            memory: MemoryMetrics {
                total_bytes: 100,
                used_bytes: 40,
                available_bytes: 60,
                swap_total_bytes: 0,
                swap_used_bytes: 0,
            },
            disks: vec![],
            networks: vec![],
            temperatures: vec![],
            gpus: vec![],
            processes: vec![],
        }
    }
}

pub fn cid(n: u8) -> ContainerId {
    ContainerId([n; 32])
}

/// Fake Docker: two containers ("web" running, "db" exited), records actions.
pub struct FakeEngine {
    pub containers: Mutex<Vec<RawContainer>>,
    pub actions: Mutex<Vec<(ContainerId, ContainerOp)>>,
    pub log_lines: Vec<String>,
}

impl FakeEngine {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            containers: Mutex::new(vec![
                RawContainer {
                    id: cid(1),
                    name: "web".into(),
                    image: "nginx:latest".into(),
                    state: ContainerState::Running,
                    status: "Up 2 hours".into(),
                    created: 1,
                },
                RawContainer {
                    id: cid(2),
                    name: "db".into(),
                    image: "postgres:17".into(),
                    state: ContainerState::Exited,
                    status: "Exited (0) 1 hour ago".into(),
                    created: 2,
                },
            ]),
            actions: Mutex::new(Vec::new()),
            log_lines: (0..10).map(|i| format!("line {i}")).collect(),
        })
    }

    pub fn actions(&self) -> Vec<(ContainerId, ContainerOp)> {
        self.actions.lock().unwrap().clone()
    }
}

impl ContainerEngine for FakeEngine {
    fn list(&self) -> BoxFuture<'_, Result<Vec<RawContainer>, EngineError>> {
        let list = self.containers.lock().unwrap().clone();
        Box::pin(async move { Ok(list) })
    }

    fn act(&self, id: ContainerId, op: ContainerOp) -> BoxFuture<'_, Result<(), EngineError>> {
        self.actions.lock().unwrap().push((id, op));
        let running = self
            .containers
            .lock()
            .unwrap()
            .iter()
            .any(|c| c.id == id && c.state == ContainerState::Running);
        Box::pin(async move {
            if op == ContainerOp::Remove && running {
                Err(EngineError("cannot remove a running container".into()))
            } else {
                Ok(())
            }
        })
    }

    fn logs(
        &self,
        _id: ContainerId,
        _tail: u16,
    ) -> BoxStream<'static, Result<LogLine, EngineError>> {
        let lines: Vec<Result<LogLine, EngineError>> = self
            .log_lines
            .iter()
            .map(|t| {
                Ok(LogLine {
                    stderr: false,
                    text: t.clone(),
                })
            })
            .collect();
        stream::iter(lines).chain(stream::pending()).boxed()
    }

    fn stats(&self, _id: ContainerId) -> BoxStream<'static, Result<RawStats, EngineError>> {
        let samples = (0u64..).map(|i| {
            Ok(RawStats {
                cpu_total: i * 1_000,
                system_total: i * 10_000,
                mem_usage: 64 << 20,
                mem_limit: 512 << 20,
                rx_total: i * 2_000,
                tx_total: i * 1_000,
            })
        });
        stream::iter(samples)
            .then(|s| async move {
                tokio::time::sleep(Duration::from_millis(50)).await;
                s
            })
            .boxed()
    }
}

pub struct TestAgent {
    pub addr: SocketAddr,
    pub paths: StatePaths,
    pub agent_key: quasar_security::PublicKey,
    _dir: tempfile::TempDir,
    stop: Option<oneshot::Sender<()>>,
    task: tokio::task::JoinHandle<Result<(), ServerError>>,
}

impl TestAgent {
    /// Starts an agent without Docker.
    pub async fn start(config: ServerConfig, paired: &[(&DeviceIdentity, Role)]) -> Self {
        Self::start_with(config, paired, None).await
    }

    /// Starts an agent; `paired` devices are written to its peer store first.
    pub async fn start_with(
        config: ServerConfig,
        paired: &[(&DeviceIdentity, Role)],
        engine: Option<Arc<dyn ContainerEngine>>,
    ) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let paths = StatePaths::new(dir.path());
        let mut store = PeerStore::default();
        for (id, role) in paired {
            store.insert(id.public_key(), "test-client", *role).unwrap();
        }
        store.save(&paths.peers()).unwrap();
        let identity = DeviceIdentity::generate().unwrap();
        let agent_key = identity.public_key();
        let listener = server::bind("127.0.0.1:0".parse().unwrap()).await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (stop, stopped) = oneshot::channel::<()>();
        let task = tokio::spawn(server::serve(
            listener,
            identity,
            paths.clone(),
            || FakeSource { n: 0 },
            engine,
            config,
            async {
                let _ = stopped.await;
            },
        ));
        Self {
            addr,
            paths,
            agent_key,
            _dir: dir,
            stop: Some(stop),
            task,
        }
    }

    pub fn open_window(&self, role: Role) -> PairingCode {
        let (w, code) = PairingWindow::open(role, 2).unwrap();
        w.save(&self.paths.pairing()).unwrap();
        code
    }

    pub fn audit_lines(&self) -> Vec<serde_json::Value> {
        std::fs::read_to_string(self.paths.root().join("audit.log"))
            .unwrap_or_default()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    pub async fn stop(mut self) {
        let _ = self.stop.take().unwrap().send(());
        timeout(Duration::from_secs(5), self.task)
            .await
            .expect("agent did not stop")
            .unwrap()
            .unwrap();
    }
}

pub fn fast_config() -> ServerConfig {
    ServerConfig {
        sample_interval: Duration::from_millis(50),
        handshake_timeout: Duration::from_millis(500),
        idle_timeout: Duration::from_millis(800),
        container_poll: Duration::from_millis(100),
        ..ServerConfig::default()
    }
}

pub fn id() -> DeviceIdentity {
    DeviceIdentity::generate().unwrap()
}
