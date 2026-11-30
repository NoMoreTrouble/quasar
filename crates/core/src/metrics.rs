//! Metric models shared by the agent and every client.
//!
//! Values use fixed-point integers (permille, deci-degrees, bytes) instead of
//! floats: they encode compactly with postcard, compare exactly in tests and
//! need no FPU work on the ESP32. Every collection is bounded by [`limits`]
//! and checked by [`MetricsSnapshot::validate`], because snapshots arrive from
//! the network.

use alloc::string::String;
use alloc::vec::Vec;
use serde::{Deserialize, Serialize};

/// Hard bounds on a snapshot. A snapshot at every limit still encodes below
/// [`crate::protocol::MAX_FRAME_LEN`] (checked by a unit test).
pub mod limits {
    /// Maximum number of logical CPU cores reported.
    pub const MAX_CORES: usize = 256;
    /// Maximum number of disks.
    pub const MAX_DISKS: usize = 16;
    /// Maximum number of network interfaces.
    pub const MAX_NETWORKS: usize = 16;
    /// Maximum number of temperature sensors.
    pub const MAX_TEMPERATURES: usize = 32;
    /// Maximum number of GPUs.
    pub const MAX_GPUS: usize = 8;
    /// Maximum number of processes (the agent sends the top N).
    pub const MAX_PROCESSES: usize = 32;
    /// Maximum length in bytes of any label (names, mount points…).
    pub const MAX_LABEL_LEN: usize = 64;
    /// Upper bound of every permille value.
    pub const PERMILLE_MAX: u16 = 1000;
}

/// A point-in-time view of one host.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MetricsSnapshot {
    /// Wall-clock time of the sample, milliseconds since the Unix epoch.
    pub timestamp_ms: u64,
    /// Host uptime in seconds.
    pub uptime_s: u64,
    /// CPU usage.
    pub cpu: CpuMetrics,
    /// Load average (not available on Windows).
    pub load: Option<LoadAverage>,
    /// RAM and swap.
    pub memory: MemoryMetrics,
    /// Mounted disks, largest first.
    pub disks: Vec<DiskMetrics>,
    /// Network interfaces, busiest first.
    pub networks: Vec<NetworkMetrics>,
    /// Temperature sensors.
    pub temperatures: Vec<Temperature>,
    /// GPUs (empty when the platform or driver exposes none).
    pub gpus: Vec<GpuMetrics>,
    /// Top processes by CPU usage.
    pub processes: Vec<ProcessMetrics>,
}

/// CPU usage. All values are permille (0–1000) of the respective capacity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CpuMetrics {
    /// Usage over all cores.
    pub total_permille: u16,
    /// Usage of each logical core.
    pub per_core_permille: Vec<u16>,
    /// Frequency of each logical core in MHz (same order; may be empty).
    pub per_core_mhz: Vec<u32>,
}

/// Load average multiplied by 100 (e.g. `150` means 1.50).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoadAverage {
    /// 1-minute load × 100.
    pub one_centi: u32,
    /// 5-minute load × 100.
    pub five_centi: u32,
    /// 15-minute load × 100.
    pub fifteen_centi: u32,
}

/// RAM and swap in bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryMetrics {
    /// Installed RAM.
    pub total_bytes: u64,
    /// RAM in use.
    pub used_bytes: u64,
    /// RAM available to new allocations (includes reclaimable caches).
    pub available_bytes: u64,
    /// Swap size.
    pub swap_total_bytes: u64,
    /// Swap in use.
    pub swap_used_bytes: u64,
}

/// One mounted disk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiskMetrics {
    /// Device name.
    pub name: String,
    /// Mount point.
    pub mount_point: String,
    /// Capacity in bytes.
    pub total_bytes: u64,
    /// Free space in bytes.
    pub available_bytes: u64,
    /// Read throughput since the previous sample, bytes/s.
    pub read_bytes_per_s: u64,
    /// Write throughput since the previous sample, bytes/s.
    pub write_bytes_per_s: u64,
}

/// One network interface.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkMetrics {
    /// Interface name.
    pub name: String,
    /// Receive throughput, bytes/s.
    pub rx_bytes_per_s: u64,
    /// Transmit throughput, bytes/s.
    pub tx_bytes_per_s: u64,
    /// Bytes received since boot.
    pub rx_total_bytes: u64,
    /// Bytes transmitted since boot.
    pub tx_total_bytes: u64,
}

