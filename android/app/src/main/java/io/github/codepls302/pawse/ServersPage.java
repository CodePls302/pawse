package io.github.codepls302.pawse;

import static io.github.codepls302.pawse.Words.tr;

import android.text.InputType;
import android.view.View;
import android.view.inputmethod.EditorInfo;
import android.widget.EditText;
import android.widget.LinearLayout;
import android.widget.TextView;

import org.json.JSONArray;
import org.json.JSONObject;

import java.util.ArrayList;
import java.util.List;

/** Where music comes from besides this phone, and a page to add each kind of it. */
final class ServersPage extends Page {
    private static final int SECRET = InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_PASSWORD;
    private static final int ADDRESS = InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_URI;
    private static final int PLAIN = InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS;

    private final Form form;
    private final Runnable refresh;
    private TextView status;
    /** The sign-in or search that this page began. */
    private String job;

    /** The servers there are. */
    ServersPage(MainActivity app) {
        super(app);
        title = tr("import.servers_title");
        form = new Form(app);
        view = form.view;
        LinearLayout list = ui.column();
        form.column.addView(list);
        refresh = () -> app.call("servers.list", Json.of(), answer -> fill(list, (JSONObject) answer));
        refresh.run();
        form.section(tr("server_connect"));
        form.action("Jellyfin", null, () -> app.open(login(app, "jellyfin")));
        form.action("Subsonic", tr("subsonic_servers_desc"), () -> app.open(login(app, "subsonic")));
        form.action("DLNA", tr("dlna_servers_desc"), () -> app.open(dlna(app)));
        form.action("Spotify", null, () -> app.open(spotify(app)));
        form.action("YouTube Music", null, () -> app.open(youtube(app)));
        form.action(tr("torrents"), tr("torrents_enable_desc"), () -> app.open(torrents(app)));
        form.section(tr("network_cache"));
        form.action(tr("network_cache"), tr("network_cache_desc"), () -> app.open(cache(app)));
        form.action(tr("playlist.settings_title"), null, () -> app.open(tracking(app)));
    }

    private ServersPage(MainActivity app, String title) {
        super(app);
        this.title = title;
        form = new Form(app);
        view = form.view;
        refresh = null;
    }

    @Override
    void shown() {
        if (refresh != null) refresh.run();
    }

    @Override
    void changed(String what) {
        if (refresh != null && what.equals("servers")) refresh.run();
        if (job != null && what.equals("jobs")) follow();
    }

    @Override
    void closed() {
        // Nobody waits for an answer from the browser any more.
        if ("spotify".equals(job)) app.call("job.stop", Json.of("job", job), done -> { });
    }

    // The list.

    private void fill(LinearLayout list, JSONObject answer) {
        list.removeAllViews();
        List<JSONObject> servers = Json.objects(answer.optJSONArray("servers"));
        player.online.setServers(!servers.isEmpty());
        for (JSONObject server : servers) {
            boolean failed = server.optString("state").equals("failed");
            LinearLayout text = ui.column(ui.text(server.optString("name"), 16, Theme.TEXT, false));
            StringBuilder about = new StringBuilder(server.optString("title"));
            about.append(" · ").append(server.optString("count"));
            for (String more : new String[] {"status", "peers", "note"}) {
                String line = Json.text(server, more);
                if (!line.isEmpty()) about.append(more.equals("note") ? "\n" : " · ").append(line);
            }
            text.addView(ui.prose(about, 13, failed ? Theme.DANGER : Theme.MUTED));
            if (server.optBoolean("open_text")) text.addView(ui.prose(tr("android.not_encrypted"), 13, Theme.MUTED));
            LinearLayout row = ui.row();
            row.addView(text, ui.rest());
            row.addView(ui.icon(R.drawable.more, tr("android.more"), Theme.MUTED, v -> menu(server)),
                    ui.size(ui.px(44), ui.px(44)));
            row.setPadding(ui.px(20), ui.px(8), ui.px(8), ui.px(8));
            row.setMinimumHeight(ui.px(60));
            Ui.pressable(row, v -> menu(server));
            list.addView(row);
        }
    }

