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
    private ImageView follow, sources;
    private Row shown;
    private String source;
    private List<String> choices = List.of();

    LyricsPage(MainActivity app) {
        super(app);
        title = tr("lyrics");
        words = new LyricsView(app, this::showIcons);
        empty = ui.prose("", 15, Theme.MUTED);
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
        bar.addView(ui.icon(R.drawable.settings, tr("settings"), Theme.MUTED,
                v -> app.open(SettingsPage.lyrics(app))));
        showIcons();
    }

    private void showIcons() {
        if (follow == null) return;
        follow.setVisibility(words.following() ? View.GONE : View.VISIBLE);
        sources.setVisibility(choices.size() > 1 ? View.VISIBLE : View.GONE);
    }

    private void chooseSource() {
        Sheet sheet = new Sheet(app, tr("track.source"));
        for (String choice : choices) {
            String name = switch (choice) {
                case "lrc" -> tr("lyrics_source_lrc");
                case "embedded" -> tr("lyrics_source_tags");
                default -> choice;
            };
            sheet.pick(name, choice.equals(source), () -> {
                source = choice;
                load();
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
                load();
            }
        }
        words.playerChanged();
    }

    private void load() {
        Row row = shown;
        app.call("lyrics", Json.of("track", row.id, "source", source), answer -> {
            if (shown != row) return;
            JSONObject lyrics = (JSONObject) answer;
            choices = Json.texts(lyrics.optJSONArray("sources"));
            source = Json.text(lyrics, "source");
            words.show(lyrics);
            empty.setText(words.isEmpty() ? tr("lyrics_empty") + "\n\n" + tr("android.lyrics_hint") : "");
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