/// One temperature sensor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Temperature {
    /// Sensor label.
    pub label: String,
    /// Current temperature in tenths of °C.
    pub deci_celsius: i16,
    /// Critical threshold in tenths of °C, if known.
    pub critical_deci_celsius: Option<i16>,
}

/// One GPU. Fields the driver does not expose are `None`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GpuMetrics {
    /// Vendor and model.
    pub name: String,
    /// Utilisation, permille.
    pub usage_permille: Option<u16>,
    /// Dedicated memory size in bytes.
    pub memory_total_bytes: Option<u64>,
    /// Dedicated memory in use in bytes.
    pub memory_used_bytes: Option<u64>,
}

/// One process.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcessMetrics {
    /// Process id.
    pub pid: u32,
    /// Executable name.
    pub name: String,
    /// CPU usage as permille of the *whole machine* (all cores).
    pub cpu_permille: u16,
    /// Resident memory in bytes.
    pub memory_bytes: u64,
}

/// Static description of the host, sent once per connection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostInfo {
    /// Host name.
    pub hostname: String,
    /// Operating system name and version.
    pub os: String,
    /// Kernel version.
    pub kernel: String,
    /// CPU brand string.
    pub cpu_brand: String,
    /// CPU architecture (e.g. `x86_64`).
    pub cpu_arch: String,
    /// Logical cores.
    pub logical_cores: u16,
    /// Physical cores, if known.
    pub physical_cores: Option<u16>,
    /// Agent version.
    pub agent_version: String,
}

/// Why a metrics value was rejected.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ValidationError {
    /// A collection is longer than its limit.
    #[error("{field}: {len} items exceed the limit of {max}")]
    TooMany {
        /// Offending field.
        field: &'static str,
        /// Actual length.
        len: usize,
        /// Allowed maximum.
        max: usize,
    },
    /// A label is longer than [`limits::MAX_LABEL_LEN`].
    #[error("{field}: label too long")]
    LabelTooLong {
        /// Offending field.
        field: &'static str,
    },
    /// A value is out of its admissible range (permille > 1000, used > total…).
    #[error("{field}: value out of range")]
    OutOfRange {
        /// Offending field.
        field: &'static str,
    },
}

fn check_len<T>(field: &'static str, v: &[T], max: usize) -> Result<(), ValidationError> {
    if v.len() > max {
        Err(ValidationError::TooMany {
            field,
            len: v.len(),
            max,
        })
    } else {
        Ok(())
    }
}

fn check_label(field: &'static str, s: &str) -> Result<(), ValidationError> {
    if s.len() > limits::MAX_LABEL_LEN {
        Err(ValidationError::LabelTooLong { field })
    } else {
        Ok(())
    }
}

fn check_permille(field: &'static str, v: u16) -> Result<(), ValidationError> {
    if v > limits::PERMILLE_MAX {
        Err(ValidationError::OutOfRange { field })
    } else {
        Ok(())
    }
}

fn check_le(field: &'static str, part: u64, whole: u64) -> Result<(), ValidationError> {
    if part > whole {
        Err(ValidationError::OutOfRange { field })
    } else {
        Ok(())
    }
}

