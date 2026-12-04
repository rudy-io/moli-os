package org.moli.tv;

import org.json.JSONObject;
import java.util.List;

public final class MascotFeedTest {
    private static int checks;
    private static final long NOW = 1_795_000_000_000L;
    private static void check(boolean value, String message) { if (!value) throw new AssertionError(message); checks++; }
    private static JSONObject action() throws Exception {
        return new JSONObject().put("type", "mascot_action").put("id", "gesture-123").put("action", "flip").put("ts", NOW);
    }
    private static JSONObject appearance() throws Exception {
        return new JSONObject().put("type", "mascot_appearance").put("outfit", "christmas").put("accent", "amber");
    }
    public static void main(String[] args) throws Exception {
        JSONObject safe = MascotEvents.event(action().put("text", "private").put("url", "https://secret").put("duration", 900000), NOW, 42);
        check(safe != null && !safe.has("text") && !safe.has("url") && !safe.has("duration"), "cosmetic allowlist");
        check(safe.getLong("received_elapsed_ms") == 42 && safe.getLong("ts") == NOW, "real timing retained");
        for (String gesture : List.of("flip", "wave", "dance")) check(MascotEvents.event(action().put("action", gesture), NOW, 42) != null, "known gesture");
        for (Object gesture : List.of("script", "", true, 2)) check(MascotEvents.event(action().put("action", gesture), NOW, 42) == null, "bad gesture rejected");
        for (Object ts : List.of(NOW - 5001, NOW + 5001, "123", NOW + .5)) check(MascotEvents.event(action().put("ts", ts), NOW, 42) == null, "expired/future/malformed time");
        for (Object id : List.of("x".repeat(97), "https://secret", "", 12)) check(MascotEvents.event(action().put("id", id), NOW, 42) == null, "opaque bounded id");
        safe = MascotEvents.event(appearance().put("token", "private"), NOW, 42);
        check(safe != null && !safe.has("token"), "appearance allowlist");
        check(MascotEvents.event(appearance().put("outfit", "remote"), NOW, 42) == null, "outfit enum");
        check(MascotEvents.event(appearance().put("accent", 1), NOW, 42) == null, "accent strict type");
        check(MascotEvents.event(new JSONObject().put("type", "mascot_reset"), NOW, 42) == null, "network cannot inject local reset");
        VoiceDelivery delivery = new VoiceDelivery();
        delivery.offer(safe);
        delivery.offer(MascotEvents.event(action(), NOW, 42));
        delivery.ready(NOW);
        List<JSONObject> batch = delivery.take();
        check(batch.size() == 1 && batch.get(0).getString("type").equals("mascot_appearance"), "preload retains appearance only, never action");
        delivery.offer(MascotEvents.event(action(), NOW, 42));
        delivery.offer(new JSONObject().put("type", "voice_connection").put("connected", false));
        batch = delivery.take();
        check(batch.size() == 2 && batch.get(0).getString("type").equals("mascot_action"), "satellite offline does not cancel another surface gesture");
        check(delivery.offer(MascotEvents.event(action(), NOW, 42)), "gesture works without satellite");
        delivery.offer(MascotEvents.reset(NOW, 42));
        batch = delivery.take();
        check(batch.size() == 1 && batch.get(0).getString("type").equals("mascot_reset"), "feed gap cancels pending gesture");
        delivery.offer(safe);
        delivery.offer(new JSONObject().put("type", "voice_reset"));
        check(delivery.take().stream().anyMatch(e -> "mascot_appearance".equals(e.optString("type"))), "voice cleanup preserves appearance");
        for (int i = 0; i < 1000; i++) delivery.offer(MascotEvents.event(action().put("id", "id-" + i), NOW, 42));
        batch = delivery.take();
        check(batch.size() == 1 && batch.get(0).getString("id").equals("id-999"), "UI mailbox coalesces gesture burst");
        delivery.close(); delivery.offer(safe); delivery.ready(NOW);
        check(delivery.take().isEmpty(), "closed display cannot restart");
        System.out.println("Mascot feed: " + checks + " checks passed");
    }
}
