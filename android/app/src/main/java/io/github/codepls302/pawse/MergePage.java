package io.github.codepls302.pawse;

import static io.github.codepls302.pawse.Words.tr;

import android.widget.EditText;
import android.widget.LinearLayout;
import android.widget.ListView;
import android.widget.TextView;

import org.json.JSONArray;
import org.json.JSONObject;

import java.util.ArrayList;
import java.util.List;

/** Makes one playlist of two, with filters and a tick for every track. */
final class MergePage extends Page {
    private static final String[][] FACETS = {
        {"genres", "tab_genres"}, {"artists", "tab_artists"}, {"albums", "tab_albums"}, {"formats", "track.format"},
    };

    private Row a, b;
    private final JSONObject filter = new JSONObject(), overrides = new JSONObject();
    private JSONObject choices, preview = new JSONObject();
    private final EditText name;
    private final TextView count;
    private final LinearLayout filters;
    private final android.widget.BaseAdapter rows;
    private long list;
    private int size, newest;
    private boolean named, closed, open;

    MergePage(MainActivity app, Row a, Row b) {
        super(app);
        this.a = a;
        this.b = b;
        title = tr("playlist.merge_dialog_title");
        name = ui.field(tr("playlist.merge_new_name"), "");
        name.setSingleLine();
        count = ui.prose("", 14, Theme.MUTED);
        filters = ui.column();
        LinearLayout head = ui.column();
        head.setPadding(ui.px(20), ui.px(4), ui.px(20), ui.px(8));
        head.addView(name);
        EditText search = ui.field(tr("playlist.merge_search_placeholder"), "");
        search.setSingleLine();
        search.addTextChangedListener(new MainActivity.Typed(text -> set("search", text)));
        head.addView(search, ui.below(8));
        head.addView(filters);
        head.addView(count, ui.below(8));
        ListView table = new ListView(app);
        table.setDivider(null);
        table.addHeaderView(head, null, false);
        ui.prepare(table);
        rows = new android.widget.BaseAdapter() {
            @Override
            public int getCount() {
                return size;
            }

            @Override
            public Object getItem(int at) {
                return at;
            }

            @Override
            public long getItemId(int at) {
                return at;
            }

            @Override
            public android.view.View getView(int at, android.view.View old, android.view.ViewGroup parent) {
                RowView view = old instanceof RowView row ? row : new RowView(app, app.motion, false, pressed -> { });
                view.end = RowView.CHECK;
                Row row = Row.at(list, at);
                if (row != null) view.bind(row, at, false, false);
                return view;
            }
        };
        table.setAdapter(rows);
        table.setOnItemClickListener((parent, view, at, itemId) -> {
            if (!(view instanceof RowView row)) return;
            Json.put(overrides, String.valueOf(row.row.id), !row.row.is(Row.CHOSEN));
            load();
        });
        LinearLayout page = ui.column();
        page.addView(table, new LinearLayout.LayoutParams(Ui.MATCH, 0, 1));
        TextView create = ui.button(tr("playlist.merge_confirm_create"), true, v -> create());
        LinearLayout.LayoutParams wide = ui.size(Ui.MATCH, Ui.WRAP);
        wide.setMargins(ui.px(20), ui.px(8), ui.px(20), ui.px(12));
        page.addView(create, wide);
        view = page;
        app.call("merge.choices", Json.of(), answer -> {
            choices = (JSONObject) answer;
            load();
        });
    }

    @Override
    void actions(LinearLayout bar) {
        bar.addView(ui.icon(R.drawable.swap, tr("playlist.merge_swap_tooltip"), Theme.MUTED, v -> {
            Row first = a;
            a = b;
            b = first;
            load();
        }));
    }

    private void set(String key, Object value) {
        Json.put(filter, key, value);
        load();
    }

    private void load() {
        int load = ++newest;
        app.call("merge.preview", Json.of("a", a.id, "b", b.id, "filter", filter, "overrides", overrides), answer -> {
            JSONObject next = (JSONObject) answer;
            if (closed || load != newest) {
                player.close(next.optLong("list"));
                return;
            }
            player.close(list);
            preview = next;
            list = next.optLong("list");
            size = Native.count(list);
            rows.notifyDataSetChanged();
            if (!named) name.setText(next.optString("name"));
            named = true;
            count.setText(size == 0 ? tr("playlist.merge_no_matching_tracks")
                    : tr("playlist.merge_tracks_will_be_added_t", next.optInt("selected")) + " · " + next.optString("length"));
            fillFilters();
        });
    }

