//! Docker access through a closed allowlist (ADR-0012).
//!
//! [`ContainerEngine`] is the only way the agent touches Docker: fixed calls,
//! full container ids, never a raw socket. [`BollardEngine`] implements it on
//! the local Docker daemon; tests use a fake. [`ContainerMonitor`] polls the
//! list and keeps one stats stream per running container.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use bollard::Docker;
use bollard::query_parameters::{
    KillContainerOptionsBuilder, ListContainersOptionsBuilder, LogsOptionsBuilder,
    RemoveContainerOptionsBuilder, StatsOptionsBuilder, StopContainerOptionsBuilder,
};
use futures_util::future::BoxFuture;
use futures_util::stream::{BoxStream, StreamExt};
use quasar_core::containers::{
    ContainerId, ContainerInfo, ContainerList, ContainerOp, ContainerState, LogLine,
    limits::{MAX_CONTAINERS, MAX_LOG_LINE_LEN, MAX_NAME_LEN, MAX_STATUS_LEN},
    truncate_to,
};
use tokio::sync::watch;

/// Engine errors (message shown to the user, truncated by the caller).
#[derive(Debug, Clone, thiserror::Error)]
#[error("{0}")]
pub struct EngineError(pub String);

/// A container as listed by the engine, before statistics are attached.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawContainer {
    /// Full id.
    pub id: ContainerId,
    /// Name (no leading slash).
    pub name: String,
    /// Image.
    pub image: String,
    /// State.
    pub state: ContainerState,
    /// Human status.
    pub status: String,
    /// Creation time, Unix seconds.
    pub created: i64,
}

/// Cumulative counters from one stats sample.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RawStats {
    /// Container CPU time, ns.
    pub cpu_total: u64,
    /// Host CPU time (all CPUs), ns.
    pub system_total: u64,
    /// Memory in use, bytes.
    pub mem_usage: u64,
    /// Memory limit, bytes.
    pub mem_limit: u64,
    /// Bytes received (all interfaces).
    pub rx_total: u64,
    /// Bytes transmitted (all interfaces).
    pub tx_total: u64,
}

/// The Docker allowlist. Object-safe so the server can hold `Arc<dyn …>`.
pub trait ContainerEngine: Send + Sync + 'static {
    /// All containers (running and stopped).
    fn list(&self) -> BoxFuture<'_, Result<Vec<RawContainer>, EngineError>>;
    /// Runs one allowlisted operation.
    fn act(&self, id: ContainerId, op: ContainerOp) -> BoxFuture<'_, Result<(), EngineError>>;
    /// Follows the logs, starting with the last `tail` lines.
    fn logs(&self, id: ContainerId, tail: u16) -> BoxStream<'static, Result<LogLine, EngineError>>;
    /// Stream of cumulative stats samples (about one per second).
    fn stats(&self, id: ContainerId) -> BoxStream<'static, Result<RawStats, EngineError>>;
}

/// The local Docker daemon via `bollard`.
pub struct BollardEngine {
    docker: Docker,
}

impl BollardEngine {
    /// Connects to the local daemon and checks it answers.
    ///
    /// # Errors
    /// No daemon, no permission on the socket, or no answer.
    pub async fn connect() -> Result<Self, EngineError> {
        let docker = Docker::connect_with_local_defaults().map_err(err)?;
        tokio::time::timeout(Duration::from_secs(3), docker.ping())
            .await
            .map_err(|_| EngineError("Docker did not answer".into()))?
            .map_err(err)?;
        Ok(Self { docker })
    }
}

fn err(e: impl std::fmt::Display) -> EngineError {
    EngineError(e.to_string())
}

fn map_state(s: Option<bollard::models::ContainerSummaryStateEnum>) -> ContainerState {
    use bollard::models::ContainerSummaryStateEnum as S;
    match s {
        Some(S::CREATED) => ContainerState::Created,
        Some(S::RUNNING) => ContainerState::Running,
        Some(S::PAUSED) => ContainerState::Paused,
        Some(S::RESTARTING) => ContainerState::Restarting,
        Some(S::EXITED) => ContainerState::Exited,
        Some(S::REMOVING) => ContainerState::Removing,
        Some(S::DEAD) => ContainerState::Dead,
        _ => ContainerState::Unknown,
    }
}

