# Quasar

> Task manager di rete per la LAN: metriche dei PC, gestione dei container Docker e pannelli
> dedicati su ESP32. Rust + Slint ovunque, zero trust in LAN.

**Stato: Milestone 0 (fondamenta).** Ancora nessuna funzionalità per l'utente finale: vedi
[`PROGRESS.md`](PROGRESS.md).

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
| `crates/core` | `no_std + alloc`: protocollo (codec canonico), poi metriche, schema e motore di layout |
| `crates/security` | Identità Ed25519, fingerprint, poi pairing e keystore |
| `crates/agent` | Daemon per PC (scheletro) |
| `firmware-esp32/` | Spike ESP32-S3 (Slint + rete + Noise) e, da M6, il firmware |
| `fuzz/` | Target cargo-fuzz |
| `xtask/` | `cargo xtask ci` e altre automazioni |
| `docs/` | Architettura, ADR, protocollo, threat model, guide |

## Provare la Milestone 0

```sh
cargo xtask ci                              # gate di qualità locali
cargo run -p quasar-agent -- fingerprint    # genera un'identità effimera e ne mostra la fingerprint
```

Spike ESP32 in emulazione (QEMU, con handshake Noise verso l'host): vedi
[`firmware-esp32/README.md`](firmware-esp32/README.md).

## Documentazione

- [Architettura](docs/architecture.md) · [ADR](docs/adr/README.md) · [Protocollo](docs/protocol.md)
- [Threat model](docs/security/threat-model.md) · [Piano di pentest](docs/security/pentest-plan.md) · [Policy di sicurezza](SECURITY.md)
- [Guida alla build](docs/guides/build.md) · [Contribuire](CONTRIBUTING.md)

## Licenza

[GPL-3.0-only](LICENSE). L'interfaccia è realizzata con [Slint](https://slint.dev), usato con
licenza GPLv3 ([ADR-0002](docs/adr/0002-licensing-gplv3-slint.md)).
