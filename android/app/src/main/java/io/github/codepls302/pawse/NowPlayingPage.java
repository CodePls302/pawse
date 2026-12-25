package io.github.codepls302.pawse;

import static io.github.codepls302.pawse.Words.tr;

import android.annotation.SuppressLint;
import android.content.Context;
import android.content.res.Configuration;
import android.graphics.Bitmap;
import android.view.GestureDetector;
import android.view.Gravity;
import android.view.MotionEvent;
import android.view.View;
import android.view.ViewGroup;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.SeekBar;
import android.widget.TextView;

import org.json.JSONObject;

import java.util.Locale;

/**
 * The track that is playing, across the whole screen. A tap on the cover turns it into the
 * desktop's cover view: the cover, the spectrum, and of the rest only what the settings say.
 */
final class NowPlayingPage extends Page {
    private static final int[] REPEAT_ICONS = {
        R.drawable.repeat, R.drawable.repeat, R.drawable.repeat_one, R.drawable.stop_after,
    };
    private static final String[] REPEAT_NAMES = {"repeat_off", "repeat_all", "repeat_one", "stop_after_track"};
    private static final int COVER_KEEP = 140;

    private final Settings settings;
    private final ImageView cover;
    private final TextView title, artist, third, elapsed, length;
    private final SeekBar seek;
    private final ImageView exact, like, shuffle, repeat, play;
    private final SpectrumView spectrum;
    private final Stack stack;
    private final LinearLayout layout, controls, names, times, transport;
    private final long[] state = new long[Player.STATE];
    private final Runnable tick = this::tick;
    private ImageView cast;
    private Row shown;
    /** The cover as an object, once that is wanted. */
    private ArtView art;
    private Bitmap picture;
    private boolean dragging, liked, coverView, artFails;

    NowPlayingPage(MainActivity app) {
        super(app);
        settings = player.settings;
        cover = new ImageView(app);
        cover.setScaleType(ImageView.ScaleType.CENTER_CROP);
        cover.setContentDescription(tr("cover_mode"));
        Ui.round(cover, ui.px(12));
        spectrum = new SpectrumView(app, app.motion);
        spectrum.setOnClickListener(v -> setCoverView(!coverView));
        spectrum.setOnLongClickListener(v -> {
            // There a finger that stays is reading a frequency; the menu is in the bar as well.
            if (Theme.spectrum.optBoolean("readout")) return false;
            app.menus.spectrum();
            return true;
        });
        stack = new Stack(app);
        stack.addView(cover);
        stack.addView(spectrum);
        listenToCover();

        title = ui.text("", 22, Theme.TEXT, true);
        artist = ui.text("", 16, Theme.MUTED, false);
        artist.setOnClickListener(v -> app.menus.openRelated(state[0], true));
        third = ui.text("", 12, Theme.MUTED, false);
        like = ui.icon(R.drawable.heart, "", Theme.MUTED, v -> toggleLike());
        exact = ui.icon(R.drawable.exact, tr("bit_perfect.not_bit_perfect"), Theme.MUTED, v -> app.menus.exact());
        exact.setLayoutParams(ui.size(ui.px(48), ui.px(48)));
        names = ui.row(ui.column(title, artist, third), exact, like);
        names.getChildAt(0).setLayoutParams(ui.rest());
        like.setLayoutParams(ui.size(ui.px(48), ui.px(48)));

        seek = Ui.colored(new SeekBar(app), Theme.ACCENT);
        seek.setPadding(ui.px(8), ui.px(8), ui.px(8), ui.px(8));
        seek.setContentDescription(tr("android.position"));
        elapsed = ui.text("", 12, Theme.MUTED, false);
        length = ui.text("", 12, Theme.MUTED, false);
        seek.setOnSeekBarChangeListener(new SeekBar.OnSeekBarChangeListener() {
            @Override
            public void onProgressChanged(SeekBar bar, int progress, boolean byUser) {
                if (!byUser) return;
                elapsed.setText(time(progress));
                // Keys and accessibility actions move it without a drag.
                if (!dragging) player.seek(progress);
            }

            @Override
            public void onStartTrackingTouch(SeekBar bar) {
                dragging = true;
            }

            @Override
            public void onStopTrackingTouch(SeekBar bar) {
                dragging = false;
                player.seek(bar.getProgress());
            }
        });
        times = ui.row(elapsed, new View(app), length);
        // Its own height would be all there is.
        times.getChildAt(1).setLayoutParams(new LinearLayout.LayoutParams(0, 1, 1));
        times.setPadding(ui.px(8), 0, ui.px(8), ui.px(6));

        shuffle = ui.icon(R.drawable.shuffle, tr("shuffle"), Theme.MUTED,
                v -> player.modes(state[4] == 0, (int) state[5]));
        repeat = ui.icon(R.drawable.repeat, "", Theme.MUTED,
                v -> player.modes(state[4] != 0, ((int) state[5] + 1) % REPEAT_ICONS.length));
        play = ui.icon(R.drawable.play, tr("play"), Theme.ACCENT, v -> player.toggle());
        View previous = ui.icon(R.drawable.previous, tr("previous"), Theme.TEXT, v -> player.skip(false));
        View next = ui.icon(R.drawable.next, tr("next"), Theme.TEXT, v -> player.skip(true));
        transport = ui.row();
        transport.setGravity(Gravity.CENTER);
        View[] buttons = {shuffle, previous, play, next, repeat};
        int[] sizes = {48, 60, 76, 60, 48};
        for (int i = 0; i < buttons.length; i++) {
            LinearLayout.LayoutParams size = ui.size(ui.px(sizes[i]), ui.px(sizes[i]));
            if (i > 0) size.leftMargin = ui.px(6);
            transport.addView(buttons[i], size);
        }

        controls = ui.column(names);
        controls.setGravity(Gravity.CENTER_VERTICAL);
        controls.addView(seek, ui.size(Ui.MATCH, ui.px(36)));
        controls.addView(times);
        controls.addView(transport);

        showArt();
        layout = ui.row(stack, controls);
        view = layout;
        resized();
        arrange();
        playerChanged();
        view.addOnAttachStateChangeListener(new View.OnAttachStateChangeListener() {
            @Override
            public void onViewAttachedToWindow(View v) {
                tick();
            }

            @Override
            public void onViewDetachedFromWindow(View v) {
                v.removeCallbacks(tick);
            }
        });
    }

