package org.moli.tv;

import java.io.*;
import java.net.URL;
import java.security.*;
import java.util.Base64;
import java.util.concurrent.*;
import java.util.concurrent.atomic.AtomicReference;
import javax.net.ssl.*;

/** Signed GET-only HTTPS client with a private pinned trust store and bounded requests. */
final class PhotoServiceClient implements AutoCloseable {
    private static final SecureRandom RANDOM = new SecureRandom();
    private static final ScheduledExecutorService DEADLINES = Executors.newSingleThreadScheduledExecutor(task -> {
        Thread thread = new Thread(task, "moli-photo-deadlines"); thread.setDaemon(true); return thread;
    });
    private final PhotoServiceJson.Config config;
    private final PrivateKey privateKey;
    private final SSLSocketFactory sockets;
    private final AtomicReference<HttpsURLConnection> active = new AtomicReference<>();
    private volatile boolean closed;
    PhotoServiceClient(PhotoServiceJson.Config config, PrivateKey privateKey) throws GeneralSecurityException {
        this.config = config; this.privateKey = privateKey;
        SSLContext tls = SSLContext.getInstance("TLS");
        tls.init(null, new TrustManager[]{PhotoServiceSecurity.pinnedTrust(config.certificateSha256)}, RANDOM);
        sockets = tls.getSocketFactory();
    }
    PhotoSyncStore.Catalog catalog() throws Exception {
        try (InputStream in = get("/tv/catalog", "application/json", PhotoServiceJson.MAX_CATALOG_BYTES)) {
            return PhotoServiceJson.catalog(in);
        }
    }
    InputStream photo(PhotoSyncStore.Entry entry) throws Exception { return get("/tv/photos/" + entry.name, "image/jpeg", entry.size); }
    private InputStream get(String path, String contentType, long maximum) throws Exception {
        if (closed || Thread.currentThread().isInterrupted()) throw new InterruptedIOException("Photo sync stopped");
        byte[] nonceBytes = new byte[16]; RANDOM.nextBytes(nonceBytes);
        String timestamp = Long.toString(System.currentTimeMillis() / 1000);
        String nonce = Base64.getUrlEncoder().withoutPadding().encodeToString(nonceBytes);
        Signature signer = Signature.getInstance("SHA256withECDSA"); signer.initSign(privateKey);
        signer.update(PhotoServiceSecurity.signaturePayload(path, timestamp, nonce));
        String signature = Base64.getEncoder().encodeToString(signer.sign());
        HttpsURLConnection connection = (HttpsURLConnection)new URL(config.baseUrl + path).openConnection();
        connection.setSSLSocketFactory(sockets);
        // Keep Android's RFC 2818 hostname/IP verification. The pin never replaces it.
        connection.setConnectTimeout(10000); connection.setReadTimeout(10000); connection.setUseCaches(false);
        connection.setInstanceFollowRedirects(false); connection.setRequestMethod("GET");
        connection.setRequestProperty("Accept", contentType); connection.setRequestProperty("Accept-Encoding", "identity");
        connection.setRequestProperty("X-Moli-Timestamp", timestamp); connection.setRequestProperty("X-Moli-Nonce", nonce);
        connection.setRequestProperty("X-Moli-Signature", signature);
        if (!active.compareAndSet(null, connection)) { connection.disconnect(); throw new IOException("Concurrent photo request"); }
        long expiresAt = System.nanoTime() + TimeUnit.SECONDS.toNanos(30);
        ScheduledFuture<?> deadline = DEADLINES.schedule(connection::disconnect, 30, TimeUnit.SECONDS);
        boolean handedOff = false;
        try {
            if (closed || Thread.currentThread().isInterrupted()) throw new InterruptedIOException("Photo sync stopped");
            if (connection.getResponseCode() != 200) throw new IOException("Photo service unavailable");
            String actualType = connection.getContentType();
            if (actualType == null || !actualType.split(";", 2)[0].trim().equalsIgnoreCase(contentType)
                    || connection.getContentLengthLong() > maximum) throw new IOException("Invalid photo response");
            String encoding = connection.getContentEncoding();
            if (encoding != null && !encoding.equalsIgnoreCase("identity")) throw new IOException("Encoded photo response refused");
            InputStream input = connection.getInputStream();
            handedOff = true;
            return new FilterInputStream(input) {
                private long received;
                private boolean released;
                @Override public int read() throws IOException {
                    byte[] one = new byte[1]; int count = read(one, 0, 1); return count == -1 ? -1 : one[0] & 255;
                }
                @Override public int read(byte[] buffer, int offset, int length) throws IOException {
                    if (closed || Thread.currentThread().isInterrupted() || System.nanoTime() >= expiresAt)
                        throw new InterruptedIOException("Photo request stopped");
                    int count = in.read(buffer, offset, length);
                    if (System.nanoTime() >= expiresAt) throw new InterruptedIOException("Photo request timed out");
                    if (count > maximum - received) throw new IOException("Photo response too large");
                    if (count > 0) received += count;
                    return count;
                }
                @Override public void close() throws IOException {
                    if (released) return; released = true;
                    try { super.close(); } finally { deadline.cancel(false); active.compareAndSet(connection, null); connection.disconnect(); }
                }
            };
        } finally {
            if (!handedOff) { deadline.cancel(false); active.compareAndSet(connection, null); connection.disconnect(); }
        }
    }
    @Override public void close() {
        closed = true; HttpsURLConnection connection = active.get();
        // Android's disconnect may block; never run it on the UI thread.
        if (connection != null) DEADLINES.execute(connection::disconnect);
    }
}
