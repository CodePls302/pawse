package io.github.codepls302.pawse;

import android.graphics.Color;

import org.json.JSONArray;
import org.json.JSONObject;

/** The colours in use, worked out by {@code app.rs}, in the order it sends them. */
final class Theme {
    static final int BACKGROUND = 0, TEXT = 1, MUTED = 2, ACCENT = 3, ON_ACCENT = 4;
    static final int SURFACE = 5, ON_SURFACE = 6, QUIET = 7, LINE = 8, SELECTED = 9, ON_SELECTED = 10;
    static final int ACTIVE = 11, POPOVER = 12, ON_POPOVER = 13, BAR = 14, DANGER = 15;
    private static final int COUNT = 16;
    /** The least contrast for small text, by the accessibility guidelines. */
    static final float READABLE = 4.5f;

    private static final int[] LIGHT = {
        0xffffffff, 0xff0a0a0a, 0xff737373, 0xff171717, 0xfffafafa, 0xfff5f5f5, 0xff171717, 0xfff5f5f5,
        0xffe5e5e5, 0xfff5f5f5, 0xff171717, 0xfff0f0f0, 0xffffffff, 0xff0a0a0a, 0xfffafafa, 0xffdc2626,
    };
    private static final int[] DARK = {
        0xff0a0a0a, 0xfffafafa, 0xffa1a1a1, 0xfffafafa, 0xff171717, 0xff262626, 0xfffafafa, 0xff262626,
        0xff262626, 0xff262626, 0xfffafafa, 0xff202020, 0xff0a0a0a, 0xfffafafa, 0xff171717, 0xffdc2626,
    };

    static boolean dark;
    private static final int[] colors = LIGHT.clone();
    /** What the spectrum looks like now, see {@code App::look}. */
    static JSONObject spectrum = new JSONObject();

    private Theme() {}

    static int color(int role) {
        return colors[role];
    }

    /** Whatever was used last, or plain colours, for the first frame. */
    static void start(String last, boolean night) {
        System.arraycopy(night ? DARK : LIGHT, 0, colors, 0, COUNT);
        dark = night;
        if (last != null) apply(Json.object(last));
    }

    static void apply(JSONObject look) {
        JSONArray list = look.optJSONArray("colors");
        if (list == null || list.length() != COUNT) return;
        for (int i = 0; i < COUNT; i++) colors[i] = list.optInt(i);
        // Some themes write secondary text fainter than a phone in daylight can show.
        int muted = colors[MUTED];
        for (float share = 0.1f; share < 1 && contrast(colors[MUTED], colors[BACKGROUND]) < READABLE; share += 0.1f) {
            colors[MUTED] = mix(muted, colors[TEXT], share);
        }
        dark = look.optBoolean("dark");
        JSONObject settings = look.optJSONObject("spectrum");
        if (settings != null) spectrum = settings;
    }

    static float contrast(int a, int b) {
        float x = Color.luminance(a) + 0.05f, y = Color.luminance(b) + 0.05f;
        return Math.max(x / y, y / x);
    }

    static int faded(int color, int alpha) {
        return color & 0xffffff | alpha << 24;
    }

    /** {@code share} of the way from one colour to another. */
    static int mix(int from, int to, float share) {
        int out = 0xff;
        for (int shift = 16; shift >= 0; shift -= 8) {
            int a = from >> shift & 0xff, b = to >> shift & 0xff;
            out = out << 8 | Math.round(a + (b - a) * share);
        }
        return out;
    }
}
