//! Quasar M0 technical spike for ESP32-S3 (esp-idf-svc, std).
//!
//! Goal: measure the cost of the three riskiest pieces running together on
//! the reference board (ESP32-S3-N16R8 + ST7796 480×320 SPI):
//!
//! 1. Slint software renderer driving the display line by line (FPS);
//! 2. Wi-Fi station via ESP-IDF;
//! 3. a Noise `XX` handshake + encrypted round trip over TCP with a host peer
//!    (`firmware-esp32/spike-peer`), timing and heap usage.
//!
//! Configuration is read at *compile time* from environment variables, so no
//! credential ever lands in the repository:
//! `QUASAR_WIFI_SSID`, `QUASAR_WIFI_PASS`, `QUASAR_SPIKE_PEER` (`ip:port`).
//! Without them the spike runs the UI only.
//!
//! This is throw-away measurement code: production firmware lands in M6.

#![cfg_attr(feature = "qemu", allow(unused_imports, dead_code))]

use std::io::{Read, Write};
use std::net::TcpStream;
use std::rc::Rc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow};
use esp_idf_svc::eventloop::EspSystemEventLoop;
use esp_idf_svc::hal::delay::Ets;
use esp_idf_svc::hal::gpio::{AnyIOPin, PinDriver};
use esp_idf_svc::hal::peripherals::Peripherals;
use esp_idf_svc::hal::spi::{SpiDeviceDriver, SpiDriverConfig, config::Config as SpiConfig};
use esp_idf_svc::hal::units::FromValueType;
use esp_idf_svc::nvs::EspDefaultNvsPartition;
use esp_idf_svc::wifi::{AuthMethod, BlockingWifi, ClientConfiguration, Configuration, EspWifi};
use mipidsi::interface::SpiInterface;
use mipidsi::models::ST7796;
use mipidsi::options::{Orientation, Rotation};
use slint::platform::software_renderer::{
    LineBufferProvider, MinimalSoftwareWindow, RepaintBufferType, Rgb565Pixel,
};

slint::include_modules!();

const WIDTH: u16 = 480;
const HEIGHT: u16 = 320;
const NOISE_PARAMS: &str = "Noise_XX_25519_ChaChaPoly_BLAKE2s";

const WIFI_SSID: Option<&str> = option_env!("QUASAR_WIFI_SSID");
const WIFI_PASS: Option<&str> = option_env!("QUASAR_WIFI_PASS");
const SPIKE_PEER: Option<&str> = option_env!("QUASAR_SPIKE_PEER");

/// Status line shared between the network thread and the UI loop.
static STATUS: Mutex<String> = Mutex::new(String::new());
static STATUS_GEN: AtomicU32 = AtomicU32::new(0);

fn set_status(s: impl Into<String>) {
    let s = s.into();
    log::info!("{s}");
    if let Ok(mut g) = STATUS.lock() {
        *g = s;
        STATUS_GEN.fetch_add(1, Ordering::Release);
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

/// Streams each rendered line straight to the panel over SPI.
struct DisplayLines<'a, DI, RST>
where
    DI: mipidsi::interface::Interface<Word = u8>,
    RST: embedded_hal::digital::OutputPin,
{
    display: &'a mut mipidsi::Display<DI, ST7796, RST>,
    line: &'a mut [Rgb565Pixel],
}

impl<DI, RST> LineBufferProvider for DisplayLines<'_, DI, RST>
where
    DI: mipidsi::interface::Interface<Word = u8>,
    RST: embedded_hal::digital::OutputPin,
{
    type TargetPixel = Rgb565Pixel;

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
        // Coordinates are bounded by WIDTH/HEIGHT (u16) by construction.
        let (sx, ex, y) = (range.start as u16, (range.end - 1) as u16, line as u16);
        let pixels = buf.iter().map(|p| {
            embedded_graphics_core::pixelcolor::Rgb565::from(
                embedded_graphics_core::pixelcolor::raw::RawU16::new(p.0),
            )
        });
        if let Err(e) = self.display.set_pixels(sx, y, ex, y, pixels) {
            log::error!("display write failed: {e:?}");
        }
    }
}

/// QEMU variant: renders every line into the buffer and discards it, so that
/// the renderer cost is measured without a display.
#[cfg(feature = "qemu")]
struct NullLines<'a> {
    line: &'a mut [Rgb565Pixel],
}

