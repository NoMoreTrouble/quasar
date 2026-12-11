# ADR-0005: Stack firmware ESP32: esp-idf-svc (std) vs esp-hal + embassy (no_std)

- **Stato**: **accettata** (2026-12-10), dopo le misure sulla board reale (sotto). Era "proposta" dal
  2026-11-29, in attesa di una board.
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
| Immagine app release | 900 KB senza Wi-Fi; **1,6 MB con Wi-Fi** (25,5% di uno slot OTA) | con driver RGB e GT911 |
| PSRAM | 8 MB octal, 7,3 MB al heap; ≈ 5,2 MB liberi a regime | codice e rodata eseguiti dalla PSRAM (XIP); due framebuffer da 750 KB |
| Heap interno libero con UI a regime, senza Wi-Fi | ≈ 210 KB, stabile | include 64 KB di stack del thread UI e 32 KB di bounce buffer |
| Heap interno libero con Wi-Fi + UI + Noise | **≈ 67 KB, minimo 61,7 KB** in 75 s, nessuna perdita | soglia di ripensamento: 40 KB |
| Frame rate con Wi-Fi attivo | **46 fps**, pari al refresh del pannello; immagine stabile | doppio buffer sincronizzato a fine frame, nessun underrun nel log |
| Connessione Wi-Fi (WPA2) | 6,1 s dall'avvio del driver | rete domestica, 2,4 GHz |
| Handshake Noise XX verso il PC | **≈ 370 ms** (653 ms il primo), round trip totale 415–570 ms | X25519 software su Xtensa; costo una tantum per connessione |

### Recupero di RAM interna (2026-12-11)

| Intervento | Effetto misurato |
|---|---|
| Stack del thread UI (64 KB, picco ≈ 49 KB) in PSRAM | +64 KB; rendering un po' più lento: ≈ 44,7 fps medi invece di 46, picchi rari a 45 ms per frame |
| Codice del Wi-Fi fuori dalla IRAM (`CONFIG_ESP_WIFI_IRAM_OPT=n`, `CONFIG_ESP_WIFI_RX_IRAM_OPT=n`) | +18 KB già all'avvio |
| Stack del thread di rete da 32 a 20 KB (picco ≈ 10 KB) | +12 KB |
| `CONFIG_SPIRAM_TRY_ALLOCATE_WIFI_LWIP` | **scartato**: con l'opzione attiva restavano ≈ 17 KB in meno, perché porta anche i valori predefiniti del Wi-Fi a un profilo "prestazioni" con più buffer statici |
| **Totale con Wi-Fi + UI + Noise** | **≈ 160 KB liberi (minimo 157 KB)**, dai ≈ 67 KB di prima |

Vincolo emerso: ESP-IDF interrompe con un assert ogni accesso alla flash (anche la sola ricerca
di una partizione) fatto da un task con lo stack in PSRAM, perché la cache viene congelata. La NVS
quindi si apre nel task principale prima di creare il thread UI, e tutto quello che scrive in flash
(Wi-Fi, NVS, OTA) resta in thread con lo stack in RAM interna.

Stima teorica degli FPS: un frame pieno 480×320×16 bit sono 2,46 Mbit, cioè circa 16 fps al massimo
con SPI a 40 MHz. Con il ridisegno parziale di Slint (`ReusedBuffer`) i widget che cambiano poco
(gauge, testo) restano ben sopra i 30 fps.

