//! Network thread of the app: one encrypted session at a time with
//! the selected agent (metrics, containers, actions, logs), pairing and LAN
//! discovery. Talks to the UI thread through [`Event`]s and receives
//! [`Command`]s on an mpsc channel.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use quasar_core::auth::Role;
use quasar_core::containers::{
    ActionOutcome, ActionRequest, ContainerId, ContainerList, ContainerOp, LogLine,
};
use quasar_core::metrics::{HostInfo, MetricsSnapshot};
use quasar_core::protocol::{ErrorCode, Payload, Subscribe};
use quasar_net::client::{Client, ClientError};
use quasar_net::discovery::{self, DiscoveredAgent};
use quasar_security::pairing::PairingCode;
use quasar_security::{DeviceIdentity, PublicKey};
use tokio::sync::mpsc;

use crate::config::KnownHost;

/// Commands from the UI thread.
pub(crate) enum Command {
    Connect(KnownHost),
    Pair {
        addr: SocketAddr,
        code: PairingCode,
    },
    Discover,
    Action {
        container: ContainerId,
        op: ContainerOp,
    },
    Confirm(bool),
    FollowLogs(ContainerId),
    StopLogs,
}

/// Events for the UI thread.
pub(crate) enum Event {
    Connected(Box<HostInfo>, Role),
    Snapshot(Box<MetricsSnapshot>),
    Containers(ContainerList),
    Disconnected(String),
    Discovered(Vec<DiscoveredAgent>),
    Paired(KnownHost),
    PairFailed(String),
    AskConfirm {
        container: ContainerId,
        op: ContainerOp,
    },
    ActionStatus(String),
    Logs(Vec<LogLine>),
}

/// Delivers an event to the UI; `false` when the UI is gone.
pub(crate) type Deliver = Arc<dyn Fn(Event) -> bool + Send + Sync>;

/// Name this device announces to agents (set once by [`spawn`]).
static DEVICE_NAME: std::sync::OnceLock<String> = std::sync::OnceLock::new();

fn device_name() -> &'static str {
    DEVICE_NAME.get().map_or("quasar", String::as_str)
}

/// Spawns the network thread.
pub(crate) fn spawn(
    deliver: Deliver,
    identity: Arc<DeviceIdentity>,
    name: String,
    cmd_rx: mpsc::UnboundedReceiver<Command>,
) -> std::io::Result<()> {
    let _ = DEVICE_NAME.set(name);
    std::thread::Builder::new()
        .name("quasar-net".into())
        .spawn(move || {
            let rt = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(rt) => rt,
                Err(e) => {
                    tracing::error!(error = %e, "cannot start the network runtime");
                    return;
                }
            };
            rt.block_on(network_loop(deliver, identity, cmd_rx));
        })
        .map(|_| ())
}

enum End {
    UiGone,
    Switch(KnownHost),
    Failed(ClientError),
}

async fn network_loop(
    deliver: Deliver,
    identity: Arc<DeviceIdentity>,
    mut cmd_rx: mpsc::UnboundedReceiver<Command>,
) {
    let mut current: Option<KnownHost> = None;
    let mut backoff = Duration::from_secs(1);
    loop {
        let Some(host) = current.clone() else {
            match cmd_rx.recv().await {
                Some(Command::Connect(h)) => current = Some(h),
                Some(other) => side_command(other, &deliver, &identity),
                None => return,
            }
            continue;
        };
        match session(&deliver, &identity, &host, &mut cmd_rx).await {
            End::UiGone => return,
            End::Switch(h) => {
                current = Some(h);
                backoff = Duration::from_secs(1);
                continue;
            }
            End::Failed(e) => {
                tracing::info!(host = %host.name, error = %e, "agent session ended");
                let msg = match &e {
                    ClientError::Rejected(ErrorCode::NotPaired) => {
                        format!("{}: this device is no longer paired", host.name)
                    }
                    ClientError::AgentKeyMismatch { .. } => {
                        format!("{}: agent key changed — possible impersonation", host.name)
                    }
                    _ => format!("{} unreachable — retrying", host.name),
                };
                if !deliver(Event::Disconnected(msg)) {
                    return;
                }
            }
        }
        // Back off, still reacting to commands.
        let sleep = tokio::time::sleep(backoff);
        tokio::pin!(sleep);
        loop {
            tokio::select! {
                () = &mut sleep => {
                    backoff = (backoff * 2).min(Duration::from_secs(10));
                    break;
                }
                cmd = cmd_rx.recv() => match cmd {
                    Some(Command::Connect(h)) => {
                        current = Some(h);
                        backoff = Duration::from_secs(1);
                        break;
                    }
                    Some(other) => side_command(other, &deliver, &identity),
                    None => return,
                },
            }
        }
    }
}

