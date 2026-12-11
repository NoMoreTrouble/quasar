//! 16-bit parallel RGB panel through the ESP-IDF `esp_lcd` RGB driver.
//!
//! Board: VIEWE UEDX80480050E-WB-A (ESP32-S3-N16R8, 5" 800×480, ST7262).
//! Pins and timings come from the vendor's board definition
//! (`BOARD_VIEWE_UEDX80480050E_WB_A.h` in VIEWESMART/UEDX80480050ESP32-5inch-Touch-Display)
//! and match the datasheet V3.3 pin table.
//!
//! The driver keeps two RGB565 frame buffers in PSRAM and scans one of them
//! out continuously. Two bounce buffers in internal RAM decouple the LCD DMA
//! from PSRAM: without them, PSRAM bandwidth taken by Wi-Fi or by the CPU
//! makes the picture drift.
//!
//! Double buffering: Slint renders the dirty region into the hidden buffer,
//! `esp_lcd_panel_draw_bitmap` with that buffer's own address asks the driver
//! to show it from the next frame, and rendering waits until the driver has
//! latched the switch (end of the frame being scanned) before touching the
//! other buffer. Rendering straight into the scanned buffer flickered
//! visibly: the scan caught regions half redrawn.

use core::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow};
use esp_idf_svc::sys::{
    ESP_OK, esp_lcd_new_rgb_panel, esp_lcd_panel_draw_bitmap, esp_lcd_panel_handle_t,
    esp_lcd_panel_init, esp_lcd_panel_reset, esp_lcd_rgb_panel_config_t,
    esp_lcd_rgb_panel_event_callbacks_t, esp_lcd_rgb_panel_event_data_t,
    esp_lcd_rgb_panel_get_frame_buffer, esp_lcd_rgb_panel_register_event_callbacks,
    esp_lcd_rgb_timing_t, soc_periph_lcd_clk_src_t_LCD_CLK_SRC_DEFAULT,
};
use slint::platform::software_renderer::Rgb565Pixel;

pub const WIDTH: u16 = 800;
pub const HEIGHT: u16 = 480;

const PCLK_HZ: u32 = 20_000_000;
/// Lines held by each of the two bounce buffers (2 × 800 × 10 × 2 B = 32 KB
/// of internal RAM).
const BOUNCE_LINES: usize = 10;

const GPIO_HSYNC: i32 = 39;
const GPIO_VSYNC: i32 = 41;
const GPIO_DE: i32 = 40;
const GPIO_PCLK: i32 = 42;
/// D0..D15 = B0..B4, G0..G5, R0..R4.
const GPIO_DATA: [i32; 16] = [8, 3, 46, 9, 1, 5, 6, 7, 15, 16, 4, 45, 48, 47, 21, 14];
// Backlight enable is GPIO 2 (PWM-capable), driven from `main` through the HAL.

/// Frames whose last bounce chunk has been copied out: after it advances, the
/// driver has latched the buffer chosen by the latest `draw_bitmap`.
static FRAMES_LATCHED: AtomicU32 = AtomicU32::new(0);

/// Bounce-buffer "frame finished" callback, run in the LCD ISR. It lives in
/// IRAM because `CONFIG_LCD_RGB_ISR_IRAM_SAFE` keeps the ISR running while
/// the flash cache is disabled, and only touches an atomic in internal RAM.
#[unsafe(link_section = ".iram1.quasar_rgb_frame_done")]
unsafe extern "C" fn on_frame_done(
    _panel: esp_lcd_panel_handle_t,
    _edata: *const esp_lcd_rgb_panel_event_data_t,
    _ctx: *mut core::ffi::c_void,
) -> bool {
    FRAMES_LATCHED.fetch_add(1, Ordering::Release);
    false
}

