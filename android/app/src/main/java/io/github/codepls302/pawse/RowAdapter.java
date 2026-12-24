package io.github.codepls302.pawse;

import android.view.View;
import android.view.ViewGroup;
import android.widget.BaseAdapter;
import android.widget.LinearLayout;

/**
 * Shows a native list, as rows or as a grid of tiles. Rows are fetched as they scroll in and
 * not kept. A grid is a list of strips of tiles, so that headings can go between them.
 */
final class RowAdapter extends BaseAdapter {
    private static final int HEADING = 0, ROW = 1, STRIP = 2;
    private static final int[] NONE = {};

    private final ListPage page;
    private final MainActivity app;
    long list;
    private int count;
    private int[] headings = NONE;
    /** For a grid, the first tile (or the heading) of every line. */
    private int[] lines = NONE;
    private int columns = 1;

    RowAdapter(ListPage page) {
        this.page = page;
        app = page.app;
    }

    /** Takes over the handle. */
    void show(long next, int rows, int[] headings) {
        app.player.close(list);
        list = next;
        count = rows;
        this.headings = headings == null ? NONE : headings;
        arrange();
    }

    /** 1 for a list. */
    void setColumns(int wanted) {
        if (columns == wanted) return;
        columns = wanted;
        arrange();
    }

    int columns() {
        return columns;
    }

    int size() {
        return count;
    }

    private void arrange() {
        if (columns > 1) {
            int[] out = new int[count + headings.length];
            int n = 0, heading = 0;
            for (int at = 0; at < count; ) {
                out[n++] = at;
                if (heading < headings.length && headings[heading] == at) {
                    heading++;
                    at++;
                    continue;
                }
                int until = heading < headings.length ? headings[heading] : count;
                at = Math.min(at + columns, until);
            }
            lines = java.util.Arrays.copyOf(out, n);
        }
        notifyDataSetChanged();
    }

    void close() {
        show(0, 0, NONE);
    }

    private boolean isHeading(int index) {
        return java.util.Arrays.binarySearch(headings, index) >= 0;
    }

    private int first(int position) {
        return columns > 1 ? lines[position] : position;
    }

    @Override
    public int getCount() {
        return columns > 1 ? lines.length : count;
    }

    @Override
    public Row getItem(int position) {
        return Row.at(list, first(position));
    }

    @Override
    public long getItemId(int position) {
        return position;
    }

    @Override
    public int getViewTypeCount() {
        return 3;
    }

    @Override
    public int getItemViewType(int position) {
        return columns == 1 ? ROW : isHeading(first(position)) ? HEADING : STRIP;
    }

    @Override
    public boolean areAllItemsEnabled() {
        return false;
    }

    @Override
    public boolean isEnabled(int position) {
        return columns == 1 && !isHeading(position);
    }

    @Override
    public View getView(int position, View recycled, ViewGroup parent) {
        int at = first(position), type = getItemViewType(position);
        if (type != STRIP) {
            RowView view = recycled instanceof RowView row ? row : new RowView(app, app.motion, false, page::pressedEnd);
            page.bind(view, at);
            return view;
        }
        LinearLayout strip = recycled instanceof LinearLayout old && old.getChildCount() == columns ? old : strip();
        int end = position + 1 < lines.length ? lines[position + 1] : count;
        for (int i = 0; i < columns; i++) {
            RowView tile = (RowView) strip.getChildAt(i);
            boolean used = at + i < end;
            tile.setVisibility(used ? View.VISIBLE : View.INVISIBLE);
            if (used) page.bind(tile, at + i);
        }
        return strip;
    }

    private LinearLayout strip() {
        LinearLayout strip = app.ui.row();
        strip.setPadding(app.ui.px(8), 0, app.ui.px(8), 0);
        for (int i = 0; i < columns; i++) {
            RowView tile = new RowView(app, app.motion, true, page::pressedEnd);
            Ui.pressable(tile, v -> page.click(tile));
            tile.setOnLongClickListener(v -> {
                app.menus.row(page, tile);
                return true;
            });
            strip.addView(tile, app.ui.rest());
        }
        return strip;
    }
}
