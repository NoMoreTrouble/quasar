//! UI thread: Slint platform, rendering to the display, and the event
//! channel through which the other threads update what is shown.
//!
//! The UI thread owns every Slint object (Slint is single-threaded here) and
//! never touches flash, because its stack is in PSRAM (ADR-0005). Producers
//! send [`UiEvent`]s; the loop applies them between frames.

use std::rc::Rc;
use std::sync::mpsc::{Receiver, Sender, TryRecvError};
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow};
use quasar_core::layout::{LayoutDoc, default_layout};
use quasar_core::metrics::{HostInfo, MetricsSnapshot};
use quasar_core::theme::{self, Theme as ThemeSpec};
use quasar_ui::{
    History, Metrics, PanelWindow, apply_host, apply_snapshot, apply_theme, layout_items,
    widgets_model,
};
use slint::ComponentHandle;
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};

use crate::diag;

#[cfg(board = "viewe")]
use crate::rgb::{HEIGHT, WIDTH};
/// QEMU has no display: 640×480 exercises the 4:3 layout profile.
#[cfg(board = "qemu")]
const WIDTH: u16 = 640;
#[cfg(board = "qemu")]
const HEIGHT: u16 = 480;

/// Physical pixels per layout dp. 1.0 on the 5" 800×480 panel: the layout
/// engine then picks the "wide" profile, readable at arm's length.
const SCALE: f32 = 1.0;

/// What the other threads can change on screen.
#[derive(Debug)]
pub enum UiEvent {
    /// Not connected: the text is shown in the status bar.
    #[cfg_attr(feature = "demo", allow(dead_code))] // the demo is always "connected"
    Status(String),
    /// Session with an agent established.
    #[cfg_attr(not(feature = "demo"), allow(dead_code))] // network producer: next M6 step
    Connected(HostInfo),
    /// New metrics from the agent.
    #[cfg_attr(not(feature = "demo"), allow(dead_code))] // network producer: next M6 step
    Snapshot(Box<MetricsSnapshot>),
}

/// Sends an event to the UI thread. A closed channel means the UI thread is
/// gone, which `main` reports when it joins it: nothing to do here.
pub fn send(tx: &Sender<UiEvent>, event: UiEvent) {
    if tx.send(event).is_err() {
        log::warn!("UI thread gone, event dropped");
    }
}

/// Minimal Slint platform: one software-rendered window, time from `Instant`.
struct EspPlatform {
    window: Rc<MinimalSoftwareWindow>,
    start: Instant,
}

impl slint::platform::Platform for EspPlatform {
    fn create_window_adapter(
        &self,
    ) -> Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError> {
        Ok(self.window.clone())
    }

    fn duration_since_start(&self) -> Duration {
        self.start.elapsed()
    }
}

/// State the UI keeps between events.
struct Screen {
    ui: PanelWindow,
    layout: LayoutDoc,
    history: History,
}

impl Screen {
    fn new(theme: &ThemeSpec, layout: LayoutDoc) -> Result<Self> {
        let ui = PanelWindow::new().map_err(|e| anyhow!("slint: {e:?}"))?;
        apply_theme(&ui, theme);
        let screen = Self {
            ui,
            layout,
            history: History::default(),
        };
        screen.relayout();
        Ok(screen)
    }

    fn relayout(&self) {
        let items = layout_items(
            &self.layout,
            f32::from(WIDTH) / SCALE,
            f32::from(HEIGHT) / SCALE,
            SCALE,
        );
        log::info!("layout: {} widgets visible", items.len());
        self.ui.set_widgets(widgets_model(items));
    }

    fn apply(&mut self, event: UiEvent) {
        let metrics = self.ui.global::<Metrics<'_>>();
        match event {
            UiEvent::Status(s) => {
                log::info!("status: {s}");
                metrics.set_connected(false);
                metrics.set_status(s.into());
            }
            UiEvent::Connected(host) => {
                log::info!("connected to {}", host.hostname);
                self.history.clear();
                apply_host(&self.ui, &host);
                metrics.set_connected(true);
            }
            UiEvent::Snapshot(snap) => {
                self.history.record(&snap);
                apply_snapshot(&self.ui, &snap, &self.history);
            }
        }
    }
}

/// QEMU: renders every line into a buffer and discards it, so that the
/// renderer cost is measured without a display.
#[cfg(board = "qemu")]
struct NullLines<'a> {
    line: &'a mut [slint::platform::software_renderer::Rgb565Pixel],
}

#[cfg(board = "qemu")]
impl slint::platform::software_renderer::LineBufferProvider for NullLines<'_> {
    type TargetPixel = slint::platform::software_renderer::Rgb565Pixel;

    fn process_line(
        &mut self,
        _line: usize,
        range: core::ops::Range<usize>,
        render_fn: impl FnOnce(&mut [Self::TargetPixel]),
    ) {
        if let Some(buf) = self.line.get_mut(range) {
            render_fn(buf);
        }
    }
}

