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

## Aggiornamento 2026-12-10: board del proprietario

Il proprietario ha comprato una **VIEWE UEDX80480050E-WB-A**, che corrisponde al profilo grande. Da
oggi è la **board di riferimento**; l'ST7796 SPI resta supportato dallo spike (feature `st7796`) ma
non ha hardware su cui essere provato.

| | |
|---|---|
| Modulo | ESP32-S3-WROOM-1 **N16R8** (rev. v0.2): 16 MB flash, 8 MB PSRAM octal AP Memory a 80 MHz (verificati su board) |
| Display | 5" IPS 800×480, controller **ST7262**, RGB parallelo 16 bit (RGB565), nessuna inizializzazione via SPI |
| Pin RGB | HSYNC 39, VSYNC 41, DE 40, PCLK 42; D0–D15 = B0–B4 8, 3, 46, 9, 1 · G0–G5 5, 6, 7, 15, 16, 4 · R0–R4 45, 48, 47, 21, 14 |
| Timing | PCLK 20 MHz sul fronte di discesa; H: impulso 1, back porch 42, front porch 20; V: impulso 10, back porch 12, front porch 4 (≈ 46 Hz) |
| Retroilluminazione | GPIO 2 (PWM) |
| Touch | **GT911** capacitivo, I²C SDA 19 / SCL 20, indirizzo 0x5D (RST e INT non collegati al SoC) |
| USB | CH340C su UART0 (GPIO 43/44); GPIO 19/20 sono usate dal touch, quindi niente USB nativo |
| Altro | slot microSD (CS 10, SPI 11/12/13), LED RGB WS2812 |

Fonti: datasheet "UEDX80480050E-WB-A V3.3 SPEC" e la definizione della board nel repository del
produttore (`VIEWESMART/UEDX80480050ESP32-5inch-Touch-Display`,
`BOARD_VIEWE_UEDX80480050E_WB_A.h`). Il produttore ha anche una variante `..._WB_A_2.h`: la board
del proprietario funziona con la prima.

**eFuse**: Secure Boot e Flash Encryption sono disattivati e gli eFuse di sicurezza sono vergini. Per
decisione del proprietario non si toccano finché non approva esplicitamente una procedura (M8).

## Conseguenze

- Tutte le misure dello spike e i profili di test del layout usano questi formati.
- Il firmware astrae il driver del display dietro un trait interno per supportare SPI e RGB.
- Se il proprietario sceglie una board diversa basata su S3 con PSRAM, l'impatto è limitato
  al pinout e al modello di controller.
