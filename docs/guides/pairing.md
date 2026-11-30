# Guida: associare dispositivi (pairing)

Quasar non si fida di nessun dispositivo solo perché è sulla stessa rete. Ogni client (app
desktop, CLI, in futuro Android ed ESP32) va **associato** una volta a ogni agent; da quel momento
la comunicazione è cifrata e autenticata in entrambe le direzioni ([ADR-0011](../adr/0011-secure-channel-and-pairing.md)).

## 1. Avvia l'agent sul PC da monitorare

```sh
quasar-agent run
```

L'agent ascolta sulla porta 7878, accetta connessioni **solo da indirizzi della rete locale** e si
annuncia via mDNS (disattivabile con `--no-mdns`). Al primo avvio crea la sua identità in
`~/.local/share/quasar/identity.key` (oppure nella cartella indicata con `--state-dir`).

## 2. Apri una finestra di pairing

Sullo stesso PC dell'agent (serve accesso locale: nessuno può avviare un pairing da remoto):

```sh
quasar-agent pair --role viewer      # oppure operator / admin
```

Viene stampato un **codice di 6 cifre**, valido 2 minuti (`--minutes`, massimo 10) e utilizzabile
**una sola volta**. Dopo 5 tentativi sbagliati la finestra si chiude.

| Ruolo | Può |
|---|---|
| `viewer` | vedere metriche (e, da M4, lista e log dei container) |
| `operator` | + avviare, fermare e riavviare container (M4) |
| `admin` | + azioni distruttive e gestione dei dispositivi |

## 3. Associa il client

**App desktop**: pulsante **“+ Agent”**. Scegli l'agent dall'elenco di quelli trovati in rete (o
scrivi `indirizzo:porta`), inserisci il codice e premi **Pair**. L'agent viene ricordato, insieme
alla sua chiave, e compare nel selettore in alto.

**Da terminale**:

```sh
quasar-agent discover
quasar-agent --state-dir ~/.local/share/quasar-client watch --addr 192.168.1.10:7878 --pair 123456
```

## 4. Gestisci i dispositivi associati

Sul PC dell'agent:

```sh
quasar-agent peers                       # elenco: fingerprint, ruolo, nome
quasar-agent peers role 7ABC-8A4F admin  # cambia ruolo
quasar-agent peers revoke 7ABC-8A4F      # revoca: il dispositivo viene disconnesso subito
```

Basta l'inizio della fingerprint, purché identifichi un solo dispositivo.

## Che cosa protegge

- **Codice indovinato**: un attaccante può fare al massimo 5 tentativi online (≈ 1 su 200 000).
- **Man-in-the-middle durante il pairing**: lo scambio SPAKE2 è legato alla sessione cifrata;
  chi si mette in mezzo fa fallire il pairing anche se conosce il codice.
- **Agent falso dopo il pairing**: il client conosce la chiave dell'agent; se cambia, l'app
  mostra “agent key changed — possible impersonation” e non si collega.
- **Traffico intercettato, ripetuto o modificato**: cifratura autenticata; ogni anomalia chiude la sessione.

## Dove sono le chiavi

| Dispositivo | Chiave privata |
|---|---|
| Agent | `identity.key` (permessi 0600) nella cartella di stato |
| App desktop | keyring di sistema (Secret Service / Keychain / Credential Manager); se manca, file 0600 nella cartella di configurazione |
| CLI | `cli-identity.key` nella cartella di stato indicata |

Per "dimenticare" un agent nell'app desktop, rimuovilo da `prefs.ron` (`hosts`); per rifare il
pairing basta un nuovo codice.
