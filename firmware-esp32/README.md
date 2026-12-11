# Firmware ESP32-S3

Workspace separati dal workspace principale (toolchain `esp`, target `xtensa-esp32s3-espidf`;
vedi [ADR-0003](../docs/adr/0003-workspace-toolchain-msrv.md) e
[ADR-0005](../docs/adr/0005-esp32-firmware-stack.md)).

| Cartella | Contenuto |
|---|---|
| `panel/` | **Firmware di produzione del pannello** (M6, in corso): dashboard condivisa resa in locale |
| `spike/` | Spike tecnico: Slint + Wi-Fi + Noise XX su `esp-idf-svc` (codice usa e getta) |
| `spike-peer/` | Responder Noise lato host per lo spike |

## Prerequisiti

```sh
cargo install --locked espup ldproxy espflash@4.5.0
espup install --targets esp32s3       # toolchain Xtensa → ~/export-esp.sh
. ~/export-esp.sh                      # in ogni nuova shell
```

La prima build scarica ESP-IDF v5.5.5 e i suoi tool (~2 GB) in `.embuild/` dentro la cartella del
crate, ignorata da git. In locale `panel/.embuild` può essere un link simbolico a `spike/.embuild`.

## Pannello: build e flash

Il pannello è un client che rende in locale (BRIEF §3). Usa lo stesso motore di layout
(`quasar-core`) e la stessa dashboard Slint con il suo codice di collegamento (`quasar-ui` senza la
feature `desktop`, quindi con il set di feature MCU) dell'app desktop. Il firmware aggiunge solo la
piattaforma: display, thread e, nei prossimi passi della M6, rete, pairing e provisioning
([ADR-0014](../docs/adr/0014-panel-provisioning-and-pairing.md)).

| Build | Risultato |
|---|---|
| `cargo build --release` | VIEWE 800×480; senza Wi-Fi configurato mostra la barra di stato |
| `--features demo` | metriche sintetiche ogni secondo, per misurare il rendering senza agent |
| `--features qemu,demo` (con `ESP_IDF_SDKCONFIG_DEFAULTS="sdkconfig.defaults;sdkconfig.qemu"`) | QEMU a 640×480, profilo 4:3 |

```sh
cd firmware-esp32/panel
cargo run --release --features demo    # build + flash + monitor
```

Nel monitor: `layout: N widgets visible`, poi ogni 5 s `frames=… avg_render_us=…`, `heap[ui]` e
`stack[ui]`.

Scelte che contano per le prestazioni (misure in
[ADR-0005](../docs/adr/0005-esp32-firmware-stack.md)):

- Slint disegna ogni riga in un buffer in RAM interna, poi la riga viene copiata nel framebuffer
  in PSRAM: fondere i pixel direttamente in PSRAM costava il 37% in più.
- Il pannello RGB si crea sul task principale (core 0), dove cade l'interrupt che copia il
  framebuffer nei bounce buffer, e il thread UI è fissato sul core 1, con lo stack (32 KB) in PSRAM.
- `SLINT_FONT_SIZES` in `.cargo/config.toml` elenca le dimensioni del font da incorporare. Le
  dimensioni arrivano dal tema a runtime e il compilatore di Slint non le vede: senza l'elenco
  incorporerebbe solo i 12 px e scalerebbe tutto il resto.
- Profilo `release` con `opt-level = 3`.

## Spike: build e flash sulla board di riferimento

La build sceglie la board con le feature di Cargo:

| Build | Board |
|---|---|
| `cargo build --release` | **VIEWE UEDX80480050E-WB-A** (riferimento): ESP32-S3-N16R8, 5" 800×480 RGB ST7262, touch GT911 |
| `--features st7796` | ESP32-S3-N16R8 + ST7796 480×320 SPI: SCLK 12, MOSI 11, CS 10, DC 9, RST 8, BL 7 |
| `--features qemu` | QEMU di Espressif, senza display (vedi sotto) |

Pinout e timing della VIEWE sono in [ADR-0004](../docs/adr/0004-reference-hardware.md). La board si
collega via USB-C al CH340C (`/dev/ttyUSB0` su Linux, gruppo `uucp` su Arch e `dialout` su
Debian/Ubuntu; dopo `usermod -aG` serve un nuovo login completo).

```sh
cd firmware-esp32/spike
# Credenziali e peer solo come variabili d'ambiente in fase di build: mai nel repository.
export QUASAR_WIFI_SSID='…' QUASAR_WIFI_PASS='…' QUASAR_SPIKE_PEER='192.168.1.10:7878'
cargo run --release                    # build + flash + monitor (espflash)

# sul PC, in un altro terminale:
cd firmware-esp32/spike-peer && cargo run --release -- 0.0.0.0:7878
```

Nel monitor seriale compaiono `fps=… avg_render_us=…`, `heap[…]` e `noise XX ok: handshake … ms`.
Sulla VIEWE lo schermo mostra anche un cerchio sotto il dito e le coordinate del touch.

