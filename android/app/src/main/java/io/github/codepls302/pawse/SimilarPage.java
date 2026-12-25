package io.github.codepls302.pawse;

import static io.github.codepls302.pawse.Words.tr;

import android.content.res.ColorStateList;
import android.view.View;
import android.widget.LinearLayout;
import android.widget.ProgressBar;
import android.widget.Switch;
import android.widget.TextView;

import org.json.JSONObject;

/** Music that goes together: the analysis behind it, how far that is, and what uses it. */
final class SimilarPage extends Page {
    private static final int LOOK_EVERY_MS = 1500;

    private final Settings settings;
    private final Form form;
    private final Switch toggle;
    private final LinearLayout status;
    private final TextView count, phase, notes, start, forget;
    private final ProgressBar bar;
    private final Runnable look = this::look;
    private JSONObject state = new JSONObject();

    SimilarPage(MainActivity app) {
        super(app);
        settings = player.settings;
        title = tr("similar.settings_title");
        form = new Form(app);
        view = form.view;
        toggle = form.toggle(tr("similar_tracks"), tr("phone.similar_desc"), settings.on("similar_tracks_enabled"),
                this::enable);

        count = ui.text("", 15, Theme.TEXT, false);
        phase = ui.prose("", 13, Theme.MUTED);
        notes = ui.prose("", 13, Theme.MUTED);
        bar = new ProgressBar(app, null, android.R.attr.progressBarStyleHorizontal);
        start = ui.button("", false, v -> AnalysisJob.pause(player, isRunning()));
        forget = ui.button("", false, v -> app.call("similar.forget", Json.of(), done -> look()));
        LinearLayout buttons = ui.row();
        buttons.addView(start, ui.rest());
        LinearLayout.LayoutParams second = ui.rest();
        second.leftMargin = ui.px(10);
        buttons.addView(forget, second);
        status = ui.column(count);
        status.addView(bar, ui.below(6));
        status.addView(phase, ui.below(4));
        status.addView(notes, ui.below(4));
        status.addView(buttons, ui.below(12));
        status.setVisibility(View.GONE);
        form.custom(status);

        form.toggle("similar_autoplay", tr("similar.autoplay"), tr("similar.autoplay_desc"));
        form.toggle("sound_genres_shown", tr("similar.genres"), tr("similar.genres_desc"));
        styled();
        view.addOnAttachStateChangeListener(new View.OnAttachStateChangeListener() {
            @Override
            public void onViewAttachedToWindow(View v) {
                look();
            }

            @Override
            public void onViewDetachedFromWindow(View v) {
                view.removeCallbacks(look);
            }
        });
    }

    private boolean isRunning() {
        return state.optBoolean("running");
    }

    private void enable(boolean on) {
        if (on && !state.optBoolean("model")) {
            // Off again until the listener has seen what it takes.
            toggle.setChecked(false);
            Models.ask(app, state.optString("size"), () -> {
                turn(true);
                toggle.setChecked(true);
                app.call("similar.fetch", Json.of(), done -> look());
            });
        } else if (on != settings.on("similar_tracks_enabled")) {
            turn(on);
        }
    }

    private void turn(boolean on) {
        settings.set("similar_tracks_enabled", on);
        app.settingChanged("similar_tracks_enabled");
        if (on) settings.kept.edit().remove("similar_paused").apply();
        AnalysisJob.plan(player, false);
        look();
    }

    private void look() {
        view.removeCallbacks(look);
        if (!view.isAttachedToWindow() || !app.visible()) return;
        app.call("similar.state", Json.of(), answer -> show((JSONObject) answer));
    }

    private void show(JSONObject now) {
        state = now;
        boolean on = settings.on("similar_tracks_enabled"), fetching = now.optBoolean("fetching");
        status.setVisibility(on ? View.VISIBLE : View.GONE);
        view.removeCallbacks(look);
        if (!on) return;
        String refusal = Json.text(now, "refusal");
        boolean usable = refusal.isEmpty(), left = now.optBoolean("left");
        String waits = AnalysisJob.waits;
        boolean paused = AnalysisJob.isPaused(player);
        count.setText(usable ? now.optString("count") : refusal);
        String says = now.optString("phase");
        if (says.isEmpty() && usable) {
            says = !left ? tr("phone.similar_done") : paused ? tr("phone.similar_paused")
                    : waits != null ? tr(waits) : tr("phone.similar_waits");
        }
        phase.setText(says);
        notes.setText(String.join("\n", Json.texts(now.optJSONArray("notes"))));
        notes.setVisibility(notes.length() == 0 ? View.GONE : View.VISIBLE);
        bar.setMax(Math.max(1, now.optInt("total")));
        bar.setProgress(now.optInt("done"));
        bar.setVisibility(usable ? View.VISIBLE : View.GONE);
        boolean running = isRunning();
        start.setText(tr(running ? "pause" : "phone.similar_start"));
        start.setVisibility(usable && !fetching && (running || left) ? View.VISIBLE : View.GONE);
        forget.setText(tr("phone.model_delete") + " (" + now.optString("size") + ")");
        forget.setVisibility(now.optBoolean("model") && !running ? View.VISIBLE : View.GONE);
        view.postDelayed(look, LOOK_EVERY_MS);
    }

    @Override
    void changed(String what) {
        if (what.equals("similar") || what.equals("jobs")) look();
    }

    @Override
    void shown() {
        look();
    }

    @Override
    void styled() {
        bar.setProgressTintList(ColorStateList.valueOf(Theme.color(Theme.ACCENT)));
        bar.setProgressBackgroundTintList(ColorStateList.valueOf(Theme.color(Theme.MUTED)));
    }

    /** What the queue can do with it. */
    static void menu(MainActivity app) {
        Settings settings = app.player.settings;
        Sheet sheet = new Sheet(app, tr("similar.menu"));
        sheet.item(R.drawable.radio, tr("similar.radio"), () -> fill(app, "similar.radio"));
        sheet.item(R.drawable.merge, tr("similar.mix"), () -> fill(app, "similar.mix"));
        sheet.section(tr("similar.tracks"));
        String now = settings.text("similar_familiarity");
        String[][] kinds = {{"familiar", "similar.familiar"}, {"any", "similar.any"}, {"new", "similar.unheard"}};
        for (String[] kind : kinds) {
            sheet.pick(tr(kind[1]), kind[0].equals(now), () -> settings.set("similar_familiarity", kind[0]));
        }
        sheet.show();
    }

    private static void fill(MainActivity app, String command) {
        app.callSlowly(command, Json.of(), done -> app.player.editQueue(() -> false), null);
    }
}
