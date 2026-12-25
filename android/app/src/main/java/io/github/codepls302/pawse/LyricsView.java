package io.github.codepls302.pawse;

import android.animation.ValueAnimator;
import android.annotation.SuppressLint;
import android.graphics.BlurMaskFilter;
import android.graphics.Canvas;
import android.graphics.LinearGradient;
import android.graphics.Paint;
import android.graphics.Shader;
import android.graphics.Typeface;
import android.os.Build;
import android.os.SystemClock;
import android.text.Layout;
import android.text.StaticLayout;
import android.text.TextPaint;
import android.view.GestureDetector;
import android.view.MotionEvent;
import android.view.View;
import android.widget.OverScroller;

import org.json.JSONArray;
import org.json.JSONObject;

import java.util.ArrayList;
import java.util.List;

/**
 * The words, following the music. Everything is drawn here rather than by a list of text
 * views, because a line is filled as it is sung and the lines move one after another.
 *
 * <p>It draws continuously only while something changes: during a fill, a scroll or the wave.
 * Otherwise it sleeps until the next line is due.
 */
final class LyricsView extends View {
    /** Where the current line sits. Like the numbers below it is the desktop's. */
    private static final float ANCHOR = 0.4f;
    private static final float FADE_ABOVE = 0.12f, FADE_BELOW = 0.3f;
    private static final float BACKING_SCALE = 0.8f, BACKING_ALPHA = 0.7f;
    private static final int EARLY_MS = 50;
    private static final int SCROLL_MS = 360;
    /** The phone is held closer than a screen on a desk, but its text is smaller too. */
    private static final float SCALE = 1.35f;
    private static final float BLUR_STEP = 1.5f, BLUR_MOST = 7;
    private static final int FILL_FRAME_MS = 16;

    // The wave of lyrics_wave.rs.
    private static final double RESPONSE = 0.62, DAMPING = 0.84;
    private static final float ROW_PITCH_EM = 2, ROW_DELAY = 0.05f, MAX_DELAY = 0.4f, MAX_ROWS = 4;
    private static final double OMEGA = 2 * Math.PI / RESPONSE;
    private static final double DAMPED = OMEGA * Math.sqrt(1 - DAMPING * DAMPING);
    private static final double SETTLED = Math.log(1 / (0.005 * Math.sqrt(1 - DAMPING * DAMPING))) / (DAMPING * OMEGA);

    private static final class Line {
        String text, backing;
        /** Milliseconds; -1 for a line without a time. */
        long time, until, fillStart, fillSpan;
        boolean pause;
        long[][] words, backingWords;
        StaticLayout layout, backingLayout;
        float top, height;
    }

    /** One step of the page that the lines still have to catch up with. */
    private record Shift(long start, float from, float amount) {}

    private final Player player;
    private final Settings settings;
    private final TextPaint paint = new TextPaint(Paint.ANTI_ALIAS_FLAG);
    private final TextPaint small = new TextPaint(Paint.ANTI_ALIAS_FLAG);
    private final OverScroller scroller;
    private final GestureDetector gestures;
    private final long[] state = new long[Player.STATE];
    private final List<Line> lines = new ArrayList<>();
    private final List<Shift> shifts = new ArrayList<>();
    private final float dp;
    private final Runnable followChanged;
    private ValueAnimator scrolling;
    private boolean synced, following = true, touched;
    private int active = -1;
    private float scroll, length;
    /** Where the listener asked to go, until the player is there. */
    private long asked = -1;

    LyricsView(MainActivity app, Runnable followChanged) {
        super(app);
        player = app.player;
        settings = player.settings;
        this.followChanged = followChanged;
        dp = app.ui.dp;
        scroller = new OverScroller(app);
        gestures = new GestureDetector(app, new GestureDetector.SimpleOnGestureListener() {
            @Override
            public boolean onDown(MotionEvent event) {
                scroller.forceFinished(true);
                return true;
            }

            @Override
            public boolean onScroll(MotionEvent from, MotionEvent to, float x, float y) {
                follow(false);
                scrollTo(scroll + y);
                return true;
            }

            @Override
            public boolean onFling(MotionEvent from, MotionEvent to, float x, float y) {
                follow(false);
                scroller.fling(0, Math.round(scroll), 0, Math.round(-y), 0, 0, 0, Math.round(furthest()));
                postInvalidateOnAnimation();
                return true;
            }

            @Override
            public boolean onSingleTapUp(MotionEvent event) {
                tapped(event.getY());
                return true;
            }
        });
    }

