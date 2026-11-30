//! End-to-end session tests against a real server on loopback with a fake
//! metrics source. Includes the negative security tests required by the
//! threat model (§5): malformed/oversize frames, protocol violations,
//! timeouts, connection limits and the loopback-only policy.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // test code

use std::net::SocketAddr;
use std::time::Duration;

use quasar_agent::client::{Client, ClientError};
use quasar_agent::collector::MetricsSource;
use quasar_agent::server::{self, ServerConfig, ServerError};
use quasar_agent::transport::{TransportError, read_envelope, write_payload};
use quasar_core::metrics::{CpuMetrics, HostInfo, MemoryMetrics, MetricsSnapshot};
use quasar_core::protocol::{
    Envelope, ErrorCode, Hello, LEN_PREFIX, Payload, Subscribe, Welcome, encode_prefixed,
};
use tokio::io::AsyncWriteExt;
use tokio::net::TcpStream;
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

struct TestServer {
    addr: SocketAddr,
    stop: Option<oneshot::Sender<()>>,
    task: tokio::task::JoinHandle<Result<(), ServerError>>,
}

impl TestServer {
    async fn start(config: ServerConfig) -> Self {
        let listener = server::bind("127.0.0.1:0".parse().unwrap()).await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (stop, stopped) = oneshot::channel::<()>();
        let task = tokio::spawn(server::serve(
            listener,
            || FakeSource { n: 0 },
            config,
            async {
                let _ = stopped.await;
            },
        ));
        Self {
            addr,
            stop: Some(stop),
            task,
        }
    }

    async fn stop(mut self) {
        let _ = self.stop.take().unwrap().send(());
        timeout(Duration::from_secs(5), self.task)
            .await
            .expect("server did not stop")
            .unwrap()
            .unwrap();
    }
}

fn fast_config() -> ServerConfig {
    ServerConfig {
        sample_interval: Duration::from_millis(50),
        handshake_timeout: Duration::from_millis(300),
        idle_timeout: Duration::from_millis(500),
        ..ServerConfig::default()
    }
}

const WAIT: Duration = Duration::from_secs(5);

async fn raw_hello(addr: SocketAddr) -> TcpStream {
    let mut s = TcpStream::connect(addr).await.unwrap();
    write_payload(
        &mut s,
        Payload::Hello(Hello {
            client_name: "raw".into(),
        }),
    )
    .await
    .unwrap();
    let env = timeout(WAIT, read_envelope(&mut s)).await.unwrap().unwrap();
    assert!(matches!(env.payload, Payload::Welcome(_)));
    s
}

async fn expect_error_then_close(s: &mut TcpStream, code: ErrorCode) {
    let env = timeout(WAIT, read_envelope(s)).await.unwrap().unwrap();
    assert_eq!(env.payload, Payload::Error(code));
    let next = timeout(WAIT, read_envelope(s)).await.unwrap();
    assert!(
        matches!(next, Err(TransportError::Closed | TransportError::Io(_))),
        "connection should be closed, got {next:?}"
    );
}

#[tokio::test]
async fn hello_welcome_and_metrics_stream() {
    let srv = TestServer::start(fast_config()).await;
    let mut c = Client::connect(srv.addr, "test").await.unwrap();
    assert_eq!(c.host().hostname, "fake-host");

    // Requests below the minimum are clamped (250 ms), so 3 samples take ~0.5 s+.
    c.subscribe(Duration::from_millis(1)).await.unwrap();
    let mut last = 0;
    for _ in 0..3 {
        let m = timeout(WAIT, c.next_metrics()).await.unwrap().unwrap();
        assert!(m.timestamp_ms > last, "samples must be fresh");
        last = m.timestamp_ms;
    }
    srv.stop().await;
}

#[tokio::test]
async fn ping_pong_and_unsubscribe() {
    let srv = TestServer::start(fast_config()).await;
    let mut s = raw_hello(srv.addr).await;
    write_payload(&mut s, Payload::Ping { nonce: 77 })
        .await
        .unwrap();
    let env = timeout(WAIT, read_envelope(&mut s)).await.unwrap().unwrap();
    assert_eq!(env.payload, Payload::Pong { nonce: 77 });

    write_payload(&mut s, Payload::Subscribe(Subscribe { interval_ms: 250 }))
        .await
        .unwrap();
    write_payload(&mut s, Payload::Unsubscribe).await.unwrap();
    write_payload(&mut s, Payload::Ping { nonce: 78 })
        .await
        .unwrap();
    // Possibly one Metrics frame sent before Unsubscribe was processed, then the Pong.
    loop {
        let env = timeout(WAIT, read_envelope(&mut s)).await.unwrap().unwrap();
        match env.payload {
            Payload::Metrics(_) => {}
            Payload::Pong { nonce } => {
                assert_eq!(nonce, 78);
                break;
            }
            other => panic!("unexpected {other:?}"),
        }
    }
    srv.stop().await;
}

#[tokio::test]
async fn first_message_must_be_hello() {
    let srv = TestServer::start(fast_config()).await;
    let mut s = TcpStream::connect(srv.addr).await.unwrap();
    write_payload(&mut s, Payload::Subscribe(Subscribe { interval_ms: 1000 }))
        .await
        .unwrap();
    expect_error_then_close(&mut s, ErrorCode::HelloRequired).await;
    srv.stop().await;
}

