package org.moli.tv;

import android.content.Context;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.security.keystore.KeyGenParameterSpec;
import android.security.keystore.KeyProperties;
import android.util.Log;
import org.json.JSONObject;
import java.io.*;
import java.nio.charset.StandardCharsets;
import java.nio.file.*;
import java.security.*;
import java.security.spec.ECGenParameterSpec;
import java.util.concurrent.*;

/** Reference-counted view lifetime, with one writer even across rapid Dream/preview transitions. */
final class PhotoSync implements AutoCloseable {
    private static final String KEY_ALIAS = "moli-photo-sync";
    private static final Object KEY_LOCK = new Object();
    private static final ScheduledExecutorService WORKER = Executors.newSingleThreadScheduledExecutor(task -> {
        Thread thread = new Thread(task, "moli-photo-sync"); thread.setDaemon(true); return thread;
    });
    private static Session shared;
    private final Session session;
    private boolean released;
    private PhotoSync(Session session) { this.session = session; }
    static synchronized PhotoSync acquire(Context context) {
        if (shared == null) {
            shared = new Session(context.getApplicationContext().getFilesDir());
            shared.task = WORKER.scheduleWithFixedDelay(shared::sync, 0, 5, TimeUnit.MINUTES);
        }
        shared.users++; return new PhotoSync(shared);
    }
    @Override public void close() {
        synchronized (PhotoSync.class) {
            if (released) return; released = true;
            if (--session.users != 0) return;
            session.stopped = true;
            session.task.cancel(true);
            PhotoServiceClient client = session.client; if (client != null) client.close();
            if (shared == session) shared = null;
        }
    }
    private static final class Session {
        final File root;
        int users;
        volatile boolean stopped;
        volatile PhotoServiceClient client;
        ScheduledFuture<?> task;
        Session(File root) { this.root = root; }
        void sync() {
            if (stopped) return;
            PhotoServiceClient current = null;
            try {
                PrivateKey key = deviceKey(root);
                if (stopped) return;
                File configFile = new File(root, "photo-service.json");
                if (!configFile.exists()) { status("unconfigured", 0, 0); return; }
                PhotoServiceJson.Config config = PhotoServiceJson.config(configFile);
                current = new PhotoServiceClient(config, key); client = current;
                if (stopped) return;
                PhotoSyncStore.Catalog catalog = current.catalog();
                PhotoSyncStore store = new PhotoSyncStore(root, PhotoSync::validateJpeg);
                int added = store.publish(catalog, current::photo, () -> stopped);
                if (!stopped) status(catalog.files.isEmpty() ? "empty" : "synced", catalog.files.size(), added);
            } catch (Exception error) {
                if (!stopped) {
                    // Exception messages/HTTP bodies may carry private remote values; do not log them.
                    Log.w("MoliPhotoSync", "Sync unavailable: " + error.getClass().getSimpleName());
                    status("unavailable", 0, 0);
                }
            } finally { if (current != null) current.close(); client = null; }
        }
        void status(String state, int count, int added) {
            try {
                byte[] bytes = new JSONObject().put("state", state).put("checkedAt", System.currentTimeMillis())
                        .put("photos", count).put("added", added).toString().getBytes(StandardCharsets.UTF_8);
                publicFile(root, "photo-sync-status.json", bytes);
            } catch (Exception ignored) { /* Diagnostics must never affect the local display. */ }
        }
    }
    /** Explicit shell provisioning does not acquire a view lease or start any network work. */
    static void provisionDeviceKey(File root) throws Exception { deviceKey(root); }
    private static PrivateKey deviceKey(File root) throws Exception {
        // Provisioning and the normal background sync may run together. Never replace an
        // existing identity or race writes to its public DER. This lock never gates the UI.
        synchronized (KEY_LOCK) {
            KeyStore store = KeyStore.getInstance("AndroidKeyStore"); store.load(null);
            if (!store.containsAlias(KEY_ALIAS)) {
                KeyPairGenerator generator = KeyPairGenerator.getInstance(KeyProperties.KEY_ALGORITHM_EC, "AndroidKeyStore");
                generator.initialize(new KeyGenParameterSpec.Builder(KEY_ALIAS, KeyProperties.PURPOSE_SIGN)
                        .setAlgorithmParameterSpec(new ECGenParameterSpec("secp256r1"))
                        .setDigests(KeyProperties.DIGEST_SHA256).setUserAuthenticationRequired(false).build());
                generator.generateKeyPair();
            }
            // SPKI DER is public. The private key stays non-exportable in Android Keystore.
            publicFile(root, "photo-device-public.der", store.getCertificate(KEY_ALIAS).getPublicKey().getEncoded());
            return (PrivateKey)store.getKey(KEY_ALIAS, null);
        }
    }
    private static void publicFile(File root, String name, byte[] bytes) throws IOException {
        File target = new File(root, name), partial = new File(root, name + ".partial");
        for (File file : new File[]{target, partial})
            if (Files.isSymbolicLink(file.toPath()) || !file.getCanonicalFile().getParentFile().equals(root.getCanonicalFile()))
                throw new IOException("Invalid public metadata file");
        try (FileOutputStream out = new FileOutputStream(partial)) { out.write(bytes); out.getFD().sync(); }
        Files.move(partial.toPath(), target.toPath(), StandardCopyOption.ATOMIC_MOVE, StandardCopyOption.REPLACE_EXISTING);
    }
    private static void validateJpeg(File file) throws IOException {
        BitmapFactory.Options bounds = new BitmapFactory.Options(); bounds.inJustDecodeBounds = true;
        BitmapFactory.decodeFile(file.getAbsolutePath(), bounds);
        if (!"image/jpeg".equals(bounds.outMimeType) || bounds.outWidth <= 0 || bounds.outHeight <= 0
                || bounds.outWidth > 2048 || bounds.outHeight > 2048) throw new IOException("Invalid display JPEG");
        BitmapFactory.Options options = new BitmapFactory.Options(); options.inPreferredConfig = Bitmap.Config.RGB_565;
        Bitmap decoded = BitmapFactory.decodeFile(file.getAbsolutePath(), options);
        if (decoded == null) throw new IOException("Unreadable display JPEG");
        decoded.recycle();
    }
}