    void show(JSONObject lyrics) {
        lines.clear();
        synced = lyrics.optBoolean("synced");
        for (JSONObject row : Json.objects(lyrics.optJSONArray("rows"))) {
            Line line = new Line();
            line.text = Json.text(row, "text");
            line.backing = Json.text(row, "backing");
            line.time = row.isNull("time") ? -1 : row.optLong("time");
            line.until = row.isNull("until") ? -1 : row.optLong("until");
            line.pause = row.optBoolean("break");
            JSONArray fill = row.optJSONArray("fill");
            line.fillStart = fill == null ? -1 : fill.optLong(0);
            line.fillSpan = fill == null ? 0 : fill.optLong(1);
            line.words = words(row.optJSONArray("words"));
            line.backingWords = words(row.optJSONArray("backing_words"));
            lines.add(line);
        }
        active = -1;
        scroll = 0;
        shifts.clear();
        following = synced;
        followChanged.run();
        arrange();
        invalidate();
    }

    private static long[][] words(JSONArray list) {
        long[][] words = new long[list == null ? 0 : list.length()][4];
        for (int i = 0; i < words.length; i++) {
            JSONArray word = list.optJSONArray(i);
            for (int j = 0; j < 4; j++) words[i][j] = word.optLong(j);
        }
        return words;
    }

    boolean isEmpty() {
        return lines.isEmpty();
    }

    boolean following() {
        return following || !synced;
    }

    void follow(boolean on) {
        touched = !on;
        if (following == on || !synced) return;
        following = on;
        if (on) active = -1;
        else shifts.clear();
        followChanged.run();
        invalidate();
    }

    /** The size, the face or the width changed. */
    void arrange() {
        int width = getWidth() - Math.round(40 * dp);
        if (width <= 0) return;
        float size = settings.number("lyrics_font_size") * SCALE * dp * getResources().getConfiguration().fontScale;
        int style = settings.on("lyrics_italic") ? Typeface.ITALIC : Typeface.NORMAL;
        Typeface face = Typeface.create(settings.on("lyrics_bold") ? Ui.medium : Ui.plain, style);
        paint.setTextSize(size);
        paint.setTypeface(face);
        small.setTextSize(size * BACKING_SCALE);
        small.setTypeface(face);
        float y = 0;
        for (Line line : lines) {
            line.layout = layout(line.pause ? "• • •" : line.text, paint, width);
            line.backingLayout = line.backing.isEmpty() ? null : layout(line.backing, small, width);
            line.top = y;
            line.height = line.layout.getHeight() + (line.backingLayout == null ? 0 : line.backingLayout.getHeight());
            y += line.height + size * 0.55f;
        }
        length = y;
        active = -1;
        invalidate();
    }

    private static StaticLayout layout(String text, TextPaint paint, int width) {
        return StaticLayout.Builder.obtain(text, 0, text.length(), paint, width)
                .setAlignment(Layout.Alignment.ALIGN_NORMAL).setLineSpacing(0, 1.05f).build();
    }

    @Override
    protected void onSizeChanged(int width, int height, int oldWidth, int oldHeight) {
        arrange();
    }

    private float furthest() {
        if (lines.isEmpty()) return 0;
        return synced ? lines.get(lines.size() - 1).top : Math.max(0, length + 24 * dp - getHeight());
    }

    private void scrollTo(float to) {
        scroll = Math.min(furthest(), Math.max(0, to));
        invalidate();
    }

    @SuppressLint("ClickableViewAccessibility") // The seek bar does the same for everybody.
    @Override
    public boolean onTouchEvent(MotionEvent event) {
        return gestures.onTouchEvent(event);
    }

    private void tapped(float y) {
        if (!synced) return;
        float at = y + scroll - origin();
        for (Line line : lines) {
            if (line.time < 0 || at < line.top || at > line.top + line.height) continue;
            asked = line.time;
            player.seek(line.time);
            follow(true);
            active = -1;
            invalidate();
            return;
        }
    }

    /** Where the first line is with nothing scrolled. */
    private float origin() {
        return synced ? getHeight() * ANCHOR : 12 * dp;
    }

    private long position() {
        if (!player.now(state)) return 0;
        if (asked >= 0 && Math.abs(state[1] - asked) < 1500) asked = -1;
        return asked >= 0 ? asked : state[1];
    }

