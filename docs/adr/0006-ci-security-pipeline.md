# ADR-0006: Pipeline CI/CD di sicurezza

- **Stato**: accettata
- **Data**: 2026-11-29

## Contesto e problema

BRIEF §5 richiede una pipeline di sicurezza completa fin da M0, su GitHub Actions.

## Decisione

| Workflow | Contenuto | Trigger |
|---|---|---|
| `ci.yml` | `fmt --check`, `clippy -D warnings` (pedantic selezionato), test su Linux/Windows/macOS, MSRV, build `no_std` di `quasar-core`, `miri` su `quasar-core` | push/PR |
| `security.yml` | `cargo-deny` (advisories, licenze GPLv3-compatibili, ban, fonti), `cargo-audit`, `osv-scanner`, `gitleaks`, report `cargo-geiger` | push/PR + giornaliero |
| `codeql.yml` | CodeQL per Rust e per i workflow Actions, suite `security-extended` | push/PR + settimanale |
| `fuzz.yml` | `cargo-fuzz` su ogni parser di input non fidato | notturno |
| `scorecard.yml` | OpenSSF Scorecard | push su main + settimanale |
| `release.yml` | build, SBOM CycloneDX, checksum, firma keyless cosign (Sigstore), provenance SLSA (`attest-build-provenance`) | tag `v*` |

Regole di hardening:
- Ogni action è fissata per **SHA del commit** (commento con la versione); Dependabot le aggiorna.
- `permissions: contents: read` a livello di workflow; permessi in scrittura solo nel job che li usa.
- `persist-credentials: false` su ogni checkout.
- Nessun `pull_request_target`; nessun segreto necessario ai job di PR.
- Toolchain dal `rust-toolchain.toml` (nessuna action di terze parti per installare Rust).
- Gli advisory nuovi non bloccano le PR estranee (job advisories `continue-on-error` solo sulle PR),
  ma fanno fallire il run giornaliero.
- `cargo-vet`: **valutato e rinviato** a M8. Con pochi contributori il costo di audit/import
  supera il beneficio rispetto a cargo-deny + osv + revisione delle nuove dipendenze in PR;
  si rivaluta quando il grafo delle dipendenze sarà stabile.
- Semgrep: non aggiunto, CodeQL copre già Rust; si aggiunge se emergono regole custom utili.

Branch protection consigliata (da applicare su GitHub dal proprietario): vedi `CONTRIBUTING.md`.

## Conseguenze

- Prima del primo push serve sostituire `OWNER` in `Cargo.toml` (`repository`).
- `gitleaks-action` è gratuita per account personali; per un'organizzazione serve una licenza
  (in quel caso si passa al binario `gitleaks`, BRIEF §1 punto 5).
- La build ESP32 in CI richiede cache dedicata (vedi ADR-0005).
