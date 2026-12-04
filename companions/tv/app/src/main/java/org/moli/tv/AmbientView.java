package org.moli.tv;

import android.content.Context;
import android.graphics.Canvas;
import android.graphics.Color;
import android.graphics.Paint;
import android.graphics.Typeface;
import android.os.SystemClock;
import android.view.View;
import java.time.LocalDate;
import java.time.ZoneId;
import java.util.Locale;

final class AmbientView extends View {
    private final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
    private final Config config;
    private final float density, textDensity;
    private final Locale locale;
    private MoliClient.Sample sample;

    AmbientView(Context context, Config config) {
        super(context);
        this.config = config;
        density = getResources().getDisplayMetrics().density;
        textDensity = getResources().getDisplayMetrics().scaledDensity;
        locale = getResources().getConfiguration().getLocales().get(0);
        setImportantForAccessibility(IMPORTANT_FOR_ACCESSIBILITY_NO);
    }
    void update(MoliClient.Sample value) { sample = value; invalidate(); }
    private float dp(float value) { return value * density; }
    private String string(int id) { return getResources().getString(id); }
    private String decimal(Double value, String suffix, boolean readable) {
        return readable && value != null ? String.format(locale, "%.1f%s", value, suffix) : "—";
    }
    @Override protected void onDraw(Canvas canvas) {
        super.onDraw(canvas);
        float shift = (SystemClock.elapsedRealtime() / 120_000) % 2 == 0 ? dp(2) : dp(6);
        canvas.save(); canvas.translate(shift, shift);
        float width = getWidth() - dp(12), height = getHeight() - dp(12);
        paint.setColor(Color.argb(200, 24, 32, 43));
        canvas.drawRoundRect(0, 0, width, height, dp(14), dp(14), paint);
        long now = System.currentTimeMillis();
        boolean live = sample != null && SystemClock.elapsedRealtime() - sample.receivedElapsed <= 60_000;
        boolean today = live && sample.date.equals(LocalDate.now(ZoneId.of(sample.timezone)).toString());
        String power = live && Readings.fresh(sample.wattsAt, now, 90_000)
                ? Readings.power(sample.watts, locale) : "—";
        String cost = today && sample.cost != null ? String.format(locale, "%.2f %s", sample.cost, sample.currency) : "—";
        String energy = today ? decimal(sample.kwh, " kWh", true) : "—";
        String indoor = decimal(sample == null ? null : sample.indoor, "°C", live && Readings.fresh(sample.indoorAt, now, 1_800_000));
        String outdoor = decimal(sample == null ? null : sample.outdoor, "°C", live && Readings.fresh(sample.outdoorAt, now, 1_800_000));
        float inset = dp(20), column = (width - inset * 2) / 4;
        metric(canvas, inset, column, string(R.string.now), power,
                live ? string(R.string.house) : string(sample == null ? R.string.unavailable : R.string.connection_lost), "");
        metric(canvas, inset + column, column, string(R.string.today), cost, energy, string(R.string.variable_cost));
        metric(canvas, inset + column * 2, column, config.indoorLabel, indoor, "", "");
        metric(canvas, inset + column * 3, column, config.outdoorLabel, outdoor, "", "");
        canvas.restore();
    }
    private void metric(Canvas canvas, float x, float width, String label, String value, String detail, String note) {
        canvas.save(); canvas.clipRect(x, 0, x + width - dp(8), getHeight());
        text(canvas, label, x, dp(21), 11, Color.rgb(202, 209, 218), false);
        text(canvas, value, x, dp(52), 25, Color.rgb(245, 247, 250), true);
        text(canvas, detail, x, dp(71), 10, Color.rgb(202, 209, 218), false);
        text(canvas, note, x, dp(85), 8, Color.rgb(164, 178, 193), false);
        canvas.restore();
    }
    private void text(Canvas canvas, String text, float x, float y, int size, int color, boolean medium) {
        paint.setTypeface(Typeface.create(medium ? "sans-serif-medium" : "sans-serif", Typeface.NORMAL));
        paint.setTextSize(size * textDensity); paint.setColor(color);
        canvas.drawText(text, x, y, paint);
    }
}