/// Commands that do not need the current session.
fn side_command(cmd: Command, deliver: &Deliver, identity: &Arc<DeviceIdentity>) {
    match cmd {
        Command::Discover => {
            let deliver = Arc::clone(deliver);
            tokio::task::spawn_blocking(move || match discovery::browse(Duration::from_secs(3)) {
                Ok(found) => {
                    deliver(Event::Discovered(found));
                }
                Err(e) => tracing::warn!(error = %e, "LAN discovery failed"),
            });
        }
        Command::Pair { addr, code } => {
            let deliver = Arc::clone(deliver);
            let identity = Arc::clone(identity);
            tokio::spawn(async move {
                let event = match Client::pair(addr, &identity, &code, device_name()).await {
                    Ok((key, role)) => {
                        let name = match Client::connect(addr, &identity, Some(key), device_name())
                            .await
                        {
                            Ok(c) => c.host().hostname.clone(),
                            Err(_) => addr.to_string(),
                        };
                        tracing::info!(%addr, agent = %key.fingerprint(), role = role.as_str(), "paired");
                        Event::Paired(KnownHost {
                            name,
                            addr,
                            key: key.to_hex(),
                        })
                    }
                    Err(e) => Event::PairFailed(pair_error_text(&e)),
                };
                deliver(event);
            });
        }
        // Session commands without a session: nothing to do.
        Command::Action { .. }
        | Command::Confirm(_)
        | Command::FollowLogs(_)
        | Command::StopLogs => {
            deliver(Event::ActionStatus("not connected".into()));
        }
        Command::Connect(_) => {}
    }
}

fn pair_error_text(e: &ClientError) -> String {
    match e {
        ClientError::Rejected(ErrorCode::PairingClosed) => {
            "No pairing window open: run `quasar-agent pair` on the agent.".into()
        }
        ClientError::Rejected(ErrorCode::PairingFailed) | ClientError::Pairing(_) => {
            "Wrong code (or someone is interfering). Try again.".into()
        }
        ClientError::Timeout | ClientError::Transport(_) => "Agent unreachable.".into(),
        other => format!("Pairing failed: {other}"),
    }
}

fn outcome_text(op: Option<ContainerOp>, o: &ActionOutcome) -> String {
    let what = op.map_or("action", ContainerOp::as_str);
    match o {
        ActionOutcome::Ok => format!("{what}: done"),
        ActionOutcome::Forbidden => format!("{what}: not allowed for this device's role"),
        ActionOutcome::NotFound => format!("{what}: container not found"),
        ActionOutcome::InvalidConfirmation => format!("{what}: confirmation expired or invalid"),
        ActionOutcome::Replayed => format!("{what}: duplicate request"),
        ActionOutcome::Failed(m) => format!("{what} failed: {m}"),
        ActionOutcome::Unavailable => "Docker is not available".into(),
    }
}

