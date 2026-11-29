# Temi

- **Stato**: segnaposto (M0). Progettazione e implementazione in **M2**.

## Requisiti (dal BRIEF §3)

- Token di tema come dati: palette, tipografia, raggi, spaziature.
- Temi predefiniti: scuro, chiaro, alto contrasto (contrasto verificato secondo WCAG 2.1 AA, e AAA per il tema ad alto contrasto).
- Editor di tema nell'app desktop con anteprima per i profili di display.
- Su ESP32 i colori si riducono a RGB565 e i font a quelli incorporati nel firmware
  (`EmbedForSoftwareRenderer`).