    private void menu(JSONObject server) {
        JSONObject which = Json.of("server", server.optString("key"));
        Sheet sheet = new Sheet(app, server.optString("name"),
                server.optBoolean("open_text") ? tr("android.not_encrypted_desc") : server.optString("title"));
        if (server.optBoolean("syncs")) {
            sheet.item(R.drawable.repeat, tr("server_sync"), () -> app.call("servers.sync", which, done -> refresh.run()));
        }
        if (server.optBoolean("playlists")) {
            sheet.item(R.drawable.playlists, tr("import.import_tooltip"), () -> {
                JSONObject all = Json.copy(which);
                Json.put(all, "all", true);
                new Sheet(app, tr("import.title"), tr("import.scope_all_hint"))
                        .item(R.drawable.playlists, tr("import.scope_mine"),
                                () -> app.call("sync.import", which, done -> refresh.run()))
                        .item(R.drawable.playlists, tr("import.scope_all"),
                                () -> app.call("sync.import", all, done -> refresh.run()))
                        .show();
            });
        }
        if (server.optBoolean("stars")) {
            sheet.item(R.drawable.heart, tr("scrobble_import_loves"),
                    () -> app.call("sync.stars", which, done -> refresh.run()));
        }
        if (server.optBoolean("plays") || server.optBoolean("likes")) {
            sheet.item(R.drawable.share, tr("server_scrobbling_link"), () -> app.open(new ScrobblePage(app)));
        }
        sheet.danger(R.drawable.trash, tr("remove"), () -> Sheet.ask(app, tr("remove_server_confirm_title"),
                server.optString("name"), tr("remove"),
                () -> app.callSlowly("servers.remove", which, done -> refresh.run(), null)));
        sheet.show();
    }

    // Adding one.

    /** One tap is enough: the button rests until there is an answer. */
    private void send(View button, String command, JSONObject arguments) {
        button.setEnabled(false);
        button.setAlpha(0.5f);
        status.setText(tr("android.buffering"));
        Runnable again = () -> {
            button.setEnabled(true);
            button.setAlpha(1);
            status.setText("");
        };
        app.callSlowly(command, arguments, done -> {
            again.run();
            added();
        }, again);
    }

    private void added() {
        player.online.setServers(true);
        app.close(this);
    }

    private static String text(EditText field) {
        return field.getText().toString();
    }

    private static ServersPage login(MainActivity app, String kind) {
        ServersPage page = new ServersPage(app, kind.equals("jellyfin") ? "Jellyfin" : "Subsonic");
        Form form = page.form;
        EditText address = form.field(tr("server_url"), "", "https://", false, 1);
        address.setInputType(ADDRESS);
        EditText name = form.field(tr("server_username"), "", "", false, 1);
        name.setInputType(PLAIN);
        name.setAutofillHints(View.AUTOFILL_HINT_USERNAME);
        EditText password = form.field(tr("server_password"), "", "", false, 1);
        password.setInputType(SECRET);
        password.setAutofillHints(View.AUTOFILL_HINT_PASSWORD);
        password.setImeOptions(EditorInfo.IME_ACTION_DONE);
        TextView open = form.note("");
        open.setVisibility(View.GONE);
        address.addTextChangedListener(new MainActivity.Typed(typed -> {
            // Without a scheme it is http, as on the desktop.
            boolean plain = !typed.isBlank() && !typed.trim().toLowerCase(java.util.Locale.ROOT).startsWith("https:");
            open.setText(tr("android.not_encrypted_desc"));
            open.setVisibility(plain ? View.VISIBLE : View.GONE);
        }));
        TextView connect = page.ui.button(tr("server_connect"), true, null);
        connect.setOnClickListener(v -> page.send(connect, "servers.add_" + kind, Json.of(
                "url", text(address), "username", text(name), "password", text(password))));
        form.buttons(connect);
        page.status = form.note("");
        return page;
    }

    private static ServersPage dlna(MainActivity app) {
        ServersPage page = new ServersPage(app, "DLNA");
        Form form = page.form;
        form.note(tr("dlna_servers_desc") + "\n" + tr("android.not_encrypted_desc"));
        LinearLayout found = page.ui.column();
        TextView search = page.ui.button(tr("dlna_discover"), true, null);
        search.setOnClickListener(v -> {
            search.setEnabled(false);
            page.status.setText(tr("android.buffering"));
            app.callSlowly("servers.discover", Json.of(), answer -> {
                search.setEnabled(true);
                JSONArray devices = (JSONArray) answer;
                page.status.setText(devices.length() == 0 ? tr("dlna_nothing_found") : "");
                found.removeAllViews();
                Form list = new Form(app);
                for (JSONObject device : Json.objects(devices)) {
                    String about = Json.text(device, "model") + "\n" + device.optString("address");
                    list.action(device.optString("name"), about.trim(), device.optBoolean("known") ? null
                            : () -> page.send(search, "servers.add_dlna", Json.of("address", device.optString("address"))));
                }
                list.view.removeView(list.column);
                found.addView(list.column);
            }, () -> search.setEnabled(true));
        });
        form.buttons(search);
        page.status = form.note("");
        form.column.addView(found);
        EditText address = form.field(tr("dlna_address"), "", "http://", false, 1);
        address.setInputType(ADDRESS);
        TextView add = page.ui.button(tr("dlna_add"), false, null);
        add.setOnClickListener(v -> page.send(add, "servers.add_dlna", Json.of("address", text(address))));
        form.buttons(add);
        return page;
    }

