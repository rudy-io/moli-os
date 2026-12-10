package org.moli.tv;

import android.content.Context;
import org.json.JSONObject;
import java.io.File;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.net.URI;

final class Config {
    final String base, dreamPackage, meter, indoorDevice, indoorPoint, outdoorDevice, outdoorPoint;
    final String indoorLabel, outdoorLabel;
    final VoiceEvents voice;
    final JSONObject energyGauge;
    final String cameraBase;
    final String language;
    Config(JSONObject json) throws Exception {
        base = json.getString("baseUrl").replaceAll("/+$", "");
        URI uri = URI.create(base);
        if (!("http".equals(uri.getScheme()) || "https".equals(uri.getScheme()))
                || uri.getHost() == null || uri.getUserInfo() != null || uri.getQuery() != null
                || uri.getFragment() != null || !uri.getPath().isEmpty()) {
            throw new IllegalArgumentException("Expected an HTTP(S) server origin without credentials");
        }
        language = json.optString("language", java.util.Locale.getDefault().getLanguage()).equals("fr") ? "fr" : "en";
        dreamPackage = json.optString("dreamPackage", "com.google.android.apps.tv.dreamx");
        meter = json.optString("powerMeter", "");
        JSONObject inside = json.optJSONObject("indoor"), outside = json.optJSONObject("outdoor");
        if (inside == null) inside = new JSONObject();
        if (outside == null) outside = new JSONObject();
        indoorDevice = inside.optString("device", ""); indoorPoint = inside.optString("point", "temperature");
        indoorLabel = inside.optString("label", language.equals("fr") ? "Intérieur" : "Indoors");
        outdoorDevice = outside.optString("device", ""); outdoorPoint = outside.optString("point", "temperature");
        outdoorLabel = outside.optString("label", language.equals("fr") ? "Dehors" : "Outdoors");
        if (json.has("voice") && !(json.opt("voice") instanceof JSONObject)) throw new IllegalArgumentException("Invalid voice configuration");
        voice = new VoiceEvents(json.optJSONObject("voice"));
        if (json.has("energyGauge") && !(json.opt("energyGauge") instanceof JSONObject)) throw new IllegalArgumentException("Invalid energy gauge configuration");
        energyGauge = gauge(json.optJSONObject("energyGauge"));
        cameraBase=json.has("cameras")?CameraRoutes.origin(json.getJSONObject("cameras").getString("baseUrl"),base):null;
    }
    private static JSONObject gauge(JSONObject value) throws Exception {
        if (value == null) return null;
        Object low = value.opt("lowWatts"), high = value.opt("highWatts"), measured = value.opt("measuredAt"), days = value.opt("sampleDays");
        if (!(low instanceof Number) || !(high instanceof Number) || !(measured instanceof Number) || !(days instanceof Number))
            throw new IllegalArgumentException("Invalid energy gauge");
        double l = ((Number)low).doubleValue(), h = ((Number)high).doubleValue(), d = ((Number)days).doubleValue();
        long at = ((Number)measured).longValue();
        if (!Double.isFinite(l) || !Double.isFinite(h) || l < 0 || h <= l || h > 20_000
                || !Double.isFinite(d) || d <= 0 || d > 366 || at <= 0 || ((Number)measured).doubleValue() != at)
            throw new IllegalArgumentException("Invalid energy gauge bounds");
        return new JSONObject().put("lowWatts", l).put("highWatts", h).put("measuredAt", at).put("sampleDays", d);
    }
    static Config load(Context context) throws Exception {
        File file = new File(context.getFilesDir(), "config.json");
        if (file.length() > 8192) throw new IllegalArgumentException("Configuration too large");
        return new Config(new JSONObject(new String(Files.readAllBytes(file.toPath()), StandardCharsets.UTF_8)));
    }
}
