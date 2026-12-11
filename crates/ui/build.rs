//! Compiles the Slint UI.
//!
//! With the `desktop` feature: `app.slint`, which re-exports the dashboard.
//! Without it: only the MCU-compatible `panel.slint` (dashboard + panel overlays), with the fonts
//! embedded for the software renderer (the ESP32 has no font files).
fn main() {
    let desktop = std::env::var_os("CARGO_FEATURE_DESKTOP").is_some();
    let result = if desktop {
        slint_build::compile("ui/app.slint")
    } else {
        slint_build::compile_with_config(
            "ui/panel.slint",
            slint_build::CompilerConfiguration::new()
                .embed_resources(slint_build::EmbedResourcesKind::EmbedForSoftwareRenderer),
        )
    };
    if let Err(e) = result {
        // Build scripts report failures by exiting non-zero.
        #[allow(clippy::print_stderr)]
        {
            eprintln!("failed to compile the Slint UI: {e}");
        }
        std::process::exit(1);
    }
}