/// Splits raw log output into bounded lines.
pub fn split_log_lines(stderr: bool, bytes: &[u8]) -> Vec<LogLine> {
    String::from_utf8_lossy(bytes)
        .split('\n')
        .filter(|l| !l.is_empty())
        .map(|l| LogLine {
            stderr,
            text: truncate_to(l.trim_end_matches('\r'), MAX_LOG_LINE_LEN),
        })
        .collect()
}

impl ContainerEngine for BollardEngine {
    fn list(&self) -> BoxFuture<'_, Result<Vec<RawContainer>, EngineError>> {
        Box::pin(async move {
            let opts = ListContainersOptionsBuilder::new().all(true).build();
            let summaries = self.docker.list_containers(Some(opts)).await.map_err(err)?;
            Ok(summaries
                .into_iter()
                .filter_map(|c| {
                    let id = ContainerId::parse(c.id.as_deref()?)?;
                    let name = c
                        .names
                        .as_ref()
                        .and_then(|n| n.first())
                        .map(|n| n.trim_start_matches('/'))
                        .unwrap_or_default();
                    Some(RawContainer {
                        id,
                        name: truncate_to(name, MAX_NAME_LEN),
                        image: truncate_to(c.image.as_deref().unwrap_or_default(), MAX_NAME_LEN),
                        state: map_state(c.state),
                        status: truncate_to(
                            c.status.as_deref().unwrap_or_default(),
                            MAX_STATUS_LEN,
                        ),
                        created: c.created.unwrap_or(0),
                    })
                })
                .collect())
        })
    }

    fn act(&self, id: ContainerId, op: ContainerOp) -> BoxFuture<'_, Result<(), EngineError>> {
        Box::pin(async move {
            let id = id.to_string();
            let d = &self.docker;
            match op {
                ContainerOp::Start => d.start_container(&id, None).await,
                ContainerOp::Stop => {
                    let o = StopContainerOptionsBuilder::new().t(10).build();
                    d.stop_container(&id, Some(o)).await
                }
                ContainerOp::Restart => d.restart_container(&id, None).await,
                ContainerOp::Pause => d.pause_container(&id).await,
                ContainerOp::Unpause => d.unpause_container(&id).await,
                ContainerOp::Kill => {
                    let o = KillContainerOptionsBuilder::new().signal("SIGKILL").build();
                    d.kill_container(&id, Some(o)).await
                }
                ContainerOp::Remove => {
                    // No force (running containers are refused), keep volumes.
                    let o = RemoveContainerOptionsBuilder::new()
                        .force(false)
                        .v(false)
                        .build();
                    d.remove_container(&id, Some(o)).await
                }
            }
            .map_err(err)
        })
    }

    fn logs(&self, id: ContainerId, tail: u16) -> BoxStream<'static, Result<LogLine, EngineError>> {
        let opts = LogsOptionsBuilder::new()
            .follow(true)
            .stdout(true)
            .stderr(true)
            .tail(&tail.to_string())
            .build();
        self.docker
            .logs(&id.to_string(), Some(opts))
            .map(|item| match item {
                Ok(out) => {
                    let stderr = matches!(out, bollard::container::LogOutput::StdErr { .. });
                    Ok(split_log_lines(stderr, out.into_bytes().as_ref()))
                }
                Err(e) => Err(err(e)),
            })
            .flat_map(|r| {
                futures_util::stream::iter(match r {
                    Ok(lines) => lines.into_iter().map(Ok).collect::<Vec<_>>(),
                    Err(e) => vec![Err(e)],
                })
            })
            .boxed()
    }

    fn stats(&self, id: ContainerId) -> BoxStream<'static, Result<RawStats, EngineError>> {
        let opts = StatsOptionsBuilder::new().stream(true).build();
        self.docker
            .stats(&id.to_string(), Some(opts))
            .map(|r| {
                let s = r.map_err(err)?;
                let cpu = s.cpu_stats.unwrap_or_default();
                let mem = s.memory_stats.unwrap_or_default();
                let (rx, tx) =
                    s.networks
                        .unwrap_or_default()
                        .values()
                        .fold((0u64, 0u64), |(r, t), n| {
                            (
                                r.saturating_add(n.rx_bytes.unwrap_or(0)),
                                t.saturating_add(n.tx_bytes.unwrap_or(0)),
                            )
                        });
                Ok(RawStats {
                    cpu_total: cpu.cpu_usage.and_then(|u| u.total_usage).unwrap_or(0),
                    system_total: cpu.system_cpu_usage.unwrap_or(0),
                    mem_usage: mem.usage.unwrap_or(0),
                    mem_limit: mem.limit.unwrap_or(0),
                    rx_total: rx,
                    tx_total: tx,
                })
            })
            .boxed()
    }
}

