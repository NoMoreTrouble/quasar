# Schema di layout

- **Stato**: segnaposto (M0). Lo schema viene progettato e implementato in **M2**, insieme al
  motore di layout in `quasar-core`.

## Requisiti (dal BRIEF §3)

- Il layout è **dati**, non codice: RON/TOML lato utente, `postcard` sul filo; versionato.
- Descrive la griglia, i widget (tipo, posizione, span), i breakpoint per range di aspect ratio e
  larghezza (dp/px) e le regole di riflusso/collasso.
- Lo stesso motore gira su desktop, Android ed ESP32. Su MCU non c'è l'interprete Slint, quindi i
  dati guidano una **libreria di widget compilata** (gauge, sparkline, barra, tabella dei processi,
  lista dei container, testo/valore, orologio…).
- **Validazione rigorosa**: limiti su dimensione del file, numero di widget, profondità, lunghezza
  delle stringhe, con limiti più severi per il profilo MCU, perché il layout arriva anche dalla rete.
- Test parametrici su molte risoluzioni (320×240 … 3840×2160; 16:9, 4:3, 16:10, 21:9) e proptest.
