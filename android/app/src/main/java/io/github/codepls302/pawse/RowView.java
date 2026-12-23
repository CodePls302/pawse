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
import android.text.TextPaint;
import android.text.TextUtils;
import android.view.MotionEvent;
import android.view.View;

/**
 * A list row or a cover tile, drawn in one go. A single view with no children is what keeps
 * scrolling a long list cheap: nothing to inflate, measure or lay out.
 */
final class RowView extends View {
    interface Menu {
        void show(RowView view);
    }

    private static final Typeface BOLD = Typeface.create("sans-serif-medium", Typeface.NORMAL);

    private final float dp;
    private final boolean tile;
    private final TextPaint text = new TextPaint(Paint.ANTI_ALIAS_FLAG);
    private final Paint art = new Paint(Paint.ANTI_ALIAS_FLAG | Paint.FILTER_BITMAP_FLAG);
    private final RectF box = new RectF();
    private final Matrix matrix = new Matrix();
    private final Drawable more, notes;
    private final Menu menu;

    Row row;
    int index;
    private boolean current;
    private Bitmap cover;
    private boolean pressedMore;

    RowView(Context context, boolean tile, Menu menu) {
        super(context);
        this.tile = tile;
        this.menu = menu;
        dp = getResources().getDisplayMetrics().density;
        more = context.getDrawable(R.drawable.more).mutate();
        notes = context.getDrawable(R.drawable.notes).mutate();
    }

    void bind(Row row, int index, boolean current) {
        boolean sameCover = this.row != null && this.row.cover == row.cover && cover != null;
        this.row = row;
        this.index = index;
        this.current = current;
        int size = tile ? 1 : 0;
        if (!sameCover) {
            setCover(row.cover == 0 ? null : Covers.cached(row.cover, size));
            if (cover == null && row.cover != 0 && row.lead.isEmpty()) {
                Covers.load(row.cover, size, () -> this.row == row, this::setCover);
            }
        }
        setContentDescription(row.detail.isEmpty() ? row.title : row.title + ", " + row.detail);
        requestLayoutIfKindChanged();
        invalidate();
    }

    private int laidOutFor = -1;

    private void requestLayoutIfKindChanged() {
        int kind = row.kind == Row.HEADER ? 1 : 0;
        if (kind != laidOutFor) requestLayout();
        laidOutFor = kind;
    }

    private void setCover(Bitmap bitmap) {
        cover = bitmap;
        art.setShader(bitmap == null ? null
                : new BitmapShader(bitmap, Shader.TileMode.CLAMP, Shader.TileMode.CLAMP));
        invalidate();
    }

    @Override
    protected void onMeasure(int widthSpec, int heightSpec) {
        int width = MeasureSpec.getSize(widthSpec);
        float scale = getResources().getConfiguration().fontScale;
        float height = tile ? width + (28 + 20 * scale) * dp
                : row != null && row.kind == Row.HEADER ? (24 + 16 * scale) * dp
                : (28 + 32 * scale) * dp;
        setMeasuredDimension(width, Math.round(height));
    }

    @Override
    protected void onDraw(Canvas canvas) {
        if (row == null) return;
        if (row.kind == Row.HEADER) {
            style(13, Theme.muted, BOLD);
            canvas.drawText(row.title, 16 * dp, getHeight() - 10 * dp, text);
        } else if (tile) {
            drawTile(canvas);
        } else {
            drawRow(canvas);
        }
    }

    private void drawTile(Canvas canvas) {
        float pad = 8 * dp, side = getWidth() - 2 * pad;
        drawCover(canvas, pad, pad, side);
        style(14, current ? Theme.accent : Theme.text, BOLD);
        float y = pad + side + 6 * dp - text.ascent();
        line(canvas, row.title, pad, y, side);
        y += text.descent();
        style(12, Theme.muted, Typeface.DEFAULT);
        line(canvas, row.detail, pad, y + 2 * dp - text.ascent(), side);
    }