pub struct RgbPanel {
    handle: esp_lcd_panel_handle_t,
    fbs: [&'static mut [Rgb565Pixel]; 2],
    /// Index of the buffer currently hidden (the one to render into).
    back: usize,
}

// SAFETY: `RgbPanel` exclusively owns its driver handle and frame buffers;
// nothing else keeps them. It is created on the main task (so that the
// driver's bounce-buffer interrupt lands on core 0) and then moved, once,
// to the UI thread, which is the only one that ever uses it.
unsafe impl Send for RgbPanel {}

impl RgbPanel {
    pub fn new() -> Result<Self> {
        let mut timings = esp_lcd_rgb_timing_t {
            pclk_hz: PCLK_HZ,
            h_res: u32::from(WIDTH),
            v_res: u32::from(HEIGHT),
            hsync_pulse_width: 1,
            hsync_back_porch: 42,
            hsync_front_porch: 20,
            vsync_pulse_width: 10,
            vsync_back_porch: 12,
            vsync_front_porch: 4,
            ..Default::default()
        };
        // Data is latched on the falling edge of PCLK on this panel.
        timings.flags.set_pclk_active_neg(1);

        let mut config = esp_lcd_rgb_panel_config_t {
            clk_src: soc_periph_lcd_clk_src_t_LCD_CLK_SRC_DEFAULT,
            timings,
            data_width: 16,
            bits_per_pixel: 16,
            num_fbs: 2,
            bounce_buffer_size_px: usize::from(WIDTH) * BOUNCE_LINES,
            hsync_gpio_num: GPIO_HSYNC,
            vsync_gpio_num: GPIO_VSYNC,
            de_gpio_num: GPIO_DE,
            pclk_gpio_num: GPIO_PCLK,
            disp_gpio_num: -1,
            data_gpio_nums: GPIO_DATA,
            ..Default::default()
        };
        config.flags.set_fb_in_psram(1);

        let mut callbacks = esp_lcd_rgb_panel_event_callbacks_t::default();
        callbacks.__bindgen_anon_1.on_bounce_frame_finish = Some(on_frame_done);

        let mut handle: esp_lcd_panel_handle_t = core::ptr::null_mut();
        let mut fb0: *mut core::ffi::c_void = core::ptr::null_mut();
        let mut fb1: *mut core::ffi::c_void = core::ptr::null_mut();
        // SAFETY: `config` and `callbacks` are fully initialised and outlive
        // the calls (the driver copies them); `handle`, `fb0` and `fb1` are
        // valid out-pointers, and two of them are passed for `fb_num = 2`.
        // `on_frame_done` matches the C callback prototype and needs no
        // context. The panel is created once and never deleted, so the handle
        // and the frame buffers it owns stay valid for the rest of the program.
        unsafe {
            esp(
                esp_lcd_new_rgb_panel(&config, &mut handle),
                "esp_lcd_new_rgb_panel",
            )?;
            esp(
                esp_lcd_rgb_panel_register_event_callbacks(
                    handle,
                    &callbacks,
                    core::ptr::null_mut(),
                ),
                "register_event_callbacks",
            )?;
            esp(esp_lcd_panel_reset(handle), "esp_lcd_panel_reset")?;
            esp(esp_lcd_panel_init(handle), "esp_lcd_panel_init")?;
            esp(
                esp_lcd_rgb_panel_get_frame_buffer(handle, 2, &mut fb0, &mut fb1),
                "get_frame_buffer",
            )?;
        }
        let fbs = [fb_slice(fb0)?, fb_slice(fb1)?];
        // The driver starts scanning buffer 0, so buffer 1 is the hidden one.
        Ok(Self {
            handle,
            fbs,
            back: 1,
        })
    }

    /// Renders into the hidden buffer, shows it from the next frame and
    /// returns once the previously shown buffer is no longer scanned.
    pub fn render(&mut self, render: impl FnOnce(&mut [Rgb565Pixel])) -> Result<()> {
        let back = self.back;
        let fb = self
            .fbs
            .get_mut(back)
            .ok_or_else(|| anyhow!("bad buffer index"))?;
        render(fb);
        let latched = FRAMES_LATCHED.load(Ordering::Acquire);
        // SAFETY: `handle` is a live RGB panel and `fb` is one of its own
        // frame buffers, so the driver only switches buffers (no copy) and
        // reads nothing beyond it.
        unsafe {
            esp(
                esp_lcd_panel_draw_bitmap(
                    self.handle,
                    0,
                    0,
                    i32::from(WIDTH),
                    i32::from(HEIGHT),
                    fb.as_ptr().cast(),
                ),
                "draw_bitmap",
            )?;
        }
        // The counter is read after the switch request, so its next change
        // is a frame end at which the new buffer is already selected (at
        // worst this waits one extra frame).
        let deadline = Instant::now() + Duration::from_millis(100);
        while FRAMES_LATCHED.load(Ordering::Acquire) == latched {
            if Instant::now() > deadline {
                return Err(anyhow!("RGB panel stopped reporting frames"));
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        self.back = 1 - back;
        Ok(())
    }
}

/// Wraps a driver frame buffer, 800×480 RGB565 pixels.
fn fb_slice(fb: *mut core::ffi::c_void) -> Result<&'static mut [Rgb565Pixel]> {
    if fb.is_null() || !fb.cast::<Rgb565Pixel>().is_aligned() {
        return Err(anyhow!("RGB driver returned an unusable frame buffer"));
    }
    let len = usize::from(WIDTH) * usize::from(HEIGHT);
    // SAFETY: the driver allocated `len` RGB565 pixels (16 bpp) at `fb`, the
    // two buffers are distinct allocations, alignment was checked above, and
    // `Rgb565Pixel` is `repr(transparent)` over `u16`. Besides this slice the
    // buffer is read only by the driver's bounce-buffer copy, and `render`
    // writes only to the buffer the driver is not scanning.
    let fb = unsafe { core::slice::from_raw_parts_mut(fb.cast::<Rgb565Pixel>(), len) };
    fb.fill(Rgb565Pixel(0));
    Ok(fb)
}

fn esp(code: i32, what: &str) -> Result<()> {
    if code == ESP_OK {
        Ok(())
    } else {
        Err(anyhow!("{what} failed: ESP error {code}"))
    }
}
