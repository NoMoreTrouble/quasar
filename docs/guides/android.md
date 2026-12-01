# Guida: app Android

## Prerequisiti (una volta)

Su Arch:

```sh
sudo pacman -S jdk21-openjdk android-tools
paru -S android-sdk-cmdline-tools-latest
export ANDROID_HOME=$HOME/Android/Sdk
/opt/android-sdk/cmdline-tools/latest/bin/sdkmanager --sdk_root=$ANDROID_HOME \
  "platform-tools" "platforms;android-36" "build-tools;36.0.0" "ndk;28.2.13676358"
rustup target add aarch64-linux-android
```

Nel profilo della shell:

```sh
export ANDROID_HOME=$HOME/Android/Sdk
export ANDROID_NDK_ROOT=$ANDROID_HOME/ndk/28.2.13676358
export JAVA_HOME=/usr/lib/jvm/java-21-openjdk
```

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

1. Sul PC: `quasar-agent run`, poi `quasar-agent pair --role operator`.
2. Nell'app: **+ Agent** (in verticale si trova nel menu **⋯**), scegli l'agent trovato in LAN o
   scrivi `IP:7878`, poi inserisci il codice.
3. Telefono e PC devono essere sulla stessa rete. L'agent accetta solo indirizzi privati.

## Limiti noti

- La discovery mDNS dipende dal router: alcuni bloccano il multicast tra Wi-Fi e cavo. In quel
  caso usa l'indirizzo manuale.
- Se reinstalli l'app, o se il sistema elimina la chiave del Keystore, il telefono ottiene una
  nuova identità e va riassociato. Sul PC revoca quella vecchia con `quasar-agent peers`.
