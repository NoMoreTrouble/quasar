# Architettura di Quasar

- **Stato**: v0 (M0). I diagrammi marcati *(bozza)* descrivono il design previsto e si
  consolidano nelle milestone indicate.
- Decisioni: [`adr/`](adr/README.md) · Sicurezza: [`security/threat-model.md`](security/threat-model.md)
  · Protocollo: [`protocol.md`](protocol.md)

## 1. Contesto (C4 livello 1)

```mermaid
C4Context
  title Quasar: contesto di sistema
  Person(user, "Utente", "Gestisce i propri PC e container dalla LAN")
  System_Boundary(q, "Quasar") {
    System(agent, "Agent", "Daemon su ogni PC: metriche, Docker, API")
    System(clients, "Client", "App desktop, app Android, pannello ESP32")
  }
  System_Ext(docker, "Docker Engine", "Socket locale del PC")
  System_Ext(os, "Sistema operativo", "Metriche CPU/RAM/dischi/rete/sensori")
  Rel(user, clients, "Usa")
  Rel(clients, agent, "Metriche, comandi, layout (LAN, cifrato)")
  Rel(agent, docker, "API ristretta")
  Rel(agent, os, "Legge")
```

## 2. Container (C4 livello 2)

```mermaid
C4Container
  title Quasar: container
  Person(user, "Utente")
  Container_Boundary(pc, "PC (ogni host)") {
    Container(agent, "quasar-agent", "Rust, tokio", "Raccolta metriche (sysinfo), Docker (bollard), mDNS, API cifrata")
    ContainerDb(store, "Keyring + config", "Keyring di sistema, file", "Identità, peer associati, ruoli")
    ContainerDb(audit, "Audit log", "File append-only")
  }
  Container(desk, "App desktop", "Rust + Slint", "Dashboard multi-host, editor di layout/tema, pairing")
  Container(andr, "App Android", "Rust + Slint (android-activity)", "Dashboard landscape-first, pairing")
  Container(panel, "Firmware pannello", "Rust + Slint su ESP32-S3 (esp-idf-svc)", "Rendering locale di layout e tema")
  System_Ext(docker, "Docker Engine")
  Rel(user, desk, "Usa")
  Rel(user, andr, "Usa")
  Rel(user, panel, "Guarda")
  Rel(desk, agent, "postcard su canale cifrato")
  Rel(andr, agent, "postcard su canale cifrato")
  Rel(panel, agent, "postcard su canale cifrato")
  Rel(agent, docker, "Unix socket / named pipe")
  Rel(agent, store, "")
  Rel(agent, audit, "")
```

## 3. Componenti (C4 livello 3): crate

```mermaid
flowchart TB
  subgraph shared["Codice condiviso"]
    core["quasar-core<br/><i>no_std + alloc</i><br/>modelli metriche · schema layout/tema ·<br/>motore di layout · protocollo (codec canonico)"]
    sec["quasar-security<br/>identità Ed25519 · fingerprint ·<br/>pairing · keystore"]
    ui["quasar-ui<br/>widget .slint condivisi (MCU-compatibili)<br/>+ glue dati→proprietà"]
  end
  agent["quasar-agent"] --> core & sec
  net["quasar-net<br/>trasporto + client"] --> core
  agent --> net
  desk["app-desktop<br/>(bin quasar)"] --> core & net & ui
  andr["app-android (M5)"] --> core & sec & ui & net
  fw["firmware-esp32 (M6)<br/>workspace separato"] --> core
  fw -. "libreria widget compilata<br/>(no interprete Slint su MCU)" .- ui
  xtask["xtask"] -. "automazione" .- agent
  fuzz["fuzz/"] --> core
```

Stato M2:
- `quasar-core`: metriche, protocollo v0, **schema di layout + motore a griglia, temi**;
- `quasar-security`: identità e fingerprint;
- `quasar-net`: trasporto e client;
- `quasar-agent`: collector, server di sessione solo loopback, CLI;
- `quasar-ui`: libreria di widget Slint, dashboard e finestra desktop;
- `quasar-desktop` (binario `quasar`): app desktop;
- inoltre `xtask`, `fuzz/` e lo spike firmware.

### Flusso dei dati nella UI (M2)

```mermaid
flowchart LR
  agent["agent"] -- "Metrics (TCP loopback)" --> nt["thread di rete<br/>(tokio, quasar-net)"]
  nt -- "invoke_from_event_loop" --> ui["thread UI"]
  cfg[("prefs.ron<br/>themes/*.ron<br/>layouts/*.ron")] -- "valida" --> ui
  ui -- "apply_snapshot / apply_theme" --> g["globali Slint<br/>Metrics · Theme"]
  ui -- "resize → layout::compute" --> m["modello widgets<br/>[WidgetItem]"]
  g & m --> d["Dashboard (.slint)<br/>for w in widgets"]
```

### Componenti dell'agent (M1)

```mermaid
flowchart LR
  subgraph agent["quasar-agent"]
    col["collector<br/>SysinfoCollector<br/>(thread dedicato)"] -- "watch&lt;Snapshot&gt;" --> srv["server<br/>accept + limiti"]
    srv --> s1["Session 1<br/>Hello→Welcome→Subscribe"]
    srv --> s2["Session N"]
    s1 -.-> tr["transport<br/>u16 len + postcard"]
  end
  cli["quasar-agent watch<br/>(client)"] -- "TCP 127.0.0.1:7878" --> s1
```

