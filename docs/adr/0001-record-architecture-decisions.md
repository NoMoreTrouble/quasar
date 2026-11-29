# ADR-0001: Registrare le decisioni architetturali

- **Stato**: accettata
- **Data**: 2026-11-29

## Contesto e problema

Il progetto è sviluppato in larga parte in autonomia (BRIEF §1): il proprietario deve poter
capire *perché* sono state fatte certe scelte e riprendere il lavoro in qualsiasi momento.

## Decisione

Ogni decisione non banale viene registrata come ADR in `docs/adr/`, formato MADR, numerazione
progressiva a quattro cifre, in italiano. Gli ADR accettati sono immutabili: una decisione si
cambia con un nuovo ADR che "supera" il precedente. `PROGRESS.md` riassume stato e domande aperte.

## Conseguenze

- Tracciabilità delle scelte e base per le revisioni del threat model.
- Piccolo costo di scrittura a ogni decisione.
