//! `tracing` output to logcat (tag `quasar`), plus a panic hook so that a
//! crash leaves a readable trace in `adb logcat`.

use std::ffi::{CString, c_int};
use std::io::Write;

use ndk_sys::android_LogPriority as Priority;
use tracing::{Level, Metadata};
use tracing_subscriber::EnvFilter;
use tracing_subscriber::fmt::MakeWriter;

const TAG: &core::ffi::CStr = c"quasar";

/// Installs the subscriber and the panic hook. Defaults to `info`.
pub(super) fn init() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::new("info"))
        .with_writer(Logcat)
        .with_ansi(false)
        .without_time() // logcat adds its own timestamp
        .with_level(false) // and its own priority
        .with_target(true)
        .try_init();
    std::panic::set_hook(Box::new(|info| {
        tracing::error!("panic: {info}");
    }));
}

#[derive(Clone, Copy)]
struct Logcat;

/// One formatted event, sent to logcat when dropped.
struct Line {
    priority: Priority,
    buf: Vec<u8>,
}

impl<'a> MakeWriter<'a> for Logcat {
    type Writer = Line;

    fn make_writer(&'a self) -> Line {
        Line {
            priority: Priority::ANDROID_LOG_INFO,
            buf: Vec::new(),
        }
    }

    fn make_writer_for(&'a self, meta: &Metadata<'_>) -> Line {
        let priority = match *meta.level() {
            Level::ERROR => Priority::ANDROID_LOG_ERROR,
            Level::WARN => Priority::ANDROID_LOG_WARN,
            Level::INFO => Priority::ANDROID_LOG_INFO,
            Level::DEBUG => Priority::ANDROID_LOG_DEBUG,
            Level::TRACE => Priority::ANDROID_LOG_VERBOSE,
        };
        Line {
            priority,
            buf: Vec::new(),
        }
    }
}

impl Write for Line {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        self.buf.extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Drop for Line {
    fn drop(&mut self) {
        while self.buf.last() == Some(&b'\n') {
            self.buf.pop();
        }
        // Interior NULs would truncate the C string: replace them.
        for b in &mut self.buf {
            if *b == 0 {
                *b = b' ';
            }
        }
        let Ok(text) = CString::new(std::mem::take(&mut self.buf)) else {
            return;
        };
        let prio = c_int::try_from(self.priority.0).unwrap_or(4);
        // SAFETY: `TAG` and `text` are valid NUL-terminated strings that outlive
        // the call; `__android_log_write` does not keep the pointers.
        #[allow(unsafe_code)]
        unsafe {
            ndk_sys::__android_log_write(prio, TAG.as_ptr(), text.as_ptr());
        }
    }
}
