# Protocollo di rete

- **Versione corrente**: **v0, instabile**: nessuna garanzia di compatibilità finché non
  viene marcata v1 (dopo v1 i breaking change richiedono l'approvazione del proprietario, BRIEF §1).
- Implementazione: `crates/core/src/protocol.rs`, `crates/core/src/metrics.rs`
- Decisioni: [ADR-0007](adr/0007-frame-codec.md) (codec), [ADR-0008](adr/0008-transport-framing-and-loopback.md) (framing), [ADR-0011](adr/0011-secure-channel-and-pairing.md) (canale sicuro e pairing), [ADR-0012](adr/0012-docker-integration.md) (Docker)

## 1. Trasporto

- TCP, porta di default **7878**. Ogni messaggio è preceduto dalla sua lunghezza (`u16` big-endian):

  ```text
  +--------+--------+==========================+
  | len hi | len lo |  messaggio Noise         |   1 ≤ len ≤ 16 400
  +--------+--------+==========================+
  ```

- **Handshake Noise `XX_25519_ChaChaPoly_BLAKE2s`** (tre messaggi, ≤ 1024 B ciascuno),
  unica suite ammessa: niente negoziazione, niente downgrade. Al termine ciascuno conosce la
  **chiave statica X25519** dell'altro (la sua identità) e l'hash dell'handshake.
- Dopo l'handshake ogni messaggio Noise contiene **un frame** (§2) cifrato con ChaCha20-Poly1305
  (tag di 16 B). Il nonce è implicito e strettamente crescente per direzione, quindi un messaggio
  ripetuto, perso, riordinato o alterato fa fallire la decifratura e **chiude la sessione**.
- L'agent accetta connessioni **solo da indirizzi privati** (RFC 1918, link-local, loopback,
  ULA). Il traffico in chiaro di M1 non esiste più.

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
| 3 | `Welcome` | `host: HostInfo`, `role: Role` | agent → client |
| 4 | `Subscribe` | `interval_ms: u32` | client → agent |
| 5 | `Unsubscribe` | — | client → agent |
| 6 | `Metrics` | `MetricsSnapshot` | agent → client |
| 7 | `Error` | `ErrorCode` | entrambe |
| 8 | `PairStart` | `client_name`, `spake2: bytes` (≤ 64 B) | client → agent |
| 9 | `PairReply` | `spake2: bytes`, `confirm: [u8; 32]` | agent → client |
| 10 | `PairFinish` | `confirm: [u8; 32]` | client → agent |
| 11 | `Paired` | `role: Role` | agent → client |
| 12 | `WatchContainers` | `interval_ms: u32` | client → agent |
| 13 | `UnwatchContainers` | — | client → agent |
| 14 | `Containers` | `ContainerList { available, containers[] }` | agent → client |
| 15 | `ContainerAction` | `ActionRequest { request_id, container, op, confirm }` | client → agent |
| 16 | `ConfirmRequired` | `request_id`, `token: [u8; 16]`, `expires_in_s` | agent → client |
| 17 | `ActionResult` | `request_id`, `outcome: ActionOutcome` | agent → client |
| 18 | `FollowLogs` | `container`, `tail: u16` (≤ 500) | client → agent |
| 19 | `StopLogs` | — | client → agent |
| 20 | `Logs` | `container`, `lines[]` (≤ 64 righe da ≤ 200 B) | agent → client |

`Role`: `Viewer` (0), `Operator` (1), `Admin` (2).

`ErrorCode`: `HelloRequired` (0), `UnexpectedMessage` (1), `InvalidFrame` (2),
`TooManyConnections` (3), `Timeout` (4), `NotPaired` (5), `PairingClosed` (6),
`PairingFailed` (7), `Forbidden` (8).

### Dopo l'handshake

```mermaid
sequenceDiagram
  participant C as Client
  participant A as Agent
  Note over C,A: Noise XX completato: A conosce la chiave statica di C
  alt C è associato
    C->>A: Hello { client_name }
    A-->>C: Welcome { host, role }
    C->>A: Subscribe { interval_ms }
    loop ogni intervallo
      A-->>C: Metrics
    end
  else C non è associato e c'è una finestra di pairing aperta
    C->>A: PairStart { client_name, spake2_A }
    A-->>C: PairReply { spake2_B, confirm_A }
    C->>A: PairFinish { confirm_C }
    A-->>C: Paired { role }
    Note over C: C si riconnette (ora associato)
  else C non è associato e invia altro
    A-->>C: Error(NotPaired) e chiusura
  end
```

