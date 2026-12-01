# Schema di layout

- **Versione del formato**: 1 (provvisoria, vedi [ADR-0009](adr/0009-layout-and-theme-schema.md))
- Implementazione: `crates/core/src/layout.rs` · Esempio completo: [`examples/overview.layout.ron`](examples/overview.layout.ron)

Un layout è un **dato**: lo stesso file guida la dashboard desktop, l'app Android e il pannello
ESP32. Gli utenti lo scrivono in RON; sulla rete viaggia in postcard.

## Struttura

```text
LayoutDoc
├── version: 1
├── name: "Overview"
└── variants: [LayoutVariant]           // provate in ordine, la prima che corrisponde vince
    ├── name: "wide"
    ├── when: Breakpoint                // quando si applica
    │   ├── min_aspect_milli / max_aspect_milli   // larghezza/altezza × 1000 (16:9 = 1777)
    │   └── min_width_dp / max_width_dp           // larghezza in dp
    ├── grid: Grid { columns, rows, gap_dp, padding_dp }
    └── widgets: [WidgetSlot]
        ├── widget: WidgetKind
        ├── col, row                    // cella in alto a sinistra (da 0)
        ├── col_span, row_span          // default 1
        └── min_width_dp, min_height_dp // default 0: sotto questa misura il widget si nasconde
```

Limiti inferiori inclusi, superiori esclusi; un campo omesso o `None` lascia il limite aperto.
Se nessuna variante corrisponde si usa **l'ultima**: conviene che l'ultima abbia `when: Breakpoint()`.

## Widget disponibili

| `WidgetKind` | Mostra |
|---|---|
| `HostInfo` | nome host, sistema operativo, uptime / stato della connessione |
| `CpuGauge` | uso CPU totale (gauge circolare) |
| `CpuCores` | barre per core (una riga se c'è spazio, altrimenti più righe) |
| `CpuHistory` | sparkline dell'uso CPU (ultimi 120 campioni) |
| `Memory` | barre RAM e swap |
| `MemoryHistory` | sparkline della RAM |
| `Disks(rows: N)` | dischi: uso e capacità |
| `Network` | velocità di download e upload |
| `NetworkHistory` | sparkline di download e upload |
| `Gpu` | GPU: uso e memoria |
| `Temperatures` | sensori, i più caldi per primi |
| `Processes(rows: N)` | processi più attivi |
| `LoadAverage` | load average a 1/5/15 minuti |
| `Clock` | ora locale |
| `Containers(rows: N)` | container Docker: stato, CPU, memoria (sola lettura) |

## Esempio minimo

```ron
LayoutDoc(
    version: 1,
    name: "Mini",
    variants: [
        LayoutVariant(
            name: "small",
            when: Breakpoint(max_width_dp: Some(600)),
            grid: Grid(columns: 2, rows: 2, gap_dp: 4, padding_dp: 4),
            widgets: [
                WidgetSlot(widget: CpuGauge, col: 0, row: 0, row_span: 2),
                WidgetSlot(widget: Memory, col: 1, row: 0),
                WidgetSlot(widget: Clock, col: 1, row: 1),
            ],
        ),
        LayoutVariant(
            name: "any",
            when: Breakpoint(),
            grid: Grid(columns: 3, rows: 2, gap_dp: 8, padding_dp: 8),
            widgets: [
                WidgetSlot(widget: CpuGauge, col: 0, row: 0),
                WidgetSlot(widget: CpuHistory, col: 1, row: 0, col_span: 2),
                WidgetSlot(widget: Memory, col: 0, row: 1),
                WidgetSlot(widget: Processes(rows: 8), col: 1, row: 1, col_span: 2,
                           min_width_dp: 200, min_height_dp: 100),
            ],
        ),
    ],
)
```

## Regole del motore

1. Si sceglie la variante (aspect ratio e larghezza in dp del viewport).
2. L'area (viewport meno padding) si divide in colonne e righe uniformi separate dal gap; il
   resto della divisione va ai primi tracciati, quindi la griglia riempie l'area esattamente.
3. Ogni widget riceve il rettangolo delle celle che copre.
4. Se il rettangolo è più piccolo della dimensione minima, il widget **si nasconde** e gli altri
   non si spostano.
5. Se padding e gap non lasciano spazio, si nasconde tutto.

## Validazione

Un layout non valido viene rifiutato per intero (nell'app desktop: avviso nei log e uso del
layout predefinito).

| Regola | Limite |
|---|---|
| `version` | deve essere 1 |
| varianti | 1–8 |
| widget per variante | ≤ 48 |
| colonne, righe | 1–24 |
| gap, padding, dimensioni minime | ≤ 4096 dp |
| span | ≥ 1 e dentro la griglia |
| sovrapposizioni | nessuna cella condivisa |
| righe di `Disks`/`Processes` | ≤ 32 |
| nomi | ≤ 64 byte |
| file RON | ≤ 256 KiB |

## Il layout predefinito "Overview"

| Variante | Quando | Griglia |
|---|---|---|
| `compact` | aspect ≥ 1:1 e larghezza < 600 dp (pannelli 320×240, 480×320) | 3×3 |
| `ultrawide` | aspect ≥ 2,2 (21:9, 32:9) | 8×4 |
| `wide` | aspect ≥ 1,5 (16:9, 16:10, 3:2) | 6×4 |
| `4:3` | aspect ≥ 1 (4:3, 5:4) | 4×4 |
| `portrait` | tutto il resto | 2×6 |

![Dashboard 1920×1080](img/dark-1920x1080.png)
