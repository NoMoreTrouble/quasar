//! Shared Slint UI: the data-driven widget library, the dashboard and the
//! desktop window, plus the glue that turns `quasar-core` data (snapshots,
//! themes, layouts) into Slint properties.
//!
//! The `.slint` files under `ui/` are split so that `globals.slint`,
//! `widgets.slint` and `dashboard.slint` stay MCU-compatible (no
//! std-widgets). Without the `desktop` feature only those are compiled, with
//! the Slint MCU feature set: the ESP32 firmware uses the crate that way.
#![deny(unsafe_code)]
// Generated code is not under our lint policy (it uses `unsafe` internally).
#[allow(
    unsafe_code,
    missing_docs,
    clippy::all,
    clippy::todo,
    clippy::dbg_macro,
    clippy::print_stdout,
    unreachable_pub,
    clippy::pedantic,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]
mod generated {
    slint::include_modules!();
}

use std::collections::VecDeque;
use std::rc::Rc;

#[cfg(feature = "desktop")]
pub use generated::{ContainerRow, DiscoveredRow, LogRow, MainWindow};
pub use generated::{DashboardWindow, ListRow, Metrics, PanelWindow, Theme, WidgetItem};
use quasar_core::layout::{LayoutDoc, Viewport, compute};
use quasar_core::metrics::{GpuMetrics, HostInfo, LoadAverage, MetricsSnapshot, human_bytes};
use quasar_core::theme::{Color, Theme as ThemeSpec};
use slint::{ComponentHandle, Global, Model, ModelRc, SharedString, VecModel};

/// Number of samples kept for sparklines.
pub const HISTORY_LEN: usize = 120;

/// Rolling history of the values drawn as sparklines.
#[derive(Debug, Default)]
pub struct History {
    cpu: VecDeque<u16>,
    mem: VecDeque<u16>,
    rx: VecDeque<u64>,
    tx: VecDeque<u64>,
}

fn push<T>(q: &mut VecDeque<T>, v: T) {
    if q.len() == HISTORY_LEN {
        q.pop_front();
    }
    q.push_back(v);
}

impl History {
    /// Records one snapshot.
    pub fn record(&mut self, s: &MetricsSnapshot) {
        push(&mut self.cpu, s.cpu.total_permille);
        push(
            &mut self.mem,
            permille(s.memory.used_bytes, s.memory.total_bytes),
        );
        let (rx, tx) = s.networks.iter().fold((0u64, 0u64), |(r, t), n| {
            (
                r.saturating_add(n.rx_bytes_per_s),
                t.saturating_add(n.tx_bytes_per_s),
            )
        });
        push(&mut self.rx, rx);
        push(&mut self.tx, tx);
    }

    /// Forgets everything (e.g. after switching host).
    pub fn clear(&mut self) {
        *self = Self::default();
    }
}

/// `used / total` as permille, 0 when `total` is 0.
fn permille(used: u64, total: u64) -> u16 {
    if total == 0 {
        return 0;
    }
    u16::try_from((u128::from(used) * 1000 / u128::from(total)).min(1000)).unwrap_or(1000)
}

fn ratio(permille: u16) -> f32 {
    f32::from(permille.min(1000)) / 1000.0
}

/// SVG path commands for a sparkline in a 100×100 viewbox: samples are
/// right-aligned over [`HISTORY_LEN`] slots, `0.0` at the bottom, `1.0` at the top.
pub fn sparkline(values: impl ExactSizeIterator<Item = f32>) -> String {
    use std::fmt::Write as _;
    let n = values.len();
    if n < 2 {
        return String::new();
    }
    #[allow(clippy::cast_precision_loss)] // ≤ HISTORY_LEN
    let step = 100.0 / (HISTORY_LEN - 1) as f32;
    #[allow(clippy::cast_precision_loss)]
    let x0 = 100.0 - step * (n - 1) as f32;
    let mut out = String::with_capacity(n * 14);
    for (i, v) in values.enumerate() {
        #[allow(clippy::cast_precision_loss)]
        let x = x0 + step * i as f32;
        let y = 98.0 - v.clamp(0.0, 1.0) * 96.0;
        let _ = write!(out, "{}{x:.1} {y:.1} ", if i == 0 { "M" } else { "L" });
    }
    out.truncate(out.trim_end().len());
    out
}

