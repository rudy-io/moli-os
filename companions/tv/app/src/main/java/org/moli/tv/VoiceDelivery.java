package org.moli.tv;

import org.json.JSONObject;
import java.util.*;

/** Bounded mailbox between the SSE worker and the single WebView UI task. */
final class VoiceDelivery {
    static final int MAX_PENDING = 32;
    private final ArrayDeque<JSONObject> pending = new ArrayDeque<>();
    private JSONObject state, connection, appearance;
    private boolean ready, closed;
    synchronized boolean offer(JSONObject value) {
        if (closed || value == null) return false;
        String type = value.optString("type");
        if (type.equals("mascot_appearance")) appearance = value;
        if (type.equals("mascot_reset")) pending.removeIf(old -> old.optString("type").equals("mascot_action"));
        if (connection != null && !connection.optBoolean("connected")
                && (type.equals("voice_visual") || (type.equals("voice_state") && !value.optString("state").equals("idle")))) return false;
        if (type.equals("voice_state") || type.equals("voice_reset")) state = value;
        if (type.equals("voice_reset")) pending.removeIf(old -> old.optString("type").startsWith("voice_") && !old.optString("type").equals("voice_connection"));
        if (type.equals("voice_connection")) {
            connection = value;
            if (!value.optBoolean("connected")) { state = null; pending.removeIf(old -> old.optString("type").startsWith("voice_")); }
        }
        if (!ready) return false;
        if (!type.equals("voice_visual")) pending.removeIf(old -> type.equals(old.optString("type")));
        // Duplicate envelopes can be replaced; distinct chunks retain their order.
        else if (value.optString("phase").equals("audio")) pending.removeIf(old ->
                "audio".equals(old.optString("phase")) && value.optString("device").equals(old.optString("device"))
                        && value.optString("clip").equals(old.optString("clip")) && value.optLong("offset_ms") == old.optLong("offset_ms"));
        if (pending.size() >= MAX_PENDING) {
            // Prefer dropping an old envelope over a stop/disconnect control message.
            Iterator<JSONObject> iterator = pending.iterator();
            boolean removed = false;
            while (iterator.hasNext()) if ("audio".equals(iterator.next().optString("phase"))) { iterator.remove(); removed = true; break; }
            if (!removed) pending.removeFirst();
        }
        pending.addLast(value);
        return true;
    }
    synchronized void ready(long now) {
        if (closed || ready) return;
        ready = true;
        if (appearance != null) pending.addLast(appearance);
        if (connection != null) pending.addLast(connection);
        if (state != null && now - state.optLong("received_at_ms") <= 5_000) pending.addLast(state);
    }
    synchronized List<JSONObject> take() {
        if (closed || !ready) return List.of();
        List<JSONObject> result = new ArrayList<>(pending); pending.clear(); return result;
    }
    synchronized boolean hasPending() { return ready && !closed && !pending.isEmpty(); }
    synchronized void close() { closed = true; ready = false; pending.clear(); state = null; connection = null; appearance = null; }
}
