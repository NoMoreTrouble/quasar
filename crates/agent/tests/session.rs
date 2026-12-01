//! End-to-end tests against a real agent (Noise XX on loopback, fake metrics).
//!
//! Covers the negative security tests required by the threat model (§5):
//! unpaired device rejected, pairing (wrong code, closed window, single use,
//! attempt limit), live revocation, pinned-key mismatch, replay and tampering
//! via a man-in-the-middle proxy, plaintext clients, timeouts, limits.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // test code

use std::net::SocketAddr;
use std::time::Duration;

use quasar_agent::client::{Client, ClientError};
use quasar_agent::collector::MetricsSource;
use quasar_agent::server::{self, ServerConfig, ServerError};
use quasar_core::auth::Role;
use quasar_core::metrics::{CpuMetrics, HostInfo, MemoryMetrics, MetricsSnapshot};
use quasar_core::protocol::{ErrorCode, Payload, Welcome};
use quasar_security::DeviceIdentity;
use quasar_security::pairing::PairingCode;
use quasar_security::store::{PairingWindow, PeerStore, StatePaths};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;
use tokio::time::timeout;

struct FakeSource {
    n: u64,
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

struct TestAgent {
    addr: SocketAddr,
    paths: StatePaths,
    agent_key: quasar_security::PublicKey,
    _dir: tempfile::TempDir,
    stop: Option<oneshot::Sender<()>>,
    task: tokio::task::JoinHandle<Result<(), ServerError>>,
}

impl TestAgent {
    /// Starts an agent; `paired` devices are written to its peer store first.
    async fn start(config: ServerConfig, paired: &[(&DeviceIdentity, Role)]) -> Self {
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

    fn open_window(&self, role: Role) -> PairingCode {
        let (w, code) = PairingWindow::open(role, 2).unwrap();
        w.save(&self.paths.pairing()).unwrap();
        code
    }

    async fn stop(mut self) {
        let _ = self.stop.take().unwrap().send(());
        timeout(Duration::from_secs(5), self.task)
            .await
            .expect("agent did not stop")
            .unwrap()
            .unwrap();
    }
}

fn fast_config() -> ServerConfig {
    ServerConfig {
        sample_interval: Duration::from_millis(50),
        handshake_timeout: Duration::from_millis(500),
        idle_timeout: Duration::from_millis(800),
        ..ServerConfig::default()
    }
}

const WAIT: Duration = Duration::from_secs(5);

fn id() -> DeviceIdentity {
    DeviceIdentity::generate().unwrap()
}

#[tokio::test]
async fn paired_device_gets_welcome_role_and_metrics() {
    let me = id();
    let agent = TestAgent::start(fast_config(), &[(&me, Role::Operator)]).await;
    let mut c = Client::connect(agent.addr, &me, Some(agent.agent_key), "t")
        .await
        .unwrap();
    assert_eq!(c.host().hostname, "fake-host");
    assert_eq!(c.role(), Role::Operator);
    assert_eq!(c.agent_key(), agent.agent_key);
    c.subscribe(Duration::from_millis(1)).await.unwrap();
    let mut last = 0;
    for _ in 0..3 {
        let m = timeout(WAIT, c.next_metrics()).await.unwrap().unwrap();
        assert!(m.timestamp_ms > last);
        last = m.timestamp_ms;
    }
    c.send(Payload::Ping { nonce: 9 }).await.unwrap();
    loop {
        match c.recv().await.unwrap() {
            Payload::Pong { nonce } => {
                assert_eq!(nonce, 9);
                break;
            }
            Payload::Metrics(_) => {}
            other => panic!("unexpected {other:?}"),
        }
    }
    agent.stop().await;
}

#[tokio::test]
async fn unpaired_device_is_rejected() {
    let agent = TestAgent::start(fast_config(), &[]).await;
    match Client::connect(agent.addr, &id(), None, "intruder").await {
        Err(ClientError::Rejected(ErrorCode::NotPaired)) => {}
        Err(e) => panic!("unexpected error {e}"),
        Ok(_) => panic!("unpaired device must be rejected"),
    }
    agent.stop().await;
}

#[tokio::test]
async fn pinned_key_mismatch_is_detected() {
    let me = id();
    let agent = TestAgent::start(fast_config(), &[(&me, Role::Viewer)]).await;
    let impostor_key = id().public_key();
    match Client::connect(agent.addr, &me, Some(impostor_key), "t").await {
        Err(ClientError::AgentKeyMismatch { .. }) => {}
        Err(e) => panic!("unexpected error {e}"),
        Ok(_) => panic!("must detect the key mismatch"),
    }
    agent.stop().await;
}

#[tokio::test]
async fn pairing_with_the_right_code_then_connect() {
    let agent = TestAgent::start(fast_config(), &[]).await;
    let code = agent.open_window(Role::Admin);
    let me = id();
    let (key, role) = Client::pair(agent.addr, &me, &code, "new-laptop")
        .await
        .unwrap();
    assert_eq!(key, agent.agent_key);
    assert_eq!(role, Role::Admin);
    // Persisted with name and role; the window is closed (single use).
    let store = PeerStore::load(&agent.paths.peers()).unwrap();
    let peer = store.get(&me.public_key()).unwrap();
    assert_eq!((peer.name.as_str(), peer.role), ("new-laptop", Role::Admin));
    assert!(!agent.paths.pairing().exists());
    let c = Client::connect(agent.addr, &me, Some(key), "new-laptop")
        .await
        .unwrap();
    assert_eq!(c.role(), Role::Admin);
    agent.stop().await;
}

#[tokio::test]
async fn pairing_code_is_single_use() {
    let agent = TestAgent::start(fast_config(), &[]).await;
    let code = agent.open_window(Role::Viewer);
    Client::pair(agent.addr, &id(), &code, "first")
        .await
        .unwrap();
    match Client::pair(agent.addr, &id(), &code, "second").await {
        Err(ClientError::Rejected(ErrorCode::PairingClosed)) => {}
        other => panic!("reusing a code must fail, got {:?}", other.map(|_| ())),
    }
    agent.stop().await;
}

#[tokio::test]
async fn pairing_without_window_is_refused() {
    let agent = TestAgent::start(fast_config(), &[]).await;
    let code = PairingCode::parse("123456").unwrap();
    match Client::pair(agent.addr, &id(), &code, "x").await {
        Err(ClientError::Rejected(ErrorCode::PairingClosed)) => {}
        other => panic!("expected PairingClosed, got {:?}", other.map(|_| ())),
    }
    agent.stop().await;
}

#[tokio::test]
async fn wrong_code_fails_and_window_closes_after_five_attempts() {
    let agent = TestAgent::start(fast_config(), &[]).await;
    let right = agent.open_window(Role::Admin);
    let wrong = PairingCode::parse(if right.as_str() == "000000" {
        "111111"
    } else {
        "000000"
    })
    .unwrap();
    for attempt in 1..=5 {
        let r = Client::pair(agent.addr, &id(), &wrong, "attacker").await;
        // The client detects the wrong agent confirmation itself.
        assert!(
            matches!(r, Err(ClientError::Pairing(_))),
            "attempt {attempt}: {:?}",
            r.map(|_| ())
        );
        // Let the agent notice the abandoned exchange.
        tokio::time::sleep(Duration::from_millis(600)).await;
    }
    assert!(
        !agent.paths.pairing().exists(),
        "window must close after 5 failures"
    );
    match Client::pair(agent.addr, &id(), &right, "late").await {
        Err(ClientError::Rejected(ErrorCode::PairingClosed)) => {}
        other => panic!("expected PairingClosed, got {:?}", other.map(|_| ())),
    }
    assert_eq!(
        PeerStore::load(&agent.paths.peers()).unwrap().peers.len(),
        0
    );
    agent.stop().await;
}

#[tokio::test]
async fn revocation_closes_the_running_session() {
    let me = id();
    let agent = TestAgent::start(fast_config(), &[(&me, Role::Viewer)]).await;
    let mut c = Client::connect(agent.addr, &me, Some(agent.agent_key), "t")
        .await
        .unwrap();
    c.subscribe(Duration::from_millis(250)).await.unwrap();
    timeout(WAIT, c.next_metrics()).await.unwrap().unwrap();
    // Revoke as `quasar-agent peers revoke` would (edit the file).
    tokio::time::sleep(Duration::from_millis(20)).await; // distinct mtime
    let mut store = PeerStore::load(&agent.paths.peers()).unwrap();
    store.remove(&me.public_key());
    store.save(&agent.paths.peers()).unwrap();
    let end = timeout(WAIT, async {
        loop {
            match c.next_metrics().await {
                Ok(_) => {}
                Err(e) => return e,
            }
        }
    })
    .await
    .unwrap();
    assert!(
        matches!(end, ClientError::Rejected(ErrorCode::NotPaired)),
        "{end}"
    );
    // And it cannot come back.
    assert!(
        Client::connect(agent.addr, &me, Some(agent.agent_key), "t")
            .await
            .is_err()
    );
    agent.stop().await;
}

#[tokio::test]
async fn unexpected_messages_are_answered_then_limited() {
    let me = id();
    let config = ServerConfig {
        max_violations: 2,
        ..fast_config()
    };
    let agent = TestAgent::start(config, &[(&me, Role::Viewer)]).await;
    let mut c = Client::connect(agent.addr, &me, None, "t").await.unwrap();
    let welcome = Payload::Welcome(Welcome {
        host: FakeSource { n: 0 }.host_info(),
        role: Role::Admin,
    });
    for _ in 0..2 {
        c.send(welcome.clone()).await.unwrap();
        assert_eq!(
            c.recv().await.unwrap(),
            Payload::Error(ErrorCode::UnexpectedMessage)
        );
    }
    c.send(welcome).await.unwrap();
    assert!(
        c.recv().await.is_err(),
        "third violation must close the session"
    );
    agent.stop().await;
}

#[tokio::test]
async fn idle_unsubscribed_session_is_closed() {
    let me = id();
    let agent = TestAgent::start(fast_config(), &[(&me, Role::Viewer)]).await;
    let mut c = Client::connect(agent.addr, &me, None, "t").await.unwrap();
    assert_eq!(
        timeout(WAIT, c.recv()).await.unwrap().unwrap(),
        Payload::Error(ErrorCode::Timeout)
    );
    agent.stop().await;
}

#[tokio::test]
async fn plaintext_and_silent_clients_are_dropped() {
    let agent = TestAgent::start(fast_config(), &[]).await;
    // A v0 plaintext Hello-like frame: not a Noise handshake.
    let mut s = TcpStream::connect(agent.addr).await.unwrap();
    s.write_all(&[0x00, 0x03, 0x00, 0x02, 0x00]).await.unwrap();
    let mut buf = [0u8; 64];
    let n = timeout(WAIT, s.read(&mut buf)).await.unwrap().unwrap_or(0);
    // The agent may answer with the Noise reply to a valid-looking `e` or close,
    // but never with application data; with a 3-byte "key" it must close.
    assert_eq!(n, 0, "agent must close a plaintext connection");
    // Silent client: dropped after the handshake timeout.
    let mut silent = TcpStream::connect(agent.addr).await.unwrap();
    let n = timeout(WAIT, silent.read(&mut buf))
        .await
        .unwrap()
        .unwrap_or(0);
    assert_eq!(n, 0);
    agent.stop().await;
}

#[tokio::test]
async fn connection_limit() {
    let me = id();
    let config = ServerConfig {
        max_connections: 1,
        ..fast_config()
    };
    let agent = TestAgent::start(config, &[(&me, Role::Viewer)]).await;
    let mut first = Client::connect(agent.addr, &me, None, "first")
        .await
        .unwrap();
    first.subscribe(Duration::from_millis(250)).await.unwrap();
    assert!(
        Client::connect(agent.addr, &me, None, "second")
            .await
            .is_err()
    );
    agent.stop().await;
}

/// Man-in-the-middle proxy that forwards everything but applies `mangle` to
/// client→agent messages after the 2 client handshake messages.
async fn mitm_proxy(target: SocketAddr, mangle: fn(usize, Vec<u8>) -> Vec<Vec<u8>>) -> SocketAddr {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move {
        let (client, _) = l.accept().await.unwrap();
        let server = TcpStream::connect(target).await.unwrap();
        let (mut cr, mut cw) = client.into_split();
        let (mut sr, mut sw) = server.into_split();
        tokio::spawn(async move {
            let _ = tokio::io::copy(&mut sr, &mut cw).await;
        });
        let mut index = 0usize;
        loop {
            let mut len = [0u8; 2];
            if cr.read_exact(&mut len).await.is_err() {
                break;
            }
            let mut body = vec![0u8; usize::from(u16::from_be_bytes(len))];
            if cr.read_exact(&mut body).await.is_err() {
                break;
            }
            let mut msg = len.to_vec();
            msg.extend_from_slice(&body);
            let out = if index < 2 {
                vec![msg]
            } else {
                mangle(index - 2, msg)
            };
            index += 1;
            for m in out {
                if sw.write_all(&m).await.is_err() {
                    return;
                }
            }
        }
    });
    addr
}

async fn expect_session_killed(proxy: SocketAddr, me: &DeviceIdentity) {
    // Hello passes (message 0); the mangled message comes next.
    let mut c = Client::connect(proxy, me, None, "t").await.unwrap();
    c.send(Payload::Ping { nonce: 1 }).await.unwrap();
    let r = timeout(WAIT, async {
        loop {
            match c.recv().await {
                Ok(Payload::Pong { nonce: 1 }) => {} // the original went through
                Ok(Payload::Error(ErrorCode::InvalidFrame)) | Err(_) => return true,
                Ok(other) => panic!("unexpected {other:?}"),
            }
        }
    })
    .await
    .unwrap();
    assert!(r);
}

#[tokio::test]
async fn replayed_message_kills_the_session() {
    let me = id();
    let agent = TestAgent::start(fast_config(), &[(&me, Role::Viewer)]).await;
    // Duplicate the first post-Hello message (the Ping).
    let proxy = mitm_proxy(agent.addr, |i, m| {
        if i == 1 { vec![m.clone(), m] } else { vec![m] }
    })
    .await;
    expect_session_killed(proxy, &me).await;
    agent.stop().await;
}

#[tokio::test]
async fn tampered_message_kills_the_session() {
    let me = id();
    let agent = TestAgent::start(fast_config(), &[(&me, Role::Viewer)]).await;
    let proxy = mitm_proxy(agent.addr, |i, mut m| {
        if i == 1 {
            let last = m.len() - 1;
            m[last] ^= 0x01; // flip one bit of the AEAD tag
        }
        vec![m]
    })
    .await;
    expect_session_killed(proxy, &me).await;
    agent.stop().await;
}
