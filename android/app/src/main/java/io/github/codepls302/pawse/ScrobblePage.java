package io.github.codepls302.pawse;

import static io.github.codepls302.pawse.Words.tr;

import android.text.InputType;
import android.widget.EditText;
import android.widget.TextView;

import org.json.JSONArray;
import org.json.JSONObject;

import java.util.List;

/** Who is told about what was listened to, and what is changed on the way. */
final class ScrobblePage extends Page {
    private final Form form;
    private final Runnable fill;

    ScrobblePage(MainActivity app) {
        this(app, tr("scrobble_enabled"), true);
    }

    private ScrobblePage(MainActivity app, String title, boolean accounts) {
        super(app);
        this.title = accounts ? tr("server_scrobbling_link") : title;
        form = new Form(app);
        view = form.view;
        fill = accounts ? () -> app.call("scrobble.state", Json.of(), state -> accounts((JSONObject) state))
                : () -> app.call("scrobble.rules", Json.of(), rules -> rules((JSONObject) rules));
        fill.run();
    }

    @Override
    void changed(String what) {
        if (what.equals("scrobbling") || what.equals("servers") || what.equals("jobs")) fill.run();
    }

    /** Change something, then show how it is now. */
    private void set(String command, Object... arguments) {
        app.callSlowly("scrobble." + command, Json.of(arguments), done -> fill.run(), fill);
    }

    private void accounts(JSONObject state) {
        int at = view.getScrollY();
        form.column.removeAllViews();
        web("Last.fm", "lastfm", state.optJSONObject("lastfm"));
        web("Libre.fm", "librefm", state.optJSONObject("librefm"));
        listenBrainz(state.optJSONObject("listenbrainz"));

        form.section(tr("scrobble_servers"));
        List<JSONObject> servers = Json.objects(state.optJSONArray("servers"));
        form.note(tr(servers.isEmpty() ? "scrobble_no_servers" : "scrobble_servers_desc"));
        for (JSONObject server : servers) {
            String name = server.optString("name"), key = server.optString("key");
            for (String what : new String[] {"plays", "likes"}) {
                if (server.isNull(what)) continue;
                form.toggle(tr("scrobble_server_" + what), name, server.optBoolean(what),
                        on -> set("server", "server", key, "what", what, "on", on));
            }
        }

        JSONObject log = state.optJSONObject("log");
        form.section(tr("scrobble_csv"));
        form.toggle(tr("scrobble_enabled"), tr("scrobble_csv_desc"), log.optBoolean("enabled"),
                on -> set("enable", "service", "log", "on", on));
        if (log.optBoolean("exists")) {
            form.action(tr("android.export"), null, () -> app.call("scrobble.log", Json.of(), answer -> {
                JSONObject file = (JSONObject) answer;
                app.files().writeText("text/csv", file.optString("name"), file.optString("text"));
            }));
        }

        form.section(tr("scrobble_rules"));
        form.toggle(tr("scrobble_first_artist"), tr("scrobble_first_artist_desc"), state.optBoolean("first_artist_only"),
                on -> set("first_artist", "on", on));
        form.action(tr("scrobble_rules"), tr("scrobble_rules_desc"),
                () -> app.open(new ScrobblePage(app, tr("scrobble_rules"), false)));
        view.post(() -> view.scrollTo(0, at));
    }

    /** Last.fm and what speaks like it. */
    private void web(String name, String service, JSONObject state) {
        form.section(name);
        String user = Json.text(state, "user"), error = Json.text(state, "error");
        if (!state.optBoolean("available")) {
            form.note(tr("lastfm_unavailable"));
            return;
        }
        if (state.optBoolean("waiting")) {
            form.note(tr("lastfm_status_awaiting"));
            form.buttons(ui.button(tr("scrobble_auth_cancel"), false, v -> set("cancel", "service", service)));
            return;
        }
        if (user.isEmpty()) {
            form.note(error.isEmpty() ? tr("lastfm_status_disconnected") : error);
            form.buttons(ui.button(tr("lastfm_sign_in"), true, v -> app.call("scrobble.sign_in",
                    Json.of("service", service), url -> {
                        fill.run();
                        SettingsPage.browse(app, url.toString());
                    })));
            return;
        }
        if (state.isNull("refused")) form.note(tr("lastfm_status_connected") + ": " + user);
        else form.note(tr("scrobble_auth_expired")).setTextColor(Theme.color(Theme.DANGER));
        form.toggle(tr("scrobble_enabled"), null, state.optBoolean("enabled"),
                on -> set("enable", "service", service, "on", on));
        form.toggle(tr("scrobble_send_loves"), tr("scrobble_send_loves_desc"), state.optBoolean("loves"),
                on -> set("loves", "service", service, "on", on));
        importing(service, state);
        signOut(service);
    }

    private void importing(String service, JSONObject state) {
        boolean busy = state.optBoolean("importing");
        form.action(tr("scrobble_import_loves"), tr(busy ? "scrobble_importing" : "scrobble_import_loves_desc"),
                busy ? null : () -> set("import", "service", service));
    }

    private void signOut(String service) {
        form.buttons(ui.button(tr("lastfm_sign_out"), false, v -> set("sign_out", "service", service)));
    }

