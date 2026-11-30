# Guida utente: temi e layout

## Dove si trovano i file

| Sistema | Cartella di configurazione |
|---|---|
| Linux | `~/.config/quasar/` |
| macOS | `~/Library/Application Support/dev.quasar.Quasar/` |
| Windows | `%APPDATA%\quasar\Quasar\config\` |

Struttura:

```text
quasar/
├── prefs.ron          # tema e layout scelti, indirizzo dell'agent (scritto dall'app)
├── themes/*.ron       # temi personali
└── layouts/*.ron      # layout personali
```

## Cambiare tema

Dal menu a tendina nella barra in alto. La scelta viene salvata in `prefs.ron`.

## Creare un tema

1. Copia [`docs/examples/dark.theme.ron`](../examples/dark.theme.ron) in `themes/mio.ron`.
2. Cambia `name` e i colori (`"#rrggbb"`).
3. Riavvia l'app: il tema compare nel menu. Se non compare, lancia l'app da terminale e leggi
   l'avviso nei log (`RUST_LOG=info quasar`): il file è troppo grande, ha un errore di sintassi
   o un valore fuori dai limiti ([`theming.md`](../theming.md)).

## Creare un layout

1. Parti da [`docs/layout-schema.md`](../layout-schema.md) (esempio minimo) oppure da
   [`docs/examples/overview.layout.ron`](../examples/overview.layout.ron).
2. Salvalo come `layouts/mio.ron`, con `name: "Mio"`.
3. In `prefs.ron` imposta `layout: "mio"` (il nome del file senza estensione o il campo `name`).
4. Riavvia l'app. Un layout non valido viene ignorato (avviso nei log) e si usa "Overview".

Consigli:
- metti per ultima una variante con `when: Breakpoint()`, che funziona come ripiego;
- usa `min_width_dp`/`min_height_dp` sulle tabelle (processi, dischi) così spariscono invece di
  diventare illeggibili nelle finestre piccole;
- per un pannello 480×320 bastano 5–6 widget su una griglia 3×3.

L'editor visuale di layout e temi, con anteprima per i profili dei display e invio all'ESP32,
arriva con la Milestone 7.