    private void drawRow(Canvas canvas) {
        float height = getHeight(), pad = 16 * dp, size = 44 * dp;
        if (current) {
            text.setColor(Theme.faded(Theme.accent, 24));
            canvas.drawRect(0, 0, getWidth(), height, text);
            text.setColor(Theme.accent);
            canvas.drawRect(0, 0, 2 * dp, height, text);
        }
        if (row.lead.isEmpty()) {
            drawCover(canvas, pad, (height - size) / 2, size);
        } else {
            style(14, current ? Theme.accent : Theme.muted, Typeface.DEFAULT);
            float width = text.measureText(row.lead);
            canvas.drawText(row.lead, pad + (size - width) / 2, height / 2 - (text.ascent() + text.descent()) / 2, text);
        }

        float right = getWidth() - 48 * dp;
        more.setTint(Theme.muted);
        int half = Math.round(10 * dp), x = Math.round(getWidth() - 26 * dp), middle = Math.round(height / 2);
        more.setBounds(x - half, middle - half, x + half, middle + half);
        more.draw(canvas);

        if (!row.trail.isEmpty()) {
            style(12, Theme.muted, Typeface.DEFAULT);
            right -= text.measureText(row.trail);
            canvas.drawText(row.trail, right, height / 2 - (text.ascent() + text.descent()) / 2, text);
            right -= 12 * dp;
        }

        float left = pad + size + 14 * dp;
        style(15, current ? Theme.accent : Theme.text, current ? BOLD : Typeface.DEFAULT);
        if (row.detail.isEmpty()) {
            line(canvas, row.title, left, height / 2 - (text.ascent() + text.descent()) / 2, right - left);
        } else {
            line(canvas, row.title, left, height / 2 - 3 * dp, right - left);
            style(13, Theme.muted, Typeface.DEFAULT);
            line(canvas, row.detail, left, height / 2 + 3 * dp - text.ascent(), right - left);
        }
    }

    private void drawCover(Canvas canvas, float x, float y, float size) {
        box.set(x, y, x + size, y + size);
        float radius = Math.min(8 * dp, size / 8);
        if (cover == null) {
            text.setColor(Theme.surface);
            canvas.drawRoundRect(box, radius, radius, text);
            int inset = Math.round(size * 0.28f);
            notes.setTint(Theme.muted);
            notes.setBounds(Math.round(x) + inset, Math.round(y) + inset,
                    Math.round(x + size) - inset, Math.round(y + size) - inset);
            notes.draw(canvas);
            return;
        }
        float scale = size / Math.min(cover.getWidth(), cover.getHeight());
        matrix.setScale(scale, scale);
        matrix.postTranslate(x + (size - cover.getWidth() * scale) / 2, y + (size - cover.getHeight() * scale) / 2);
        art.getShader().setLocalMatrix(matrix);
        canvas.drawRoundRect(box, radius, radius, art);
    }

    private void style(float sp, int color, Typeface face) {
        text.setTextSize(sp * dp * getResources().getConfiguration().fontScale);
        text.setColor(color);
        text.setTypeface(face);
    }

    private void line(Canvas canvas, String string, float x, float y, float width) {
        CharSequence shown = TextUtils.ellipsize(string, text, Math.max(0, width), TextUtils.TruncateAt.END);
        canvas.drawText(shown, 0, shown.length(), x, y, text);
    }

    /** The dots at the end of a row open its menu; the rest is left to the list. */
    @SuppressLint("ClickableViewAccessibility") // A long press on the row does the same.
    @Override
    public boolean onTouchEvent(MotionEvent event) {
        if (event.getAction() == MotionEvent.ACTION_DOWN) {
            pressedMore = !tile && row != null && row.kind != Row.HEADER && event.getX() > getWidth() - 48 * dp;
        }
        if (!pressedMore) return false;
        if (event.getAction() == MotionEvent.ACTION_UP) menu.show(this);
        return true;
    }
}
