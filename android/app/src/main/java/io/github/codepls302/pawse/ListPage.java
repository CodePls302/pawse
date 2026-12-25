package io.github.codepls302.pawse;

import static io.github.codepls302.pawse.Words.tr;

import android.annotation.SuppressLint;
import android.content.Context;
import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.view.Gravity;
import android.view.MotionEvent;
import android.view.View;
import android.widget.EditText;
import android.widget.FrameLayout;
import android.widget.LinearLayout;
import android.widget.ListView;
import android.widget.TextView;

import org.json.JSONObject;

import java.util.List;

/** Any list of the library, and the queue. */
final class ListPage extends Page {
    static final int QUEUE = 100;
    private static final int TILE_WIDTH = 180;
    /** For {@link Native#play}: where a list comes from. */
    private static final int ELSEWHERE = 0, FROM_PLAYLIST = 1, FROM_ALL = 2;

    final int kind;
    final long id;
    private final String key;
    private final RowAdapter adapter;
    private final ListView list;
    private final DragLayer layer;
    private final LinearLayout header;
    private final TextView empty;
    private TextView about;
    /** Of an artist, from the internet. */
    private List<String> facts = List.of();
    private boolean photo;
    private final long[] state = new long[Player.STATE];
    private String query = "", filter = "";
    private volatile int newest;
    private long revision = -1;
    private boolean closed, placed, reordering;
    /** What {@link Native#summary} said: title, subtitle, detail, covers, flags, tracks. */
    String[] summary;

    ListPage(MainActivity app, int kind) {
        this(app, kind, 0, "");
    }

    ListPage(MainActivity app, Row about) {
        this(app, about.inside(), about.id, about.key);
    }

    ListPage(MainActivity app, int kind, long id, String key) {
        super(app);
        this.kind = kind;
        this.id = id;
        this.key = key;
        if (kind == QUEUE) title = tr("queue");
        else if (kind == Native.COVERLESS) title = tr("tools.tools_covers");
        adapter = new RowAdapter(this);
        list = new ListView(app);
        list.setDivider(null);
        list.setItemsCanFocus(true);
        header = ui.column();
        list.addHeaderView(header, null, false);
        ui.prepare(list);
        resized();
        list.setAdapter(adapter);
        list.setOnItemClickListener((parent, view, position, itemId) -> {
            if (view instanceof RowView row && row.row != null) click(row);
        });
        list.setOnItemLongClickListener((parent, view, position, itemId) -> {
            if (!(view instanceof RowView row) || row.row.kind == Row.HEADER) return false;
            app.menus.row(this, row);
            return true;
        });

        empty = ui.prose("", 15, Theme.MUTED);
        empty.setGravity(Gravity.CENTER);
        empty.setPadding(ui.px(32), 0, ui.px(32), 0);
        layer = new DragLayer(app);
        layer.addView(list);
        layer.addView(empty);
        view = layer;
        if (kind == Native.PLAYLISTS) addFilter();
        if (kind == Native.COVERLESS) {
            about = ui.prose(tr("android.covers_intro"), 14, Theme.MUTED);
            about.setPadding(ui.px(20), ui.px(4), ui.px(20), ui.px(12));
            header.addView(about);
        }
        player.now(state);
        reload();
        if (kind == Native.ARTIST) askAbout(true);
    }

    long handle() {
        return adapter.list;
    }

    String name() {
        return summary == null ? title : summary[0];
    }

    boolean isOwnPlaylist() {
        return kind == Native.PLAYLIST && summary != null && summary[4].indexOf(Row.FROM_FILE) < 0;
    }

    private boolean canReorder() {
        return kind == QUEUE || kind == Native.LIKED || isOwnPlaylist();
    }

    // Rows.