    /** The cover, square in whatever space there is, and the spectrum where its style wants it. */
    private final class Stack extends ViewGroup {
        Stack(Context context) {
            super(context);
        }

        @Override
        protected void onMeasure(int widthSpec, int heightSpec) {
            setMeasuredDimension(MeasureSpec.getSize(widthSpec), MeasureSpec.getSize(heightSpec));
        }

        @Override
        protected void onLayout(boolean changed, int left, int top, int right, int bottom) {
            int width = right - left, height = bottom - top;
            JSONObject look = Theme.spectrum;
            String slot = look.optBoolean("visible") ? look.optString("slot") : "";
            float gap = (float) look.optDouble("gap") * ui.dp, block = 0;
            if (slot.equals("below") || slot.equals("strip")) {
                block = Math.min(Math.max(height * (float) look.optDouble("share"), (float) look.optDouble("min") * ui.dp),
                        (float) look.optDouble("max") * ui.dp);
                // A small screen shows a smaller spectrum rather than none.
                block = Math.min(block, height - ui.px(COVER_KEEP) - gap);
                if (block < ui.px(32)) block = 0;
            }
            float taken = block == 0 ? 0 : block + gap;
            int side = Math.round(Math.min(width, height - taken));
            int x = (width - side) / 2, y = Math.round((height - taken - side) / 2);
            place(cover, x, y, side, side);
            if (art != null) place(art, x, y, side, side);
            boolean overlay = slot.equals("overlay");
            spectrum.setVisibility(overlay || block > 0 ? VISIBLE : INVISIBLE);
            if (overlay) place(spectrum, x, y, side, side);
            else if (slot.equals("strip")) place(spectrum, 0, height - Math.round(block), width, Math.round(block));
            else place(spectrum, 0, Math.round(y + side + gap), width, Math.round(block));
        }

        private void place(View child, int x, int y, int width, int height) {
            child.measure(MeasureSpec.makeMeasureSpec(width, MeasureSpec.EXACTLY),
                    MeasureSpec.makeMeasureSpec(height, MeasureSpec.EXACTLY));
            child.layout(x, y, x + width, y + height);
        }
    }

    /** Tap for the cover view, swipe across for the next or previous track, down to close. */
    @SuppressLint("ClickableViewAccessibility") // The buttons below do the same.
    private void listenToCover() {
        GestureDetector gestures = new GestureDetector(app, new GestureDetector.SimpleOnGestureListener() {
            @Override
            public boolean onDown(MotionEvent event) {
                return true;
            }

            @Override
            public boolean onSingleTapUp(MotionEvent event) {
                cover.performClick();
                return true;
            }

            @Override
            public boolean onFling(MotionEvent from, MotionEvent to, float x, float y) {
                if (Math.abs(x) > Math.abs(y)) player.skip(x < 0);
                else if (y > 0) app.close(NowPlayingPage.this);
                return true;
            }
        });
        cover.setOnClickListener(v -> setCoverView(!coverView));
        cover.setOnTouchListener((v, event) -> gestures.onTouchEvent(event));
    }

