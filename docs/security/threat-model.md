# Threat model: Quasar

- **Versione**: v0.4 (Milestone 4), 2026-12-01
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

### 3.1 Discovery mDNS

| STRIDE | Minaccia | Mitigazione | Stato |
|---|---|---|---|
| S | Un attaccante annuncia un agent falso con lo stesso nome | Discovery ≠ fiducia: l'annuncio porta solo indirizzo e id breve; i client verificano la chiave pinnata nell'handshake (`AgentKeyMismatch`) o fanno il pairing | I, T (`pinned_key_mismatch_is_detected`) |
| T | TXT manipolati (versione, id, indirizzi) | TXT validati (id = 16 hex, versione numerica), solo indirizzi privati, mai usati per decisioni di sicurezza | I, T (`key_ids_and_hostnames`) |
| I | Gli annunci rivelano hostname e presenza del servizio | Annuncio minimo (nome host, versione, id pubblico della chiave); `--no-mdns` per disattivarlo | I |
| D | Flood di annunci, record giganti | Al massimo 64 agent e 8 indirizzi ciascuno per ricerca, ricerca a tempo (≤ 30 s) | I |

### 3.2 Pairing

| STRIDE | Minaccia | Mitigazione | Stato |
|---|---|---|---|
| S | MITM durante il pairing | SPAKE2 con identità = chiavi statiche e conferma HMAC legata all'hash dell'handshake Noise: un relay tra due sessioni fallisce anche con il codice giusto | I, T (`different_handshake_hash_fails`) |
| S | Brute force del codice | 6 cifre, monouso, ≤ 10 min (default 2), max 5 tentativi falliti poi la finestra si chiude; solo tentativi online, uno per sessione | I, T (`wrong_code_fails_and_window_closes_after_five_attempts`, `pairing_code_is_single_use`) |
| S | Pairing da remoto senza nessuno davanti al PC | La finestra si apre solo localmente (`quasar-agent pair` scrive `pairing.ron` 0600) | I, T (`pairing_without_window_is_refused`) |
| T | Manomissione di `pairing.ron` (scadenza lontana) | Scadenze oltre 10 minuti rifiutate e file eliminato | I, T (`pairing_window_lifecycle`) |
| E | Il dispositivo appena associato diventa admin | Ruolo deciso da chi apre la finestra (default `viewer`) | I |
| R | Pairing non tracciato | Log `device paired` con fingerprint, nome e ruolo; audit log strutturato in M4 | parziale |

### 3.3 Canale di trasporto agent ↔ client

| STRIDE | Minaccia | Mitigazione | Stato |
|---|---|---|---|
| S | Client non associato si connette | Noise XX (mutua autenticazione con chiavi statiche); la chiave decide prima di qualsiasi parsing applicativo; i non associati possono solo fare il pairing | I, T (`unpaired_device_is_rejected`) |
| S | Agent impersonato | Il client pinna la chiave dell'agent ricevuta con il pairing | I, T (`pinned_key_mismatch_is_detected`) |
| T | Modifica dei messaggi in transito | AEAD ChaCha20-Poly1305 | I, T (`tampered_message_kills_the_session`) |
| T | Replay, riordino, cancellazione | Nonce implicito strettamente crescente per direzione: ogni anomalia chiude la sessione | I, T (`replayed_message_kills_the_session`) |
| T | Downgrade di protocollo o di cifratura | Una sola suite Noise per versione; versione di frame rifiutata se non supportata | I, T |
| I | Sniffing | Tutto cifrato dopo l'handshake; identità statiche cifrate nell'handshake XX; nessun dato in chiaro | I, T (`plaintext_and_silent_clients_are_dropped`, `plaintext_client_is_rejected`) |
| I | Agent raggiungibile da Internet (IP pubblico) | Connessioni accettate solo da indirizzi privati (RFC 1918, link-local, loopback, ULA) | I, T (`lan_policy`) |
| D | Frame enormi, slowloris, flood | Limite del prefisso di lunghezza prima dell'allocazione (16 400 B cifrati, 1024 B nell'handshake); timeout di handshake 5 s e idle 120 s; max 32 sessioni; max 8 violazioni | I, T |
| D | Input malformato che manda in panic il parser | Decoder senza panic (fuzzing + proptest), niente `unwrap` nei percorsi di rete | I, T |
| E | Dispositivo revocato che resta connesso | Peer store riletto al cambio del file; le sessioni del revocato vengono chiuse al tick successivo | I, T (`revocation_closes_the_running_session`) |
| E | Escalation di ruolo | Regola `authorize(role, action)` centralizzata e testata; il ruolo viene riletto durante la sessione | I, T (`authorisation_matrix`); azioni Docker in M4 |

### 3.4 Agent e Docker (ADR-0012)

