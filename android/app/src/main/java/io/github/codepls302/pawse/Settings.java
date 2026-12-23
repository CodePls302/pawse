package io.github.codepls302.pawse;

import android.content.Context;
import android.content.SharedPreferences;

/** What the listener chose, and pushing it to the native side. */
final class Settings {
    static final int BANDS = 10;
    static final int THEME_SYSTEM = 0, THEME_LIGHT = 1, THEME_DARK = 2;

    private final SharedPreferences store;

    Settings(Context context) {
        store = context.getSharedPreferences("settings", Context.MODE_PRIVATE);
    }

    int number(String key) {
        return store.getInt(key, 0);
    }

    void set(String key, int value) {
        store.edit().putInt(key, value).apply();
    }

    String text(String key) {
        return store.getString(key, "");
    }

    void set(String key, String value) {
        store.edit().putString(key, value).apply();
    }

    boolean on(String key, boolean otherwise) {
        return store.getBoolean(key, otherwise);
    }

    void set(String key, boolean value) {
        store.edit().putBoolean(key, value).apply();
    }

    /** Slider positions in tenths of a dB. */
    int[] gains() {
        int[] gains = new int[BANDS];
        String[] saved = text("gains").split(",");
        for (int i = 0; i < Math.min(BANDS, saved.length); i++) {
            if (!saved[i].isEmpty()) gains[i] = Integer.parseInt(saved[i]);
        }
        return gains;
    }

    void setGains(int[] gains) {
        StringBuilder out = new StringBuilder();
        for (int gain : gains) out.append(gain).append(',');
        set("gains", out.toString());
        applySound();
    }

    void applySound() {
        float[] bands = new float[on("equalizer", false) ? BANDS : 0];
        int[] gains = gains();
        for (int i = 0; i < bands.length; i++) bands[i] = gains[i] / 10f;
        Native.equalizer(bands);
        Native.normalize(on("normalize", false));
    }
}
