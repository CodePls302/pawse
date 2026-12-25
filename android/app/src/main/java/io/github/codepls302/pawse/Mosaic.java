package io.github.codepls302.pawse;

import android.graphics.Bitmap;
import android.widget.FrameLayout;
import android.widget.ImageView;

/** One cover, or four in a square. */
final class Mosaic extends FrameLayout {
    private final ImageView[] parts;

    Mosaic(MainActivity app, long[] covers) {
        super(app);
        Ui.round(this, app.ui.px(10));
        int count = covers.length >= 4 ? 4 : Math.min(1, covers.length);
        parts = new ImageView[count];
        for (int i = 0; i < count; i++) {
            ImageView part = parts[i] = new ImageView(app);
            part.setScaleType(ImageView.ScaleType.CENTER_CROP);
            addView(part);
            Bitmap ready = Covers.cached(covers[i], 1);
            if (ready != null) part.setImageBitmap(ready);
            else Covers.load(covers[i], 1, () -> true, part::setImageBitmap);
        }
    }

    @Override
    protected void onLayout(boolean changed, int left, int top, int right, int bottom) {
        int side = right - left, half = parts.length == 4 ? side / 2 : side;
        for (int i = 0; i < parts.length; i++) {
            int x = i % 2 * half, y = (i >> 1) * half;
            int exact = MeasureSpec.makeMeasureSpec(half, MeasureSpec.EXACTLY);
            parts[i].measure(exact, exact);
            parts[i].layout(x, y, x + half, y + half);
        }
    }
}
