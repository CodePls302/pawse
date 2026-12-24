package io.github.codepls302.pawse;

import android.annotation.SuppressLint;
import android.content.Context;
import android.graphics.Bitmap;
import android.graphics.BitmapShader;
import android.graphics.Canvas;
import android.graphics.Matrix;
import android.graphics.Paint;
import android.graphics.RectF;
import android.graphics.Shader;
import android.graphics.Typeface;
import android.graphics.drawable.Drawable;
import android.os.Build;
import android.text.TextPaint;
import android.text.TextUtils;
import android.view.MotionEvent;
import android.view.View;

/**
 * A list row or a cover tile, drawn in one go. A single view with no children is what keeps
 * scrolling a long list cheap: nothing to inflate, measure or lay out.
 */
final class RowView extends View implements Motion.Dancer {
    /** What the end of a row is for. */
    static final int MENU = 0, DRAG = 1, CHECK = 2, NOTHING = 3;

    interface End {
        void pressed(RowView view);
    }

    private static final int WAVE_WIDTH = 44, WAVE_HEIGHT = 22;

    private final float dp;
    private final boolean tile;
    private final TextPaint text = new TextPaint(Paint.ANTI_ALIAS_FLAG);
    private final Paint art = new Paint(Paint.ANTI_ALIAS_FLAG | Paint.FILTER_BITMAP_FLAG);
    private final RectF box = new RectF();
    private final Matrix matrix = new Matrix();
    private final Drawable[] ends = new Drawable[3];
    private final Drawable notes, heart, pin, fold;
    private final End pressed;
    private final Motion motion;

    Row row;
    int index, end = MENU;
    private boolean current, playing, pressedEnd;
    private Bitmap[] covers = {};
    private Picture wave;

    RowView(Context context, Motion motion, boolean tile, End pressed) {
        super(context);
        this.motion = motion;
        this.tile = tile;
        this.pressed = pressed;
        dp = getResources().getDisplayMetrics().density;
        ends[MENU] = icon(R.drawable.more);
        ends[DRAG] = icon(R.drawable.drag);
        ends[CHECK] = icon(R.drawable.check);
        notes = icon(R.drawable.notes);
        heart = icon(R.drawable.heart_fill);
        pin = icon(R.drawable.pin);
        fold = icon(R.drawable.down);
    }

    private Drawable icon(int id) {
        return getContext().getDrawable(id).mutate();
    }

    /** {@code playing}: this is the playlist the music comes from. */
    void bind(Row row, int index, boolean current, boolean playing) {
        boolean sameCovers = this.row != null && java.util.Arrays.equals(this.row.covers, row.covers);
        this.row = row;
        this.index = index;
        this.current = current;
        if (!sameCovers) loadCovers();
        if (this.playing != playing) {
            this.playing = playing;
            // Android draws triangles on the graphics chip only since version 10.
            if (Build.VERSION.SDK_INT < 29) setLayerType(playing ? LAYER_TYPE_SOFTWARE : LAYER_TYPE_NONE, null);
            follow();
        }
        setContentDescription(row.detail.isEmpty() ? row.title : row.title + ", " + row.detail);
        requestLayoutIfKindChanged();
        invalidate();
    }

    private void loadCovers() {
        // Four make a mosaic; two or three do not.
        int count = tile || row.kind != Row.TRACK ? row.covers.length : Math.min(1, row.covers.length);
        if (count < 4) count = Math.min(1, count);
        if (!tile && row.kind == Row.TRACK && !row.lead.isEmpty()) count = 0;
        covers = new Bitmap[count];
        Bitmap[] mine = covers;
        int size = tile && count == 1 ? 1 : 0;
        for (int i = 0; i < count; i++) {
            int at = i;
            mine[at] = Covers.cached(row.covers[at], size);
            if (mine[at] == null) {
                Covers.load(row.covers[at], size, () -> covers == mine, bitmap -> {
                    mine[at] = bitmap;
                    invalidate();
                });
            }
        }
    }

    private int laidOutFor = -1;

    private void requestLayoutIfKindChanged() {
        int kind = height();
        if (kind != laidOutFor) requestLayout();
        laidOutFor = kind;
    }

    private int height() {
        float scale = getResources().getConfiguration().fontScale * Ui.textScale;
        float height = row != null && row.kind == Row.HEADER ? 24 + 18 * scale
                : row != null && row.kind == Row.GROUP ? 20 + 26 * scale
                : 28 + 32 * scale;
        return Math.round(height * dp);
    }

    @Override
    protected void onMeasure(int widthSpec, int heightSpec) {
        int width = MeasureSpec.getSize(widthSpec);
        float scale = getResources().getConfiguration().fontScale * Ui.textScale;
        setMeasuredDimension(width, tile ? Math.round(width + (26 + 24 * scale) * dp) : height());
    }

    // The wave beside the playlist that plays.