/// VIEWE: Slint renders each dirty line span into `line`, in internal RAM,
/// and the span is then copied into the frame buffer in PSRAM. Rendering
/// straight into the PSRAM frame buffer (blending reads and writes pixels
/// there) took 37% longer for a full dashboard update (ADR-0005).
#[cfg(board = "viewe")]
struct FbLines<'a> {
    fb: &'a mut [slint::platform::software_renderer::Rgb565Pixel],
    line: &'a mut [slint::platform::software_renderer::Rgb565Pixel],
}

#[cfg(board = "viewe")]
impl slint::platform::software_renderer::LineBufferProvider for FbLines<'_> {
    type TargetPixel = slint::platform::software_renderer::Rgb565Pixel;

    fn process_line(
        &mut self,
        line: usize,
        range: core::ops::Range<usize>,
        render_fn: impl FnOnce(&mut [Self::TargetPixel]),
    ) {
        let Some(buf) = self.line.get_mut(range.clone()) else {
            return;
        };
        render_fn(buf);
        let start = line * usize::from(WIDTH);
        if let Some(dst) = self.fb.get_mut(start + range.start..start + range.end) {
            dst.copy_from_slice(buf);
        }
    }
}

/// Runs the UI until the process ends.
pub fn run(
    events: &Receiver<UiEvent>,
    #[cfg(board = "viewe")] mut panel: crate::rgb::RgbPanel,
    #[cfg(board = "viewe")] backlight: esp_idf_svc::hal::gpio::Gpio2<'static>,
) -> Result<()> {
    log::info!("UI thread on core {:?}", esp_idf_svc::hal::cpu::core());
    // --- Display ---
    // Plain output for now; PWM dimming comes with the panel settings.
    #[cfg(board = "viewe")]
    let mut backlight = esp_idf_svc::hal::gpio::PinDriver::output(backlight)?;
    #[cfg(board = "viewe")]
    backlight.set_high()?;
    // One line, 1.6 KB: below the 16 KB threshold, so malloc keeps it in
    // internal RAM.
    let mut line = vec![slint::platform::software_renderer::Rgb565Pixel(0); usize::from(WIDTH)];

    // --- Slint: two alternating frame buffers on the RGB panel. ---
    #[cfg(board = "viewe")]
    let window = MinimalSoftwareWindow::new(RepaintBufferType::SwappedBuffers);
    #[cfg(board = "qemu")]
    let window = MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer);
    window.set_size(slint::PhysicalSize::new(
        u32::from(WIDTH),
        u32::from(HEIGHT),
    ));
    slint::platform::set_platform(Box::new(EspPlatform {
        window: window.clone(),
        start: Instant::now(),
    }))
    .map_err(|e| anyhow!("set_platform: {e:?}"))?;

    // Built-in dark theme and default layout until the agent sends others
    // (designer, M7).
    let theme = theme::builtin()
        .into_iter()
        .next()
        .ok_or_else(|| anyhow!("no built-in theme"))?;
    let mut screen = Screen::new(&theme, default_layout())?;
    screen.ui.show().map_err(|e| anyhow!("slint show: {e:?}"))?;
    diag::log_heap("ui ready");

    let (mut frames, mut render_us, mut max_render_us) = (0u32, 0u128, 0u128);
    let mut last_report = Instant::now();
    let mut producers_alive = true;
    loop {
        slint::platform::update_timers_and_animations();

        while producers_alive {
            match events.try_recv() {
                Ok(event) => screen.apply(event),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => producers_alive = false,
            }
        }

        let t_frame = Instant::now();
        if window.draw_if_needed(|renderer| {
            #[cfg(board = "viewe")]
            if let Err(e) = panel.render(|fb| {
                renderer.render_by_line(FbLines {
                    fb,
                    line: &mut line,
                });
            }) {
                log::error!("{e:#}");
            }
            #[cfg(board = "qemu")]
            renderer.render_by_line(NullLines { line: &mut line });
        }) {
            frames += 1;
            let us = t_frame.elapsed().as_micros();
            render_us += us;
            max_render_us = max_render_us.max(us);
        }

        if last_report.elapsed() >= Duration::from_secs(5) {
            log::info!(
                "frames={frames}/5s avg_render_us={} max_render_us={max_render_us}",
                render_us / u128::from(frames.max(1))
            );
            (frames, render_us, max_render_us) = (0, 0, 0);
            last_report = Instant::now();
            diag::log_heap("ui");
            diag::log_stack("ui");
        }

        if !window.has_active_animations() {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}
