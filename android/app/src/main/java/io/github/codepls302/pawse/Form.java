package io.github.codepls302.pawse;

import android.os.Build;
import android.text.InputType;
import android.view.Gravity;
import android.view.View;
import android.widget.EditText;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.SeekBar;
import android.widget.Switch;
import android.widget.TextView;

import java.util.function.Consumer;
import java.util.function.Function;

/** A page of settings and the like, from top to bottom. */
final class Form {
    private final MainActivity app;
    private final Ui ui;
    private final Settings settings;
    final LinearLayout column;
    final ScrollView view;

    Form(MainActivity app) {
        this(app, app.ui.column(), new ScrollView(app));
        column.setPadding(0, 0, 0, ui.px(28));
        view.addView(column);
    }

    /** A part of another one, which goes into {@code column}. */
    Form(MainActivity app, LinearLayout column) {
        this(app, column, null);
    }

    private Form(MainActivity app, LinearLayout column, ScrollView view) {
        this.app = app;
        this.column = column;
        this.view = view;
        ui = app.ui;
        settings = app.player.settings;
    }

    private <V extends View> V add(V view, float above, float below) {
        view.setPadding(ui.px(20), ui.px(above), ui.px(20), ui.px(below));
        column.addView(view);
        return view;
    }

    Form section(String name) {
        TextView view = add(ui.text(name, 13, Theme.ACCENT, true), 22, 4);
        if (Build.VERSION.SDK_INT >= 28) view.setAccessibilityHeading(true);
        return this;
    }

    TextView note(String text) {
        return add(ui.prose(text, 13, Theme.MUTED), 4, 8);
    }

    private LinearLayout line(String name, String detail) {
        TextView title = ui.text(name, 16, Theme.TEXT, false);
        title.setMaxLines(3);
        LinearLayout text = ui.column(title);
        if (detail != null) text.addView(ui.prose(detail, 13, Theme.MUTED));
        return text;
    }

    /** Something to open or do. Returns the line below the name. */
    TextView action(String name, String detail, Runnable run) {
        LinearLayout row = line(name, detail == null ? "" : detail);
        TextView below = (TextView) row.getChildAt(1);
        if (detail == null) below.setVisibility(View.GONE);
        row.setMinimumHeight(ui.px(56));
        row.setGravity(Gravity.CENTER_VERTICAL);
        if (run != null) Ui.pressable(row, v -> run.run());
        add(row, 8, 8);
        return below;
    }

    Switch toggle(String name, String detail, boolean on, Consumer<Boolean> changed) {
        Switch toggle = new Switch(app);
        Ui.colored(toggle, Theme.TEXT);
        toggle.setChecked(on);
        toggle.setContentDescription(name);
        toggle.setOnCheckedChangeListener((button, checked) -> changed.accept(checked));
        LinearLayout row = ui.row();
        LinearLayout.LayoutParams text = ui.rest();
        text.rightMargin = ui.px(16);
        row.addView(line(name, detail), text);
        row.addView(toggle);
        row.setMinimumHeight(ui.px(56));
        Ui.pressable(row, v -> toggle.toggle());
        // The switch says all of it; twice would be once too often.
        row.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
        add(row, 8, 8);
        return toggle;
    }

    /** For a setting that is on or off. */
    Switch toggle(String key, String name, String detail) {
        return toggle(name, detail, settings.on(key), on -> {
            settings.set(key, on);
            app.settingChanged(key);
        });
    }

    /** One of a few. {@code labels} go with {@code values}. */
    TextView choice(String name, String detail, String[] values, String[] labels, String now, Consumer<String> chosen) {
        String[] current = {now};
        Function<String, String> label = value -> {
            for (int i = 0; i < values.length; i++) if (values[i].equals(value)) return labels[i];
            return value;
        };
        TextView[] shown = new TextView[1];
        shown[0] = action(name, label.apply(now), () -> {
            Sheet sheet = new Sheet(app, name, detail);
            for (int i = 0; i < values.length; i++) {
                String value = values[i];
                sheet.pick(labels[i], value.equals(current[0]), () -> {
                    current[0] = value;
                    shown[0].setText(label.apply(value));
                    chosen.accept(value);
                });
            }
            sheet.show();
        });
        return shown[0];
    }

    TextView choice(String key, String name, String detail, String[] values, String[] labels) {
        return choice(name, detail, values, labels, settings.text(key), value -> {
            settings.set(key, value);
            app.settingChanged(key);
        });
    }

    SeekBar slider(String name, String detail, float low, float high, float step, float now,
            Function<Float, String> label, Consumer<Float> changed) {
        TextView value = ui.text(label.apply(now), 14, Theme.MUTED, false);
        LinearLayout head = ui.row();
        head.addView(line(name, null), ui.rest());
        head.addView(value);
        SeekBar bar = Ui.colored(new SeekBar(app), Theme.ACCENT);
        bar.setMax(Math.round((high - low) / step));
        bar.setProgress(Math.round((now - low) / step));
        bar.setContentDescription(name);
        bar.setPadding(ui.px(10), ui.px(12), ui.px(10), ui.px(12));
        bar.setOnSeekBarChangeListener(new Slide(progress -> {
            float at = low + progress * step;
            value.setText(label.apply(at));
            changed.accept(at);
        }));
        LinearLayout all = ui.column(head, bar);
        if (detail != null) all.addView(ui.prose(detail, 13, Theme.MUTED));
        add(all, 10, 6);
        return bar;
    }

    SeekBar slider(String key, String name, String detail, float low, float high, float step,
            Function<Float, String> label) {
        return slider(name, detail, low, high, step, settings.number(key), label, value -> {
            settings.set(key, value);
            app.settingChanged(key);
        });
    }

    /** Only the listener's own moves. */
    static final class Slide implements SeekBar.OnSeekBarChangeListener {
        private final Consumer<Integer> moved;

        Slide(Consumer<Integer> moved) {
            this.moved = moved;
        }

        @Override
        public void onProgressChanged(SeekBar bar, int progress, boolean byUser) {
            if (byUser) moved.accept(progress);
        }

        @Override
        public void onStartTrackingTouch(SeekBar bar) {}

        @Override
        public void onStopTrackingTouch(SeekBar bar) {}
    }

    EditText field(String name, String value, String hint, boolean number, int lines) {
        EditText field = ui.field(hint, value);
        if (number) field.setInputType(InputType.TYPE_CLASS_NUMBER);
        else if (lines > 1) {
            field.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_MULTI_LINE);
            field.setMinLines(lines);
            field.setMaxLines(lines * 2);
            field.setGravity(Gravity.TOP);
        } else {
            field.setSingleLine();
        }
        LinearLayout all = ui.column();
        if (!name.isEmpty()) all.addView(ui.text(name, 13, Theme.MUTED, false));
        all.addView(field, ui.below(4));
        add(all, 6, 6);
        return field;
    }

    LinearLayout buttons(View... buttons) {
        LinearLayout row = ui.row();
        for (int i = 0; i < buttons.length; i++) {
            LinearLayout.LayoutParams size = ui.size(Ui.WRAP, Ui.WRAP);
            size.weight = 1;
            if (i > 0) size.leftMargin = ui.px(10);
            row.addView(buttons[i], size);
        }
        return add(row, 10, 8);
    }

    <V extends View> V custom(V view) {
        LinearLayout.LayoutParams params = ui.size(Ui.MATCH, Ui.WRAP);
        params.setMargins(ui.px(20), ui.px(8), ui.px(20), ui.px(8));
        column.addView(view, params);
        return view;
    }
}