    private void fillFilters() {
        filters.removeAllViews();
        line("A: " + a.title, "B: " + b.title, null);
        options("set_mode", tr("android.which_tracks"));
        options("order", tr("android.order"));
        line(tr("playlist.merge_filters_heading"), open ? "−" : "+", () -> {
            open = !open;
            fillFilters();
        });
        if (!open) return;
        options("lossless", "Lossless");
        for (String[] facet : FACETS) facet(facet[0], tr(facet[1]));
        flag("liked_only", tr("liked_tracks"));
        flag("available_only", tr("android.available_only"));
        flag("keep_duplicates", tr("android.keep_duplicates"));
        range("min_year", "max_year", tr("tag_year"));
        range("min_length", "max_length", tr("track.duration"));
        line(tr("playlist.merge_reset_filters"), null, () -> {
            while (filter.length() > 0) filter.remove(filter.keys().next());
            while (overrides.length() > 0) overrides.remove(overrides.keys().next());
            load();
        });
    }

    private void line(String name, String value, Runnable run) {
        LinearLayout row = ui.row();
        row.setMinimumHeight(ui.px(42));
        row.addView(ui.text(name, 15, Theme.TEXT, false), ui.rest());
        if (value != null) {
            TextView text = ui.text(value, 14, run == null ? Theme.TEXT : Theme.MUTED, false);
            text.setGravity(android.view.Gravity.END);
            row.addView(text, ui.rest());
        }
        if (run != null) Ui.pressable(row, v -> run.run());
        filters.addView(row);
    }

    private void options(String key, String label) {
        List<String> names = Json.texts(choices.optJSONArray(key));
        int now = filter.optInt(key);
        line(label, names.get(now), () -> {
            Sheet sheet = new Sheet(app, label);
            for (int i = 0; i < names.size(); i++) {
                int at = i;
                sheet.pick(names.get(i), i == now, () -> set(key, at));
            }
            sheet.show();
        });
    }

    private void flag(String key, String label) {
        boolean on = filter.optBoolean(key);
        line(label, tr(on ? "android.on" : "spectrum.tilt_off"), () -> set(key, !on));
    }

    /** Several may be ticked; none means all. */
    private void facet(String key, String label) {
        JSONArray all = preview.optJSONArray(key);
        List<String> now = Json.texts(filter.optJSONArray(key));
        if (all.length() < 2) return;
        line(label, now.isEmpty() ? tr("android.all") : String.join(", ", now), () -> {
            Sheet sheet = new Sheet(app, label);
            for (int i = 0; i < all.length(); i++) {
                String one = all.optJSONArray(i).optString(0);
                sheet.pick(one + "  ·  " + all.optJSONArray(i).optInt(1), now.contains(one), () -> {
                    List<String> next = new ArrayList<>(now);
                    if (!next.remove(one)) next.add(one);
                    set(key, new JSONArray(next));
                });
            }
            sheet.show();
        });
    }

    private void range(String low, String high, String label) {
        String from = Json.text(filter, low), to = Json.text(filter, high);
        line(label, from.isEmpty() && to.isEmpty() ? tr("android.all") : from + " – " + to, () -> {
            boolean year = low.equals("min_year");
            EditText first = ui.field(year ? "1970" : "2:30", from), last = ui.field(year ? "2020" : "10:00", to);
            first.setSingleLine();
            last.setSingleLine();
            new Sheet(app, label).add(first).add(last).buttons(tr("cancel"), tr("tag_save"), () -> {
                Json.put(filter, low, first.getText().toString());
                set(high, last.getText().toString());
            }).show();
        });
    }

    private void create() {
        String entered = name.getText().toString().trim();
        if (entered.isEmpty() || preview.optInt("selected") == 0) return;
        new Sheet(app, tr("playlist.merge_after_creating"))
                .item(R.drawable.check, tr("playlist.merge_keep_originals"), () -> create(entered, false))
                .danger(R.drawable.trash, tr("playlist.merge_delete_originals"), () -> create(entered, true))
                .show();
    }

    private void create(String entered, boolean delete) {
        int tracks = preview.optInt("selected");
        app.call("merge.create", Json.of("a", a.id, "b", b.id, "filter", filter, "overrides", overrides,
                "name", entered, "delete_originals", delete), done -> {
            app.say(tr("playlist.merge_created_t", entered, tracks));
            app.close(this);
            if (delete) {
                app.leavePlaylist(a.id);
                app.leavePlaylist(b.id);
            }
            app.libraryChanged();
        });
    }

    @Override
    void closed() {
        closed = true;
        player.close(list);
    }
}
