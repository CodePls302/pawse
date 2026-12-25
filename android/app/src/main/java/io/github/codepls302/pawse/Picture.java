package io.github.codepls302.pawse;

import android.content.Context;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.graphics.Typeface;
import android.text.TextPaint;

/** Draws what {@code visual.rs} made of the music: coloured triangles, and labels on them. */
final class Picture {
    private static final int FACES = 3, FIRST = ' ', GLYPHS = 95;
    private static final Typeface MONO = Typeface.MONOSPACE;
    private static boolean measured;

    private final float density;
    private final Paint paint = new Paint();
    private final TextPaint text = new TextPaint(Paint.ANTI_ALIAS_FLAG);
    private float[] corners = new float[4096];
    private int[] colors = new int[2048];

    Picture(Context context) {
        density = context.getResources().getDisplayMetrics().density;
        paint.setColor(0xffffffff);
    }

    static Typeface face(int code) {
        return code == 2 ? MONO : code == 1 ? Ui.medium : Ui.plain;
    }

    /** The native side lays the labels out, so it has to know how wide characters are. */
    static void measure() {
        if (measured) return;
        measured = true;
        float[] widths = new float[FACES * GLYPHS];
        Paint paint = new Paint();
        paint.setTextSize(100);
        for (int face = 0; face < FACES; face++) {
            paint.setTypeface(face(face));
            for (int i = 0; i < GLYPHS; i++) {
                widths[face * GLYPHS + i] = paint.measureText(String.valueOf((char) (FIRST + i))) / 100;
            }
        }
        Native.glyphs(widths);
    }

    /** The font changed. */
    static void forget() {
        measured = false;
    }

    /** All in pixels; {@code touch} is where a finger is, or negative. */
    void draw(Canvas canvas, int picture, float width, float height, float touch) {
        measure();
        float w = width / density, h = height / density, at = touch < 0 ? -1 : touch / density;
        int count = Native.draw(picture, w, h, density, at, corners, colors);
        if (count > colors.length) {
            colors = new int[count + count / 2];
            corners = new float[2 * colors.length];
            count = Native.draw(picture, w, h, density, at, corners, colors);
        }
        if (count == 0 || count > colors.length) return;
        canvas.drawVertices(Canvas.VertexMode.TRIANGLES, count * 2, corners, 0, null, 0, colors, 0, null, 0, 0, paint);
        if (picture != Native.SPECTRUM) return;
        String labels = Native.labels();
        if (labels == null || labels.isEmpty()) return;
        for (String label : labels.split("\u001e")) {
            String[] fields = label.split("\u001f", -1);
            if (fields.length < 6) continue;
            text.setTypeface(face(Integer.parseInt(fields[0])));
            text.setTextSize(Float.parseFloat(fields[1]));
            text.setColor(Integer.parseInt(fields[2]));
            float y = Float.parseFloat(fields[4]) - (text.ascent() + text.descent()) / 2;
            canvas.drawText(fields[5], Float.parseFloat(fields[3]), y, text);
        }
    }
}
