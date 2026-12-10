package org.moli.tv;

import java.io.*;
import java.nio.charset.StandardCharsets;
import java.util.function.BooleanSupplier;
import java.util.function.Consumer;

/** Byte-bounded SSE framing, including multi-line data and oversized-frame recovery. */
final class SseFrames {
    static final int SNAPSHOT_LIMIT = 2_097_152, EVENT_LIMIT = 65_536;
    static final class Frame {
        final String event, data;
        Frame(String event, String data) { this.event = event; this.data = data; }
    }
    static void read(InputStream input, BooleanSupplier closed, Consumer<Frame> receiver) throws IOException {
        BufferedInputStream in = new BufferedInputStream(input, 16_384);
        ByteArrayOutputStream row = new ByteArrayOutputStream();
        String event = ""; StringBuilder data = new StringBuilder();
        int frameBytes = 0, lineBytes = 0, value; boolean oversized = false, onlyCr = true;
        while (!closed.getAsBoolean() && (value = in.read()) != -1) {
            if (frameBytes < SNAPSHOT_LIMIT) frameBytes++;
            else oversized = true;
            if (value != '\n') {
                if(lineBytes<2)lineBytes++;
                if(value != '\r') onlyCr = false;
                if (!oversized && value != '\r') row.write(value);
                continue;
            }
            if (lineBytes == 0 || (lineBytes == 1 && onlyCr)) {
                if (!oversized && data.length()>0 && (event.equals("event") || event.equals("snapshot"))) receiver.accept(new Frame(event, data.toString()));
                event = ""; data.setLength(0); frameBytes = 0; oversized = false;
            } else if (!oversized) {
                String line = row.toString(StandardCharsets.UTF_8);
                if (line.startsWith("event:")) event = line.substring(6).trim();
                else if (line.startsWith("data:")) {
                    if (data.length()>0) data.append('\n');
                    data.append(line.substring(line.startsWith("data: ") ? 6 : 5));
                }
                if (!event.equals("snapshot") && frameBytes > EVENT_LIMIT) oversized = true;
            }
            row.reset(); lineBytes = 0; onlyCr = true;
        }
    }
}
