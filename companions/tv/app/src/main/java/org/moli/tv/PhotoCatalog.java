package org.moli.tv;

import java.io.*;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.util.*;

/** A relay publishes this manifest only after every immutable image is verified. */
final class PhotoCatalog {
    static List<String> read(File directory, File manifest) throws IOException {
        if (manifest.exists()) {
            if (manifest.length() > 32768) throw new IOException("Photo feed too large");
            List<String> names = Files.readAllLines(manifest.toPath(), StandardCharsets.UTF_8);
            if (names.isEmpty() || names.size() > 200) throw new IOException("Invalid photo count");
            LinkedHashSet<String> valid = new LinkedHashSet<>();
            for (String name : names) {
                if (!name.matches("google-[a-f0-9]{64}\\.(jpg|png)")) throw new IOException("Invalid photo name");
                File file = new File(directory, name);
                if (!file.isFile() || !file.getCanonicalFile().getParentFile().equals(directory.getCanonicalFile()))
                    throw new IOException("Missing photo");
                valid.add(name);
            }
            return new ArrayList<>(valid);
        }
        List<String> names = new ArrayList<>();
        File[] files = directory.listFiles();
        if (files != null) for (File file : files)
            if (file.isFile() && !file.getName().startsWith("google-") && file.getName().matches("(?i)[a-z0-9_.-]+\\.(jpg|jpeg|png)")) names.add(file.getName());
        Collections.sort(names);
        return names;
    }
}
