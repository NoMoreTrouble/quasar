# ADR-0011: Canale sicuro (Noise XX), pairing (SPAKE2) e autorizzazione

- **Stato**: accettata
- **Data**: 2026-11-30
- **Issue**: #2, #3, #5, #6, #7

## Contesto e problema

La LAN è ostile (BRIEF §2). Servono: cifratura e mutua autenticazione per agent, desktop,
Android ed ESP32; un pairing esplicito, perché scoprire un dispositivo non deve bastare per
fidarsi; ruoli per dispositivo. Vincoli emersi dallo spike M0: Noise XX gira sull'ESP32 con
footprint minimo, mentre `ring` (e quindi rustls con il provider `ring`) non linka per Xtensa.

## Opzioni considerate

**Canale**
1. **Noise `XX_25519_ChaChaPoly_BLAKE2s`** (`snow`, primitive pure Rust).
2. mTLS con certificati autofirmati (rustls su host, mbedTLS su ESP32).

**Pairing**
- A. **PAKE (SPAKE2) con codice monouso**, legato all'handshake Noise.
- B. Confronto visivo delle fingerprint (128 bit) su entrambi gli schermi.
- C. Noise `XXpsk3` con il codice come PSK.

## Decisione

### Canale: Noise XX (opzione 1)
- Una sola suite fissa per versione di protocollo, senza negoziazione: niente downgrade.
- Ogni dispositivo ha una **chiave statica X25519**: è la sua identità (sostituisce l'Ed25519 di
  M0, che il BRIEF indicava solo come esempio). Fingerprint = SHA-256 con separazione di dominio
  della chiave pubblica; se ne mostrano 128 bit.
- XX trasmette le chiavi statiche cifrate (identità non esposte a osservatori passivi) e dà a
  entrambi la chiave statica del peer, con cui l'agent decide **prima di qualsiasi parsing
  applicativo** se il peer è associato.
- Framing invariato (ADR-0008): `[u16 len][messaggio Noise]`. Un frame applicativo (≤ 16 KiB)
  più il tag AEAD sta in un messaggio Noise (≤ 65 535 B). Il nonce implicito di Noise rende
  impossibili replay e riordino all'interno della sessione.
- mTLS è scartato: due stack diversi (rustls e mbedTLS), una PKI da gestire anche se
  autofirmata, superficie di parsing X.509, footprint maggiore sull'ESP32. Il suo unico vantaggio
  (strumenti standard come Wireshark e Burp) non vale per un protocollo proprietario.

### Pairing: SPAKE2 legato all'handshake (opzione A)
Dentro una sessione Noise XX con un peer non associato:

```text
C → A  PairStart  { client_name, spake2_msg }
A → C  PairReply  { spake2_msg, confirm_A = HMAC(K, "quasar/v0/pair/agent"  ‖ h) }
C → A  PairFinish { confirm_C = HMAC(K, "quasar/v0/pair/client" ‖ h) }
A → C  Paired     { role }
```

`K` è la chiave SPAKE2, con identità A/B = chiavi statiche di client e agent. `h` è l'hash
dell'handshake Noise. Un MITM che termina due sessioni Noise distinte ottiene `h` diversi e deve
indovinare il codice **online**, con un solo tentativo per sessione.

- Codice: 6 cifre (≈ 20 bit), monouso, valido ≤ 2 minuti, al massimo **5 tentativi falliti** poi
  la finestra si chiude. La probabilità che un attaccante indovini è ≤ 5 × 10⁻⁶ per finestra.
- La finestra si apre **solo localmente**: `quasar-agent pair [--role R]` scrive
  `pairing.ron` nella cartella di stato dell'agent (permessi 0600). L'autorità locale è il
  filesystem, quindi non serve un canale di controllo in più. Il ruolo del nuovo dispositivo lo
  decide chi apre la finestra; il default è `viewer`.
- L'opzione B (fingerprint) resta come verifica manuale (`quasar-agent peers` e la UI mostrano le
  fingerprint), ma non come meccanismo principale: è scomoda e soggetta a errore umano.
- L'opzione C è scartata: con un PSK a bassa entropia un MITM attivo può fare brute force offline.

### Autorizzazione
- Ruoli: `viewer` (metriche), `operator` (azioni Docker non distruttive, M4), `admin`
  (azioni distruttive, gestione dei dispositivi). Promozione e revoca solo da un admin o
  localmente con `quasar-agent peers`.
- I dispositivi associati stanno in `peers.ron` (chiave pubblica, nome, ruolo, data), 0600.
- La revoca ha effetto alla connessione successiva: le sessioni attive del dispositivo revocato
  vengono chiuse.

### Esposizione in rete
- Con il canale cifrato l'agent può ascoltare sulla LAN (default `0.0.0.0:7878`), ma
  **accetta connessioni solo da indirizzi privati** (RFC 1918, link-local, loopback, ULA
  `fc00::/7`): un PC con IP pubblico non diventa raggiungibile da Internet per errore (BRIEF §2).
- Nessun dato applicativo viaggia in chiaro: la sessione non cifrata di M1 viene eliminata.

### Conservazione delle chiavi
- **Agent** (daemon, spesso senza sessione utente): chiave in `identity.key` nella cartella di
  stato (permessi 0600, utente dedicato in M8), come le chiavi host di SSH.
- **App desktop**: keyring di sistema (Secret Service / Keychain / Credential Manager); se non è
  disponibile, ripiego su file 0600 con avviso nei log. Gli agent associati sono **pinnati**
  (chiave pubblica) nelle preferenze.
- Android Keystore (M5), NVS cifrata (M6).

### Dipendenze
- `snow` 0.10.1 senza feature `std`/`ring` (solo primitive pure Rust, come sull'ESP32).
- `spake2` 0.4 dipende da `curve25519-dalek` 4.1.3, segnalato da **RUSTSEC-2026-0620**. Il bug
  riguarda solo il backend AVX-512, che nella 4.x si attiva solo compilando con la nightly. Le
  build di Quasar usano la stable fissata (`rust-toolchain.toml`), quindi **non siamo esposti**.
  L'advisory è ignorato in `deny.toml` con questo riferimento, da rimuovere appena esce una
  `spake2` stabile basata su dalek 5.

## Conseguenze

- Il protocollo resta v0 (instabile): cambiano il trasporto e si aggiungono i messaggi di pairing.
- Il pairing richiede accesso locale all'agent: è una scelta voluta, perché nessun pairing da
  remoto può avvenire senza qualcuno davanti al PC.
- Strumenti come Wireshark non decifrano il traffico (scelta voluta); il debug usa i log dell'agent.
