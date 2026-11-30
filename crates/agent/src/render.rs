//! Plain-text rendering of a snapshot for the debug CLI.

use std::fmt::Write as _;

use quasar_core::metrics::{HostInfo, MetricsSnapshot};

/// Formats a byte count with binary units (`1.5 GiB`).
pub fn human_bytes(bytes: u64) -> String {
    const UNITS: [&str; 7] = ["B", "KiB", "MiB", "GiB", "TiB", "PiB", "EiB"];
    #[allow(clippy::cast_precision_loss)] // display only
    let mut v = bytes as f64;
    let mut unit = 0;
    while v >= 1024.0 && unit + 1 < UNITS.len() {
        v /= 1024.0;
        unit += 1;
    }
    let name = UNITS.get(unit).copied().unwrap_or("B");
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{v:.1} {name}")
    }
}

fn pct(permille: u16) -> String {
    format!("{:>3}.{}%", permille / 10, permille % 10)
}

fn bar(permille: u16, width: usize) -> String {
    let filled = usize::from(permille.min(1000)) * width / 1000;
    format!("{}{}", "█".repeat(filled), "·".repeat(width - filled))
}

fn ratio(used: u64, total: u64) -> u16 {
    if total == 0 {
        0
    } else {
        u16::try_from(u128::from(used) * 1000 / u128::from(total)).unwrap_or(1000)
    }
}

fn centi(v: u32) -> String {
    format!("{}.{:02}", v / 100, v % 100)
}

/// Renders a compact multi-line dashboard.
pub fn render_text(host: &HostInfo, s: &MetricsSnapshot) -> String {
    let mut o = String::new();
    header(&mut o, host, s);
    cpu(&mut o, s);
    memory_and_disks(&mut o, s);
    devices(&mut o, s);
    processes(&mut o, s);
    o
}

fn header(o: &mut String, host: &HostInfo, s: &MetricsSnapshot) {
    let up = s.uptime_s;
    let _ = writeln!(
        o,
        "{} — {} — up {}d {:02}h{:02}m",
        host.hostname,
        host.os,
        up / 86_400,
        up % 86_400 / 3600,
        up % 3600 / 60
    );
}

fn cpu(o: &mut String, s: &MetricsSnapshot) {
    let _ = write!(
        o,
        "CPU  {} {}",
        bar(s.cpu.total_permille, 30),
        pct(s.cpu.total_permille)
    );
    if let Some(l) = s.load {
        let _ = write!(
            o,
            "   load {} {} {}",
            centi(l.one_centi),
            centi(l.five_centi),
            centi(l.fifteen_centi)
        );
    }
    o.push('\n');
    for (i, chunk) in s.cpu.per_core_permille.chunks(4).enumerate() {
        let line: Vec<String> = chunk
            .iter()
            .enumerate()
            .map(|(j, &c)| format!("{:>3} {} {}", i * 4 + j, bar(c, 8), pct(c)))
            .collect();
        let _ = writeln!(o, "  {}", line.join("  "));
    }
}

fn memory_and_disks(o: &mut String, s: &MetricsSnapshot) {
    let m = &s.memory;
    let _ = writeln!(
        o,
        "RAM  {} {} / {}",
        bar(ratio(m.used_bytes, m.total_bytes), 30),
        human_bytes(m.used_bytes),
        human_bytes(m.total_bytes)
    );
    let _ = writeln!(
        o,
        "Swap {} {} / {}",
        bar(ratio(m.swap_used_bytes, m.swap_total_bytes), 30),
        human_bytes(m.swap_used_bytes),
        human_bytes(m.swap_total_bytes)
    );
    for d in &s.disks {
        let used = d.total_bytes.saturating_sub(d.available_bytes);
        let _ = writeln!(
            o,
            "Disk {:<20} {} {} / {}  r {}/s w {}/s",
            d.mount_point,
            bar(ratio(used, d.total_bytes), 12),
            human_bytes(used),
            human_bytes(d.total_bytes),
            human_bytes(d.read_bytes_per_s),
            human_bytes(d.write_bytes_per_s)
        );
    }
}

fn devices(o: &mut String, s: &MetricsSnapshot) {
    for n in s
        .networks
        .iter()
        .filter(|n| n.rx_total_bytes.saturating_add(n.tx_total_bytes) > 0)
    {
        let _ = writeln!(
            o,
            "Net  {:<16} ↓ {}/s ↑ {}/s",
            n.name,
            human_bytes(n.rx_bytes_per_s),
            human_bytes(n.tx_bytes_per_s)
        );
    }
    for g in &s.gpus {
        let usage = g.usage_permille.map_or_else(|| "n/a".to_owned(), pct);
        let _ = writeln!(o, "GPU  {} {usage}", g.name);
    }
    if !s.temperatures.is_empty() {
        let temps: Vec<String> = s
            .temperatures
            .iter()
            .map(|t| {
                format!(
                    "{} {}.{}°C",
                    t.label,
                    t.deci_celsius / 10,
                    (t.deci_celsius % 10).abs()
                )
            })
            .collect();
        let _ = writeln!(o, "Temp {}", temps.join(" · "));
    }
}

fn processes(o: &mut String, s: &MetricsSnapshot) {
    let _ = writeln!(o, "{:>8}  {:>6}  {:>10}  NAME", "PID", "CPU", "MEM");
    for p in &s.processes {
        let _ = writeln!(
            o,
            "{:>8}  {}  {:>10}  {}",
            p.pid,
            pct(p.cpu_permille),
            human_bytes(p.memory_bytes),
            p.name
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bytes() {
        assert_eq!(human_bytes(0), "0 B");
        assert_eq!(human_bytes(1023), "1023 B");
        assert_eq!(human_bytes(1536), "1.5 KiB");
        assert_eq!(human_bytes(u64::MAX), "16.0 EiB");
    }

    #[test]
    fn bars_and_percent() {
        assert_eq!(bar(500, 4), "██··");
        assert_eq!(bar(2000, 4), "████");
        assert_eq!(pct(457), " 45.7%");
    }
}
