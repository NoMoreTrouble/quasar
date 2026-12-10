fn main() {
    embuild::espidf::sysenv::output();

    // One target board per build: `qemu` (no display), `st7796` (SPI module of
    // ADR-0004), otherwise the VIEWE UEDX80480050E-WB-A (800×480 RGB).
    println!("cargo::rustc-check-cfg=cfg(board, values(\"viewe\", \"st7796\", \"qemu\"))");
    let qemu = std::env::var_os("CARGO_FEATURE_QEMU").is_some();
    let st7796 = std::env::var_os("CARGO_FEATURE_ST7796").is_some();
    let board = match (qemu, st7796) {
        (true, true) => panic!("features `qemu` and `st7796` are mutually exclusive"),
        (true, false) => "qemu",
        (false, true) => "st7796",
        (false, false) => "viewe",
    };
    println!("cargo::rustc-cfg=board=\"{board}\"");
    println!("cargo::rustc-env=QUASAR_SPIKE_BOARD={board}");

    slint_build::compile_with_config(
        "ui/spike.slint",
        slint_build::CompilerConfiguration::new()
            .embed_resources(slint_build::EmbedResourcesKind::EmbedForSoftwareRenderer),
    )
    .expect("failed to compile the spike UI");
}
