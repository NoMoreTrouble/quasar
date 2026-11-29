# ADR-0002: Licenza GPL-3.0-only e uso di Slint

- **Stato**: accettata
- **Data**: 2026-11-29
- **Decisori**: lead engineer; `-only` confermata dal proprietario il 2026-11-29

## Contesto e problema

Il BRIEF impone GPLv3 per tutto il progetto e Slint su tutti i target. Slint è distribuito con
tripla licenza `GPL-3.0-only OR LicenseRef-Slint-Royalty-free-2.0 OR LicenseRef-Slint-Software-3.0`.
La licenza royalty-free **non** copre i dispositivi embedded; la GPLv3 sì, senza costi.

## Opzioni considerate

1. `GPL-3.0-only`
2. `GPL-3.0-or-later`

## Decisione

**`GPL-3.0-only`** (opzione 1), identica alla variante GPL di Slint: il prodotto distribuito
(app e firmware che linkano Slint) sarebbe comunque vincolato alla GPL-3.0-only, quindi
"or-later" non darebbe libertà effettive in più. Il proprietario ha confermato la scelta.

- `LICENSE` contiene il testo integrale della GPLv3; ogni crate dichiara `license = "GPL-3.0-only"`.
- `cargo-deny` (`deny.toml`) ammette solo licenze compatibili con la GPLv3 secondo la FSF;
  aggiungere una licenza all'allowlist richiede un ADR.
- Le app mostrano la schermata About con il badge "Made with Slint" e il link al sorgente,
  come richiesto dalla licenza GPL di Slint (M2 per desktop, M5 Android, M6 firmware).
- Firmware ESP32: la GPLv3 (sez. 6, "Installation Information") richiede di fornire a chi
  riceve il dispositivo le informazioni per installare versioni modificate. Con Secure Boot
  attivo questo va gestito: vedi follow-up.

## Conseguenze

- Slint gratuito su tutti i target, embedded compreso.
- Esclusi crate con licenze incompatibili (es. Apache-1.1, SSPL, licenze proprietarie).
- **Follow-up (M6/M8)**: definire come rispettare il requisito "Installation Information" con
  Secure Boot v2 (es. procedura documentata per far registrare all'utente la propria chiave di
  firma, oppure board di sviluppo senza eFuse bruciati). La scelta sarà presentata al proprietario
  (BRIEF §1 punto 2).
