package io.github.codepls302.pawse;

import android.content.Intent;
import android.net.Uri;
import android.os.Build;
import android.view.View;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.Switch;
import android.widget.TextView;

import java.util.function.Consumer;

final class SettingsPage extends Page {
    private static final String[] THEMES = {"Like the system", "Light", "Dark"};

    private final LinearLayout column;
    private Switch files;

    SettingsPage(MainActivity app) {
        super(app);
        title = "Settings";
        Settings settings = player.settings;
        column = ui.column();
        column.setPadding(ui.px(16), 0, ui.px(16), ui.px(24));

        section("Look");
        TextView[] theme = new TextView[1];
        theme[0] = choice("Theme", THEMES[settings.number("theme")], v -> app.dialog()
                .setTitle("Theme")
                .setSingleChoiceItems(THEMES, settings.number("theme"), (dialog, picked) -> {
                    settings.set("theme", picked);
                    theme[0].setText(THEMES[picked]);
                    dialog.dismiss();
                    app.restyle();
                })
                .show());
        toggle("Colours from the cover", settings.on("adaptive", false), on -> {
            settings.set("adaptive", on);
            app.restyle();
        });
        toggle("Spectrum while playing", settings.on("spectrum", true), on -> settings.set("spectrum", on));

        section("Sound");
        choice("Equalizer", "Ten bands, 31 Hz to 16 kHz", v -> app.open(new EqualizerPage(app)));
        toggle("Even out loudness (ReplayGain)", settings.on("normalize", false), on -> {
            settings.set("normalize", on);
            settings.applySound();
        });

        section("Library");
        choice("Scan again", "New files are found without this", v -> app.scan(true));
        if (Build.VERSION.SDK_INT >= 30) {
            files = toggle("Read all files", Scanner.fullAccess(), on -> {});
            files.setOnClickListener(v -> {
                files.setChecked(Scanner.fullAccess());
                app.startActivity(new Intent(
                        android.provider.Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION,
                        Uri.fromParts("package", app.getPackageName(), null)));
            });
            TextView why = ui.text("Android does not count APE and DSD files, cue sheets and folder "
                    + "covers as music, and shows them only to apps with this access.", 13, Theme.MUTED, false);
            why.setMaxLines(6);
            column.addView(why);
        }

        section("About");
        choice("Pawse " + version(), "github.com/CodePls302/pawse", null);
        ScrollView scroll = new ScrollView(app);
        scroll.addView(column);
        view = scroll;
    }

    private String version() {
        try {
            return app.getPackageManager().getPackageInfo(app.getPackageName(), 0).versionName;
        } catch (android.content.pm.PackageManager.NameNotFoundException impossible) {
            return "";
        }
    }

    private void section(String name) {
        TextView view = ui.text(name, 13, Theme.MUTED, true);
        view.setPadding(0, ui.px(20), 0, ui.px(4));
        if (Build.VERSION.SDK_INT >= 28) view.setAccessibilityHeading(true);
        column.addView(view);
    }

    /** Returns the line below the name. */
    private TextView choice(String name, String detail, View.OnClickListener click) {
        TextView below = ui.text(detail, 13, Theme.MUTED, false);
        LinearLayout row = ui.column(ui.text(name, 16, Theme.TEXT, false), below);
        row.setPadding(0, ui.px(10), 0, ui.px(10));
        if (click != null) {
            row.setBackground(Ui.ripple(null, new android.graphics.drawable.ColorDrawable(-1)));
            row.setOnClickListener(click);
        }
        column.addView(row);
        return below;
    }

    private Switch toggle(String name, boolean on, Consumer<Boolean> changed) {
        Switch view = toggle(app, name, on, changed);
        column.addView(view);
        return view;
    }

    static Switch toggle(MainActivity app, String name, boolean on, Consumer<Boolean> changed) {
        Switch view = new Switch(app);
        view.setText(name);
        view.setTextSize(16);
        view.setMinHeight(app.ui.px(52));
        view.setChecked(on);
        view.setOnCheckedChangeListener((button, checked) -> changed.accept(checked));
        return Ui.colored(view, Theme.TEXT);
    }

    /** Back from Android's own settings. */
    @Override
    void reload() {
        if (files != null) files.setChecked(Scanner.fullAccess());
    }
}
