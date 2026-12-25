package io.github.codepls302.pawse;

import static io.github.codepls302.pawse.Words.tr;

import android.content.Intent;
import android.net.Uri;
import android.view.Gravity;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.TextView;

/** The first start: look, language, access to the music. Later only the access, if it is gone. */
final class WelcomePage extends Page {
    WelcomePage(MainActivity app) {
        super(app);
        Settings settings = player.settings;
        boolean first = !settings.on("onboarding_complete");
        Form form = new Form(app);
        ImageView paw = Ui.colored(new ImageView(app), Theme.ACCENT);
        paw.setImageResource(R.drawable.paw);
        LinearLayout.LayoutParams square = ui.size(ui.px(72), ui.px(72));
        square.gravity = Gravity.CENTER;
        square.setMargins(0, ui.px(48), 0, ui.px(16));
        form.column.addView(paw, square);
        TextView title = ui.text(tr("onboarding_title"), 24, Theme.TEXT, true);
        title.setGravity(Gravity.CENTER);
        title.setMaxLines(2);
        form.custom(title);
        if (first) {
            TextView subtitle = form.note(tr("onboarding_subtitle"));
            subtitle.setGravity(Gravity.CENTER);
            form.action(tr("onboarding_theme_prompt"), ThemePage.name(settings.text("theme")),
                    () -> app.open(new ThemePage(app, null, null)));
            SettingsPage.language(app, form, tr("onboarding_language_prompt"));
        }
        boolean allowed = Scanner.allowed(app);
        TextView why = form.note(tr("android.access_why"));
        why.setGravity(Gravity.CENTER);
        LinearLayout.LayoutParams wide = (LinearLayout.LayoutParams) why.getLayoutParams();
        wide.topMargin = ui.px(16);
        form.buttons(allowed ? ui.button(tr("onboarding_finish"), true, v -> finish())
                : ui.button(tr("android.allow_access"), true, v -> ask()));
        if (!allowed) {
            form.buttons(ui.button(tr("android.connect_server"), false, v -> {
                finish();
                app.open(new ServersPage(app));
            }));
        }
        view = form.view;
    }

    private void ask() {
        if (!app.refusedForGood()) {
            app.askForAccess();
            return;
        }
        // Android no longer shows the question.
        app.startActivity(new Intent(android.provider.Settings.ACTION_APPLICATION_DETAILS_SETTINGS,
                Uri.fromParts("package", app.getPackageName(), null)));
    }

    private void finish() {
        player.settings.set("onboarding_complete", true);
        app.home();
    }

    /** Access was given, which was the last thing to do. */
    @Override
    void reload() {
        if (Scanner.allowed(app) && app.top() == this) finish();
    }

    @Override
    void settingChanged(String key) {
        if (key.equals("theme")) app.rebuild();
    }
}
