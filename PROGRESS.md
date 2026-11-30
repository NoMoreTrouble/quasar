# PROGRESS: Quasar

_Ultimo aggiornamento: 2026-11-30 · Branch corrente: `m1/core-agent` (M0 integrata in `main`)_

## Decisioni del proprietario

| Data | Domanda | Risposta |
|---|---|---|
| 2026-11-29 | Nome del progetto | **Quasar** |
| 2026-11-29 | Board ESP32 | "Consigliami" → **ESP32-S3-N16R8** ([ADR-0004](docs/adr/0004-reference-hardware.md)) |
| 2026-11-29 | Display | "Consigliami" → **480×320 SPI ST7796** + profilo **800×480 RGB** |
| 2026-11-29 | Touch | **Opzionale** (supportato se presente, mai richiesto) |
| 2026-11-30 | Licenza | **GPL-3.0-only** confermata |
| 2026-11-30 | Hosting | GitHub, account **NoMoreTrouble** (`repository` aggiornato in `Cargo.toml`) |

## Milestone

| # | Milestone | Stato |
|---|---|---|
| M0 | Fondamenta + spike ESP32 | 🟡 completata in locale, CI da verificare al primo push |
| M1 | Core + Agent (metriche, protocollo v0, CLI di debug) | 🟡 **completata in locale**, CI da verificare al primo push |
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

## M1: dettaglio

| Attività | Stato |
|---|---|
| Modelli delle metriche in virgola fissa con limiti e validazione (`quasar-core::metrics`) | ✅ |
| Protocollo v0: `Hello`/`Welcome`/`Subscribe`/`Unsubscribe`/`Metrics`/`Error`, validazione in decodifica | ✅ |
| Trasporto: prefisso u16 + postcard, solo loopback fino a M3 ([ADR-0008](docs/adr/0008-transport-framing-and-loopback.md)) | ✅ |
| Collector sysinfo: CPU per core, RAM/swap, dischi + I/O, rete, GPU, temperature, processi, uptime, load | ✅ (testato su Linux; Windows/macOS coperti dalla CI) |
| Server: handshake, sottoscrizione, limiti di connessione, timeout, cap alle violazioni, arresto pulito | ✅ |
| CLI di debug: `run`, `watch` (testo/JSON), `snapshot` | ✅ |
| Test: 14 core + 2 proptest + 6 unit agent + 15 end-to-end (inclusi i test di sicurezza negativi) | ✅ |
| Documentazione: protocollo, ADR-0008, threat model v0.1, architettura, guide | ✅ |

### Demo riproducibile (M1)

```sh
cargo xtask ci
cargo run -p quasar-agent -- run &               # agent su 127.0.0.1:7878
cargo run -p quasar-agent -- watch               # dashboard testuale live (Ctrl-C per uscire)
cargo run -p quasar-agent -- watch --json --count 3
cargo run -p quasar-agent -- run --listen 0.0.0.0:7878   # → rifiutato fino a M3
```

## Prossimi passi

1. **Pubblicare il repository** come `NoMoreTrouble/quasar`, far girare la CI e correggere ciò che
   fallisce; applicare la branch protection (`CONTRIBUTING.md`). Posso farlo io, se mi autorizzi
   e installi `gh` (oppure crea il repository vuoto e faccio io il push).
2. **M2**: crate `ui` (componenti `.slint` condivisi), motore di layout a griglia in `quasar-core`
   con test parametrici su molte risoluzioni, schema di layout/tema (RON), temi predefiniti, app
   desktop collegata all'agent locale, persistenza delle preferenze.
3. Quando la board sarà disponibile: misure dello spike su hardware e chiusura dell'ADR-0005.

## Domande aperte per il proprietario

1. **Repository pubblico o privato** su GitHub? Con un repository privato alcune funzioni gratuite
   (CodeQL, secret scanning, Scorecard pubblicato) richiedono GitHub Advanced Security, cioè un
   servizio a pagamento (BRIEF §1 punto 5).
2. **Board**: se ne compri una, la N16R8 con ST7796 (o una board S3 con 800×480 integrato) è
   compatibile con tutto quanto fatto finora.

## Note e debiti tecnici

- I diagrammi Mermaid non sono ancora stati renderizzati con mermaid-cli: lo farà GitHub al
  primo push. Possibile job CI di validazione.
- Su Windows le temperature via WMI spesso richiedono privilegi elevati: l'agent con privilegi
  minimi (M8) potrebbe non vederle. Va documentato quando avremo l'installer.
- postcard non è auto-descrittivo: aggiungere campi ai modelli rompe il wire format. Accettabile
  in v0; strategia di estensibilità da decidere prima di v1 (`docs/protocol.md` §5).
- Lo spike firmware dipende da `snow` 0.10 → `curve25519-dalek` 4.1.3 (RUSTSEC-2026-0620: riguarda
  solo il backend AVX-512, non usato sull'ESP32 né per X25519). Il firmware non è ancora sotto
  `cargo-deny`; lo sarà in M6.
- `cargo-vet` rinviato a M8 ([ADR-0006](docs/adr/0006-ci-security-pipeline.md)).
- Toolchain installata in locale: `espup` (toolchain `esp`), `ldproxy`, `espflash` 4.5.0,
  `cargo-deny` 0.21.0 (le ultime versioni richiedono rustc ≥ 1.95 per la compilazione).
