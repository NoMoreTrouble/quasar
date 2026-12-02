# Guida: app Android

## Prerequisiti (una volta)

Su Arch:

```sh
sudo pacman -S jdk21-openjdk android-tools
paru -S android-sdk-cmdline-tools-latest
export ANDROID_HOME=$HOME/Android/Sdk
/opt/android-sdk/cmdline-tools/latest/bin/sdkmanager --sdk_root=$ANDROID_HOME \
  "platform-tools" "platforms;android-36" "build-tools;36.0.0" "ndk;30.0.16248370"
rustup target add aarch64-linux-android
```

Nel profilo della shell:

```sh
export ANDROID_HOME=$HOME/Android/Sdk
export ANDROID_NDK_ROOT=$ANDROID_HOME/ndk/30.0.16248370
export JAVA_HOME=/usr/lib/jvm/java-21-openjdk
```

Serve l'NDK **r30 o successivo**: le librerie Skia precompilate usate da Slint richiedono la sua
libc++, e con r28/r29 l'app si installa ma va in crash all'avvio (`cannot locate symbol
_ZNSt6__ndk113__hash_memoryEPKvm`). `cargo xtask android` rifiuta gli NDK più vecchi.

Su altre distribuzioni vale lo stesso schema: scarica i command-line tools da developer.android.com
e usa `sdkmanager`.

## Build e installazione

Sul telefono attiva *Opzioni sviluppatore → Debug USB*, collegalo e accetta la chiave. Controlla
che `adb devices` lo mostri come `device`, poi:

```sh
cargo xtask android --run              # build debug, installa e avvia
cargo xtask android --release --run    # build ottimizzata
adb logcat -s quasar:V                 # log dell'app
cargo xtask android --release --unsigned   # APK non firmato + SHA-256 (verifica di riproducibilità)
```

Gli APK finiscono in `target/android/`. Senza `QUASAR_ANDROID_KEYSTORE`, l'APK è firmato con la
chiave di sviluppo locale (`~/.local/share/quasar/android-dev.keystore`). Va bene per il tuo
telefono, non per distribuire l'app.

## Uso

1. Sul PC, dalla cartella del repository (finché non c'è un pacchetto, M8, l'agent non è nel
   `PATH`), avvia l'agent in un terminale:

   ```sh
   cargo run --release -p quasar-agent -- run
   ```

   e in un secondo terminale apri la finestra di pairing:

   ```sh
   cargo run --release -p quasar-agent -- pair --role operator
   ```

   In alternativa `cargo install --path crates/agent --locked` lo installa in `~/.cargo/bin`, e da
   lì basta `quasar-agent run`.

   Se hai un firewall, apri `7878/tcp` (sessioni) e `5353/udp` (mDNS) **solo per la LAN**. Controlla
   prima quale firewall è attivo (`systemctl is-active ufw firewalld nftables`). Per esempio con ufw:

   ```sh
   sudo ufw allow from 192.168.0.0/24 to any port 7878 proto tcp comment 'Quasar agent'
   sudo ufw allow from 192.168.0.0/24 to any port 5353 proto udp comment 'mDNS'
   ```

   Sintomo tipico del firewall: il telefono risponde al ping ma l'app dice "Agent unreachable".
   Per verificarlo: `adb shell "toybox nc -w 3 -z <IP-del-PC> 7878 && echo aperta"`.
2. Nell'app: **+ Agent** (in verticale si trova nel menu **⋯**), scegli l'agent trovato in LAN o
   scrivi `IP:7878`, poi inserisci il codice.
3. Telefono e PC devono essere sulla stessa rete Wi-Fi/LAN, con il telefono non in modalità aereo.
   L'agent accetta solo indirizzi privati. L'IP del PC si vede con `ip -4 addr`.

## Limiti noti

- La discovery mDNS dipende dal router: alcuni bloccano il multicast tra Wi-Fi e cavo. In quel
  caso usa l'indirizzo manuale.
- Se reinstalli l'app, o se il sistema elimina la chiave del Keystore, il telefono ottiene una
  nuova identità e va riassociato. Sul PC revoca quella vecchia con `quasar-agent peers`.
