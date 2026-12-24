package io.github.codepls302.pawse;

import static io.github.codepls302.pawse.Words.tr;

import android.app.PendingIntent;
import android.content.ContentUris;
import android.database.Cursor;
import android.graphics.BitmapFactory;
import android.net.Uri;
import android.os.Build;
import android.provider.MediaStore;
import android.widget.EditText;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.TextView;

import org.json.JSONArray;
import org.json.JSONObject;

import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;

/**
 * Changes the tags of a track, or those that a whole album has in common. Android asks the
 * listener before an app may write to files it did not make.
 */
final class TagsPage extends Page {
    private final long id;
    private final boolean album;
    private final Form form;
    private EditText name, artists, albumName, albumArtists, number, disc, year, genres;
    private final List<EditText[]> own = new ArrayList<>();
    private LinearLayout ownList;
    private JSONArray ownBefore;
    private List<String> paths = List.of();
    private ImageView cover;
    private TextView coverNote;
    /** Null to keep it, empty to remove it, or a file. */
    private String newCover;
    private boolean ready, saving;

    TagsPage(MainActivity app, long id, boolean album) {
        super(app);
        this.id = id;
        this.album = album;
        title = tr(album ? "edit_album_tags" : "edit_tags");
        form = new Form(app);
        view = form.view;
        app.call(album ? "tags.album" : "tags.track", Json.of(album ? "album" : "track", id),
                answer -> fill((JSONObject) answer));
    }

    private void fill(JSONObject tags) {
        String locked = Json.text(tags, "locked");
        if (!locked.isEmpty()) {
            form.note(locked);
            return;
        }
        paths = album ? Json.texts(tags.optJSONArray("paths")) : List.of(tags.optString("path"));
        fillCover(tags.optLong("cover"));
        if (!album) {
            name = field("tag_title", Json.text(tags, "title"), false);
            artists = field("tag_artists", joined(tags, "artists"), false);
        }
        albumName = field("tag_album", Json.text(tags, "album"), false);
        albumArtists = field("tag_album_artists", joined(tags, "album_artists"), false);
        if (!album) {
            number = field("tag_track_number", number(tags, "track_number"), true);
            disc = field("tag_disc_number", number(tags, "disc_number"), true);
        }
        year = field("tag_year", number(tags, "year"), true);
        genres = field("tag_genres", joined(tags, "genres"), false);
        form.note(tr("android.tags_semicolon"));
        if (!album && tags.optBoolean("custom")) fillOwn(tags.optJSONArray("raw"));
        form.buttons(ui.button(tr("cancel"), false, v -> app.close(this)),
                ui.button(tr("tag_save"), true, v -> save()));
        ready = true;
    }

    private EditText field(String label, String value, boolean number) {
        return form.field(tr(label), value, "", number, 1);
    }

    private static String joined(JSONObject tags, String key) {
        return String.join("; ", Json.texts(tags.optJSONArray(key)));
    }

    private static String number(JSONObject tags, String key) {
        int value = tags.optInt(key);
        return value > 0 ? String.valueOf(value) : "";
    }

    private void fillCover(long id) {
        cover = new ImageView(app);
        cover.setScaleType(ImageView.ScaleType.CENTER_CROP);
        cover.setContentDescription(tr("tag_cover"));
        Ui.round(cover, ui.px(10));
        if (id != 0) Covers.load(id, 1, () -> newCover == null, cover::setImageBitmap);
        coverNote = ui.prose(album ? tr("tag_cover_album_hint") : "", 13, Theme.MUTED);
        LinearLayout side = ui.column(ui.button(tr("tag_cover_replace"), false, v -> app.pickCover(file -> {
            newCover = file;
            cover.setImageBitmap(BitmapFactory.decodeFile(file));
            coverNote.setText("");
        })));
        side.addView(ui.button(tr("tag_cover_remove"), false, v -> {
            newCover = "";
            cover.setImageBitmap(null);
            coverNote.setText(tr("tag_cover_will_remove"));
        }), ui.below(8));
        side.addView(coverNote, ui.below(6));
        LinearLayout row = ui.row();
        LinearLayout.LayoutParams square = ui.size(ui.px(120), ui.px(120));
        square.rightMargin = ui.px(16);
        row.addView(cover, square);
        row.addView(side, ui.rest());
        form.custom(row);
    }

