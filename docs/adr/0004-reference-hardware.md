# ADR-0004: Hardware di riferimento per il pannello ESP32

- **Stato**: accettata
- **Data**: 2026-11-29
- **Decisori**: proprietario ("non lo so: consigliami") + lead engineer

## Contesto e problema

Il proprietario non ha ancora una board. Serve un riferimento per lo spike (M0) e il firmware (M6),
senza legare il prodotto a un solo modello.

## Fattori decisionali

- Slint (renderer software) ha bisogno di RAM per la cache del testo/immagini e, sui display RGB,
  per il framebuffer: la PSRAM è di fatto obbligatoria.
- Spazio flash per due slot OTA (rollback) con firmware Slint + Wi-Fi + crittografia.
- Supporto a Secure Boot v2 e Flash Encryption.
- Disponibilità e costo.

## Decisione

- **SoC/modulo**: **ESP32-S3-WROOM-1 N16R8** (16 MB flash QIO, 8 MB PSRAM octal, dual-core 240 MHz).
  Le GPIO 33–37 sono occupate dalla PSRAM octal e non vanno usate per il display.
- **Display primario**: **480×320 SPI, controller ST7796** (3,5", 3:2). Driver `mipidsi`.
  Alternativa compatibile ILI9488 (stesso formato, cambia il modello `mipidsi`).
- **Profilo grande**: **800×480 RGB parallelo** (ST7262/EK9716, 5", ~5:3), es. board Sunton/Waveshare
  ESP32-S3 con display integrato; framebuffer in PSRAM tramite il driver `esp_lcd` RGB di ESP-IDF.
- **Profilo minimo supportato dal motore di layout**: 320×240 (ILI9341/ST7789, 4:3).
- **Touch**: **opzionale**. Il firmware rileva un controller capacitivo (GT911/FT6x36 via I²C) se
  presente; nessuna funzione del prodotto lo richiede. Le azioni distruttive non sono mai
  eseguibili dal pannello (minore superficie d'attacco fisica).

Pinout di riferimento (DevKitC-1 + modulo SPI): SCLK 12, MOSI 11, CS 10, DC 9, RST 8, BL 7.

## Conseguenze

- Tutte le misure dello spike e i profili di test del layout usano questi formati.
- Il firmware astrae il driver del display dietro un trait interno per supportare SPI e RGB.
- Se il proprietario sceglie una board diversa basata su S3 con PSRAM, l'impatto è limitato
  al pinout e al modello di controller.
