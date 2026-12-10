# ADR-0005: Stack firmware ESP32: esp-idf-svc (std) vs esp-hal + embassy (no_std)

- **Stato**: **proposta**. Diventa "accettata" quando le misure sulla board reale (FPS, heap a
  runtime) confermano le stime. Nessuna board è disponibile al 2026-11-29.
- **Data**: 2026-11-29

## Contesto e problema

Il pannello ESP32-S3 deve eseguire insieme: Slint (renderer software), Wi-Fi, mDNS, un canale
cifrato e autenticato (Noise o mTLS), storage cifrato delle chiavi, OTA firmata con rollback,
Secure Boot v2 e Flash Encryption (BRIEF §5). Sono possibili due stack Rust:

1. **`esp-idf-svc` (std)**: Rust sopra ESP-IDF (FreeRTOS, lwIP, mbedTLS, driver C di Espressif).
2. **`esp-hal` + `embassy` (no_std)**: HAL bare-metal in Rust, `esp-radio` per il Wi-Fi,
   `embassy-net`, crate `no_std` per mDNS e crittografia.

## Fattori decisionali

| Fattore | esp-idf-svc (std) | esp-hal + embassy (no_std) |
|---|---|---|
| Slint | ok (feature `std` + renderer software, piattaforma custom) | ok, è il percorso degli esempi MCU ufficiali di Slint |
| Wi-Fi | driver ESP-IDF, maturo | `esp-radio`, maturo ma più giovane |
| mDNS | componente `mdns` di ESP-IDF, maturo (anche come responder) | `edge-mdns`, meno maturo |
| Canale sicuro | `snow` (Noise) puro Rust su std; mbedTLS per TLS/mTLS | `snow`/`clatter` no_std; `embedded-tls` (solo client TLS 1.3) |
| NVS cifrata, OTA + rollback | API ESP-IDF pronte (`esp_ota_*`, NVS encryption) | da comporre (`esp-bootloader-esp-idf`, `esp-storage`, logica OTA propria) |
| Secure Boot v2 / Flash Enc. | bootloader ESP-IDF, documentato e supportato | dipende comunque dal bootloader ESP-IDF; integrazione meno documentata |
| Flash / RAM | footprint maggiore (FreeRTOS + lwIP + mbedTLS) | footprint minore |
| Tempo di build / CI | prima build lunga (scarica ESP-IDF, ~GB), cacheabile | build veloce, solo cargo |
| `unsafe` / FFI | FFI verso C (bindgen) | quasi tutto Rust |

## Spike (M0)

`firmware-esp32/spike/` implementa sullo stack std: UI Slint su ST7796 480×320 (render riga per
riga via SPI, misura degli FPS), Wi-Fi STA, handshake Noise `XX_25519_ChaChaPoly_BLAKE2s` e round
trip cifrato verso `firmware-esp32/spike-peer` (host), con log dell'heap interno/PSRAM a ogni fase.

### Misure (2026-11-29, dettaglio in `firmware-esp32/README.md`)

| Misura | Valore | Ambiente |
|---|---|---|
| Immagine app release | **856 KB** (13,6% di uno slot OTA da 6 MB) | build |
| Heap interno libero dopo init Slint | 344 KB (Slint ≈ 4 KB) | QEMU |
| Heap interno libero con rete + UI a regime | ≈ 288 KB, stabile | QEMU (Ethernet emulata) |
| Handshake Noise XX + round trip cifrato verso host | **funziona**, ≈ 0,4 KB di heap residuo | QEMU |
| FPS reali su SPI 40 MHz | non misurabili: nessuna board ST7796 | — |

### Misure su board (2026-12-10, VIEWE UEDX80480050E-WB-A, 800×480 RGB)

| Misura | Valore | Note |
|---|---|---|
| Immagine app release | 900 KB (14,3% di uno slot OTA) | con driver RGB e GT911 |
| PSRAM | 8 MB octal, 7,3 MB al heap | codice e rodata eseguiti dalla PSRAM (XIP) |
| Heap interno libero con UI a regime, senza Wi-Fi | **≈ 210 KB**, stabile | include 64 KB di stack del thread UI e 32 KB di bounce buffer |
| Frame rate | **46 fps**, pari al refresh del pannello | doppio buffer in PSRAM sincronizzato a fine frame |
| Heap interno con Wi-Fi + Noise | **da misurare** | — |

Stima teorica degli FPS: un frame pieno 480×320×16 bit sono 2,46 Mbit, cioè circa 16 fps al massimo
con SPI a 40 MHz. Con il ridisegno parziale di Slint (`ReusedBuffer`) i widget che cambiano poco
(gauge, testo) restano ben sopra i 30 fps.

Ostacoli trovati e risolti: la feature `std` di Slint richiede `memmap2` (si usa il set di
feature MCU); la feature `std` di `snow` attiva `ring`, che non linka per Xtensa (quindi niente
rustls+ring sull'ESP32).

## Decisione (proposta)

**`esp-idf-svc` (std).** Il rischio maggiore del progetto è la sicurezza del dispositivo (Secure
Boot, Flash Encryption, NVS cifrata, OTA con rollback, mDNS responder), non la RAM. ESP-IDF offre
tutti questi pezzi già maturi e documentati da Espressif, mentre sullo stack no_std andrebbero
assemblati e mantenuti da noi. Il maggiore footprint è irrilevante su un N16R8.

Rimane la porta aperta: il codice condiviso (`quasar-core`) è `no_std`, quindi un eventuale passaggio
a esp-hal toccherebbe solo il layer di piattaforma del firmware.

## Conseguenze

- La CI deve installare la toolchain `esp` e cacheare `.embuild` (job ESP32 aggiunto con lo spike).
- `unsafe` nel firmware limitato alle chiamate FFI ESP-IDF, isolato e documentato (`// SAFETY:`).
- **Criterio di ripensamento**: se su board l'heap interno libero con Wi-Fi + Slint + Noise scende
  sotto ~40 KB o gli FPS dei widget tipici sotto 20, si riapre l'ADR e si misura lo stack no_std.
