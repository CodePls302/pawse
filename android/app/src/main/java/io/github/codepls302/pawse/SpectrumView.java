package io.github.codepls302.pawse;

import android.annotation.SuppressLint;
import android.content.Context;
import android.graphics.Canvas;
import android.os.Build;
import android.view.MotionEvent;
import android.view.View;
import android.view.ViewConfiguration;

/** The big spectrum, in any of the desktop's styles. */
final class SpectrumView extends View implements Motion.Dancer {
    private final Motion motion;
    private final Picture picture;
    private boolean shown;
    private float touch = -1;

    SpectrumView(Context context, Motion motion) {
        super(context);
        this.motion = motion;
        picture = new Picture(context);
        // Android draws triangles on the graphics chip only since version 10.
        if (Build.VERSION.SDK_INT < 29) setLayerType(LAYER_TYPE_SOFTWARE, null);
        setImportantForAccessibility(IMPORTANT_FOR_ACCESSIBILITY_NO);
    }

    @Override
    public void onVisibilityAggregated(boolean visible) {
        super.onVisibilityAggregated(visible);
        shown = visible;
        follow();
    }

    @Override
    protected void onSizeChanged(int width, int height, int oldWidth, int oldHeight) {
        follow();
    }

    private void follow() {
        motion.follow(this, shown && getWidth() > 0, getWidth() / getResources().getDisplayMetrics().density);
    }

    @Override
    public void frame() {
        invalidate();
    }

    @Override
    protected void onDraw(Canvas canvas) {
        if (shown && getWidth() > 0) picture.draw(canvas, Native.SPECTRUM, getWidth(), getHeight(), touch);
    }

    /** The measuring styles say what is under the finger. */
    @SuppressLint("ClickableViewAccessibility") // A tap is still a click.
    @Override
    public boolean onTouchEvent(MotionEvent event) {
        if (!Theme.spectrum.optBoolean("readout")) return super.onTouchEvent(event);
        // A finger that stayed or moved was measuring, not tapping.
        boolean measured = event.getEventTime() - event.getDownTime() > ViewConfiguration.getTapTimeout() * 2L;
        if (measured) setPressed(false);
        else super.onTouchEvent(event);
        boolean down = event.getAction() != MotionEvent.ACTION_UP && event.getAction() != MotionEvent.ACTION_CANCEL;
        touch = down ? event.getX() : -1;
        if (event.getAction() == MotionEvent.ACTION_DOWN) getParent().requestDisallowInterceptTouchEvent(true);
        invalidate();
        return true;
    }
}
