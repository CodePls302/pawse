package io.github.codepls302.pawse;

import android.graphics.Bitmap;
import android.graphics.Outline;
import android.view.Gravity;
import android.view.View;
import android.view.ViewOutlineProvider;
import android.widget.AbsListView;
import android.widget.FrameLayout;
import android.widget.GridView;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.ListView;
import android.widget.TextView;

/** Any list of the library, and the queue. */
final class ListPage extends Page {
    static final int QUEUE = 100;

    final int kind;
    final long id;
    private final Row about;
    private final RowAdapter adapter;
    private final AbsListView list;
    private final TextView empty;
    private final long[] state = new long[8];
    private String query = "";
    private volatile int newest;
    private long revision = -1;
    private boolean closed;

    /** {@code about} is the row that was opened, null for a tab. */
    ListPage(MainActivity app, int kind, Row about) {
        super(app);
        this.kind = kind;
        this.about = about;
        id = about == null ? 0 : about.id;
        title = kind == QUEUE ? "Queue" : ""; // Others have it in their header.
        boolean tiles = kind == Native.ALBUMS;
        adapter = new RowAdapter(app, player, tiles, view -> app.menu(this, view),
                (row, index) -> kind == QUEUE ? index == state[2]
                        : row.kind == Row.TRACK && row.id == state[0]);

        if (tiles) {
            GridView grid = new GridView(app);
            grid.setPadding(ui.px(8), 0, ui.px(8), ui.px(8));
            grid.setStretchMode(GridView.STRETCH_COLUMN_WIDTH);
            list = grid;
        } else {
            ListView rows = new ListView(app);
            rows.setDivider(null);
            if (about != null || kind == Native.TRACKS) rows.addHeaderView(header(), null, false);
            list = rows;
        }
        ui.prepare(list);
        list.setAdapter(adapter);
        list.setOnItemClickListener((parent, view, position, itemId) -> {
            if (view instanceof RowView row && row.row != null) click(row.row, row.index);
        });
        list.setOnItemLongClickListener((parent, view, position, itemId) -> {
            if (!(view instanceof RowView row) || row.row.kind == Row.HEADER) return false;
            app.menu(this, row);
            return true;
        });

        empty = ui.text("", 15, Theme.MUTED, false);
        empty.setGravity(Gravity.CENTER);
        empty.setMaxLines(6);
        empty.setPadding(ui.px(32), 0, ui.px(32), 0);
        FrameLayout frame = new FrameLayout(app);
        frame.addView(list);
        frame.addView(empty);
        view = frame;
        resized();
        player.now(state);
        reload();
    }

    long handle() {
        return adapter.list;
    }

    private View header() {
        LinearLayout buttons = ui.row(
                ui.button("Play", true, v -> player.play(adapter.list, -1, false)),
                ui.button("Shuffle", false, v -> player.play(adapter.list, -1, true)));
        ((LinearLayout.LayoutParams) buttons.getChildAt(1).getLayoutParams()).leftMargin = ui.px(10);
        LinearLayout header = ui.row();
        header.setPadding(ui.px(16), ui.px(8), ui.px(16), ui.px(16));
        if (about == null) {
            header.addView(buttons);
            return header;
        }
        TextView name = ui.text(about.title, 20, Theme.TEXT, true);
        name.setMaxLines(3);
        LinearLayout text = ui.column(name);
        if (!about.detail.isEmpty()) {
            text.addView(ui.text(about.detail, 14, Theme.MUTED, false));
        }
        LinearLayout.LayoutParams below = ui.size(Ui.WRAP, Ui.WRAP);
        below.topMargin = ui.px(14);
        text.addView(buttons, below);
        if (about.cover != 0) {
            ImageView cover = new ImageView(app);
            round(cover, ui.px(10));
            cover.setScaleType(ImageView.ScaleType.CENTER_CROP);
            Bitmap ready = Covers.cached(about.cover, 1);
            if (ready != null) cover.setImageBitmap(ready);
            else Covers.load(about.cover, 1, () -> !closed, cover::setImageBitmap);
            LinearLayout.LayoutParams square = ui.size(ui.px(120), ui.px(120));
            square.rightMargin = ui.px(16);
            header.addView(cover, square);
        }
        header.addView(text, ui.rest());
        return header;
    }

    static void round(View view, int radius) {
        view.setClipToOutline(true);
        view.setOutlineProvider(new ViewOutlineProvider() {
            @Override
            public void getOutline(View view, Outline outline) {
                outline.setRoundRect(0, 0, view.getWidth(), view.getHeight(), radius);
            }
        });
    }

    private void click(Row row, int index) {
        if (kind == QUEUE) {
            player.select(index);
        } else if (row.kind == Row.TRACK) {
            player.play(adapter.list, index, false);
        } else {
            app.open(new ListPage(app, row.inside(), row));
        }
    }

    void search(String text) {
        query = text;
        reload();
    }

    @Override
    void actions(LinearLayout bar) {
        if (kind == Native.TRACKS) {
            bar.addView(ui.icon(R.drawable.sort, "Sort", Theme.MUTED, app::sortMenu));
        } else if (kind == Native.PLAYLISTS) {
            bar.addView(ui.icon(R.drawable.plus, "New playlist", Theme.MUTED, v -> app.newPlaylist(0)));
        } else if (kind == QUEUE) {
            bar.addView(ui.icon(R.drawable.close, "Clear the queue", Theme.MUTED,
                    v -> player.editQueue(() -> Native.editQueue(Native.CLEAR, 0, 0))));
        }
    }

    @Override
    void playerChanged() {
        long before = state[0], at = state[2];
        player.now(state);
        if (kind == QUEUE && state[6] != revision) reload();
        else if (state[0] != before || state[2] != at) adapter.notifyDataSetChanged();
    }

    @Override
    void reload() {
        if (kind == QUEUE) revision = state[6];
        int load = ++newest;
        String text = query;
        long argument = kind == Native.TRACKS ? player.settings.number("sort") : id;
        player.load(() -> {
            // Typing outruns searching: only the last query is worth running.
            if (load != newest) return new long[2];
            long rows = kind == QUEUE ? Native.queueList() : Native.list(kind, argument, text);
            return new long[] {rows, Native.count(rows)};
        }, loaded -> {
            if (closed || load != newest) {
                player.close(loaded[0]);
                return;
            }
            boolean first = adapter.list == 0;
            adapter.show(loaded[0], (int) loaded[1]);
            empty.setText(loaded[1] == 0 ? emptyText() : "");
            if (kind == QUEUE && first) ((ListView) list).setSelection(Math.max(0, (int) state[2] - 2));
        });
    }

    private String emptyText() {
        return switch (kind) {
            case QUEUE -> "Nothing queued";
            case Native.SEARCH -> query.isBlank() ? "" : "Nothing found";
            case Native.PLAYLIST -> "Add tracks from their ⋮ menu";
            case Native.LIKED -> "Tracks you like end up here";
            default -> app.scanning() ? "" : "No music found on this device";
        };
    }

    @Override
    void shown() {
        // A list that was off screen ignores taps until it is laid out again, and does not
        // ask for that by itself.
        list.requestLayout();
    }

    @Override
    void resized() {
        if (list instanceof GridView grid) {
            int width = app.getResources().getConfiguration().screenWidthDp;
            grid.setNumColumns(Math.max(2, width / 180));
        }
    }

    @Override
    void closed() {
        closed = true;
        adapter.close();
    }
}