    /** The object instead of the flat cover, or the other way round. */
    private void showArt() {
        boolean wanted = settings.on("cover_art_3d_enabled") && !artFails;
        if (wanted == (art != null)) return;
        cover.setVisibility(wanted ? View.INVISIBLE : View.VISIBLE);
        if (wanted) {
            art = new ArtView(app, app.motion, player, () -> {
                if (artFails) return;
                artFails = true;
                showArt();
                app.say(tr("phone.art_failed"));
            });
            art.setContentDescription(tr("cover_mode"));
            art.setOnClickListener(v -> setCoverView(!coverView));
            art.setOnLongClickListener(v -> {
                app.menus.art(art);
                return true;
            });
            stack.addView(art, 1);
            if (shown != null) art.cover(picture);
        } else {
            stack.removeView(art);
            art = null;
        }
    }

    private void setCoverView(boolean on) {
        coverView = on;
        arrange();
        app.showBar();
    }

    @Override
    boolean bare() {
        return coverView;
    }

    @Override
    boolean back() {
        if (!coverView) return false;
        setCoverView(false);
        return true;
    }

    /** What is there, by the settings. */
    private void arrange() {
        boolean progress = !coverView || settings.on("cover_show_progress");
        boolean buttons = !coverView || settings.on("cover_show_controls");
        boolean modes = !coverView && settings.on("show_repeat_shuffle");
        artist.setVisibility(!coverView || settings.on("cover_show_artist") ? View.VISIBLE : View.GONE);
        third.setVisibility(coverView || settings.text("now_playing_details").equals("hidden") ? View.GONE : View.VISIBLE);
        exact.setVisibility(!coverView && settings.on("exact_usb") ? View.VISIBLE : View.GONE);
        like.setVisibility(!coverView && settings.on("liked_enabled") ? View.VISIBLE : View.GONE);
        seek.setVisibility(progress ? View.VISIBLE : View.GONE);
        times.setVisibility(progress && !coverView && settings.on("show_time_labels") ? View.VISIBLE : View.GONE);
        transport.setVisibility(buttons ? View.VISIBLE : View.GONE);
        shuffle.setVisibility(modes ? View.VISIBLE : View.INVISIBLE);
        repeat.setVisibility(modes ? View.VISIBLE : View.INVISIBLE);
        int side = ui.px(coverView ? 12 : 24);
        layout.setPadding(side, ui.px(4), side, ui.px(16));
        stack.requestLayout();
    }

    @Override
    void settingChanged(String key) {
        showArt();
        if (art != null) art.redraw();
        arrange();
        tick();
    }

    @Override
    void styled() {
        stack.requestLayout();
        if (art != null) {
            // The one that is drawn for tracks without a cover has the colours of the theme.
            if (shown != null && shown.cover() == 0) art.cover(null);
            art.redraw();
        }
        if (shown != null) {
            showLiked(liked);
            showModes();
        }
    }

    @Override
    void resized() {
        boolean wide = app.getResources().getConfiguration().orientation == Configuration.ORIENTATION_LANDSCAPE;
        layout.setOrientation(wide ? LinearLayout.HORIZONTAL : LinearLayout.VERTICAL);
        stack.setLayoutParams(wide
                ? new LinearLayout.LayoutParams(0, Ui.MATCH, 1.2f)
                : new LinearLayout.LayoutParams(Ui.MATCH, 0, 1));
        LinearLayout.LayoutParams rest = wide
                ? new LinearLayout.LayoutParams(0, Ui.MATCH, 1)
                : new LinearLayout.LayoutParams(Ui.MATCH, Ui.WRAP);
        rest.setMargins(wide ? ui.px(28) : 0, wide ? 0 : ui.px(14), 0, 0);
        controls.setLayoutParams(rest);
    }

    @Override
    void actions(LinearLayout bar) {
        bar.addView(cast = ui.icon(R.drawable.cast, tr("phone.cast_title"), Theme.MUTED,
                v -> app.open(new PlayOnPage(app))));
        showDevice();
        bar.addView(ui.icon(R.drawable.lyrics, tr("lyrics"), Theme.MUTED, v -> app.open(new LyricsPage(app))));
        bar.addView(ui.icon(R.drawable.spectrum, tr("spectrum.title"), Theme.MUTED, v -> app.menus.spectrum()));
        bar.addView(ui.icon(R.drawable.queue, tr("queue"), Theme.MUTED,
                v -> app.open(new ListPage(app, ListPage.QUEUE))));
        bar.addView(ui.icon(R.drawable.more, tr("android.more"), Theme.MUTED, v -> menu()));
    }

    private void menu() {
        Row track = player.current();
        if (track == null) return;
        app.menus.playing(track, liked);
    }