    void bind(RowView view, int index) {
        Row row = Row.at(adapter.list, index);
        if (row == null) return;
        view.end = row.kind == Row.HEADER || kind == Native.COVERLESS ? RowView.NOTHING
                : reordering || kind == QUEUE ? RowView.DRAG : RowView.MENU;
        boolean source = row.kind == Row.PLAYLIST && row.id == state[9] && state[3] > 0;
        boolean current = kind == QUEUE ? row.key.equals(String.valueOf(state[2]))
                : row.kind == Row.TRACK && row.id == state[0] || source;
        view.bind(row, index, current, source);
    }

    void pressedEnd(RowView view) {
        if (view.end == RowView.DRAG) layer.start(view);
        else app.menus.row(this, view);
    }

    void click(RowView view) {
        Row row = view.row;
        if (row.kind == Row.GROUP) {
            app.menus.fold(row);
        } else if (kind == Native.COVERLESS) {
            app.menus.missingCover(row);
        } else if (row.kind != Row.TRACK) {
            app.open(new ListPage(app, row));
        } else if (kind == QUEUE) {
            player.select(Integer.parseInt(row.key));
        } else if (row.is(Row.GONE)) {
            app.say(tr("track_spectrum.missing_unavailable"));
        } else {
            play(view.index, false);
        }
    }

    void play(int index, boolean shuffle) {
        int source = kind == Native.PLAYLIST ? FROM_PLAYLIST : kind == Native.TRACKS ? FROM_ALL : ELSEWHERE;
        String from = kind == Native.TRACKS ? tr("all_tracks") : kind == Native.SEARCH ? "" : name();
        app.menus.play(adapter.list, index, shuffle, source, id, from);
    }

    // The top of the page.

    private void addFilter() {
        EditText field = ui.field(tr("filter_playlists"), "");
        field.setSingleLine();
        field.addTextChangedListener(new MainActivity.Typed(text -> {
            filter = text;
            reload();
        }));
        LinearLayout.LayoutParams params = ui.size(Ui.MATCH, Ui.WRAP);
        params.setMargins(ui.px(16), ui.px(6), ui.px(16), ui.px(8));
        header.addView(field, params);
    }

    private boolean hasHeader() {
        return switch (kind) {
            case Native.ALBUM, Native.ARTIST, Native.GENRE, Native.PLAYLIST, Native.LIKED, Native.TRACKS -> true;
            default -> false;
        };
    }

    private void fillHeader() {
        header.removeAllViews();
        boolean any = adapter.size() > 0;
        LinearLayout buttons = ui.row(
                ui.button(tr("play"), true, v -> play(-1, false)),
                ui.button(tr("shuffle"), false, v -> play(-1, true)));
        ((LinearLayout.LayoutParams) buttons.getChildAt(1).getLayoutParams()).leftMargin = ui.px(10);
        LinearLayout row = ui.row();
        row.setPadding(ui.px(16), ui.px(8), ui.px(16), ui.px(16));
        header.addView(row);
        if (kind == Native.TRACKS || kind == Native.LIKED) {
            row.addView(buttons);
            String all = kind == Native.TRACKS ? Native.nTracks(adapter.size()) : summary[2];
            TextView count = ui.text(all, 13, Theme.MUTED, false);
            count.setGravity(Gravity.END);
            row.addView(count, ui.rest());
            row.setVisibility(any ? View.VISIBLE : View.GONE);
            return;
        }
        TextView name = ui.text(summary[0], 20, Theme.TEXT, true);
        name.setMaxLines(3);
        LinearLayout text = ui.column(name);
        for (int i = 1; i <= 2; i++) {
            if (summary[i].isEmpty()) continue;
            TextView line = ui.text(summary[i], 14, Theme.MUTED, false);
            line.setMaxLines(3);
            if (i == 1 && kind == Native.ALBUM && adapter.size() > 0) {
                line.setOnClickListener(v -> openArtist());
            }
            text.addView(line);
        }
        if (any) text.addView(buttons, ui.below(14));
        if (!facts.isEmpty()) {
            TextView lines = ui.prose(String.join("\n", facts), 14, Theme.MUTED);
            lines.setPadding(ui.px(16), 0, ui.px(16), ui.px(16));
            header.addView(lines);
        }
        long[] covers = photo ? new long[] {-id} : Row.covers(summary[3]);
        if (covers.length > 0) {
            Mosaic cover = new Mosaic(app, covers);
            LinearLayout.LayoutParams square = ui.size(ui.px(120), ui.px(120));
            square.rightMargin = ui.px(16);
            row.addView(cover, square);
        }
        row.addView(text, ui.rest());
    }

