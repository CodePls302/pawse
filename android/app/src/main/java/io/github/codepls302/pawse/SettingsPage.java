package io.github.codepls302.pawse;

import static io.github.codepls302.pawse.Words.tr;

import android.content.Intent;
import android.net.Uri;
import android.os.Build;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.Switch;
import android.widget.TextView;

import org.json.JSONArray;

import java.io.File;
import java.io.IOException;
import java.nio.file.StandardCopyOption;
import java.util.ArrayList;
import java.util.List;
import java.util.function.Consumer;
import java.util.function.Function;

/** The settings: a list of groups, and a page for each. */
final class SettingsPage extends Page {
    private static final String REPOSITORY = "https://github.com/CodePls302/pawse";
    private static final Function<Float, String> WHOLE = value -> String.valueOf(Math.round(value));

    private final Settings settings;
    private final Form form;
    private Switch files;
    private Updater updater;

    SettingsPage(MainActivity app) {
        this(app, "settings");
        group(R.drawable.image, "settings_appearance", SettingsPage::appearance);
        group(R.drawable.play, "settings_now_playing", SettingsPage::nowPlaying);
        group(R.drawable.spectrum, "spectrum.title", SettingsPage::spectrum);
        group(R.drawable.lyrics, "lyrics", SettingsPage::lyrics);
        group(R.drawable.equalizer, "android.playback", SettingsPage::playback);
        group(R.drawable.folder, "settings_library", SettingsPage::library);
        if (android.os.Process.is64Bit()) open(R.drawable.sparkles, "similar.settings_title", SimilarPage::new);
        open(R.drawable.swap, "import.servers_title", ServersPage::new);
        open(R.drawable.share, "server_scrobbling_link", ScrobblePage::new);
        group(R.drawable.queue, "settings_top_bar", SettingsPage::sections);
        remote = open(R.drawable.remote, "remote_control", SettingsPage::remote);
        showRemote();
        group(R.drawable.info, "menu_help", SettingsPage::about);
    }

    private SettingsPage(MainActivity app, String title) {
        super(app);
        settings = player.settings;
        this.title = tr(title);
        form = new Form(app);
        view = form.view;
    }

    private void group(int icon, String name, Function<MainActivity, SettingsPage> page) {
        open(icon, name, page);
    }

    /** Returns an empty line below the name. */
    private TextView open(int icon, String name, Function<MainActivity, ? extends Page> page) {
        ImageView image = Ui.colored(new ImageView(app), Theme.MUTED);
        image.setImageResource(icon);
        LinearLayout row = ui.row();
        LinearLayout.LayoutParams square = ui.size(ui.px(22), ui.px(22));
        square.rightMargin = ui.px(18);
        row.addView(image, square);
        TextView below = ui.text("", 13, Theme.MUTED, false);
        below.setVisibility(android.view.View.GONE);
        row.addView(ui.column(ui.text(tr(name), 16, Theme.TEXT, false), below), ui.rest());
        row.setPadding(ui.px(20), 0, ui.px(20), 0);
        row.setMinimumHeight(ui.px(58));
        Ui.pressable(row, v -> app.open(page.apply(app)));
        form.column.addView(row);
        return below;
    }

    // Look.

    private static SettingsPage appearance(MainActivity app) {
        SettingsPage page = new SettingsPage(app, "settings_appearance");
        page.fillAppearance();
        return page;
    }

    private TextView theme;

