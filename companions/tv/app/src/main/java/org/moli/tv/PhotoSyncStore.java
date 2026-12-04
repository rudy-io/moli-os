package org.moli.tv;

import java.io.*;
import java.nio.charset.StandardCharsets;
import java.nio.file.*;
import java.security.MessageDigest;
import java.security.NoSuchAlgorithmException;
import java.util.*;
import java.util.function.BooleanSupplier;
import java.util.function.LongSupplier;

/** Immutable cache files followed by one atomic publication. No old photo is removed. */
final class PhotoSyncStore {
    static final long MAX_FILE = 20L * 1024 * 1024;
    static final long MAX_CACHE = 1024L * 1024 * 1024;
    static final int MAX_FILES = 200;
    static final class Entry {
        final String name, sha256;
        final long size;
        Entry(String name, String sha256, long size) throws IOException {
            if (sha256 == null || !sha256.matches("[a-f0-9]{64}")
                    || !("google-" + sha256 + ".jpg").equals(name) || size <= 0 || size > MAX_FILE)
                throw new IOException("Invalid photo entry");
            this.name = name; this.sha256 = sha256; this.size = size;
        }
    }
    static final class Catalog {
        final String version;
        final List<Entry> files;
        Catalog(String version, List<Entry> entries) throws IOException {
            if (version == null || version.isEmpty() || version.length() > 256
                    || version.chars().anyMatch(Character::isISOControl) || entries.size() > MAX_FILES)
                throw new IOException("Invalid catalog");
            long size = 0; Set<String> names = new HashSet<>();
            for (Entry entry : entries) {
                if (entry == null || !names.add(entry.name)) throw new IOException("Duplicate photo");
                size += entry.size;
                if (size > MAX_CACHE) throw new IOException("Catalog too large");
            }
            this.version = version; this.files = List.copyOf(entries);
        }
    }
    interface Source { InputStream open(Entry entry) throws Exception; }
    interface ImageValidator { void validate(File file) throws IOException; }
    private final File root, directory;
    private final LongSupplier freeSpace;
    private final long quota, reserve;
    private final ImageValidator validator;
    PhotoSyncStore(File root, ImageValidator validator) throws IOException {
        this(root, root::getUsableSpace, MAX_CACHE, MAX_CACHE, validator);
    }
    PhotoSyncStore(File root, LongSupplier freeSpace, long quota, long reserve, ImageValidator validator) throws IOException {
        this.root = root.getCanonicalFile(); this.directory = new File(this.root, "photos");
        if (Files.isSymbolicLink(directory.toPath()) || !directory.getCanonicalFile().getParentFile().equals(this.root))
            throw new IOException("Invalid photo directory");
        if (!directory.isDirectory() && !directory.mkdir()) throw new IOException("Photo directory unavailable");
        this.freeSpace = freeSpace; this.quota = quota; this.reserve = reserve; this.validator = validator;
    }
    int publish(Catalog catalog, Source source, BooleanSupplier cancelled) throws Exception {
        checkCancelled(cancelled);
        // An empty/unselected source never clears the previous local catalog.
        if (catalog.files.isEmpty()) return 0;
        List<Entry> missing = new ArrayList<>(); long required = 0;
        for (Entry entry : catalog.files) {
            checkCancelled(cancelled);
            File file = safeFile(entry.name);
            if (file.exists()) verify(file, entry, cancelled);
            else { missing.add(entry); required += entry.size; }
        }
        File partial = safeFile(".photo-sync.partial");
        // A previous interrupted transfer is bounded and reused; all retained bytes count.
        long retained = cacheBytes() - (partial.exists() ? partial.length() : 0);
        if (retained > quota || required > quota - retained) throw new IOException("Photo cache quota reached");
        ensureSpace(required);
        for (Entry entry : missing) {
            checkCancelled(cancelled); ensureSpace(entry.size);
            try (InputStream in = source.open(entry); FileOutputStream out = new FileOutputStream(partial)) {
                MessageDigest hash = digest(); byte[] buffer = new byte[32768]; long size = 0; int count;
                while ((count = in.read(buffer)) != -1) {
                    checkCancelled(cancelled);
                    if (count > entry.size - size) throw new IOException("Photo exceeds advertised size");
                    ensureSpace(count); out.write(buffer, 0, count); hash.update(buffer, 0, count); size += count;
                }
                if (size != entry.size || !hex(hash.digest()).equals(entry.sha256)) throw new IOException("Photo digest mismatch");
                out.getFD().sync();
            }
            checkCancelled(cancelled); validator.validate(partial); checkCancelled(cancelled);
            File target = safeFile(entry.name);
            if (target.exists()) throw new IOException("Photo appeared during sync");
            Files.move(partial.toPath(), target.toPath(), StandardCopyOption.ATOMIC_MOVE);
        }
        checkCancelled(cancelled);
        StringBuilder text = new StringBuilder();
        for (Entry entry : catalog.files) text.append(entry.name).append('\n');
        File manifest = new File(root, "photo-feed.txt"), pending = new File(root, "photo-feed.sync");
        safeRootFile(manifest); safeRootFile(pending);
        byte[] bytes = text.toString().getBytes(StandardCharsets.UTF_8);
        if (manifest.isFile() && manifest.length() == bytes.length
                && Arrays.equals(Files.readAllBytes(manifest.toPath()), bytes)) return missing.size();
        ensureSpace(bytes.length);
        try (FileOutputStream out = new FileOutputStream(pending)) { out.write(bytes); out.getFD().sync(); }
        checkCancelled(cancelled);
        Files.move(pending.toPath(), manifest.toPath(), StandardCopyOption.ATOMIC_MOVE, StandardCopyOption.REPLACE_EXISTING);
        return missing.size();
    }
    private void safeRootFile(File file) throws IOException {
        if (Files.isSymbolicLink(file.toPath()) || !file.getCanonicalFile().getParentFile().equals(root)
                || (file.exists() && !file.isFile())) throw new IOException("Invalid feed file");
    }
    private File safeFile(String name) throws IOException {
        File file = new File(directory, name);
        if (Files.isSymbolicLink(file.toPath()) || !file.getCanonicalFile().getParentFile().equals(directory)
                || (file.exists() && !file.isFile())) throw new IOException("Invalid cache file");
        return file;
    }
    private long cacheBytes() throws IOException {
        File[] files = directory.listFiles(); if (files == null) throw new IOException("Cannot inspect cache");
        long total = 0;
        for (File file : files) {
            safeFile(file.getName());
            if (file.length() > quota - total) throw new IOException("Photo cache quota reached");
            total += file.length();
        }
        return total;
    }
    private void ensureSpace(long needed) throws IOException {
        long available = freeSpace.getAsLong();
        if (available < reserve || needed > available - reserve) throw new IOException("Insufficient photo storage");
    }
    private void verify(File file, Entry entry, BooleanSupplier cancelled) throws IOException {
        if (file.length() != entry.size) throw new IOException("Existing photo size mismatch");
        MessageDigest hash = digest(); byte[] buffer = new byte[32768]; int count;
        try (InputStream in = new FileInputStream(file)) {
            while ((count = in.read(buffer)) != -1) { checkCancelled(cancelled); hash.update(buffer, 0, count); }
        }
        if (!hex(hash.digest()).equals(entry.sha256)) throw new IOException("Existing photo digest mismatch");
        validator.validate(file);
    }
    private static void checkCancelled(BooleanSupplier cancelled) throws InterruptedIOException {
        if (cancelled.getAsBoolean() || Thread.currentThread().isInterrupted()) throw new InterruptedIOException("Photo sync stopped");
    }
    static String sha256(byte[] bytes) { return hex(digest().digest(bytes)); }
    static MessageDigest digest() {
        try { return MessageDigest.getInstance("SHA-256"); }
        catch (NoSuchAlgorithmException impossible) { throw new IllegalStateException(impossible); }
    }
    private static String hex(byte[] bytes) {
        char[] chars = new char[bytes.length * 2]; char[] digits = "0123456789abcdef".toCharArray();
        for (int i = 0; i < bytes.length; i++) { chars[i * 2] = digits[(bytes[i] & 255) >>> 4]; chars[i * 2 + 1] = digits[bytes[i] & 15]; }
        return new String(chars);
    }
}
