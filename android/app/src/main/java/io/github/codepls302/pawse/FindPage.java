package io.github.codepls302.pawse;

import static io.github.codepls302.pawse.Words.tr;

import android.graphics.BitmapFactory;
import android.widget.CheckBox;
import android.widget.EditText;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.TextView;

import org.json.JSONArray;
import org.json.JSONObject;

import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.function.BiConsumer;

/** What is looked up on the internet to choose from: covers for albums, a curve for headphones. */
final class FindPage extends Page {
    private final Form form;
    private Runnable refresh = () -> { };
    private int asked;

    private FindPage(MainActivity app, String title) {
        super(app);
        this.title = title;
        form = new Form(app);
        view = form.view;
    }

    @Override
    void changed(String what) {
        if (what.equals("jobs")) refresh.run();
    }

    // Covers for every album without one.

    static FindPage covers(MainActivity app) {
        FindPage page = new FindPage(app, tr("tools.covers_find"));
        page.fillCovers();
        return page;
    }

    private void fillCovers() {
        form.note(tr("tools.covers_intro"));
        TextView status = form.note("");
        TextView find = ui.button(tr("tools.covers_find"), true, null);
        TextView save = ui.button("", true, null);
        form.buttons(find);
        LinearLayout results = ui.column(), kept = form.buttons(save);
        form.column.addView(results);
        Map<Long, android.graphics.Bitmap> pictures = new HashMap<>();
        save.setOnClickListener(v -> ask("cover.save_all"));
        refresh = () -> app.call("cover.state", Json.of(), answer -> {
            JSONObject state = (JSONObject) answer;
            boolean running = state.optBoolean("running");
            status.setText(state.optString("status"));
            find.setText(tr(running ? "tools.covers_stop" : "tools.covers_find"));
            find.setOnClickListener(v -> ask(running ? "cover.stop" : "cover.find_all"));
            results.removeAllViews();
            int picked = 0;
            for (JSONObject found : Json.objects(state.optJSONArray("found"))) {
                if (found.optBoolean("picked")) picked++;
                long album = found.optLong("album");
                ImageView cover = new ImageView(app);
                cover.setImageBitmap(pictures.computeIfAbsent(album, id -> BitmapFactory.decodeFile(found.optString("thumb"))));
                Ui.round(cover, ui.px(6));
                CheckBox box = new CheckBox(app);
                box.setChecked(found.optBoolean("picked"));
                box.setContentDescription(found.optString("name"));
                box.setOnCheckedChangeListener((button, on) -> app.call("cover.pick",
                        Json.of("album", album, "on", on), done -> refresh.run()));
                LinearLayout text = ui.column(ui.text(found.optString("name"), 15, Theme.TEXT, false),
                        ui.prose(found.optBoolean("exact") ? found.optString("found")
                                : tr("tools.covers_uncertain") + ": " + found.optString("found"), 13, Theme.MUTED));
                LinearLayout row = ui.row();
                LinearLayout.LayoutParams square = ui.size(ui.px(64), ui.px(64));
                square.rightMargin = ui.px(12);
                row.addView(cover, square);
                row.addView(text, ui.rest());
                row.addView(box);
                row.setPadding(ui.px(20), ui.px(6), ui.px(12), ui.px(6));
                Ui.pressable(row, v -> box.toggle());
                results.addView(row);
            }
            save.setText(tr("tools.covers_apply_t", picked));
            kept.setVisibility(picked > 0 && !running ? LinearLayout.VISIBLE : LinearLayout.GONE);
            List<String> skipped = Json.texts(state.optJSONArray("skipped"));
            if (skipped.isEmpty() || running) return;
            TextView why = ui.prose(tr("tools.covers_skipped") + "\n" + String.join("\n", skipped), 13, Theme.MUTED);
            why.setPadding(ui.px(20), ui.px(12), ui.px(20), 0);
            results.addView(why);
        });
        refresh.run();
    }

    private void ask(String command) {
        app.call(command, Json.of(), done -> refresh.run());
    }

    /** For one album. {@code or} is there if nothing on the internet will do. */
    static void cover(MainActivity app, long album, Runnable or) {
        app.say(tr("tools.covers_find") + "…");
        app.callSlowly("cover.look", Json.of("album", album), answer -> {
            JSONObject found = (JSONObject) answer;
            boolean exact = found.optBoolean("exact");
            Sheet sheet = new Sheet(app, found.optString("name"),
                    (exact ? "" : tr("tools.covers_uncertain") + ": ") + found.optString("found"));
            ImageView cover = new ImageView(app);
            cover.setImageBitmap(BitmapFactory.decodeFile(found.optString("thumb")));
            cover.setAdjustViewBounds(true);
            cover.setMaxHeight(app.ui.px(260));
            sheet.add(cover).buttons(tr("cancel"), tr("tag_save"), () -> app.callSlowly("cover.take",
                    Json.of("album", album), done -> {
                        app.say(tr("tags_saved"));
                        app.libraryChanged();
                    }, null));
            sheet.show();
        }, or);
    }

    // Headphones.

    /** {@code use} gets the bands and the name. */
    static FindPage headphones(MainActivity app, BiConsumer<JSONArray, String> use) {
        FindPage page = new FindPage(app, tr("equalizer.headphones"));
        Form form = page.form;
        EditText query = form.field("", "", tr("equalizer.search_placeholder"), false, 1);
        TextView status = form.note(tr("equalizer.index_loading"));
        LinearLayout list = page.ui.column();
        form.column.addView(list);
        Runnable find = () -> {
            int now = ++page.asked;
            String text = query.getText().toString();
            app.callSlowly("headphones.find", Json.of("query", text), answer -> {
                if (now != page.asked) return;
                JSONArray found = (JSONArray) answer;
                status.setText(found.length() == 0 ? tr("android.nothing_found") : "AutoEq");
                Form rows = new Form(app);
                for (int i = 0; i < found.length(); i++) {
                    JSONArray entry = found.optJSONArray(i);
                    String name = entry.optString(1);
                    rows.action(name, tr("equalizer.measured_by") + " " + entry.optString(2), () -> app.callSlowly(
                            "headphones.load", Json.of("at", entry.optInt(0)), bands -> {
                                use.accept((JSONArray) bands, name);
                                app.close(page);
                            }, null));
                }
                rows.view.removeView(rows.column);
                list.removeAllViews();
                list.addView(rows.column);
            }, () -> status.setText(""));
        };
        query.addTextChangedListener(new MainActivity.Typed(text -> {
            page.view.removeCallbacks(find);
            page.view.postDelayed(find, 250);
        }));
        find.run();
        return page;
    }
}