    private void fillAppearance() {
        theme = form.action(tr("theme"), ThemePage.name(settings.text("theme")),
                () -> app.open(new ThemePage(app, null, null)));
        form.toggle("dynamic_theme", tr("dynamic_theme"), tr("dynamic_theme_desc"));
        language(app, form, tr("language"));
        form.choice(tr("font_size"), tr("font_size_desc"), new String[] {"small", "medium", "large"},
                new String[] {tr("font_size_small"), tr("font_size_medium"), tr("font_size_large")},
                settings.text("font_scale"), value -> rebuildWith("font_scale", value));
        font();
        form.section(tr("blur_background"));
        form.choice("blur_background", tr("blur_background"), tr("blur_background_desc"),
                new String[] {"off", "cover_view", "all_views"},
                new String[] {tr("blur_background_off"), tr("blur_background_cover"), tr("blur_background_all")});
        form.slider("blur_intensity", tr("blur_intensity"), null, 0, 20, 1, WHOLE);
        form.slider("blur_interface_opacity", tr("blur_interface_opacity"), null, 0, 200, 5,
                value -> Math.round(value) + "%");
    }

    private void rebuildWith(String key, Object value) {
        settings.set(key, value);
        Words.forget();
        app.rebuild();
        app.open(new SettingsPage(app));
        app.open(appearance(app));
    }

    static void language(MainActivity app, Form form, String name) {
        form.action(name, languageName(app), () -> app.call("languages", Json.of(), answer -> {
            Settings settings = app.player.settings;
            JSONArray all = (JSONArray) answer;
            String now = settings.text("language");
            boolean welcome = !settings.on("onboarding_complete");
            Sheet sheet = new Sheet(app, tr("language"));
            Consumer<String> choose = code -> {
                settings.set("language", code);
                Words.forget();
                app.rebuild();
                if (welcome) return;
                app.open(new SettingsPage(app));
                app.open(appearance(app));
            };
            sheet.pick(tr("system"), now.equals("system"), () -> choose.accept("system"));
            for (int i = 0; i < all.length(); i++) {
                String code = all.optJSONArray(i).optString(0);
                sheet.pick(all.optJSONArray(i).optString(1), code.equals(now), () -> choose.accept(code));
            }
            sheet.show();
        }));
    }

    private static String languageName(MainActivity app) {
        String code = app.player.settings.text("language");
        if (code.equals("system")) return tr("system");
        java.util.Locale locale = java.util.Locale.forLanguageTag(code);
        return locale.getDisplayLanguage(locale);
    }

    private void font() {
        String now = settings.text("app_font"), shown = tr("system");
        for (Fonts.Font font : Fonts.ALL) if (font.key().equals(now) && font.name() != null) shown = font.name();
        if (now.equals(Fonts.OWN)) shown = tr("android.own_font");
        form.action(tr("lyrics_font"), shown, () -> {
            Sheet sheet = new Sheet(app, tr("lyrics_font"));
            for (Fonts.Font font : Fonts.ALL) {
                sheet.pick(font.name() == null ? tr("system") : font.name(), font.key().equals(now),
                        () -> rebuildWith("app_font", font.key()));
            }
            sheet.pick(tr("android.own_font"), now.equals(Fonts.OWN), () -> app.files().pick("*/*", "font", file -> {
                try {
                    java.nio.file.Files.copy(new File(file).toPath(), Fonts.own(app).toPath(),
                            StandardCopyOption.REPLACE_EXISTING);
                    rebuildWith("app_font", Fonts.OWN);
                } catch (IOException e) {
                    app.say(tr("tag_cover_unreadable"));
                }
            }));
            sheet.show();
        });
    }

    // Now playing.

