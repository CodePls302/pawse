package io.github.codepls302.pawse;

import static io.github.codepls302.pawse.Words.tr;

import android.view.Gravity;
import android.view.View;
import android.widget.FrameLayout;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.TextView;

import org.json.JSONObject;

import java.util.List;

/** The lyrics of what is playing. */
final class LyricsPage extends Page {
    private final LyricsView words;
    private final TextView empty;
    private ImageView follow, sources, more;
    private Row shown;
    private String source;
    private List<String> choices = List.of();
    private boolean canSearch, canSave;

    LyricsPage(MainActivity app) {
        super(app);
        title = tr("lyrics");
        words = new LyricsView(app, this::showIcons);
        empty = ui.prose("", 15, Theme.TEXT);
        empty.setGravity(Gravity.CENTER);
        FrameLayout frame = new FrameLayout(app);
        frame.addView(words);
        frame.addView(empty);
        view = frame;
        playerChanged();
    }

    @Override
    void actions(LinearLayout bar) {
        follow = ui.icon(R.drawable.locate, tr("lyrics_follow"), Theme.ACCENT, v -> words.follow(true));
        sources = ui.icon(R.drawable.swap, tr("track.source"), Theme.MUTED, v -> chooseSource());
        bar.addView(follow);
        bar.addView(sources);
        bar.addView(more = ui.icon(R.drawable.more, tr("android.more"), Theme.MUTED, v -> more()));
        bar.addView(ui.icon(R.drawable.settings, tr("settings"), Theme.MUTED,
                v -> app.open(SettingsPage.lyrics(app))));
        showIcons();
    }

    private void showIcons() {
        if (follow == null) return;
        follow.setVisibility(words.following() ? View.GONE : View.VISIBLE);
        sources.setVisibility(choices.size() > 1 ? View.VISIBLE : View.GONE);
        more.setVisibility(canSearch || canSave ? View.VISIBLE : View.GONE);
    }

    private void more() {
        Sheet sheet = new Sheet(app, tr("lyrics"));
        if (canSearch) {
            sheet.item(R.drawable.search, tr("lyrics_search_web"), () -> {
                source = "web";
                load(false, false);
            });
        }
        if (canSave) {
            sheet.item(R.drawable.file, tr("lyrics_save"), () -> app.call("lyrics.save", Json.of("track", shown.id), answer -> {
                JSONObject left = (JSONObject) answer;
                if (left.has("text")) {
                    app.files().writeText("application/octet-stream", left.optString("name"), left.optString("text"));
                } else {
                    app.say(tr("android.saved"));
                }
                load(false, false);
            }));
        }
        sheet.show();
    }

    @Override
    void changed(String what) {
        // Asked again, it would never end when nobody has them.
        if (what.equals("lyrics") || what.equals("lyrics_failed")) load(false, false);
    }

    private void chooseSource() {
        Sheet sheet = new Sheet(app, tr("track.source"));
        for (String choice : choices) {
            String name = switch (choice) {
                case "lrc" -> tr("lyrics_source_lrc");
                case "embedded" -> tr("lyrics_source_tags");
                case "server" -> tr("lyrics_source_server");
                case "web" -> tr("lyrics_source_web");
                default -> choice;
            };
            sheet.pick(name, choice.equals(source), () -> {
                source = choice;
                load(false, false);
            });
        }
        sheet.show();
    }

    @Override
    void playerChanged() {
        Row row = player.current();
        if (row == null) {
            app.close(this);
            return;
        }
        if (row != shown) {
            boolean same = shown != null && shown.id == row.id;
            shown = row;
            if (!same) {
                source = null;
                title = row.title;
                if (app.isTop(this)) app.showBar();
                load(true, true);
            }
        }
        words.playerChanged();
    }

    /** {@code fresh} asks the server again, {@code auto} the internet if the settings say so. */
    private void load(boolean fresh, boolean auto) {
        Row row = shown;
        if (row == null) return;
        app.call("lyrics", Json.of("track", row.id, "source", source, "fresh", fresh, "auto", auto), answer -> {
            if (shown != row) return;
            JSONObject lyrics = (JSONObject) answer;
            choices = Json.texts(lyrics.optJSONArray("sources"));
            canSearch = lyrics.optBoolean("can_search");
            canSave = lyrics.optBoolean("can_save");
            boolean searching = lyrics.optBoolean("searching");
            if (!searching || !choices.isEmpty()) source = Json.text(lyrics, "source");
            words.show(lyrics);
            empty.setText(!words.isEmpty() ? "" : searching ? tr("lyrics_searching_web")
                    : tr(lyrics.optBoolean("not_found") ? "lyrics_not_found" : "lyrics_empty") + "\n\n"
                            + tr("android.lyrics_hint"));
            showIcons();
        });
    }

    @Override
    void settingChanged(String key) {
        words.arrange();
    }

    @Override
    void styled() {
        words.invalidate();
    }
}
