package io.github.codepls302.pawse;

import static io.github.codepls302.pawse.Words.tr;

import android.content.res.ColorStateList;
import android.view.View;
import android.view.WindowManager;
import android.widget.HorizontalScrollView;
import android.widget.LinearLayout;
import android.widget.ProgressBar;
import android.widget.TextView;

import org.json.JSONArray;
import org.json.JSONObject;

import java.io.File;

/** Chords and notes of a track, and a MIDI file of them. What was found stays until the next one. */
final class ChordsPage extends Page {
    private static final int LOOK_EVERY_MS = 300, ROLL_DP = 230;

    private final Form form;
    private final LinearLayout working;
    private final TextView name, detail, doing, failure, mode, forget;
    private final ProgressBar bar;
    /** Everything about the result, made anew for each. */
    private final LinearLayout found;
    private final Runnable look = this::look;
    private JSONObject state = new JSONObject();
    /** Whether to write down every instrument; null until it is known if that can be. */
    private Boolean every;
    private long shownRun = -1;
    private RollView roll;

    ChordsPage(MainActivity app) {
        super(app);
        title = tr("phone.chords_title");
        form = new Form(app);
        view = form.view;
        form.note(tr("phone.chords_intro"));
        mode = form.action(tr("phone.chords_mode"), "", this::chooseMode);
        form.buttons(ui.button(tr("phone.chords_current"), true, v -> start(Json.of())),
                ui.button(tr("phone.chords_pick"), false, v -> app.files().pickNamed("audio/*", "chords", (file, called) ->
                        start(Json.of("file", file, "name", called)))));
        name = ui.text("", 17, Theme.TEXT, true);
        detail = ui.text("", 14, Theme.MUTED, false);
        doing = ui.prose("", 13, Theme.MUTED);
        failure = ui.prose("", 14, Theme.TEXT);
        bar = new ProgressBar(app, null, android.R.attr.progressBarStyleHorizontal);
        bar.setMax(1000);
        working = ui.column(bar);
        working.addView(doing, ui.below(4));
        working.addView(ui.button(tr("cancel"), false, v -> app.call("chords.stop", Json.of(), done -> look())), ui.below(10));
        LinearLayout head = form.custom(ui.column(name, detail));
        head.addView(working, ui.below(10));
        head.addView(failure, ui.below(10));
        found = ui.column();
        form.column.addView(found);
        forget = form.action(tr("phone.model_delete"), "",
                () -> app.call("chords.forget", Json.of(), done -> {
                    every = false;
                    look();
                }));
        // Until something is known about them.
        for (View part : new View[] {(View) mode.getParent(), (View) forget.getParent(), working, failure}) {
            part.setVisibility(View.GONE);
        }
        styled();
    }

    /** The page, at work on {@code track}, or on the current one. */
    static ChordsPage of(MainActivity app, Long track) {
        ChordsPage page = new ChordsPage(app);
        page.start(track == null ? Json.of() : Json.of("track", track));
        return page;
    }

    private void start(JSONObject what) {
        // Which way to do it is only known with the first answer.
        app.call("chords.state", Json.of(), answer -> {
            show((JSONObject) answer);
            Runnable go = () -> {
                Json.put(what, "every_instrument", every);
                app.call("chords.analyse", what, done -> look());
            };
            // Nobody should download it for a phone that then says no.
            boolean missing = !state.optBoolean("model") && !state.optBoolean("short_of_memory");
            if (every && missing) Models.ask(app, state.optString("size"), go);
            else go.run();
        });
    }

    private void chooseMode() {
        Sheet sheet = new Sheet(app, tr("phone.chords_mode"));
        sheet.pick(tr("phone.chords_mode_fast"), !every, () -> change(false));
        sheet.add(ui.prose(tr("phone.chords_mode_fast_desc"), 13, Theme.MUTED));
        sheet.pick(tr("phone.chords_mode_all"), every, () -> change(true));
        sheet.add(ui.prose(tr("phone.chords_mode_all_desc"), 13, Theme.MUTED));
        sheet.show();
    }

