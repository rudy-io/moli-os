package org.moli.tv;

import org.json.JSONArray;
import org.json.JSONObject;
import java.util.*;

/** Native allowlist. No raw bus object, transcript or media address reaches JS. */
final class VoiceEvents {
    private final String device;
    private final Set<String> outputs = new HashSet<>();
    VoiceEvents(JSONObject config) throws Exception {
        if (config == null) { device = null; return; }
        device = identifier(config.opt("device"));
        JSONArray list = config.getJSONArray("outputs");
        if (list.length() > 8) throw new IllegalArgumentException("Too many voice outputs");
        for (int i = 0; i < list.length(); i++) outputs.add(identifier(list.get(i)));
    }
    boolean enabled() { return device != null; }
    private static String identifier(Object value) {
        if (!(value instanceof String) || !((String)value).matches("[A-Za-z0-9_.:@-]{1,160}"))
            throw new IllegalArgumentException("Invalid voice identifier");
        return (String)value;
    }
    private static boolean integer(Object value, long min, long max) {
        if (!(value instanceof Number)) return false;
        double n = ((Number)value).doubleValue();
        return Double.isFinite(n) && n >= min && n <= max && n == Math.rint(n);
    }
    private static JSONObject timed(String type, long now, long elapsed) throws Exception {
        return new JSONObject().put("type", type).put("received_at_ms", now).put("received_elapsed_ms", elapsed);
    }
    JSONObject connection(boolean connected, long now, long elapsed) throws Exception {
        return enabled() ? timed("voice_connection", now, elapsed).put("connected", connected) : null;
    }
    JSONObject event(JSONObject event, long now, long elapsed) throws Exception {
        if (!enabled()) return null;
        String type = event.optString("type");
        if (type.equals("availability") && device.equals(event.optString("device")) && event.opt("online") instanceof Boolean)
            return connection(event.getBoolean("online"), now, elapsed);
        if (type.equals("device_removed") && device.equals(event.optString("device"))) return connection(false, now, elapsed);
        if (type.equals("state") && (device + "/state").equals(event.optString("point"))) {
            String value = event.optString("value");
            if (!Set.of("idle", "listening", "thinking", "speaking").contains(value) || !fresh(event.opt("ts"), now)) return null;
            return timed("voice_state", now, elapsed).put("state", value).put("ts", event.getLong("ts"));
        }
        if (!type.equals("voice_visual") || !outputs.contains(event.optString("device")) || !fresh(event.opt("ts"), now)) return null;
        String clip = event.optString("clip"), phase = event.optString("phase");
        if (!clip.matches("[A-Za-z0-9_-]{1,96}") || !Set.of("audio", "playing", "stopped").contains(phase)
                || !integer(event.opt("offset_ms"), 0, 120_000) || !integer(event.opt("step_ms"), 40, 40)
                || !(event.opt("complete") instanceof Boolean)) return null;
        JSONArray levels = event.optJSONArray("levels");
        if (levels == null || levels.length() > 256 || event.getLong("offset_ms") + levels.length() * 40L > 120_000
                || (!phase.equals("audio") && levels.length() != 0)) return null;
        JSONArray safeLevels = new JSONArray();
        for (int i = 0; i < levels.length(); i++) {
            if (!integer(levels.opt(i), 0, 255)) return null;
            safeLevels.put(levels.getInt(i));
        }
        return timed(type, now, elapsed).put("device", event.getString("device")).put("clip", clip).put("phase", phase)
                .put("ts", event.getLong("ts")).put("offset_ms", event.getLong("offset_ms")).put("step_ms", 40)
                .put("levels", safeLevels).put("complete", event.getBoolean("complete"));
    }
    private static boolean fresh(Object ts, long now) { return integer(ts, Math.max(0, now - 30_000), now + 30_000); }
    List<JSONObject> snapshot(JSONObject snapshot, long now, long elapsed) throws Exception {
        if (!enabled()) return List.of();
        JSONArray devices = snapshot.optJSONArray("devices");
        if (devices == null) return List.of();
        for (int i = 0; i < devices.length(); i++) {
            JSONObject entry = devices.optJSONObject(i);
            if (entry == null || !device.equals(entry.optString("id"))) continue;
            boolean online = Boolean.TRUE.equals(entry.opt("online"));
            JSONObject safe = null, states = entry.optJSONObject("state");
            JSONObject sample = states == null ? null : states.optJSONObject("state");
            // Snapshot samples are retained by the server. Never revive an old utterance.
            if (online && sample != null && integer(sample.opt("ts"), now - 5_000, now + 5_000))
                safe = event(new JSONObject().put("type", "state").put("point", device + "/state")
                        .put("value", sample.opt("value")).put("ts", sample.opt("ts")), now, elapsed);
            // This is local cleanup, not a server state: never fabricate a server-clock fence.
            if (safe == null) safe = timed("voice_reset", now, elapsed);
            return List.of(connection(online, now, elapsed), safe);
        }
        return List.of(connection(false, now, elapsed));
    }
}