    @Override
    public void onVisibilityAggregated(boolean visible) {
        super.onVisibilityAggregated(visible);
        shown = visible;
        follow();
    }

    private boolean shown;

    private void follow() {
        motion.follow(this, playing && shown, 0);
    }

    @Override
    public void frame() {
        invalidate();
    }

    @Override
    protected void onDraw(Canvas canvas) {
        if (row == null) return;
        if (row.kind == Row.HEADER) {
            style(13, Theme.color(Theme.MUTED), Ui.medium);
            canvas.drawText(row.title, 16 * dp, getHeight() - 10 * dp, text);
        } else if (row.kind == Row.GROUP) {
            drawGroup(canvas);
        } else if (tile) {
            drawTile(canvas);
        } else {
            drawRow(canvas);
        }
    }

    private float centred() {
        return getHeight() / 2f - (text.ascent() + text.descent()) / 2;
    }

    private void drawIcon(Canvas canvas, Drawable icon, float x, float y, float size, int color) {
        icon.setTint(color);
        int half = Math.round(size * dp / 2);
        icon.setBounds(Math.round(x) - half, Math.round(y) - half, Math.round(x) + half, Math.round(y) + half);
        icon.draw(canvas);
    }

    private void drawGroup(Canvas canvas) {
        float middle = getHeight() / 2f;
        canvas.save();
        if (row.is(Row.FOLDED)) canvas.rotate(-90, 28 * dp, middle);
        drawIcon(canvas, fold, 28 * dp, middle, 18, Theme.color(Theme.MUTED));
        canvas.restore();
        float right = drawEnd(canvas);
        right = trail(canvas, right);
        style(14, Theme.color(Theme.TEXT), Ui.medium);
        line(canvas, row.title, 46 * dp, centred(), right - 46 * dp);
    }

    private void drawTile(Canvas canvas) {
        float pad = 8 * dp, side = getWidth() - 2 * pad;
        drawCovers(canvas, pad, pad, side);
        style(14, Theme.color(current ? Theme.ACCENT : Theme.TEXT), Ui.medium);
        float y = pad + side + 6 * dp - text.ascent();
        line(canvas, row.title, pad, y, side);
        y += text.descent();
        style(12, Theme.color(Theme.MUTED), Ui.plain);
        float right = pad + side;
        // The year of an album; for other things it is in the detail.
        if (!row.trail.isEmpty()) {
            right -= text.measureText(row.trail);
            canvas.drawText(row.trail, right, y + 2 * dp - text.ascent(), text);
            right -= 6 * dp;
        }
        line(canvas, row.detail, pad, y + 2 * dp - text.ascent(), right - pad);
    }

    private float drawEnd(Canvas canvas) {
        if (end == NOTHING) return getWidth() - 16 * dp;
        float x = getWidth() - 26 * dp, middle = getHeight() / 2f;
        if (end == CHECK) {
            boolean on = row.is(Row.CHOSEN);
            text.setColor(on ? Theme.color(Theme.ACCENT) : Theme.faded(Theme.color(Theme.MUTED), 60));
            canvas.drawCircle(x, middle, 11 * dp, text);
            if (on) drawIcon(canvas, ends[CHECK], x, middle, 15, Theme.color(Theme.ON_ACCENT));
        } else {
            drawIcon(canvas, ends[end], x, middle, 20, Theme.color(Theme.MUTED));
        }
        return getWidth() - 48 * dp;
    }

    private float trail(Canvas canvas, float right) {
        if (row.trail.isEmpty()) return right;
        style(12, Theme.color(Theme.MUTED), Ui.plain);
        right -= text.measureText(row.trail);
        canvas.drawText(row.trail, right, centred(), text);
        return right - 12 * dp;
    }