    /** What is known of the artist; looked up once if that is nothing. */
    private void askAbout(boolean find) {
        app.call("artist.info", Json.of("artist", id, "find", find), answer -> {
            JSONObject found = (JSONObject) answer;
            List<String> lines = Json.texts(found.optJSONArray("lines"));
            boolean pictured = found.optBoolean("photo");
            if (closed || (lines.equals(facts) && pictured == photo)) return;
            facts = lines;
            photo = pictured;
            if (summary != null) fillHeader();
        });
    }

    @Override
    void changed(String what) {
        // Genres that were heard just now.
        if (what.equals("genres") && (kind == Native.GENRES || kind == Native.GENRE)) reload();
        if (!what.equals("artist")) return;
        if (kind == Native.ARTIST) askAbout(false);
        // A photo that has come is a cover the list did not have.
        if (kind == Native.ARTISTS || kind == Native.ARTIST) reload();
    }

    /** Photos are fetched while somebody looks at the artists. */
    private void index(boolean on) {
        if (kind == Native.ARTISTS) app.call("artist.index", Json.of("on", on), done -> { });
    }

    private void openArtist() {
        for (int i = 0; i < adapter.size(); i++) {
            Row row = Row.at(adapter.list, i);
            if (row != null && row.kind == Row.TRACK) {
                app.menus.openRelated(row.id, true);
                return;
            }
        }
    }

    @Override
    void actions(LinearLayout bar) {
        switch (kind) {
            case Native.ALBUMS, Native.ARTISTS, Native.TRACKS, Native.LIKED, Native.GENRE, Native.PLAYLIST -> {
                if (kind == Native.PLAYLIST || kind == Native.LIKED) addReorder(bar);
                bar.addView(ui.icon(R.drawable.sort, tr("view.view_options"), Theme.MUTED,
                        v -> app.menus.viewOptions(kind)));
            }
            case Native.PLAYLISTS -> bar.addView(ui.icon(R.drawable.plus, tr("new_playlist"), Theme.MUTED,
                    v -> app.menus.addPlaylist()));
            case QUEUE -> {
                if (player.settings.on("similar_tracks_enabled")) {
                    bar.addView(ui.icon(R.drawable.sparkles, tr("similar.menu"), Theme.MUTED,
                            v -> SimilarPage.menu(app)));
                }
                bar.addView(ui.icon(R.drawable.playlist_add, tr("save_queue_to_playlist"), Theme.MUTED,
                        v -> app.menus.saveQueue()));
                bar.addView(ui.icon(R.drawable.close, tr("clear_queue"), Theme.MUTED,
                        v -> player.editQueue(() -> Native.editQueue(Native.CLEAR, 0, 0))));
            }
            default -> { }
        }
        if (kind == Native.PLAYLIST || kind == Native.ALBUM) {
            bar.addView(ui.icon(R.drawable.more, tr("android.more"), Theme.MUTED, v -> app.menus.page(this)));
        }
    }

    private void addReorder(LinearLayout bar) {
        android.widget.ImageView icon = ui.icon(R.drawable.drag, tr("android.reorder"),
                reordering ? Theme.ACCENT : Theme.MUTED, null);
        icon.setOnClickListener(v -> {
            if (!canReorder()) return;
            reordering = !reordering;
            Ui.colored(icon, reordering ? Theme.ACCENT : Theme.MUTED);
            adapter.notifyDataSetChanged();
        });
        bar.addView(icon);
    }

