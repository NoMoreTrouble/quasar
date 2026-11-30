//! Snapshot of the desktop Containers view (`MainWindow`, view 1) with sample
//! data, rendered headlessly. Separate test binary: the Slint platform can be
//! set only once per process.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::cast_precision_loss
)] // test code

use std::path::PathBuf;
use std::rc::Rc;

use quasar_core::theme;
use quasar_ui::{ContainerRow, LogRow, MainWindow, apply_theme};
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, WindowAdapter};
use slint::{ComponentHandle, ModelRc, PhysicalSize, Rgb8Pixel, VecModel};

struct TestPlatform {
    window: Rc<MinimalSoftwareWindow>,
}

impl Platform for TestPlatform {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(self.window.clone())
    }
}

fn row(name: &str, image: &str, summary: &str, running: bool, paused: bool) -> ContainerRow {
    ContainerRow {
        id: "ab".repeat(32).into(),
        name: name.into(),
        image: image.into(),
        summary: summary.into(),
        running,
        paused,
    }
}

#[test]
fn render_containers_view() {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(TestPlatform {
        window: window.clone(),
    }))
    .unwrap();
    let ui = MainWindow::new().unwrap();
    apply_theme(&ui, &theme::dark());
    ui.set_view(1);
    ui.set_role(2);
    ui.set_host_names(ModelRc::from(Rc::new(VecModel::from(vec![
        "workstation".into(),
    ]))));
    ui.set_host_index(0);
    ui.set_theme_names(ModelRc::from(Rc::new(VecModel::from(vec![
        "Dark".into(),
        "Light".into(),
    ]))));
    ui.set_theme_index(0);
    let m = ui.global::<quasar_ui::Metrics<'_>>();
    m.set_hostname("workstation".into());
    m.set_connected(true);
    ui.set_action_status("restart: done".into());
    ui.set_container_rows(ModelRc::from(Rc::new(VecModel::from(vec![
        row(
            "web",
            "nginx:1.27",
            "running · 2.4% · 38.2 MiB",
            true,
            false,
        ),
        row(
            "api",
            "ghcr.io/example/api:3.1",
            "running · 11.7% · 412.0 MiB",
            true,
            false,
        ),
        row("worker", "example/worker:latest", "paused", false, true),
        row("db-migrate", "postgres:17", "exited", false, false),
    ]))));
    ui.set_logs_title("api".into());
    let logs: Vec<LogRow> = (0..12)
        .map(|i| LogRow {
            stderr: i % 5 == 4,
            text: format!("2026-12-01T10:00:{i:02}Z GET /v1/items 200 {}ms", 3 + i).into(),
        })
        .collect();
    ui.set_log_rows(ModelRc::from(Rc::new(VecModel::from(logs))));
    ui.show().unwrap();

    let (w, h) = (1280u32, 720u32);
    window.set_size(PhysicalSize::new(w, h));
    let mut pixels = vec![Rgb8Pixel::new(0, 0, 0); (w * h) as usize];
    window.request_redraw();
    assert!(window.draw_if_needed(|r| {
        r.render(&mut pixels, w as usize);
    }));
    let mut colours: Vec<(u8, u8, u8)> = pixels.iter().map(|p| (p.r, p.g, p.b)).collect();
    colours.sort_unstable();
    colours.dedup();
    assert!(colours.len() > 20, "only {} colours", colours.len());

    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("screenshots");
    std::fs::create_dir_all(&dir).unwrap();
    let file = std::fs::File::create(dir.join("containers-view-1280x720.png")).unwrap();
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w, h);
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    let bytes: Vec<u8> = pixels.iter().flat_map(|p| [p.r, p.g, p.b]).collect();
    enc.write_header()
        .unwrap()
        .write_image_data(&bytes)
        .unwrap();
}