    private void listenBrainz(JSONObject state) {
        form.section("ListenBrainz");
        if (Json.text(state, "user").isEmpty()) {
            EditText server = form.field(tr("scrobble_server"), state.optString("server"), "", false, 1);
            server.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_URI);
            EditText token = form.field(tr("scrobble_token"), "", "", false, 1);
            token.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_PASSWORD);
            TextView connect = ui.button(tr("scrobble_connect"), true, null);
            connect.setOnClickListener(v -> {
                connect.setEnabled(false);
                app.callSlowly("scrobble.token", Json.of("token", token.getText().toString(),
                        "server", server.getText().toString()), done -> fill.run(), () -> connect.setEnabled(true));
            });
            form.buttons(connect);
            return;
        }
        if (state.isNull("refused")) form.note(tr("lastfm_status_connected") + ": " + state.optString("user"));
        else form.note(tr("scrobble_auth_expired")).setTextColor(Theme.color(Theme.DANGER));
        form.toggle(tr("scrobble_enabled"), null, state.optBoolean("enabled"),
                on -> set("enable", "service", "listenbrainz", "on", on));
        importing("listenbrainz", state);
        signOut("listenbrainz");
    }

    // Rules.

    private void rules(JSONObject state) {
        int at = view.getScrollY();
        form.column.removeAllViews();
        form.note(tr("scrobble_rules_desc"));
        List<JSONObject> presets = Json.objects(state.optJSONArray("presets"));
        TextView[] affects = new TextView[presets.size()];
        for (int i = 0; i < affects.length; i++) {
            JSONObject preset = presets.get(i);
            JSONArray example = preset.optJSONArray("example");
            form.toggle(preset.optString("name"),
                    preset.optString("about") + "\n" + example.optString(0) + " → " + example.optString(1),
                    preset.optBoolean("on"), on -> set("preset", "preset", preset.optString("id"), "on", on));
            affects[i] = form.note("");
        }
        app.callSlowly("scrobble.affected", Json.of(), answer -> {
            List<JSONObject> found = Json.objects((JSONArray) answer);
            for (int i = 0; i < affects.length && i < found.size(); i++) affects[i].setText(found.get(i).optString("summary"));
        }, null);

        form.section(tr("scrobble_custom_rules"));
        form.note(tr("scrobble_custom_rules_desc"));
        JSONArray fields = state.optJSONArray("fields");
        List<JSONObject> own = Json.objects(state.optJSONArray("rules"));
        if (own.isEmpty()) form.note(tr("rule_none"));
        for (int i = 0; i < own.size(); i++) {
            int index = i;
            JSONObject rule = own.get(i);
            String what = rule.optString("pattern") + " → " + rule.optString("replacement");
            form.action(what, label(fields, rule.optString("field")), () -> edit(fields, rule, index));
        }
        form.buttons(ui.button(tr("rule_add"), true, v -> edit(fields, Json.of("field", "title", "enabled", true), -1)));
        view.post(() -> view.scrollTo(0, at));
    }

    private static String label(JSONArray fields, String field) {
        for (int i = 0; i < fields.length(); i++) {
            if (fields.optJSONArray(i).optString(0).equals(field)) return fields.optJSONArray(i).optString(1);
        }
        return field;
    }

    private void edit(JSONArray fields, JSONObject before, int index) {
        JSONObject rule = Json.copy(before);
        Sheet sheet = new Sheet(app, tr(index < 0 ? "rule_add" : "rule_edit"));
        Form form = new Form(app);
        String[] values = new String[fields.length()], labels = new String[fields.length()];
        for (int i = 0; i < values.length; i++) {
            values[i] = fields.optJSONArray(i).optString(0);
            labels[i] = fields.optJSONArray(i).optString(1);
        }
        TextView effect = ui.prose("", 13, Theme.MUTED);
        int[] asked = {0};
        Runnable preview = () -> {
            int now = ++asked[0];
            if (rule.optString("pattern").isEmpty()) return;
            // Every key pressed asks; only the last answer counts.
            player.loadSlowly(() -> now != asked[0] ? null : Json.object(Native.call("scrobble.affected",
                    Json.of("rule", rule).toString())), found -> {
                        if (found == null || now != asked[0]) return;
                        StringBuilder text = new StringBuilder(Json.text(found, found.has("error") ? "error" : "summary"));
                        JSONArray examples = found.optJSONArray("examples");
                        for (int i = 0; examples != null && i < examples.length(); i++) {
                            JSONArray pair = examples.optJSONArray(i);
                            text.append('\n').append(pair.optString(0)).append(" → ").append(pair.optString(1));
                        }
                        effect.setText(text);
                    });
        };
        form.choice(tr("tag_custom_key"), null, values, labels, rule.optString("field"), value -> {
            Json.put(rule, "field", value);
            preview.run();
        });
        EditText find = form.field(tr("rule_find"), rule.optString("pattern"), "", false, 1);
        find.addTextChangedListener(new MainActivity.Typed(text -> {
            Json.put(rule, "pattern", text);
            preview.run();
        }));
        EditText replace = form.field(tr("rule_replace"), rule.optString("replacement"), "", false, 1);
        replace.addTextChangedListener(new MainActivity.Typed(text -> {
            Json.put(rule, "replacement", text);
            preview.run();
        }));
        for (String flag : new String[] {"regex", "ignore_case"}) {
            form.toggle(tr("rule_" + flag), flag.equals("regex") ? tr("rule_regex_hint") : null, rule.optBoolean(flag), on -> {
                Json.put(rule, flag, on);
                preview.run();
            });
        }
        form.toggle(tr("scrobble_enabled"), null, rule.optBoolean("enabled", true), on -> Json.put(rule, "enabled", on));
        form.custom(effect);
        form.view.removeView(form.column);
        sheet.column.addView(form.column);
        if (index >= 0) sheet.danger(R.drawable.trash, tr("remove"), () -> set("remove_rule", "at", index));
        sheet.buttons(tr("cancel"), tr("rule_save"), () -> {
            JSONObject out = Json.of("rule", rule);
            if (index >= 0) Json.put(out, "at", index);
            app.callSlowly("scrobble.rule", out, done -> fill.run(), null);
        });
        preview.run();
        sheet.show();
    }
}
