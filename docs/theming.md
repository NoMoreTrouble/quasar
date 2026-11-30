# Temi

- **Versione del formato**: 1 (provvisoria, vedi [ADR-0009](adr/0009-layout-and-theme-schema.md))
- Implementazione: `crates/core/src/theme.rs` · Esempi: [`examples/`](examples/)

## Struttura

```ron
Theme(
    version: 1,
    name: "Dark",
    palette: Palette(
        background: "#0d1117",  // sfondo della finestra
        surface: "#161b22",     // sfondo delle card
        border: "#30363d",      // bordi, tracce dei gauge
        text: "#e6edf3",        // testo e valori
        text_muted: "#9ba3ad",  // etichette
        accent: "#58a6ff",      // dati principali (sparkline)
        accent_alt: "#bc8cff",  // dati secondari (upload)
        good: "#3fb950",        // uso < 70%
        warning: "#d29922",     // uso 70–90%
        critical: "#f85149",    // uso ≥ 90%
    ),
    typography: Typography(
        base_size_dp: 14,       // testo normale (6–64)
        title_pct: 85,          // titoli delle card, % della base (50–500)
        value_pct: 200,         // valori grandi
        small_pct: 80,          // testo piccolo
    ),
    radius_dp: 8,               // raggio degli angoli (≤ 64)
    spacing_dp: 8,              // spaziatura interna (≤ 64)
)
```

## Temi predefiniti

| Tema | Note |
|---|---|
| Dark | predefinito |
| Light | |
| High contrast | testo AAA (≥ 7:1), bordi bianchi, base 16 dp, angoli vivi |

Un test (`builtin_themes_meet_wcag`) verifica per ogni tema predefinito i rapporti di contrasto
**WCAG 2.1** su sfondo e card: testo e etichette ≥ 4,5:1 (≥ 7:1 nell'alto contrasto), colori di
dati e stato ≥ 3:1. Chi crea un tema proprio può usare `Color::contrast_ratio` (feature `std`)
per controllarlo; l'editor dei temi (M7) mostrerà gli stessi controlli.

| Dark | Light | High contrast |
|---|---|---|
| ![](img/dark-800x480.png) | ![](img/light-1280x720.png) | ![](img/high-contrast-1024x768.png) |

## Sull'ESP32

I colori verranno ridotti a RGB565 e i font saranno quelli incorporati nel firmware
(`EmbedForSoftwareRenderer`): stesso tema, resa leggermente diversa.
