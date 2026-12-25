package io.github.codepls302.pawse;

import static io.github.codepls302.pawse.Words.tr;

import android.view.View;
import android.widget.EditText;
import android.widget.LinearLayout;
import android.widget.TextView;

import org.json.JSONObject;

import java.util.function.Consumer;

/** The tools: equalizer, sleep timer, the AI prompt, covers and chords. */
final class ToolsPage extends Page {
    private static final int[] MINUTES = {15, 30, 45, 60, 90, 120};
    private static final int[] FADES = {5, 10, 15, 20, 30, 45, 60, 90, 120, 180, 300, 600};

    private final Form form;
    private Consumer<JSONObject> showTimer;

    /** The list of them, which is a tab. */
    ToolsPage(MainActivity app) {
        this(app, tr("tools.tools"));
        tool(R.drawable.equalizer, tr("equalizer.title"), () -> app.open(new EqualizerPage(app)));
        tool(R.drawable.moon, tr("tools.tools_timer"), () -> app.open(timer(app)));
        tool(R.drawable.sparkles, tr("tools.tools_ai_prompt"), () -> app.open(prompt(app)));
        tool(R.drawable.image, tr("tools.tools_covers"), () -> app.open(new ListPage(app, Native.COVERLESS)));
        tool(R.drawable.search, tr("tools.covers_find"), () -> app.open(FindPage.covers(app)));
        tool(R.drawable.chords, tr("phone.chords_title"), () -> app.open(new ChordsPage(app)));
    }

    private ToolsPage(MainActivity app, String title) {
        super(app);
        this.title = title;
        form = new Form(app);
        view = form.view;
    }

    private void tool(int icon, String name, Runnable open) {
        android.widget.ImageView image = Ui.colored(new android.widget.ImageView(app), Theme.ACCENT);
        image.setImageResource(icon);
        LinearLayout row = ui.row();
        LinearLayout.LayoutParams square = ui.size(ui.px(24), ui.px(24));
        square.rightMargin = ui.px(18);
        row.addView(image, square);
        row.addView(ui.text(name, 17, Theme.TEXT, false), ui.rest());
        row.setPadding(ui.px(20), 0, ui.px(20), 0);
        row.setMinimumHeight(ui.px(64));
        Ui.pressable(row, v -> open.run());
        form.column.addView(row);
    }

    // The sleep timer.

    static ToolsPage timer(MainActivity app) {
        ToolsPage page = new ToolsPage(app, tr("tools.tools_timer"));
        page.fillTimer();
        return page;
    }

