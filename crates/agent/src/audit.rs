//! Append-only audit log (JSON lines, mode 0600, rotation at 10 MiB).
//! See ADR-0012.

use std::io::Write as _;
use std::path::PathBuf;
use std::sync::Mutex;

use serde::Serialize;

/// Size at which `audit.log` is rotated to `audit.log.1`.
pub const ROTATE_AT: u64 = 10 * 1024 * 1024;

/// One audit event.
#[derive(Debug, Clone, Serialize)]
pub struct AuditEvent<'a> {
    /// Unix seconds.
    pub ts: u64,
    /// Device fingerprint (formatted).
    pub device: &'a str,
    /// Device name (as given at pairing).
    pub name: &'a str,
    /// Device role at the time.
    pub role: &'a str,
    /// What happened: `container.stop`, `container.remove.confirm`, `logs.open`, …
    pub event: &'a str,
    /// Target (container id/name, peer fingerprint…), if any.
    pub target: Option<&'a str>,
    /// Result: `ok`, `forbidden`, `failed: …`, …
    pub outcome: &'a str,
}

/// The audit log of an agent.
pub struct AuditLog {
    path: PathBuf,
    lock: Mutex<()>,
}

impl AuditLog {
    /// Uses `path` (created on first write).
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            lock: Mutex::new(()),
        }
    }

    /// Appends one event. Failures are reported in the service log but never
    /// interrupt the session (availability over completeness).
    pub fn record(&self, event: &AuditEvent<'_>) {
        if let Err(e) = self.try_record(event) {
            tracing::error!(error = %e, path = %self.path.display(), "cannot write the audit log");
        }
        tracing::info!(
            device = event.device,
            event = event.event,
            target = event.target.unwrap_or("-"),
            outcome = event.outcome,
            "audit"
        );
    }

    fn try_record(&self, event: &AuditEvent<'_>) -> std::io::Result<()> {
        let _guard = self
            .lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        if std::fs::metadata(&self.path).is_ok_and(|m| m.len() >= ROTATE_AT) {
            std::fs::rename(&self.path, self.path.with_extension("log.1"))?;
        }
        let mut line = serde_json::to_vec(event).map_err(std::io::Error::other)?;
        line.push(b'\n');
        let mut opts = std::fs::OpenOptions::new();
        opts.create(true).append(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            opts.mode(0o600);
        }
        opts.open(&self.path)?.write_all(&line)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appends_json_lines_and_rotates() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("audit.log");
        let log = AuditLog::new(path.clone());
        let ev = AuditEvent {
            ts: 1,
            device: "AAAA-BBBB",
            name: "laptop \"quoted\"\nnewline",
            role: "admin",
            event: "container.stop",
            target: Some("0123456789ab web"),
            outcome: "ok",
        };
        log.record(&ev);
        log.record(&ev);
        let text = std::fs::read_to_string(&path).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 2, "names with newlines must not break lines");
        let v: serde_json::Value = serde_json::from_str(lines[0]).unwrap();
        assert_eq!(v["event"], "container.stop");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            assert_eq!(
                std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        // Rotation.
        std::fs::write(&path, vec![b'x'; usize::try_from(ROTATE_AT).unwrap()]).unwrap();
        log.record(&ev);
        assert!(path.with_extension("log.1").exists());
        assert_eq!(std::fs::read_to_string(&path).unwrap().lines().count(), 1);
    }
}