| STRIDE | Minaccia | Mitigazione | Stato |
|---|---|---|---|
| E | Un client usa l'agent come proxy verso il socket Docker | Il socket non è mai esposto; trait `ContainerEngine` con 7 operazioni fisse; niente `exec`, create, pull, build, bind mount; container solo per ID completo (nessuna stringa del client nel path dell'API Docker) | I, T (`allowlist_against_real_docker`, `container_id_parsing`) |
| E | Un viewer o un operator esegue azioni oltre il proprio ruolo | `authorize(role, op.action())` lato agent per ogni richiesta; viewer: sola lettura; operator: start/stop/restart/pause; admin: kill/remove | I, T (`viewer_sees_list_with_stats_but_cannot_act`, `operator_controls_but_cannot_destroy`) |
| T | Azione distruttiva senza che l'utente l'abbia voluta (bug UI, client malevolo) | Conferma imposta dal protocollo: token monouso da 30 s legato a sessione, container e operazione | I, T (`destructive_actions_need_a_one_time_confirmation`) |
| T | Replay di un comando (anche dentro la stessa sessione) | Nonce Noise + `request_id` strettamente crescenti | I, T (`replayed_request_ids_and_unknown_containers_are_refused`) |
| T | Distruzione di dati | `remove` senza `force` (solo container fermi) e senza `v` (volumi conservati) | I, T |
| I | Leak di segreti dai log dei container | Log solo per operator+, apertura registrata nell'audit log | I, T (`logs_need_operator_and_stream_lines`) |
| R | Azioni senza traccia | `audit.log` JSON lines 0600 con dispositivo, ruolo, azione, target, esito (anche negate/fallite); pairing registrato | I, T (`every_action_is_audited`, `appends_json_lines_and_rotates`) |
| D | Richieste costose (log, stats) che saturano l'agent | Un solo follow di log per sessione, blocchi limitati, scarto con conteggio se il client è lento; stats solo per i container in esecuzione (≤ 48) | I |
| D | Docker assente o bloccato | L'agent continua; `available: false`; timeout di 30 s sulle azioni | I, T (`docker_unavailable_is_reported`) |
| E | Compromissione dell'agent = root | Agent con utente dedicato e hardening del servizio (M8); accesso al socket tramite gruppo `docker` | P (M8) |

### 3.5 App desktop e Android (M2, M5)

| STRIDE | Minaccia | Mitigazione | Stato |
|---|---|---|---|
| I | Furto della chiave privata dal disco | App desktop: keyring di sistema (Secret Service/Keychain/Credential Manager), ripiego su file 0600 con avviso; agent: `identity.key` 0600 nella cartella di stato (utente dedicato in M8); Android Keystore in M5 | I (desktop/agent), P (M5) |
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

1. **Noise vs mTLS**: deciso con ADR-0011 (Noise XX).
2. **Secure Boot vs GPLv3**: va definita la procedura che rispetta le "Installation Information" (ADR-0002).
3. **Log dei container**: possono contenere segreti; mitigato riservandoli agli operator e
   registrandone l'apertura. Un filtro di redaction resta un'idea per il futuro.
4. **Revoca**: `quasar-agent peers revoke` (o un admin, in futuro dalla UI); il dispositivo revocato
   viene disconnesso. Un dispositivo rubato *prima* della revoca conserva le metriche già viste.
5. **Dipendenza con advisory ignorato**: spake2 0.4 → curve25519-dalek 4.1.3 (RUSTSEC-2026-0620,
   solo backend AVX-512 su nightly). Accettato con motivazione (ADR-0011), da rivedere entro giugno 2027.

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
| Client non associato rifiutato | agent `unpaired_device_is_rejected` | I |
| Pairing: codice errato, finestra chiusa, monouso, limite di tentativi | agent `pairing_*`, `wrong_code_fails_and_window_closes_after_five_attempts`; security `pairing::tests` | I |
| MITM sul pairing (hash di handshake diversi) | security `different_handshake_hash_fails` | I |
| Replay e manomissione via proxy MITM | agent `replayed_message_kills_the_session`, `tampered_message_kills_the_session` | I |
| Agent impersonato (chiave pinnata diversa) | agent `pinned_key_mismatch_is_detected` | I |
| Revoca durante la sessione | agent `revocation_closes_the_running_session` | I |
| Escalation di ruolo | core `authorisation_matrix`; agent `viewer_sees_list_with_stats_but_cannot_act`, `operator_controls_but_cannot_destroy` | I |
| Conferma delle azioni distruttive (token monouso, legato, con scadenza) | agent `destructive_actions_need_a_one_time_confirmation` | I |
| Replay applicativo dei comandi | agent `replayed_request_ids_and_unknown_containers_are_refused` | I |
| Audit log completo | agent `every_action_is_audited` | I |
| Allowlist contro Docker reale | agent `allowlist_against_real_docker` (job CI `docker`) | I |

## Storia delle revisioni

| Versione | Data | Modifiche |
|---|---|---|
| v0 | 2026-11-29 | Prima stesura (M0): asset, trust boundary, STRIDE per componente, test negativi del codec |
| v0.1 | 2026-11-30 | M1: trasporto v0 solo loopback (ADR-0008), limiti di sessione e dei contenuti, nuovi test negativi |
| v0.4 | 2026-12-01 | M4: Docker in allowlist, conferme imposte dal protocollo, anti-replay applicativo, audit log |
| v0.3 | 2026-11-30 | M3: Noise XX, pairing SPAKE2, chiavi pinnate, solo LAN, revoca a caldo, mDNS non fidato; test di replay e manomissione via MITM |
| v0.2 | 2026-11-30 | M2: layout/temi da file (validazione, fuzzing), politica "unmaintained" (ADR-0010), `unsafe` confinato al codice generato da Slint |
