# Prompt per Claude Code — progetto "System Dashboard" multipiattaforma in Rust

> Incolla tutto questo file come primo messaggio in Claude Code, dentro una cartella vuota (oppure salvalo nel repo come `docs/BRIEF.md` e chiedi a Claude Code di leggerlo).

---

## 1. Il tuo ruolo e il tuo grado di autonomia

Sei il lead engineer di questo progetto. Lavora **in autonomia**: progetta, scrivi codice, test, documentazione e pipeline CI/CD senza chiedermi conferma per ogni passo.

**Fermati e chiedimi una decisione SOLO in questi casi** (raggruppa le domande, non più di un blocco per milestone):
1. Scelte hardware: modello esatto della board ESP32, controller del display, touch sì/no.
2. Qualunque cosa cambi la licenza del progetto o introduca una dipendenza con licenza incompatibile con GPLv3.
3. Qualunque cosa esponga il sistema fuori dalla LAN (cloud, relay, port forwarding, telemetria).
4. Breaking change al protocollo di rete o al formato layout/tema dopo che sono stati marcati come stabili (v1).
5. Dipendenze o servizi a pagamento.
6. Quando due opzioni sono equivalenti ma portano a prodotti diversi per l'utente finale.

Per tutto il resto decidi tu, e **registra ogni decisione non banale come ADR** in `docs/adr/` (formato MADR: contesto, opzioni, decisione, conseguenze).

Al primo avvio:
- proponimi 3 nomi per il progetto (e usa un nome provvisorio finché non scelgo);
- chiedimi il modello della board ESP32 e del display che ho (se non lo so, consiglia una ESP32-S3 con PSRAM e display SPI/RGB con risoluzioni tipiche 320×240, 480×320, 800×480);
- poi parti con la Milestone 0 senza aspettare altro.

Mantieni aggiornato `PROGRESS.md` (milestone, stato, prossimi passi, domande aperte), così posso riprendere il lavoro in qualsiasi momento.

---

## 2. Visione del prodotto

Un'applicazione che funziona come un **"task manager" di rete**:
- mostra le metriche del PC (CPU per core, RAM, swap, dischi, rete, GPU se disponibile, temperature, processi principali, uptime);
- mostra e **gestisce i container Docker** (lista, stato, start/stop/restart, log in streaming, statistiche per container);
- **scopre automaticamente** gli altri dispositivi in LAN che eseguono la stessa applicazione e permette di gestirli da un unico punto;
- gira su **PC (Windows, macOS, Linux)**, **Android** e su un **display LCD pilotato da ESP32**, che fa da pannello dedicato e mostra le info del task manager del PC;
- ha un'**interfaccia completamente personalizzabile** dall'utente: colori/temi e **layout** (quali widget, dove, quanto grandi);
- in **landscape** si adatta in modo fluido a formati e risoluzioni diversi (16:9, 4:3, 16:10, 21:9; da 320×240 fino al 4K), sia su mobile sia su ESP32;
- dal PC posso **progettare il layout del display ESP32** con un'anteprima live alla risoluzione esatta del display e inviarlo al dispositivo.

**Ambito di rete: solo LAN.** Niente cloud, niente relay, niente accesso da Internet. Però la LAN va considerata **ostile** (zero trust): tutto autenticato e cifrato.

---

## 3. Decisioni architetturali già prese (vincolanti)

| Area | Decisione |
|---|---|
| Linguaggio | Rust ovunque (stable, edition 2024; MSRV dichiarata). |
| UI | **Slint su tutti i target**: desktop, Android, ESP32-S3. Componenti `.slint` condivisi. |
| Licenza | **GPLv3** per tutto il progetto (così Slint è gratuito anche su embedded). Verifica con `cargo-deny` che tutte le dipendenze siano compatibili. Mostra il badge/About di Slint. |
| Ruolo ESP32 | **Client che renderizza in locale**: riceve dal PC layout, tema e metriche in forma compatta e disegna i widget da sé. Niente streaming di pixel. |
| Rete | Solo LAN. Discovery via **mDNS/DNS-SD** + aggiunta manuale per IP come fallback. |
| Backend | Un **agent** (daemon) su ogni PC: raccoglie metriche, parla con Docker e serve i client. |