**Principio chiave (BRIEF §3)**: layout e temi sono **dati**. Il motore di layout a griglia vive in
`quasar-core`, che è `no_std`, e calcola le coordinate di ogni widget per una data risoluzione.
Desktop, Android ed ESP32 usano lo stesso motore e la stessa libreria di widget Slint compilata;
i dati guidano posizione, dimensione, visibilità e stile tramite modelli e repeater.

## 4. Deployment *(bozza)*

```mermaid
flowchart LR
  subgraph lan["LAN domestica / di laboratorio"]
    subgraph pc1["PC Linux"]
      a1["quasar-agent<br/>(systemd, utente quasar)"] --- d1[("dockerd")]
    end
    subgraph pc2["PC Windows"]
      a2["quasar-agent<br/>(Windows Service)"] --- d2[("Docker Desktop")]
    end
    subgraph mac["Mac"]
      a3["quasar-agent (launchd)"]
      dsk["App desktop"]
    end
    phone["Android<br/>App"]
    esp["ESP32-S3 + LCD<br/>firmware"]
  end
  dsk --> a1 & a2 & a3
  phone --> a1 & a2
  esp --> a1
```

Un pannello ESP32 è associato a **un** agent (il PC di cui mostra le metriche); i client
desktop e Android possono gestire più agent.

## 5. Sequenze

### 5.1 Discovery *(bozza, M3)*

```mermaid
sequenceDiagram
  participant A as Agent
  participant M as mDNS (LAN)
  participant C as Client
  A->>M: annuncio _quasar._tcp (porta, id breve, versione protocollo)
  C->>M: browse _quasar._tcp
  M-->>C: risposte (indirizzi, TXT)
  Note over C: il TXT è un suggerimento non fidato:<br/>validato e limitato
  alt peer già associato
    C->>A: connessione + handshake con chiave statica nota
  else peer sconosciuto
    C-->>C: mostra "nuovo dispositivo": serve il pairing
  end
  Note over C: fallback: aggiunta manuale per IP:porta
```

### 5.2 Pairing *(bozza, M3; meccanismo definitivo con ADR)*

```mermaid
sequenceDiagram
  actor U as Utente
  participant A as Agent
  participant C as Client
  U->>A: abilita il pairing (finestra di 2 min)
  A-->>U: mostra il codice monouso
  U->>C: inserisce il codice
  C->>A: PAKE (SPAKE2) con il codice
  A-->>C: PAKE completato: chiave di sessione condivisa
  C->>A: chiave pubblica statica del client (cifrata e autenticata)
  A-->>C: chiave pubblica statica dell'agent
  A->>A: salva il peer con ruolo = viewer, scrive l'audit log
  Note over U,C: alternativa: confronto visivo delle fingerprint (128 bit)
```

### 5.3 Stream delle metriche *(bozza, M1/M3)*

```mermaid
sequenceDiagram
  participant C as Client
  participant A as Agent
  C->>A: handshake (mutua autenticazione)
  C->>A: Subscribe { metriche, intervallo }
  loop ogni intervallo
    A->>A: campiona (sysinfo, sensori, GPU)
    A-->>C: MetricsSnapshot (postcard, ≤16 KiB)
  end
  C->>A: Unsubscribe / chiusura
```

### 5.4 Azione Docker *(bozza, M4)*

```mermaid
sequenceDiagram
  actor U as Utente
  participant C as Client
  participant A as Agent
  participant D as Docker
  U->>C: "Stop container X"
  C-->>U: conferma esplicita (azione distruttiva)
  U->>C: conferma
  C->>A: DockerAction { id richiesta, container, Stop }
  A->>A: verifica ruolo (≥ operator; admin per le distruttive), anti-replay
  alt autorizzato
    A->>D: POST /containers/X/stop (allowlist)
    D-->>A: esito
    A->>A: audit log (peer, azione, esito)
    A-->>C: ActionResult ok
  else non autorizzato
    A->>A: audit log (rifiuto)
    A-->>C: ActionResult denied
  end
```

### 5.5 Invio di un layout all'ESP32 *(bozza, M7)*

```mermaid
sequenceDiagram
  participant Dz as Designer (app desktop)
  participant A as Agent
  participant P as Pannello ESP32
  Dz->>Dz: anteprima live al profilo 480×320
  Dz->>A: LayoutUpload (validato, profilo MCU)
  A->>A: valida di nuovo (limiti MCU)
  A->>P: LayoutPush a chunk (≤16 KiB per frame)
  P->>P: valida (limiti MCU) → salva in NVS → applica
  P-->>A: LayoutAck { hash }
  A-->>Dz: applicato
```

### 5.6 OTA firmata *(bozza, M7)*

```mermaid
sequenceDiagram
  participant A as Agent
  participant P as Pannello ESP32
  A->>P: OtaBegin { versione, dimensione, hash }
  P->>P: anti-rollback: versione > corrente?
  loop chunk
    A->>P: OtaChunk
    P->>P: scrive nello slot ota_N inattivo
  end
  A->>P: OtaEnd
  P->>P: verifica la firma dell'immagine (Secure Boot v2)
  P->>P: imposta il boot sullo slot nuovo, riavvia
  alt il nuovo firmware si avvia e si riconnette
    P->>P: marca l'immagine come valida
  else boot fallito / nessuna conferma
    P->>P: rollback automatico allo slot precedente
  end
```
