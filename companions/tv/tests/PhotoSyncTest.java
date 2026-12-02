package org.moli.tv;

import java.io.*;
import java.nio.charset.StandardCharsets;
import java.nio.file.*;
import java.security.*;
import java.security.spec.ECGenParameterSpec;
import java.security.cert.*;
import java.math.BigInteger;
import java.util.*;
import java.util.concurrent.atomic.AtomicInteger;

/** Host-side transaction/security checks; all test files remain beneath out/tests. */
public final class PhotoSyncTest {
    private static int checks;
    private static final byte[] A = "jpeg-one".getBytes(StandardCharsets.UTF_8);
    private static final byte[] B = "jpeg-two".getBytes(StandardCharsets.UTF_8);
    private interface Throwing { void run() throws Exception; }
    private static void reject(Throwing run) throws Exception {
        try { run.run(); } catch (IOException | IllegalArgumentException | CertificateException expected) { checks++; return; }
        throw new AssertionError("Unsafe input accepted");
    }
    private static void check(boolean value, String message) { if (!value) throw new AssertionError(message); checks++; }
    private static PhotoSyncStore.Entry entry(byte[] data) throws Exception {
        String sha = PhotoSyncStore.sha256(data);
        return new PhotoSyncStore.Entry("google-" + sha + ".jpg", sha, data.length);
    }
    private static PhotoSyncStore.Catalog catalog(PhotoSyncStore.Entry... entries) throws Exception {
        return new PhotoSyncStore.Catalog("v1", List.of(entries));
    }
    public static void main(String[] args) throws Exception {
        PhotoSyncStore.Entry a = entry(A), b = entry(B);
        reject(() -> new PhotoSyncStore.Entry("../outside.jpg", a.sha256, A.length));
        reject(() -> new PhotoSyncStore.Entry(a.name, b.sha256, A.length));
        reject(() -> new PhotoSyncStore.Entry(a.name, a.sha256.toUpperCase(Locale.ROOT), A.length));
        reject(() -> new PhotoSyncStore.Entry(a.name, a.sha256, 0));
        reject(() -> new PhotoSyncStore.Entry(a.name, a.sha256, PhotoSyncStore.MAX_FILE + 1));
        reject(() -> catalog(a, a));
        reject(() -> new PhotoSyncStore.Catalog("", List.of(a)));
        reject(() -> new PhotoSyncStore.Catalog("v", Collections.nCopies(201, a)));
        List<PhotoSyncStore.Entry> large = new ArrayList<>();
        for (int i = 0; i < 52; i++) {
            String sha = String.format(Locale.ROOT, "%064x", i);
            large.add(new PhotoSyncStore.Entry("google-" + sha + ".jpg", sha, PhotoSyncStore.MAX_FILE));
        }
        reject(() -> new PhotoSyncStore.Catalog("v", large));
        PhotoServiceSecurity.validateConfig("https://192.0.2.2:8792", "a".repeat(64), "https://home.example/tv-photos/"); checks++;
        for (String base : List.of("http://home", "https://user:secret@home", "https://home/", "https://home/tv", "https://home?token=x", "https://home#x", "https://home:0", "https://home:65536"))
            reject(() -> PhotoServiceSecurity.validateConfig(base, "a".repeat(64), "https://home/manage"));
        reject(() -> PhotoServiceSecurity.validateConfig("https://home", "x".repeat(64), "https://home/manage"));
        reject(() -> PhotoServiceSecurity.validateConfig("https://home", "a".repeat(64), "https://user:secret@home/manage"));
        reject(() -> PhotoServiceSecurity.signaturePayload("/tv/catalog?x=y", "123", "a".repeat(22)));
        KeyPairGenerator keys = KeyPairGenerator.getInstance("EC"); keys.initialize(new ECGenParameterSpec("secp256r1"));
        KeyPair pair = keys.generateKeyPair();
        byte[] payload = PhotoServiceSecurity.signaturePayload("/tv/catalog", "1795712345", "0123456789abcdefghijkl");
        check(new String(payload, StandardCharsets.UTF_8).equals("GET\n/tv/catalog\n1795712345\n0123456789abcdefghijkl"), "signed bytes changed");
        Signature signature = Signature.getInstance("SHA256withECDSA"); signature.initSign(pair.getPrivate()); signature.update(payload);
        byte[] signed = signature.sign(); signature.initVerify(pair.getPublic()); signature.update(payload);
        check(signature.verify(signed), "P256 DER signature does not verify");
        var trust = PhotoServiceSecurity.pinnedTrust(PhotoSyncStore.sha256(A));
        trust.checkServerTrusted(new X509Certificate[]{new TestCertificate(A, false)}, "EC"); checks++;
        reject(() -> trust.checkServerTrusted(new X509Certificate[]{new TestCertificate(B, false)}, "EC"));
        reject(() -> trust.checkServerTrusted(new X509Certificate[]{new TestCertificate(A, true)}, "EC"));
        reject(() -> trust.checkServerTrusted(new X509Certificate[0], "EC"));
        reject(() -> trust.checkServerTrusted(null, "EC"));
        reject(() -> trust.checkClientTrusted(new X509Certificate[]{new TestCertificate(A, false)}, "EC"));

        Path root = Files.createTempDirectory(Path.of(args[0]), "photo-sync-");
        Path photos = Files.createDirectories(root.resolve("photos"));
        Path manifest = root.resolve("photo-feed.txt");
        Files.writeString(photos.resolve("example.jpg"), "legacy");
        AtomicInteger requests = new AtomicInteger();
        PhotoSyncStore store = new PhotoSyncStore(root.toFile(), () -> Long.MAX_VALUE, 1_048_576, 0,
                file -> { if (file.length() == 0) throw new IOException("Invalid image"); });
        store.publish(catalog(a), e -> { requests.incrementAndGet(); return new ByteArrayInputStream(A); }, () -> false);
        check(Files.readString(manifest).equals(a.name + "\n"), "initial publication");
        check(Files.readString(photos.resolve("example.jpg")).equals("legacy"), "legacy file changed");
        store.publish(catalog(a), e -> { throw new AssertionError("Downloaded cached file"); }, () -> false);
        check(requests.get() == 1, "cached file not reused");
        String old = Files.readString(manifest);
        reject(() -> store.publish(catalog(a, b), e -> new ByteArrayInputStream(A), () -> false));
        check(Files.readString(manifest).equals(old), "hash mismatch replaced manifest");
        reject(() -> store.publish(catalog(a, b), e -> new ByteArrayInputStream(Arrays.copyOf(B, B.length - 1)), () -> false));
        check(Files.readString(manifest).equals(old), "short transfer replaced manifest");
        reject(() -> store.publish(catalog(a, b), e -> new ByteArrayInputStream(Arrays.copyOf(B, B.length + 1)), () -> false));
        check(Files.readString(manifest).equals(old), "oversized transfer replaced manifest");
        reject(() -> store.publish(catalog(a, b), e -> { throw new IOException("offline"); }, () -> false));
        check(Files.readString(manifest).equals(old), "offline replaced manifest");
        reject(() -> store.publish(catalog(a, b), e -> new ByteArrayInputStream(B), () -> true));
        check(Files.readString(manifest).equals(old), "cancel replaced manifest");
        store.publish(catalog(), e -> { throw new AssertionError("empty downloads"); }, () -> false);
        check(Files.readString(manifest).equals(old), "empty source cleared photos");
        PhotoSyncStore full = new PhotoSyncStore(root.toFile(), () -> Long.MAX_VALUE, 1, 0, file -> {});
        reject(() -> full.publish(catalog(a, b), e -> { throw new AssertionError("quota checked after download"); }, () -> false));
        PhotoSyncStore lowDisk = new PhotoSyncStore(root.toFile(), () -> 5, 1_048_576, 10, file -> {});
        reject(() -> lowDisk.publish(catalog(a, b), e -> { throw new AssertionError("disk checked after download"); }, () -> false));
        PhotoSyncStore invalidImage = new PhotoSyncStore(root.toFile(), () -> Long.MAX_VALUE, 1_048_576, 0, file -> { throw new IOException("bad JPEG"); });
        reject(() -> invalidImage.publish(catalog(a, b), e -> new ByteArrayInputStream(B), () -> false));
        check(Files.readString(manifest).equals(old), "invalid image replaced manifest");
        PhotoSyncStore.Entry c = entry("jpeg-three".getBytes(StandardCharsets.UTF_8));
        reject(() -> store.publish(catalog(b, c), e -> {
            if (e.name.equals(b.name)) return new ByteArrayInputStream(B);
            throw new IOException("Second transfer failed");
        }, () -> false));
        check(Files.exists(photos.resolve(b.name)) && Files.readString(manifest).equals(old), "partial batch became visible");
        check(PhotoCatalog.read(photos.toFile(), manifest.toFile()).equals(List.of(a.name)), "unpublished cached photo leaked into feed");
        store.publish(catalog(b, a), e -> new ByteArrayInputStream(B), () -> false);
        check(Files.readString(manifest).equals(b.name + "\n" + a.name + "\n"), "ordered complete publication");
        check(PhotoCatalog.read(photos.toFile(), manifest.toFile()).equals(List.of(b.name, a.name)), "PhotoCatalog compatibility");
        Files.write(photos.resolve(a.name), B);
        reject(() -> store.publish(catalog(a), e -> { throw new AssertionError("corrupt existing file overwritten"); }, () -> false));
        check(Files.readAllBytes(photos.resolve(a.name))[0] == B[0], "existing corruption overwritten");
        check(Files.readString(manifest).equals(b.name + "\n" + a.name + "\n"), "cache corruption replaced manifest");
        System.out.println(checks + " photo sync controls passed");
    }
    /** Deterministic certificate object, exercising pin + validity decisions without test private keys. */
    @SuppressWarnings("deprecation")
    private static final class TestCertificate extends X509Certificate {
        private final byte[] der; private final boolean expired;
        TestCertificate(byte[] der, boolean expired) { this.der = der; this.expired = expired; }
        public void checkValidity() throws CertificateExpiredException { if (expired) throw new CertificateExpiredException(); }
        public void checkValidity(Date date) throws CertificateExpiredException { checkValidity(); }
        public byte[] getEncoded() { return der.clone(); }
        public int getVersion() { return 3; }
        public BigInteger getSerialNumber() { return BigInteger.ONE; }
        public Principal getIssuerDN() { return () -> "CN=test"; }
        public Principal getSubjectDN() { return () -> "CN=test"; }
        public Date getNotBefore() { return new Date(0); }
        public Date getNotAfter() { return new Date(Long.MAX_VALUE); }
        public byte[] getTBSCertificate() { return der.clone(); }
        public byte[] getSignature() { return new byte[0]; }
        public String getSigAlgName() { return "SHA256withECDSA"; }
        public String getSigAlgOID() { return "1.2.840.10045.4.3.2"; }
        public byte[] getSigAlgParams() { return null; }
        public boolean[] getIssuerUniqueID() { return null; }
        public boolean[] getSubjectUniqueID() { return null; }
        public boolean[] getKeyUsage() { return null; }
        public int getBasicConstraints() { return -1; }
        public void verify(PublicKey key) {}
        public void verify(PublicKey key, String provider) {}
        public String toString() { return "Test certificate"; }
        public PublicKey getPublicKey() { return null; }
        public Set<String> getCriticalExtensionOIDs() { return null; }
        public Set<String> getNonCriticalExtensionOIDs() { return null; }
        public byte[] getExtensionValue(String oid) { return null; }
        public boolean hasUnsupportedCriticalExtension() { return false; }
    }
}
