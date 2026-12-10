package org.moli.tv;

final class AmbientState {
    private boolean dreaming;
    private long generation;
    boolean isDreaming() { return dreaming; }
    long generation() { return generation; }
    void start(boolean expectedScreensaver) {
        if (expectedScreensaver && !dreaming) { dreaming = true; generation++; }
    }
    void stop() {
        dreaming = false;
        generation++;
    }
    boolean accepts(long candidate) { return dreaming && candidate == generation; }
}
