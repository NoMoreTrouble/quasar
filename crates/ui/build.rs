//! Compiles the Slint UI. `app.slint` re-exports the MCU-compatible dashboard.
fn main() {
    if let Err(e) = slint_build::compile("ui/app.slint") {
        // Build scripts report failures by exiting non-zero.
        #[allow(clippy::print_stderr)]
        {
            eprintln!("failed to compile ui/app.slint: {e}");
        }
        std::process::exit(1);
    }
}
