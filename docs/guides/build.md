# Guida alla build

## Host (agent, crate condivisi)

Requisiti: `rustup`. La toolchain è fissata in `rust-toolchain.toml` e rustup la installa da sé.

```sh
cargo build --workspace
cargo xtask ci          # fmt --check, clippy -D warnings, test, cargo-deny (se installato)
cargo run -p quasar-agent -- snapshot [--json]       # campione locale, senza server
cargo run -p quasar-agent -- run [--listen 127.0.0.1:7878] [--sample-ms 1000] [--top 15]
cargo run -p quasar-agent -- watch [--addr 127.0.0.1:7878] [--interval-ms 1000] [--json] [--count N]
cargo run -p quasar-agent -- fingerprint
RUST_LOG=debug cargo run -p quasar-agent -- run     # log dettagliati delle sessioni
```

Strumenti opzionali usati dalla CI:

```sh
cargo install --locked cargo-deny       # licenze, advisory, ban, fonti
rustup toolchain install nightly --component miri
cargo +nightly miri test -p quasar-core --lib
cargo install --locked cargo-fuzz
cargo xtask fuzz                         # 60 s sul decoder dei frame
```

### Metriche per piattaforma

| Metrica | Linux | Windows | macOS |
|---|---|---|---|
| CPU per core, RAM, swap, dischi, rete, processi, uptime | ✅ | ✅ | ✅ |
| Load average | ✅ | — (non esiste) | ✅ |
| Temperature | ✅ (hwmon) | parziale (WMI, spesso richiede privilegi) | ✅ (SMC) |
| GPU | NVIDIA (NVML), AMD/Intel via sysfs se esposti | dipende dal driver | Apple Silicon |

Se un sottosistema non è disponibile, l'agent lo segnala una volta nei log e lo riporta vuoto.

## Android

In arrivo con M5.

## ESP32-S3

Vedi [`firmware-esp32/README.md`](../../firmware-esp32/README.md).
