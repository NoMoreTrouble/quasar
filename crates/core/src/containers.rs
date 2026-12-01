//! Container models and the Docker allowlist (ADR-0012).

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;
use serde::{Deserialize, Serialize};

use crate::auth::Action;
use crate::metrics::{ValidationError, limits::PERMILLE_MAX};

/// Hard bounds on container messages.
pub mod limits {
    /// Maximum containers in one list (a full list still fits in a frame).
    pub const MAX_CONTAINERS: usize = 48;
    /// Maximum length of names and images.
    pub const MAX_NAME_LEN: usize = 64;
    /// Maximum length of the human status string ("Up 3 hours").
    pub const MAX_STATUS_LEN: usize = 32;
    /// Maximum log lines per message.
    pub const MAX_LOG_LINES: usize = 64;
    /// Maximum bytes of one log line (longer lines are truncated).
    pub const MAX_LOG_LINE_LEN: usize = 200;
    /// Maximum `tail` lines requested when opening logs.
    pub const MAX_LOG_TAIL: u16 = 500;
    /// Maximum length of an action failure message.
    pub const MAX_ERROR_LEN: usize = 160;
}

/// A full container id (the 64-hex-digit Docker id, as 32 bytes).
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ContainerId(pub [u8; 32]);

impl ContainerId {
    /// Parses a full 64-hex-digit id (lower or upper case). Short ids and
    /// names are deliberately rejected.
    pub fn parse(s: &str) -> Option<Self> {
        if s.len() != 64 || !s.is_ascii() {
            return None;
        }
        let mut out = [0u8; 32];
        for (i, b) in out.iter_mut().enumerate() {
            *b = u8::from_str_radix(s.get(i * 2..i * 2 + 2)?, 16).ok()?;
        }
        Some(Self(out))
    }

    /// The 12-digit short form shown to users.
    pub fn short(&self) -> String {
        let mut s = alloc::format!("{self}");
        s.truncate(12);
        s
    }
}

impl fmt::Display for ContainerId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for b in &self.0 {
            write!(f, "{b:02x}")?;
        }
        Ok(())
    }
}

impl fmt::Debug for ContainerId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ContainerId({})", self.short())
    }
}

/// Docker container state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ContainerState {
    /// Created, never started.
    Created,
    /// Running.
    Running,
    /// Paused.
    Paused,
    /// Restarting.
    Restarting,
    /// Exited.
    Exited,
    /// Being removed.
    Removing,
    /// Dead.
    Dead,
    /// Anything else.
    Unknown,
}

/// One container with its latest statistics.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContainerInfo {
    /// Full id.
    pub id: ContainerId,
    /// Name without the leading slash.
    pub name: String,
    /// Image reference.
    pub image: String,
    /// State.
    pub state: ContainerState,
    /// Human status ("Up 3 hours").
    pub status: String,
    /// Creation time, Unix seconds.
    pub created: i64,
    /// CPU usage, permille of the whole machine (running containers only).
    pub cpu_permille: Option<u16>,
    /// Memory in use, bytes.
    pub mem_bytes: Option<u64>,
    /// Memory limit, bytes.
    pub mem_limit_bytes: Option<u64>,
    /// Network receive throughput, bytes/s.
    pub net_rx_bytes_per_s: Option<u64>,
    /// Network transmit throughput, bytes/s.
    pub net_tx_bytes_per_s: Option<u64>,
}

/// The list of containers of a host.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContainerList {
    /// `false` when the agent cannot reach Docker.
    pub available: bool,
    /// Containers (running first, then by name).
    pub containers: Vec<ContainerInfo>,
}

/// Operations in the allowlist.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ContainerOp {
    /// Start.
    Start,
    /// Graceful stop (10 s timeout).
    Stop,
    /// Restart.
    Restart,
    /// Pause.
    Pause,
    /// Unpause.
    Unpause,
    /// SIGKILL (destructive).
    Kill,
    /// Remove a stopped container, keeping its volumes (destructive).
    Remove,
}

impl ContainerOp {
    /// Whether the operation needs an explicit confirmation.
    pub const fn is_destructive(self) -> bool {
        matches!(self, Self::Kill | Self::Remove)
    }

    /// The authorisation action it maps to.
    pub const fn action(self) -> Action {
        if self.is_destructive() {
            Action::ContainerDestructive
        } else {
            Action::ContainerControl
        }
    }

    /// Lower-case name for logs and the audit trail.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::Stop => "stop",
            Self::Restart => "restart",
            Self::Pause => "pause",
            Self::Unpause => "unpause",
            Self::Kill => "kill",
            Self::Remove => "remove",
        }
    }
}

/// A container action request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionRequest {
    /// Strictly increasing within a session (application-level anti-replay).
    pub request_id: u32,
    /// Target container.
    pub container: ContainerId,
    /// Operation.
    pub op: ContainerOp,
    /// Confirmation token from [`crate::protocol::Payload::ConfirmRequired`]
    /// (destructive operations only).
    pub confirm: Option<[u8; 16]>,
}

/// Outcome of an action.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ActionOutcome {
    /// Done.
    Ok,
    /// The device's role does not allow it.
    Forbidden,
    /// The container is not (or no longer) on this host.
    NotFound,
    /// Missing, expired, reused or mismatched confirmation token.
    InvalidConfirmation,
    /// The request id was not strictly increasing.
    Replayed,
    /// Docker refused or failed (message for the user).
    Failed(String),
    /// Docker is not available on this host.
    Unavailable,
}