impl MetricsSnapshot {
    /// Checks every bound of [`limits`] and the internal consistency of the values.
    ///
    /// # Errors
    /// The first violated rule.
    pub fn validate(&self) -> Result<(), ValidationError> {
        use limits::{
            MAX_CORES, MAX_DISKS, MAX_GPUS, MAX_NETWORKS, MAX_PROCESSES, MAX_TEMPERATURES,
        };

        check_permille("cpu.total", self.cpu.total_permille)?;
        check_len("cpu.per_core", &self.cpu.per_core_permille, MAX_CORES)?;
        check_len("cpu.per_core_mhz", &self.cpu.per_core_mhz, MAX_CORES)?;
        for &c in &self.cpu.per_core_permille {
            check_permille("cpu.per_core", c)?;
        }

        let m = &self.memory;
        check_le("memory.used", m.used_bytes, m.total_bytes)?;
        check_le("memory.available", m.available_bytes, m.total_bytes)?;
        check_le("memory.swap_used", m.swap_used_bytes, m.swap_total_bytes)?;

        check_len("disks", &self.disks, MAX_DISKS)?;
        for d in &self.disks {
            check_label("disks.name", &d.name)?;
            check_label("disks.mount_point", &d.mount_point)?;
            check_le("disks.available", d.available_bytes, d.total_bytes)?;
        }

        check_len("networks", &self.networks, MAX_NETWORKS)?;
        for n in &self.networks {
            check_label("networks.name", &n.name)?;
        }

        check_len("temperatures", &self.temperatures, MAX_TEMPERATURES)?;
        for t in &self.temperatures {
            check_label("temperatures.label", &t.label)?;
        }

        check_len("gpus", &self.gpus, MAX_GPUS)?;
        for g in &self.gpus {
            check_label("gpus.name", &g.name)?;
            if let Some(u) = g.usage_permille {
                check_permille("gpus.usage", u)?;
            }
            if let (Some(used), Some(total)) = (g.memory_used_bytes, g.memory_total_bytes) {
                check_le("gpus.memory_used", used, total)?;
            }
        }

        check_len("processes", &self.processes, MAX_PROCESSES)?;
        for p in &self.processes {
            check_label("processes.name", &p.name)?;
            check_permille("processes.cpu", p.cpu_permille)?;
        }
        Ok(())
    }
}

impl HostInfo {
    /// Checks label lengths.
    ///
    /// # Errors
    /// The first violated rule.
    pub fn validate(&self) -> Result<(), ValidationError> {
        check_label("host.hostname", &self.hostname)?;
        check_label("host.os", &self.os)?;
        check_label("host.kernel", &self.kernel)?;
        check_label("host.cpu_brand", &self.cpu_brand)?;
        check_label("host.cpu_arch", &self.cpu_arch)?;
        check_label("host.agent_version", &self.agent_version)
    }
}

/// Truncates `s` to at most [`limits::MAX_LABEL_LEN`] bytes on a character
/// boundary. Producers use it so that their snapshots always validate.
pub fn truncate_label(s: &str) -> String {
    let mut end = s.len().min(limits::MAX_LABEL_LEN);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    String::from(s.get(..end).unwrap_or_default())
}

/// Formats a byte count with binary units (`"1.5 GiB"`, `"512 B"`).
pub fn human_bytes(bytes: u64) -> String {
    const UNITS: [&str; 7] = ["B", "KiB", "MiB", "GiB", "TiB", "PiB", "EiB"];
    #[allow(clippy::cast_precision_loss)] // display only
    let mut v = bytes as f64;
    let mut unit = 0;
    while v >= 1024.0 && unit + 1 < UNITS.len() {
        v /= 1024.0;
        unit += 1;
    }
    match UNITS.get(unit) {
        Some(name) if unit > 0 => alloc::format!("{v:.1} {name}"),
        _ => alloc::format!("{bytes} B"),
    }
}