fn scaled(q: &VecDeque<u64>, max: u64) -> impl ExactSizeIterator<Item = f32> + '_ {
    #[allow(clippy::cast_precision_loss)] // display only
    q.iter()
        .map(move |&v| if max == 0 { 0.0 } else { v as f32 / max as f32 })
}

fn slint_color(c: Color) -> slint::Color {
    let (r, g, b) = c.components();
    slint::Color::from_rgb_u8(r, g, b)
}

/// Pushes theme tokens into the `Theme` global of any generated component.
pub fn apply_theme<C>(component: &C, theme: &ThemeSpec)
where
    C: ComponentHandle,
    for<'a> Theme<'a>: Global<'a, C>,
{
    let g = Theme::get(component);
    let p = theme.palette;
    let typo = theme.typography;
    g.set_background(slint_color(p.background));
    g.set_surface(slint_color(p.surface));
    g.set_border(slint_color(p.border));
    g.set_text(slint_color(p.text));
    g.set_text_muted(slint_color(p.text_muted));
    g.set_accent(slint_color(p.accent));
    g.set_accent_alt(slint_color(p.accent_alt));
    g.set_good(slint_color(p.good));
    g.set_warning(slint_color(p.warning));
    g.set_critical(slint_color(p.critical));
    let base = f32::from(typo.base_size_dp);
    let pct = |percent: u16| base * f32::from(percent) / 100.0;
    g.set_font(base);
    g.set_title_font(pct(typo.title_pct));
    g.set_value_font(pct(typo.value_pct));
    g.set_small_font(pct(typo.small_pct));
    g.set_radius(f32::from(theme.radius_dp));
    g.set_spacing(f32::from(theme.spacing_dp));
}

/// Brings the model in `current` to `new` in place, touching only the rows
/// that changed, and returns `None`; returns a fresh model to set when
/// `current` is not one of ours (the empty default of the `.slint` file).
///
/// Replacing a model makes Slint rebuild every repeated element and redraw
/// the whole widget even when nothing changed: on the ESP32 panel that was
/// most of the screen at every snapshot, ≈ 150 ms of rendering (M6).
fn sync_model<T: Clone + PartialEq + 'static>(
    current: &ModelRc<T>,
    new: Vec<T>,
) -> Option<ModelRc<T>> {
    let Some(model) = current.as_any().downcast_ref::<VecModel<T>>() else {
        return Some(ModelRc::from(Rc::new(VecModel::from(new))));
    };
    let old_len = model.row_count();
    let new_len = new.len();
    for (i, value) in new.into_iter().enumerate() {
        if i >= old_len {
            model.push(value);
        } else if model.row_data(i).as_ref() != Some(&value) {
            model.set_row_data(i, value);
        }
    }
    for i in (new_len..old_len).rev() {
        model.remove(i);
    }
    None
}

fn row(label: impl Into<SharedString>, value: impl Into<SharedString>, ratio: f32) -> ListRow {
    ListRow {
        label: label.into(),
        value: value.into(),
        ratio,
    }
}

/// Formats an uptime as `3d 04h12m`.
pub fn format_uptime(secs: u64) -> String {
    format!(
        "{}d {:02}h{:02}m",
        secs / 86_400,
        secs % 86_400 / 3600,
        secs % 3600 / 60
    )
}

fn deci(v: i16) -> String {
    format!("{}.{}°C", v / 10, (v % 10).abs())
}

/// Pushes the host description into the `Metrics` global.
pub fn apply_host<C>(component: &C, host: &HostInfo)
where
    C: ComponentHandle,
    for<'a> Metrics<'a>: Global<'a, C>,
{
    let g = Metrics::get(component);
    g.set_hostname(host.hostname.as_str().into());
    g.set_os(host.os.as_str().into());
}

