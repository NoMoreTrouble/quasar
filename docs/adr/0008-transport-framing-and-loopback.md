# ADR-0008: Trasporto v0: frame con prefisso di lunghezza su TCP, solo loopback fino a M3

- **Stato**: accettata
- **Data**: 2026-11-30

## Contesto e problema

In M1 l'agent deve esporre le metriche ai client e a una CLI di debug, ma il canale cifrato
con mutua autenticazione arriva solo in M3. Bisogna scegliere come trasportare i frame postcard
(ADR-0007) e come evitare che nel frattempo dati non cifrati finiscano sulla LAN, che il BRIEF
considera ostile.

## Opzioni considerate

1. **WebSocket su HTTP (axum)**, suggerito dal BRIEF.
2. **gRPC (tonic)**: stream e request/response nativi.
3. **TCP con prefisso di lunghezza u16 big-endian + frame postcard**.

## Fattori decisionali

- Il canale sicuro probabilmente sarà Noise (lo spike ESP32 lo ha validato con lo stesso framing
  u16), e Noise vuole messaggi di al massimo 65 535 byte su un flusso affidabile.
- L'ESP32 deve implementare lo stesso trasporto con `std::net::TcpStream`, senza stack HTTP.
- Superficie d'attacco minima: niente parser HTTP/HTTP2/protobuf.

## Decisione

**Opzione 3.** Ogni frame è `[len: u16 BE][postcard Envelope]`, con `1 ≤ len ≤ 16 384`. La
lunghezza viene validata **prima** di allocare o leggere il corpo (`parse_len_prefix`). In M3 lo
stesso schema trasporterà i messaggi Noise, cioè frame cifrati invece che in chiaro.

WebSocket e gRPC sono scartati: aggiungono stack e parser che non servono né ai client nativi né
all'ESP32. Se un giorno servirà un client web, si potrà aggiungere un bridge WebSocket separato
(e servirà un ADR).

**Politica di esposizione fino a M3**: l'agent **rifiuta di mettersi in ascolto su indirizzi non
loopback** (`server::ensure_loopback`, verificato sia sull'indirizzo richiesto sia sul socket già
legato). La porta di default è `127.0.0.1:7878`, provvisoria. Così in M1–M2 nessun dato non
cifrato attraversa la rete, coerentemente con il threat model (§3.3 "nessuna modalità in chiaro").

## Conseguenze

- Client desktop e CLI in M1–M2 lavorano sullo stesso host dell'agent; la vista multi-host
  arriva con M3.
- Limiti di sessione lato agent: connessioni concorrenti (32), timeout di handshake (5 s),
  timeout per le sessioni idle non sottoscritte (120 s), massimo 8 violazioni di protocollo per sessione.
- La porta e il nome del servizio mDNS definitivi si fissano in M3.