    // Loading.

    void search(String text) {
        query = text;
        reload();
    }

    @Override
    void playerChanged() {
        long before = state[0], at = state[2], source = state[9];
        player.now(state);
        if (kind == QUEUE && state[6] != revision) reload();
        else if (state[0] != before || state[2] != at || state[9] != source) adapter.notifyDataSetChanged();
    }

    @Override
    void reload() {
        if (kind == QUEUE) revision = state[6];
        int load = ++newest;
        String text = kind == Native.SEARCH ? query : kind == Native.PLAYLISTS ? filter : key;
        player.load(() -> {
            // Typing outruns searching: only the last query is worth running.
            if (load != newest) return null;
            long rows = kind == QUEUE ? Native.queueList() : Native.list(kind, id, text);
            String about = hasHeader() ? Native.summary(kind, id, text) : null;
            return new Object[] {rows, Native.count(rows), Native.headings(rows), about};
        }, loaded -> {
            if (loaded == null) return;
            if (closed || load != newest) {
                player.close((long) loaded[0]);
                return;
            }
            int count = (int) loaded[1];
            summary = loaded[3] == null ? null : ((String) loaded[3]).split("\u001f", -1);
            adapter.show((long) loaded[0], count, (int[]) loaded[2]);
            if (hasHeader()) fillHeader();
            empty.setText(count == 0 ? emptyText() : "");
            if (about != null) about.setVisibility(count == 0 ? View.GONE : View.VISIBLE);
            if (kind == QUEUE && !placed) showCurrent();
            placed = true;
        });
    }

    private void showCurrent() {
        list.setSelection(Math.max(0, (int) state[2] - 1));
    }

    private String emptyText() {
        return switch (kind) {
            case QUEUE -> tr("queue_is_empty");
            case Native.SEARCH -> query.isBlank() ? "" : tr("android.nothing_found");
            case Native.PLAYLIST -> tr("android.playlist_empty");
            case Native.PLAYLISTS -> filter.isBlank() ? tr("no_playlists_yet") : tr("no_playlists_match");
            case Native.LIKED -> tr("android.liked_empty");
            case Native.GENRES -> tr("no_genres_found");
            case Native.COVERLESS -> tr("tools.covers_none_missing");
            default -> app.scanning() ? "" : tr("android.no_music");
        };
    }

    @Override
    void shown() {
        // A list that was off screen ignores taps until it is laid out again, and does not
        // ask for that by itself.
        list.requestLayout();
        index(true);
    }

    @Override
    void resized() {
        boolean tiles = kind == Native.ALBUMS && player.settings.text("albums_layout").equals("grid")
                || kind == Native.ARTISTS && player.settings.text("artists_layout").equals("grid");
        int width = app.getResources().getConfiguration().screenWidthDp;
        adapter.setColumns(tiles ? Math.max(2, width / TILE_WIDTH) : 1);
    }

    @Override
    void settingChanged(String key) {
        resized();
        if (kind != QUEUE || key.equals("show_track_duration")) reload();
    }

    @Override
    void closed() {
        closed = true;
        index(false);
        adapter.close();
    }

    /** Up or down a row with the keyboard. */
    @Override
    boolean step(int by) {
        list.requestFocusFromTouch();
        int at = list.getSelectedItemPosition();
        if (at < 0) at = list.getFirstVisiblePosition() - (by > 0 ? 1 : 0);
        do at += by; while (at >= 0 && at < list.getCount() && !list.getAdapter().isEnabled(at));
        if (at >= 0 && at < list.getCount()) list.setSelection(at);
        return true;
    }

    // Moving rows by their handle.