/// One log line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogLine {
    /// From stderr (otherwise stdout).
    pub stderr: bool,
    /// Text, at most [`limits::MAX_LOG_LINE_LEN`] bytes.
    pub text: String,
}

fn too_long(field: &'static str, s: &str, max: usize) -> Result<(), ValidationError> {
    if s.len() > max {
        Err(ValidationError::LabelTooLong { field })
    } else {
        Ok(())
    }
}

impl ContainerList {
    /// Checks every limit.
    ///
    /// # Errors
    /// The first violated rule.
    pub fn validate(&self) -> Result<(), ValidationError> {
        use limits::{MAX_CONTAINERS, MAX_NAME_LEN, MAX_STATUS_LEN};
        if self.containers.len() > MAX_CONTAINERS {
            return Err(ValidationError::TooMany {
                field: "containers",
                len: self.containers.len(),
                max: MAX_CONTAINERS,
            });
        }
        for c in &self.containers {
            too_long("container.name", &c.name, MAX_NAME_LEN)?;
            too_long("container.image", &c.image, MAX_NAME_LEN)?;
            too_long("container.status", &c.status, MAX_STATUS_LEN)?;
            if c.cpu_permille.is_some_and(|p| p > PERMILLE_MAX) {
                return Err(ValidationError::OutOfRange {
                    field: "container.cpu",
                });
            }
        }
        Ok(())
    }
}

/// Validates a batch of log lines.
///
/// # Errors
/// Too many or too long lines.
pub fn validate_logs(lines: &[LogLine]) -> Result<(), ValidationError> {
    if lines.len() > limits::MAX_LOG_LINES {
        return Err(ValidationError::TooMany {
            field: "logs",
            len: lines.len(),
            max: limits::MAX_LOG_LINES,
        });
    }
    lines
        .iter()
        .try_for_each(|l| too_long("logs.text", &l.text, limits::MAX_LOG_LINE_LEN))
}

/// Truncates `s` to `max` bytes on a character boundary.
pub fn truncate_to(s: &str, max: usize) -> String {
    let mut end = s.len().min(max);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    String::from(s.get(..end).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{Envelope, MAX_FRAME_LEN, Payload, encode};
    use alloc::string::ToString;
    use alloc::vec;

    #[test]
    fn container_id_parsing() {
        let hex = "0123456789abcdef".repeat(4);
        let id = ContainerId::parse(&hex).unwrap();
        assert_eq!(id.to_string(), hex);
        assert_eq!(id.short(), "0123456789ab");
        assert_eq!(ContainerId::parse(&hex.to_uppercase()), Some(id));
        for bad in ["0123456789ab", "web", "", &"g".repeat(64), &"é".repeat(32)] {
            assert!(ContainerId::parse(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn destructive_ops_need_admin() {
        use crate::auth::{Role, authorize};
        for op in [ContainerOp::Kill, ContainerOp::Remove] {
            assert!(op.is_destructive());
            assert!(!authorize(Role::Operator, op.action()));
            assert!(authorize(Role::Admin, op.action()));
        }
        for op in [
            ContainerOp::Start,
            ContainerOp::Stop,
            ContainerOp::Restart,
            ContainerOp::Pause,
            ContainerOp::Unpause,
        ] {
            assert!(!op.is_destructive());
            assert!(!authorize(Role::Viewer, op.action()));
            assert!(authorize(Role::Operator, op.action()));
        }
    }

    fn max_list() -> ContainerList {
        let c = ContainerInfo {
            id: ContainerId([0xFF; 32]),
            name: "n".repeat(limits::MAX_NAME_LEN),
            image: "i".repeat(limits::MAX_NAME_LEN),
            state: ContainerState::Running,
            status: "s".repeat(limits::MAX_STATUS_LEN),
            created: i64::MAX,
            cpu_permille: Some(1000),
            mem_bytes: Some(u64::MAX),
            mem_limit_bytes: Some(u64::MAX),
            net_rx_bytes_per_s: Some(u64::MAX),
            net_tx_bytes_per_s: Some(u64::MAX),
        };
        ContainerList {
            available: true,
            containers: vec![c; limits::MAX_CONTAINERS],
        }
    }

    #[test]
    fn full_list_and_full_log_batch_fit_in_a_frame() {
        let list = max_list();
        list.validate().unwrap();
        let bytes = encode(&Envelope::new(Payload::Containers(list))).unwrap();
        assert!(bytes.len() <= MAX_FRAME_LEN, "{}", bytes.len());

        let lines = vec![
            LogLine {
                stderr: true,
                text: "x".repeat(limits::MAX_LOG_LINE_LEN),
            };
            limits::MAX_LOG_LINES
        ];
        validate_logs(&lines).unwrap();
        let bytes = encode(&Envelope::new(Payload::Logs {
            container: ContainerId([0; 32]),
            lines,
        }))
        .unwrap();
        assert!(bytes.len() <= MAX_FRAME_LEN, "{}", bytes.len());
    }

    #[test]
    fn limits_are_enforced() {
        let mut l = max_list();
        l.containers.push(l.containers[0].clone());
        assert!(l.validate().is_err());
        let mut l = max_list();
        l.containers[0].name.push('x');
        assert!(l.validate().is_err());
        let mut l = max_list();
        l.containers[0].cpu_permille = Some(1001);
        assert!(l.validate().is_err());
        let long = [LogLine {
            stderr: false,
            text: "x".repeat(limits::MAX_LOG_LINE_LEN + 1),
        }];
        assert!(validate_logs(&long).is_err());
        assert_eq!(truncate_to("héllo", 2), "h".to_string());
    }
}
