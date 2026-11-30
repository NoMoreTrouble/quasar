# PROGRESS: Quasar

_Ultimo aggiornamento: 2026-11-30 · Branch: `m2/desktop` (su `m1/core-agent`; `main` = M0, pubblicato su GitHub)_

## Decisioni del proprietario

| Data | Domanda | Risposta |
|---|---|---|
| 2026-11-29 | Nome del progetto | **Quasar** |
| 2026-11-29 | Board ESP32 | "Consigliami" → **ESP32-S3-N16R8** ([ADR-0004](docs/adr/0004-reference-hardware.md)) |
| 2026-11-29 | Display | "Consigliami" → **480×320 SPI ST7796** + profilo **800×480 RGB** |
| 2026-11-29 | Touch | **Opzionale** (supportato se presente, mai richiesto) |
| 2026-11-30 | Licenza | **GPL-3.0-only** confermata |
| 2026-11-30 | Hosting | GitHub `NoMoreTrouble/quasar` (pubblico), push fatto; gestione di issue/PR affidata al lead engineer |

## Milestone

| # | Milestone | Stato |
|---|---|---|
| M0 | Fondamenta + spike ESP32 | ✅ su `main`, CI verde (CI, Security, CodeQL, Scorecard) |
| M1 | Core + Agent (metriche, protocollo v0, CLI di debug) | 🟡 completata, branch pubblicato; PR da aprire (serve `gh`) |
| M2 | App desktop, motore di layout, temi | 🟡 **completata in locale** |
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

## M2: dettaglio

| Attività | Stato |
|---|---|
| Schema di layout (varianti + breakpoint + griglia) e motore in `quasar-core` ([ADR-0009](docs/adr/0009-layout-and-theme-schema.md)) | ✅ |
| Test del motore: proptest (layout casuali × viewport fino a 8K), scansione di 384 combinazioni risoluzione × rapporto × scala, fuzz `layout` | ✅ (il proptest ha trovato e fatto correggere un bug) |
| Temi: token, 3 predefiniti verificati WCAG 2.1 | ✅ |
| `quasar-ui`: widget Slint MCU-compatibili, dashboard guidata dai dati, finestra desktop con About Slint ([ADR-0010](docs/adr/0010-ui-architecture.md)) | ✅ |
| App desktop `quasar`: connessione all'agent con riconnessione, selettore del tema, preferenze persistenti, temi e layout utente da RON | ✅ |
| Test di snapshot UI: 9 profili × 3 temi, PNG in `docs/img/` | ✅ |
| Documentazione: schema di layout, temi, guida utente, ADR-0009/0010, threat model v0.2 | ✅ |

### Demo riproducibile (M2)

```sh
cargo run -p quasar-agent -- run &      # agent locale
cargo run -p quasar-desktop             # app desktop: ridimensiona la finestra per vedere le varianti
cargo xtask screenshots                 # rendering headless di tutti i profili → docs/img/
```

## Prossimi passi

1. Installare `gh` per aprire le PR (M1 → `main`, poi M2) e gestire issue e milestone su GitHub.
2. **M3, rete**: discovery mDNS, identità persistente nel keyring, pairing (SPAKE2 o confronto
   delle fingerprint), canale cifrato (ADR Noise vs mTLS), ruoli, vista multi-host. Sono
   possibili domande per il proprietario (esposizione in LAN: è già prevista dal BRIEF, niente fuori LAN).

## Domande aperte per il proprietario

1. **Repository pubblico o privato** su GitHub? Con un repository privato alcune funzioni gratuite
   (CodeQL, secret scanning, Scorecard pubblicato) richiedono GitHub Advanced Security, cioè un
   servizio a pagamento (BRIEF §1 punto 5).
2. **Board**: se ne compri una, la N16R8 con ST7796 (o una board S3 con 800×480 integrato) è
   compatibile con tutto quanto fatto finora.

## Note e debiti tecnici

- ⚠️ **Crash intermittenti su questa macchina (i9-14900KF, microcode 0x137)**: il test di snapshot
  è andato in segfault in circa il 10% delle esecuzioni, sempre in punti diversi di codice Rust
  *sicuro* (codifica PNG, iteratori). L'ho riprodotto senza Slint con il solo crate `png` (4 crash
  su 30), mentre in esecuzioni successive non è ricapitato (0 su 105, con e senza vincolo ai core).
  ASAN non ha trovato scritture fuori limite prima dei crash, e nei log del kernel non ci sono
  eventi MCE. Il quadro è compatibile con la nota instabilità dei Raptor Lake di 13ª/14ª
  generazione, ma **non è dimostrato**. Consiglio: verificare con uno stress test (es. OCCT o
  `stress-ng --cpu 32 --verify`) e, se gli errori si ripetono, rivolgersi alla garanzia Intel.
  I runner CI non sono interessati.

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