Ostacoli trovati e risolti: la feature `std` di Slint richiede `memmap2` (si usa il set di
feature MCU); la feature `std` di `snow` attiva `ring`, che non linka per Xtensa (quindi niente
rustls+ring sull'ESP32).

### Dashboard reale sul pannello (2026-12-11, firmware `firmware-esp32/panel`)

Il firmware di produzione disegna la dashboard condivisa (`quasar-ui`, 13 widget nel profilo
"wide" a 800×480) invece della UI minima dello spike. Misure con la feature `demo`, che cambia
tutti i valori ogni secondo: è il caso peggiore, un aggiornamento completo delle metriche.

| Passo | Render di un aggiornamento |
|---|---|
| Primo firmware: render diretto nel framebuffer in PSRAM | ≈ 250 ms |
| Render riga per riga in un buffer in RAM interna, poi copia nel framebuffer | ≈ 159 ms |
| `opt-level = 3` invece di `"s"` (immagine da 1,3 a 1,7 MB, 27% dello slot) | ≈ 148 ms |
| `quasar-ui` aggiorna i modelli sul posto invece di sostituirli | ≈ 130 ms |
| Pannello RGB creato sul core 0, thread UI fissato sul core 1 | **≈ 120 ms** (media 118–133, massimo 152) |

Prove scartate: stack del thread UI in RAM interna (−13% di tempo, ma 64 KB di RAM interna in
meno), codice in flash invece che in PSRAM (`SPIRAM_XIP_FROM_PSRAM=n`: ≈ 256 ms, molto peggio),
soglia di `malloc` interna abbassata da 16 a 2 KB (≈ 7 KB guadagnati in QEMU, trascurabile). Anche
le dimensioni del font incorporate (`SLINT_FONT_SIZES`) non cambiano il tempo, ma restano perché
prima ogni testo veniva scalato da un'unica bitmap a 12 px, con un risultato meno nitido.

Sostituire i modelli a ogni snapshot faceva ridisegnare a Slint il 57,6% dello schermo anche
quando i dati non cambiavano. Con l'aggiornamento sul posto si scende al 10,6%: restano solo le
sparkline, che si spostano davvero. Con dati che cambiano l'area ridisegnata passa dal 60% al 25%.

Nella stessa prova: heap interno stabile a ≈ 151 KB senza Wi-Fi, stack UI con 22,7 KB liberi su
32 KB, nessun riavvio in 160 s.

**Rispetto al criterio di ripensamento.** Un aggiornamento completo della dashboard vale circa
8 fps, sotto la soglia di 20. Il criterio però confrontava i due stack, e questo costo non dipende
dallo stack: il renderer software di Slint è lo stesso su esp-idf e su esp-hal, e il limite viene
dalla banda della PSRAM, che anche il framebuffer no_std dovrebbe usare. Passare a no_std quindi
non lo cambierebbe. Per il prodotto conta che un aggiornamento al secondo occupa circa il 12% del
core 1 e che la latenza (≈ 120 ms) resta ben dentro il periodo di 1 s. I widget che cambiano poco
restano sui valori dello spike (46 fps). La decisione non cambia. Leve da valutare se servirà più
fluidità (animazioni, interazione al touch): PSRAM a 120 MHz (sperimentale in ESP-IDF), un
renderer a bande in RAM interna, meno punti nelle sparkline sul pannello.

## Decisione

**`esp-idf-svc` (std).** Il rischio maggiore del progetto è la sicurezza del dispositivo (Secure
Boot, Flash Encryption, NVS cifrata, OTA con rollback, mDNS responder), non la RAM. ESP-IDF offre
tutti questi pezzi già maturi e documentati da Espressif, mentre sullo stack no_std andrebbero
assemblati e mantenuti da noi. Il maggiore footprint è irrilevante su un N16R8.

Rimane la porta aperta: il codice condiviso (`quasar-core`) è `no_std`, quindi un eventuale passaggio
a esp-hal toccherebbe solo il layer di piattaforma del firmware.

Le misure su board confermano la scelta: FPS ben sopra 20 e heap interno sopra la soglia di 40 KB.
Il margine però è più stretto delle stime fatte in QEMU, e il firmware di produzione aggiungerà mDNS,
pairing e NVS. In M6 si recupera RAM interna con interventi già previsti da ESP-IDF: stack del thread
UI in PSRAM, buffer di Wi-Fi e lwIP in PSRAM (`CONFIG_SPIRAM_TRY_ALLOCATE_WIFI_LWIP`), meno buffer RX
del Wi-Fi. L'heap interno resta una misura da tenere sotto controllo a ogni passo di M6.

## Conseguenze

- La CI deve installare la toolchain `esp` e cacheare `.embuild` (job ESP32 aggiunto con lo spike).
- `unsafe` nel firmware limitato alle chiamate FFI ESP-IDF, isolato e documentato (`// SAFETY:`).
- **Criterio di ripensamento**: se su board l'heap interno libero con Wi-Fi + Slint + Noise scende
  sotto ~40 KB o gli FPS dei widget tipici sotto 20, si riapre l'ADR e si misura lo stack no_std.