    /** What the job that this page began has come to. */
    private void follow() {
        String name = job;
        app.call("job.state", Json.of("job", name), answer -> {
            JSONObject state = (JSONObject) answer;
            if (job == null || state.optBoolean("running")) return;
            job = null;
            String error = Json.text(state, "error");
            status.setText(error);
            if (error.isEmpty()) added();
        });
    }

    private static ServersPage spotify(MainActivity app) {
        ServersPage page = new ServersPage(app, "Spotify");
        Form form = page.form;
        form.note(tr("streaming.spotify_desc"));
        form.note(tr("streaming.playback_note"));
        app.call("spotify.about", Json.of(), answer -> {
            JSONObject about = (JSONObject) answer;
            form.action(tr("streaming.spotify_dashboard"), null, () -> SettingsPage.browse(app, about.optString("dashboard")));
            String redirect = about.optString("redirect");
            form.action(tr("streaming.spotify_redirect"), redirect, () -> DetailsPage.copy(app, redirect));
            EditText id = form.field(tr("streaming.spotify_client_id"), "", "", false, 1);
            id.setInputType(PLAIN);
            form.buttons(page.ui.button(tr("streaming.spotify_connect"), true, v ->
                    app.call("spotify.begin", Json.of("client_id", text(id)), url -> {
                        page.job = "spotify";
                        page.status.setText(tr("streaming.spotify_waiting"));
                        SettingsPage.browse(app, url.toString());
                    })));
            page.status = form.note("");
        });
        return page;
    }

    private static ServersPage youtube(MainActivity app) {
        ServersPage page = new ServersPage(app, "YouTube Music");
        Form form = page.form;
        form.note(tr("streaming.youtube_desc_phone"));
        form.note(tr("streaming.playback_note"));
        EditText cookie = form.field("Cookie", "", "", false, 1);
        cookie.setInputType(SECRET);
        TextView connect = page.ui.button(tr("streaming.youtube_connect"), true, null);
        connect.setOnClickListener(v -> {
            page.status.setText(tr("streaming.youtube_preparing"));
            app.callSlowly("youtube.accounts", Json.of("cookie", text(cookie)), answer -> {
                page.status.setText("");
                List<String> accounts = Json.texts((JSONArray) answer);
                Sheet sheet = new Sheet(app, tr("streaming.youtube_choose_account"),
                        accounts.size() == 1 ? tr("streaming.youtube_single_account") : null);
                for (int i = 0; i < accounts.size(); i++) {
                    int at = i;
                    sheet.item(R.drawable.artists, accounts.get(i),
                            () -> page.send(connect, "youtube.choose", Json.of("at", at)));
                }
                sheet.show();
            }, () -> page.status.setText(""));
        });
        form.buttons(connect);
        page.status = form.note("");
        return page;
    }

    private static ServersPage torrents(MainActivity app) {
        ServersPage page = new ServersPage(app, tr("torrents"));
        page.fillTorrents();
        return page;
    }

    private void fillTorrents() {
        Settings settings = player.settings;
        form.column.removeAllViews();
        boolean on = settings.on("torrents_enabled");
        form.toggle(tr("torrents_enable"), tr("torrents_enable_desc"), on, wanted -> {
            if (!wanted) {
                enableTorrents(false);
                return;
            }
            // The switch only stays on after a yes.
            Sheet.ask(app, tr("torrents_enable_confirm_title"), tr("torrents_enable_confirm_message"),
                    tr("torrents_enable_confirm"), () -> enableTorrents(true));
            fillTorrents();
        });
        if (!on) return;
        form.note(tr("torrents_desc"));
        form.choice("torrent_upload", tr("torrent_upload"), tr("torrent_upload_desc"),
                new String[] {"while_active", "limited", "off"}, new String[] {
                    tr("torrent_upload_while_active"), tr("torrent_upload_limited"), tr("torrent_upload_off"),
                });
        form.toggle("torrents_metered", tr("android.torrents_metered"), null);
        EditText magnet = form.field(tr("torrent_magnet"), "", "magnet:?", false, 1);
        magnet.setInputType(ADDRESS);
        form.buttons(ui.button(tr("torrent_choose_file"), false, v -> app.files().pick("*/*", "torrent",
                        file -> addTorrent(Json.of("file", file)))),
                ui.button(tr("torrent_add"), true, v -> addTorrent(Json.of("magnet", text(magnet)))));
        status = form.note("");
    }

