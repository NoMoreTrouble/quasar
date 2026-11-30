# Threat model: Quasar

- **Versione**: v0.2 (Milestone 2), 2026-11-30
- **Metodo**: STRIDE per elemento e per flusso, sul diagramma dei trust boundary
- **Revisione**: a ogni milestone (BRIEF §5); la storia delle revisioni è in fondo

## 1. Ambito e ipotesi

- Il sistema opera **solo in LAN**: nessun cloud, relay o port forwarding (BRIEF §2).
- La LAN è **ostile** (zero trust): chiunque sulla rete può osservare, iniettare, riprodurre e
  modificare il traffico, annunciare servizi mDNS falsi e tentare connessioni dirette.
- I nodi sono: **agent** (daemon su ogni PC, accede al socket Docker), **app desktop**,
  **app Android**, **pannello ESP32**.
- Fuori ambito per la v1: un attaccante con privilegi di root/admin sul PC dell'agent (ha già il
  controllo del Docker host); la compromissione della supply chain di Espressif o del sistema operativo.

### Asset

| ID | Asset | Perché conta |
|---|---|---|
| A1 | Controllo del Docker host (socket Docker) | Equivale a root sul PC |
| A2 | Chiavi private dei dispositivi (Ed25519) | Impersonificazione di un nodo fidato |
| A3 | Elenco dei dispositivi associati e dei ruoli | Escalation di privilegi |
| A4 | Metriche, processi, nomi e log dei container | Riservatezza (possono contenere segreti nei log) |
| A5 | Firmware e chiavi di firma OTA | Persistenza di un attaccante sul pannello |
| A6 | Layout e temi | Input non fidato → DoS o exploit del parser |
| A7 | Audit log | Ricostruzione degli incidenti, non ripudio |

## 2. Diagramma dei trust boundary

```mermaid
flowchart LR
  subgraph PC["Trust boundary: PC host (utente quasar, privilegi minimi)"]
    AG["Agent<br/>(quasar-agent)"]
    KS[("Keyring di sistema<br/>chiavi + peer associati")]
    AL[("Audit log")]
    subgraph DK["Trust boundary: Docker (root-equivalente)"]
      DS["Socket Docker"]
    end
    AG -- "API allowlist<br/>(bollard)" --> DS
    AG --- KS
    AG --> AL
  end

  subgraph LAN["Trust boundary: LAN ostile"]
    MD(("mDNS<br/>_quasar._tcp"))
    ATT["Attaccante in LAN"]
  end

  subgraph DESK["Trust boundary: PC client"]
    APP["App desktop<br/>(dashboard + designer)"]
  end
  subgraph AND["Trust boundary: Android"]
    APK["App Android<br/>(Android Keystore)"]
  end
  subgraph MCU["Trust boundary: pannello ESP32-S3"]
    FW["Firmware<br/>(Secure Boot v2, Flash Enc.)"]
    NVS[("NVS cifrata")]
    FW --- NVS
  end

  AG -. "annunci" .-> MD
  APP -. "browse" .-> MD
  APK -. "browse" .-> MD
  FW -. "browse" .-> MD
  APP == "canale cifrato + mutua autenticazione<br/>(dopo il pairing)" ==> AG
  APK == "canale cifrato + mutua autenticazione" ==> AG
  FW == "canale cifrato + mutua autenticazione<br/>metriche, layout, OTA" ==> AG
  ATT -. "sniff / inject / replay / spoof" .-> MD
  ATT -. "connessioni dirette" .-> AG
  USR(("Utente fisico")) -- "UART/JTAG, touch" --> FW
```

## 3. Analisi STRIDE

Stato: **P** = pianificato (milestone), **I** = implementato, **T** = coperto da test automatici.

### 3.1 Discovery mDNS (M3)