    /** Every tag the file has, whatever it is called. */
    private void fillOwn(JSONArray tags) {
        ownBefore = tags == null ? new JSONArray() : tags;
        form.section(tr("tag_all_tags"));
        ownList = form.custom(ui.column());
        for (int i = 0; i < ownBefore.length(); i++) {
            JSONArray tag = ownBefore.optJSONArray(i);
            addOwn(tag.optString(0), tag.optString(1));
        }
        form.buttons(ui.button(tr("android.add_tag"), false, v -> addOwn("", "")));
    }

    private void addOwn(String key, String value) {
        EditText[] pair = {ui.field(tr("tag_custom_key"), key), ui.field(tr("tag_custom_value"), value)};
        for (EditText field : pair) field.setSingleLine();
        LinearLayout row = ui.row();
        row.addView(pair[0], new LinearLayout.LayoutParams(0, Ui.WRAP, 0.4f));
        LinearLayout.LayoutParams rest = new LinearLayout.LayoutParams(0, Ui.WRAP, 0.6f);
        rest.leftMargin = ui.px(6);
        row.addView(pair[1], rest);
        row.addView(ui.icon(R.drawable.close, tr("remove"), Theme.MUTED, v -> {
            own.remove(pair);
            ownList.removeView(row);
        }), ui.size(ui.px(44), ui.px(44)));
        own.add(pair);
        ownList.addView(row, ui.below(6));
    }

    private static List<String> split(EditText field) {
        List<String> out = new ArrayList<>();
        for (String part : field.getText().toString().split(";")) if (!part.isBlank()) out.add(part.trim());
        return out;
    }

    @Override
    void actions(LinearLayout bar) {
        bar.addView(ui.icon(R.drawable.check, tr("tag_save"), Theme.ACCENT, v -> save()));
    }

    private void save() {
        if (!ready || saving) return;
        JSONObject out = Json.of(
                "cover", newCover,
                "album_artists", split(albumArtists),
                "year", year.getText().toString(),
                "genres", split(genres));
        if (album) {
            Json.put(out, "album", id);
            Json.put(out, "title", albumName.getText().toString());
        } else {
            Json.put(out, "track", id);
            Json.put(out, "title", name.getText().toString());
            Json.put(out, "artists", split(artists));
            Json.put(out, "album", albumName.getText().toString());
            Json.put(out, "track_number", number.getText().toString());
            Json.put(out, "disc_number", disc.getText().toString());
            if (ownBefore != null) {
                JSONArray raw = new JSONArray();
                for (EditText[] pair : own) {
                    String key = pair[0].getText().toString().trim();
                    if (!key.isEmpty()) raw.put(new JSONArray(Arrays.asList(key, pair[1].getText().toString())));
                }
                Json.put(out, "raw_before", ownBefore);
                Json.put(out, "raw", raw);
            }
        }
        withAccess(() -> write(out));
    }

    private void write(JSONObject tags) {
        saving = true;
        app.callSlowly(album ? "tags.save_album" : "tags.save_track", tags, done -> {
            Covers.trim();
            app.say(tr("tags_saved"));
            app.close(this);
            app.libraryChanged();
            player.libraryChanged();
            app.scan(false);
        }, () -> saving = false);
    }

    /** Since Android 11 the listener is asked about these very files. */
    private void withAccess(Runnable then) {
        if (Build.VERSION.SDK_INT < 30 || Scanner.fullAccess()) {
            then.run();
            return;
        }
        player.load(this::uris, uris -> {
            if (uris.isEmpty()) {
                then.run();
                return;
            }
            PendingIntent question = MediaStore.createWriteRequest(app.getContentResolver(), uris);
            app.files().ask(question.getIntentSender(), then);
        });
    }

    @SuppressWarnings("deprecation") // The path is what the library knows a file by.
    private List<Uri> uris() {
        List<Uri> uris = new ArrayList<>();
        for (String path : paths) {
            try (Cursor cursor = app.getContentResolver().query(Scanner.AUDIO, new String[] {MediaStore.MediaColumns._ID},
                    MediaStore.MediaColumns.DATA + " = ?", new String[] {path}, null)) {
                if (cursor != null && cursor.moveToFirst()) {
                    uris.add(ContentUris.withAppendedId(Scanner.AUDIO, cursor.getLong(0)));
                }
            }
        }
        return uris;
    }
}