    /** What is on the page is listened to again, the other way. */
    private void change(boolean all) {
        if (all == every) return;
        setMode(all);
        if (name.length() > 0) start(Json.of("again", true));
    }

    private void setMode(boolean all) {
        every = all;
        mode.setText(tr(all ? "phone.chords_mode_all" : "phone.chords_mode_fast"));
    }

    private void look() {
        view.removeCallbacks(look);
        if (app.visible()) app.call("chords.state", Json.of(), answer -> show((JSONObject) answer));
    }

    private void show(JSONObject now) {
        state = now;
        boolean running = now.optBoolean("running"), model = now.optBoolean("model");
        // The model says that this is what the listener came for.
        if (every == null) setMode(model);
        place(mode, now.optBoolean("every_instrument"));
        place(forget, model && !running);
        forget.setText(now.optString("size"));
        name.setText(now.optString("title"));
        detail.setText(now.optString("detail"));
        name.setVisibility(name.length() == 0 ? View.GONE : View.VISIBLE);
        detail.setVisibility(detail.length() == 0 ? View.GONE : View.VISIBLE);
        working.setVisibility(running ? View.VISIBLE : View.GONE);
        bar.setProgress(now.optInt("permille"));
        doing.setText(now.optString("doing"));
        failure.setText(Json.text(now, "failure"));
        failure.setVisibility(failure.length() == 0 ? View.GONE : View.VISIBLE);
        // Long enough for the screen to go off, which would leave Android free to end this.
        if (running) app.getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
        else app.getWindow().clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
        view.removeCallbacks(look);
        if (running) view.postDelayed(look, LOOK_EVERY_MS);
        long run = now.optBoolean("found") ? now.optLong("run") : -1;
        if (run == shownRun) return;
        shownRun = run;
        found.removeAllViews();
        if (run >= 0) app.call("chords.result", Json.of(), answer -> {
            if (run == shownRun && answer instanceof JSONObject result) fill(result);
        });
    }

    private static void place(TextView below, boolean there) {
        ((View) below.getParent()).setVisibility(there ? View.VISIBLE : View.GONE);
    }

    private void fill(JSONObject result) {
        found.removeAllViews();
        Form part = new Form(app, found);
        part.section(tr("phone.chords_result"));
        JSONArray chords = result.optJSONArray("chords"), instruments = result.optJSONArray("instruments");
        LinearLayout facts = ui.row(fact("phone.chords_key", result.optString("key")),
                fact("phone.chords_tempo", result.optString("tempo")),
                fact("phone.chords_chords", String.valueOf(chords.length())),
                fact("phone.chords_notes", result.optString("notes")));
        for (int i = 0; i < facts.getChildCount(); i++) facts.getChildAt(i).setLayoutParams(ui.rest());
        part.custom(facts);

        roll = new RollView(app, ui.dp);
        HorizontalScrollView scroll = new HorizontalScrollView(app);
        scroll.setFillViewport(true);
        roll.setContentDescription(tr("phone.chords_notes"));
        scroll.addView(roll, new android.widget.FrameLayout.LayoutParams(Ui.WRAP, ui.px(ROLL_DP)));
        LinearLayout box = ui.box(scroll);
        Ui.round(box, 14 * ui.dp);
        part.custom(box);
        draw();

        boolean many = instruments.length() > 0;
        if (many) {
            part.section(tr("phone.chords_instruments"));
            part.note(tr("phone.chords_tap_to_hide"));
            for (int i = 0; i < instruments.length(); i++) part.column.addView(legend(instruments.optJSONObject(i), i));
        }
        part.section(tr("phone.chords_file"));
        saves(part, "phone.chords_with_chords", "chords", 0, result.optBoolean("with_chords"));
        if (!many) saves(part, "phone.chords_with_notes", "notes", 0, result.optBoolean("with_notes"));
        for (int i = 0; i < instruments.length(); i++) {
            JSONObject instrument = instruments.optJSONObject(i);
            int index = i;
            part.toggle(instrument.optString("name"), null, instrument.optBoolean("saved"), on -> choose("saved", index, on));
        }
        saves(part, "phone.chords_quantize", "quantize", 0, result.optBoolean("quantize"));
        part.custom(ui.button(tr("phone.chords_save"), true, v -> save()));

        part.section(tr("phone.chords_chords"));
        if (chords.length() == 0) part.note(tr("phone.chords_none"));
        LinearLayout list = ui.column();
        for (int i = 0; i < chords.length(); i++) {
            JSONArray chord = chords.optJSONArray(i);
            TextView at = ui.text(chord.optString(0), 13, Theme.MUTED, false);
            TextView symbol = ui.text(chord.optString(1), 15, Theme.TEXT, true);
            LinearLayout row = ui.row();
            row.addView(at, ui.size(ui.px(64), Ui.WRAP));
            row.addView(symbol, ui.size(ui.px(76), Ui.WRAP));
            row.addView(ui.text(chord.optString(2), 13, Theme.MUTED, false), ui.rest());
            row.addView(ui.text(chord.optString(3), 13, Theme.MUTED, false));
            row.setMinimumHeight(ui.px(34));
            list.addView(row);
        }
        part.custom(list);
    }

