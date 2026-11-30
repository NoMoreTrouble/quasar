# Protocollo di rete

- **Versione corrente**: **v0, instabile**: nessuna garanzia di compatibilità finché non
  viene marcata v1 (dopo v1 i breaking change richiedono l'approvazione del proprietario, BRIEF §1).
- Implementazione: `crates/core/src/protocol.rs`, `crates/core/src/metrics.rs`
- Decisioni: [ADR-0007](adr/0007-frame-codec.md) (codec), [ADR-0008](adr/0008-transport-framing-and-loopback.md) (trasporto)

## 1. Trasporto

- TCP. Ogni frame è preceduto dalla sua lunghezza come `u16` big-endian:

  ```text
  +--------+--------+=========================+
  | len hi | len lo |  Envelope (postcard)    |   1 ≤ len ≤ 16 384
  +--------+--------+=========================+
  ```

- Un prefisso `0` o maggiore di 16 384 chiude la sessione **prima** che il corpo venga letto.
- **Fino a M3 l'agent ascolta solo su loopback** (default `127.0.0.1:7878`, porta provvisoria).
  In M3 lo stesso framing trasporterà i messaggi del canale cifrato.

## 2. Frame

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
4. `version == PROTOCOL_VERSION` (0), altrimenti `UnsupportedVersion`;
5. **codifica canonica**: la ricodifica deve essere identica byte per byte, altrimenti `NonCanonical`;
6. **validazione semantica** del contenuto (limiti e range, §4), altrimenti `Invalid`.

## 3. Messaggi (v0)

| Indice | Variante | Contenuto | Direzione |
|---|---|---|---|
| 0 | `Ping` | `nonce: u64` | entrambe |
| 1 | `Pong` | `nonce: u64` | entrambe |
| 2 | `Hello` | `client_name: String` (≤ 64 B) | client → agent |
| 3 | `Welcome` | `host: HostInfo` | agent → client |
| 4 | `Subscribe` | `interval_ms: u32` | client → agent |
| 5 | `Unsubscribe` | — | client → agent |
| 6 | `Metrics` | `MetricsSnapshot` | agent → client |
| 7 | `Error` | `ErrorCode` | entrambe |

`ErrorCode`: `HelloRequired` (0), `UnexpectedMessage` (1), `InvalidFrame` (2),
`TooManyConnections` (3), `Timeout` (4).

### Flusso di sessione

```mermaid
sequenceDiagram
  participant C as Client
  participant A as Agent
  C->>A: Hello { client_name }
  A-->>C: Welcome { host }
  C->>A: Subscribe { interval_ms }
  A-->>C: Metrics (subito, se esiste già un campione)
  loop ogni intervallo effettivo
    A-->>C: Metrics
  end
  C->>A: Ping { nonce }
  A-->>C: Pong { nonce }
  C->>A: Unsubscribe
```

Regole dell'agent:

| Situazione | Reazione |
|---|---|
| Primo frame diverso da `Hello` | `Error(HelloRequired)` e chiusura |
| Nessun `Hello` entro 5 s | `Error(Timeout)` e chiusura |
| Frame non valido (qualsiasi regola del §2 o del prefisso) | `Error(InvalidFrame)` e chiusura |
| Messaggio valido ma fuori posto (`Hello` ripetuto, `Welcome`, `Metrics`) | `Error(UnexpectedMessage)`; dopo 8 volte, chiusura |
| Sessione non sottoscritta e silenziosa per 120 s | `Error(Timeout)` e chiusura |
| Limite di connessioni raggiunto | `Error(TooManyConnections)` e chiusura |
| `Error` ricevuto dal client | chiusura |

**Intervallo effettivo** = `max(clamp(interval_ms, 250, 60 000), intervallo di campionamento)`.
L'agent campiona a intervalli fissi (default 1 s) e invia l'ultimo campione appena l'intervallo
del client è trascorso.

## 4. Modelli e limiti

Valori in virgola fissa: percentuali in **permille** (0–1000), temperature in **decimi di °C**
(`i16`), load average ×100, byte e byte/s come `u64`. Le velocità (rete, disco) e l'uso CPU sono
differenze tra due campioni consecutivi.

| Campo | Limite |
|---|---|
| core CPU (`per_core_permille`, `per_core_mhz`) | 256 |
| dischi | 16 (i più grandi) |
| interfacce di rete | 16 (le più trafficate) |
| sensori di temperatura | 32 (i più caldi) |
| GPU | 8 |
| processi | 32 (i più attivi per CPU; default dell'agent 15) |
| ogni etichetta (nomi, mount point, `Hello.client_name`, campi di `HostInfo`) | 64 byte UTF-8 |
| permille | ≤ 1000 |
| coerenza | `used ≤ total` per RAM, swap, dischi e memoria GPU |

Uno snapshot con tutti i campi al limite occupa meno di 16 384 byte (verificato da un test).

Esempio di codifica: `Envelope { version: 0, payload: Ping { nonce: 0 } }` → `00 00 00`;
sul flusso → `00 03 00 00 00`.

## 5. Versioning e compatibilità

- Le varianti di `Payload` si **aggiungono solo in coda**; i campi non si riordinano.
- postcard non è auto-descrittivo: aggiungere un campo a una struct è un breaking change. Finché
  siamo in v0 lo accettiamo; prima di v1 si introdurrà la negoziazione (`Hello` con versione
  min/max supportata) e si deciderà se rendere estensibili `MetricsSnapshot` e `HostInfo`.
