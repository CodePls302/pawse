package io.github.codepls302.pawse;

import android.content.Context;
import android.security.keystore.KeyGenParameterSpec;
import android.security.keystore.KeyProperties;
import android.util.Log;

import java.io.File;
import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.StandardCopyOption;
import java.security.GeneralSecurityException;
import java.security.InvalidKeyException;
import java.security.KeyStore;
import java.security.SecureRandom;
import java.util.Arrays;

import javax.crypto.AEADBadTagException;
import javax.crypto.Cipher;
import javax.crypto.KeyGenerator;
import javax.crypto.SecretKey;
import javax.crypto.spec.GCMParameterSpec;

/**
 * The key that seals passwords and sign-ins. It lies in a file no backup takes, itself
 * encrypted by a key that never leaves Android's keystore. Off the main thread.
 */
final class Keys {
    private static final String STORE = "AndroidKeyStore", NAME = "pawse";
    private static final int LENGTH = 32, NONCE = 12, TAG_BITS = 128, ATTEMPTS = 3;

    private Keys() {}

    private static File file(Context context) {
        return new File(context.getNoBackupFilesDir(), "key");
    }

    static boolean exists(Context context) {
        return file(context).exists();
    }

    /** Null if the keystore does not answer now, which is no reason to throw the key away. */
    static byte[] get(Context context) {
        File file = file(context);
        for (int i = 0; i < ATTEMPTS; i++) {
            try {
                if (!file.exists()) return create(file);
                byte[] kept = Files.readAllBytes(file.toPath());
                SecretKey key = (SecretKey) store().getKey(NAME, null);
                if (key == null || kept.length <= NONCE) return create(file);
                Cipher cipher = cipher();
                cipher.init(Cipher.DECRYPT_MODE, key, new GCMParameterSpec(TAG_BITS, kept, 0, NONCE));
                return cipher.doFinal(kept, NONCE, kept.length - NONCE);
            } catch (AEADBadTagException | InvalidKeyException e) {
                // The keystore has another key now: what was sealed is lost, and is asked for again.
                Log.w("pawse", "the key does not open any more: " + e);
                try {
                    return create(file);
                } catch (GeneralSecurityException | IOException | RuntimeException again) {
                    Log.w("pawse", "no new key: " + again);
                }
            } catch (GeneralSecurityException | IOException | RuntimeException e) {
                Log.w("pawse", "the keystore does not answer: " + e);
            }
        }
        return null;
    }

    private static byte[] create(File file) throws GeneralSecurityException, IOException {
        KeyGenerator generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, STORE);
        generator.init(new KeyGenParameterSpec.Builder(NAME,
                KeyProperties.PURPOSE_ENCRYPT | KeyProperties.PURPOSE_DECRYPT)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setKeySize(256)
                .build());
        SecretKey key = generator.generateKey();
        byte[] made = new byte[LENGTH];
        new SecureRandom().nextBytes(made);
        Cipher cipher = cipher();
        cipher.init(Cipher.ENCRYPT_MODE, key);
        byte[] sealed = cipher.doFinal(made), nonce = cipher.getIV();
        byte[] kept = Arrays.copyOf(nonce, NONCE + sealed.length);
        System.arraycopy(sealed, 0, kept, NONCE, sealed.length);
        File draft = new File(file.getPath() + ".new");
        Files.write(draft.toPath(), kept);
        Files.move(draft.toPath(), file.toPath(), StandardCopyOption.REPLACE_EXISTING, StandardCopyOption.ATOMIC_MOVE);
        return made;
    }

    private static KeyStore store() throws GeneralSecurityException, IOException {
        KeyStore store = KeyStore.getInstance(STORE);
        store.load(null);
        return store;
    }

    private static Cipher cipher() throws GeneralSecurityException {
        return Cipher.getInstance("AES/GCM/NoPadding");
    }
}
