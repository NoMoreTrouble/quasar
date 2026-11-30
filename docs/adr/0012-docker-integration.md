# ADR-0012: Integrazione Docker: API in allowlist, conferme e audit log

- **Stato**: accettata
- **Data**: 2026-12-01
- **Milestone**: M4

## Contesto e problema

L'accesso al socket Docker equivale a root sul PC (BRIEF §5). L'agent deve mostrare e gestire i
container senza mai diventare un proxy verso il socket, rispettando i ruoli (ADR-0011) e
chiedendo una conferma esplicita per le azioni distruttive.

## Decisione

### Accesso a Docker
- `bollard` 0.21, connessione locale predefinita (socket Unix / named pipe). Se Docker non c'è,
  l'agent continua a funzionare e i client vedono "Docker non disponibile".
- **Mai esporre il socket**: i client inviano solo richieste del protocollo Quasar, tradotte in
  chiamate fisse.

### Allowlist (v1)

| Operazione | Ruolo minimo | Distruttiva | Chiamata Docker |
|---|---|---|---|
| elenco + statistiche | viewer | no | `GET /containers/json?all=1`, `stats` |
| log (follow) | **operator** | no | `logs?follow=1&stdout=1&stderr=1&tail=N` |
| start, stop, restart, pause, unpause | operator | no | endpoint omonimi (stop con timeout 10 s) |
| kill | admin | **sì** | `kill` (SIGKILL) |
| remove | admin | **sì** | `DELETE /containers/{id}` **senza** `force` e **senza** `v` (solo container fermi, volumi conservati) |

Fuori allowlist in v1: `exec`, create/run, pull, build, modifica della configurazione,
gestione di volumi, reti e immagini.

I log richiedono `operator` e non `viewer` perché possono contenere segreti (threat model §3.4).

### Identificazione dei container
- Solo per **ID completo** (64 cifre esadecimali, trasmesso come 32 byte). Nomi e prefissi non
  sono accettati: niente ambiguità, e niente stringhe dei client che finiscono nel path dell'API Docker.
- Prima di eseguire un'azione l'agent verifica che l'ID sia nell'elenco corrente.

### Conferma delle azioni distruttive (imposta dal protocollo)
```text
C → A  ContainerAction { request_id, container, Remove, confirm: None }
A → C  ConfirmRequired { request_id, token (16 B casuali), expires_in_s: 30 }
         … l'utente conferma nella UI …
C → A  ContainerAction { request_id', container, Remove, confirm: Some(token) }
A → C  ActionResult { request_id', Ok | … }
```
Il token è legato a sessione, container e operazione; vale una sola volta e scade dopo 30 s. Così
la conferma non dipende dalla buona volontà della UI: senza il secondo passaggio l'agent non agisce.

### Anti-replay applicativo
Oltre al nonce di Noise, i `request_id` di una sessione devono essere **strettamente crescenti**:
una richiesta con ID non crescente viene rifiutata.

### Audit log
- `audit.log` nella cartella di stato (permessi 0600), una riga **JSON** per evento: istante,
  fingerprint e nome del dispositivo, ruolo, operazione, container (ID e nome), esito.
- Si registrano azioni (anche negate o fallite), richieste di conferma, apertura dei log,
  pairing e revoche fatti dall'agent.
- Rotazione a 10 MiB (`audit.log.1`). Il client non può né leggerlo né modificarlo; in futuro un
  admin potrà consultarlo in sola lettura.

### Statistiche
Un task di polling (ogni 2 s) aggiorna l'elenco; per ogni container in esecuzione si mantiene uno
stream `stats` da cui si ricavano CPU (permille della macchina), memoria, rete e I/O disco al
secondo. Si seguono al massimo 48 container per frame (limite di 16 KiB, verificato da un test).

## Conseguenze

- Un `operator` compromesso può fermare servizi, ma non eseguire codice nei container né
  cancellare dati; un `admin` può rimuovere container fermi, ma non i volumi.
- Per eseguire comandi nei container restano gli strumenti di Docker. Un'eventuale apertura
  futura di `exec` richiede un nuovo ADR.
- `bollard-stubs` è pubblicato con un numero di versione pre-release (`1.53.1-rc…`). È la normale
  modalità di rilascio del progetto e la teniamo fissata nel `Cargo.lock`.
