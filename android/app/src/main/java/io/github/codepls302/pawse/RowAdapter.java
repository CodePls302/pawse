package io.github.codepls302.pawse;

import android.content.Context;
import android.view.View;
import android.view.ViewGroup;
import android.widget.BaseAdapter;

/** Shows a native list. Rows are fetched as they scroll in and not kept. */
final class RowAdapter extends BaseAdapter {
    interface Current {
        boolean is(Row row, int index);
    }

    private final Context context;
    private final Player player;
    private final boolean tiles;
    private final RowView.Menu menu;
    private final Current current;
    long list;
    private int count;

    RowAdapter(Context context, Player player, boolean tiles, RowView.Menu menu, Current current) {
        this.context = context;
        this.player = player;
        this.tiles = tiles;
        this.menu = menu;
        this.current = current;
    }

    /** Takes over the handle. */
    void show(long next, int rows) {
        player.close(list);
        list = next;
        count = rows;
        notifyDataSetChanged();
    }

    void close() {
        show(0, 0);
    }

    @Override
    public int getCount() {
        return count;
    }

    @Override
    public Row getItem(int index) {
        return Row.at(list, index);
    }

    @Override
    public long getItemId(int index) {
        return index;
    }

    @Override
    public boolean areAllItemsEnabled() {
        return false;
    }

    @Override
    public boolean isEnabled(int index) {
        Row row = getItem(index);
        return row != null && row.kind != Row.HEADER;
    }

    @Override
    public View getView(int index, View recycled, ViewGroup parent) {
        RowView view = recycled instanceof RowView row ? row : new RowView(context, tiles, menu);
        Row row = getItem(index);
        if (row != null) view.bind(row, index, current.is(row, index));
        return view;
    }
}
