// SPDX-License-Identifier: GPL-3.0-only
package dev.quasar.app;

import android.app.NativeActivity;
import android.content.Context;
import android.net.wifi.WifiManager;
import android.os.Build;
import android.security.keystore.KeyGenParameterSpec;
import android.security.keystore.KeyInfo;
import android.security.keystore.KeyProperties;
import android.security.keystore.StrongBoxUnavailableException;

import java.io.IOException;
import java.security.GeneralSecurityException;
import java.security.Key;
import java.security.KeyStore;
import java.security.KeyStoreException;

import javax.crypto.Cipher;
import javax.crypto.KeyGenerator;
import javax.crypto.SecretKey;
import javax.crypto.SecretKeyFactory;
import javax.crypto.spec.GCMParameterSpec;

/**
 * The app's activity: Slint draws through {@link NativeActivity}; the few
 * platform services that have no NDK API are exposed to Rust (via JNI) as the
 * public instance methods below. Keep this class small: everything else lives
 * in Rust.
 */
public final class QuasarActivity extends NativeActivity {
    private static final String KEYSTORE = "AndroidKeyStore";
    /** Alias of the AES key that wraps the device identity (ADR-0013). */
    private static final String WRAP_ALIAS = "quasar-identity-wrap";
    private static final String TRANSFORMATION = "AES/GCM/NoPadding";
    private static final int GCM_TAG_BITS = 128;
    private static final int GCM_IV_LEN = 12;

    private WifiManager.MulticastLock multicastLock;

    /**
     * Encrypts {@code plain} with the wrapping key, creating the key on first
     * use. The key is generated inside the Keystore (StrongBox when available)
     * and is not exportable. Returns {@code iv || ciphertext || tag}.
     */
    public byte[] sealSecret(byte[] plain) throws GeneralSecurityException, IOException {
        Cipher cipher = Cipher.getInstance(TRANSFORMATION);
        cipher.init(Cipher.ENCRYPT_MODE, wrapKey(true));
        byte[] iv = cipher.getIV();
        if (iv == null || iv.length != GCM_IV_LEN) {
            throw new GeneralSecurityException("unexpected GCM IV length");
        }
        byte[] body = cipher.doFinal(plain);
        byte[] out = new byte[GCM_IV_LEN + body.length];
        System.arraycopy(iv, 0, out, 0, GCM_IV_LEN);
        System.arraycopy(body, 0, out, GCM_IV_LEN, body.length);
        return out;
    }

    /** Decrypts what {@link #sealSecret} produced; fails if the key is gone or the data was altered. */
    public byte[] openSecret(byte[] sealed) throws GeneralSecurityException, IOException {
        if (sealed == null || sealed.length < GCM_IV_LEN + GCM_TAG_BITS / 8) {
            throw new GeneralSecurityException("sealed secret too short");
        }
        Cipher cipher = Cipher.getInstance(TRANSFORMATION);
        cipher.init(Cipher.DECRYPT_MODE, wrapKey(false),
                new GCMParameterSpec(GCM_TAG_BITS, sealed, 0, GCM_IV_LEN));
        return cipher.doFinal(sealed, GCM_IV_LEN, sealed.length - GCM_IV_LEN);
    }

    /** Where the wrapping key lives: "strongbox", "tee", "software" or "unknown". */
    public String keySecurityLevel() {
        try {
            SecretKey key = wrapKey(false);
            SecretKeyFactory factory = SecretKeyFactory.getInstance(key.getAlgorithm(), KEYSTORE);
            KeyInfo info = (KeyInfo) factory.getKeySpec(key, KeyInfo.class);
            if (Build.VERSION.SDK_INT >= 31) {
                switch (info.getSecurityLevel()) {
                    case KeyProperties.SECURITY_LEVEL_STRONGBOX: return "strongbox";
                    case KeyProperties.SECURITY_LEVEL_TRUSTED_ENVIRONMENT: return "tee";
                    case KeyProperties.SECURITY_LEVEL_SOFTWARE: return "software";
                    default: return "unknown";
                }
            }
            return legacyInsideSecureHardware(info) ? "tee" : "software";
        } catch (GeneralSecurityException | IOException e) {
            return "unknown";
        }
    }

    @SuppressWarnings("deprecation")
    private static boolean legacyInsideSecureHardware(KeyInfo info) {
        return info.isInsideSecureHardware();
    }

    /** A human-readable device name for pairing (e.g. "Google Pixel 8"). */
    public String deviceName() {
        String maker = Build.MANUFACTURER == null ? "" : Build.MANUFACTURER;
        String model = Build.MODEL == null ? "Android" : Build.MODEL;
        return model.regionMatches(true, 0, maker, 0, maker.length()) ? model : maker + " " + model;
    }

    /**
     * Holds or releases a Wi-Fi multicast lock: without it many devices drop
     * the mDNS replies used to discover agents.
     */
    public synchronized void setMulticast(boolean on) {
        if (on && multicastLock == null) {
            WifiManager wifi = (WifiManager) getApplicationContext().getSystemService(Context.WIFI_SERVICE);
            if (wifi == null) {
                return;
            }
            multicastLock = wifi.createMulticastLock("quasar-mdns");
            multicastLock.setReferenceCounted(false);
            multicastLock.acquire();
        } else if (!on && multicastLock != null) {
            multicastLock.release();
            multicastLock = null;
        }
    }

    @Override
    protected void onDestroy() {
        setMulticast(false);
        super.onDestroy();
    }

    private static SecretKey wrapKey(boolean create) throws GeneralSecurityException, IOException {
        KeyStore ks = KeyStore.getInstance(KEYSTORE);
        ks.load(null);
        Key existing = ks.getKey(WRAP_ALIAS, null);
        if (existing instanceof SecretKey) {
            return (SecretKey) existing;
        }
        if (!create) {
            throw new KeyStoreException("identity wrapping key not found");
        }
        try {
            return generate(true);
        } catch (StrongBoxUnavailableException e) {
            return generate(false);
        }
    }

    private static SecretKey generate(boolean strongBox) throws GeneralSecurityException {
        KeyGenParameterSpec spec = new KeyGenParameterSpec.Builder(WRAP_ALIAS,
                KeyProperties.PURPOSE_ENCRYPT | KeyProperties.PURPOSE_DECRYPT)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setKeySize(256)
                .setRandomizedEncryptionRequired(true)
                .setIsStrongBoxBacked(strongBox)
                .build();
        KeyGenerator gen = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, KEYSTORE);
        gen.init(spec);
        return gen.generateKey();
    }
}
