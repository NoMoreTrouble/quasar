# Firmware ESP32-S3

Workspace separati dal workspace principale (toolchain `esp`, target `xtensa-esp32s3-espidf`;
vedi [ADR-0003](../docs/adr/0003-workspace-toolchain-msrv.md) e
[ADR-0005](../docs/adr/0005-esp32-firmware-stack.md)).

| Cartella | Contenuto |
|---|---|
| `spike/` | Spike tecnico M0: Slint + Wi-Fi + Noise XX su `esp-idf-svc` (codice usa e getta) |
| `spike-peer/` | Responder Noise lato host per lo spike |

Il firmware di produzione arriva in M6.

## Prerequisiti

```sh
cargo install --locked espup ldproxy espflash@4.5.0
espup install --targets esp32s3       # toolchain Xtensa → ~/export-esp.sh
. ~/export-esp.sh                      # in ogni nuova shell
```

La prima build scarica ESP-IDF v5.5.5 e i suoi tool (~2 GB) in `spike/.embuild/`, ignorata da git.

## Spike: build e flash sulla board di riferimento

Board ESP32-S3-N16R8 + ST7796 480×320 SPI. Collegamenti: SCLK 12, MOSI 11, CS 10, DC 9,
RST 8, BL 7 (le GPIO 33–37 sono riservate alla PSRAM octal).

```sh
cd firmware-esp32/spike
# Credenziali e peer solo come variabili d'ambiente in fase di build: mai nel repository.
export QUASAR_WIFI_SSID='…' QUASAR_WIFI_PASS='…' QUASAR_SPIKE_PEER='192.168.1.10:7878'
cargo run --release                    # build + flash + monitor (espflash)

# sul PC, in un altro terminale:
cd firmware-esp32/spike-peer && cargo run --release -- 0.0.0.0:7878
```

Nel monitor seriale compaiono `fps=… avg_render_us=…`, `heap[…]` e `noise XX ok: handshake … ms`.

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
| FPS reali su SPI 40 MHz | **da misurare su board** (≈16 fps teorici a schermo pieno) | — |

Lezioni emerse:
- la feature `std` di Slint attiva il caricamento dei font di sistema (`memmap2`), che non compila
  su ESP-IDF: serve il set di feature MCU anche con std;
- la feature `std` di `snow` attiva `ring`, i cui oggetti C non linkano per Xtensa: si usa `snow`
  senza `std`. Per lo stesso motivo **rustls con il provider `ring` non è un'opzione sull'ESP32**,
  un dato che pesa sull'ADR Noise vs mTLS di M3;
- la partition table custom va passata a espflash, non a `sdkconfig` (esp-idf-sys compila in `OUT_DIR`).
