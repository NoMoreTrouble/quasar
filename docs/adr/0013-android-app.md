# ADR-0013: App Android: struttura, identità nel Keystore, build senza Gradle

- **Stato**: accettata
- **Data**: 2026-12-01

## Contesto e problema

La M5 porta su Android la stessa app del desktop (pairing, dashboard, container) con Slint. Servono
tre cose: riusare il codice del desktop senza duplicarlo, proteggere l'identità del dispositivo con
l'Android Keystore (ADR-0011) e avere una build riproducibile e firmata (BRIEF §4).

## Decisione

**Codice condiviso.** La logica dell'app desktop passa in una libreria, `quasar-app`: thread di
rete, preferenze e collegamento con la UI. Ogni piattaforma fornisce solo una `Platform`, cioè
cartella di configurazione, identità già caricata, nome del dispositivo e modalità touch.
`quasar-desktop` diventa un binario sottile (keyring). `quasar-android` è una `cdylib` caricata da
`NativeActivity` (backend Slint `backend-android-activity-06`).

**Activity.** Una sottoclasse minima di `NativeActivity` (`dev.quasar.app.QuasarActivity`, Java)
espone a Rust, via JNI, solo ciò che non ha API NDK:
- sigillatura e apertura di segreti con il Keystore;
- nome del dispositivo;
- multicast lock Wi-Fi, senza il quale molti telefoni scartano le risposte mDNS.

Tutto il resto resta in Rust.

**Identità.** La chiave X25519 non può stare direttamente nel Keystore: l'accordo X25519 non è
disponibile ovunque con `minSdk` 28. Il Keystore genera invece una chiave **AES-256-GCM non
esportabile**, in StrongBox se c'è, altrimenti nel TEE. Con questa chiave si cifra l'identità
(`identity.sealed` nella memoria privata dell'app), e la chiave in chiaro non tocca mai il disco.
Se il file non si può aprire (chiave persa o dati alterati), viene messo da parte come
`*.unreadable` e si crea una nuova identità: il telefono va riassociato, e il log lo dice. La
logica (`Sealer`, `load_or_create_sealed_identity`) sta in `quasar-security` ed è testata su host.
Backup e trasferimento tra dispositivi sono disattivati (`allowBackup=false`,
`dataExtractionRules`): una copia sarebbe comunque inutilizzabile senza la chiave del Keystore.

**Build: `cargo xtask android`, senza Gradle.** Usa solo gli strumenti di SDK e NDK:
1. `cargo build` con il clang dell'NDK come linker e `--remap-path-prefix`;
2. `javac --release 11` e `d8` per l'activity;
3. `aapt2` per manifest e risorse;
4. zip con ordine e timestamp fissi, con la libreria nativa non compressa
   (`extractNativeLibs=false`);
5. `zipalign -P 16` (pagine da 16 KB) e `apksigner`.

Gradle e il plugin Android aggiungerebbero centinaia di dipendenze Maven e un wrapper binario nel
repository, per un'app che ha una sola classe Java. La CI compila due volte, da percorsi diversi,
e confronta l'hash SHA-256 dell'APK non firmato.

**Firma.** In locale viene creata una chiave di sviluppo
(`~/.local/share/quasar/android-dev.keystore`), mai versionata. Per la release si usano
`QUASAR_ANDROID_KEYSTORE` e `QUASAR_ANDROID_KEYSTORE_PASS`, come segreti della CI. Custodia della
chiave di release e pubblicazione del fingerprint arrivano in M8.

**Parametri**: `minSdk` 28, `targetSdk` 36, ABI `arm64-v8a` (anche `x86_64` per l'emulatore).
Orientamento libero: il layout è pensato per il landscape, con il portrait come ripiego (BRIEF §4).
La finestra rispetta le `safe-area-insets`, ha una barra più alta in modalità touch e un menu
compatto sotto i 760 px.

## Conseguenze

- Il backend Android di Slint usa il renderer **Skia**: `skia-bindings`, durante la build, scarica
  binari precompilati da GitHub (rust-skia). È una dipendenza della supply chain da tenere
  d'occhio; l'alternativa è compilare Skia da sorgente, che è molto più lenta.
- Serve l'NDK **r30+**: i binari Skia precompilati usano `std::__hash_memory` della libc++ di r30;
  con r28/r29 il link riesce ma `dlopen` fallisce all'avvio. `cargo xtask android` lo verifica.
- La build Android richiede un JDK: 17 o 21, perché il `d8` delle build-tools più vecchie non
  gestisce le classi di JDK più recenti.
- `unsafe` è confinato a due punti documentati: l'export di `android_main` e i puntatori JNI
  forniti da android-activity, oltre a una chiamata a `__android_log_write`.
- Il multicast lock resta attivo finché l'app è aperta: consuma un po' di batteria in più, ma la
  discovery funziona senza azioni dell'utente.
