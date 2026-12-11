# PROGRESS: Quasar

_Ultimo aggiornamento: 2026-12-11 · Branch: `m6/panel-firmware`_

## Decisioni del proprietario

| Data | Domanda | Risposta |
|---|---|---|
| 2026-11-29 | Nome del progetto | **Quasar** |
| 2026-11-29 | Board ESP32 | "Consigliami" → **ESP32-S3-N16R8** ([ADR-0004](docs/adr/0004-reference-hardware.md)) |
| 2026-11-29 | Display | "Consigliami" → **480×320 SPI ST7796** + profilo **800×480 RGB** |
| 2026-11-29 | Touch | **Opzionale** (supportato se presente, mai richiesto) |
| 2026-11-30 | Licenza | **GPL-3.0-only** confermata |
| 2026-12-10 | Board reale | **VIEWE UEDX80480050E-WB-A**: ESP32-S3-N16R8, 5" 800×480 RGB (ST7262), touch GT911 ([ADR-0004](docs/adr/0004-reference-hardware.md)) |
| 2026-12-10 | eFuse | **Non si toccano** finché il proprietario non approva una procedura (Secure Boot / Flash Encryption in M8) |
| 2026-12-11 | Credenziali Wi-Fi del pannello | **Cavo USB dal PC**, anche dall'interfaccia dell'app desktop ([ADR-0014](docs/adr/0014-panel-provisioning-and-pairing.md)) |
| 2026-12-11 | Pairing del pannello | **Codice generato e mostrato dal pannello**, digitato sul PC con `quasar-agent pair --code` ([ADR-0014](docs/adr/0014-panel-provisioning-and-pairing.md)) |
| 2026-11-30 | Hosting | GitHub `NoMoreTrouble/quasar` (pubblico), push fatto; gestione di issue/PR affidata al lead engineer |

## Milestone

