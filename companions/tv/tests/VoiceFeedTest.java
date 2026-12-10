package org.moli.tv;

import org.json.*;
import java.io.*;
import java.nio.charset.StandardCharsets;
import java.util.*;
import java.util.concurrent.*;
import java.util.concurrent.atomic.*;
import com.sun.net.httpserver.HttpServer;
import java.net.InetSocketAddress;

public final class VoiceFeedTest {
    private static int checks;
    private static final long NOW = 1_795_000_000_000L;
    private static void check(boolean value, String message) { if (!value) throw new AssertionError(message); checks++; }
    private static JSONObject json(String text) throws Exception { return new JSONObject(text); }
    private static JSONObject state(String value, long ts) throws Exception {
        return new JSONObject().put("type", "state").put("point", "voice:room/state").put("value", value).put("ts", ts);
    }
    private static JSONObject audio() throws Exception {
        return json("{\"type\":\"voice_visual\",\"device\":\"speaker:room\",\"clip\":\"abc-123\",\"phase\":\"audio\",\"offset_ms\":0,\"step_ms\":40,\"levels\":[0,100,255],\"complete\":true}").put("ts", NOW);
    }
    public static void main(String[] args) throws Exception {
        VoiceEvents disabled = new VoiceEvents(null);
        check(disabled.event(state("listening", NOW), NOW, 42) == null, "voice defaults disabled");
        VoiceEvents voice = new VoiceEvents(json("{\"device\":\"voice:room\",\"outputs\":[\"speaker:room\"]}"));
        JSONObject listening = voice.event(state("listening", NOW), NOW, 42);
        check(listening.getString("state").equals("listening") && listening.getLong("received_at_ms") == NOW && listening.getLong("received_elapsed_ms") == 42, "state timing");
        check(!listening.has("point") && !listening.has("device"), "state is minimal");
        check(voice.event(state("listening", NOW).put("point", "other/state"), NOW, 42) == null, "other satellite rejected");
        check(voice.event(state("recording", NOW), NOW, 42) == null, "unknown state rejected");
        check(voice.event(state("listening", NOW - 31_000), NOW, 42) == null, "stale state rejected");
        check(voice.event(state("thinking", NOW + 31_000), NOW, 42) == null, "future state rejected");
        JSONObject safe = voice.event(audio().put("text", "private").put("url", "https://secret"), NOW, 42);
        check(safe != null && !safe.has("text") && !safe.has("url"), "audio allowlist");
        check(voice.event(audio().put("device", "speaker:other"), NOW, 42) == null, "output allowlist");
        check(voice.event(audio().put("levels", new JSONArray(List.of(256))), NOW, 42) == null, "level bounds");
        check(voice.event(audio().put("levels", new JSONArray(List.of(0.5))), NOW, 42) == null, "integer levels");
        check(voice.event(audio().put("levels", new JSONArray(Collections.nCopies(257, 1))), NOW, 42) == null, "packet bound");
        check(voice.event(audio().put("offset_ms", 119_960), NOW, 42) == null, "duration bound");
        check(voice.event(audio().put("step_ms", 20), NOW, 42) == null, "step bound");
        check(voice.event(audio().put("clip", "https://secret/audio"), NOW, 42) == null, "clip is opaque identifier");
        check(voice.event(audio().put("complete", "true"), NOW, 42) == null, "boolean strict");
        check(voice.event(json("{\"type\":\"availability\",\"device\":\"voice:room\",\"online\":false}"), NOW, 42).getBoolean("connected") == false, "offline");
        JSONObject snapshot = json("{\"devices\":[{\"id\":\"other\",\"online\":true},{\"id\":\"voice:room\",\"online\":true,\"state\":{\"state\":{\"value\":\"speaking\",\"ts\":1}}}]}");
        List<JSONObject> initial = voice.snapshot(snapshot, NOW, 42);
        check(initial.size() == 2 && initial.get(0).getBoolean("connected") && initial.get(1).getString("type").equals("voice_reset") && !initial.get(1).has("ts"), "old snapshot resets locally without a fake server timestamp");
        for (long skew : new long[]{-20_000, 20_000}) {
            long tvNow = NOW + skew;
            List<JSONObject> reset = voice.snapshot(snapshot, tvNow, 42);
            check(reset.get(1).getString("type").equals("voice_reset") && !reset.get(1).has("ts"), "skewed snapshot reset has no server fence");
            check(voice.event(state("listening", NOW + 1000), tvNow + 1000, 43).getLong("ts") == NOW + 1000, "live server state is preserved with skew");
            check(voice.event(audio().put("phase", "playing").put("levels", new JSONArray()).put("ts", NOW + 2000), tvNow + 2000, 44).getLong("ts") == NOW + 2000, "live playback is preserved with skew");
            VoiceDelivery beforePage = new VoiceDelivery();
            beforePage.offer(voice.event(state("listening", NOW), tvNow, 41));
            reset.forEach(beforePage::offer); beforePage.ready(tvNow);
            List<JSONObject> readyReset = beforePage.take();
            check(readyReset.size() == 2 && readyReset.get(1).getString("type").equals("voice_reset"), "page readiness does not revive a state cached before reset");
            beforePage.offer(listening); beforePage.offer(safe); beforePage.offer(reset.get(1));
            List<JSONObject> liveReset = beforePage.take();
            check(liveReset.size() == 1 && liveReset.get(0).getString("type").equals("voice_reset"), "live reset purges queued speech and state");
        }
        snapshot.getJSONArray("devices").getJSONObject(1).getJSONObject("state").getJSONObject("state").put("ts", NOW).put("value", "thinking");
        JSONObject recent = voice.snapshot(snapshot, NOW, 42).get(1);
        check(recent.getString("type").equals("voice_state") && recent.getLong("ts") == NOW, "fresh snapshot preserves real server timestamp");
        VoiceDelivery delivery = new VoiceDelivery();
        delivery.offer(safe); delivery.offer(listening);
        check(delivery.take().isEmpty(), "pre-ready not delivered");
        delivery.ready(NOW);
        List<JSONObject> batch = delivery.take();
        check(batch.size() == 1 && batch.get(0).getString("type").equals("voice_state"), "pre-ready audio discarded");
        for (int i = 0; i < 1000; i++) delivery.offer(voice.event(audio().put("offset_ms", i * 40), NOW, 42));
        check(delivery.take().size() <= VoiceDelivery.MAX_PENDING, "queue bounded");
        delivery.offer(safe); delivery.offer(voice.connection(false, NOW, 42));
        batch = delivery.take();
        check(batch.size() == 1 && !batch.get(0).getBoolean("connected"), "offline purges queued audio");
        delivery.offer(safe); delivery.offer(listening);
        check(delivery.take().isEmpty(), "late audio and state cannot revive an offline satellite");
        delivery.close(); delivery.offer(listening); delivery.ready(NOW);
        check(delivery.take().isEmpty(), "close prevents late delivery");
        List<SseFrames.Frame> frames = new ArrayList<>();
        String oversized = "event: event\ndata: " + "x".repeat(65_537) + "\ndata: {}\n\n";
        String largeSnapshot = "event: snapshot\ndata: {\"padding\":\"" + "a".repeat(100_000) + "\"}\n\n";
        String normal = "event: event\r\ndata: {\"type\":\"notice\"}\r\n\r\n";
        SseFrames.read(new ByteArrayInputStream((oversized + largeSnapshot + normal).getBytes(StandardCharsets.UTF_8)), () -> false, frames::add);
        check(frames.size() == 2 && frames.get(0).event.equals("snapshot") && frames.get(1).data.contains("notice"), "oversized entire event dropped and large snapshot accepted");
        frames.clear();
        SseFrames.read(new ByteArrayInputStream(("event: snapshot\ndata: " + "x".repeat(2_097_153) + "\n\n" + normal).getBytes(StandardCharsets.UTF_8)), () -> false, frames::add);
        check(frames.size() == 1 && frames.get(0).event.equals("event"), "snapshot bound and parser recovery");
        frames.clear();
        SseFrames.read(new ByteArrayInputStream(("event: event\ndata: " + "x".repeat(65_537) + "\nx\ndata: {}\n\n" + normal).getBytes(StandardCharsets.UTF_8)), () -> false, frames::add);
        check(frames.size() == 1 && frames.get(0).data.contains("notice"), "oversized single character lines cannot create a new frame");
        check(VoiceDataRoutes.landTile("/api/weather/land/6/32/24.png"), "real weather tile");
        for (String path : List.of("/api/weather/land/19/0/0.png", "/api/weather/land/0/1/0.png", "/api/weather/land/3/-1/0.png", "/api/weather/land/3/0/8.png", "/api/weather/land/3/0/0", "/api/weather/land/3/0/0.png/../secret"))
            check(!VoiceDataRoutes.landTile(path), "invalid tile " + path);
        JSONObject baseConfig = json("{\"baseUrl\":\"http://127.0.0.1\",\"dreamPackage\":\"dream\",\"powerMeter\":\"meter\",\"indoor\":{\"device\":\"in\",\"point\":\"temperature\",\"label\":\"inside\"},\"outdoor\":{\"device\":\"out\",\"point\":\"temperature\",\"label\":\"outside\"}}");
        Config config = new Config(baseConfig);
        check(!config.voice.enabled() && config.energyGauge == null, "old configs remain supported");
        Config minimal = new Config(json("{\"baseUrl\":\"http://moli.local:8790\",\"language\":\"en\"}"));
        check(minimal.meter.isEmpty() && minimal.indoorDevice.isEmpty() && minimal.outdoorDevice.isEmpty(), "minimal generic config needs no installation ids");
        check(minimal.indoorLabel.equals("Indoors") && minimal.cameraBase == null && !minimal.voice.enabled(), "optional features and language defaults");
        JSONObject gauge = json("{\"lowWatts\":500,\"highWatts\":3000,\"measuredAt\":1795000000000,\"sampleDays\":7,\"private\":\"filtered\"}");
        config = new Config(baseConfig.put("energyGauge", gauge));
        check(config.energyGauge.getInt("highWatts") == 3000 && !config.energyGauge.has("private"), "gauge allowlist");
        boolean rejected = false;
        try { new Config(baseConfig.put("energyGauge", gauge.put("highWatts", 0))); } catch (IllegalArgumentException expected) { rejected = true; }
        check(rejected, "gauge order");
        httpFeedChecks(voice, true);
        httpFeedChecks(new VoiceEvents(null), true);  // Dream without a satellite
        httpFeedChecks(new VoiceEvents(null), false); // Preview
        System.out.println("Voice feed: " + checks + " checks passed");
    }
    private static void httpFeedChecks(VoiceEvents voice, boolean mascotEnabled) throws Exception {
        HttpServer server = HttpServer.create(new InetSocketAddress("127.0.0.1", 0), 0);
        CountDownLatch sent = new CountDownLatch(1), closeServer = new CountDownLatch(1);
        AtomicInteger requests = new AtomicInteger();
        List<JSONObject> received = new CopyOnWriteArrayList<>();
        server.createContext("/api/events", exchange -> {
            requests.incrementAndGet();
            exchange.getResponseHeaders().set("Content-Type", "text/event-stream"); exchange.sendResponseHeaders(200, 0);
            try (OutputStream out = exchange.getResponseBody()) {
                long now = System.currentTimeMillis();
                String data = "event: snapshot\ndata: {\"devices\":[{\"id\":\"voice:room\",\"online\":true}],\"padding\":\"" + "x".repeat(100_000) + "\"}\n\n";
                JSONObject publicNotice = new JSONObject().put("type", "notice").put("notice", new JSONObject().put("message", "hello").put("ts", now));
                JSONObject privateNotice = new JSONObject().put("type", "notice").put("notice", new JSONObject().put("message", "private").put("to", "somebody").put("ts", now));
                JSONObject appearance = new JSONObject().put("type", "mascot_appearance").put("outfit", "christmas").put("accent", "rose");
                JSONObject gesture = new JSONObject().put("type", "mascot_action").put("id", "gesture").put("action", "wave").put("ts", now);
                for (JSONObject event : List.of(appearance, gesture, state("listening", now))) {
                    data += "event: event\ndata: " + event + "\n\n";
                }
                data += "event: event\ndata: " + publicNotice + "\n\nevent: event\ndata: " + publicNotice + "\n\nevent: event\ndata: " + privateNotice + "\n\n";
                out.write(data.getBytes(StandardCharsets.UTF_8)); out.flush(); sent.countDown(); closeServer.await(5, TimeUnit.SECONDS);
            } catch (Exception ignored) { } finally { exchange.close(); }
        });
        server.start();
        NoticeFeed feed = new NoticeFeed("http://127.0.0.1:" + server.getAddress().getPort(), voice, mascotEnabled, received::add, () -> 123L);
        try {
            check(sent.await(3, TimeUnit.SECONDS), "SSE connected");
            long deadline = System.nanoTime() + 2_000_000_000L;
            while (feed.snapshot().getJSONArray("notices").length() == 0 && System.nanoTime() < deadline) Thread.sleep(10);
            check(received.stream().anyMatch(e -> "listening".equals(e.optString("state"))) == voice.enabled(), "live voice follows satellite configuration");
            for (String type : List.of("mascot_appearance", "mascot_action", "mascot_reset")) {
                check(received.stream().anyMatch(e -> type.equals(e.optString("type"))) == mascotEnabled, "dream-only delivery of " + type);
            }
            JSONObject snapshot = feed.snapshot();
            check(snapshot.getBoolean("connected") && snapshot.getJSONArray("notices").length() == 1 && snapshot.getJSONArray("notices").getJSONObject(0).getString("message").equals("hello"), "notice behavior preserved and private notices rejected");
            long before = System.nanoTime(); feed.close();
            check(System.nanoTime() - before < 500_000_000L, "close returns promptly during blocked read");
            int count = received.size(); closeServer.countDown(); Thread.sleep(100);
            check(received.size() == count && !feed.snapshot().getBoolean("connected") && requests.get() == 1, "closed feed cannot callback or reconnect");
        } finally { feed.close(); closeServer.countDown(); server.stop(0); }
    }
}
