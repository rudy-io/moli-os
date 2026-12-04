package org.moli.tv;
import java.io.*;
import java.nio.file.*;
import java.util.*;

public class PhotoCatalogTest {
    public static void main(String[] args) throws Exception {
        Path dir = Files.createTempDirectory(Path.of(args[0]), "photo-feed-");
        File manifest = dir.resolve("feed.txt").toFile();
        Files.writeString(dir.resolve("example.jpg"), "old");
        if (!PhotoCatalog.read(dir.toFile(), manifest).equals(List.of("example.jpg"))) throw new AssertionError("legacy");
        String name = "google-" + "a".repeat(64) + ".jpg";
        Files.writeString(dir.resolve(name), "new");
        if (!PhotoCatalog.read(dir.toFile(), manifest).equals(List.of("example.jpg"))) throw new AssertionError("unpublished relay image visible");
        Files.writeString(manifest.toPath(), name + "\n");
        if (!PhotoCatalog.read(dir.toFile(), manifest).equals(List.of(name))) throw new AssertionError("manifest excludes previews");
        for (String bad : List.of("../outside.jpg", "example.jpg", "google-" + "b".repeat(64) + ".jpg", "")) {
            Files.writeString(manifest.toPath(), bad);
            try { PhotoCatalog.read(dir.toFile(), manifest); throw new AssertionError("accepted " + bad); }
            catch (IOException expected) {}
        }
        System.out.println("7 photo feed controls passed");
    }
}