    private void drawRow(Canvas canvas) {
        float height = getHeight(), pad = 16 * dp, size = 44 * dp;
        if (current) {
            text.setColor(Theme.faded(Theme.color(Theme.ACCENT), 24));
            canvas.drawRect(0, 0, getWidth(), height, text);
            text.setColor(Theme.color(Theme.ACCENT));
            canvas.drawRect(0, 0, 2 * dp, height, text);
        }
        boolean gone = row.is(Row.GONE);
        // On an album the number stands where the cover would.
        if (row.kind != Row.TRACK || row.lead.isEmpty()) {
            art.setAlpha(gone ? 90 : 255);
            drawCovers(canvas, pad, (height - size) / 2, size);
            art.setAlpha(255);
        } else {
            style(14, Theme.color(current ? Theme.ACCENT : Theme.MUTED), Ui.plain);
            canvas.drawText(row.lead, pad + (size - text.measureText(row.lead)) / 2, centred(), text);
        }

        float right = drawEnd(canvas);
        if (playing) {
            float w = WAVE_WIDTH * dp, h = WAVE_HEIGHT * dp;
            if (wave == null) wave = new Picture(getContext());
            canvas.save();
            canvas.translate(right - w, (height - h) / 2);
            wave.draw(canvas, motion.lively() ? Native.LIVE_WAVE : Native.RESTING_WAVE, w, h, -1);
            canvas.restore();
            right -= w + 10 * dp;
        }
        right = trail(canvas, right);
        if (row.is(Row.LIKE)) {
            drawIcon(canvas, heart, right - 6 * dp, height / 2, 13, Theme.color(Theme.MUTED));
            right -= 20 * dp;
        }
        if (row.is(Row.PINNED)) {
            drawIcon(canvas, pin, right - 6 * dp, height / 2, 15, Theme.color(Theme.MUTED));
            right -= 20 * dp;
        }

        float left = pad + size + 14 * dp;
        String detail = row.detail;
        // An album in a list says its genres too.
        if (row.kind == Row.ALBUM && !row.lead.isEmpty()) {
            detail = detail.isEmpty() ? row.lead : detail + " · " + row.lead;
        }
        int color = Theme.color(current ? Theme.ACCENT : Theme.TEXT);
        style(15, gone ? Theme.faded(color, 110) : color, current ? Ui.medium : Ui.plain);
        if (detail.isEmpty()) {
            line(canvas, row.title, left, centred(), right - left);
        } else {
            line(canvas, row.title, left, height / 2 - 3 * dp, right - left);
            int muted = Theme.color(Theme.MUTED);
            style(13, gone ? Theme.faded(muted, 120) : muted, Ui.plain);
            line(canvas, detail, left, height / 2 + 3 * dp - text.ascent(), right - left);
        }
    }

    private void drawCovers(Canvas canvas, float x, float y, float size) {
        float radius = Math.min(8 * dp, size / 8);
        if (covers.length == 4) {
            float half = size / 2;
            canvas.save();
            for (int i = 0; i < 4; i++) {
                drawCover(canvas, covers[i], x + i % 2 * half, y + (i >> 1) * half, half, 0);
            }
            canvas.restore();
        } else {
            drawCover(canvas, covers.length == 0 ? null : covers[0], x, y, size, radius);
        }
    }

    private void drawCover(Canvas canvas, Bitmap cover, float x, float y, float size, float radius) {
        box.set(x, y, x + size, y + size);
        if (cover == null) {
            text.setColor(Theme.faded(Theme.color(Theme.SURFACE), 180));
            canvas.drawRoundRect(box, radius, radius, text);
            float inner = size * 0.44f / dp;
            drawIcon(canvas, notes, x + size / 2, y + size / 2, inner, Theme.color(Theme.MUTED));
            return;
        }
        float scale = size / Math.min(cover.getWidth(), cover.getHeight());
        matrix.setScale(scale, scale);
        matrix.postTranslate(x + (size - cover.getWidth() * scale) / 2, y + (size - cover.getHeight() * scale) / 2);
        Shader shader = shaderOf(cover);
        shader.setLocalMatrix(matrix);
        art.setShader(shader);
        canvas.drawRoundRect(box, radius, radius, art);
    }

    private final Bitmap[] shaded = new Bitmap[4];
    private final Shader[] shaders = new Shader[4];

    /** Kept, so that drawing makes no garbage. */
    private Shader shaderOf(Bitmap cover) {
        int free = 0;
        for (int i = 0; i < shaded.length; i++) {
            if (shaded[i] == cover && shaders[i] != null) return shaders[i];
            boolean used = false;
            for (Bitmap mine : covers) used |= mine != null && mine == shaded[i];
            if (!used) free = i;
        }
        shaded[free] = cover;
        return shaders[free] = new BitmapShader(cover, Shader.TileMode.CLAMP, Shader.TileMode.CLAMP);
    }

    private void style(float sp, int color, Typeface face) {
        text.setTextSize(sp * dp * getResources().getConfiguration().fontScale * Ui.textScale);
        text.setColor(color);
        text.setTypeface(face);
    }

    private void line(Canvas canvas, String string, float x, float y, float width) {
        CharSequence shown = TextUtils.ellipsize(string, text, Math.max(0, width), TextUtils.TruncateAt.END);
        canvas.drawText(shown, 0, shown.length(), x, y, text);
    }

    /** The end of a row does something of its own; the rest is left to the list. */
    @SuppressLint("ClickableViewAccessibility") // A long press on the row does the same.
    @Override
    public boolean onTouchEvent(MotionEvent event) {
        if (tile) return super.onTouchEvent(event);
        if (event.getAction() == MotionEvent.ACTION_DOWN) {
            pressedEnd = (end == MENU || end == DRAG) && row != null && row.kind != Row.HEADER
                    && event.getX() > getWidth() - 48 * dp;
            // Dragging starts at once; a menu opens when the finger lifts.
            if (pressedEnd && end == DRAG) pressed.pressed(this);
        }
        if (!pressedEnd) return false;
        if (event.getAction() == MotionEvent.ACTION_UP && end == MENU) pressed.pressed(this);
        return true;
    }
}