    @Override
    void playerChanged() {
        if (!player.now(state)) {
            app.close(this);
            return;
        }
        Row row = player.current();
        if (row != null && row != shown) {
            boolean sameCover = shown != null && shown.cover() == row.cover();
            shown = row;
            title.setText(row.title);
            artist.setText(row.detail);
            seek.setMax(Integer.parseInt(row.trail));
            length.setText(time(Long.parseLong(row.trail)));
            if (!sameCover) showCover(row);
            readLiked();
        }
        play.setImageResource(player.isPlaying() ? R.drawable.pause : R.drawable.play);
        play.setContentDescription(tr(player.isPlaying() ? "pause" : "play"));
        showModes();
        showDevice();
        tick();
    }

    private void showDevice() {
        if (cast != null) Ui.colored(cast, player.isCasting() ? Theme.ACCENT : Theme.MUTED);
    }

    private void showExact(JSONObject now) {
        boolean perfect = now.optBoolean("perfect");
        Ui.colored(exact, perfect ? Theme.ACCENT : Theme.MUTED);
        exact.setAlpha(perfect ? 1f : 0.55f);
        exact.setContentDescription(now.optString("title"));
        exact.setTooltipText(now.optString("title"));
    }

    private void showModes() {
        Ui.colored(shuffle, state[4] != 0 ? Theme.ACCENT : Theme.MUTED);
        shuffle.setAlpha(state[4] != 0 ? 1f : 0.55f);
        shuffle.setSelected(state[4] != 0);
        int mode = (int) state[5];
        Ui.colored(repeat, mode != 0 ? Theme.ACCENT : Theme.MUTED);
        repeat.setAlpha(mode != 0 ? 1f : 0.55f);
        repeat.setImageResource(REPEAT_ICONS[mode]);
        repeat.setContentDescription(tr(REPEAT_NAMES[mode]));
        repeat.setTooltipText(tr(REPEAT_NAMES[mode]));
    }

    @Override
    void reload() {
        if (shown != null) readLiked();
    }

    private void readLiked() {
        Row row = shown;
        player.load(() -> Native.liked(row.id), on -> {
            if (shown == row) showLiked(on);
        });
    }

    private void showCover(Row row) {
        Bitmap ready = row.cover() == 0 ? null : Covers.cached(row.cover(), 1);
        if (ready != null) setCover(ready);
        else placeholder();
        // Not the small one first, that would be seen to change on a slow turn.
        if (row.cover() == 0 && art != null) art.cover(null);
        if (row.cover() == 0) return;
        int width = Math.min(art == null ? 1440 : 1024, app.getResources().getDisplayMetrics().widthPixels);
        Covers.original(row.id, width, bitmap -> {
            if (shown != row) return;
            setCover(bitmap);
            if (art != null) art.cover(bitmap);
        });
    }

    private void setCover(Bitmap bitmap) {
        picture = bitmap;
        cover.setTag(null);
        cover.setImageTintList(null);
        cover.setBackground(null);
        cover.setPadding(0, 0, 0, 0);
        cover.setImageBitmap(bitmap);
    }

    private void placeholder() {
        picture = null;
        int inset = ui.px(90);
        cover.setPadding(inset, inset, inset, inset);
        cover.setBackgroundColor(Theme.faded(Theme.color(Theme.SURFACE), 180));
        cover.setImageResource(R.drawable.notes);
        Ui.colored(cover, Theme.MUTED);
    }

    private void toggleLike() {
        boolean on = !liked;
        showLiked(on);
        app.like(state[0], on);
    }

    private void showLiked(boolean on) {
        liked = on;
        like.setImageResource(on ? R.drawable.heart_fill : R.drawable.heart);
        like.setContentDescription(tr(on ? "remove_from_liked" : "add_to_liked"));
        Ui.colored(like, on ? Theme.ACCENT : Theme.MUTED);
    }

    /** Once a second, on the second, and only while there is something to count. */
    private void tick() {
        view.removeCallbacks(tick);
        if (!view.isAttachedToWindow() || !player.now(state)) return;
        if (!dragging) {
            seek.setProgress((int) state[1]);
            elapsed.setText(time(state[1]));
        }
        String line = player.isBuffering() ? tr("android.buffering") : player.format();
        // Which speaker it is matters more than the numbers of the file.
        if (player.isCasting() && !player.isBuffering()) line = player.deviceName();
        // The volume says nothing when it changes.
        if (exact.getVisibility() == View.VISIBLE) player.exactState(this::showExact);
        if (line != null && !line.contentEquals(third.getText())) third.setText(line);
        if (player.isPlaying() && !player.isBuffering() && app.visible()) view.postDelayed(tick, 1005 - state[1] % 1000);
    }

    static String time(long ms) {
        long seconds = ms / 1000;
        return seconds < 3600
                ? String.format(Locale.ROOT, "%d:%02d", seconds / 60, seconds % 60)
                : String.format(Locale.ROOT, "%d:%02d:%02d", seconds / 3600, seconds / 60 % 60, seconds % 60);
    }
}