    private static SettingsPage nowPlaying(MainActivity app) {
        SettingsPage page = new SettingsPage(app, "settings_now_playing");
        Form form = page.form;
        form.choice("now_playing_details", tr("now_playing_details"), tr("now_playing_details_desc"),
                new String[] {"specs", "album", "year", "hidden"}, new String[] {
                    tr("now_playing_details_specs"), tr("now_playing_details_album"), tr("album_year"),
                    tr("albums_artist_hidden"),
                });
        form.toggle("show_repeat_shuffle", tr("repeat_shuffle"), tr("repeat_shuffle_desc"));
        form.toggle("show_time_labels", tr("time_labels"), tr("time_labels_desc"));
        form.toggle("show_track_duration", tr("track_duration"), tr("android.track_duration_desc"));
        form.section(tr("phone.art_title"));
        form.toggle("cover_art_3d_enabled", tr("phone.art_title"), tr("phone.art_desc"));
        form.choice("cover_art_3d_style", tr("phone.art_object"), null, ArtView.STYLES.toArray(new String[0]),
                Menus.artNames());
        form.section(tr("cover_mode"));
        form.note(tr("android.cover_view_hint"));
        form.toggle("cover_show_artist", tr("artist_name"), tr("cover_artist_desc"));
        form.toggle("cover_show_progress", tr("cover_progress"), tr("cover_progress_desc"));
        form.toggle("cover_show_controls", tr("cover_controls"), tr("cover_controls_desc"));
        form.toggle(tr("full_screen"), tr("android.full_screen_desc"),
                page.settings.text("full_screen_mode").equals("system"),
                on -> page.settings.set("full_screen_mode", on ? "system" : "windowed"));
        return page;
    }

    static SettingsPage spectrum(MainActivity app) {
        SettingsPage page = new SettingsPage(app, "spectrum.title");
        Settings settings = page.settings;
        new SpectrumForm(page.form, false, key -> settings.text("spectrum_" + key), (key, value) -> {
            settings.set("spectrum_" + key, value);
            app.settingChanged("spectrum_" + key);
        }).fill();
        page.form.slider("spectrum_backdrop_blur", tr("spectrum.backdrop_blur"), null, 12, 72, 2, WHOLE);
        page.form.slider("spectrum_backdrop_opacity", tr("spectrum.backdrop_opacity"), null, 10, 100, 5,
                value -> Math.round(value) + "%");
        return page;
    }

    static SettingsPage lyrics(MainActivity app) {
        SettingsPage page = new SettingsPage(app, "lyrics");
        Form form = page.form;
        form.toggle("lyrics_from_internet", tr("lyrics_from_internet"), tr("lyrics_from_internet_desc"));
        form.toggle("lyrics_prefer_web", tr("lyrics_prefer_web"), tr("lyrics_prefer_web_desc"));
        form.section(tr("settings_appearance"));
        form.slider("lyrics_font_size", tr("font_size"), null, 12, 32, 1, WHOLE);
        form.toggle("lyrics_bold", tr("lyrics_bold"), null);
        form.toggle("lyrics_italic", tr("lyrics_italic"), null);
        form.toggle("lyrics_karaoke_fill", tr("lyrics_karaoke"), tr("lyrics_karaoke_desc"));
        form.toggle("lyrics_dim_inactive", tr("lyrics_dim_inactive"), tr("lyrics_dim_inactive_desc"));
        if (Build.VERSION.SDK_INT >= 28) form.toggle("lyrics_blur", tr("lyrics_blur"), tr("android.lyrics_blur_desc"));
        form.toggle("lyrics_wave", tr("lyrics_wave"), tr("lyrics_wave_desc"));
        return page;
    }

    // Playback.

