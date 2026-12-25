package io.github.codepls302.pawse;

import android.view.Choreographer;
import android.view.View;

import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;

/**
 * Whatever moves with the music. It runs only while something that does is in sight and still
 * moving: the analyzer is advanced once per frame here, and everybody draws from it.
 */
final class Motion implements Choreographer.FrameCallback {
    interface Dancer {
        void frame();

        /** Goes on moving, whatever the music does. */
        default boolean restless() {
            return false;
        }

        /** Deserves more than the frames of a glow. */
        default boolean smooth() {
            return false;
        }
    }

    /** Glows and little waves need no more than this. */
    private static final int SLOW_MS = 33;

    private final Player player;
    /** With the width of its picture in density-independent pixels, 0 for the small ones. */
    private final Map<Dancer, Float> dancers = new HashMap<>();
    private boolean running;
    private long last;

    Motion(Player player) {
        this.player = player;
    }

    void follow(Dancer dancer, boolean on, float width) {
        boolean had = !dancers.isEmpty();
        if (on) dancers.put(dancer, width);
        else if (dancers.remove(dancer) == null) return;
        if (had != !dancers.isEmpty()) {
            boolean watch = !had;
            player.whenOpen(() -> Native.watchSpectrum(watch));
        }
        wake();
    }

    /** Something may move again. */
    void wake() {
        if (running || dancers.isEmpty()) return;
        running = true;
        Choreographer.getInstance().postFrameCallback(this);
    }

    /** Whether the small waves should move. */
    boolean lively() {
        return player.isPlaying();
    }

    @Override
    public void doFrame(long nanos) {
        running = false;
        if (dancers.isEmpty() || !player.isOpen()) return;
        float width = 0;
        for (float one : dancers.values()) width = Math.max(width, one);
        float seconds = Math.min(100_000_000, nanos - last) / 1e9f;
        last = nanos;
        // Right after a start there is nothing to show yet, but there will be.
        boolean moving = Native.spectrum(player.audible(), seconds, width) | player.isPlaying();
        List<Dancer> all = new ArrayList<>(dancers.keySet());
        boolean smooth = width > 0;
        for (Dancer dancer : all) {
            dancer.frame();
            moving |= dancer.restless();
            smooth |= dancer.smooth();
        }
        if (!moving) return;
        running = true;
        int every = !smooth ? SLOW_MS : width == 0 ? 16 : switch (Theme.spectrum.optString("frame_rate")) {
            case "high_refresh" -> 0;
            case "efficient" -> SLOW_MS;
            default -> 16;
        };
        // The next frame after a little less than that, so as not to miss the one meant, but not
        // so much less that a fast screen shows one in between.
        long spent = (System.nanoTime() - nanos) / 1_000_000;
        Choreographer.getInstance().postFrameCallbackDelayed(this, Math.max(0, every - 5 - spent));
    }

    static void invalidate(View view) {
        view.postInvalidateOnAnimation();
    }
}
