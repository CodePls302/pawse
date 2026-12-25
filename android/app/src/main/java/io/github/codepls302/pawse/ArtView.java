package io.github.codepls302.pawse;

import android.annotation.SuppressLint;
import android.content.Context;
import android.graphics.Bitmap;
import android.graphics.SurfaceTexture;
import android.os.Handler;
import android.os.HandlerThread;
import android.util.Log;
import android.view.GestureDetector;
import android.view.MotionEvent;
import android.view.TextureView;

import java.util.List;

/**
 * The cover as a thing to turn with a finger. A frame is drawn only while it is in sight and
 * something about it changes; a thread of its own waits for the graphics chip.
 */
final class ArtView extends TextureView implements TextureView.SurfaceTextureListener, Motion.Dancer {
    static final List<String> STYLES = List.of("cd_jewel_case", "vinyl", "floppy_disk", "cube", "cassette");

    /** In steps, as on the desktop. Beyond the last nobody sees a difference on a phone. */
    private static final int STEP = 64, SMALLEST = 384, LARGEST = 768;
    /** A chip that takes this long for this many frames gets smaller ones. */
    private static final long SLOW_NS = 14_000_000;
    private static final int PATIENCE = 12;

    private final Motion motion;
    private final Player player;
    private final Settings settings;
    private final Runnable failed;
    private final GestureDetector gestures;
    private final float[] globals = new float[ArtPainter.GLOBALS];
    private HandlerThread thread;
    private Handler painter;
    /** Only touched on its thread. */
    private ArtPainter paint;
    private boolean shown, busy, restless, stale;
    private int size, slow;
    private long last;
    private float touchX, touchY;
    private long touchTime;

    ArtView(Context context, Motion motion, Player player, Runnable failed) {
        super(context);
        this.motion = motion;
        this.player = player;
        this.failed = failed;
        settings = player.settings;
        setOpaque(false);
        setSurfaceTextureListener(this);
        setLongClickable(true);
        gestures = new GestureDetector(context, new GestureDetector.SimpleOnGestureListener() {
            @Override
            public boolean onSingleTapConfirmed(MotionEvent event) {
                return performClick();
            }

            @Override
            public boolean onDoubleTap(MotionEvent event) {
                touch(3);
                return true;
            }

            @Override
            public void onLongPress(MotionEvent event) {
                performLongClick();
            }
        });
    }

    /** 3 turns it to the front, 4 gives it a spin. */
    void touch(int what) {
        Native.artTouch(what, 0, 0, 0);
        motion.wake();
    }

    /** {@code null} for a track without one. */
    void cover(Bitmap bitmap) {
        picture = bitmap;
        given = true;
        start();
        painter.post(() -> {
            int width = bitmap == null ? 0 : bitmap.getWidth();
            int[] pixels = new int[bitmap == null ? 0 : width * bitmap.getHeight()];
            if (bitmap != null) bitmap.getPixels(pixels, 0, width, 0, 0, width, bitmap.getHeight());
            next = Native.artCover(pixels, width);
            post(this::redraw);
        });
    }

    /** On its way to the thread that draws. */
    private volatile byte[] next;
    private Bitmap picture;
    private boolean given;

    void redraw() {
        stale = true;
        motion.wake();
    }

    private void start() {
        if (thread != null) return;
        thread = new HandlerThread("3D cover", android.os.Process.THREAD_PRIORITY_DISPLAY);
        thread.start();
        painter = new Handler(thread.getLooper());
    }

    @Override
    protected void onAttachedToWindow() {
        super.onAttachedToWindow();
        if (thread == null && given) cover(picture);
    }

    @Override
    protected void onDetachedFromWindow() {
        super.onDetachedFromWindow();
        if (thread == null) return;
        SurfaceTexture surface = getSurfaceTexture();
        painter.post(() -> {
            if (paint != null) paint.close();
            paint = null;
            if (surface != null) surface.release();
        });
        thread.quitSafely();
        thread = null;
        Native.artTouch(5, 0, 0, 0);
    }

    @Override
    public void onVisibilityAggregated(boolean visible) {
        super.onVisibilityAggregated(visible);
        shown = visible;
        follow();
        if (!visible && thread != null) painter.post(() -> {
            if (paint != null && paint.attached()) paint.hide();
        });
    }

