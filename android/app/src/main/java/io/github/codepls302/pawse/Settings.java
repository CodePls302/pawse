package io.github.codepls302.pawse;

import android.content.Context;
import android.content.SharedPreferences;

import org.json.JSONArray;
import org.json.JSONObject;

import java.util.Locale;
import java.util.concurrent.Executor;
import java.util.concurrent.atomic.AtomicBoolean;

/**
 * What the listener chose. The native side keeps it, checks it and writes the file; this is
 * a copy for the views. Main thread, except for {@link #kept}.
 */
final class Settings {
    /** Things that are remembered but nobody's choice: the last scan, the last colours. */
    final SharedPreferences kept;
    private final Executor writer;
    private final JSONObject all;
    private final AtomicBoolean unsaved = new AtomicBoolean();

    Settings(Context context, Executor writer) {
        this.writer = writer;
        // The first version kept its settings here; the native side takes them over once.
        kept = context.getSharedPreferences("settings", Context.MODE_PRIVATE);
        JSONObject old = kept.contains("moved") ? new JSONObject() : new JSONObject(kept.getAll());
        all = Json.object(Native.init(context.getFilesDir().getPath(), locale(), old.toString()));
        if (!kept.contains("moved")) {
            writer.execute(() -> {
                Native.saveSettings();
                kept.edit().putBoolean("moved", true).apply();
            });
        }
    }

    private static String locale() {
        return Locale.getDefault().toLanguageTag();
    }

    boolean on(String key) {
        return all.optBoolean(key);
    }

    String text(String key) {
        return Json.text(all, key);
    }

    float number(String key) {
        return (float) all.optDouble(key);
    }

    JSONObject object(String key) {
        JSONObject value = all.optJSONObject(key);
        return value == null ? new JSONObject() : Json.copy(value);
    }

    JSONArray array(String key) {
        JSONArray value = all.optJSONArray(key);
        return value == null ? new JSONArray() : value;
    }

    /** Takes effect at once; saved behind the scenes. */
    void set(String key, Object value) {
        Object plain = JSONObject.wrap(value);
        String text = plain instanceof String string ? JSONObject.quote(string) : String.valueOf(plain);
        Json.put(all, key, Json.read(Native.set(key, text)));
        // Dragging a slider changes a setting many times, which is worth one file.
        if (unsaved.getAndSet(true)) return;
        writer.execute(() -> {
            unsaved.set(false);
            Native.saveSettings();
        });
    }

    /** Change one field of a setting that has several. */
    void set(String key, String field, Object value) {
        JSONObject object = object(key);
        Json.put(object, field, value);
        set(key, object);
    }
}