#[tokio::test]
async fn oversize_length_prefix_is_rejected_before_reading() {
    let srv = TestServer::start(fast_config()).await;
    let mut s = TcpStream::connect(srv.addr).await.unwrap();
    s.write_all(&[0xFF, 0xFF]).await.unwrap();
    expect_error_then_close(&mut s, ErrorCode::InvalidFrame).await;
    srv.stop().await;
}

#[tokio::test]
async fn zero_length_frame_is_rejected() {
    let srv = TestServer::start(fast_config()).await;
    let mut s = raw_hello(srv.addr).await;
    s.write_all(&[0x00, 0x00]).await.unwrap();
    expect_error_then_close(&mut s, ErrorCode::InvalidFrame).await;
    srv.stop().await;
}

#[tokio::test]
async fn malformed_frame_closes_session() {
    let srv = TestServer::start(fast_config()).await;
    let mut s = raw_hello(srv.addr).await;
    // Valid prefix, garbage body (unknown variant index).
    s.write_all(&[0x00, 0x03, 0x00, 0x7F, 0x7F]).await.unwrap();
    expect_error_then_close(&mut s, ErrorCode::InvalidFrame).await;
    srv.stop().await;
}

#[tokio::test]
async fn non_canonical_frame_closes_session() {
    let srv = TestServer::start(fast_config()).await;
    let mut s = raw_hello(srv.addr).await;
    // Ping { nonce: 0 } with version 0 encoded as an overlong varint.
    s.write_all(&[0x00, 0x04, 0x80, 0x00, 0x00, 0x00])
        .await
        .unwrap();
    expect_error_then_close(&mut s, ErrorCode::InvalidFrame).await;
    srv.stop().await;
}

#[tokio::test]
async fn oversize_label_is_rejected() {
    let srv = TestServer::start(fast_config()).await;
    let mut s = TcpStream::connect(srv.addr).await.unwrap();
    // Hand-built: encode_prefixed does not validate, decode on the agent does.
    let env = Envelope::new(Payload::Hello(Hello {
        client_name: "x".repeat(65),
    }));
    s.write_all(&encode_prefixed(&env).unwrap()).await.unwrap();
    expect_error_then_close(&mut s, ErrorCode::InvalidFrame).await;
    srv.stop().await;
}

#[tokio::test]
async fn truncated_frame_does_not_hang_or_crash() {
    let srv = TestServer::start(fast_config()).await;
    let mut s = raw_hello(srv.addr).await;
    s.write_all(&[0x00, 0x10, 0x01, 0x02]).await.unwrap();
    s.shutdown().await.unwrap();
    let next = timeout(WAIT, read_envelope(&mut s)).await.unwrap();
    assert!(next.is_err());
    // The server is still healthy.
    Client::connect(srv.addr, "after").await.unwrap();
    srv.stop().await;
}

#[tokio::test]
async fn unexpected_messages_are_answered_then_limited() {
    let config = ServerConfig {
        max_violations: 2,
        ..fast_config()
    };
    let srv = TestServer::start(config).await;
    let mut s = raw_hello(srv.addr).await;
    let welcome = Payload::Welcome(Welcome {
        host: FakeSource { n: 0 }.host_info(),
    });
    for _ in 0..2 {
        write_payload(&mut s, welcome.clone()).await.unwrap();
        let env = timeout(WAIT, read_envelope(&mut s)).await.unwrap().unwrap();
        assert_eq!(env.payload, Payload::Error(ErrorCode::UnexpectedMessage));
    }
    write_payload(&mut s, welcome).await.unwrap();
    let next = timeout(WAIT, read_envelope(&mut s)).await.unwrap();
    assert!(next.is_err(), "third violation must close the session");
    srv.stop().await;
}

#[tokio::test]
async fn handshake_timeout() {
    let srv = TestServer::start(fast_config()).await;
    let mut s = TcpStream::connect(srv.addr).await.unwrap();
    expect_error_then_close(&mut s, ErrorCode::Timeout).await;
    srv.stop().await;
}

#[tokio::test]
async fn idle_unsubscribed_session_is_closed() {
    let srv = TestServer::start(fast_config()).await;
    let mut s = raw_hello(srv.addr).await;
    expect_error_then_close(&mut s, ErrorCode::Timeout).await;
    srv.stop().await;
}

#[tokio::test]
async fn connection_limit() {
    let config = ServerConfig {
        max_connections: 1,
        ..fast_config()
    };
    let srv = TestServer::start(config).await;
    let mut first = Client::connect(srv.addr, "first").await.unwrap();
    first.subscribe(Duration::from_millis(250)).await.unwrap();
    match Client::connect(srv.addr, "second").await {
        Err(ClientError::Rejected(ErrorCode::TooManyConnections)) => {}
        Err(e) => panic!("unexpected error {e}"),
        Ok(_) => panic!("second connection must be refused"),
    }
    srv.stop().await;
}

#[tokio::test]
async fn refuses_non_loopback_addresses() {
    for addr in ["0.0.0.0:0", "[::]:0"] {
        let r = server::bind(addr.parse().unwrap()).await;
        assert!(matches!(r, Err(ServerError::NotLoopback(_))), "{addr}");
    }
}

#[test]
fn len_prefix_is_two_bytes() {
    // Wire-format guard: changing the prefix size is a protocol break.
    assert_eq!(LEN_PREFIX, 2);
}