/// One session with `host` until it fails, the user switches host or the UI goes away.
async fn session(
    deliver: &Deliver,
    identity: &Arc<DeviceIdentity>,
    host: &KnownHost,
    cmd_rx: &mut mpsc::UnboundedReceiver<Command>,
) -> End {
    let pinned = PublicKey::from_hex(&host.key);
    let client = match Client::connect(host.addr, identity, pinned, device_name()).await {
        Ok(c) => c,
        Err(e) => return End::Failed(e),
    };
    if !deliver(Event::Connected(
        Box::new(client.host().clone()),
        client.role(),
    )) {
        return End::UiGone;
    }
    let (mut reader, mut writer) = client.into_split();
    for p in [
        Payload::Subscribe(Subscribe { interval_ms: 1000 }),
        Payload::WatchContainers { interval_ms: 2000 },
    ] {
        if let Err(e) = writer.send(p).await {
            return End::Failed(e);
        }
    }
    // Reads are not cancel-safe: dedicated task + channel.
    let (ev_tx, mut ev_rx) = mpsc::channel::<Result<Payload, ClientError>>(32);
    let reader_task = tokio::spawn(async move {
        loop {
            let r = reader.next().await;
            let last = r.is_err();
            if ev_tx.send(r).await.is_err() || last {
                break;
            }
        }
    });
    let _abort = AbortOnDrop(reader_task);

    let mut actions = ActionState::default();
    loop {
        tokio::select! {
            ev = ev_rx.recv() => {
                let payload = match ev {
                    Some(Ok(p)) => p,
                    Some(Err(e)) => return End::Failed(e),
                    None => return End::Failed(ClientError::Unexpected),
                };
                if let Payload::Ping { nonce } = payload {
                    if let Err(e) = writer.send(Payload::Pong { nonce }).await {
                        return End::Failed(e);
                    }
                    continue;
                }
                match actions.on_payload(payload) {
                    Err(code) => return End::Failed(ClientError::Rejected(code)),
                    Ok(Some(event)) => {
                        if !deliver(event) {
                            return End::UiGone;
                        }
                    }
                    Ok(None) => {}
                }
            }
            cmd = cmd_rx.recv() => {
                let Some(cmd) = cmd else { return End::UiGone };
                if let Command::Connect(h) = cmd {
                    return End::Switch(h);
                }
                let send = match cmd {
                    Command::Action { container, op } => Some(actions.request(container, op)),
                    Command::Confirm(yes) => {
                        let p = actions.confirm(yes);
                        if p.is_none() {
                            deliver(Event::ActionStatus("cancelled".into()));
                        }
                        p
                    }
                    Command::FollowLogs(id) => Some(Payload::FollowLogs { container: id, tail: 200 }),
                    Command::StopLogs => Some(Payload::StopLogs),
                    other => {
                        side_command(other, deliver, identity);
                        None
                    }
                };
                if let Some(p) = send
                    && let Err(e) = writer.send(p).await
                {
                    return End::Failed(e);
                }
            }
        }
    }
}

/// Container action bookkeeping of a session: request ids and the pending
/// destructive action waiting for the user's confirmation.
#[derive(Default)]
struct ActionState {
    request_id: u32,
    last_op: Option<ContainerOp>,
    awaiting: Option<(ContainerId, ContainerOp, [u8; 16])>,
}

impl ActionState {
    fn request(&mut self, container: ContainerId, op: ContainerOp) -> Payload {
        self.request_id += 1;
        self.last_op = Some(op);
        self.awaiting = op.is_destructive().then_some((container, op, [0u8; 16]));
        Payload::ContainerAction(ActionRequest {
            request_id: self.request_id,
            container,
            op,
            confirm: None,
        })
    }

    fn confirm(&mut self, yes: bool) -> Option<Payload> {
        let (container, op, token) = self.awaiting.take().filter(|_| yes)?;
        self.request_id += 1;
        self.last_op = Some(op);
        Some(Payload::ContainerAction(ActionRequest {
            request_id: self.request_id,
            container,
            op,
            confirm: Some(token),
        }))
    }

    /// Maps an agent message to a UI event; `Err` ends the session.
    fn on_payload(&mut self, payload: Payload) -> Result<Option<Event>, ErrorCode> {
        Ok(match payload {
            Payload::Metrics(m) => Some(Event::Snapshot(m)),
            Payload::Containers(l) => Some(Event::Containers(l)),
            Payload::Logs { lines, .. } => Some(Event::Logs(lines)),
            Payload::ConfirmRequired { token, .. } => {
                let op = self.last_op;
                self.awaiting.as_mut().zip(op).map(|(a, op)| {
                    a.2 = token;
                    Event::AskConfirm { container: a.0, op }
                })
            }
            Payload::ActionResult { outcome, .. } => {
                Some(Event::ActionStatus(outcome_text(self.last_op, &outcome)))
            }
            Payload::Error(ErrorCode::Forbidden) => Some(Event::ActionStatus(
                "not allowed for this device's role".into(),
            )),
            Payload::Error(code) => return Err(code),
            _ => None,
        })
    }
}

struct AbortOnDrop(tokio::task::JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}
