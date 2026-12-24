package io.github.codepls302.pawse;

import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;
import org.json.JSONTokener;

import java.util.ArrayList;
import java.util.List;

/** Talking to {@code commands.rs} without a checked exception at every step. */
final class Json {
    private Json() {}

    /** An object of alternating names and values. */
    static JSONObject of(Object... pairs) {
        JSONObject object = new JSONObject();
        for (int i = 0; i < pairs.length; i += 2) put(object, (String) pairs[i], pairs[i + 1]);
        return object;
    }

    static void put(JSONObject object, String name, Object value) {
        try {
            object.put(name, value == null ? null : JSONObject.wrap(value));
        } catch (JSONException e) {
            throw new IllegalArgumentException(name, e);
        }
    }

    /** Whatever {@code text} holds; {@link JSONObject#NULL} if that is nothing. */
    static Object read(String text) {
        try {
            return text == null ? JSONObject.NULL : new JSONTokener(text).nextValue();
        } catch (JSONException e) {
            return JSONObject.NULL;
        }
    }

    static JSONObject object(String text) {
        return read(text) instanceof JSONObject object ? object : new JSONObject();
    }

    static JSONObject copy(JSONObject object) {
        return object(object.toString());
    }

    static List<String> texts(JSONArray array) {
        List<String> out = new ArrayList<>();
        for (int i = 0; array != null && i < array.length(); i++) out.add(array.optString(i));
        return out;
    }

    static List<JSONObject> objects(JSONArray array) {
        List<JSONObject> out = new ArrayList<>();
        for (int i = 0; array != null && i < array.length(); i++) out.add(array.optJSONObject(i));
        return out;
    }

    /** {@code optString} makes the word "null" of a null. */
    static String text(JSONObject object, String name) {
        return object.isNull(name) ? "" : object.optString(name);
    }
}
