package io.github.codepls302.pawse;

import android.content.Context;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.graphics.Rect;
import android.view.View;

import org.json.JSONArray;
import org.json.JSONObject;

import java.util.List;

/**
 * The notes of a track over time, below its chords. Drawn once and then only moved: as wide as
 * the time takes, in a view that scrolls sideways.
 */
final class RollView extends View {
    private static final int SECOND_DP = 22, HEAD_DP = 28, DRUMS_DP = 14;

    private final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
    private final Rect shown = new Rect();
    private final float dp;
    private JSONArray chords = new JSONArray();
    private int[][] notes = {};
    private int[] colors = {};
    private boolean[] drums = {};
    private int length, low, high;
    private boolean hasDrums;

    RollView(Context context, float dp) {
        super(context);
        this.dp = dp;
        paint.setTypeface(Ui.medium);
        paint.setTextSize(12 * dp);
    }

    void show(JSONObject roll) {
        chords = roll.optJSONArray("chords");
        if (chords == null) chords = new JSONArray();
        length = roll.optInt("length");
        low = roll.optInt("low");
        high = Math.max(roll.optInt("high"), low + 1);
        List<JSONObject> tracks = Json.objects(roll.optJSONArray("tracks"));
        notes = new int[tracks.size()][];
        colors = new int[tracks.size()];
        drums = new boolean[tracks.size()];
        hasDrums = false;
        for (int i = 0; i < notes.length; i++) {
            JSONObject track = tracks.get(i);
            JSONArray flat = track.optJSONArray("notes");
            notes[i] = new int[flat == null ? 0 : flat.length()];
            for (int j = 0; j < notes[i].length; j++) notes[i][j] = flat.optInt(j);
            // Without one it takes that of the theme.
            colors[i] = track.optInt("color");
            drums[i] = track.optBoolean("drums");
            hasDrums |= drums[i];
        }
        requestLayout();
        invalidate();
    }

    private float x(int millis) {
        return millis / 1000f * SECOND_DP * dp;
    }

    @Override
    protected void onMeasure(int width, int height) {
        int least = MeasureSpec.getSize(width);
        setMeasuredDimension(Math.max(least, Math.round(x(length))), MeasureSpec.getSize(height));
    }

    @Override
    protected void onDraw(Canvas canvas) {
        canvas.getClipBounds(shown);
        int width = getWidth(), height = getHeight();
        int accent = Theme.color(Theme.ACCENT), text = Theme.color(Theme.TEXT), line = Theme.color(Theme.LINE);
        float head = HEAD_DP * dp, foot = hasDrums ? DRUMS_DP * dp : 0;
        float roll = height - head - foot - 4 * dp, step = roll / (high - low + 1);
        paint.setColor(line);
        for (int c = low - low % 12 + 12; c < high; c += 12) {
            float y = head + 2 * dp + (high - c + 1) * step;
            canvas.drawRect(0, y, width, y + 1, paint);
        }
        canvas.drawRect(0, head, width, head + 1, paint);
        if (hasDrums) canvas.drawRect(0, height - foot, width, height - foot + 1, paint);

        for (int i = 0; i < chords.length(); i++) {
            JSONArray chord = chords.optJSONArray(i);
            float from = x(chord.optInt(1)), to = from + x(chord.optInt(2));
            if (to < shown.left || from > shown.right) continue;
            paint.setColor(Theme.faded(accent, i % 2 == 0 ? 46 : 23));
            canvas.drawRect(from, 0, to, head, paint);
            paint.setColor(line);
            canvas.drawRect(from, 0, from + 1, height, paint);
            String name = chord.optString(0);
            paint.setColor(text);
            if (paint.measureText(name) + 6 * dp <= to - from) canvas.drawText(name, from + 4 * dp, 19 * dp, paint);
        }

        float thick = Math.max(3 * dp, step);
        for (int i = 0; i < notes.length; i++) {
            int color = colors[i] == 0 ? accent : colors[i];
            for (int j = 0; j + 3 < notes[i].length; j += 4) {
                float from = x(notes[i][j + 1]), to = Math.max(from + 2 * dp, x(notes[i][j + 1] + notes[i][j + 2]));
                if (to < shown.left || from > shown.right) continue;
                paint.setColor(Theme.faded(color, 115 + 133 * Math.min(127, notes[i][j + 3]) / 127));
                if (drums[i]) {
                    canvas.drawRect(from, height - foot + 3 * dp, from + 2 * dp, height - 2 * dp, paint);
                    continue;
                }
                float y = head + 2 * dp + (high - Math.max(low, Math.min(high, notes[i][j]))) * step;
                canvas.drawRoundRect(from, y, to, y + thick, 1.5f * dp, 1.5f * dp, paint);
            }
        }
    }
}