| # | Milestone | Stato |
|---|---|---|
| M0 | Fondamenta + spike ESP32 | ✅ su `main`, CI verde (CI, Security, CodeQL, Scorecard) |
| M1 | Core + Agent (metriche, protocollo v0, CLI di debug) | ✅ integrata (PR #1) |
| M2 | App desktop, motore di layout, temi | ✅ integrata (PR #11) |
| M3 | Rete: mDNS, identità, pairing, canale cifrato, ruoli | ✅ integrata (PR #12) |
| M4 | Docker | ✅ integrata (PR #19) |
| M5 | Android | ✅ integrata (PR #26) |
| M6 | Firmware ESP32 | 🟡 spike sulla board reale |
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

## M3: dettaglio

| Attività | Issue | Stato |
|---|---|---|
| ADR canale sicuro: Noise XX + SPAKE2 legato all'handshake ([ADR-0011](docs/adr/0011-secure-channel-and-pairing.md)) | #2 | ✅ |
| Identità X25519 persistente: agent su file 0600, desktop nel keyring (ripiego su file) | #3 | ✅ |
| Discovery mDNS `_quasar._tcp` (TXT non fidato) + aggiunta manuale | #4 | ✅ |
| Pairing con codice monouso, finestra locale, limite di tentativi | #5 | ✅ |
| Trasporto cifrato in `quasar-net`; agent in LAN (solo IP privati), niente più chiaro | #6 | ✅ |
| Ruoli e revoca (`quasar-agent peers`), revoca a caldo | #7 | ✅ (gestione remota da admin: con la UI di M4/M7) |
| Vista multi-host e pairing dall'app desktop | #8 | ✅ |
| Test di sicurezza: non associato, pairing, replay e manomissione via MITM, chiave pinnata, revoca | #9 | ✅ |

### Demo riproducibile (M3)

```sh
cargo run -p quasar-agent -- run &
cargo run -p quasar-agent -- pair --role admin          # → codice
cargo run -p quasar-agent -- --state-dir /tmp/c watch --addr 127.0.0.1:7878 --pair <codice> --count 3
cargo run -p quasar-agent -- peers && cargo run -p quasar-agent -- discover
cargo run -p quasar-desktop                             # "+ Agent" → pairing dalla UI
```

## M4: dettaglio

| Attività | Issue | Stato |
|---|---|---|
| API Docker in allowlist via `bollard`, monitor con statistiche per container ([ADR-0012](docs/adr/0012-docker-integration.md)) | #13 | ✅ |
| Conferma imposta dal protocollo (token monouso legato) + `request_id` crescenti | #14 | ✅ |
| Audit log JSON lines (0600, rotazione) | #15 | ✅ |
| Log in streaming (operator), con limiti e conteggio degli scarti | #16 | ✅ |
| Vista Container nell'app desktop + widget `Containers` per la dashboard | #17 | ✅ |
| Test: 7 end-to-end con motore finto + integrazione con Docker reale (job CI `docker`) | #18 | ✅ |

### Demo riproducibile (M4)

```sh
cargo run -p quasar-agent -- run &                 # con Docker attivo
cargo run -p quasar-agent -- pair --role admin
cargo run -p quasar-desktop                        # "+ Agent" → codice → "Containers"
tail -f ~/.local/share/quasar/audit.log            # una riga JSON per azione
QUASAR_DOCKER_TESTS=1 cargo test -p quasar-agent --test docker_integration   # contro Docker reale
```

## M5: dettaglio

| Attività | Stato |
|---|---|
| `quasar-app`: logica client condivisa da desktop e Android | ✅ |
| `quasar-android`: NativeActivity + helper Java, logcat, multicast lock ([ADR-0013](docs/adr/0013-android-app.md)) | ✅ |
| Identità sigillata da chiave AES-GCM del Keystore (StrongBox sul telefono di prova) | ✅ verificato su dispositivo |
| `cargo xtask android`: build senza Gradle, zip deterministico, zipalign 16 KB, apksigner | ✅ |
| UI: safe area, modalità touch, barra compatta, dialoghi su schermi stretti, snapshot telefono | ✅ |
| Pairing e dashboard dal telefono verso l'agent sul PC | ✅ verificato (2026-12-02) |
| Job CI con doppia build e confronto hash | ✅ verde in CI |
| Vista Container su telefono, rotazione, tastiera, discovery mDNS automatica | ✅ verificato (2026-12-02) |

## M6: dettaglio

| Attività | Stato |
|---|---|
| Board reale identificata, pinout e timing documentati ([ADR-0004](docs/adr/0004-reference-hardware.md)) | ✅ |
| Spike sulla VIEWE: pannello RGB 800×480 a doppio buffer, touch GT911, scelta della board con le feature | ✅ verificato su board (immagine stabile, touch allineato) |
| Misure su board senza Wi-Fi: 46 fps, ≈ 210 KB di heap interno libero | ✅ |
| Misure con Wi-Fi + Noise verso il PC: 46 fps, ≈ 67 KB di heap interno, handshake ≈ 370 ms | ✅ ADR-0005 accettata |
| Recupero di RAM interna: stack UI in PSRAM, Wi-Fi fuori dalla IRAM, stack di rete misurato | ✅ ≈ 160 KB liberi con Wi-Fi (da ≈ 67 KB) |
| Firmware di produzione (`firmware-esp32/panel`): dashboard condivisa di `quasar-ui` resa in locale, barra di stato, schermata del codice di pairing; QEMU a 640×480 (4:3) in CI | ✅ verificato su board con metriche sintetiche |
| Rendering di un aggiornamento completo della dashboard a 800×480 | ✅ ≈ 120 ms (da ≈ 250), heap interno ≈ 151 KB senza Wi-Fi ([ADR-0005](docs/adr/0005-esp32-firmware-stack.md)) |
| Rete sul pannello: Wi-Fi dalla NVS, discovery mDNS dell'agent, sessione Noise, metriche | ⚪ |
| Pairing con codice mostrato dal pannello (`quasar-agent pair --code`) | ⚪ |
| Provisioning via USB: `quasar-agent panel provision` e dall'app desktop | ⚪ |

## Prossimi passi

1. **M6, rete del pannello**: Wi-Fi con credenziali dalla NVS, discovery mDNS dell'agent, sessione
   Noise XX e ricezione delle metriche nella dashboard. Ricontrollare l'heap interno con il Wi-Fi.
2. **M6, pairing e provisioning** ([ADR-0014](docs/adr/0014-panel-provisioning-and-pairing.md)):
   codice mostrato dal pannello e `quasar-agent pair --code`; protocollo seriale di provisioning,
   `quasar-agent panel provision` e azione nell'app desktop.

## Domande aperte per il proprietario

Nessuna.

## Note e debiti tecnici

- **Advisory accettato**: `spake2` 0.4 → `curve25519-dalek` 4.1.3 (RUSTSEC-2026-0620, solo backend
  AVX-512 con la nightly). Ignorato con motivazione in `deny.toml`, `.cargo/audit.toml` e
  `osv-scanner.toml` fino al 2027-06-30 ([ADR-0011](docs/adr/0011-secure-channel-and-pairing.md)).
- La gestione remota dei dispositivi (promozione/revoca da un client admin) non ha ancora una UI:
  oggi si fa con `quasar-agent peers` sul PC dell'agent.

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
- La build ESP-IDF in locale a volte si ferma senza messaggio nel passo `ldgen`: il kernel registra
  segfault di Python, quasi sempre sul core fisico 24 (CPU logiche 12/13), insieme a crash di altri
  programmi. Rilanciando passa. Rafforza il sospetto di instabilità della CPU descritto sopra.
  Il 2026-12-11 il BIOS è stato aggiornato (Gigabyte FQb, 11/09/2026; microcode sempre 0x137) e i
  crash sono continuati. **Prova riproducibile**: 3 build di ESP-IDF consecutive su tutti i core
  tranne il 24 → 3 riuscite, 0 crash; 3 build vincolate al solo core 24 (CPU 12-13) → 1 riuscita,
  2 crash. Il core fisico 24 è difettoso: da segnalare in garanzia a Intel. Nel frattempo le build
  locali si lanciano con `taskset -c 0-11,14-31`.
- Toolchain installata in locale: `espup` (toolchain `esp`), `ldproxy`, `espflash` 4.5.0,
  `cargo-deny` 0.21.0 (le ultime versioni richiedono rustc ≥ 1.95 per la compilazione).
