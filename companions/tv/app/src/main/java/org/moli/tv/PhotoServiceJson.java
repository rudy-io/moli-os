package org.moli.tv;

import android.util.JsonReader;
import android.util.JsonToken;
import java.io.*;
import java.nio.ByteBuffer;
import java.nio.charset.CodingErrorAction;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.util.*;

/** Strict, bounded protocol reader. No coercion, duplicate fields, or trailing JSON. */
final class PhotoServiceJson {
    static final int MAX_CATALOG_BYTES = 65536;
    static final class Config {
        final String baseUrl, certificateSha256, manageUrl;
        Config(String baseUrl, String certificateSha256, String manageUrl) {
            PhotoServiceSecurity.validateConfig(baseUrl, certificateSha256, manageUrl);
            this.baseUrl = baseUrl; this.certificateSha256 = certificateSha256; this.manageUrl = manageUrl;
        }
    }
    static Config config(File file) throws IOException {
        if (Files.isSymbolicLink(file.toPath()) || !file.isFile() || file.length() > 8192) throw new IOException("Invalid photo config");
        try (InputStream input = new FileInputStream(file); JsonReader in = reader(bounded(input, 8192))) {
            String base = null, pin = null, manage = null; Set<String> seen = new HashSet<>();
            in.beginObject();
            while (in.hasNext()) {
                String field = unique(in, seen);
                switch (field) {
                    case "baseUrl": base = string(in); break;
                    case "certificateSha256": pin = string(in); break;
                    case "manageUrl": manage = string(in); break;
                    default: throw new IOException("Unknown photo config field");
                }
            }
            in.endObject(); end(in);
            return new Config(base, pin, manage);
        } catch (IllegalArgumentException | IllegalStateException invalid) { throw new IOException("Invalid photo config", invalid); }
    }
    static PhotoSyncStore.Catalog catalog(InputStream input) throws IOException {
        try (JsonReader in = reader(bounded(input, MAX_CATALOG_BYTES))) {
            String version = null; List<PhotoSyncStore.Entry> files = null; Set<String> seen = new HashSet<>();
            in.beginObject();
            while (in.hasNext()) {
                switch (unique(in, seen)) {
                    case "version": version = string(in); break;
                    case "files":
                        files = new ArrayList<>(); in.beginArray();
                        while (in.hasNext()) {
                            if (files.size() == PhotoSyncStore.MAX_FILES) throw new IOException("Too many photos");
                            files.add(entry(in));
                        }
                        in.endArray(); break;
                    default: throw new IOException("Unknown catalog field");
                }
            }
            in.endObject(); end(in);
            if (files == null) throw new IOException("Missing photo list");
            return new PhotoSyncStore.Catalog(version, files);
        } catch (IllegalArgumentException | IllegalStateException invalid) { throw new IOException("Invalid photo catalog", invalid); }
    }
    private static PhotoSyncStore.Entry entry(JsonReader in) throws IOException {
        String name = null, sha = null; long size = 0; Set<String> seen = new HashSet<>();
        in.beginObject();
        while (in.hasNext()) {
            switch (unique(in, seen)) {
                case "name": name = string(in); break;
                case "sha256": sha = string(in); break;
                case "size":
                    if (in.peek() != JsonToken.NUMBER) throw new IOException("Expected photo size integer");
                    String raw = in.nextString();
                    if (!raw.matches("[1-9][0-9]{0,8}")) throw new IOException("Invalid photo size");
                    size = Long.parseLong(raw); break;
                default: throw new IOException("Unknown photo field");
            }
        }
        in.endObject(); return new PhotoSyncStore.Entry(name, sha, size);
    }
    private static String unique(JsonReader in, Set<String> seen) throws IOException {
        String field = in.nextName();
        if (!seen.add(field)) throw new IOException("Duplicate JSON field");
        return field;
    }
    private static String string(JsonReader in) throws IOException {
        if (in.peek() != JsonToken.STRING) throw new IOException("Expected JSON string");
        return in.nextString();
    }
    private static void end(JsonReader in) throws IOException {
        if (in.peek() != JsonToken.END_DOCUMENT) throw new IOException("Trailing JSON");
    }
    private static JsonReader reader(byte[] bytes) throws IOException {
        String text = StandardCharsets.UTF_8.newDecoder().onMalformedInput(CodingErrorAction.REPORT)
                .onUnmappableCharacter(CodingErrorAction.REPORT).decode(ByteBuffer.wrap(bytes)).toString();
        JsonReader reader = new JsonReader(new StringReader(text)); reader.setLenient(false); return reader;
    }
    private static byte[] bounded(InputStream in, int maximum) throws IOException {
        try (ByteArrayOutputStream out = new ByteArrayOutputStream()) {
            byte[] buffer = new byte[4096]; int count;
            while ((count = in.read(buffer)) != -1) {
                if (Thread.currentThread().isInterrupted()) throw new InterruptedIOException("Photo sync stopped");
                if (count > maximum - out.size()) throw new IOException("Photo JSON too large");
                out.write(buffer, 0, count);
            }
            return out.toByteArray();
        }
    }
}
