# Protocollo di rete

- **Versione corrente**: **v0, instabile**: nessuna garanzia di compatibilità finché non
  viene marcata v1 (dopo v1 i breaking change richiedono l'approvazione del proprietario, BRIEF §1).
- Implementazione: `crates/core/src/protocol.rs` · Decisione: [ADR-0007](adr/0007-frame-codec.md)

## Trasporto *(da definire in M1/M3)*

- TCP in LAN; canale cifrato con mutua autenticazione (Noise o mTLS, ADR in M3).
- Ogni messaggio applicativo è un **frame** delimitato dal trasporto (prefisso di lunghezza o
  messaggio Noise/WebSocket) e codificato come descritto sotto.
- Porta e nome del servizio mDNS (`_quasar._tcp`) vengono fissati in M1/M3.

## Frame

```text
Envelope {
  version: u16,      // varint postcard
  payload: Payload,  // indice di variante (varint) + campi
}
```

Regole di decodifica, applicate nell'ordine (`protocol::decode`):

1. lunghezza ≤ `MAX_FRAME_LEN` (**16 384 byte**), altrimenti `TooLarge`;
2. decodifica postcard, altrimenti `Malformed`;
3. nessun byte residuo, altrimenti `TrailingBytes`;
4. `version == PROTOCOL_VERSION`, altrimenti `UnsupportedVersion`;
5. **codifica canonica**: la ricodifica deve essere identica byte per byte, altrimenti `NonCanonical`.

## Messaggi (v0)

| Indice | Variante | Campi | Direzione | Note |
|---|---|---|---|---|
| 0 | `Ping` | `nonce: u64` | entrambe | Liveness |
| 1 | `Pong` | `nonce: u64` | entrambe | Risposta a `Ping` con lo stesso nonce |

In arrivo con M1: `Hello`/`Welcome` (capacità, versione), `Subscribe`/`Unsubscribe`,
`MetricsSnapshot`, richieste/risposte con ID di correlazione.

## Versioning e compatibilità

- Le varianti di `Payload` si **aggiungono solo in coda**; i campi non si riordinano.
- Prima di v1 si definirà la negoziazione (`Hello` con versione min/max supportata) e la politica
  verso i campi sconosciuti. postcard non è auto-descrittivo, quindi l'estensibilità passa per
  varianti nuove, non per campi opzionali in coda.
- Esempio di codifica: `Envelope { version: 0, payload: Ping { nonce: 0 } }` → `00 00 00`.
