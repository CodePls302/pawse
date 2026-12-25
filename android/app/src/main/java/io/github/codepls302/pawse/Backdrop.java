package io.github.codepls302.pawse;

import android.animation.ValueAnimator;
import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.graphics.Color;
import android.graphics.LinearGradient;
import android.graphics.Paint;
import android.graphics.Rect;
import android.graphics.RectF;
import android.graphics.Shader;
import android.view.View;

/**
 * What is behind the pages: the cover, blurred, and the glow of the spectrum. Both are tiny
 * pictures that the graphics chip stretches, so standing still they cost nothing.
 */
final class Backdrop extends View implements Motion.Dancer {
    // The desktop's, in cover_backdrop.rs.
    private static final int RASTER = 96;
    private static final float SATURATION = 1.5f, COVER_OPACITY = 0.55f;
    private static final float VEIL_TOP = 0.15f, VEIL_BOTTOM = 0.6f;
    private static final int FADE_MS = 320;

    private static final int GLOW_COLUMNS = 32;

    private final MainActivity app;
    private final Settings settings;
    private final Paint paint = new Paint(Paint.FILTER_BITMAP_FLAG);
    private final Paint veil = new Paint();
    private final Rect source = new Rect();
    private final RectF target = new RectF();
    private Bitmap cover, blurred, before, glow;
    private int[] pixels = {};
    private int average;
    private int veilHeight, veilTop, veilBottom;
    private float sigma = -1, progress = 1;
    private boolean onCoverPage, blur, glowing, shown;
    private ValueAnimator fade;

    Backdrop(MainActivity app) {
        super(app);
        this.app = app;
        settings = app.player.settings;
        setImportantForAccessibility(IMPORTANT_FOR_ACCESSIBILITY_NO);
    }

    void setCover(Bitmap bitmap) {
        cover = bitmap;
        sigma = -1;
        settingsChanged();
    }

    /** {@code coverPage}: the page that shows the cover large is on top. */
    void follow(boolean coverPage) {
        onCoverPage = coverPage;
        settingsChanged();
    }

    void settingsChanged() {
        String where = settings.text("blur_background");
        blur = where.equals("all_views") || where.equals("cover_view") && onCoverPage;
        float wanted = settings.number("blur_intensity");
        if (blur && wanted != sigma) {
            sigma = wanted;
            Bitmap from = cover;
            if (from == null) {
                show(null);
            } else {
                app.player.load(() -> blur(from, wanted), done -> {
                    if (cover == from) show(done);
                });
            }
        }
        glowing = Theme.spectrum.optBoolean("backdrop");
        app.motion.follow(this, glowing && shown && !drawnAlready(), 0);
        invalidate();
    }

    /** The big spectrum has the same to say. */
    private boolean drawnAlready() {
        return onCoverPage && Theme.spectrum.optBoolean("visible");
    }

    private void show(Bitmap next) {
        before = blurred;
        blurred = next;
        if (next != null) average = mean(next);
        if (fade != null) fade.cancel();
        fade = ValueAnimator.ofFloat(0, 1).setDuration(FADE_MS);
        fade.addUpdateListener(animator -> {
            progress = (float) animator.getAnimatedValue();
            if (progress == 1) before = null;
            invalidate();
        });
        fade.start();
    }

    @Override
    public void onVisibilityAggregated(boolean visible) {
        super.onVisibilityAggregated(visible);
        shown = visible;
        settingsChanged();
    }

    @Override
    public void frame() {
        invalidate();
    }

    @Override
    protected void onDraw(Canvas canvas) {
        int width = getWidth(), height = getHeight();
        if (width == 0 || height == 0) return;
        if (blur && (blurred != null || before != null)) {
            drawCover(canvas, before, COVER_OPACITY * (1 - progress));
            drawCover(canvas, blurred, COVER_OPACITY * progress);
            int color = Theme.color(Theme.BACKGROUND);
            float strength = settings.number("blur_interface_opacity") / 100;
            float needed = blurred == null ? 0 : readable(color);
            setVeil(height, faded(color, Math.max(needed, VEIL_TOP * strength)),
                    faded(color, Math.max(needed, VEIL_BOTTOM * strength)));
            canvas.drawRect(0, 0, width, height, veil);
        }
        if (glowing && !drawnAlready() && app.player.isOpen()) {
            int rows = Math.max(1, Math.min(96, GLOW_COLUMNS * height / width));
            if (glow == null || glow.getHeight() != rows) {
                glow = Bitmap.createBitmap(GLOW_COLUMNS, rows, Bitmap.Config.ARGB_8888);
                pixels = new int[GLOW_COLUMNS * rows];
            }
            float dp = app.ui.dp;
            Native.glow(width / dp, height / dp, GLOW_COLUMNS, pixels);
            glow.setPixels(pixels, 0, GLOW_COLUMNS, 0, 0, GLOW_COLUMNS, rows);
            paint.setAlpha(255);
            target.set(0, 0, width, height);
            canvas.drawBitmap(glow, null, target, paint);
        }
    }

