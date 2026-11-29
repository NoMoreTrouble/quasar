# Policy di sicurezza

## Versioni supportate

Il progetto è in sviluppo pre-release (Milestone 0): non esistono ancora versioni supportate.
Da v1.0 riceverà correzioni di sicurezza l'ultima minor release.

## Segnalare una vulnerabilità

**Non aprire issue pubbliche per le vulnerabilità.**

Usa la funzione **"Report a vulnerability"** (GitHub Private Vulnerability Reporting) nella
scheda *Security* del repository. Includi:

- componente e versione/commit;
- descrizione, impatto e passi di riproduzione (PoC se possibile);
- eventuali mitigazioni note.

## Processo

| Fase | Tempo indicativo |
|---|---|
| Conferma di ricezione | entro 7 giorni |
| Valutazione iniziale e severità (CVSS 4.0) | entro 14 giorni |
| Correzione e advisory coordinato | entro 90 giorni, di norma prima |

Dopo la correzione si pubblica un GitHub Security Advisory (con CVE se applicabile) e si
ringrazia chi ha segnalato, se lo desidera.

## Ambito

In ambito: agent, app, firmware, protocollo, processo di build e release di questo repository.
Fuori ambito: vulnerabilità di dipendenze già note e pubblicate (segnalale a monte; le
tracciamo con cargo-deny/osv), attacchi che richiedono privilegi di amministratore sul PC dell'agent.

Il modello delle minacce è in [`docs/security/threat-model.md`](docs/security/threat-model.md).