    private static SettingsPage playback(MainActivity app) {
        SettingsPage page = new SettingsPage(app, "android.playback");
        Form form = page.form;
        Settings settings = page.settings;
        form.action(tr("equalizer.title"), null, () -> app.open(new EqualizerPage(app)));
        form.action(tr("tools.tools_timer"), null, () -> app.open(ToolsPage.timer(app)));
        form.toggle("volume_normalization", tr("normalization.setting"), tr("android.normalization_desc"));
        form.toggle("queue_deduplication", tr("queue_deduplication"), tr("queue_deduplication_desc"));
        form.toggle(tr("phone.exact_title"), tr("phone.exact_desc"), settings.on("exact_usb"), on -> {
            settings.set("exact_usb", on);
            app.settingChanged("exact_usb");
            app.player.rethinkOutput();
        });
        form.action(tr("bit_perfect.about_title"), null, app.menus::exact);
        form.section(tr("cast.streaming"));
        form.toggle(tr("cast.cast_enabled"), tr("phone.cast_devices_desc"), settings.on("cast_enabled"), on -> {
            if (!on && app.player.isCasting()) app.player.comeHome();
            settings.set("cast_enabled", on);
            app.player.deviceChanged();
        });
        form.toggle("cast_device_volume", tr("cast.device_volume"), tr("phone.cast_volume_desc"));
        form.section(tr("crossfade.title"));
        form.note(tr("android.crossfade_about"));
        form.slider(tr("crossfade.length"), tr("crossfade.length_desc"), 0, 12, 0.5f,
                (float) settings.object("crossfade").optDouble("secs"),
                value -> value == 0 ? tr("crossfade.off")
                        : (value % 1 == 0 ? WHOLE.apply(value) : String.valueOf(value)) + " " + tr("crossfade.seconds_unit"),
                value -> {
                    settings.set("crossfade", "secs", value);
                    app.settingChanged("crossfade");
                });
        form.toggle(tr("crossfade.keep_albums"), tr("crossfade.keep_albums_desc"),
                settings.object("crossfade").optBoolean("keep_albums_gapless"), on -> {
                    settings.set("crossfade", "keep_albums_gapless", on);
                    app.settingChanged("crossfade");
                });
        return page;
    }

    // Library.

    private static SettingsPage library(MainActivity app) {
        SettingsPage page = new SettingsPage(app, "settings_library");
        page.fillLibrary();
        return page;
    }

    private void fillLibrary() {
        form.column.removeAllViews();
        form.section(tr("local_folders"));
        if (!Scanner.allowed(app)) form.action(tr("android.allow_access"), tr("android.access_why"), app::askForAccess);
        List<String> folders = Json.texts(settings.array("music_folders"));
        form.note(tr(folders.isEmpty() ? "android.all_folders" : "android.only_folders"));
        for (String folder : folders) {
            LinearLayout row = ui.row();
            row.addView(ui.prose(folder, 15, Theme.TEXT), ui.rest());
            row.addView(ui.icon(R.drawable.close, tr("remove"), Theme.MUTED, v -> {
                folders.remove(folder);
                setFolders(folders);
            }), ui.size(ui.px(44), ui.px(44)));
            form.custom(row);
        }
        form.buttons(ui.button(tr("add_folder"), false, v -> app.files().pickFolder(folder -> {
            if (!folders.contains(folder)) folders.add(folder);
            setFolders(folders);
        })), ui.button(tr("android.scan"), false, v -> app.scan(true)));
        if (Build.VERSION.SDK_INT >= 30) {
            files = form.toggle(tr("android.all_files"), tr("android.all_files_desc"), Scanner.fullAccess(), on -> {
                if (on == Scanner.fullAccess()) return;
                app.startActivity(new Intent(
                        android.provider.Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION,
                        Uri.fromParts("package", app.getPackageName(), null)));
            });
        }
        form.toggle("artist_info_from_internet", tr("artist_card.setting"), tr("artist_card.setting_desc"));
        form.section(tr("import.files_title"));
        form.toggle(tr("import.folder_show"), null, settings.on("folder_playlists"), on -> {
            settings.set("folder_playlists", on);
            app.scan(true);
        });
        form.action(tr("import.import_tooltip"), tr("import.files_description"), app::importPlaylists);
        form.action(tr("android.export_liked"), null, () -> app.exportPlaylist(0));
    }

    private void setFolders(List<String> folders) {
        settings.set("music_folders", new JSONArray(new ArrayList<>(folders)));
        // Should this scan not finish, the next one has to look again.
        settings.kept.edit().remove("scanned").apply();
        fillLibrary();
        app.scan(true);
    }

