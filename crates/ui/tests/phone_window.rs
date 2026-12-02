//! Snapshots of `MainWindow` as the Android app shows it: touch mode, a
//! 2400×1080 phone at density 2.625 (≈ 914×411 logical) in landscape, then in
//! portrait with the compact bar and the pairing dialog open. Separate test
//! binary: the Slint platform can be set only once per process.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::cast_precision_loss
)] // test code

use std::path::PathBuf;
use std::rc::Rc;

use quasar_core::layout::default_layout;
use quasar_core::theme;
use quasar_ui::{MainWindow, apply_theme, layout_items, widgets_model};
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, WindowAdapter, WindowEvent};
use slint::{ComponentHandle, ModelRc, PhysicalSize, Rgb8Pixel, VecModel};

const SCALE: f32 = 2.625;

struct TestPlatform {
    window: Rc<MinimalSoftwareWindow>,
}

impl Platform for TestPlatform {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(self.window.clone())
    }
}

fn render(window: &MinimalSoftwareWindow, ui: &MainWindow, w: u32, h: u32, name: &str) {
    window.set_size(PhysicalSize::new(w, h));
    let items = layout_items(
        &default_layout(),
        ui.get_content_width(),
        ui.get_content_height(),
        SCALE,
    );
    assert!(!items.is_empty(), "{name}: no widget placed");
    ui.set_widgets(widgets_model(items));
    let mut pixels = vec![Rgb8Pixel::new(0, 0, 0); (w * h) as usize];
    window.request_redraw();
    assert!(window.draw_if_needed(|r| {
        r.render(&mut pixels, w as usize);
    }));
    let mut colours: Vec<(u8, u8, u8)> = pixels.iter().map(|p| (p.r, p.g, p.b)).collect();
    colours.sort_unstable();
    colours.dedup();
    assert!(colours.len() > 20, "{name}: only {} colours", colours.len());

    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("screenshots");
    std::fs::create_dir_all(&dir).unwrap();
    let file = std::fs::File::create(dir.join(format!("{name}.png"))).unwrap();
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w, h);
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    let bytes: Vec<u8> = pixels.iter().flat_map(|p| [p.r, p.g, p.b]).collect();
    enc.write_header()
        .unwrap()
        .write_image_data(&bytes)
        .unwrap();
}

#[test]
fn render_phone_landscape_and_portrait() {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(TestPlatform {
        window: window.clone(),
    }))
    .unwrap();
    let ui = MainWindow::new().unwrap();
    apply_theme(&ui, &theme::dark());
    ui.set_touch(true);
    ui.set_host_names(ModelRc::from(Rc::new(VecModel::from(vec![
        "workstation".into(),
        "nas".into(),
    ]))));
    ui.set_host_index(0);
    ui.set_theme_names(ModelRc::from(Rc::new(VecModel::from(vec![
        "Dark".into(),
        "Light".into(),
    ]))));
    let m = ui.global::<quasar_ui::Metrics<'_>>();
    m.set_hostname("workstation".into());
    m.set_connected(true);
    ui.show().unwrap();
    window.dispatch_event(WindowEvent::ScaleFactorChanged {
        scale_factor: SCALE,
    });

    render(&window, &ui, 2400, 1080, "phone-landscape-2400x1080");
    let landscape_w = ui.get_content_width();
    assert!((900.0..930.0).contains(&landscape_w), "{landscape_w}");

    render(&window, &ui, 1080, 2400, "phone-portrait-1080x2400");
    // Opened after the rotation, as on a phone.
    ui.invoke_open_pairing();
    render(&window, &ui, 1080, 2400, "phone-portrait-pairing-1080x2400");
    let portrait_w = ui.get_content_width();
    assert!((400.0..420.0).contains(&portrait_w), "{portrait_w}");
}
