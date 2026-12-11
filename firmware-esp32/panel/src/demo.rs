//! `demo` feature: synthetic metrics once per second, to measure rendering
//! of the real dashboard on the board without an agent.

use std::sync::mpsc::Sender;
use std::time::Duration;

use quasar_core::metrics::{
    CpuMetrics, DiskMetrics, HostInfo, LoadAverage, MemoryMetrics, MetricsSnapshot, NetworkMetrics,
    ProcessMetrics, Temperature,
};

use crate::ui::{UiEvent, send};

pub fn run(tx: &Sender<UiEvent>) {
    send(
        tx,
        UiEvent::Connected(HostInfo {
            hostname: "demo".into(),
            os: "synthetic metrics".into(),
            kernel: String::new(),
            cpu_brand: String::new(),
            cpu_arch: String::new(),
            logical_cores: 8,
            physical_cores: Some(4),
            agent_version: String::new(),
        }),
    );
    for i in 0u64.. {
        send(tx, UiEvent::Snapshot(Box::new(snapshot(i))));
        std::thread::sleep(Duration::from_secs(1));
    }
}

/// Deterministic waves in permille, so that every widget changes each second.
fn snapshot(i: u64) -> MetricsSnapshot {
    let wave = |phase: u64, base: u64, amp: u64| -> u16 {
        // Triangle wave with a 20 s period, in 0..=1000.
        let t = (i + phase) % 20;
        let tri = if t < 10 { t } else { 20 - t };
        u16::try_from((base + amp * tri / 10).min(1000)).unwrap_or(1000)
    };
    let gib = 1u64 << 30;
    MetricsSnapshot {
        timestamp_ms: i * 1000,
        uptime_s: 3600 + i,
        cpu: CpuMetrics {
            total_permille: wave(0, 150, 600),
            per_core_permille: (0..8).map(|c| wave(c * 3, 50, 900)).collect(),
            per_core_mhz: vec![],
        },
        load: Some(LoadAverage {
            one_centi: 120,
            five_centi: 95,
            fifteen_centi: 80,
        }),
        memory: MemoryMetrics {
            total_bytes: 16 * gib,
            used_bytes: 6 * gib + u64::from(wave(5, 0, 1000)) * (gib / 250),
            available_bytes: 6 * gib,
            swap_total_bytes: 2 * gib,
            swap_used_bytes: gib / 4,
        },
        disks: vec![DiskMetrics {
            name: "nvme0n1p2".into(),
            mount_point: "/".into(),
            total_bytes: 1000 * gib,
            available_bytes: 420 * gib,
            read_bytes_per_s: 0,
            write_bytes_per_s: 0,
        }],
        networks: vec![NetworkMetrics {
            name: "eth0".into(),
            rx_bytes_per_s: u64::from(wave(2, 0, 1000)) * 2048,
            tx_bytes_per_s: u64::from(wave(7, 0, 1000)) * 512,
            rx_total_bytes: 0,
            tx_total_bytes: 0,
        }],
        temperatures: vec![Temperature {
            label: "CPU".into(),
            deci_celsius: 400 + i16::try_from(wave(4, 0, 300)).unwrap_or(0),
            critical_deci_celsius: Some(1000),
        }],
        gpus: vec![],
        processes: ["compiler", "browser", "editor"]
            .iter()
            .zip(1u32..)
            .map(|(name, n)| ProcessMetrics {
                pid: n,
                name: (*name).into(),
                cpu_permille: wave(u64::from(n) * 5, 0, 400),
                memory_bytes: u64::from(n) << 28,
            })
            .collect(),
    }
}