    void playerChanged() {
        invalidate();
    }

    @Override
    protected void onDraw(Canvas canvas) {
        removeCallbacks(wake);
        if (lines.isEmpty() || getWidth() == 0) return;
        long now = SystemClock.uptimeMillis(), position = synced ? position() : 0;
        boolean moving = false;
        if (scroller.computeScrollOffset()) {
            scroll = scroller.getCurrY();
            moving = true;
        }
        if (synced) followTo(position, now);
        shifts.removeIf(shift -> now - shift.start > (MAX_DELAY + SETTLED) * 1000);
        moving |= !shifts.isEmpty();

        boolean filling = false;
        float anchor = getHeight() * ANCHOR;
        for (int i = 0; i < lines.size(); i++) {
            Line line = lines.get(i);
            float y = origin() + line.top - scroll;
            if (y > getHeight() + reach() || y + line.height < -reach()) continue;
            y += offset(y, anchor, now);
            float alpha = synced ? edge(y, line.height) : 1;
            if (alpha <= 0.02f) continue;
            // A line that is still being sung when the next one starts stays lit.
            boolean lit = synced && (i == active || i < active && line.until > position);
            filling |= draw(canvas, line, i, y, alpha, lit, position);
        }
        boolean playing = player.isPlaying();
        if (moving) postInvalidateOnAnimation();
        else if (playing && filling) postDelayed(wake, FILL_FRAME_MS);
        else if (playing && synced) sleep(position);
    }

    private final Runnable wake = this::invalidate;

    private void sleep(long position) {
        long next = 1000;
        for (Line line : lines) {
            if (line.time - EARLY_MS > position) {
                next = Math.min(next, line.time - EARLY_MS - position);
                break;
            }
        }
        postDelayed(wake, Math.max(8, next));
    }

    @Override
    public void onVisibilityAggregated(boolean visible) {
        super.onVisibilityAggregated(visible);
        if (visible) invalidate();
        else removeCallbacks(wake);
    }

    // Moving with the music.

    private void followTo(long position, long now) {
        int wanted = -1;
        for (int i = 0; i < lines.size(); i++) {
            long time = lines.get(i).time;
            if (time >= 0 && time <= position + EARLY_MS) wanted = i;
        }
        if (wanted == active) return;
        boolean first = active < 0;
        active = wanted;
        if (!following || wanted < 0) return;
        Line line = lines.get(wanted);
        float to = Math.min(furthest(), Math.max(0, line.top)), step = to - scroll;
        if (Math.abs(step) < 1) return;
        boolean still = !ValueAnimator.areAnimatorsEnabled();
        float em = paint.getTextSize();
        if (scrolling != null) scrolling.cancel();
        if (still || first && scroll == 0) {
            scroll = to;
        } else if (settings.on("lyrics_wave") && Math.abs(step) <= em * ROW_PITCH_EM * MAX_ROWS) {
            shifts.add(new Shift(now, -scroll, step));
            scroll = to;
        } else {
            scrolling = ValueAnimator.ofFloat(scroll, to).setDuration(SCROLL_MS);
            scrolling.addUpdateListener(animator -> {
                if (following) scrollTo((float) animator.getAnimatedValue());
            });
            scrolling.start();
        }
    }

    private float reach() {
        float reach = 0;
        for (Shift shift : shifts) reach += Math.abs(shift.amount);
        return reach;
    }

    /** How far a line is behind: those further down start later. */
    private float offset(float y, float anchor, long now) {
        float offset = 0;
        for (Shift shift : shifts) {
            float rows = Math.max(0, (y + shift.amount - anchor) / (paint.getTextSize() * ROW_PITCH_EM));
            float delay = Math.min(MAX_DELAY, rows * ROW_DELAY);
            offset += shift.amount * (1 - spring((now - shift.start) / 1000f - delay));
        }
        return offset;
    }

    private static float spring(float t) {
        if (t <= 0) return 0;
        double decay = Math.exp(-DAMPING * OMEGA * t);
        return (float) (1 - decay * (Math.cos(DAMPED * t) + DAMPING * OMEGA / DAMPED * Math.sin(DAMPED * t)));
    }

    private float edge(float y, float height) {
        float above = (y + height) / (getHeight() * FADE_ABOVE);
        float below = (getHeight() - y) / (getHeight() * FADE_BELOW);
        return Math.min(1, Math.max(0, Math.min(above, below)));
    }

