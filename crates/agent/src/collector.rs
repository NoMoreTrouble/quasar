//! Local metrics collection with `sysinfo`.
//!
//! Sampling is blocking (it reads `/proc`, WMI, `IOKit`…), so the server runs
//! it on a dedicated thread. Rates (network, disk) and CPU usage are deltas
//! between two consecutive samples, so the first snapshot after start-up
//! reports zero rates.

use std::cmp::Reverse;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use quasar_core::metrics::{
    CpuMetrics, DiskMetrics, GpuMetrics, HostInfo, LoadAverage, MemoryMetrics, MetricsSnapshot,
    NetworkMetrics, ProcessMetrics, Temperature, limits, ratio_to_permille, truncate_label,
};
use sysinfo::{Components, Disks, Gpus, Networks, ProcessesToUpdate, System};

/// Anything that can produce snapshots: the real collector or a test double.
///
/// Not required to be `Send`: some platform handles (e.g. NVML on Linux) are
/// thread-bound, so the server builds the source *inside* its sampler thread.
pub trait MetricsSource: 'static {
    /// Static host description.
    fn host_info(&self) -> HostInfo;
    /// Takes one sample. Must always return a snapshot that validates.
    fn sample(&mut self) -> MetricsSnapshot;
}

/// Collector backed by `sysinfo`. Subsystems that are unsupported on the
/// current platform are simply reported as empty (graceful degradation).
pub struct SysinfoCollector {
    system: Option<System>,
    networks: Option<Networks>,
    disks: Option<Disks>,
    components: Option<Components>,
    gpus: Option<Gpus>,
    last_sample: Instant,
    top_processes: usize,
}

impl SysinfoCollector {
    /// Creates the collector and takes the baseline readings.
    ///
    /// `top_processes` is clamped to [`limits::MAX_PROCESSES`].
    pub fn new(top_processes: usize) -> Self {
        let mut system = log_unsupported("system", System::new());
        if let Some(s) = system.as_mut() {
            s.refresh_cpu_all();
            s.refresh_memory();
            s.refresh_processes(ProcessesToUpdate::All, true);
        }
        Self {
            system,
            networks: log_unsupported("networks", Networks::new_with_refreshed_list()),
            disks: log_unsupported("disks", Disks::new_with_refreshed_list()),
            components: log_unsupported("components", Components::new_with_refreshed_list()),
            gpus: log_unsupported("gpus", Gpus::new_with_refreshed_list()),
            last_sample: Instant::now(),
            top_processes: top_processes.min(limits::MAX_PROCESSES),
        }
    }
}

fn log_unsupported<T, E: std::fmt::Display>(what: &str, r: Result<T, E>) -> Option<T> {
    r.map_err(|e| tracing::warn!(subsystem = what, error = %e, "metrics subsystem unavailable"))
        .ok()
}

impl MetricsSource for SysinfoCollector {
    fn host_info(&self) -> HostInfo {
        let cpu_brand = self
            .system
            .as_ref()
            .and_then(|s| s.cpus().first())
            .map(|c| c.brand().trim().to_owned())
            .unwrap_or_default();
        let logical = self.system.as_ref().map_or(0, |s| s.cpus().len());
        let os = System::long_os_version()
            .or_else(|_| System::name())
            .unwrap_or_else(|_| std::env::consts::OS.to_owned());
        HostInfo {
            hostname: truncate_label(&System::host_name().unwrap_or_default()),
            os: truncate_label(&os),
            kernel: truncate_label(&System::kernel_version().unwrap_or_default()),
            cpu_brand: truncate_label(&cpu_brand),
            cpu_arch: truncate_label(&System::cpu_arch()),
            logical_cores: saturate_u16(logical),
            physical_cores: System::physical_core_count().ok().map(saturate_u16),
            agent_version: truncate_label(env!("CARGO_PKG_VERSION")),
        }
    }

