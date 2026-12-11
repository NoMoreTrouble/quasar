//! Quasar panel firmware for ESP32-S3 (esp-idf-svc, std; ADR-0005).
//!
//! The panel is a client that renders locally (BRIEF §3): it runs the same
//! layout engine (`quasar-core`) and the same Slint dashboard and glue
//! (`quasar-ui`, MCU feature set) as the desktop app, and receives layout,
//! theme and metrics from an agent. No pixels travel on the network.
//!
//! Threads:
//! - main task: takes everything that touches flash (NVS, event loop), then
//!   starts the others and waits;
//! - `ui`: Slint event loop and rendering, stack in PSRAM (see below);
//! - producers of [`ui::UiEvent`]s (network, or synthetic metrics with the
//!   `demo` feature), stacks in internal RAM.
//!
//! Target board, chosen at build time (see `build.rs`): the VIEWE
//! UEDX80480050E-WB-A (800×480 RGB) by default, Espressif QEMU with the
//! `qemu` feature.

#![cfg_attr(board = "qemu", allow(dead_code))]

#[cfg(feature = "demo")]
mod demo;
mod diag;
#[cfg(board = "viewe")]
mod rgb;
mod ui;

use std::sync::mpsc;

use anyhow::{Result, anyhow};
use esp_idf_svc::eventloop::EspSystemEventLoop;
#[cfg(board = "viewe")]
use esp_idf_svc::hal::peripherals::Peripherals;
use esp_idf_svc::hal::task::thread::ThreadSpawnConfiguration;
use esp_idf_svc::nvs::EspDefaultNvsPartition;

/// Line-by-line rendering needs ≈ 10 KB at peak on the board (`stack[ui]`
/// in the log); rendering whole frames needed ≈ 49 KB. In PSRAM, so the
/// margin costs no internal RAM.
const UI_STACK: usize = 32 * 1024;
/// Internal RAM: producer threads may write flash (NVS, Wi-Fi init).
#[cfg(feature = "demo")]
const PRODUCER_STACK: usize = 8 * 1024;

fn main() -> Result<()> {
    esp_idf_svc::sys::link_patches();
    esp_idf_svc::log::EspLogger::initialize_default();
    log::info!(
        "quasar-panel {} on {}",
        env!("CARGO_PKG_VERSION"),
        env!("QUASAR_PANEL_BOARD")
    );
    diag::log_heap("boot");

    // Anything that touches flash freezes the cache, and ESP-IDF asserts if
    // that happens on a task whose stack is in PSRAM (ADR-0005): take NVS and
    // the event loop here, on the internal-RAM main task, before the UI
    // thread starts. They are handed to the network thread in the next step
    // of M6.
    let _sysloop = EspSystemEventLoop::take()?;
    let _nvs = EspDefaultNvsPartition::take()?;
    // QEMU has no display; its Ethernet comes with the network step.
    #[cfg(board = "viewe")]
    let peripherals = Peripherals::take()?;

    let (tx, rx) = mpsc::channel();

    #[cfg(feature = "demo")]
    {
        let tx = tx.clone();
        std::thread::Builder::new()
            .name("demo".into())
            .stack_size(PRODUCER_STACK)
            .spawn(move || demo::run(&tx))?;
    }
    #[cfg(not(feature = "demo"))]
    ui::send(
        &tx,
        ui::UiEvent::Status(
            "Wi-Fi not configured: connect USB and run quasar-agent panel provision".into(),
        ),
    );

    // The RGB driver runs its bounce-buffer copies (≈ 35 MB/s from PSRAM)
    // in an interrupt on the core that creates the panel: create it here, on
    // core 0 with the main task, and keep the UI thread on core 1.
    #[cfg(board = "viewe")]
    let panel = rgb::RgbPanel::new()?;
    #[cfg(not(board = "qemu"))]
    ui_thread_config()?;
    let ui = std::thread::Builder::new()
        .name("ui".into())
        .stack_size(UI_STACK)
        .spawn(move || {
            ui::run(
                &rx,
                #[cfg(board = "viewe")]
                panel,
                #[cfg(board = "viewe")]
                peripherals.pins.gpio2, // backlight
            )
        })?;
    // Back to the defaults (internal RAM) for anything spawned later.
    ThreadSpawnConfiguration::default().set()?;
    drop(tx);
    ui.join().map_err(|_| anyhow!("UI thread panicked"))?
}

/// The next thread spawned runs on core 1 with its stack in PSRAM. The
/// stack is safe there only for a thread that never touches flash: the UI
/// thread renders and reads its channel, nothing else.
#[cfg(not(board = "qemu"))]
fn ui_thread_config() -> Result<()> {
    use esp_idf_svc::hal::cpu::Core;
    use esp_idf_svc::hal::task::thread::MallocCap;
    ThreadSpawnConfiguration {
        name: Some(c"ui"),
        stack_size: UI_STACK,
        pin_to_core: Some(Core::Core1),
        stack_alloc_caps: MallocCap::Spiram | MallocCap::Cap8bit,
        ..Default::default()
    }
    .set()?;
    Ok(())
}
