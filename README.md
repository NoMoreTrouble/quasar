# Quasar

> Task manager di rete per la LAN: metriche dei PC, gestione dei container Docker e pannelli
> dedicati su ESP32. Rust + Slint ovunque, zero trust in LAN.

**Stato: Milestone 2 (app desktop).** L'agent raccoglie le metriche locali; l'app desktop le
mostra con layout adattivi e temi personalizzabili. La rete sicura tra più PC arriva con M3:
vedi [`PROGRESS.md`](PROGRESS.md).

![Quasar su 1920×1080, tema scuro](docs/img/dark-1920x1080.png)

| Pannello 480×320 (ESP32) | 800×480 | Portrait | Chiaro | Alto contrasto |
|---|---|---|---|---|
| ![](docs/img/dark-480x320.png) | ![](docs/img/dark-800x480.png) | ![](docs/img/dark-1080x1920.png) | ![](docs/img/light-1280x720.png) | ![](docs/img/high-contrast-1024x768.png) |

<sub>Immagini generate dai test di snapshot (`cargo xtask screenshots`) con dati di esempio.</sub>

## Cosa sarà

- Metriche del PC (CPU per core, RAM, swap, dischi, rete, GPU, temperature, processi, uptime).
- Gestione dei container Docker (stato, start/stop/restart, log, statistiche) con ruoli e audit log.
- Discovery automatica degli altri nodi in LAN (mDNS) e gestione da un unico punto.
- Client per desktop (Windows, macOS, Linux), Android e un **pannello LCD su ESP32-S3** che
  disegna da sé layout e metriche (nessuno streaming di pixel).
- Interfaccia completamente personalizzabile (temi e layout come dati) e adattiva da 320×240 al 4K.
- **Solo LAN, ma ostile**: pairing esplicito, canale cifrato e mutua autenticazione per tutto.

## Struttura

| Percorso | Contenuto |
|---|---|
| `crates/core` | `no_std + alloc`: metriche, protocollo v0 (codec canonico), schema di layout + motore a griglia, temi |
| `crates/net` | Trasporto a frame e client di sessione |
| `crates/ui` | Libreria di widget Slint (MCU-compatibile), dashboard, finestra desktop |
| `crates/app-desktop` | App desktop `quasar` |
| `crates/security` | Identità Ed25519, fingerprint, poi pairing e keystore |
| `crates/agent` | Daemon per PC: collector sysinfo, server di sessione, CLI di debug |
| `firmware-esp32/` | Spike ESP32-S3 (Slint + rete + Noise) e, da M6, il firmware |
| `fuzz/` | Target cargo-fuzz |
| `xtask/` | `cargo xtask ci` e altre automazioni |
| `docs/` | Architettura, ADR, protocollo, threat model, guide |

## Provare

```sh
cargo xtask ci                              # gate di qualità locali
cargo run -p quasar-agent -- snapshot       # un campione delle metriche locali
cargo run -p quasar-agent -- run            # agent su 127.0.0.1:7878 (solo loopback fino a M3)
cargo run -p quasar-agent -- watch          # in un altro terminale: dashboard testuale live
cargo run -p quasar-agent -- watch --json   # oppure uno snapshot JSON per riga
cargo run -p quasar-desktop                 # app desktop (con l'agent avviato)
```

Temi e layout personalizzati: [guida utente](docs/guides/themes-and-layouts.md).

Spike ESP32 in emulazione (QEMU, con handshake Noise verso l'host): vedi
[`firmware-esp32/README.md`](firmware-esp32/README.md).

## Documentazione

- [Architettura](docs/architecture.md) · [ADR](docs/adr/README.md) · [Protocollo](docs/protocol.md)
- [Threat model](docs/security/threat-model.md) · [Piano di pentest](docs/security/pentest-plan.md) · [Policy di sicurezza](SECURITY.md)
- [Schema di layout](docs/layout-schema.md) · [Temi](docs/theming.md) · [Guida temi e layout](docs/guides/themes-and-layouts.md)
- [Guida alla build](docs/guides/build.md) · [Contribuire](CONTRIBUTING.md)

## Licenza

[GPL-3.0-only](LICENSE). L'interfaccia è realizzata con [Slint](https://slint.dev), usato con
licenza GPLv3 ([ADR-0002](docs/adr/0002-licensing-gplv3-slint.md)).