    private void fillTimer() {
        Settings settings = player.settings;
        form.note(tr("tools.timer_intro"));
        TextView left = form.custom(ui.text("", 40, Theme.TEXT, true));
        TextView status = form.note("");
        LinearLayout running = form.buttons(
                ui.button(tr("tools.timer_extend_t", 5), false, v -> timer("extend", 5)),
                ui.button(tr("tools.timer_extend_t", 15), false, v -> timer("extend", 15)),
                ui.button(tr("tools.timer_cancel"), true, v -> timer("cancel", 0)));
        form.section(tr("tools.timer_start"));
        for (int from = 0; from < MINUTES.length; from += 3) {
            View[] row = new View[3];
            for (int i = 0; i < 3; i++) {
                int minutes = MINUTES[from + i];
                row[i] = ui.button(tr("tools.timer_minutes_t", minutes), false, v -> timer("start", minutes));
            }
            form.buttons(row);
        }
        form.buttons(ui.button(tr("tools.timer_end_of_track"), false, v -> timer("track", 0)),
                ui.button(tr("android.other_time"), false, v -> askMinutes(tr("tools.timer_start"), 20,
                        minutes -> timer("start", minutes))));
        showTimer = state -> {
            String time = state.optString("left");
            left.setText(time);
            left.setVisibility(time.isEmpty() ? View.GONE : View.VISIBLE);
            status.setText(state.optString("status"));
            running.setVisibility(time.isEmpty() ? View.GONE : View.VISIBLE);
        };

        JSONObject timer = settings.object("sleep_timer");
        form.section(tr("tools.timer_fade"));
        form.toggle(tr("tools.timer_fade"), tr("android.fade_desc"), timer.optBoolean("fade_out"),
                on -> change("fade_out", on));
        String[] values = new String[FADES.length], labels = new String[FADES.length];
        for (int i = 0; i < FADES.length; i++) {
            values[i] = String.valueOf(FADES[i]);
            labels[i] = FADES[i] < 60 ? tr("tools.timer_seconds_t", FADES[i])
                    : NowPlayingPage.time(FADES[i] * 1000L) + " " + tr("tools.timer_minutes_unit");
        }
        form.choice(tr("track.duration"), null, values, labels, timer.optString("fade_secs"),
                value -> change("fade_secs", Integer.parseInt(value)));
        form.section(tr("tools.timer_auto"));
        form.toggle(tr("tools.timer_auto"), tr("tools.timer_auto_desc"), timer.optBoolean("auto"),
                on -> change("auto", on));
        clock(tr("android.from"), "auto_from_min", timer.optInt("auto_from_min"));
        clock(tr("android.until"), "auto_until_min", timer.optInt("auto_until_min"));
        TextView[] span = new TextView[1];
        span[0] = form.action(tr("tools.timer_auto_duration"),
                tr("tools.timer_minutes_t", timer.optInt("auto_duration_min")),
                () -> askMinutes(tr("tools.timer_auto_duration"), 30, minutes -> {
                    change("auto_duration_min", minutes);
                    span[0].setText(tr("tools.timer_minutes_t", minutes));
                }));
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

    private final Runnable tick = this::tick;

    /** While the page is in sight. */
    private void tick() {
        if (view.isAttachedToWindow() && app.visible()) timer("state", 0);
    }

    @Override
    void playerChanged() {
        if (showTimer != null) tick();
    }

    private void timer(String action, int minutes) {
        view.removeCallbacks(tick);
        player.timer(action, minutes, state -> {
            showTimer.accept(state);
            if (!state.optString("left").isEmpty()) view.postDelayed(tick, 1000);
        });
    }

    private void change(String field, Object value) {
        player.settings.set("sleep_timer", field, value);
        app.settingChanged("sleep_timer");
    }

    private void askMinutes(String title, int now, Consumer<Integer> use) {
        EditText field = ui.field(tr("tools.timer_minutes_unit"), String.valueOf(now));
        field.setInputType(android.text.InputType.TYPE_CLASS_NUMBER);
        field.setSelectAllOnFocus(true);
        new Sheet(app, title).add(field).buttons(tr("cancel"), tr("tools.timer_run"), () -> {
            String text = field.getText().toString();
            int minutes = text.length() > 4 || text.isEmpty() ? 0 : Integer.parseInt(text);
            if (minutes > 0) use.accept(minutes);
        }).show();
    }

    private void clock(String name, String field, int now) {
        TextView[] shown = new TextView[1];
        int[] minutes = {now};
        shown[0] = form.action(name, hour(now), () -> {
            android.app.TimePickerDialog dialog = new android.app.TimePickerDialog(app,
                    Theme.dark ? android.R.style.Theme_Material_Dialog_Alert
                            : android.R.style.Theme_Material_Light_Dialog_Alert,
                    (picker, hour, minute) -> {
                        minutes[0] = hour * 60 + minute;
                        change(field, minutes[0]);
                        shown[0].setText(hour(minutes[0]));
                    }, minutes[0] / 60, minutes[0] % 60, android.text.format.DateFormat.is24HourFormat(app));
            app.watch(dialog);
            dialog.show();
        });
    }

    private String hour(int minutes) {
        java.util.Calendar day = java.util.Calendar.getInstance();
        day.set(java.util.Calendar.HOUR_OF_DAY, minutes / 60);
        day.set(java.util.Calendar.MINUTE, minutes % 60);
        return android.text.format.DateFormat.getTimeFormat(app).format(day.getTime());
    }

    // The AI prompt.

    private int mode, period = 1, window = 1, detail = 1, count = 10;

    static ToolsPage prompt(MainActivity app) {
        ToolsPage page = new ToolsPage(app, tr("tools.tools_ai_prompt"));
        page.fillPrompt();
        return page;
    }

    private static String[] numbers(int count) {
        String[] out = new String[count];
        for (int i = 0; i < count; i++) out[i] = String.valueOf(i);
        return out;
    }

    private void fillPrompt() {
        form.note(tr("tools.ai_prompt_intro"));
        TextView[] note = new TextView[1];
        String[] about = {
            tr("tools.ai_prompt_mode_new_desc"), tr("tools.ai_prompt_mode_releases_desc"),
            tr("tools.ai_prompt_mode_library_desc"), tr("tools.ai_prompt_mode_forgotten_desc"),
        };
        form.choice(tr("tools.ai_prompt_mode"), null, numbers(4), new String[] {
            tr("tools.ai_prompt_mode_new"), tr("tools.ai_prompt_mode_releases"),
            tr("tools.ai_prompt_mode_library"), tr("tools.ai_prompt_mode_forgotten"),
        }, "0", value -> {
            mode = Integer.parseInt(value);
            note[0].setText(about[mode]);
        });
        note[0] = form.note(about[0]);
        String[] periods = {
            tr("tools.ai_prompt_period_week"), tr("tools.ai_prompt_period_month"),
            tr("tools.ai_prompt_period_half_year"), tr("tools.ai_prompt_period_all"),
        };
        form.choice(tr("tools.ai_prompt_period"), tr("tools.ai_prompt_period_desc"), numbers(4), periods, "1",
                value -> period = Integer.parseInt(value));
        form.choice(tr("tools.ai_prompt_window"), tr("tools.ai_prompt_window_desc"), numbers(3),
                new String[] {periods[0], periods[1], periods[2]}, "1", value -> window = Integer.parseInt(value));
        String[] counts = {"5", "10", "20", "50"};
        form.choice(tr("tools.ai_prompt_count"), null, counts, counts, "10", value -> count = Integer.parseInt(value));
        form.choice(tr("tools.ai_prompt_detail"), tr("tools.ai_prompt_detail_desc"), numbers(3), new String[] {
            tr("tools.ai_prompt_detail_low"), tr("tools.ai_prompt_detail_medium"), tr("tools.ai_prompt_detail_high"),
        }, "1", value -> detail = Integer.parseInt(value));
        EditText wishes = form.field(tr("tools.ai_prompt_wishes"), "", tr("tools.ai_prompt_wishes_placeholder"), false, 2);

        TextView[] result = new TextView[1];
        LinearLayout[] use = new LinearLayout[1];
        form.buttons(ui.button(tr("tools.ai_prompt_build"), true, v -> app.callSlowly("ai.prompt",
                Json.of("mode", mode, "period", period, "window", window, "count", count, "detail", detail,
                        "wishes", wishes.getText().toString()), answer -> {
                    JSONObject built = (JSONObject) answer;
                    result[0].setText(built.optString("note"));
                    use[0].setVisibility(View.VISIBLE);
                    use[0].setTag(R.id.prompt, built.optString("prompt"));
                }, null)));
        result[0] = form.note("");
        use[0] = form.buttons(ui.button(tr("copy"), false, v -> DetailsPage.copy(app, (String) use[0].getTag(R.id.prompt))),
                ui.button(tr("android.share"), false, v -> app.startActivity(android.content.Intent.createChooser(
                        new android.content.Intent(android.content.Intent.ACTION_SEND).setType("text/plain")
                                .putExtra(android.content.Intent.EXTRA_TEXT, (String) use[0].getTag(R.id.prompt)),
                        null))));
        use[0].setVisibility(View.GONE);

        form.section(tr("tools.ai_answer"));
        form.note(tr("tools.ai_answer_desc"));
        EditText answer = form.field(tr("tools.ai_answer_text"), "", "", false, 4);
        EditText name = form.field(tr("tools.ai_answer_name"), "", tr("tools.ai_answer_name_placeholder"), false, 1);
        TextView[] outcome = new TextView[1];
        form.buttons(ui.button(tr("tools.ai_answer_create"), true, v -> app.callSlowly("ai.answer",
                Json.of("text", answer.getText().toString(), "name", name.getText().toString(),
                        "wishes", wishes.getText().toString()), done -> {
                    JSONObject made = (JSONObject) done;
                    StringBuilder text = new StringBuilder(made.optString("note"));
                    java.util.List<String> missing = Json.texts(made.optJSONArray("missing"));
                    if (!missing.isEmpty()) {
                        text.append("\n\n").append(tr("tools.ai_answer_missing")).append('\n');
                        text.append(String.join("\n", missing));
                    }
                    outcome[0].setText(text);
                    app.libraryChanged();
                }, null)));
        outcome[0] = form.note("");
    }
}