/// Latest derived statistics of one container.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DerivedStats {
    /// CPU, permille of the machine.
    pub cpu_permille: u16,
    /// Memory in use.
    pub mem_bytes: u64,
    /// Memory limit.
    pub mem_limit: u64,
    /// Receive rate.
    pub rx_per_s: u64,
    /// Transmit rate.
    pub tx_per_s: u64,
}

/// Derives rates from two consecutive cumulative samples.
pub fn derive(prev: &RawStats, cur: &RawStats, elapsed: Duration) -> DerivedStats {
    let cpu_delta = cur.cpu_total.saturating_sub(prev.cpu_total);
    let sys_delta = cur.system_total.saturating_sub(prev.system_total);
    let cpu_permille = if sys_delta == 0 {
        0
    } else {
        u16::try_from((u128::from(cpu_delta) * 1000 / u128::from(sys_delta)).min(1000))
            .unwrap_or(1000)
    };
    let ms = elapsed.as_millis().max(1);
    let rate = |a: u64, b: u64| -> u64 {
        u64::try_from(u128::from(b.saturating_sub(a)) * 1000 / ms).unwrap_or(u64::MAX)
    };
    DerivedStats {
        cpu_permille,
        mem_bytes: cur.mem_usage.min(cur.mem_limit.max(cur.mem_usage)),
        mem_limit: cur.mem_limit,
        rx_per_s: rate(prev.rx_total, cur.rx_total),
        tx_per_s: rate(prev.tx_total, cur.tx_total),
    }
}

type StatsMap = Arc<std::sync::Mutex<HashMap<ContainerId, DerivedStats>>>;

/// Polls the container list and keeps per-container stats streams; publishes
/// [`ContainerList`] snapshots on a `watch` channel.
pub struct ContainerMonitor;

impl ContainerMonitor {
    /// Spawns the monitor. With no engine, publishes "unavailable" once.
    pub fn spawn(
        engine: Option<Arc<dyn ContainerEngine>>,
        poll: Duration,
        mut stop: watch::Receiver<bool>,
    ) -> watch::Receiver<Option<Arc<ContainerList>>> {
        let (tx, rx) = watch::channel(None);
        let Some(engine) = engine else {
            let _ = tx.send(Some(Arc::new(ContainerList {
                available: false,
                containers: Vec::new(),
            })));
            // Keep the sender alive until shutdown so receivers do not see a
            // closed channel.
            tokio::spawn(async move {
                let _ = stop.changed().await;
                drop(tx);
            });
            return rx;
        };
        tokio::spawn(async move {
            let stats: StatsMap = Arc::default();
            let mut streams: HashMap<ContainerId, tokio::task::JoinHandle<()>> = HashMap::new();
            loop {
                let list = match engine.list().await {
                    Ok(raw) => {
                        let running: Vec<ContainerId> = raw
                            .iter()
                            .filter(|c| c.state == ContainerState::Running)
                            .map(|c| c.id)
                            .collect();
                        streams.retain(|id, h| {
                            let keep = running.contains(id) && !h.is_finished();
                            if !keep {
                                h.abort();
                                if let Ok(mut m) = stats.lock() {
                                    m.remove(id);
                                }
                            }
                            keep
                        });
                        for id in running.iter().take(MAX_CONTAINERS) {
                            streams.entry(*id).or_insert_with(|| {
                                spawn_stats(Arc::clone(&engine), *id, Arc::clone(&stats))
                            });
                        }
                        build_list(raw, &stats)
                    }
                    Err(e) => {
                        tracing::debug!(error = %e, "docker list failed");
                        ContainerList {
                            available: false,
                            containers: Vec::new(),
                        }
                    }
                };
                if tx.send(Some(Arc::new(list))).is_err() {
                    break;
                }
                tokio::select! {
                    () = tokio::time::sleep(poll) => {}
                    _ = stop.changed() => break,
                }
            }
            for h in streams.values() {
                h.abort();
            }
        });
        rx
    }
}

