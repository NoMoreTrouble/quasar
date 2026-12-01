# Quasar

> Task manager di rete per la LAN: metriche dei PC, gestione dei container Docker e pannelli
> dedicati su ESP32. Rust + Slint ovunque, zero trust in LAN.

**Stato: Milestone 4 (Docker).** Gli agent si annunciano in LAN; desktop e CLI si associano
con un codice monouso e comunicano su un canale cifrato e mutuamente autenticato (Noise XX +
SPAKE2). I container Docker si vedono e si gestiscono secondo il ruolo del dispositivo, con
conferma per le azioni distruttive e audit log. Prossimo: Android (M5). Vedi [`PROGRESS.md`](PROGRESS.md).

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
| `crates/app` | Logica client condivisa da desktop e Android: rete, pairing, preferenze, glue UI |
| `crates/app-desktop` | App desktop `quasar` (keyring di sistema) |
| `crates/security` | Identità Ed25519, fingerprint, poi pairing e keystore |
| `crates/agent` | Daemon per PC: collector sysinfo, server di sessione, CLI di debug |
| `firmware-esp32/` | Spike ESP32-S3 (Slint + rete + Noise) e, da M6, il firmware |
| `fuzz/` | Target cargo-fuzz |
| `xtask/` | `cargo xtask ci` e altre automazioni |
| `docs/` | Architettura, ADR, protocollo, threat model, guide |

## Provare

```sh
cargo xtask ci                                   # gate di qualità locali

# Sul PC da monitorare
cargo run -p quasar-agent -- run                 # ascolta su :7878 (solo client in LAN)
cargo run -p quasar-agent -- pair --role admin   # stampa un codice monouso (2 minuti)

# Su un altro PC (o lo stesso)
cargo run -p quasar-desktop                      # "+ Agent" → scegli l'agent scoperto → inserisci il codice
# oppure da terminale:
cargo run -p quasar-agent -- discover
cargo run -p quasar-agent -- --state-dir /tmp/client watch --addr <ip>:7878 --pair <codice>

cargo run -p quasar-agent -- peers               # dispositivi associati (revoke / role)
```

Temi e layout personalizzati: [guida utente](docs/guides/themes-and-layouts.md) ·
Associare dispositivi: [guida al pairing](docs/guides/pairing.md) ·
Container: [guida ai container](docs/guides/containers.md).

## Documentazione

- [Architettura](docs/architecture.md) · [ADR](docs/adr/README.md) · [Protocollo](docs/protocol.md)
- [Pairing e sicurezza dei dispositivi](docs/guides/pairing.md) · [Threat model](docs/security/threat-model.md) · [Piano di pentest](docs/security/pentest-plan.md) · [Policy di sicurezza](SECURITY.md)
- [Schema di layout](docs/layout-schema.md) · [Temi](docs/theming.md) · [Guida temi e layout](docs/guides/themes-and-layouts.md)
- [Guida alla build](docs/guides/build.md) · [Contribuire](CONTRIBUTING.md)

## Licenza

[GPL-3.0-only](LICENSE). L'interfaccia è realizzata con [Slint](https://slint.dev), usato con
licenza GPLv3 ([ADR-0002](docs/adr/0002-licensing-gplv3-slint.md)).
