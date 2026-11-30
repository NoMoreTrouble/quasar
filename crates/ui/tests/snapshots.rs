//! UI snapshot tests: render the dashboard headlessly with Slint's software
//! renderer for every display profile and built-in theme, check that the
//! frames are plausible, and save them as PNG files.
//!
//! Output: `target/tmp/screenshots/*.png` (and `$QUASAR_SCREENSHOTS_DIR`
//! when set, which `cargo xtask screenshots` uses to refresh `docs/img/`).
//!
//! Pixel-exact golden images are deliberately not compared: font rasterisation
//! differs between operating systems. The checks are structural instead.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::cast_precision_loss
)] // test code

use std::path::PathBuf;
use std::rc::Rc;

use quasar_core::layout::default_layout;
use quasar_core::metrics::{
    CpuMetrics, DiskMetrics, GpuMetrics, HostInfo, LoadAverage, MemoryMetrics, MetricsSnapshot,
    NetworkMetrics, ProcessMetrics, Temperature,
};
use quasar_core::theme;
use quasar_ui::{
    DashboardWindow, History, apply_host, apply_snapshot, apply_theme, layout_items, widgets_model,
};
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, WindowAdapter};
use slint::{ComponentHandle, PhysicalSize, Rgb8Pixel};

struct TestPlatform {
    window: Rc<MinimalSoftwareWindow>,
}

impl Platform for TestPlatform {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(self.window.clone())
    }
}

fn host() -> HostInfo {
    HostInfo {
        hostname: "workstation".into(),
        os: "Linux (Arch Linux rolling)".into(),
        kernel: "6.12".into(),
        cpu_brand: "Example CPU".into(),
        cpu_arch: "x86_64".into(),
        logical_cores: 16,
        physical_cores: Some(8),
        agent_version: "0.0.1".into(),
    }
}

/// Deterministic, realistic-looking sample number `i`.
fn snapshot(i: u64) -> MetricsSnapshot {
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss
    )]
    let wave = |phase: f64, base: f64, amp: f64| -> u16 {
        ((base + amp * ((i as f64) / 7.0 + phase).sin()).clamp(0.0, 1.0) * 1000.0) as u16
    };
    let gib = 1u64 << 30;
    MetricsSnapshot {
        timestamp_ms: i * 1000,
        uptime_s: 3 * 86_400 + 4 * 3600 + 12 * 60 + i,
        cpu: CpuMetrics {
            total_permille: wave(0.0, 0.35, 0.2),
            per_core_permille: (0..16).map(|c| wave(f64::from(c), 0.3, 0.3)).collect(),
            per_core_mhz: vec![4200; 16],
        },
        load: Some(LoadAverage {
            one_centi: 182,
            five_centi: 141,
            fifteen_centi: 97,
        }),
        memory: MemoryMetrics {
            total_bytes: 32 * gib,
            used_bytes: 11 * gib + u64::from(wave(1.0, 0.5, 0.2)) * (gib / 1000),
            available_bytes: 20 * gib,
            swap_total_bytes: 4 * gib,
            swap_used_bytes: gib / 2,
        },
        disks: vec![
            DiskMetrics {
                name: "nvme0n1p2".into(),
                mount_point: "/".into(),
                total_bytes: 1000 * gib,
                available_bytes: 420 * gib,
                read_bytes_per_s: 12 << 20,
                write_bytes_per_s: 3 << 20,
            },
            DiskMetrics {
                name: "sda1".into(),
                mount_point: "/data".into(),
                total_bytes: 4000 * gib,
                available_bytes: 300 * gib,
                read_bytes_per_s: 0,
                write_bytes_per_s: 0,
            },
        ],
        networks: vec![NetworkMetrics {
            name: "enp4s0".into(),
            rx_bytes_per_s: u64::from(wave(2.0, 0.4, 0.4)) * 4096,
            tx_bytes_per_s: u64::from(wave(3.0, 0.2, 0.2)) * 2048,
            rx_total_bytes: 1 << 40,
            tx_total_bytes: 1 << 38,
        }],
        temperatures: vec![
            Temperature {
                label: "CPU package".into(),
                deci_celsius: 584,
                critical_deci_celsius: Some(1000),
            },
            Temperature {
                label: "NVMe".into(),
                deci_celsius: 412,
                critical_deci_celsius: Some(850),
            },
            Temperature {
                label: "Coolant".into(),
                deci_celsius: 297,
                critical_deci_celsius: None,
            },
        ],
        gpus: vec![GpuMetrics {
            name: "Example GPU".into(),
            usage_permille: Some(wave(4.0, 0.3, 0.25)),
            memory_total_bytes: Some(16 * gib),
            memory_used_bytes: Some(5 * gib),
        }],
        processes: [
            "compiler", "browser", "editor", "dockerd", "postgres", "music", "shell",
        ]
        .iter()
        .zip(1u32..)
        .map(|(name, n)| ProcessMetrics {
            pid: 1000 + n,
            name: (*name).into(),
            cpu_permille: u16::try_from(400 / n).unwrap(),
            memory_bytes: u64::from(n) * (300 << 20),
        })
        .collect(),
    }
}