    private void setVeil(int height, int top, int bottom) {
        if (height == veilHeight && top == veilTop && bottom == veilBottom) return;
        veilHeight = height;
        veilTop = top;
        veilBottom = bottom;
        veil.setShader(new LinearGradient(0, 0, 0, height, top, bottom, Shader.TileMode.CLAMP));
    }

    /**
     * The least veil that keeps text legible. The desktop's text sits on panels; here it sits right
     * on the picture, where a dark cover swallows a light theme.
     */
    private float readable(int background) {
        int text = Theme.color(Theme.TEXT);
        float veil = 0;
        int picture = Theme.mix(background, average, COVER_OPACITY);
        while (veil < 1 && Theme.contrast(text, Theme.mix(picture, background, veil)) < Theme.READABLE) {
            veil += 0.05f;
        }
        return veil;
    }

    private static int mean(Bitmap picture) {
        int red = 0, green = 0, blue = 0, count = 0;
        for (int y = 4; y < RASTER; y += 8) {
            for (int x = 4; x < RASTER; x += 8, count++) {
                int color = picture.getPixel(x, y);
                red += Color.red(color);
                green += Color.green(color);
                blue += Color.blue(color);
            }
        }
        return Color.rgb(red / count, green / count, blue / count);
    }

    private static int faded(int color, float opacity) {
        return Theme.faded(color, Math.round(255 * Math.min(1, Math.max(0, opacity))));
    }

    private void drawCover(Canvas canvas, Bitmap picture, float opacity) {
        if (picture == null || opacity <= 0) return;
        float width = getWidth(), height = getHeight();
        // As much of it as fills the screen.
        int side = picture.getWidth();
        int across = Math.round(side * Math.min(1, width / height)), down = Math.round(side * Math.min(1, height / width));
        source.set((side - across) / 2, (side - down) / 2, (side + across) / 2, (side + down) / 2);
        target.set(0, 0, width, height);
        paint.setAlpha(Math.round(255 * opacity));
        canvas.drawBitmap(picture, source, target, paint);
    }

    // The blur: three box blurs are as good as a bell curve.

    private static Bitmap blur(Bitmap cover, float sigma) {
        int n = RASTER;
        Bitmap small = Bitmap.createScaledBitmap(cover, n, n, true);
        int[] colors = new int[n * n];
        small.getPixels(colors, 0, n, 0, 0, n, n);
        float[] hsv = new float[3];
        for (int i = 0; i < colors.length; i++) {
            Color.colorToHSV(colors[i], hsv);
            hsv[1] = Math.min(1, hsv[1] * SATURATION);
            colors[i] = Color.HSVToColor(hsv);
        }
        int radius = Math.round(sigma);
        for (int pass = 0; radius > 0 && pass < 3; pass++) {
            lines(colors, n, radius, 1, n);
            lines(colors, n, radius, n, 1);
        }
        Bitmap out = Bitmap.createBitmap(n, n, Bitmap.Config.ARGB_8888);
        out.setPixels(colors, 0, n, 0, 0, n, n);
        return out;
    }

    /** Along lines whose pixels are {@code step} apart and that are {@code next} apart. */
    private static void lines(int[] colors, int n, int radius, int step, int next) {
        int[] line = new int[n];
        int size = 2 * radius + 1;
        for (int row = 0; row < n; row++) {
            int start = row * next, r = 0, g = 0, b = 0;
            for (int i = 0; i < n; i++) line[i] = colors[start + i * step];
            for (int i = -radius; i <= radius; i++) {
                int color = line[Math.min(n - 1, Math.max(0, i))];
                r += color >> 16 & 255;
                g += color >> 8 & 255;
                b += color & 255;
            }
            for (int i = 0; i < n; i++) {
                colors[start + i * step] = 0xff000000 | r / size << 16 | g / size << 8 | b / size;
                int in = line[Math.min(n - 1, i + radius + 1)], out = line[Math.max(0, i - radius)];
                r += (in >> 16 & 255) - (out >> 16 & 255);
                g += (in >> 8 & 255) - (out >> 8 & 255);
                b += (in & 255) - (out & 255);
            }
        }
    }
}