    // One line.

    /** Returns whether it changes with every moment. */
    private boolean draw(Canvas canvas, Line line, int index, float y, float alpha, boolean lit, long position) {
        int sung = Theme.color(Theme.ACCENT), muted = Theme.color(Theme.MUTED), plain = Theme.color(Theme.TEXT);
        boolean karaoke = lit && settings.on("lyrics_karaoke_fill") && (line.fillStart >= 0 || line.words.length > 0);
        int color = !synced ? plain : lit ? karaoke ? Theme.mix(muted, Theme.color(Theme.BACKGROUND), 0.15f) : sung
                : settings.on("lyrics_dim_inactive") ? muted : plain;
        blur(lit || !synced ? 0 : Math.abs(index - active));
        canvas.save();
        canvas.translate(20 * dp, y);
        text(canvas, line.layout, paint, line.words, line, karaoke, sung, color, alpha, position);
        if (line.backingLayout != null) {
            canvas.translate(0, line.layout.getHeight());
            boolean fills = karaoke && line.backingWords.length > 0;
            text(canvas, line.backingLayout, small, line.backingWords, line, fills, sung, color,
                    alpha * BACKING_ALPHA, position);
        }
        canvas.restore();
        return karaoke;
    }

    private void blur(int distance) {
        BlurMaskFilter filter = null;
        if (settings.on("lyrics_blur") && !touched && distance > 0 && active >= 0 && Build.VERSION.SDK_INT >= 28) {
            filter = new BlurMaskFilter(Math.min(BLUR_MOST, distance * BLUR_STEP) * dp, BlurMaskFilter.Blur.NORMAL);
        }
        paint.setMaskFilter(filter);
        small.setMaskFilter(filter);
    }

    private void text(Canvas canvas, StaticLayout layout, TextPaint paint, long[][] words, Line line, boolean fill,
            int sung, int rest, float alpha, long position) {
        int strength = Math.round(255 * alpha);
        paint.setShader(null);
        if (!fill) {
            paint.setColor(Theme.faded(rest, strength));
            layout.draw(canvas);
            return;
        }
        float total = 0, done = 0;
        for (int i = 0; i < layout.getLineCount(); i++) total += layout.getLineWidth(i);
        float share = line.fillSpan <= 0 ? 1 : Math.min(1, Math.max(0, (position - line.fillStart) / (float) line.fillSpan));
        for (int i = 0; i < layout.getLineCount(); i++) {
            float left = layout.getLineLeft(i), width = layout.getLineWidth(i);
            float to = words.length > 0 ? sungTo(layout, i, words, position)
                    : left + Math.min(width, Math.max(0, share * total - done));
            done += width;
            float soft = 6 * dp;
            boolean mirrored = layout.getParagraphDirection(i) < 0;
            if (mirrored) to = 2 * left + width - to;
            int from = Theme.faded(sung, strength), until = Theme.faded(rest, strength);
            // At the ends the soft edge must be out of the line altogether.
            float middle = to <= left ? left - soft : to >= left + width ? left + width + soft : to;
            paint.setShader(new LinearGradient(middle - soft, 0, middle + soft, 0,
                    mirrored ? until : from, mirrored ? from : until, Shader.TileMode.CLAMP));
            paint.setColor(0xffffffff);
            canvas.save();
            float bleed = paint.getTextSize() * 0.25f;
            canvas.clipRect(-bleed, i == 0 ? -bleed : layout.getLineTop(i), layout.getWidth() + bleed, layout.getLineBottom(i));
            layout.draw(canvas);
            canvas.restore();
        }
        paint.setShader(null);
    }

    /** How far the words of one line on screen are sung, as a place across. */
    private static float sungTo(StaticLayout layout, int line, long[][] words, long position) {
        int start = layout.getLineStart(line), end = layout.getLineEnd(line);
        float at = layout.getLineLeft(line);
        for (long[] word : words) {
            if (word[1] <= start || word[0] >= end) continue;
            if (position < word[2]) break;
            int first = (int) Math.max(word[0], start), last = (int) Math.min(word[1], end);
            float a = layout.getPrimaryHorizontal(first);
            float b = last >= end ? layout.getLineRight(line) : layout.getPrimaryHorizontal(last);
            float share = word[3] <= word[2] ? 1 : Math.min(1, (position - word[2]) / (float) (word[3] - word[2]));
            at = a + (b - a) * share;
        }
        return at;
    }
}