#[cfg(feature = "qemu")]
impl LineBufferProvider for NullLines<'_> {
    type TargetPixel = Rgb565Pixel;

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

fn main() -> Result<()> {
    esp_idf_svc::sys::link_patches();
    esp_idf_svc::log::EspLogger::initialize_default();
    log_heap("boot");

    let p = Peripherals::take()?;
    let sysloop = EspSystemEventLoop::take()?;
    let nvs = EspDefaultNvsPartition::take()?;

    // --- Display: ST7796 on SPI2. Pins avoid GPIO 33-37 (octal PSRAM). ---
    #[cfg(not(feature = "qemu"))]
    let spi = SpiDeviceDriver::new_single(
        p.spi2,
        p.pins.gpio12, // SCLK
        p.pins.gpio11, // MOSI
        None::<AnyIOPin<'_>>,
        Some(p.pins.gpio10), // CS
        &SpiDriverConfig::new(),
        &SpiConfig::new().baudrate(40.MHz().into()).write_only(true),
    )?;
    #[cfg(not(feature = "qemu"))]
    let dc = PinDriver::output(p.pins.gpio9)?;
    #[cfg(not(feature = "qemu"))]
    let rst = PinDriver::output(p.pins.gpio8)?;
    #[cfg(not(feature = "qemu"))]
    let mut backlight = PinDriver::output(p.pins.gpio7)?;
    #[cfg(not(feature = "qemu"))]
    let mut spi_buf = vec![0u8; 4096];
    #[cfg(not(feature = "qemu"))]
    let di = SpiInterface::new(spi, dc, &mut spi_buf);
    #[cfg(not(feature = "qemu"))]
    let mut display = mipidsi::Builder::new(ST7796, di)
        .display_size(HEIGHT, WIDTH) // native portrait 320×480
        .orientation(Orientation::new().rotate(Rotation::Deg90))
        .reset_pin(rst)
        .init(&mut Ets)
        .map_err(|e| anyhow!("display init failed: {e:?}"))?;
    #[cfg(not(feature = "qemu"))]
    backlight.set_high()?;
    log_heap("display ready");

    // --- Slint ---
    let window = MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer);
    window.set_size(slint::PhysicalSize::new(u32::from(WIDTH), u32::from(HEIGHT)));
    slint::platform::set_platform(Box::new(EspPlatform {
        window: window.clone(),
        start: Instant::now(),
    }))
    .map_err(|e| anyhow!("set_platform: {e:?}"))?;
    let ui = SpikeWindow::new().map_err(|e| anyhow!("slint: {e:?}"))?;
    ui.set_status("UI up, starting network…".into());
    log_heap("slint ready");

    // --- Network in its own thread so that the UI keeps rendering. ---
    #[cfg(not(feature = "qemu"))]
    let net = {
        let modem = p.modem;
        move || network(modem, sysloop, nvs)
    };
    #[cfg(feature = "qemu")]
    let net = {
        let mac = p.mac;
        drop(nvs);
        move || network_qemu(mac, sysloop)
    };
    std::thread::Builder::new()
        .stack_size(32 * 1024)
        .spawn(move || {
            if let Err(e) = net() {
                set_status(format!("network error: {e:#}"));
            }
        })?;

    // --- UI loop with FPS measurement. ---
    let mut line = vec![Rgb565Pixel(0); usize::from(WIDTH)];
    let (mut frames, mut last_fps, mut seen_gen) = (0u32, Instant::now(), 0u32);
    let mut render_us: u128 = 0;
    let start = Instant::now();
    loop {
        slint::platform::update_timers_and_animations();

        // Synthetic load: a triangle wave keeps the bar and the label dirty.
        let t = start.elapsed().as_secs_f32();
        ui.set_cpu((t * 0.5).fract().mul_add(-2.0, 1.0).abs());

        let gen_now = STATUS_GEN.load(Ordering::Acquire);
        if gen_now != seen_gen {
            seen_gen = gen_now;
            if let Ok(s) = STATUS.lock() {
                ui.set_status(s.as_str().into());
            }
        }

        let t_frame = Instant::now();
        if window.draw_if_needed(|renderer| {
            #[cfg(not(feature = "qemu"))]
            renderer.render_by_line(DisplayLines {
                display: &mut display,
                line: &mut line,
            });
            #[cfg(feature = "qemu")]
            renderer.render_by_line(NullLines { line: &mut line });
        }) {
            frames += 1;
            render_us += t_frame.elapsed().as_micros();
        }

        if last_fps.elapsed() >= Duration::from_secs(1) {
            log::info!(
                "fps={frames} avg_render_us={}",
                render_us / u128::from(frames.max(1))
            );
            render_us = 0;
            ui.set_fps(i32::try_from(frames).unwrap_or(i32::MAX));
            frames = 0;
            last_fps = Instant::now();
            log_heap("ui");
        }

        if !window.has_active_animations() {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

fn network(
    modem: esp_idf_svc::hal::modem::Modem<'static>,
    sysloop: EspSystemEventLoop,
    nvs: EspDefaultNvsPartition,
) -> Result<()> {
    let (Some(ssid), Some(pass)) = (WIFI_SSID, WIFI_PASS) else {
        set_status("no Wi-Fi credentials compiled in: UI-only run");
        return Ok(());
    };

    let t0 = Instant::now();
    let mut wifi = BlockingWifi::wrap(EspWifi::new(modem, sysloop.clone(), Some(nvs))?, sysloop)?;
    wifi.set_configuration(&Configuration::Client(ClientConfiguration {
        ssid: ssid.try_into().map_err(|_| anyhow!("SSID too long"))?,
        password: pass.try_into().map_err(|_| anyhow!("password too long"))?,
        auth_method: AuthMethod::WPA2Personal,
        ..Default::default()
    }))?;
    wifi.start()?;
    wifi.connect()?;
    wifi.wait_netif_up()?;
    let ip = wifi.wifi().sta_netif().get_ip_info()?.ip;
    set_status(format!("Wi-Fi up: {ip} in {} ms", t0.elapsed().as_millis()));
    log_heap("wifi up");

    let Some(peer) = SPIKE_PEER else {
        set_status(format!("Wi-Fi up: {ip}; no peer configured"));
        loop {
            std::thread::sleep(Duration::from_secs(60));
        }
    };
    noise_loop(peer)
}

/// QEMU variant: OpenCores Ethernet with QEMU user networking; the host is
/// reachable at 10.0.2.2.
#[cfg(feature = "qemu")]
fn network_qemu(
    mac: esp_idf_svc::hal::mac::MAC<'static>,
    sysloop: EspSystemEventLoop,
) -> Result<()> {
    use esp_idf_svc::eth::{BlockingEth, EspEth, EthDriver};
    let t0 = Instant::now();
    let driver = EthDriver::new_openeth(mac, &Default::default(), sysloop.clone())?;
    let mut eth = BlockingEth::wrap(EspEth::wrap(driver)?, sysloop)?;
    eth.start()?;
    eth.wait_netif_up()?;
    let ip = eth.eth().netif().get_ip_info()?.ip;
    set_status(format!("eth up: {ip} in {} ms", t0.elapsed().as_millis()));
    log_heap("eth up");
    noise_loop(SPIKE_PEER.unwrap_or("10.0.2.2:7878"))
}

fn noise_loop(peer: &str) -> Result<()> {
    loop {
        match noise_roundtrip(peer) {
            Ok(msg) => set_status(msg),
            Err(e) => set_status(format!("noise error: {e:#}")),
        }
        log_heap("after noise");
        std::thread::sleep(Duration::from_secs(10));
    }
}

/// Noise XX handshake as initiator, then one encrypted ping/pong.
/// Framing: big-endian u16 length prefix (same as `spike-peer`).
fn noise_roundtrip(peer: &str) -> Result<String> {
    let t0 = Instant::now();
    let params = NOISE_PARAMS.parse().map_err(|e| anyhow!("{e:?}"))?;
    let builder = snow::Builder::new(params);
    let keys = builder.generate_keypair().map_err(|e| anyhow!("{e:?}"))?;
    let mut hs = builder
        .local_private_key(&keys.private)
        .map_err(|e| anyhow!("{e:?}"))?
        .build_initiator()
        .map_err(|e| anyhow!("{e:?}"))?;

    let mut stream = TcpStream::connect(peer).context("connect")?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut msg = vec![0u8; 1024];
    let mut payload = vec![0u8; 1024];

    // -> e
    let n = hs.write_message(&[], &mut msg).map_err(|e| anyhow!("{e:?}"))?;
    send(&mut stream, msg.get(..n).unwrap_or_default())?;
    // <- e, ee, s, es
    let frame = recv(&mut stream)?;
    hs.read_message(&frame, &mut payload).map_err(|e| anyhow!("{e:?}"))?;
    // -> s, se
    let n = hs.write_message(&[], &mut msg).map_err(|e| anyhow!("{e:?}"))?;
    send(&mut stream, msg.get(..n).unwrap_or_default())?;
    let hs_ms = t0.elapsed().as_millis();

    let mut transport = hs.into_transport_mode().map_err(|e| anyhow!("{e:?}"))?;
    let n = transport
        .write_message(b"ping", &mut msg)
        .map_err(|e| anyhow!("{e:?}"))?;
    send(&mut stream, msg.get(..n).unwrap_or_default())?;
    let frame = recv(&mut stream)?;
    let n = transport
        .read_message(&frame, &mut payload)
        .map_err(|e| anyhow!("{e:?}"))?;
    let reply = String::from_utf8_lossy(payload.get(..n).unwrap_or_default()).into_owned();
    Ok(format!(
        "noise XX ok: handshake {hs_ms} ms, total {} ms, reply {reply:?}",
        t0.elapsed().as_millis()
    ))
}

fn send(stream: &mut TcpStream, data: &[u8]) -> Result<()> {
    let len = u16::try_from(data.len()).context("frame too large")?;
    stream.write_all(&len.to_be_bytes())?;
    stream.write_all(data)?;
    Ok(())
}

fn recv(stream: &mut TcpStream) -> Result<Vec<u8>> {
    let mut len = [0u8; 2];
    stream.read_exact(&mut len)?;
    let len = usize::from(u16::from_be_bytes(len));
    if len > 1024 {
        return Err(anyhow!("peer frame too large: {len}"));
    }
    let mut buf = vec![0u8; len];
    stream.read_exact(&mut buf)?;
    Ok(buf)
}

fn log_heap(stage: &str) {
    use esp_idf_svc::sys::{MALLOC_CAP_INTERNAL, MALLOC_CAP_SPIRAM, heap_caps_get_free_size};
    // SAFETY: read-only queries of the ESP-IDF heap allocator statistics;
    // they take no pointers and are safe to call from any task.
    let (internal, psram) = unsafe {
        (
            heap_caps_get_free_size(MALLOC_CAP_INTERNAL),
            heap_caps_get_free_size(MALLOC_CAP_SPIRAM),
        )
    };
    log::info!("heap[{stage}]: internal free {internal} B, psram free {psram} B");
}