    private void enableTorrents(boolean on) {
        player.settings.set("torrents_enabled", on);
        fillTorrents();
    }

    private void addTorrent(JSONObject what) {
        app.call("torrent.add", what, done -> {
            job = "torrent";
            status.setText(tr("source_syncing"));
        });
    }

    // Settings about servers.

    private static ServersPage cache(MainActivity app) {
        ServersPage page = new ServersPage(app, tr("network_cache"));
        Form form = page.form;
        form.note(tr("network_cache_desc"));
        app.callSlowly("cache.info", Json.of(), answer -> {
            JSONObject info = (JSONObject) answer;
            TextView used = form.action(tr("cache_used"), info.optString("used"), null);
            JSONArray choices = info.optJSONArray("choices");
            String[] values = new String[choices.length()], labels = new String[choices.length()];
            for (int i = 0; i < values.length; i++) {
                values[i] = choices.optJSONArray(i).optString(0);
                labels[i] = choices.optJSONArray(i).optString(1);
            }
            Settings settings = app.player.settings;
            form.choice(tr("cache_limit"), tr("cache_limit_desc"), values, labels, settings.text("network_cache_gb"),
                    value -> settings.set("network_cache_gb", Integer.parseInt(value)));
            form.buttons(page.ui.button(tr("cache_clear"), false, v -> app.callSlowly("cache.clear", Json.of(),
                    left -> used.setText(left.toString()), null)));
        }, null);
        return page;
    }

    /** Which servers' playlists are followed, and how often. */
    private static ServersPage tracking(MainActivity app) {
        ServersPage page = new ServersPage(app, tr("playlist.settings_title"));
        Form form = page.form;
        Settings settings = app.player.settings;
        JSONObject now = settings.object("playlist_sync");
        form.toggle(tr("playlist.auto_track_label"), tr("playlist.auto_track_desc"), now.optBoolean("enabled"),
                on -> settings.set("playlist_sync", "enabled", on));
        form.choice(tr("playlist.interval_label"), tr("playlist.interval_desc"),
                new String[] {"15", "30", "60", "360"}, new String[] {
                    tr("playlist.interval_15m"), tr("playlist.interval_30m"), tr("playlist.interval_1h"),
                    tr("playlist.interval_6h"),
                }, now.optString("interval_minutes"),
                value -> settings.set("playlist_sync", "interval_minutes", Integer.parseInt(value)));
        form.choice(tr("playlist.scope_label"), tr("playlist.scope_desc"), new String[] {"mine", "all"},
                new String[] {tr("playlist.scope_mine"), tr("playlist.scope_all")}, now.optString("scope"),
                value -> settings.set("playlist_sync", "scope", value));
        form.section(tr("playlist.sources_label"));
        TextView hint = form.note(tr("playlist.sources_desc"));
        LinearLayout sources = page.ui.column();
        form.column.addView(sources);
        app.call("servers.list", Json.of(), answer -> {
            Form list = new Form(app);
            List<String> chosen = new ArrayList<>(Json.texts(now.optJSONArray("sources")));
            for (JSONObject server : Json.objects(((JSONObject) answer).optJSONArray("servers"))) {
                if (!server.optBoolean("playlists")) continue;
                String key = server.optString("key");
                list.toggle(server.optString("name"), server.optString("title"), chosen.contains(key), on -> {
                    chosen.remove(key);
                    if (on) chosen.add(key);
                    settings.set("playlist_sync", "sources", new JSONArray(chosen));
                });
            }
            if (list.column.getChildCount() == 0) hint.setText(tr("playlist.no_sources_hint"));
            list.view.removeView(list.column);
            sources.addView(list.column);
        });
        form.action(tr("playlist.sync_now"), tr("playlist.sync_now_desc"),
                () -> app.call("sync.now", Json.of(), done -> { }));
        return page;
    }
}
