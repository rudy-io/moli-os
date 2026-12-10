package org.moli.tv;

import java.util.Locale;

final class Readings {
    static boolean fresh(long timestamp, long now, long maxAge) {
        return timestamp > 0 && now - timestamp <= maxAge && timestamp - now <= 120_000;
    }
    static String power(Double watts, Locale locale) {
        if (watts == null || !Double.isFinite(watts)) return "—";
        return Math.abs(watts) >= 1000
                ? String.format(locale, "%.2f kW", watts / 1000)
                : String.format(locale, "%.0f W", watts);
    }
}