    private static SettingsPage sections(MainActivity app) {
        SettingsPage page = new SettingsPage(app, "settings_top_bar");
        page.form.toggle("genres_enabled", tr("tab_genres"), tr("genres_desc"));
        page.form.toggle("liked_enabled", tr("liked_tracks"), tr("liked_tracks_desc"));
        page.form.toggle("playlists_enabled", tr("tab_playlists"), tr("playlists_desc"));
        page.form.toggle("tools_enabled", tr("tools.tools"), tr("tools.tools_desc"));
        return page;
    }

    // The web remote.

    private TextView remote;

    private static SettingsPage remote(MainActivity app) {
        SettingsPage page = new SettingsPage(app, "remote_control");
        WebRemote remote = app.player.webRemote;
        page.form.toggle(tr("remote_control"), tr("remote_control_desc"), remote.isOn(), on -> {
            page.settings.set("remote_enabled", on);
            remote.update();
        });
        page.remote = page.form.note("");
        page.remote.setTextIsSelectable(true);
        TextView[] port = new TextView[1];
        port[0] = page.form.action(tr("remote_port"), page.settings.text("remote_port"), () -> Sheet.askText(app,
                tr("remote_port"), tr("remote_port_desc"), page.settings.text("remote_port"), tr("tag_save"), entered -> {
                    // Below that, Android gives no app a port.
                    if (!entered.matches("[0-9]{4,5}") || Integer.parseInt(entered) < 1024
                            || Integer.parseInt(entered) > 65535) return;
                    page.settings.set("remote_port", Integer.parseInt(entered));
                    port[0].setText(entered);
                    remote.update();
                }));
        page.form.note(tr("phone.remote_open"));
        page.showRemote();
        return page;
    }

    /** Whether it can be reached, and where. */
    private void showRemote() {
        if (remote == null) return;
        WebRemote server = app.player.webRemote;
        String text = String.join("\n", server.addresses());
        if (!server.isOn()) text = "";
        else if (!server.problem().isEmpty()) text = server.problem();
        else if (text.isEmpty()) text = tr("phone.remote_no_network");
        remote.setText(text);
        remote.setVisibility(text.isEmpty() ? android.view.View.GONE : android.view.View.VISIBLE);
    }

    @Override
    void changed(String what) {
        if (what.equals("remote")) showRemote();
        if (updater != null && (what.equals("update") || what.equals("jobs"))) updater.look();
    }

    // About.

    private static SettingsPage about(MainActivity app) {
        SettingsPage page = new SettingsPage(app, "menu_help");
        page.form.action(tr("version"), page.version(), null);
        page.form.action(tr("repository"), REPOSITORY, () -> browse(app, REPOSITORY));
        page.form.action(tr("feedback"), REPOSITORY + "/issues", () -> browse(app, REPOSITORY + "/issues"));
        page.updater = new Updater(app, page.form);
        page.form.section(tr("android.keyboard"));
        String[][] keys = {
            {"Space", tr("play") + " / " + tr("pause")}, {"←  →", tr("android.position") + " ± 5 s"},
            {"Ctrl + ←  →", tr("previous") + " / " + tr("next")}, {"Ctrl + ↑  ↓", tr("volume")},
            {"J  K", "↓  ↑"}, {"Enter", tr("play")}, {"Esc", tr("android.back")},
        };
        for (String[] key : keys) page.form.action(key[0], key[1], null);
        return page;
    }

    static void browse(MainActivity app, String address) {
        try {
            app.startActivity(new Intent(Intent.ACTION_VIEW, Uri.parse(address)));
        } catch (android.content.ActivityNotFoundException e) {
            app.say(address);
        }
    }

    private String version() {
        try {
            return app.getPackageManager().getPackageInfo(app.getPackageName(), 0).versionName;
        } catch (android.content.pm.PackageManager.NameNotFoundException impossible) {
            return "";
        }
    }

    /** Back from Android's own settings. */
    @Override
    void reload() {
        if (files != null) files.setChecked(Scanner.fullAccess());
    }

    @Override
    void settingChanged(String key) {
        if (key.equals("theme") && theme != null) theme.setText(ThemePage.name(settings.text("theme")));
    }
}
