fn main() {
    embuild::espidf::sysenv::output();

    // One target board per build: `qemu` (no display), otherwise the VIEWE
    // UEDX80480050E-WB-A (800×480 RGB, ADR-0004).
    println!("cargo::rustc-check-cfg=cfg(board, values(\"viewe\", \"qemu\"))");
    let board = if std::env::var_os("CARGO_FEATURE_QEMU").is_some() {
        "qemu"
    } else {
        "viewe"
    };
    println!("cargo::rustc-cfg=board=\"{board}\"");
    println!("cargo::rustc-env=QUASAR_PANEL_BOARD={board}");
}
