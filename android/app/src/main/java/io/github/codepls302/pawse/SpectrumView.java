package io.github.codepls302.pawse;

import android.content.Context;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.graphics.Path;
import android.os.SystemClock;
import android.view.View;

/**
 * The desktop's line spectrum: the level filled, the held peaks as a thin line above.
 * It asks for the next frame only while it is in sight and something still moves.
 */
final class SpectrumView extends View {
    private static final int POINTS = 128;
    private static final float FLOOR_DB = -78, CEILING_DB = -12;
    private static final int FRAME_MS = 14; // 60 a second is plenty, also on a 120 Hz panel.

    private final Player player;
    private final float[] levels = new float[POINTS * 2];
    private final Path line = new Path(), area = new Path(), peaks = new Path();
    private final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
    private final float dp;
    private boolean watching;
    private long last;

    SpectrumView(Context context, Player player) {
        super(context);
        this.player = player;
        dp = getResources().getDisplayMetrics().density;
        setImportantForAccessibility(IMPORTANT_FOR_ACCESSIBILITY_NO);
    }

    @Override
    public void onVisibilityAggregated(boolean visible) {
        super.onVisibilityAggregated(visible);
        if (watching == visible) return;
        watching = visible;
        Native.watchSpectrum(visible);
        invalidate();
    }

    @Override
    protected void onDraw(Canvas canvas) {
        if (!watching) return;
        long now = SystemClock.uptimeMillis();
        float seconds = Math.min(100, now - last) / 1000f;
        last = now;
        // Right after a start there is nothing to show yet, but there will be.
        boolean moving = Native.spectrum(player.audible(), seconds, levels) | player.isPlaying();

        float width = getWidth(), height = getHeight();
        trace(line, 0, width, height);
        trace(peaks, POINTS, width, height);
        area.set(line);
        area.lineTo(width, height);
        area.lineTo(0, height);
        area.close();

        paint.setStyle(Paint.Style.FILL);
        paint.setColor(Theme.faded(Theme.accent, 48));
        canvas.drawPath(area, paint);
        paint.setStyle(Paint.Style.STROKE);
        paint.setStrokeWidth(dp);
        paint.setColor(Theme.faded(Theme.muted, 110));
        canvas.drawPath(peaks, paint);
        paint.setStrokeWidth(1.6f * dp);
        paint.setColor(Theme.accent);
        canvas.drawPath(line, paint);

        if (moving) postInvalidateDelayed(FRAME_MS);
    }

    private void trace(Path path, int offset, float width, float height) {
        path.rewind();
        for (int i = 0; i < POINTS; i++) {
            float level = Math.min(1, Math.max(0, (levels[offset + i] - FLOOR_DB) / (CEILING_DB - FLOOR_DB)));
            float x = width * i / (POINTS - 1), y = height - dp - level * (height - 2 * dp);
            if (i == 0) path.moveTo(x, y);
            else path.lineTo(x, y);
        }
    }
}
