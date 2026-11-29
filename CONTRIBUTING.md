# Contribuire a Quasar

## Regole di base

- Lingua: documentazione in **italiano**; codice, identificatori, commenti e messaggi di commit in **inglese**.
- Commit piccoli in stile [Conventional Commits](https://www.conventionalcommits.org/)
  (`feat(core): …`, `fix(agent): …`, `docs: …`, `ci: …`).
- Un branch per milestone o feature (`m1/agent-metrics`, `feat/layout-engine`); merge su `main` via PR.
- Prima i test, poi l'implementazione. Ogni parser di input non fidato ha test negativi e un fuzz target.
- Decisioni non banali → ADR in `docs/adr/` (template `0000-template.md`).
- Contributi accettati con licenza GPL-3.0-only.

## Prima di aprire una PR

```sh
cargo xtask ci
```

Regole del codice:

- `#![forbid(unsafe_code)]` ovunque sia possibile. Dove serve `unsafe` (FFI nel firmware), il
  codice va isolato e ogni blocco ha un commento `// SAFETY:`.
- Niente `unwrap`/`expect`/`panic!`/indicizzazione non controllata nel codice di produzione
  (lint di workspace, bloccanti in CI); ammessi nei test.
- Nuove dipendenze: verifica la licenza (`cargo deny check licenses`), la manutenzione e la
  necessità reale. Una licenza nuova nell'allowlist richiede un ADR.
- Mai segreti nel repository (credenziali Wi-Fi solo via variabili d'ambiente in fase di build).

## Branch protection consigliata per `main`

- PR obbligatoria con almeno 1 review (o self-review tramite PR se si lavora da soli).
- Status check obbligatori: `CI / fmt + clippy`, `CI / test (*)`, `CI / MSRV`, `CI / no-std`,
  `Security / cargo-deny (*)`, `Security / gitleaks`, `CodeQL / analyze (*)`.
- Branch aggiornato prima del merge, cronologia lineare, commit firmati.
- Niente force push né cancellazione del branch.
- Abilitare: Dependabot alerts e security updates, secret scanning e push protection, Private Vulnerability Reporting.
