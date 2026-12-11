# ADR-0010: Architettura della UI e dell'app desktop

- **Stato**: accettata
- **Data**: 2026-11-30

## Contesto e problema

Serve una UI Slint condivisa da desktop, Android ed ESP32 e guidata da layout e temi come dati
(ADR-0009), più un'app desktop che si colleghi all'agent.

## Decisione

**Crate `quasar-ui`** (`crates/ui`):
- `globals.slint` (globali `Theme` e `Metrics`, struct `WidgetItem`/`ListRow`), `widgets.slint`
  (libreria di widget compilata: card, gauge, barre dei core, sparkline, memoria, rete, liste,
  testo) e `dashboard.slint` (un `for` sui widget posizionati dal motore) sono
  **MCU-compatibili**: solo elementi primitivi, niente std-widgets. Il firmware li compilerà
  invariati (M6).
- `app.slint` (finestra desktop: barra con stato, selettore del tema, About con `AboutSlint` come
  richiesto dalla licenza GPL di Slint) usa gli std-widgets ed è solo per desktop e Android.
- Il glue Rust converte `HostInfo`/`MetricsSnapshot`/`Theme`/`LayoutDoc` nelle proprietà Slint;
  lo storico delle sparkline sono comandi path SVG in una viewbox 100×100 (`fit: fill`).
- Il codice generato da Slint contiene `unsafe`: in questo crate `unsafe_code` è `deny`
  (non `forbid`) e solo il modulo generato ha `allow`. Il codice scritto a mano resta senza `unsafe`.
- Feature di Slint: quelle predefinite **senza `system-tray`**, che non serve e porterebbe
  dipendenze in più.

**Crate `quasar-net`**: trasporto e client estratti dall'agent, così le app non dipendono da sysinfo.

**App desktop `quasar`** (`crates/app-desktop`):
- il thread UI esegue l'event loop di Slint; un thread separato con runtime tokio
  current-thread mantiene la sessione con l'agent (riconnessione con backoff 1→10 s) e consegna
  gli eventi con `invoke_from_event_loop`;
- configurazione in RON nella cartella di sistema (`directories`): `prefs.ron`, `themes/*.ron`,
  `layouts/*.ron`. File ≤ 256 KiB, validati; quelli non validi vengono segnalati nei log e
  ignorati. Le preferenze si salvano in modo atomico (file temporaneo e rename);
- orologio con `jiff` (`chrono` risulta non più mantenuto, RUSTSEC-2026-0543).

**Politica sulle dipendenze "unmaintained"**: in `deny.toml` `unmaintained = "workspace"`. Gli
avvisi di crate abbandonati fanno fallire la build solo per le dipendenze dirette; quelli
indiretti (per esempio Slint → accesskit → zbus) si seguono a monte. Le vulnerabilità fanno
sempre fallire la build, a qualsiasi profondità. `cargo audit` usa `--deny unsound --deny yanked`.
`osv-scanner` non distingue gli avvisi "unmaintained" dalle vulnerabilità: gli avvisi indiretti
sono elencati **uno per uno** in `osv-scanner.toml`, ciascuno con motivazione e scadenza
(decisione del proprietario, 2026-12-01). Il job resta bloccante per qualsiasi rilievo nuovo.

**Test della UI**: rendering headless con il renderer software di Slint (`MinimalSoftwareWindow`)
per 9 profili × 3 temi, con controlli strutturali (frame non vuoto, varietà di colori) e salvataggio
in PNG (`target/tmp/screenshots/`). Nessun confronto pixel per pixel con immagini di riferimento:
la rasterizzazione dei font cambia tra sistemi operativi. `cargo xtask screenshots` aggiorna `docs/img/`.

## Conseguenze

- Una sola libreria di widget per tutti i target; Android (M5) riusa `app.slint`.
- Dal 2026-12-11 (M6) le feature desktop di Slint (backend, renderer, `std`, accessibilità)
  stanno dietro la feature `desktop` di `quasar-ui`, attiva di default. Il firmware usa il crate
  senza di essa: compila solo `panel.slint` (dashboard più barra di stato e codice di pairing),
  con il set di feature MCU e i font incorporati, insieme allo stesso codice di collegamento in Rust.
  `app.slint` riesporta `PanelWindow`, così lo coprono anche i test snapshot sull'host.
- Il codice di collegamento aggiorna i modelli delle liste sul posto, riga per riga
  (`sync_model`): sostituirli faceva ridisegnare widget interi anche senza cambiamenti.
- Su Linux la build richiede `libfontconfig1-dev` (fontique).
- L'app desktop in M2 mostra un solo agent (quello configurato, loopback); la vista multi-host
  arriva con la rete sicura (M3).
