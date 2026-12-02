package org.moli.tv;

import android.net.Uri;
import android.os.SystemClock;
import org.json.JSONArray;
import org.json.JSONObject;
import java.io.ByteArrayOutputStream;
import java.io.InputStream;
import java.io.IOException;
import java.net.HttpURLConnection;
import java.net.URL;
import java.nio.charset.StandardCharsets;
import java.time.Instant;
import java.time.ZoneId;
import java.util.concurrent.Executors;
import java.util.concurrent.ScheduledExecutorService;
import java.util.concurrent.ScheduledFuture;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicLong;
import java.util.concurrent.atomic.AtomicReference;

final class MoliClient implements AutoCloseable {
    static final class Sample {
        Double watts, kwh, cost, indoor, outdoor;
        long receivedElapsed, wattsAt, indoorAt, outdoorAt;
        String currency = "€", date = "", timezone = "Europe/Paris";
    }
    private final Config config;
    private final ScheduledExecutorService deadlines = Executors.newSingleThreadScheduledExecutor();
    private final AtomicLong epoch = new AtomicLong();
    private final AtomicReference<HttpURLConnection> active = new AtomicReference<>();
    MoliClient(Config config) { this.config = config; }

    Sample read() throws Exception {
        Sample sample = new Sample();
        long requestEpoch = epoch.get();
        boolean responded = false;
        try {
            parseEnergy(get("/api/energy", requestEpoch), sample);
            responded = true;
        } catch (Exception ignored) { }
        // Each source is independent: a failed energy endpoint does not hide temperatures.
        try {
            JSONObject inside = get("/api/devices/" + Uri.encode(config.indoorDevice), requestEpoch);
            responded = true;
            if (!Boolean.FALSE.equals(inside.opt("online"))) {
                JSONObject state = inside.getJSONObject("state").getJSONObject(config.indoorPoint);
                sample.indoor = number(state, "value"); sample.indoorAt = state.optLong("ts", 0);
            }
        } catch (Exception ignored) { }
        try {
            JSONObject outside = get("/api/devices/" + Uri.encode(config.outdoorDevice), requestEpoch);
            responded = true;
            if (!Boolean.FALSE.equals(outside.opt("online"))) {
                JSONObject state = outside.getJSONObject("state").getJSONObject(config.outdoorPoint);
                sample.outdoor = number(state, "value"); sample.outdoorAt = state.optLong("ts", 0);
            }
        } catch (Exception ignored) { }
        if (requestEpoch != epoch.get() || Thread.currentThread().isInterrupted()) throw new InterruptedException();
        if (!responded) throw new IOException("Moli unavailable");
        sample.receivedElapsed = SystemClock.elapsedRealtime();
        return sample;
    }
    void parseEnergy(JSONObject energy, Sample sample) throws Exception {
        JSONArray meters = energy.getJSONArray("meters");
        for (int i = 0; i < meters.length(); i++) {
            JSONObject meter = meters.getJSONObject(i);
            if (config.meter.equals(meter.optString("id"))) {
                // power_w is active power, never energy.live.value (which can be VA).
                sample.watts = number(meter, "power_w");
                sample.wattsAt = meter.optLong("power_ts", 0);
            }
        }
        JSONObject period = energy.getJSONObject("today");
        JSONObject today = period.getJSONObject("total");
        JSONObject readings = period.optJSONObject("meters");
        boolean hasRows = readings != null && readings.has(config.meter);
        for (int i = 0; !hasRows && readings != null && i < meters.length(); i++) {
            JSONObject meter = meters.getJSONObject(i);
            hasRows = "grid".equals(meter.optString("role")) && readings.has(meter.optString("id"));
        }
        if (hasRows) { sample.kwh = number(today, "kwh"); sample.cost = number(today, "cost"); }
        sample.currency = energy.optString("currency", "€");
        if (sample.currency.length() > 4) sample.currency = "";
        ZoneId zone = ZoneId.of(energy.optString("timezone", "Europe/Paris"));
        sample.date = Instant.ofEpochMilli(period.getLong("from")).atZone(zone).toLocalDate().toString();
        sample.timezone = zone.getId();
    }
    private static Double number(JSONObject object, String key) {
        Object raw = object.opt(key);
        if (!(raw instanceof Number)) return null;
        double value = ((Number) raw).doubleValue();
        return Double.isFinite(value) ? value : null;
    }
    void cancel() {
        epoch.incrementAndGet();
        HttpURLConnection connection = active.getAndSet(null);
        if (connection != null && !deadlines.isShutdown()) deadlines.execute(connection::disconnect);
    }
    @Override public void close() { cancel(); deadlines.shutdown(); }
    private JSONObject get(String path, long requestEpoch) throws Exception {
        if (requestEpoch != epoch.get() || Thread.currentThread().isInterrupted()) throw new InterruptedException();
        HttpURLConnection connection = (HttpURLConnection) new URL(config.base + path).openConnection();
        connection.setConnectTimeout(3000); connection.setReadTimeout(3000);
        connection.setInstanceFollowRedirects(false);
        connection.setRequestMethod("GET");
        connection.setRequestProperty("Accept", "application/json");
        active.set(connection);
        ScheduledFuture<?> timeout = deadlines.schedule(connection::disconnect, 3, TimeUnit.SECONDS);
        try {
            if (requestEpoch != epoch.get()) throw new InterruptedException();
            if (connection.getResponseCode() != 200) throw new IllegalStateException("Moli HTTP " + connection.getResponseCode());
            try (InputStream in = connection.getInputStream(); ByteArrayOutputStream out = new ByteArrayOutputStream()) {
                byte[] buffer = new byte[4096]; int count;
                while ((count = in.read(buffer)) != -1) {
                    if (Thread.currentThread().isInterrupted()) throw new InterruptedException();
                    if (out.size() + count > 262144) throw new IllegalStateException("Moli response too large");
                    out.write(buffer, 0, count);
                }
                return new JSONObject(out.toString(StandardCharsets.UTF_8.name()));
            }
        } finally { timeout.cancel(false); active.compareAndSet(connection, null); connection.disconnect(); }
    }
}
