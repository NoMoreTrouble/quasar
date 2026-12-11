# Architecture Decision Records

Formato [MADR](https://adr.github.io/madr/), in italiano. Ogni decisione non banale ha un ADR;
gli ADR accettati non si modificano: si superano con un nuovo ADR.

| # | Titolo | Stato |
|---|---|---|
| [0001](0001-record-architecture-decisions.md) | Registrare le decisioni architetturali | accettata |
| [0002](0002-licensing-gplv3-slint.md) | Licenza GPL-3.0-only e uso di Slint | accettata |
| [0003](0003-workspace-toolchain-msrv.md) | Struttura del workspace, toolchain e MSRV | accettata |
| [0004](0004-reference-hardware.md) | Hardware di riferimento per il pannello ESP32 | accettata |
| [0005](0005-esp32-firmware-stack.md) | Stack firmware ESP32: esp-idf-svc (std) vs esp-hal (no_std) | accettata |
| [0006](0006-ci-security-pipeline.md) | Pipeline CI/CD di sicurezza | accettata |
| [0007](0007-frame-codec.md) | Codec dei frame: postcard canonico con limite di dimensione | accettata (protocollo v0, instabile) |
| [0008](0008-transport-framing-and-loopback.md) | Trasporto v0: frame con prefisso di lunghezza su TCP, solo loopback fino a M3 | framing accettato; vincolo loopback superato da ADR-0011 |
| [0009](0009-layout-and-theme-schema.md) | Formato di layout e tema, motore a griglia | accettata (formati v1 provvisori) |
| [0010](0010-ui-architecture.md) | Architettura della UI e dell'app desktop | accettata |
| [0011](0011-secure-channel-and-pairing.md) | Canale sicuro (Noise XX), pairing (SPAKE2) e autorizzazione | accettata |
| [0012](0012-docker-integration.md) | Integrazione Docker: API in allowlist, conferme e audit log | accettata |
| [0013](0013-android-app.md) | App Android: struttura, identità nel Keystore, build senza Gradle | accettata |
| [0014](0014-panel-provisioning-and-pairing.md) | Pannello ESP32: credenziali Wi-Fi via USB e codice di pairing mostrato dal pannello | accettata |
