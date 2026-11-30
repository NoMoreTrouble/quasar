# ADR-0009: Formato di layout e tema, motore a griglia

- **Stato**: accettata. I formati sono **v1 provvisori**: diventano stabili, e quindi soggetti
  al BRIEF §1 punto 4, quando il designer (M7) li userà per inviarli all'ESP32.
- **Data**: 2026-11-30

## Contesto e problema

Il BRIEF §3 chiede layout e temi "dati, non codice", adattivi da 320×240 al 4K, con lo stesso
motore su desktop, Android ed ESP32 (dove non c'è l'interprete Slint) e una validazione rigorosa,
perché i layout arrivano anche dalla rete.

## Opzioni considerate

1. **Griglia uniforme con varianti selezionate da breakpoint** (aspect ratio e larghezza in dp).
2. Layout a vincoli o flex (stile CSS flexbox/grid completo).
3. Coordinate assolute per ogni profilo di display.

## Decisione

**Opzione 1**, implementata in `quasar-core::layout` (`no_std`):

- `LayoutDoc { version, name, variants[] }`. Ogni `LayoutVariant` ha un `Breakpoint`
  (`min/max_aspect_milli`, `min/max_width_dp`), una `Grid` (colonne, righe, gap, padding in dp)
  e `WidgetSlot`s (widget, cella, span, dimensione minima in dp).
- **Selezione**: vince la prima variante il cui breakpoint corrisponde, altrimenti l'ultima
  (che fa da ripiego, per esempio portrait).
- **Calcolo**: tracce uniformi che riempiono esattamente l'area utile, perché il resto della
  divisione viene distribuito un pixel alla volta. Un widget più piccolo della sua dimensione
  minima viene **nascosto** senza spostare gli altri. Se padding e gap non lasciano pixel, tutto
  si nasconde.
- **Unità**: dp in ingresso, pixel fisici in uscita (`scale_milli`): HiDPI e display MCU usano
  la stessa regola.
- **Validazione** (`LayoutDoc::validate`): versione, ≤ 8 varianti, ≤ 48 widget per variante,
  griglia ≤ 24×24, span dentro la griglia, nessuna sovrapposizione, dimensioni ≤ 4096 dp,
  liste ≤ 32 righe, etichette ≤ 64 byte.
- **Proprietà garantite e testate** (proptest su layout validi casuali × viewport fino a 8K e
  scale 0,5–4×, più una scansione di 384 combinazioni di risoluzione, rapporto e scala, più fuzzing
  notturno): i rettangoli visibili stanno nel viewport, non si sovrappongono, non sono vuoti e il
  risultato è deterministico.
- Il proptest ha trovato un caso reale: con gap più grandi del viewport, un widget su più
  colonne usciva dallo schermo. È stato corretto con la regola "traccia vuota ⇒ tutto nascosto".
- **Temi** (`quasar-core::theme`): palette di 10 colori semantici, tipografia (base in dp più
  percentuali), raggio e spaziatura. I colori sono `"#rrggbb"` nei formati leggibili (RON, JSON)
  e `u32` in postcard. Tre temi predefiniti (scuro, chiaro, alto contrasto) verificati da un test
  sui rapporti di contrasto **WCAG 2.1**: AA (4,5:1 per il testo, 3:1 per la grafica) e AAA (7:1)
  per il testo nel tema ad alto contrasto.
- **Serializzazione**: RON lato utente (campi ovvi omettibili: span 1, dimensioni minime 0,
  breakpoint aperti), postcard sul filo. I file di esempio in `docs/examples/` sono generati dai
  predefiniti e verificati da un test.

Le opzioni 2 e 3 sono scartate. Un motore a vincoli è più espressivo ma molto più difficile da
validare, testare per proprietà e far girare con lo stesso risultato su MCU. Le coordinate
assolute non si adattano a risoluzioni non previste.

## Conseguenze

- Il riflusso "importante" (cambio di disposizione) si ottiene con più varianti, quello fine con
  la dimensione minima dei widget. È semplice da capire per l'utente e da rendere nell'anteprima del designer.
- Aggiungere un tipo di widget richiede una nuova variante di `WidgetKind` (in coda) e il
  componente Slint corrispondente.
- I campi dei modelli sono posizionali in postcard: ogni modifica dello schema prima di v1
  stabile si fa aumentando `version`.