/// Pushes a snapshot (and the history it extends) into the `Metrics` global.
pub fn apply_snapshot<C>(component: &C, snap: &MetricsSnapshot, history: &History)
where
    C: ComponentHandle,
    for<'a> Metrics<'a>: Global<'a, C>,
{
    let metrics = Metrics::get(component);
    metrics.set_uptime(format_uptime(snap.uptime_s).into());
    set_cpu_and_memory(&metrics, snap);
    set_network(&metrics, history);
    set_lists(&metrics, snap);
}

fn format_load(load: Option<LoadAverage>) -> String {
    let centi = |v: u32| format!("{}.{:02}", v / 100, v % 100);
    load.map_or_else(
        || "n/a".to_owned(),
        |avg| {
            format!(
                "{}  {}  {}",
                centi(avg.one_centi),
                centi(avg.five_centi),
                centi(avg.fifteen_centi)
            )
        },
    )
}

fn set_cpu_and_memory(metrics: &Metrics<'_>, snap: &MetricsSnapshot) {
    metrics.set_cpu(ratio(snap.cpu.total_permille));
    let cores: Vec<f32> = snap
        .cpu
        .per_core_permille
        .iter()
        .map(|&c| ratio(c))
        .collect();
    if let Some(m) = sync_model(&metrics.get_cores(), cores) {
        metrics.set_cores(m);
    }
    metrics.set_load(format_load(snap.load).into());

    let mem = &snap.memory;
    metrics.set_mem_ratio(ratio(permille(mem.used_bytes, mem.total_bytes)));
    metrics.set_mem_text(
        format!(
            "{} / {}",
            human_bytes(mem.used_bytes),
            human_bytes(mem.total_bytes)
        )
        .into(),
    );
    metrics.set_swap_ratio(ratio(permille(mem.swap_used_bytes, mem.swap_total_bytes)));
    metrics.set_swap_text(
        format!(
            "{} / {}",
            human_bytes(mem.swap_used_bytes),
            human_bytes(mem.swap_total_bytes)
        )
        .into(),
    );
}

fn set_network(metrics: &Metrics<'_>, history: &History) {
    let rx = history.rx.back().copied().unwrap_or(0);
    let tx = history.tx.back().copied().unwrap_or(0);
    metrics.set_net_rx(format!("{}/s", human_bytes(rx)).into());
    metrics.set_net_tx(format!("{}/s", human_bytes(tx)).into());
    metrics.set_cpu_history(sparkline(history.cpu.iter().map(|&v| ratio(v))).into());
    metrics.set_mem_history(sparkline(history.mem.iter().map(|&v| ratio(v))).into());
    let net_max = history
        .rx
        .iter()
        .chain(history.tx.iter())
        .copied()
        .max()
        .unwrap_or(0);
    metrics.set_net_rx_history(sparkline(scaled(&history.rx, net_max)).into());
    metrics.set_net_tx_history(sparkline(scaled(&history.tx, net_max)).into());
}