> ⚠️ Lo spike non attiva Secure Boot né Flash Encryption, e nessun comando di questa guida scrive
> eFuse: sono operazioni irreversibili, riservate a una procedura approvata (M8).

Note sul pannello RGB (`src/rgb.rs`): due framebuffer in PSRAM e due bounce buffer in RAM interna,
con lo scambio dei buffer sincronizzato a fine frame. Disegnare direttamente nel buffer visualizzato
produceva sfarfallii visibili. Il rendering a schermo pieno richiede più dei 20 KB di stack del task
principale di ESP-IDF, quindi la UI gira in un thread da 64 KB con lo stack in PSRAM. Da quel
thread non si accede mai alla flash: ESP-IDF lo vieta ai task con lo stack in PSRAM (assert in
`esp_cache_freeze_caches_disable_interrupts`). NVS e Wi-Fi si inizializzano altrove.

## Spike in emulazione (QEMU di Espressif)

QEMU emula PSRAM quad (non octal) e un'Ethernet OpenCores, ma non Wi-Fi e display. La feature
`qemu` sostituisce il display con un renderer "a perdere" e usa l'Ethernet emulata; l'host è
raggiungibile come `10.0.2.2`.

```sh
cd firmware-esp32/spike
ESP_IDF_SDKCONFIG_DEFAULTS="sdkconfig.defaults;sdkconfig.qemu" cargo build --release --features qemu
espflash save-image --chip esp32s3 --flash-size 16mb --merge --partition-table partitions.csv \
  target/xtensa-esp32s3-espidf/release/quasar-esp32-spike /tmp/merged.bin
IDF_TOOLS_PATH=$PWD/.embuild/espressif .embuild/espressif/python_env/*/bin/python \
  .embuild/espressif/esp-idf/v5.5.5/tools/idf_tools.py install qemu-xtensa
(cd ../spike-peer && cargo run --release -- 127.0.0.1:7878 &)
$(find .embuild -name qemu-system-xtensa -type f) -nographic -machine esp32s3 -m 4M \
  -drive file=/tmp/merged.bin,if=mtd,format=raw -nic user,model=open_eth
```

Lo stesso test gira in CI (`.github/workflows/esp32.yml`).

## Risultati dello spike (2026-11-29)

| Misura | Valore | Ambiente |
|---|---|---|
| Immagine app (release, `opt-level="s"`, LTO fat) | **856 KB**, cioè il 13,6% di uno slot OTA da 6 MB | build, variante board |
| Sezioni: `.flash.text` / `.flash.rodata` / IRAM / DRAM statica | 554 KB / 210 KB / 70 KB / 19 KB | `xtensa-esp32s3-elf-size` |
| Heap interno libero: boot / dopo init Slint | 356 KB / 344 KB (Slint ≈ 4 KB) | QEMU |
| Heap interno libero con stack di rete + UI a regime | **≈ 288 KB**, stabile (nessuna perdita in 10+ cicli) | QEMU (Ethernet; il Wi-Fi su board consumerà di più) |
| Handshake Noise XX + round trip cifrato | ok; 28–39 ms di handshake | QEMU (tempi **non** rappresentativi) |
| Delta di heap per un handshake | ≈ 0,4 KB residui | QEMU |
| FPS / tempo di render con il ridisegno parziale | 1500+ fps, ~0,6 ms per frame (solo l'area cambiata, senza SPI) | QEMU (**non** rappresentativo) |
| FPS reali su SPI 40 MHz | non misurati: nessuna board ST7796 (≈16 fps teorici a schermo pieno) | — |

### Su board (2026-12-10, VIEWE 800×480 RGB)

| Misura | Valore |
|---|---|
| Immagine app | 900 KB senza Wi-Fi, 1,6 MB con Wi-Fi (25,5% dello slot OTA) |
| PSRAM | 8 MB octal (AP Memory, 80 MHz), codice e rodata eseguiti dalla PSRAM |
| Heap interno libero, UI a regime senza Wi-Fi | ≈ 210 KB, stabile |
| Heap interno libero con Wi-Fi + UI + Noise | ≈ 160 KB (minimo 157 KB) dopo il recupero; ≈ 67 KB prima |
| Frame rate, anche con Wi-Fi | ≈ 45 fps (refresh del pannello 46 Hz, PCLK 20 MHz) |
| Wi-Fi associato | 6,1 s |
| Handshake Noise XX verso il PC in LAN | ≈ 370 ms (primo 653 ms) |

Lezioni emerse:
- la feature `std` di Slint attiva il caricamento dei font di sistema (`memmap2`), che non compila
  su ESP-IDF: serve il set di feature MCU anche con std;
- la feature `std` di `snow` attiva `ring`, i cui oggetti C non linkano per Xtensa: si usa `snow`
  senza `std`. Per lo stesso motivo **rustls con il provider `ring` non è un'opzione sull'ESP32**,
  un dato che pesa sull'ADR Noise vs mTLS di M3;
- la partition table custom va passata a espflash, non a `sdkconfig` (esp-idf-sys compila in `OUT_DIR`).