| STRIDE | Minaccia | Mitigazione | Stato |
|---|---|---|---|
| S | Un attaccante annuncia un agent falso con lo stesso nome | Discovery ≠ fiducia: un annuncio porta solo un indirizzo; l'identità si verifica con la chiave associata durante il pairing (fingerprint/SPAKE2) e a ogni connessione | P (M3) |
| T | TXT record manipolati (versione, porta) | TXT trattati come suggerimenti non fidati, validati e limitati in dimensione; mai usati per decisioni di sicurezza | P (M3) |
| I | Gli annunci rivelano hostname e presenza del servizio | Annunci minimi: nessuna versione esatta, nessun dato utente; opzione per disattivare l'annuncio | P (M3) |
| D | Flood di annunci, record giganti | Limiti sul numero di peer in cache, TTL, dimensione dei record | P (M3) |

### 3.2 Pairing (M3)

| STRIDE | Minaccia | Mitigazione | Stato |
|---|---|---|---|
| S | MITM durante il pairing | PAKE (SPAKE2) con codice mostrato a schermo, oppure confronto delle fingerprint (`quasar-security::Fingerprint`, 128 bit mostrati) | P (M3); fingerprint I |
| S | Brute force del codice di pairing online | Codice monouso con scadenza (≤ 2 min), limite di tentativi e backoff, pairing attivabile solo per una finestra esplicita sull'agent | P (M3) |
| E | Il dispositivo appena associato ottiene subito il ruolo admin | Ruolo di default `viewer`; la promozione richiede un'azione esplicita di un admin | P (M3) |
| R | Pairing non tracciato | Evento di pairing nell'audit log (fingerprint, ruolo, ora) | P (M3/M4) |

### 3.3 Canale di trasporto agent ↔ client (M1–M3)

