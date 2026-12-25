package org.rustls.platformverifier;

/** What {@link CertificateVerifier} found. The Rust side reads both fields by name. */
final class VerificationResult {
    static final int OK = 0, UNAVAILABLE = 1, EXPIRED = 2, UNKNOWN = 3, BAD_ENCODING = 5;

    final int code;
    final String message;

    VerificationResult(int code, Throwable why) {
        this.code = code;
        message = String.valueOf(why);
    }
}