fn set_lists(metrics: &Metrics<'_>, snap: &MetricsSnapshot) {
    set_rows(
        &metrics.get_disks(),
        |m| metrics.set_disks(m),
        snap.disks
            .iter()
            .map(|disk| {
                let used = disk.total_bytes.saturating_sub(disk.available_bytes);
                row(
                    disk.mount_point.as_str(),
                    format!("{} / {}", human_bytes(used), human_bytes(disk.total_bytes)),
                    ratio(permille(used, disk.total_bytes)),
                )
            })
            .collect(),
    );
    set_rows(
        &metrics.get_processes(),
        |m| metrics.set_processes(m),
        snap.processes
            .iter()
            .map(|proc| {
                let cpu = proc.cpu_permille;
                let value = format!(
                    "{}.{}%  {}",
                    cpu / 10,
                    cpu % 10,
                    human_bytes(proc.memory_bytes)
                );
                row(proc.name.as_str(), value, -1.0)
            })
            .collect(),
    );
    set_rows(
        &metrics.get_temperatures(),
        |m| metrics.set_temperatures(m),
        snap.temperatures
            .iter()
            .map(|temp| {
                let fill = temp
                    .critical_deci_celsius
                    .filter(|crit| *crit > 0)
                    .map_or(-1.0, |crit| {
                        f32::from(temp.deci_celsius.max(0)) / f32::from(crit)
                    });
                row(temp.label.as_str(), deci(temp.deci_celsius), fill)
            })
            .collect(),
    );
    set_rows(
        &metrics.get_gpus(),
        |m| metrics.set_gpus(m),
        snap.gpus.iter().map(gpu_row).collect(),
    );
}

/// Updates a list property in place (see [`sync_model`]).
fn set_rows(current: &ModelRc<ListRow>, set: impl FnOnce(ModelRc<ListRow>), new: Vec<ListRow>) {
    if let Some(m) = sync_model(current, new) {
        set(m);
    }
}

fn gpu_row(gpu: &GpuMetrics) -> ListRow {
    let usage = gpu
        .usage_permille
        .map_or_else(|| "n/a".to_owned(), |u| format!("{}%", u / 10));
    let mem = match (gpu.memory_used_bytes, gpu.memory_total_bytes) {
        (Some(used), Some(total)) => format!("  {} / {}", human_bytes(used), human_bytes(total)),
        _ => String::new(),
    };
    row(
        gpu.name.as_str(),
        format!("{usage}{mem}"),
        gpu.usage_permille.map_or(-1.0, ratio),
    )
}

/// One-line summary of a container for list widgets.
pub fn container_summary(c: &quasar_core::containers::ContainerInfo) -> String {
    use quasar_core::containers::ContainerState as S;
    let state = match c.state {
        S::Running => "running",
        S::Paused => "paused",
        S::Restarting => "restarting",
        S::Exited => "exited",
        S::Created => "created",
        S::Removing => "removing",
        S::Dead => "dead",
        S::Unknown => "unknown",
    };
    match (c.cpu_permille, c.mem_bytes) {
        (Some(cpu), Some(mem)) => {
            format!(
                "{state} · {}.{}% · {}",
                cpu / 10,
                cpu % 10,
                human_bytes(mem)
            )
        }
        _ => state.to_owned(),
    }
}

/// Pushes the container list into the `Metrics` global (dashboard widget).
pub fn apply_containers<C>(component: &C, list: &quasar_core::containers::ContainerList)
where
    C: ComponentHandle,
    for<'a> Metrics<'a>: Global<'a, C>,
{
    let items = if list.available {
        list.containers
            .iter()
            .map(|c| {
                row(
                    c.name.as_str(),
                    container_summary(c),
                    c.cpu_permille.map_or(-1.0, ratio),
                )
            })
            .collect()
    } else {
        vec![row("Docker not available", "", -1.0)]
    };
    let metrics = Metrics::get(component);
    set_rows(
        &metrics.get_containers(),
        |m| metrics.set_containers(m),
        items,
    );
}

/// Runs the layout engine for a window of `width`×`height` logical pixels at
/// `scale` physical pixels per logical pixel, and returns the visible widgets
/// in logical pixels, ready for the `widgets` property.
pub fn layout_items(doc: &LayoutDoc, width: f32, height: f32, scale: f32) -> Vec<WidgetItem> {
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    let to_px = |v: f32| -> u32 {
        // Clamped to the u32 range before the cast.
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            clippy::cast_precision_loss
        )]
        let px = (v.max(0.0) * scale).min(u32::MAX as f32) as u32;
        px
    };
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let scale_milli = (scale * 1000.0).round().clamp(1.0, 1_000_000.0) as u32;
    let vp = Viewport {
        width_px: to_px(width),
        height_px: to_px(height),
        scale_milli,
    };
    #[allow(clippy::cast_precision_loss)] // pixel coordinates
    let logical = |px: u32| px as f32 / scale;
    compute(doc, &vp)
        .placements
        .iter()
        .filter(|p| p.visible)
        .map(|p| WidgetItem {
            kind: i32::from(p.widget.id()),
            x: logical(p.rect.x),
            y: logical(p.rect.y),
            width: logical(p.rect.width),
            height: logical(p.rect.height),
            rows: i32::from(p.widget.rows()),
        })
        .collect()
}

