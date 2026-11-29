# PROGRESS: Quasar

_Ultimo aggiornamento: 2026-11-29 · Branch corrente: `m0/foundations`_

## Decisioni del proprietario

| Data | Domanda | Risposta |
|---|---|---|
| 2026-11-29 | Nome del progetto | **Quasar** |
| 2026-11-29 | Board ESP32 | "Consigliami" → **ESP32-S3-N16R8** ([ADR-0004](docs/adr/0004-reference-hardware.md)) |
| 2026-11-29 | Display | "Consigliami" → **480×320 SPI ST7796** + profilo **800×480 RGB** |
| 2026-11-29 | Touch | **Opzionale** (supportato se presente, mai richiesto) |

## Milestone

| # | Milestone | Stato |
|---|---|---|
| M0 | Fondamenta + spike ESP32 | 🟡 **completata in locale**, CI da verificare al primo push |
| M1 | Core + Agent (metriche, protocollo v0, CLI di debug) | ⚪ da iniziare |
| M2 | App desktop, motore di layout, temi | ⚪ |
| M3 | Rete: mDNS, identità, pairing, canale cifrato, ruoli | ⚪ |
| M4 | Docker | ⚪ |
| M5 | Android | ⚪ |
| M6 | Firmware ESP32 | ⚪ |
| M7 | Designer + OTA firmata | ⚪ |
| M8 | Hardening e release | ⚪ |

## M0: dettaglio

| Attività | Stato |
|---|---|
| Workspace Cargo, toolchain fissata (1.100.1), MSRV 1.95, lint di workspace | ✅ |
| Licenza GPL-3.0-only, `cargo-deny` con allowlist GPLv3-compatibile | ✅ (`cargo deny check` verde in locale) |
| `quasar-core`: codec dei frame canonico + test negativi + proptest | ✅ |
| `quasar-security`: identità Ed25519, fingerprint | ✅ |
| `quasar-agent`: scheletro CLI | ✅ |
| CI: qualità, sicurezza, CodeQL, fuzz notturno, Scorecard, release firmata, ESP32 + QEMU | ✅ scritta; ⚠️ **mai eseguita** (nessun remote) |
| Documentazione: architettura (C4 + sequenze), 7 ADR, protocollo, threat model v0, pentest plan v0, guide | ✅ |
| Spike ESP32: build per la board + esecuzione in QEMU con Slint, rete e Noise XX verso l'host | ✅ in emulazione; ⏳ misure su board reale |

### Demo riproducibile (M0)

```sh
cargo xtask ci                                  # fmt, clippy, test, cargo-deny
cargo run -p quasar-agent -- fingerprint
cargo +nightly miri test -p quasar-core --lib
cargo +nightly fuzz run --fuzz-dir fuzz decode_frame -- -max_total_time=60
# Spike ESP32 in QEMU: vedi firmware-esp32/README.md, sezione "Spike in emulazione"
```

## Prossimi passi

1. **Pubblicare il repository** su GitHub (sostituire `OWNER` in `Cargo.toml`), far girare la CI
   e correggere ciò che fallisce; applicare la branch protection (`CONTRIBUTING.md`).
2. **M1**: modelli delle metriche in `quasar-core`, messaggi `Hello`/`Subscribe`/`MetricsSnapshot`,
   raccolta con `sysinfo` nell'agent, CLI di debug (`quasar-agent watch`), fuzz target per i nuovi messaggi.
3. Quando la board sarà disponibile: flash dello spike, misura di FPS e heap con il Wi-Fi, e
   chiusura dell'ADR-0005 (da "proposta" ad "accettata").

## Domande aperte per il proprietario

1. **GPL-3.0-only vs GPL-3.0-or-later**: ho scelto `-only`, allineata a Slint
   ([ADR-0002](docs/adr/0002-licensing-gplv3-slint.md)). Va bene così?
2. **Hosting**: GitHub come previsto dal BRIEF? Con quale owner/nome del repository?
3. **Board**: se ne compri una, la N16R8 con ST7796 (o una board S3 con 800×480 integrato) è
   compatibile con tutto quanto fatto finora.

## Note e debiti tecnici

- I diagrammi Mermaid non sono ancora stati renderizzati con mermaid-cli: lo farà GitHub al
  primo push. Possibile job CI di validazione in M1.
- Lo spike firmware dipende da `snow` 0.10 → `curve25519-dalek` 4.1.3 (RUSTSEC-2026-0620: riguarda
  solo il backend AVX-512, non usato sull'ESP32 né per X25519). Il firmware non è ancora sotto
  `cargo-deny`; lo sarà in M6.
- `cargo-vet` rinviato a M8 ([ADR-0006](docs/adr/0006-ci-security-pipeline.md)).
- Toolchain installata in locale: `espup` (toolchain `esp`), `ldproxy`, `espflash` 4.5.0,
  `cargo-deny` 0.21.0 (le ultime versioni richiedono rustc ≥ 1.95 per la compilazione).