| STRIDE | Minaccia | Mitigazione | Stato |
|---|---|---|---|
| S | Client non associato si connette | Mutua autenticazione con chiavi statiche associate (Noise XX/IK o mTLS: ADR in M3); rifiuto prima di qualsiasi parsing applicativo. **Fino a M3**: l'agent ascolta solo su loopback (ADR-0008), quindi la LAN non raggiunge il servizio | I (loopback, T); P (M3) |
| T | Modifica dei messaggi in transito | AEAD (ChaCha20-Poly1305 o AES-GCM) sul canale | P (M3); spike Noise su ESP32 ok (M0) |
| T | Replay di comandi | Nonce/contatori del trasporto (Noise/TLS) + ID di richiesta monotoni lato applicativo per i comandi distruttivi | P (M3/M4) |
| T | Downgrade di protocollo o di cifratura | Una sola suite crittografica fissa per versione di protocollo; nessuna negoziazione verso il basso; versione rifiutata se non supportata (`CodecError::UnsupportedVersion`) | I (versione), P (suite) |
| I | Sniffing delle metriche e dei log | Cifratura obbligatoria; nessuna modalità in chiaro sulla rete, nemmeno in debug. Il trasporto v0 in chiaro è confinato al loopback (`ensure_loopback`) | I (loopback); P (M3) |
| D | Frame enormi, decompression bomb, slowloris | `MAX_FRAME_LEN` = 16 KiB applicato al prefisso di lunghezza prima di allocare; timeout di handshake (5 s) e idle (120 s); limite di connessioni totali (32); massimo 8 violazioni per sessione; nessuna compressione nella v1. Limite per IP: in M3 | I, T |
| D | Snapshot che esauriscono la memoria del client (in particolare l'ESP32) | Limiti per collezione e per etichetta in `metrics::limits`, validati in decodifica; snapshot massimo < 16 KiB | I, T |
| D | Input malformato che manda in panic il parser | Decoder senza panic (fuzzing notturno + proptest), niente `unwrap` nei percorsi di rete (lint) | I, T |
| T | Ambiguità di codifica (stesso messaggio, byte diversi) | Codifica canonica obbligatoria (`CodecError::NonCanonical`) | I, T |

### 3.4 Agent e Docker (M1, M4)

| STRIDE | Minaccia | Mitigazione | Stato |
|---|---|---|---|
| E | Un client usa l'agent come proxy verso il socket Docker | Il socket non è mai esposto; API in allowlist (list/inspect/start/stop/restart/logs/stats); niente `exec`, niente creazione di container, niente bind mount nella v1 | P (M4) |
| E | Un viewer esegue azioni distruttive | RBAC per dispositivo: viewer (lettura), operator (start/stop/restart), admin (azioni distruttive e gestione dei dispositivi) + conferma esplicita in UI | P (M3/M4) |
| E | Compromissione dell'agent = root | Agent con utente dedicato e servizio con hardening (systemd `NoNewPrivileges`, `ProtectSystem=strict`, `CapabilityBoundingSet=` vuoto, accesso al socket tramite gruppo dedicato); launchd/Windows Service equivalenti | P (M8) |
| I | Leak di segreti dai log dei container | I log viaggiano solo su canale cifrato verso ruoli ≥ operator; avviso nella UI | P (M4) |
| R | Azioni senza traccia | Audit log append-only per ogni azione (chi, cosa, quando, esito) | P (M4) |
| D | Richieste costose (log follow, stats) che saturano l'agent | Limiti di stream concorrenti per client, backpressure | P (M4) |

### 3.5 App desktop e Android (M2, M5)

| STRIDE | Minaccia | Mitigazione | Stato |
|---|---|---|---|
| I | Furto della chiave privata dal disco | Keyring di sistema (Secret Service/Keychain/Credential Manager); Android Keystore | P (M3/M5) |
| T | Layout/tema importato malevolo | File ≤ 256 KiB; schema validato con limiti (varianti, widget, griglia, span, sovrapposizioni, stringhe); file non validi ignorati; motore di layout senza panic e con risultati sempre dentro i limiti (proptest + fuzzing `layout`) | I, T |
| D | Layout che rende la UI inutilizzabile | Il layout non valido non viene caricato (fallback al predefinito); il motore nasconde i widget invece di sovrapporli o farli uscire dallo schermo | I, T |
| I | Accessibilità: testo illeggibile, informazione solo nel colore | Temi predefiniti verificati WCAG 2.1 AA (AAA per alto contrasto); percentuali sempre anche come testo | I, T |
| S | App Android ripacchettizzata | APK firmato, verifica della firma documentata; MASVS-RESILIENCE valutato in M5 | P (M5) |

### 3.6 Pannello ESP32 (M6–M7)

| STRIDE | Minaccia | Mitigazione | Stato |
|---|---|---|---|
| T | Firmware malevolo flashato via UART | Secure Boot v2 (firma RSA-3072/ECDSA verificata dalla ROM) | P (M6/M8) |
| I | Estrazione delle chiavi dalla flash | Flash Encryption (modalità release) + NVS cifrata; chiavi mai in chiaro in flash | P (M6/M8) |
| E | Debug via JTAG | JTAG disabilitato via eFuse nelle build release | P (M8) |
| T | OTA malevola o rollback a una versione vulnerabile | OTA firmata (verifica della firma dell'immagine applicativa), rollback automatico se il boot fallisce, anti-rollback (eFuse secure version) | P (M7) |
| D | Layout che esaurisce la RAM | Limiti dello schema più severi per il profilo MCU, validati sull'agent **e** sul firmware | P (M6) |
| S | Il pannello si collega a un agent falso | Il pannello conserva la chiave pubblica dell'agent associato; rifiuta le altre | P (M6) |
| — | Requisito GPLv3 "Installation Information" vs Secure Boot | Vedi ADR-0002, follow-up | P (M6/M8) |

### 3.7 Supply chain e build

| STRIDE | Minaccia | Mitigazione | Stato |
|---|---|---|---|
| T | Dipendenza compromessa o vulnerabile | `cargo-deny` (advisories, fonti, ban), `cargo-audit`, `osv-scanner`, Dependabot, `Cargo.lock` nel repo, `--locked` in CI. Crate abbandonati: bloccanti se diretti (es. `chrono` sostituito con `jiff`), monitorati se indiretti (ADR-0010) | I |
| T | Action GitHub compromessa | Action fissate per SHA, permessi minimi, `persist-credentials: false`, Scorecard | I |
| I | Segreti committati | `gitleaks` in CI, `.gitignore` per chiavi e `.env`, credenziali Wi-Fi solo via env in fase di build | I |
| T | Artefatti di release manomessi | Firma cosign keyless, provenance SLSA, SBOM CycloneDX, checksum | I (workflow), da verificare al primo tag |

## 4. Rischi residui e domande aperte

1. **Noise vs mTLS** (M3): lo spike mostra che Noise XX gira sull'ESP32 con footprint minimo e
   che rustls+ring non linka per Xtensa. La decisione arriverà con un ADR.
2. **Secure Boot vs GPLv3**: va definita la procedura che rispetta le "Installation Information" (ADR-0002).
3. **Log dei container**: possono contenere segreti; si valuta un filtro/redaction opzionale (M4).
4. **Revoca**: serve definire come revocare un dispositivo associato perso o rubato (M3).

## 5. Test di sicurezza automatici

| Test | Dove | Stato |
|---|---|---|
| Frame oversize rifiutato | `quasar-core` `rejects_oversize_frame` | I |
| Frame malformato / vuoto | `rejects_empty_and_garbage` | I |
| Byte in coda | `rejects_trailing_bytes` | I |
| Codifica non canonica (varint sovra-lunghe) | `rejects_overlong_varint` | I |
| Versione non supportata | `rejects_unknown_version` | I |
| Il decoder non va mai in panic | proptest `decode_never_panics` + fuzzer `decode_frame` | I |
| Il `Debug` dell'identità non espone la chiave privata | `quasar-security` `debug_does_not_leak_secret` | I |
| Contenuto oltre i limiti (etichetta > 64 B, troppi processi, permille > 1000, used > total) | `quasar-core` `metrics::tests`, `rejects_invalid_content`; agent `oversize_label_is_rejected` | I |
| Prefisso di lunghezza 0 / > 16 KiB rifiutato prima della lettura | `prefixed_roundtrip_and_prefix_checks`; agent `oversize_length_prefix_is_rejected_before_reading`, `zero_length_frame_is_rejected` | I |
| Frame malformato / non canonico sulla sessione | agent `malformed_frame_closes_session`, `non_canonical_frame_closes_session` | I |
| Frame troncato: nessun blocco né crash, l'agent resta disponibile | agent `truncated_frame_does_not_hang_or_crash` | I |
| Primo messaggio diverso da `Hello` | agent `first_message_must_be_hello` | I |
| Timeout di handshake e di sessione idle | agent `handshake_timeout`, `idle_unsubscribed_session_is_closed` | I |
| Limite di violazioni di protocollo | agent `unexpected_messages_are_answered_then_limited` | I |
| Limite di connessioni | agent `connection_limit` | I |
| Ascolto su indirizzi non loopback rifiutato | agent `refuses_non_loopback_addresses`, `loopback_policy` | I |
| Layout non valido rifiutato (versione, span, sovrapposizioni, limiti) | `layout::tests::validation_rejects_bad_documents` | I |
| Motore di layout: rettangoli nel viewport, nessuna sovrapposizione, deterministico | `layout_props` (proptest), `resolution_sweep`, fuzz `layout` | I |
| File di configurazione troppo grandi o non validi ignorati | app desktop `user_files_are_validated` | I |
| Contrasto WCAG dei temi predefiniti | `theme::tests::builtin_themes_meet_wcag` | I |
| Client non associato rifiutato | — | P (M3) |
| Replay di un comando rifiutato | — | P (M3/M4) |
| Escalation di ruolo (viewer → azione admin) rifiutata | — | P (M3/M4) |

## Storia delle revisioni

| Versione | Data | Modifiche |
|---|---|---|
| v0 | 2026-11-29 | Prima stesura (M0): asset, trust boundary, STRIDE per componente, test negativi del codec |
| v0.1 | 2026-11-30 | M1: trasporto v0 solo loopback (ADR-0008), limiti di sessione e dei contenuti, nuovi test negativi |
| v0.2 | 2026-11-30 | M2: layout/temi da file (validazione, fuzzing), politica "unmaintained" (ADR-0010), `unsafe` confinato al codice generato da Slint |