const PROFILES: &[(&str, u32, u32)] = &[
    ("320x240", 320, 240),
    ("480x320", 480, 320),
    ("800x480", 800, 480),
    ("1024x600", 1024, 600),
    ("1024x768", 1024, 768),
    ("1280x720", 1280, 720),
    ("1920x1080", 1920, 1080),
    ("2560x1080", 2560, 1080),
    ("1080x1920", 1080, 1920),
];

fn out_dirs() -> Vec<PathBuf> {
    let mut dirs = vec![PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("screenshots")];
    if let Some(d) = std::env::var_os("QUASAR_SCREENSHOTS_DIR") {
        dirs.push(PathBuf::from(d));
    }
    for d in &dirs {
        std::fs::create_dir_all(d).unwrap();
    }
    dirs
}

fn save_png(path: &std::path::Path, w: u32, h: u32, pixels: &[Rgb8Pixel]) {
    let file = std::fs::File::create(path).unwrap();
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w, h);
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc.write_header().unwrap();
    let bytes: Vec<u8> = pixels.iter().flat_map(|p| [p.r, p.g, p.b]).collect();
    writer.write_image_data(&bytes).unwrap();
}

/// One test function: the Slint platform can only be set once per process.
#[test]
fn render_all_profiles_and_themes() {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(TestPlatform {
        window: window.clone(),
    }))
    .unwrap();

    let ui = DashboardWindow::new().unwrap();
    let layout = default_layout();
    let mut history = History::default();
    let mut last = snapshot(0);
    for i in 0..90 {
        last = snapshot(i);
        history.record(&last);
    }
    apply_host(&ui, &host());
    apply_snapshot(&ui, &last, &history);
    ui.global::<quasar_ui::Metrics<'_>>().set_connected(true);
    ui.global::<quasar_ui::Metrics<'_>>()
        .set_clock("14:32:07".into());
    ui.show().unwrap();

    let dirs = out_dirs();
    for t in theme::builtin() {
        apply_theme(&ui, &t);
        let bg = t.palette.background.components();
        let theme_slug = t.name.to_lowercase().replace(' ', "-");
        for &(name, w, h) in PROFILES {
            window.set_size(PhysicalSize::new(w, h));
            #[allow(clippy::cast_precision_loss)]
            let items = layout_items(&layout, w as f32, h as f32, 1.0);
            assert!(items.len() >= 2, "{name}: too few widgets");
            ui.set_widgets(widgets_model(items));

            let mut pixels = vec![Rgb8Pixel::new(0, 0, 0); (w * h) as usize];
            window.request_redraw();
            let drawn = window.draw_if_needed(|r| {
                r.render(&mut pixels, w as usize);
            });

            assert!(drawn, "{name}: nothing rendered");

            // Structural checks: the frame is not just background, and
            // contains enough distinct colours (cards, text, gauges, bars).
            // (The high-contrast theme has black cards on black, hence the
            // lower threshold when surface == background.)
            let non_bg = pixels.iter().filter(|p| (p.r, p.g, p.b) != bg).count();
            let ratio = non_bg as f64 / pixels.len() as f64;
            let min = if t.palette.surface == t.palette.background {
                0.02
            } else {
                0.3
            };
            assert!(
                ratio > min,
                "{name}/{theme_slug}: only {ratio:.2} of the frame is drawn"
            );
            let mut colours: Vec<(u8, u8, u8)> = pixels.iter().map(|p| (p.r, p.g, p.b)).collect();
            colours.sort_unstable();
            colours.dedup();
            assert!(
                colours.len() > 20,
                "{name}/{theme_slug}: only {} colours",
                colours.len()
            );

            for d in &dirs {
                save_png(&d.join(format!("{theme_slug}-{name}.png")), w, h, &pixels);
            }
        }
    }
}
