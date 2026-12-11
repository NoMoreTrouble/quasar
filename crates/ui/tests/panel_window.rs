//! Snapshots of `PanelWindow`, the ESP32 panel UI, on the display profiles of
//! M6 (16:9-ish 800×480 of the VIEWE board, 4:3 at 640×480 and 320×240):
//! not connected (status bar), connected (dashboard only) and pairing (code
//! overlay). Separate test binary: the Slint platform can be set only once
//! per process.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::cast_precision_loss
)] // test code

use std::path::PathBuf;
use std::rc::Rc;

use quasar_core::layout::default_layout;
use quasar_core::metrics::{CpuMetrics, MemoryMetrics, MetricsSnapshot};
use quasar_core::theme;
use quasar_ui::{
    History, Metrics, PanelWindow, apply_snapshot, apply_theme, layout_items, widgets_model,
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

const PROFILES: &[(&str, u32, u32)] = &[
    ("800x480", 800, 480),
    ("640x480", 640, 480),
    ("320x240", 320, 240),
];

fn snapshot() -> MetricsSnapshot {
    MetricsSnapshot {
        timestamp_ms: 1,
        uptime_s: 3600,
        cpu: CpuMetrics {
            total_permille: 420,
            per_core_permille: vec![100, 900, 300, 600],
            per_core_mhz: vec![],
        },
        load: None,
        memory: MemoryMetrics {
            total_bytes: 16 << 30,
            used_bytes: 6 << 30,
            available_bytes: 10 << 30,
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

/// Renders one frame and returns its pixels.
fn render(window: &MinimalSoftwareWindow, ui: &PanelWindow, w: u32, h: u32) -> Vec<Rgb8Pixel> {
    window.set_size(PhysicalSize::new(w, h));
    let items = layout_items(&default_layout(), w as f32, h as f32, 1.0);
    assert!(items.len() >= 2, "{w}x{h}: too few widgets");
    ui.set_widgets(widgets_model(items));
    let mut pixels = vec![Rgb8Pixel::new(0, 0, 0); (w * h) as usize];
    window.request_redraw();
    assert!(window.draw_if_needed(|r| {
        r.render(&mut pixels, w as usize);
    }));
    pixels
}

fn save_png(name: &str, w: u32, h: u32, pixels: &[Rgb8Pixel]) {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("screenshots");
    std::fs::create_dir_all(&dir).unwrap();
    let file = std::fs::File::create(dir.join(format!("{name}.png"))).unwrap();
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w, h);
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc.write_header().unwrap();
    let bytes: Vec<u8> = pixels.iter().flat_map(|p| [p.r, p.g, p.b]).collect();
    writer.write_image_data(&bytes).unwrap();
}

/// Indices of the rows that differ between two renders.
fn changed_rows(a: &[Rgb8Pixel], b: &[Rgb8Pixel], w: u32) -> Vec<usize> {
    a.chunks(w as usize)
        .zip(b.chunks(w as usize))
        .enumerate()
        .filter(|(_, (ra, rb))| ra != rb)
        .map(|(y, _)| y)
        .collect()
}

#[test]
fn panel_states_on_m6_profiles() {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(TestPlatform {
        window: window.clone(),
    }))
    .unwrap();
    let ui = PanelWindow::new().unwrap();
    apply_theme(&ui, &theme::builtin()[0]);
    let mut history = History::default();
    let snap = snapshot();
    history.record(&snap);
    apply_snapshot(&ui, &snap, &history);
    ui.show().unwrap();

    for &(name, w, h) in PROFILES {
        let metrics = ui.global::<Metrics<'_>>();

        metrics.set_connected(true);
        let connected = render(&window, &ui, w, h);

        // Not connected: a status bar appears along the bottom edge (the
        // host widget also switches to the status text, so other rows may
        // change too).
        metrics.set_connected(false);
        metrics.set_status("Wi-Fi not configured: run quasar-agent panel provision".into());
        let offline = render(&window, &ui, w, h);
        let rows = changed_rows(&connected, &offline, w);
        let last = h as usize - 1;
        assert!(rows.contains(&(last - 2)), "{name}: no status bar");

        // Pairing: the code overlay covers the middle of the screen, and
        // the status bar is hidden.
        ui.set_pairing_code("482916".into());
        ui.set_fingerprint("1a2b 3c4d 5e6f 7a8b".into());
        let pairing = render(&window, &ui, w, h);
        let centre = (h as usize / 2) * w as usize + w as usize / 2;
        assert_ne!(
            connected[centre], pairing[centre],
            "{name}: no pairing overlay"
        );
        ui.set_pairing_code("".into());

        save_png(&format!("panel-{name}-connected"), w, h, &connected);
        save_png(&format!("panel-{name}-offline"), w, h, &offline);
        save_png(&format!("panel-{name}-pairing"), w, h, &pairing);
    }
}
