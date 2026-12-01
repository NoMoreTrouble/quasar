//! Per-session container features: list stream, allowlisted actions with
//! protocol-enforced confirmation, log following (ADR-0012).

use std::sync::Arc;
use std::time::Duration;

use futures_util::StreamExt;
use quasar_core::auth::{Action, Role, authorize};
use quasar_core::containers::{
    ActionOutcome, ActionRequest, ContainerId, ContainerList, LogLine,
    limits::{MAX_ERROR_LEN, MAX_LOG_LINES},
    truncate_to,
};
use quasar_core::protocol::{ErrorCode, Payload};
use tokio::sync::{mpsc, watch};
use tokio::time::Instant;

use crate::audit::{AuditEvent, AuditLog};
use crate::docker::ContainerEngine;

/// Validity of a confirmation token.
pub const CONFIRM_TTL: Duration = Duration::from_secs(30);
/// Longest time an action may take (stop waits up to 10 s).
const ACTION_TIMEOUT: Duration = Duration::from_secs(30);
/// Log batching window.
const LOG_BATCH: Duration = Duration::from_millis(200);

/// Shared, per-agent context for container operations.
pub struct ContainerCtx {
    /// The engine, if Docker is available.
    pub engine: Option<Arc<dyn ContainerEngine>>,
    /// Audit log.
    pub audit: AuditLog,
}

/// Who is asking (for authorisation and the audit log).
pub struct Requester<'a> {
    /// Device fingerprint.
    pub device: &'a str,
    /// Device name.
    pub name: &'a str,
    /// Current role.
    pub role: Role,
}

struct Pending {
    token: [u8; 16],
    container: ContainerId,
    op: quasar_core::containers::ContainerOp,
    expires: Instant,
}

type Containers = watch::Receiver<Option<Arc<ContainerList>>>;

/// Container state of one session.
pub struct ContainerSession {
    watch: Option<Duration>,
    last_sent: Option<Instant>,
    last_request: Option<u32>,
    pending: Option<Pending>,
    logs: Option<tokio::task::JoinHandle<()>>,
    log_tx: mpsc::Sender<Payload>,
}

impl Drop for ContainerSession {
    fn drop(&mut self) {
        if let Some(h) = self.logs.take() {
            h.abort();
        }
    }
}

