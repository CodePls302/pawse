package io.github.codepls302.pawse;

import android.annotation.SuppressLint;
import android.content.Context;
import android.content.res.Configuration;
import android.graphics.Bitmap;
import android.view.Gravity;
import android.view.View;
import android.widget.FrameLayout;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.SeekBar;
import android.widget.TextView;

import java.util.Locale;

/** The track that is playing, across the whole screen. */
final class NowPlayingPage extends Page {
    private final ImageView cover;
    private final TextView title, artist, format, elapsed, length;
    private final SeekBar seek;
    private final ImageView like, shuffle, repeat, play;
    private final View spectrum;
    private final LinearLayout layout, controls;
    private final long[] state = new long[8];
    private final Runnable tick = this::tick;
    private Row shown;
    private boolean dragging, liked;

    NowPlayingPage(MainActivity app) {
        super(app);
        cover = new ImageView(app);
        cover.setScaleType(ImageView.ScaleType.CENTER_CROP);
        ListPage.round(cover, ui.px(14));
        FrameLayout art = new Square(app);
        FrameLayout.LayoutParams centred = new FrameLayout.LayoutParams(Ui.MATCH, Ui.MATCH, Gravity.CENTER);
        art.addView(cover, centred);

        title = ui.text("", 22, Theme.TEXT, true);
        artist = ui.text("", 16, Theme.MUTED, false);
        artist.setOnClickListener(v -> app.openRelated(state[0], true));
        format = ui.text("", 12, Theme.MUTED, false);
        like = ui.icon(R.drawable.heart, "Like", Theme.MUTED, v -> toggleLike());
        LinearLayout names = ui.row(ui.column(title, artist), like);
        names.getChildAt(0).setLayoutParams(ui.rest());
        like.setLayoutParams(ui.size(ui.px(48), ui.px(48)));

        spectrum = new SpectrumView(app, player);
        seek = Ui.colored(new SeekBar(app), Theme.ACCENT);
        seek.setPadding(ui.px(8), ui.px(8), ui.px(8), ui.px(8));
        seek.setContentDescription("Position");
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
        elapsed = ui.text("", 12, Theme.MUTED, false);
        length = ui.text("", 12, Theme.MUTED, false);
        format.setGravity(Gravity.CENTER);
        LinearLayout times = ui.row(elapsed, format, length);
        format.setLayoutParams(ui.rest());

        shuffle = ui.icon(R.drawable.shuffle, "Shuffle", Theme.MUTED,
                v -> player.modes(state[4] == 0, (int) state[5]));
        repeat = ui.icon(R.drawable.repeat, "Repeat", Theme.MUTED,
                v -> player.modes(state[4] != 0, ((int) state[5] + 1) % 3));
        play = ui.icon(R.drawable.play, "Play", Theme.ACCENT, v -> player.toggle());
        View previous = ui.icon(R.drawable.previous, "Previous", Theme.TEXT, v -> player.skip(false));
        View next = ui.icon(R.drawable.next, "Next", Theme.TEXT, v -> player.skip(true));
        LinearLayout transport = ui.row();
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
        controls.addView(spectrum, ui.size(Ui.MATCH, ui.px(56)));
        controls.addView(seek, ui.size(Ui.MATCH, ui.px(36)));
        times.setPadding(ui.px(8), 0, ui.px(8), ui.px(10));
        controls.addView(times);
        controls.addView(transport);

        layout = ui.row(art, controls);
        layout.setPadding(ui.px(24), ui.px(4), ui.px(24), ui.px(20));
        view = layout;
        resized();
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

    /** Leaves its cover square whatever space there is. */
    private static final class Square extends FrameLayout {
        Square(Context context) {
            super(context);
        }

        @SuppressLint("DrawAllocation") // Only one child, and only its bounds.
        @Override
        protected void onLayout(boolean changed, int left, int top, int right, int bottom) {
            int width = right - left, height = bottom - top, side = Math.min(width, height);
            int x = (width - side) / 2, y = (height - side) / 2;
            View child = getChildAt(0);
            child.measure(MeasureSpec.makeMeasureSpec(side, MeasureSpec.EXACTLY),
                    MeasureSpec.makeMeasureSpec(side, MeasureSpec.EXACTLY));
            child.layout(x, y, x + side, y + side);
        }
    }

    @Override
    void resized() {
        boolean wide = app.getResources().getConfiguration().orientation == Configuration.ORIENTATION_LANDSCAPE;
        layout.setOrientation(wide ? LinearLayout.HORIZONTAL : LinearLayout.VERTICAL);
        layout.getChildAt(0).setLayoutParams(wide
                ? new LinearLayout.LayoutParams(0, Ui.MATCH, 1)
                : new LinearLayout.LayoutParams(Ui.MATCH, 0, 1));
        LinearLayout.LayoutParams rest = wide
                ? new LinearLayout.LayoutParams(0, Ui.MATCH, 1.4f)
                : new LinearLayout.LayoutParams(Ui.MATCH, Ui.WRAP);
        rest.setMargins(wide ? ui.px(28) : 0, wide ? 0 : ui.px(20), 0, 0);
        controls.setLayoutParams(rest);
    }

    @Override
    void actions(LinearLayout bar) {
        bar.addView(ui.icon(R.drawable.spectrum, "Equalizer", Theme.MUTED, v -> app.open(new EqualizerPage(app))));
        bar.addView(ui.icon(R.drawable.queue, "Queue", Theme.MUTED,
                v -> app.open(new ListPage(app, ListPage.QUEUE, null))));
        bar.addView(ui.icon(R.drawable.more, "More", Theme.MUTED, v -> app.trackMenu(v, player.current())));
    }

    @Override
    void playerChanged() {
        if (!player.now(state)) {
            app.close(this);
            return;
        }
        Row row = player.current();
        if (row != null && row != shown) {
            boolean sameCover = shown != null && shown.cover == row.cover;
            shown = row;
            title.setText(row.title);
            artist.setText(row.detail);
            seek.setMax(Integer.parseInt(row.trail));
            length.setText(time(Long.parseLong(row.trail)));
            if (!sameCover) showCover(row);
            player.load(() -> Native.liked(row.id), on -> {
                if (shown == row) showLiked(on);
            });
        }
        play.setImageResource(player.isPlaying() ? R.drawable.pause : R.drawable.play);
        play.setContentDescription(player.isPlaying() ? "Pause" : "Play");
        Ui.colored(shuffle, state[4] != 0 ? Theme.ACCENT : Theme.MUTED);
        shuffle.setAlpha(state[4] != 0 ? 1f : 0.55f);
        shuffle.setContentDescription(state[4] != 0 ? "Shuffle is on" : "Shuffle is off");
        Ui.colored(repeat, state[5] != 0 ? Theme.ACCENT : Theme.MUTED);
        repeat.setAlpha(state[5] != 0 ? 1f : 0.55f);
        repeat.setImageResource(state[5] == 2 ? R.drawable.repeat_one : R.drawable.repeat);
        repeat.setContentDescription(state[5] == 0 ? "Repeat is off" : state[5] == 1 ? "Repeats all" : "Repeats one");
        spectrum.setVisibility(player.settings.on("spectrum", true) ? View.VISIBLE : View.INVISIBLE);
        spectrum.invalidate();
        tick();
    }

    private void showCover(Row row) {
        Bitmap ready = row.cover == 0 ? null : Covers.cached(row.cover, 1);
        if (ready != null) {
            cover.setImageTintList(null);
            cover.setImageBitmap(ready);
        } else {
            placeholder();
        }
        if (row.cover == 0) return;
        int width = Math.min(1440, app.getResources().getDisplayMetrics().widthPixels);
        Covers.original(row.id, width, bitmap -> {
            if (shown != row) return;
            cover.setImageTintList(null);
            cover.setPadding(0, 0, 0, 0);
            cover.setImageBitmap(bitmap);
        });
    }

    private void placeholder() {
        int inset = ui.px(90);
        cover.setPadding(inset, inset, inset, inset);
        cover.setBackgroundColor(Theme.surface);
        cover.setImageResource(R.drawable.notes);
        cover.setImageTintList(android.content.res.ColorStateList.valueOf(Theme.muted));
    }

    private void toggleLike() {
        boolean on = !liked;
        long track = state[0];
        showLiked(on);
        app.like(track, on);
    }

    private void showLiked(boolean on) {
        liked = on;
        like.setImageResource(on ? R.drawable.heart_fill : R.drawable.heart);
        like.setContentDescription(on ? "Unlike" : "Like");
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
        String line = player.format();
        if (line != null && !line.contentEquals(format.getText())) format.setText(line);
        if (player.isPlaying() && app.visible()) view.postDelayed(tick, 1005 - state[1] % 1000);
    }

    private static String time(long ms) {
        long seconds = ms / 1000;
        return seconds < 3600
                ? String.format(Locale.ROOT, "%d:%02d", seconds / 60, seconds % 60)
                : String.format(Locale.ROOT, "%d:%02d:%02d", seconds / 3600, seconds / 60 % 60, seconds % 60);
    }
}
