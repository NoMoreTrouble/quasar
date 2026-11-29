# ADR-0003: Struttura del workspace, toolchain e MSRV

- **Stato**: accettata
- **Data**: 2026-11-29

## Contesto e problema

Il progetto copre host (Linux/Windows/macOS), Android ed ESP32-S3 (Xtensa). Il codice
condiviso deve compilare su tutti i target, e le build devono essere riproducibili.

## Decisione

- **Workspace Cargo unico** in radice per i crate host (`crates/*`, `xtask`), resolver 3,
  edition 2024. Il crate `quasar-core` è `no_std + alloc` e in CI viene compilato anche per
  `thumbv7em-none-eabihf` e `riscv32imc-unknown-none-elf` per garantire che resti `no_std`.
- **Il firmware ESP32 vive fuori dal workspace** (`firmware-esp32/`, workspace separati): richiede
  la toolchain `esp` (fork Xtensa di rustc), `build-std` e un target diverso; tenerlo dentro
  romperebbe `cargo test --workspace` sugli host. Dipende da `quasar-core` per path.
- **Fuzzing** in `fuzz/` (workspace separato, nightly).
- **Toolchain fissata** in `rust-toolchain.toml` (1.100.1 al momento) per build riproducibili;
  aggiornata tramite PR dedicate.
- **MSRV 1.95**, imposta da Slint 1.19 (la dipendenza con la MSRV più alta). Verificata in CI.
- `crates/proto` del BRIEF è assorbito per ora in `quasar-core::protocol` (meno crate, stesso
  confine `no_std`); verrà estratto se il framing/transport crescerà (M3).
- `ui`, `app-desktop`, `app-android` vengono creati nelle milestone che li usano (M2, M5).
- Lint di workspace: `unsafe_code = "forbid"`, `clippy::pedantic` con eccezioni motivate,
  `unwrap_used`/`expect_used`/`panic`/`indexing_slicing` come warning (bloccanti in CI con
  `-D warnings`); consentiti solo nei test (`clippy.toml`).

## Conseguenze

- Il CI host resta veloce e indipendente dalla toolchain ESP.
- Due toolchain da mantenere (stable fissata + `esp` via `espup`).
- Un aumento della MSRV di Slint richiede di aggiornare `rust-version`, `clippy.toml` e il job MSRV.
