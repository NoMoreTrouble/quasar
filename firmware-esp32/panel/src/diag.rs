//! Heap and stack diagnostics in the log: internal RAM is the scarce
//! resource on this board (ADR-0005), so every phase reports it.

/// Minimum free stack the calling thread ever had (ESP-IDF counts in bytes).
pub fn log_stack(thread: &str) {
    // SAFETY: a NULL handle queries the calling task; read-only.
    let free = unsafe { esp_idf_svc::sys::uxTaskGetStackHighWaterMark(core::ptr::null_mut()) };
    log::info!("stack[{thread}]: min free {free} B");
}

/// Free internal RAM and PSRAM, plus the lowest internal value since boot.
pub fn log_heap(stage: &str) {
    use esp_idf_svc::sys::{
        MALLOC_CAP_INTERNAL, MALLOC_CAP_SPIRAM, heap_caps_get_free_size,
        heap_caps_get_minimum_free_size,
    };
    // SAFETY: read-only queries of the ESP-IDF heap allocator statistics;
    // they take no pointers and are safe to call from any task.
    let (internal, internal_min, psram) = unsafe {
        (
            heap_caps_get_free_size(MALLOC_CAP_INTERNAL),
            heap_caps_get_minimum_free_size(MALLOC_CAP_INTERNAL),
            heap_caps_get_free_size(MALLOC_CAP_SPIRAM),
        )
    };
    log::info!(
        "heap[{stage}]: internal free {internal} B (min {internal_min} B), psram free {psram} B"
    );
}
