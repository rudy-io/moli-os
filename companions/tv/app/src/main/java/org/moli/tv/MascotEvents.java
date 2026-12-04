package org.moli.tv;

import org.json.JSONObject;
import java.util.Set;

/** Cosmetic instructions only: no arbitrary script, URL, text or duration crosses the bridge. */
final class MascotEvents {
    static JSONObject reset(long now, long elapsed) throws Exception {
        return timed("mascot_reset", now, elapsed);
    }
    private static JSONObject timed(String type, long now, long elapsed) throws Exception {
        return new JSONObject().put("type", type).put("received_at_ms", now).put("received_elapsed_ms", elapsed);
    }
    static JSONObject event(JSONObject event, long now, long elapsed) throws Exception {
        String type = event.optString("type");
        if (type.equals("mascot_appearance")) {
            Object outfit = event.opt("outfit"), accent = event.opt("accent");
            if (!(outfit instanceof String) || !(accent instanceof String)
                    || !Set.of("classic", "christmas").contains(outfit)
                    || !Set.of("amber", "blue", "mint", "rose").contains(accent)) return null;
            return timed(type, now, elapsed).put("outfit", outfit).put("accent", accent);
        }
        if (!type.equals("mascot_action")) return null;
        Object id = event.opt("id"), action = event.opt("action"), timestamp = event.opt("ts");
        if (!(id instanceof String) || !((String) id).matches("[A-Za-z0-9_-]{1,96}")
                || !(action instanceof String) || !Set.of("flip", "wave", "dance").contains(action)
                || !(timestamp instanceof Number)) return null;
        double ts = ((Number) timestamp).doubleValue();
        if (!Double.isFinite(ts) || ts != Math.rint(ts) || ts < now - 5_000 || ts > now + 5_000) return null;
        return timed(type, now, elapsed).put("id", id).put("action", action).put("ts", ((Number) timestamp).longValue());
    }
}