    /** Carries a picture of the row under the finger and marks where it would land. */
    private final class DragLayer extends FrameLayout {
        private static final int EDGE = 64;
        private final Paint paint = new Paint();
        private Bitmap carried;
        private Row row;
        private float y, grip;
        /** The row it would be put before, and where on screen that is. */
        private int target;
        private float line;
        private final Runnable scroll = this::scroll;

        DragLayer(Context context) {
            super(context);
        }

        void start(RowView view) {
            if (view.getWidth() == 0 || !canReorder()) return;
            row = view.row;
            carried = Bitmap.createBitmap(view.getWidth(), view.getHeight(), Bitmap.Config.ARGB_8888);
            view.draw(new Canvas(carried));
            grip = view.getHeight() / 2f;
            y = view.getTop() + grip;
            aim();
            getParent().requestDisallowInterceptTouchEvent(true);
            invalidate();
        }

        @Override
        public boolean onInterceptTouchEvent(MotionEvent event) {
            return carried != null;
        }

        @SuppressLint("ClickableViewAccessibility") // The row's menu moves it as well.
        @Override
        public boolean onTouchEvent(MotionEvent event) {
            if (carried == null) return false;
            y = event.getY();
            switch (event.getAction()) {
                case MotionEvent.ACTION_MOVE -> {
                    aim();
                    removeCallbacks(scroll);
                    scroll();
                }
                case MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> {
                    carried = null;
                    removeCallbacks(scroll);
                    if (event.getAction() == MotionEvent.ACTION_UP) drop();
                }
                default -> { }
            }
            invalidate();
            return true;
        }

        private void aim() {
            target = -1;
            for (int i = 0; i < list.getChildCount(); i++) {
                View child = list.getChildAt(i);
                if (!(child instanceof RowView over) || over.row == null) continue;
                boolean above = y < child.getTop() + child.getHeight() / 2f;
                target = above ? over.index : over.index + 1;
                line = above ? child.getTop() : child.getBottom();
                if (above) return;
            }
        }

        private void scroll() {
            int speed = y < EDGE * ui.dp ? -1 : y > getHeight() - EDGE * ui.dp ? 1 : 0;
            if (carried == null || speed == 0) return;
            list.scrollListBy(speed * ui.px(10));
            aim();
            invalidate();
            postDelayed(scroll, 16);
        }

        /** A row's key is its place in what is reordered, whatever else the page shows. */
        private void drop() {
            if (target < 0) return;
            int from = Integer.parseInt(row.key), before = Integer.MAX_VALUE;
            for (int i = target; i < adapter.size(); i++) {
                Row next = Row.at(adapter.list, i);
                if (next.kind != Row.TRACK) continue;
                before = Integer.parseInt(next.key);
                break;
            }
            if (before == Integer.MAX_VALUE) {
                before = Integer.parseInt(Row.at(adapter.list, adapter.size() - 1).key) + 1;
            }
            int to = before > from ? before - 1 : before;
            if (to != from) move(from, to);
        }

        @Override
        protected void dispatchDraw(Canvas canvas) {
            super.dispatchDraw(canvas);
            if (carried == null) return;
            paint.setColor(Theme.color(Theme.ACCENT));
            canvas.drawRect(ui.dp * 16, line - ui.dp, getWidth() - ui.dp * 16, line + ui.dp, paint);
            paint.setColor(Theme.faded(Theme.color(Theme.SURFACE), 230));
            canvas.drawRect(0, y - grip, getWidth(), y + grip, paint);
            paint.setAlpha(255);
            canvas.drawBitmap(carried, 0, y - grip, paint);
        }
    }

    void move(int from, int to) {
        if (kind == QUEUE) {
            player.editQueue(() -> Native.editQueue(Native.MOVE, from, to));
        } else if (kind == Native.LIKED) {
            app.edit("liked", Json.of("from", from, "to", to));
        } else {
            app.edit("playlist.move", Json.of("playlist", id, "from", from, "to", to));
        }
    }
}
