package org.moli.tv;

import java.util.Locale;

public final class AmbientStateTest {
    private static int checks;
    private static void check(boolean condition, String name) {
        checks++;
        if (!condition) throw new AssertionError(name);
    }
    public static void main(String[] args) {
        AmbientState state = new AmbientState();
        check(!state.isDreaming(), "Starting during a video must remain invisible");
        check(!state.accepts(state.generation()), "Network response cannot show a dormant overlay");
        state.start(false);
        check(!state.isDreaming(), "A different screensaver must remain unchanged");
        state.start(true);
        check(state.isDreaming(), "Google screensaver start enables the overlay");
        long first = state.generation();
        check(state.accepts(first), "Current dream accepts its response");
        state.start(true);
        check(state.generation() == first, "Duplicate start does not invalidate current data");
        state.stop();
        check(!state.isDreaming(), "Leaving the screensaver removes the overlay");
        check(!state.accepts(first), "A response after stop cannot restore the overlay");
        state.start(true);
        check(!state.accepts(first), "A response from an earlier dream remains rejected");
        check(state.accepts(state.generation()), "New cycle accepts new data");
        state.stop();
        state.stop();
        check(!state.isDreaming(), "Screen off and duplicate stop remain invisible");
        check(Readings.fresh(90_000, 100_000, 60_000), "Recent value is readable");
        check(!Readings.fresh(30_000, 100_000, 60_000), "Stale value is unavailable");
        check(!Readings.fresh(0, 100_000, 60_000), "Missing timestamp is unavailable");
        check(!Readings.fresh(300_000, 100_000, 60_000), "Implausibly future timestamp is unavailable");
        check(Readings.power(985.5, Locale.FRANCE).equals("986 W"), "Real watts remain watts");
        check(Readings.power(1250.0, Locale.FRANCE).equals("1,25 kW"), "Kilowatts use locale formatting");
        check(Readings.power(null, Locale.FRANCE).equals("—"), "No invented zero when absent");
        check(Readings.power(Double.NaN, Locale.FRANCE).equals("—"), "Non-finite data is unavailable");
        System.out.println(checks + " checks passed");
    }
}