/// Wraps widget items in a model for the `widgets` property.
pub fn widgets_model(items: Vec<WidgetItem>) -> ModelRc<WidgetItem> {
    ModelRc::from(Rc::new(VecModel::from(items)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sparkline_shape() {
        assert_eq!(sparkline([0.5].into_iter()), "");
        let s = sparkline([0.0, 1.0].into_iter());
        assert!(s.starts_with('M') && s.contains(" L"), "{s}");
        assert!(s.ends_with("100.0 2.0"), "{s}");
        // Out-of-range values are clamped.
        assert_eq!(sparkline([-5.0, 5.0].into_iter()), s);
    }

    #[test]
    fn history_is_bounded() {
        let mut h = History::default();
        let snap = crate::tests::sample();
        for _ in 0..HISTORY_LEN * 2 {
            h.record(&snap);
        }
        assert_eq!(h.cpu.len(), HISTORY_LEN);
        h.clear();
        assert_eq!(h.cpu.len(), 0);
    }

    #[test]
    fn layout_items_scale_back_to_logical() {
        let doc = quasar_core::layout::default_layout();
        let a = layout_items(&doc, 1280.0, 720.0, 1.0);
        let b = layout_items(&doc, 1280.0, 720.0, 2.0);
        assert_eq!(a.len(), b.len());
        for (x, y) in a.iter().zip(&b) {
            assert!((x.width - y.width).abs() <= 1.0);
        }
        assert_eq!(layout_items(&doc, 0.0, 0.0, f32::NAN).len(), 0);
    }

    #[test]
    fn sync_model_updates_in_place() {
        // The `.slint` default is not a VecModel: a fresh model is returned.
        let default: ModelRc<i32> = ModelRc::default();
        let model = sync_model(&default, vec![1, 2, 3]).expect("fresh model");
        let rows = |m: &ModelRc<i32>| m.iter().collect::<Vec<_>>();
        assert_eq!(rows(&model), [1, 2, 3]);

        // Ours: updated in place (same model), only to the new contents.
        assert!(sync_model(&model, vec![1, 5, 3]).is_none());
        assert_eq!(rows(&model), [1, 5, 3]);
        assert!(sync_model(&model, vec![1, 5, 3, 4, 6]).is_none());
        assert_eq!(rows(&model), [1, 5, 3, 4, 6]);
        assert!(sync_model(&model, vec![7]).is_none());
        assert_eq!(rows(&model), [7]);
        assert!(sync_model(&model, vec![]).is_none());
        assert_eq!(model.row_count(), 0);
    }

    #[test]
    fn helpers() {
        assert_eq!(format_uptime(90_061), "1d 01h01m");
        assert_eq!(permille(1, 0), 0);
        assert_eq!(permille(5, 10), 500);
        assert_eq!(permille(20, 10), 1000);
        assert_eq!(deci(-15), "-1.5°C");
    }

    pub(crate) fn sample() -> MetricsSnapshot {
        use quasar_core::metrics::{CpuMetrics, MemoryMetrics};
        MetricsSnapshot {
            timestamp_ms: 1,
            uptime_s: 1,
            cpu: CpuMetrics {
                total_permille: 420,
                per_core_permille: vec![100, 900],
                per_core_mhz: vec![],
            },
            load: None,
            memory: MemoryMetrics {
                total_bytes: 10,
                used_bytes: 5,
                available_bytes: 5,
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
