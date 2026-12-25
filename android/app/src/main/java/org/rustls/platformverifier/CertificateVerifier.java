package org.rustls.platformverifier;

import android.content.Context;
import android.net.http.X509TrustManagerExtensions;

import java.io.ByteArrayInputStream;
import java.security.GeneralSecurityException;
import java.security.KeyStore;
import java.security.cert.CertificateException;
import java.security.cert.CertificateExpiredException;
import java.security.cert.CertificateFactory;
import java.security.cert.CertificateNotYetValidException;
import java.security.cert.X509Certificate;

import javax.net.ssl.TrustManager;
import javax.net.ssl.TrustManagerFactory;
import javax.net.ssl.X509TrustManager;

/**
 * Lets the Rust side check a server's certificate the way Android does for its own
 * connections, by {@code res/xml/network.xml}: the system's authorities and those the owner of
 * the phone installed. The names are what the crate {@code rustls-platform-verifier} calls; it
 * compares the host name itself.
 */
final class CertificateVerifier {
    private CertificateVerifier() {}

    static VerificationResult verifyCertificateChain(Context context, String server, String method,
            String[] purposes, byte[] revocation, long now, byte[][] encoded) {
        X509Certificate[] chain = new X509Certificate[encoded.length];
        try {
            CertificateFactory factory = CertificateFactory.getInstance("X.509");
            for (int i = 0; i < chain.length; i++) {
                chain[i] = (X509Certificate) factory.generateCertificate(new ByteArrayInputStream(encoded[i]));
            }
        } catch (CertificateException e) {
            return new VerificationResult(VerificationResult.BAD_ENCODING, e);
        }
        X509TrustManagerExtensions system = null;
        try {
            TrustManagerFactory factory = TrustManagerFactory.getInstance(TrustManagerFactory.getDefaultAlgorithm());
            factory.init((KeyStore) null);
            for (TrustManager manager : factory.getTrustManagers()) {
                if (manager instanceof X509TrustManager own) system = new X509TrustManagerExtensions(own);
            }
        } catch (GeneralSecurityException | IllegalArgumentException e) {
            return new VerificationResult(VerificationResult.UNAVAILABLE, e);
        }
        if (system == null) return new VerificationResult(VerificationResult.UNAVAILABLE, null);
        try {
            chain[0].checkValidity();
            system.checkServerTrusted(chain, method, server);
            return new VerificationResult(VerificationResult.OK, null);
        } catch (CertificateExpiredException | CertificateNotYetValidException e) {
            return new VerificationResult(VerificationResult.EXPIRED, e);
        } catch (CertificateException | RuntimeException e) {
            return new VerificationResult(VerificationResult.UNKNOWN, e);
        }
    }
}