/// Converts a ratio in `[0, 1]` (values outside are clamped, NaN → 0) to permille.
pub fn ratio_to_permille(ratio: f32) -> u16 {
    if ratio.is_nan() {
        return 0;
    }
    // Clamped to [0, 1000.5) first, so the cast cannot truncate or wrap.
    // (`f32::round` is not available in `core`; values are non-negative.)
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let v = (ratio.clamp(0.0, 1.0) * 1000.0 + 0.5) as u16;
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{Envelope, MAX_FRAME_LEN, Payload, encode};
    use alloc::vec;

    fn label(n: usize) -> String {
        "x".repeat(n)
    }

    /// A snapshot with every collection at its limit and maximal values.
    pub(crate) fn max_snapshot() -> MetricsSnapshot {
        use limits::*;
        let l = label(MAX_LABEL_LEN);
        MetricsSnapshot {
            timestamp_ms: u64::MAX,
            uptime_s: u64::MAX,
            cpu: CpuMetrics {
                total_permille: 1000,
                per_core_permille: vec![1000; MAX_CORES],
                per_core_mhz: vec![u32::MAX; MAX_CORES],
            },
            load: Some(LoadAverage {
                one_centi: u32::MAX,
                five_centi: u32::MAX,
                fifteen_centi: u32::MAX,
            }),
            memory: MemoryMetrics {
                total_bytes: u64::MAX,
                used_bytes: u64::MAX,
                available_bytes: u64::MAX,
                swap_total_bytes: u64::MAX,
                swap_used_bytes: u64::MAX,
            },
            disks: vec![
                DiskMetrics {
                    name: l.clone(),
                    mount_point: l.clone(),
                    total_bytes: u64::MAX,
                    available_bytes: u64::MAX,
                    read_bytes_per_s: u64::MAX,
                    write_bytes_per_s: u64::MAX,
                };
                MAX_DISKS
            ],
            networks: vec![
                NetworkMetrics {
                    name: l.clone(),
                    rx_bytes_per_s: u64::MAX,
                    tx_bytes_per_s: u64::MAX,
                    rx_total_bytes: u64::MAX,
                    tx_total_bytes: u64::MAX,
                };
                MAX_NETWORKS
            ],
            temperatures: vec![
                Temperature {
                    label: l.clone(),
                    deci_celsius: i16::MIN,
                    critical_deci_celsius: Some(i16::MIN),
                };
                MAX_TEMPERATURES
            ],
            gpus: vec![
                GpuMetrics {
                    name: l.clone(),
                    usage_permille: Some(1000),
                    memory_total_bytes: Some(u64::MAX),
                    memory_used_bytes: Some(u64::MAX),
                };
                MAX_GPUS
            ],
            processes: vec![
                ProcessMetrics {
                    pid: u32::MAX,
                    name: l,
                    cpu_permille: 1000,
                    memory_bytes: u64::MAX,
                };
                MAX_PROCESSES
            ],
        }
    }

    #[test]
    fn max_snapshot_is_valid_and_fits_in_a_frame() {
        let snap = max_snapshot();
        snap.validate().unwrap();
        let bytes = encode(&Envelope::new(Payload::Metrics(alloc::boxed::Box::new(
            snap,
        ))))
        .unwrap();
        assert!(bytes.len() <= MAX_FRAME_LEN, "{} bytes", bytes.len());
    }

    #[test]
    fn rejects_too_many_processes() {
        let mut snap = max_snapshot();
        snap.processes.push(snap.processes[0].clone());
        assert!(matches!(
            snap.validate(),
            Err(ValidationError::TooMany {
                field: "processes",
                ..
            })
        ));
    }

    #[test]
    fn rejects_long_label() {
        let mut snap = max_snapshot();
        snap.disks[3].mount_point.push('y');
        assert_eq!(
            snap.validate(),
            Err(ValidationError::LabelTooLong {
                field: "disks.mount_point"
            })
        );
    }

    #[test]
    fn rejects_out_of_range_values() {
        let mut snap = max_snapshot();
        snap.cpu.per_core_permille[0] = 1001;
        assert!(snap.validate().is_err());

        let mut snap = max_snapshot();
        snap.memory.used_bytes = 2;
        snap.memory.total_bytes = 1;
        snap.memory.available_bytes = 0;
        assert_eq!(
            snap.validate(),
            Err(ValidationError::OutOfRange {
                field: "memory.used"
            })
        );
    }

    #[test]
    fn truncate_label_respects_char_boundaries() {
        assert_eq!(truncate_label("eth0"), "eth0");
        let long = "é".repeat(40); // 80 bytes
        let t = truncate_label(&long);
        assert!(t.len() <= limits::MAX_LABEL_LEN);
        assert_eq!(t, "é".repeat(32));
        assert_eq!(truncate_label(&label(100)).len(), limits::MAX_LABEL_LEN);
        assert_eq!(truncate_label(""), String::new());
    }

    #[test]
    fn bytes_formatting() {
        assert_eq!(human_bytes(0), "0 B");
        assert_eq!(human_bytes(1023), "1023 B");
        assert_eq!(human_bytes(1536), "1.5 KiB");
        assert_eq!(human_bytes(u64::MAX), "16.0 EiB");
    }

    #[test]
    fn ratio_conversion() {
        assert_eq!(ratio_to_permille(0.0), 0);
        assert_eq!(ratio_to_permille(0.4567), 457);
        assert_eq!(ratio_to_permille(1.0), 1000);
        assert_eq!(ratio_to_permille(7.0), 1000);
        assert_eq!(ratio_to_permille(-1.0), 0);
        assert_eq!(ratio_to_permille(f32::NAN), 0);
    }
}