fn ct_eq(a: &[u8; 16], b: &[u8; 16]) -> bool {
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn now_unix() -> u64 {
    quasar_security::store::now_unix()
}

impl ContainerSession {
    /// New state; log batches are delivered on `log_tx`.
    pub fn new(log_tx: mpsc::Sender<Payload>) -> Self {
        Self {
            watch: None,
            last_sent: None,
            last_request: None,
            pending: None,
            logs: None,
            log_tx,
        }
    }

    /// Whether the session is watching the container list.
    pub fn watching(&self) -> bool {
        self.watch.is_some()
    }

    /// Starts watching; returns the latest list to send right away.
    pub fn start_watch(
        &mut self,
        interval: Duration,
        containers: &mut Containers,
    ) -> Option<Payload> {
        self.watch = Some(interval);
        let latest = containers.borrow_and_update().clone();
        self.last_sent = latest.as_ref().map(|_| Instant::now());
        latest.map(|l| Payload::Containers((*l).clone()))
    }

    /// Stops watching.
    pub fn stop_watch(&mut self) {
        self.watch = None;
    }

    /// The latest list, if watching and the interval has elapsed.
    pub fn due(&mut self, containers: &mut Containers, tick: Duration) -> Option<Payload> {
        let iv = self.watch?;
        if self.last_sent.is_some_and(|t| t.elapsed() + tick / 2 < iv) {
            return None;
        }
        let latest = containers.borrow_and_update().clone()?;
        self.last_sent = Some(Instant::now());
        Some(Payload::Containers((*latest).clone()))
    }

    /// Handles an action request; returns the reply.
    pub async fn action(
        &mut self,
        req: ActionRequest,
        who: &Requester<'_>,
        ctx: &ContainerCtx,
        containers: &Containers,
    ) -> Payload {
        let list = containers.borrow().clone();
        let target = list
            .as_ref()
            .and_then(|l| l.containers.iter().find(|c| c.id == req.container))
            .map_or_else(
                || req.container.short(),
                |c| format!("{} {}", c.id.short(), c.name),
            );
        let event = format!("container.{}", req.op.as_str());
        let audit = |outcome: &str, suffix: &str| {
            let ev = format!("{event}{suffix}");
            ctx.audit.record(&AuditEvent {
                ts: now_unix(),
                device: who.device,
                name: who.name,
                role: who.role.as_str(),
                event: &ev,
                target: Some(&target),
                outcome,
            });
        };
        let reply = |outcome: ActionOutcome| Payload::ActionResult {
            request_id: req.request_id,
            outcome,
        };

        // Application-level anti-replay: ids strictly increase per session.
        if self.last_request.is_some_and(|last| req.request_id <= last) {
            audit("replayed", "");
            return reply(ActionOutcome::Replayed);
        }
        self.last_request = Some(req.request_id);

        if !authorize(who.role, req.op.action()) {
            audit("forbidden", "");
            return reply(ActionOutcome::Forbidden);
        }
        let Some(engine) = ctx.engine.as_ref() else {
            audit("unavailable", "");
            return reply(ActionOutcome::Unavailable);
        };
        let exists = list
            .as_ref()
            .is_some_and(|l| l.containers.iter().any(|c| c.id == req.container));
        if !exists {
            audit("not found", "");
            return reply(ActionOutcome::NotFound);
        }

        if req.op.is_destructive() {
            match req.confirm {
                None => {
                    let mut token = [0u8; 16];
                    if getrandom::fill(&mut token).is_err() {
                        return reply(ActionOutcome::Failed("no randomness".into()));
                    }
                    self.pending = Some(Pending {
                        token,
                        container: req.container,
                        op: req.op,
                        expires: Instant::now() + CONFIRM_TTL,
                    });
                    audit("confirmation requested", ".request");
                    return Payload::ConfirmRequired {
                        request_id: req.request_id,
                        token,
                        expires_in_s: u16::try_from(CONFIRM_TTL.as_secs()).unwrap_or(30),
                    };
                }
                Some(token) => {
                    let pending = self.pending.take();
                    let valid = pending.is_some_and(|p| {
                        ct_eq(&p.token, &token)
                            && p.container == req.container
                            && p.op == req.op
                            && Instant::now() < p.expires
                    });
                    if !valid {
                        audit("invalid confirmation", "");
                        return reply(ActionOutcome::InvalidConfirmation);
                    }
                }
            }
        }

        let outcome =
            match tokio::time::timeout(ACTION_TIMEOUT, engine.act(req.container, req.op)).await {
                Ok(Ok(())) => ActionOutcome::Ok,
                Ok(Err(e)) => ActionOutcome::Failed(truncate_to(&e.0, MAX_ERROR_LEN)),
                Err(_) => ActionOutcome::Failed("timed out".into()),
            };
        let text = match &outcome {
            ActionOutcome::Ok => "ok".to_owned(),
            ActionOutcome::Failed(m) => format!("failed: {m}"),
            other => format!("{other:?}"),
        };
        audit(&text, "");
        reply(outcome)
    }

    /// Starts following logs (replacing any previous follow). Returns an
    /// error reply when refused.
    pub fn follow_logs(
        &mut self,
        container: ContainerId,
        tail: u16,
        who: &Requester<'_>,
        ctx: &ContainerCtx,
        containers: &Containers,
    ) -> Option<Payload> {
        self.stop_logs();
        let target = container.short();
        let audit = |outcome: &str| {
            ctx.audit.record(&AuditEvent {
                ts: now_unix(),
                device: who.device,
                name: who.name,
                role: who.role.as_str(),
                event: "logs.open",
                target: Some(&target),
                outcome,
            });
        };
        // Logs may contain secrets: operator or above.
        if !authorize(who.role, Action::ContainerControl) {
            audit("forbidden");
            return Some(Payload::Error(ErrorCode::Forbidden));
        }
        let Some(engine) = ctx.engine.clone() else {
            return Some(Payload::Error(ErrorCode::UnexpectedMessage));
        };
        let exists = containers
            .borrow()
            .as_ref()
            .is_some_and(|l| l.containers.iter().any(|c| c.id == container));
        if !exists {
            audit("not found");
            return Some(Payload::Error(ErrorCode::UnexpectedMessage));
        }
        audit("ok");
        let tx = self.log_tx.clone();
        self.logs = Some(tokio::spawn(async move {
            let mut stream = engine.logs(container, tail);
            let mut dropped = 0usize;
            loop {
                let mut lines: Vec<LogLine> = Vec::new();
                if dropped > 0 {
                    lines.push(LogLine {
                        stderr: true,
                        text: format!("[quasar: {dropped} lines dropped]"),
                    });
                }
                let deadline = Instant::now() + LOG_BATCH;
                let mut ended = false;
                while lines.len() < MAX_LOG_LINES {
                    match tokio::time::timeout_at(deadline, stream.next()).await {
                        Ok(Some(Ok(line))) => lines.push(line),
                        Ok(Some(Err(_)) | None) => {
                            ended = true;
                            break;
                        }
                        Err(_) => break, // batch window over
                    }
                }
                if !lines.is_empty() {
                    let n = lines.len();
                    match tx.try_send(Payload::Logs { container, lines }) {
                        Ok(()) => dropped = 0,
                        Err(mpsc::error::TrySendError::Full(_)) => dropped += n,
                        Err(mpsc::error::TrySendError::Closed(_)) => return,
                    }
                }
                if ended {
                    return;
                }
            }
        }));
        None
    }

    /// Stops following logs.
    pub fn stop_logs(&mut self) {
        if let Some(h) = self.logs.take() {
            h.abort();
        }
    }
}
