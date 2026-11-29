# Guida alla build

## Host (agent, crate condivisi)

Requisiti: `rustup`. La toolchain è fissata in `rust-toolchain.toml` e rustup la installa da sé.

```sh
cargo build --workspace
cargo xtask ci          # fmt --check, clippy -D warnings, test, cargo-deny (se installato)
cargo run -p quasar-agent -- info
cargo run -p quasar-agent -- fingerprint
```

Strumenti opzionali usati dalla CI:

```sh
cargo install --locked cargo-deny       # licenze, advisory, ban, fonti
rustup toolchain install nightly --component miri
cargo +nightly miri test -p quasar-core --lib
cargo install --locked cargo-fuzz
cargo xtask fuzz                         # 60 s sul decoder dei frame
```

## Android

In arrivo con M5.

## ESP32-S3

Vedi [`firmware-esp32/README.md`](../../firmware-esp32/README.md).