    fn sample(&mut self) -> MetricsSnapshot {
        let now = Instant::now();
        let elapsed = now
            .duration_since(self.last_sample)
            .max(Duration::from_millis(1));
        self.last_sample = now;

        let (cpu, memory, processes) = match self.system.as_mut() {
            Some(s) => {
                s.refresh_cpu_all();
                s.refresh_memory();
                s.refresh_processes(ProcessesToUpdate::All, true);
                (
                    cpu_metrics(s),
                    memory_metrics(s),
                    top_processes(s, self.top_processes),
                )
            }
            None => (empty_cpu(), empty_memory(), Vec::new()),
        };

        MetricsSnapshot {
            timestamp_ms: unix_ms(),
            uptime_s: System::uptime().unwrap_or(0),
            cpu,
            load: System::load_average().ok().map(|l| LoadAverage {
                one_centi: centi(l.one),
                five_centi: centi(l.five),
                fifteen_centi: centi(l.fifteen),
            }),
            memory,
            disks: self
                .disks
                .as_mut()
                .map(|d| disk_metrics(d, elapsed))
                .unwrap_or_default(),
            networks: self
                .networks
                .as_mut()
                .map(|n| network_metrics(n, elapsed))
                .unwrap_or_default(),
            temperatures: self
                .components
                .as_mut()
                .map(temperatures)
                .unwrap_or_default(),
            gpus: self.gpus.as_mut().map(gpu_metrics).unwrap_or_default(),
            processes,
        }
    }
}

fn cpu_metrics(s: &System) -> CpuMetrics {
    let cpus = s.cpus().iter().take(limits::MAX_CORES);
    CpuMetrics {
        total_permille: ratio_to_permille(s.global_cpu_usage() / 100.0),
        per_core_permille: cpus
            .clone()
            .map(|c| ratio_to_permille(c.usage() / 100.0))
            .collect(),
        per_core_mhz: cpus
            .map(|c| u32::try_from(c.frequency()).unwrap_or(u32::MAX))
            .collect(),
    }
}

fn memory_metrics(s: &System) -> MemoryMetrics {
    let total = s.total_memory();
    let swap_total = s.total_swap();
    // Clamp: some platforms briefly report used > total during refresh.
    MemoryMetrics {
        total_bytes: total,
        used_bytes: s.used_memory().min(total),
        available_bytes: s.available_memory().min(total),
        swap_total_bytes: swap_total,
        swap_used_bytes: s.used_swap().min(swap_total),
    }
}

fn top_processes(s: &System, n: usize) -> Vec<ProcessMetrics> {
    // sysinfo reports per-process CPU as % of *one* core (0..100×cores);
    // normalise to the whole machine.
    #[allow(clippy::cast_precision_loss)] // core counts are tiny
    let cores = s.cpus().len().max(1) as f32;
    let mut procs: Vec<ProcessMetrics> = s
        .processes()
        .values()
        // On Linux threads are listed as tasks: keep real processes only.
        .filter(|p| p.thread_kind().is_none())
        .map(|p| ProcessMetrics {
            pid: p.pid().as_u32(),
            name: truncate_label(&p.name().to_string_lossy()),
            cpu_permille: ratio_to_permille(p.cpu_usage() / 100.0 / cores),
            memory_bytes: p.memory(),
        })
        .collect();
    procs.sort_unstable_by_key(|p| (Reverse(p.cpu_permille), Reverse(p.memory_bytes), p.pid));
    procs.truncate(n);
    procs
}

fn disk_metrics(disks: &mut Disks, elapsed: Duration) -> Vec<DiskMetrics> {
    disks.refresh(true);
    let mut out: Vec<DiskMetrics> = disks
        .iter()
        .filter(|d| d.total_space() > 0)
        .map(|d| {
            let usage = d.usage();
            DiskMetrics {
                name: truncate_label(&d.name().to_string_lossy()),
                mount_point: truncate_label(&d.mount_point().to_string_lossy()),
                total_bytes: d.total_space(),
                available_bytes: d.available_space().min(d.total_space()),
                read_bytes_per_s: per_second(usage.read_bytes, elapsed),
                write_bytes_per_s: per_second(usage.written_bytes, elapsed),
            }
        })
        .collect();
    out.sort_unstable_by_key(|d| Reverse(d.total_bytes));
    out.truncate(limits::MAX_DISKS);
    out
}

fn network_metrics(networks: &mut Networks, elapsed: Duration) -> Vec<NetworkMetrics> {
    networks.refresh(true);
    let mut out: Vec<NetworkMetrics> = networks
        .iter()
        .map(|(name, data)| NetworkMetrics {
            name: truncate_label(&name.to_string_lossy()),
            rx_bytes_per_s: per_second(data.received(), elapsed),
            tx_bytes_per_s: per_second(data.transmitted(), elapsed),
            rx_total_bytes: data.total_received(),
            tx_total_bytes: data.total_transmitted(),
        })
        .collect();
    out.sort_unstable_by_key(|n| {
        (
            Reverse(n.rx_total_bytes.saturating_add(n.tx_total_bytes)),
            n.name.clone(),
        )
    });
    out.truncate(limits::MAX_NETWORKS);
    out
}