    private void follow() {
        stale = true;
        motion.follow(this, shown && size > 0, 0);
    }

    // The surface.

    @Override
    public void onSurfaceTextureAvailable(SurfaceTexture surface, int width, int height) {
        int wanted = (Math.min(width, height) + STEP - 1) / STEP * STEP;
        attach(surface, Math.max(SMALLEST, Math.min(LARGEST, wanted)));
    }

    private void attach(SurfaceTexture surface, int size) {
        this.size = size;
        slow = 0;
        start();
        painter.post(() -> guard(() -> {
            if (paint == null) paint = new ArtPainter();
            paint.attach(surface, size);
        }));
        follow();
    }

    @Override
    public void onSurfaceTextureSizeChanged(SurfaceTexture surface, int width, int height) {
        onSurfaceTextureAvailable(surface, width, height);
    }

    @Override
    public boolean onSurfaceTextureDestroyed(SurfaceTexture surface) {
        size = 0;
        follow();
        // Its last work is to let go of the surface.
        if (thread == null) return false;
        painter.post(() -> {
            if (paint != null) paint.detach();
            surface.release();
        });
        return false;
    }

    @Override
    public void onSurfaceTextureUpdated(SurfaceTexture surface) {}

    /** Whatever goes wrong in a driver, the flat cover is still there. */
    private void guard(Runnable work) {
        try {
            work.run();
        } catch (RuntimeException e) {
            Log.w("Pawse", "3D cover", e);
            post(failed);
        }
    }

    // Motion.

    @Override
    public boolean smooth() {
        return true;
    }

    @Override
    public boolean restless() {
        return restless || busy || stale;
    }

    @Override
    public void frame() {
        if (busy || size == 0 || thread == null) return;
        long now = System.nanoTime();
        float seconds = Math.min(100_000_000, now - last) / 1e9f;
        last = now;
        int style = Math.max(0, STYLES.indexOf(settings.text("cover_art_3d_style")));
        int state = Native.artFrame(style, seconds, player.isPlaying(), size, globals);
        restless = (state & 1) != 0;
        if (state == 0 && !stale) return;
        stale = false;
        busy = true;
        painter.post(() -> {
            long[] took = {0};
            guard(() -> {
                if (paint == null || !paint.attached()) return;
                byte[] arrived = next;
                if (arrived != null) {
                    next = null;
                    paint.cover(arrived);
                }
                // The first cover instead of a placeholder that flashes up.
                if (!paint.covered()) return;
                long start = System.nanoTime();
                paint.draw(style, globals);
                if (arrived == null) took[0] = System.nanoTime() - start;
            });
            post(() -> drawn(took[0]));
        });
    }

    private void drawn(long took) {
        busy = false;
        slow = took > SLOW_NS ? slow + 1 : Math.max(0, slow - 1);
        if (slow < PATIENCE || size <= SMALLEST || !isAvailable()) return;
        Log.i("Pawse", "3D cover: " + took / 1_000_000 + " ms a frame, a smaller one now");
        attach(getSurfaceTexture(), Math.max(SMALLEST, size * 3 / 4 / STEP * STEP));
    }

    // Fingers.

    @SuppressLint("ClickableViewAccessibility") // The detector clicks.
    @Override
    public boolean onTouchEvent(MotionEvent event) {
        // Before the detector, for which the second tap may turn it back.
        if (event.getActionMasked() == MotionEvent.ACTION_DOWN) Native.artTouch(0, 0, 0, 0);
        gestures.onTouchEvent(event);
        float dp = getResources().getDisplayMetrics().density;
        switch (event.getActionMasked()) {
            case MotionEvent.ACTION_DOWN -> getParent().requestDisallowInterceptTouchEvent(true);
            case MotionEvent.ACTION_MOVE -> Native.artTouch(1, (event.getX() - touchX) / dp,
                    (event.getY() - touchY) / dp, (event.getEventTime() - touchTime) / 1000f);
            case MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> Native.artTouch(2, 0, 0, 0);
            default -> {
                return true;
            }
        }
        touchX = event.getX();
        touchY = event.getY();
        touchTime = event.getEventTime();
        motion.wake();
        return true;
    }
}
