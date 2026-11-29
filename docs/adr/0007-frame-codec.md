# ADR-0007: Codec dei frame: postcard canonico con limite di dimensione

- **Stato**: accettata (vale per il protocollo **v0, instabile**)
- **Data**: 2026-11-29

## Contesto e problema

Ogni byte che arriva dalla rete (o da un file di layout importato) è input ostile. Il codec
deve girare identico su host ed ESP32 (`no_std`), essere compatto e difficile da usare male.

## Decisione

- Messaggi in `quasar-core::protocol`, serializzati con **`postcard` 1.x** (stabile; la 2.0 è in RC).
- Ogni frame è un `Envelope { version: u16, payload: Payload }`.
- `decode()` applica, in quest'ordine: limite di **16 KiB** (`MAX_FRAME_LEN`, adatto alla RAM
  interna dell'ESP32; layout e firmware viaggeranno a chunk), parsing, **rifiuto dei byte in coda**,
  controllo di versione, **controllo di canonicità** (ricodifica e confronto byte a byte).
- Il controllo di canonicità è emerso scrivendo il fuzzer: postcard accetta varint sovra-lunghe
  (es. `0x80 0x00` per `0`), quindi lo stesso messaggio avrebbe più rappresentazioni. Con una
  sola rappresentazione per valore, firme, MAC e rilevamento dei replay restano sicuri.
- Le varianti di `Payload` si **aggiungono solo in coda** (postcard codifica l'indice della variante).

## Conseguenze

- Una ricodifica per frame (≤16 KiB): costo trascurabile.
- Il fuzzer `decode_frame` verifica che ogni frame accettato si ricodifichi identico.
- Compatibilità e negoziazione di versione vengono definite prima di marcare il protocollo v1
  (`docs/protocol.md`).