fn temperatures(components: &mut Components) -> Vec<Temperature> {
    components.refresh(true);
    let mut out: Vec<Temperature> = components
        .iter()
        .filter_map(|c| {
            Some(Temperature {
                label: truncate_label(c.label()),
                deci_celsius: deci(c.temperature()?)?,
                critical_deci_celsius: c.critical().and_then(deci),
            })
        })
        .collect();
    // Hottest first, so that truncation keeps the most relevant sensors.
    out.sort_unstable_by(|a, b| {
        b.deci_celsius
            .cmp(&a.deci_celsius)
            .then_with(|| a.label.cmp(&b.label))
    });
    out.truncate(limits::MAX_TEMPERATURES);
    out
}

fn gpu_metrics(gpus: &mut Gpus) -> Vec<GpuMetrics> {
    gpus.refresh(true);
    gpus.iter()
        .take(limits::MAX_GPUS)
        .map(|g| {
            let name = match (g.vendor(), g.model()) {
                (Some(v), Some(m)) => format!("{v} {m}"),
                (None, Some(m)) => m.to_owned(),
                (Some(v), None) => v.to_owned(),
                (None, None) => "GPU".to_owned(),
            };
            let total = g.total_memory();
            GpuMetrics {
                name: truncate_label(&name),
                usage_permille: g.usage().map(|u| ratio_to_permille(u / 100.0)),
                memory_total_bytes: total,
                memory_used_bytes: g.used_memory().map(|u| total.map_or(u, |t| u.min(t))),
            }
        })
        .collect()
}

fn empty_cpu() -> CpuMetrics {
    CpuMetrics {
        total_permille: 0,
        per_core_permille: Vec::new(),
        per_core_mhz: Vec::new(),
    }
}

fn empty_memory() -> MemoryMetrics {
    MemoryMetrics {
        total_bytes: 0,
        used_bytes: 0,
        available_bytes: 0,
        swap_total_bytes: 0,
        swap_used_bytes: 0,
    }
}

fn unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

fn per_second(bytes: u64, elapsed: Duration) -> u64 {
    let rate = u128::from(bytes) * 1000 / elapsed.as_millis().max(1);
    u64::try_from(rate).unwrap_or(u64::MAX)
}

fn saturate_u16(v: usize) -> u16 {
    u16::try_from(v).unwrap_or(u16::MAX)
}

/// Load average ×100, saturating; negative/NaN → 0.
fn centi(v: f64) -> u32 {
    if v.is_nan() || v <= 0.0 {
        return 0;
    }
    // Clamped below u32::MAX before the cast.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let c = (v * 100.0).round().min(f64::from(u32::MAX)) as u32;
    c
}

/// °C → tenths of °C; `None` for NaN or values outside the `i16` range.
fn deci(celsius: f32) -> Option<i16> {
    let d = (celsius * 10.0).round();
    if d.is_nan() || d < f32::from(i16::MIN) || d > f32::from(i16::MAX) {
        return None;
    }
    #[allow(clippy::cast_possible_truncation)] // range checked above
    Some(d as i16)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conversions() {
        assert_eq!(per_second(1000, Duration::from_millis(500)), 2000);
        assert_eq!(per_second(u64::MAX, Duration::from_millis(1)), u64::MAX);
        assert_eq!(centi(1.234), 123);
        assert_eq!(centi(-1.0), 0);
        assert_eq!(centi(f64::NAN), 0);
        assert_eq!(centi(1e30), u32::MAX);
        assert_eq!(deci(45.67), Some(457));
        assert_eq!(deci(-12.0), Some(-120));
        assert_eq!(deci(f32::NAN), None);
        assert_eq!(deci(1e9), None);
    }

    /// Smoke test against the real machine: whatever the platform exposes,
    /// the snapshot must validate and fit in one frame.
    #[test]
    fn real_snapshot_validates() {
        let mut c = SysinfoCollector::new(limits::MAX_PROCESSES);
        c.host_info().validate().unwrap();
        std::thread::sleep(sysinfo::MINIMUM_CPU_UPDATE_INTERVAL);
        let snap = c.sample();
        snap.validate().unwrap();
        assert!(snap.timestamp_ms > 0);
        let env = quasar_core::protocol::Envelope::new(quasar_core::protocol::Payload::Metrics(
            Box::new(snap),
        ));
        quasar_core::protocol::encode(&env).unwrap();
    }
}