    private void saves(Form part, String text, String what, int index, boolean on) {
        part.toggle(tr(text), null, on, now -> choose(what, index, now));
    }

    private void choose(String what, int instrument, boolean on) {
        app.call("chords.choose", Json.of("what", what, "instrument", instrument, "on", on), done -> {
            if (what.equals("shown")) draw();
        });
    }

    private void draw() {
        RollView into = roll;
        app.call("chords.roll", Json.of(), answer -> {
            if (answer instanceof JSONObject notes) into.show(notes);
        });
    }

    private LinearLayout fact(String label, String value) {
        return ui.column(ui.text(tr(label), 12, Theme.MUTED, false), ui.text(value, 16, Theme.TEXT, true));
    }

    private View legend(JSONObject instrument, int index) {
        View color = new View(app);
        color.setBackground(Ui.shape(3 * ui.dp, instrument.optInt("color"), 0));
        LinearLayout.LayoutParams square = ui.size(ui.px(14), ui.px(14));
        square.rightMargin = ui.px(14);
        LinearLayout row = ui.row();
        row.addView(color, square);
        row.addView(ui.text(instrument.optString("name"), 15, Theme.TEXT, false), ui.rest());
        row.addView(ui.text(instrument.optString("count"), 13, Theme.MUTED, false));
        row.setPadding(ui.px(20), 0, ui.px(20), 0);
        row.setMinimumHeight(ui.px(44));
        boolean[] on = {!instrument.optBoolean("hidden")};
        row.setAlpha(on[0] ? 1 : 0.45f);
        row.setSelected(on[0]);
        Ui.pressable(row, v -> {
            on[0] = !on[0];
            row.setAlpha(on[0] ? 1 : 0.45f);
            row.setSelected(on[0]);
            choose("shown", index, on[0]);
        });
        return row;
    }

    private void save() {
        File file = new File(app.getCacheDir(), "chords.mid");
        app.call("chords.save", Json.of("file", file.getPath()), name -> {
            if (name instanceof String called) app.files().write(called, file);
        });
    }

    @Override
    void shown() {
        look();
    }

    @Override
    void hidden() {
        view.removeCallbacks(look);
        app.getWindow().clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
    }

    @Override
    void changed(String what) {
        if (what.equals("jobs") && !state.optBoolean("running")) look();
    }

    @Override
    void styled() {
        bar.setProgressTintList(ColorStateList.valueOf(Theme.color(Theme.ACCENT)));
        bar.setProgressBackgroundTintList(ColorStateList.valueOf(Theme.color(Theme.MUTED)));
        if (roll != null) roll.invalidate();
    }
}