### Indicazioni tecniche (puoi discostarti solo con un ADR motivato)
- **Agent**: `tokio`, `axum` (o `tonic` se scegli gRPC), `sysinfo`, `bollard` (Docker API), `mdns-sd`, `rustls`, `tracing`.
- **Protocollo**: messaggi definiti in un crate condiviso `no_std` + `alloc`, serializzati con `postcard` (compatto, adatto all'ESP32), versionati. Stream di metriche push (WebSocket o stream gRPC) + comandi request/response. Scrivi la specifica in `docs/protocol.md`.
- **ESP32**: valuta con uno **spike tecnico precoce** (vedi M0) `esp-idf-svc` (std) contro `esp-hal` + `embassy` (no_std) per Slint + Wi-Fi + crittografia + mDNS. Decidi con un ADR basato su misure reali (RAM, flash, FPS).
- **Android**: Slint con backend Android (`android-activity`), build riproducibile (es. `cargo-apk`/`xbuild`), solo landscape più un portrait di ripiego decente.

### Layout e temi personalizzabili (punto chiave)
- Layout e tema sono **dati, non codice**: uno schema dichiarativo versionato (es. RON/TOML lato utente, `postcard` sul filo) che descrive griglia, widget, posizioni, span, breakpoint e token di tema (palette, tipografia, raggi, spaziature).
- Su MCU non c'è l'interprete Slint a runtime: quindi usa una **libreria di widget compilata** (gauge, sparkline, barra, tabella processi, lista container, testo/valore, orologio…) e fai guidare **posizione, dimensione, visibilità e stile dai dati** (modelli Slint + repeater, coordinate calcolate in Rust da un motore di layout a griglia nel crate `core`).
- **Adattività**: il motore sceglie la variante di layout in base a rapporto d'aspetto e densità (breakpoint per range di aspect ratio e larghezza in dp/px), con regole di riflusso/collasso dei widget quando lo spazio non basta. Stesso motore su tutti i target, testato con test parametrici su molte risoluzioni.
- Temi predefiniti (scuro, chiaro, alto contrasto) + editor tema/layout nell'app desktop con anteprima per profili di display (preset 320×240, 480×320, 800×480, 1024×600, 1280×720, 1920×1080…).
- Validazione rigorosa dello schema (limiti di dimensione, numero di widget, profondità), perché arriva anche dalla rete.

---

## 4. Struttura del repository (proposta, adattala se serve)

```
/crates
  core/            # no_std+alloc: modelli metriche, schema layout/tema, motore di layout, messaggi protocollo
  proto/           # (opzionale) codec, versioning, framing
  security/        # identità dispositivo, pairing, gestione chiavi/certificati
  agent/           # daemon PC: metriche, Docker, API, mDNS
  ui/              # componenti .slint condivisi + binding Rust
  app-desktop/     # app Slint desktop (dashboard multi-host + designer layout)
  app-android/     # app Slint Android
  firmware-esp32/  # firmware display (workspace/target separato se necessario)
/docs              # architettura, ADR, protocollo, threat model, guide
/.github/workflows # CI/CD
/xtask             # automazioni (build, release, generazione diagrammi, fuzz)
```

---

## 5. Sicurezza: secure by design

- **Threat model STRIDE** in `docs/security/threat-model.md` fin da M0, aggiornato a ogni milestone, con diagramma dei trust boundary in Mermaid.
- **Identità del dispositivo**: ogni nodo (agent, app, ESP32) ha una coppia di chiavi (es. Ed25519) generata in locale.
- **Pairing esplicito**: discovery ≠ fiducia. Un nuovo dispositivo diventa trusted solo dopo un pairing con codice mostrato a schermo (PAKE tipo SPAKE2, oppure confronto della fingerprint). Poi mTLS (o Noise, se più adatto all'ESP32: decidilo con un ADR).
- **Autorizzazione**: ruoli (viewer / operator / admin) per dispositivo associato. Le operazioni Docker distruttive richiedono il ruolo admin e una conferma esplicita nella UI.
- **Docker**: l'accesso al socket Docker equivale a root. L'agent non espone mai il socket; offre solo un'API ristretta in allowlist (niente `exec` arbitrario né creazione di container privilegiati nella v1). Audit log di ogni azione.
- **Agent con privilegi minimi** (utente dedicato, servizio systemd/launchd/Windows Service con hardening).
- **Rust**: `#![forbid(unsafe_code)]` in tutti i crate in cui è possibile; dove serve `unsafe`, isolalo e documentalo. Niente `unwrap()` nel codice di produzione dei percorsi di rete; parsing difensivo con limiti di dimensione.
- **ESP32**: Secure Boot v2, Flash Encryption, NVS cifrata per le chiavi, OTA **firmata** e con rollback, JTAG disabilitato in release.
- **Segreti**: mai nel repo; keystore di sistema su PC (keyring) e Android Keystore.

### Pipeline CI/CD di sicurezza (GitHub Actions; adatta se uso altro)
- Qualità: `cargo fmt --check`, `clippy -D warnings` (con lint pedantic selezionati), test su matrice Linux/Windows/macOS, build Android ed ESP32 in CI.
- Supply chain: `cargo-deny` (advisories, licenze compatibili GPLv3, ban, fonti), `cargo-audit`, `osv-scanner`, valuta `cargo-vet`; Dependabot/Renovate.
- SAST: CodeQL e/o Semgrep; `gitleaks` per i segreti; report `cargo-geiger` su `unsafe`.
- Testing avanzato: `cargo-fuzz` sui parser del protocollo e dello schema layout (job notturno), `miri` sul crate `core`, property testing (`proptest`) sul motore di layout.
- Release: SBOM CycloneDX (`cargo-cyclonedx`), firma degli artefatti con Sigstore/cosign, provenance SLSA, build riproducibili dove possibile, APK firmato, firmware ESP32 firmato.
- Hardening della pipeline: action fissate per SHA, permessi minimi del `GITHUB_TOKEN`, OpenSSF Scorecard, branch protection documentata.
- `SECURITY.md` con la policy di disclosure.

---

## 6. Documentazione (obbligatoria e curata)

In `docs/`, in italiano (codice, identificatori e commenti in inglese):
- `architecture.md` con diagrammi **Mermaid**: C4 (contesto, container, componenti), deployment, sequence diagram per discovery, pairing, stream metriche, azione Docker, invio layout all'ESP32, OTA.
- `adr/` con tutte le decisioni.
- `protocol.md` (messaggi, versioning, compatibilità), `layout-schema.md` (con esempi), `theming.md`.
- `security/threat-model.md`, `security/pentest-plan.md` (vedi sotto), `SECURITY.md`.
- Guide: build per ogni target, flash dell'ESP32, guida utente per temi/layout, `CONTRIBUTING.md`.
- `README.md` con screenshot/GIF appena disponibili.

---

## 7. Preparazione al penetration test (da eseguire in futuro)

Non eseguire pentest adesso. Prepara invece `docs/security/pentest-plan.md` con:
- superficie d'attacco (porte, endpoint, mDNS, pairing, interfaccia Docker, OTA, file di layout importabili, UART/JTAG dell'ESP32);
- standard di riferimento: OWASP ASVS (API/agent), OWASP MASVS/MASTG (Android), linee guida OWASP IoT / ETSI EN 303 645 (ESP32);
- casi di test per ogni minaccia del threat model;
- strumenti suggeriti: nmap, Burp Suite/OWASP ZAP, mitmproxy (tentativi di MITM e downgrade), MobSF e Frida (Android), esptool/espefuse (verifica di flash encryption e secure boot), fuzzing con cargo-fuzz/AFL++;
- un ambiente di laboratorio riproducibile (es. docker-compose con più agent finti + emulatore Android).

Inoltre, aggiungi già ora dei **test di sicurezza automatici** (test negativi: client non associato rifiutato, messaggi malformati/oversize, replay, escalation di ruolo).

---

## 8. Milestone

Ogni milestone si chiude con: CI verde, documentazione e diagrammi aggiornati, ADR, `PROGRESS.md` aggiornato e una breve demo riproducibile (comandi per provarla).

- **M0 – Fondamenta**: workspace, licenza, CI di sicurezza completa, scheletro della documentazione, threat model v0. **Spike ESP32** (Slint "hello world" + Wi-Fi + una connessione cifrata sulla board reale o in emulazione) per ridurre subito il rischio più grande.
- **M1 – Core + Agent**: modelli metriche, protocollo v0, agent che espone le metriche locali, CLI di debug.
- **M2 – App desktop**: dashboard Slint, motore di layout, temi, persistenza delle preferenze, layout adattivo testato su molte risoluzioni.
- **M3 – Rete**: discovery mDNS, identità, pairing, mTLS/Noise, vista multi-host, ruoli.
- **M4 – Docker**: lista/stato/azioni/log/statistiche, conferme, audit log.
- **M5 – Android**: app landscape-first, pairing e dashboard.
- **M6 – Firmware ESP32**: rendering locale di layout e tema, ricezione metriche, profili di risoluzione 16:9 e 4:3.
- **M7 – Designer**: editor layout/tema su desktop con anteprima per profilo display e invio all'ESP32; OTA firmata.
- **M8 – Hardening e release**: installer/pacchetti, firme, SBOM, revisione del threat model, pentest plan definitivo.

---

## 9. Regole di lavoro

- Commit piccoli in stile Conventional Commits; un branch per milestone o feature.
- Prima i test (unitari, di integrazione, snapshot della UI dove possibile), poi l'implementazione.
- Non inventare API di crate: verifica la documentazione e le versioni correnti prima di usarle.
- Se qualcosa non è fattibile su un target (es. una metrica su Android), documentalo e degrada con eleganza, senza bloccarti.
- Preferisci soluzioni semplici e verificabili; niente over-engineering prima di averne bisogno.
