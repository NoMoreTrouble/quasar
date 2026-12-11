# ADR-0014: Pannello ESP32: credenziali Wi-Fi via USB e codice di pairing mostrato dal pannello

- **Stato**: accettata (le due scelte di prodotto sono del proprietario, 2026-12-11)
- **Data**: 2026-12-11

## Contesto e problema

Il firmware di produzione del pannello (M6) deve ricevere le credenziali della rete Wi-Fi e
associarsi a un agent. Lo spike le leggeva al momento della compilazione, cosa impossibile per un
prodotto. Due vincoli: il touch è facoltativo (BRIEF, decisione del 2026-11-29), quindi nessun passo
può richiederlo, e la LAN è ostile (BRIEF §2).

Il pairing di ADR-0011 prevede che il codice a 6 cifre lo generi l'agent (`quasar-agent pair`) e che
lo digiti il client. Su un pannello senza touch non c'è dove digitarlo.

## Opzioni considerate

**Credenziali Wi-Fi**

1. **Cavo USB dal PC**: un comando sul PC le invia sulla seriale USB del pannello.
2. Access point temporaneo del pannello con una pagina web.
3. Tastiera a schermo sul touch.

**Pairing**

- A. **Codice generato e mostrato dal pannello**, digitato sul PC.
- B. Codice dell'agent digitato sul pannello, come per desktop e Android.

## Decisione

**Opzione 1 e opzione A**, scelte dal proprietario.

### Credenziali via USB

- Chi ha il pannello in mano e un cavo ha l'autorità: lo stesso principio del pairing locale di
  ADR-0011, dove l'autorità è il filesystem dell'agent.
- Comando `quasar-agent panel provision` e, su richiesta del proprietario, la stessa azione
  **dall'interfaccia dell'app desktop**: l'utente sceglie la porta seriale, la rete e la password.
- Le credenziali vanno nella NVS (cifrata quando la NVS encryption sarà attiva, M8); la password
  non compare mai nei log, né sul PC né sul pannello.
- La seriale accetta solo un protocollo minimo e validato (lunghezze, UTF-8, versione): niente
  shell, niente comandi di debug in release. Il threat model registra la UART come superficie
  d'attacco fisica (BRIEF §5); il JTAG si disabilita in M8.
- Scartate: l'access point espone per minuti una rete e un server web da proteggere; la tastiera
  sul touch non funziona senza touch e richiederebbe comunque un ripiego.

### Codice di pairing dal pannello

- Il pannello genera un codice a 6 cifre con il generatore hardware dell'ESP32 e lo mostra a
  schermo insieme alla propria fingerprint. L'utente lo digita sul PC con
  `quasar-agent pair --code 123456 [--role R]`, che apre la finestra di pairing localmente come in
  ADR-0011 (stesso `pairing.ron`, stessi limiti: monouso, 2 minuti, 5 tentativi).
- Il protocollo SPAKE2 legato all'handshake Noise resta **identico**: il segreto condiviso è lo
  stesso codice, cambia solo chi lo sceglie. Non cambiano né le garanzie né i messaggi.
- Il ruolo predefinito del pannello è `viewer`: legge le metriche, non comanda Docker.

## Conseguenze

- Prima configurazione: cavo USB e PC con l'agent (o l'app desktop) installato. È lo stesso PC che
  il pannello mostrerà, quindi di solito è già lì.
- L'app desktop dipende da una libreria per la seriale, la cui licenza va verificata con
  `cargo-deny` (BRIEF §1 punto 2).
- Il firmware espone sulla seriale un endpoint di provisioning sempre attivo finché il pannello non
  è configurato. Per riconfigurarlo serve un'azione esplicita (reset delle impostazioni). Le
  conseguenze per la sicurezza sono nel threat model.
