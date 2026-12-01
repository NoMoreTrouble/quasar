# Guida: gestire i container Docker

L'agent espone una **API ristretta** su Docker ([ADR-0012](../adr/0012-docker-integration.md)):
mostra i container con le loro statistiche e permette poche operazioni sicure, a seconda del
ruolo del dispositivo. Non dà mai accesso diretto al socket Docker.

![Vista Container](../img/containers-view-1280x720.png)

## Requisiti sull'agent

L'utente che esegue `quasar-agent` deve poter accedere al socket Docker (di solito facendo parte
del gruppo `docker`). Se Docker non c'è o non risponde, l'agent funziona lo stesso e i client
vedono "Docker is not available".

## Cosa può fare ogni ruolo

| Operazione | viewer | operator | admin |
|---|:-:|:-:|:-:|
| Vedere elenco, stato, CPU, memoria | ✅ | ✅ | ✅ |
| Leggere i log (possono contenere segreti) | — | ✅ | ✅ |
| Start, Stop, Restart, Pause, Resume | — | ✅ | ✅ |
| **Kill** (SIGKILL) | — | — | ✅ con conferma |
| **Remove** (solo container fermi, i volumi restano) | — | — | ✅ con conferma |

Non sono possibili: eseguire comandi nei container (`exec`), crearne di nuovi, scaricare immagini,
cambiare configurazioni, gestire volumi e reti. Per queste cose usa gli strumenti di Docker.

Il ruolo si sceglie al pairing (`quasar-agent pair --role operator`) e si cambia con
`quasar-agent peers role <fingerprint> <ruolo>`.

## Nell'app desktop

1. Seleziona l'agent in alto e premi **Containers**.
2. I pulsanti disponibili dipendono dallo stato del container e dal tuo ruolo.
3. **Kill** e **Remove** aprono un dialogo di conferma; senza conferma l'agent non esegue nulla
   (la richiesta scade dopo 30 secondi).
4. **Logs** apre il pannello dei log in tempo reale (ultime 200 righe, poi in diretta).

Il widget `Containers(rows: N)` mostra l'elenco anche nella dashboard (vedi
[`layout-schema.md`](../layout-schema.md)).

## Audit log

Ogni azione, anche negata o fallita, finisce in `audit.log` nella cartella di stato dell'agent
(es. `~/.local/share/quasar/audit.log`), una riga JSON per evento:

```json
{"ts":1796080000,"device":"7ABC-8A4F-…","name":"laptop (desktop)","role":"admin","event":"container.remove","target":"3f2a9c1b7d4e db-migrate","outcome":"ok"}
```

Il file ha permessi 0600 e ruota a 10 MiB (`audit.log.1`).
