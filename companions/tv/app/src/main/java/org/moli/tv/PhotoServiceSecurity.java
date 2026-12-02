package org.moli.tv;

import java.net.URI;
import java.nio.charset.StandardCharsets;
import java.security.cert.CertificateException;
import java.security.cert.X509Certificate;
import javax.net.ssl.X509TrustManager;

/** Only public configuration and a per-client trust policy; no process-global TLS changes. */
final class PhotoServiceSecurity {
    private PhotoServiceSecurity() {}
    static void validateConfig(String baseUrl, String pin, String manageUrl) {
        URI base = https(baseUrl), manage = https(manageUrl);
        if (!base.getRawPath().isEmpty() || base.getRawQuery() != null || base.getRawFragment() != null
                || pin == null || !pin.matches("[a-fA-F0-9]{64}") || manage.getRawFragment() != null || manage.getRawQuery() != null)
            throw new IllegalArgumentException("Invalid public photo service configuration");
    }
    private static URI https(String value) {
        if (value == null || value.length() > 2048) throw new IllegalArgumentException("Invalid photo URL");
        URI uri = URI.create(value);
        if (!"https".equals(uri.getScheme()) || uri.getHost() == null || uri.getRawUserInfo() != null
                || uri.getPort() == 0 || uri.getPort() > 65535 || uri.getRawPath() == null)
            throw new IllegalArgumentException("Expected credential-free HTTPS URL");
        return uri;
    }
    static byte[] signaturePayload(String path, String timestamp, String nonce) {
        if (!("/tv/catalog".equals(path) || path.matches("/tv/photos/google-[a-f0-9]{64}\\.jpg"))
                || !timestamp.matches("[0-9]{1,12}") || !nonce.matches("[A-Za-z0-9_-]{22}"))
            throw new IllegalArgumentException("Invalid signed request");
        return ("GET\n" + path + "\n" + timestamp + "\n" + nonce).getBytes(StandardCharsets.UTF_8);
    }
    static X509TrustManager pinnedTrust(String expectedSha256) {
        if (expectedSha256 == null || !expectedSha256.matches("[a-fA-F0-9]{64}")) throw new IllegalArgumentException("Invalid certificate pin");
        return new X509TrustManager() {
            @Override public X509Certificate[] getAcceptedIssuers() { return new X509Certificate[0]; }
            @Override public void checkClientTrusted(X509Certificate[] chain, String authType) throws CertificateException {
                throw new CertificateException("Client certificates unsupported");
            }
            @Override public void checkServerTrusted(X509Certificate[] chain, String authType) throws CertificateException {
                if (chain == null || chain.length == 0 || chain[0] == null) throw new CertificateException("Missing server certificate");
                chain[0].checkValidity();
                if (!PhotoSyncStore.sha256(chain[0].getEncoded()).equalsIgnoreCase(expectedSha256))
                    throw new CertificateException("Photo certificate pin mismatch");
            }
        };
    }
}