fn spawn_stats(
    engine: Arc<dyn ContainerEngine>,
    id: ContainerId,
    stats: StatsMap,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut s = engine.stats(id);
        let mut prev: Option<(RawStats, Instant)> = None;
        while let Some(Ok(cur)) = s.next().await {
            let now = Instant::now();
            if let Some((p, t)) = prev {
                let d = derive(&p, &cur, now.duration_since(t));
                if let Ok(mut m) = stats.lock() {
                    m.insert(id, d);
                }
            }
            prev = Some((cur, now));
        }
    })
}

fn build_list(raw: Vec<RawContainer>, stats: &StatsMap) -> ContainerList {
    let stats = stats.lock().map(|m| m.clone()).unwrap_or_default();
    let mut containers: Vec<ContainerInfo> = raw
        .into_iter()
        .map(|c| {
            let s = stats
                .get(&c.id)
                .filter(|_| c.state == ContainerState::Running);
            ContainerInfo {
                id: c.id,
                name: c.name,
                image: c.image,
                state: c.state,
                status: c.status,
                created: c.created,
                cpu_permille: s.map(|s| s.cpu_permille),
                mem_bytes: s.map(|s| s.mem_bytes),
                mem_limit_bytes: s.map(|s| s.mem_limit).filter(|l| *l > 0),
                net_rx_bytes_per_s: s.map(|s| s.rx_per_s),
                net_tx_bytes_per_s: s.map(|s| s.tx_per_s),
            }
        })
        .collect();
    containers.sort_by(|a, b| {
        (a.state != ContainerState::Running)
            .cmp(&(b.state != ContainerState::Running))
            .then_with(|| a.name.cmp(&b.name))
    });
    containers.truncate(MAX_CONTAINERS);
    ContainerList {
        available: true,
        containers,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_and_rates() {
        let a = RawStats {
            cpu_total: 1_000,
            system_total: 10_000,
            rx_total: 0,
            tx_total: 0,
            mem_usage: 50,
            mem_limit: 100,
        };
        let b = RawStats {
            cpu_total: 3_000,
            system_total: 20_000,
            rx_total: 2_000,
            tx_total: 500,
            ..a
        };
        let d = derive(&a, &b, Duration::from_secs(2));
        assert_eq!(d.cpu_permille, 200);
        assert_eq!((d.rx_per_s, d.tx_per_s), (1000, 250));
        // Counter reset or no system progress never panics or overflows.
        let d = derive(&b, &a, Duration::ZERO);
        assert_eq!((d.cpu_permille, d.rx_per_s), (0, 0));
    }

    #[test]
    fn log_lines_are_split_and_bounded() {
        let long = "y".repeat(500);
        let raw = format!("one\r\ntwo\n\n{long}\n");
        let lines = split_log_lines(true, raw.as_bytes());
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0].text, "one");
        assert!(lines[2].text.len() <= MAX_LOG_LINE_LEN);
        assert!(lines.iter().all(|l| l.stderr));
        // Invalid UTF-8 is replaced, not rejected.
        assert_eq!(split_log_lines(false, &[0xFF, b'a']).len(), 1);
    }
}