`confirm_X = HMAC-SHA256(K, "quasar/v0/pair/agent" | "quasar/v0/pair/client" ‖ h)`, con `K`
chiave SPAKE2 (identità A/B = chiavi statiche di client e agent) e `h` hash dell'handshake Noise.

Regole dell'agent:

| Situazione | Reazione |
|---|---|
| Indirizzo del peer non privato | connessione chiusa senza risposta |
| Handshake Noise fallito o non completato in 5 s | connessione chiusa |
| Peer non associato, primo messaggio diverso da `PairStart` | `Error(NotPaired)` e chiusura |
| `PairStart` senza finestra di pairing attiva | `Error(PairingClosed)` e chiusura |
| Codice errato / conferma non valida | `Error(PairingFailed)`; dopo 5 fallimenti la finestra si chiude |
| Pairing riuscito | `Paired`; la finestra si chiude (codice monouso) |
| Peer associato, primo messaggio diverso da `Hello` | `Error(HelloRequired)` e chiusura |
| Frame non valido, decifratura fallita, replay | `Error(InvalidFrame)` (se possibile) e chiusura |
| Messaggio valido ma fuori posto | `Error(UnexpectedMessage)`; dopo 8 volte, chiusura |
| Ruolo insufficiente | `Error(Forbidden)` |
| Dispositivo revocato durante la sessione | `Error(NotPaired)` e chiusura |
| Sessione non sottoscritta e silenziosa per 120 s | `Error(Timeout)` e chiusura |
| Limite di connessioni raggiunto | connessione chiusa |

**Intervallo effettivo** = `max(clamp(interval_ms, 250, 60 000), intervallo di campionamento)`.

## Container (M4)

- **ID**: sempre l'ID completo del container (32 byte, cioè le 64 cifre esadecimali di Docker);
  nomi e prefissi non sono accettati.
- **`ContainerOp`**: `Start`, `Stop`, `Restart`, `Pause`, `Unpause` (ruolo `operator`), `Kill`,
  `Remove` (ruolo `admin`, **distruttive**). `Remove` non forza e conserva i volumi.
- **`ActionOutcome`**: `Ok`, `Forbidden`, `NotFound`, `InvalidConfirmation`, `Replayed`,
  `Failed(messaggio ≤ 160 B)`, `Unavailable`.
- **`request_id`** strettamente crescenti per sessione, altrimenti `Replayed`.
- **Conferma**: per `Kill`/`Remove` senza `confirm` l'agent risponde `ConfirmRequired` con un
  token monouso (30 s, legato a sessione, container e operazione); l'azione va reinviata con
  `confirm: Some(token)`.
- **Log**: ruolo `operator`; un solo follow per sessione; righe in blocchi da ≤ 64 ogni ≤ 200 ms.
  Se il client non tiene il passo le righe vengono scartate e segnalate con
  `[quasar: N lines dropped]`.
- **Elenco**: ≤ 48 container (prima quelli in esecuzione), con CPU (permille della macchina),
  memoria e rete per quelli in esecuzione; `available: false` se Docker non è raggiungibile.

```mermaid
sequenceDiagram
  participant C as Client (admin)
  participant A as Agent
  participant D as Docker
  C->>A: ContainerAction { id: 7, container, Remove, confirm: None }
  A-->>C: ConfirmRequired { 7, token, 30 s }
  Note over C: dialogo di conferma nella UI
  C->>A: ContainerAction { id: 8, container, Remove, confirm: token }
  A->>A: ruolo ≥ admin · token valido · container presente
  A->>D: DELETE /containers/{id} (senza force, senza v)
  D-->>A: 204
  A->>A: audit.log
  A-->>C: ActionResult { 8, Ok }
```

## Discovery

Gli agent si annunciano via mDNS/DNS-SD come `_quasar._tcp.local.`, con TXT `v=<versione>` e
`id=<16 cifre esadecimali della fingerprint>`. I client trattano l'annuncio come un **suggerimento
non fidato**: validano il TXT, tengono solo indirizzi privati e verificano l'identità
nell'handshake (chiave pinnata) o con il pairing. In alternativa, aggiunta manuale `ip:porta`.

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

Esempio di codifica (frame in chiaro, prima della cifratura): `Envelope { version: 0, payload:
Ping { nonce: 0 } }` → `00 00 00`.

## 5. Versioning e compatibilità

- Le varianti di `Payload` si **aggiungono solo in coda**; i campi non si riordinano.
- postcard non è auto-descrittivo: aggiungere un campo a una struct è un breaking change. Finché
  siamo in v0 lo accettiamo; prima di v1 si introdurrà la negoziazione (`Hello` con versione
  min/max supportata) e si deciderà se rendere estensibili `MetricsSnapshot` e `HostInfo`.
