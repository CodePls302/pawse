package io.github.codepls302.pawse;

import static io.github.codepls302.pawse.Words.tr;

import org.json.JSONObject;

/** The theme and the spectrum a playlist brings along while it plays. */
final class LookPage extends Page {
    private final long id;
    private final Form form;
    private String theme;
    private JSONObject spectrum = new JSONObject();

    LookPage(MainActivity app, Row playlist) {
        super(app);
        id = playlist.id;
        title = playlist.title;
        form = new Form(app);
        view = form.view;
        app.call("playlist.appearance", Json.of("playlist", id), answer -> {
            JSONObject look = (JSONObject) answer;
            theme = look.isNull("theme") ? null : look.optString("theme");
            if (look.optJSONObject("spectrum") != null) spectrum = look.optJSONObject("spectrum");
            fill();
        });
    }

    private void fill() {
        form.column.removeAllViews();
        form.note(tr("playlist.appearance_hint"));
        form.action(tr("theme"), theme == null ? tr("playlist.appearance_app_default") : ThemePage.name(theme),
                () -> app.open(new ThemePage(app, theme, chosen -> {
                    theme = chosen;
                    save();
                    fill();
                })));
        form.section(tr("spectrum.title"));
        new SpectrumForm(form, true, key -> spectrum.isNull(key) ? null : spectrum.optString(key), (key, value) -> {
            Object typed = "true".equals(value) ? Boolean.TRUE : "false".equals(value) ? Boolean.FALSE : value;
            Json.put(spectrum, key, typed);
            save();
        }).fill();
        form.buttons(ui.button(tr("playlist.appearance_reset"), false, v -> {
            theme = null;
            spectrum = new JSONObject();
            save();
            fill();
        }));
    }

    private void save() {
        app.edit("playlist.set_appearance", Json.of("playlist", id, "theme", theme,
                "spectrum", spectrum.length() == 0 ? null : spectrum));
    }
}
