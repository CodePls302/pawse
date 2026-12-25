package io.github.codepls302.pawse;

import static io.github.codepls302.pawse.Words.tr;

import android.os.Environment;

import org.json.JSONArray;
import org.json.JSONObject;

import java.util.ArrayList;
import java.util.List;
import java.util.function.Consumer;

/** What can be done with a track, an album, a playlist; and how the lists are shown. */
final class Menus {
    private final MainActivity app;
    private final Player player;
    private final Settings settings;

    Menus(MainActivity app) {
        this.app = app;
        player = app.player;
        settings = player.settings;
    }

    // Playing.

    /** Asks first if that would throw away a queue made by hand. */
    void play(long list, int index, boolean shuffle, int source, long id, String name) {
        long[] state = new long[Player.STATE];
        boolean precious = player.now(state) && state[8] != 0;
        if (!precious) {
            player.play(list, index, shuffle, source, id, name);
            return;
        }
        new Sheet(app, tr("replace_queue_confirm_title"), tr("replace_queue_confirm_message"))
                .item(R.drawable.play, tr("replace_queue"), () -> player.play(list, index, shuffle, source, id, name))
                .item(R.drawable.queue, tr("add_to_queue"), () -> enqueue(list, index, false))
                .item(R.drawable.close, tr("cancel"), () -> { })
                .show();
    }

    private void enqueue(long list, int index, boolean next) {
        player.editQueue(() -> {
            int count = Native.enqueue(list, index, next);
            app.runOnUiThread(() -> app.say(tr("android.queued", Native.nTracks(count))));
            return false;
        });
    }

    private void withTracks(Row row, Consumer<Long> use) {
        player.load(() -> Native.list(row.inside(), row.id, row.key), list -> {
            use.accept(list);
            player.close(list);
        });
    }

    // Rows.

    void row(ListPage page, RowView view) {
        Row row = view.row;
        if (row == null || row.kind == Row.HEADER || page.kind == Native.COVERLESS) return;
        if (row.kind == Row.GROUP) {
            group(row);
            return;
        }
        Sheet sheet = new Sheet(app, row.title, row.detail);
        int index = view.index;
        if (page.kind == ListPage.QUEUE) {
            int at = Integer.parseInt(row.key);
            sheet.item(R.drawable.close, tr("remove_from_queue"),
                    () -> player.editQueue(() -> Native.editQueue(Native.REMOVE, at, 0)));
            if (at > 0) sheet.item(R.drawable.up, tr("android.move_up"), () -> page.move(at, at - 1));
            sheet.item(R.drawable.down, tr("android.move_down"), () -> page.move(at, at + 1));
        } else if (row.kind == Row.TRACK) {
            long list = page.handle();
            sheet.item(R.drawable.next, tr("android.play_next"), () -> enqueue(list, index, true));
            sheet.item(R.drawable.queue, tr("add_to_queue"), () -> enqueue(list, index, false));
            if (page.isOwnPlaylist()) {
                sheet.item(R.drawable.close, tr("remove_from_playlist"),
                        () -> app.edit("playlist.remove", Json.of("playlist", page.id, "track", row.id)));
            }
        } else {
            collection(sheet, row);
        }
        if (row.kind == Row.TRACK) track(sheet, row, row.is(Row.LIKE), page.kind);
        String kind = switch (row.kind) {
            case Row.ALBUM -> "album";
            case Row.ARTIST -> "artist";
            case Row.PLAYLIST -> "playlist";
            default -> "";
        };
        online(kind, row.id, server -> {
            if (row.kind == Row.PLAYLIST) playlist(sheet, row);
            if (row.kind == Row.ALBUM) album(sheet, row.id, server);
            keep(sheet, kind, row.id, server);
            sheet.show();
        });
    }

    private void collection(Sheet sheet, Row row) {
        String name = row.title;
        int source = row.kind == Row.PLAYLIST ? 1 : 0;
        sheet.item(R.drawable.play, tr("play"),
                () -> withTracks(row, list -> play(list, -1, false, source, row.id, name)));
        sheet.item(R.drawable.shuffle, tr("shuffle"),
                () -> withTracks(row, list -> play(list, -1, true, source, row.id, name)));
        sheet.item(R.drawable.next, tr("android.play_next"),
                () -> withTracks(row, list -> enqueue(list, -1, true)));
        sheet.item(R.drawable.queue, tr("add_to_queue"), () -> withTracks(row, list -> enqueue(list, -1, false)));
        if (row.kind != Row.PLAYLIST && settings.on("playlists_enabled")) {
            sheet.item(R.drawable.playlist_add, tr("add_to_playlist"), () -> player.load(() -> {
                long list = Native.list(row.inside(), row.id, row.key);
                List<Long> ids = tracks(list);
                Native.close(list);
                return ids;
            }, this::addToPlaylist));
        }
    }

    private static List<Long> tracks(long list) {
        List<Long> ids = new ArrayList<>();
        for (int i = 0; i < Native.count(list); i++) {
            Row row = Row.at(list, i);
            if (row.kind == Row.TRACK) ids.add(row.id);
        }
        return ids;
    }

    private void album(Sheet sheet, long album, JSONObject server) {
        if (server.optBoolean("remote")) {
            sheet.item(R.drawable.folder, tr("album_to_local"), () -> move(album));
            return;
        }
        sheet.item(R.drawable.edit, tr("edit_album_tags"), () -> app.open(new TagsPage(app, album, true)));
        sheet.item(R.drawable.image, tr("tools.covers_find"), () -> FindPage.cover(app, album, null));
    }

    // What lives on a server.

    /** How much of a list does, and is not on the phone yet. */
    private void online(String kind, long id, Consumer<JSONObject> use) {
        if (kind.isEmpty() || !player.online.hasServers()) use.accept(new JSONObject());
        else app.call("cache.state", Json.of("kind", kind, "id", id), state -> use.accept((JSONObject) state));
    }

    private void keep(Sheet sheet, String kind, long id, JSONObject server) {
        if (server.optBoolean("missing") && server.isNull("running")) {
            sheet.item(R.drawable.down, tr("cache_fill"), () -> fill(kind, id, false));
        }
    }

    private void fill(String kind, long id, boolean part) {
        app.callSlowly("cache.fill", Json.of("kind", kind, "id", id, "part", part), answer -> {
            String big = Json.text((JSONObject) answer, "too_big");
            if (big.isEmpty()) return;
            if (((JSONObject) answer).optInt("fits") == 0) app.say(big);
            else Sheet.ask(app, tr("cache_fill_too_big_title"), big, tr("cache_fill_part"), () -> fill(kind, id, true));
        }, null);
    }

    private void move(long album) {
        app.call("album.state", Json.of("album", album), answer -> {
            Sheet sheet = new Sheet(app, tr("album_to_local_pick_title"));
            List<String> folders = Json.texts(((JSONObject) answer).optJSONArray("folders"));
            if (folders.isEmpty()) {
                folders = List.of(Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_MUSIC).getPath());
            }
            Consumer<String> to = folder -> app.call("album.move", Json.of("album", album, "folder", folder), done -> { });
            for (String folder : folders) sheet.item(R.drawable.folder, folder, () -> to.accept(folder));
            sheet.item(R.drawable.plus, tr("import.choose_folder"), () -> app.files().pickFolder(to));
            sheet.show();
        });
    }

    /** The cover of an album that has none. */
    void missingCover(Row album) {
        Runnable choose = () -> app.pickCover(file -> app.call("covers",
                Json.of("album", album.id, "file", file), saved -> {
                    app.say(tr("tags_saved"));
                    app.libraryChanged();
                }));
        new Sheet(app, album.title, album.detail)
                .item(R.drawable.search, tr("tools.covers_find"), () -> FindPage.cover(app, album.id, null))
                .item(R.drawable.image, tr("playlist.choose_image"), choose)
                .show();
    }

    /** The menu of a whole page. */
    void page(ListPage page) {
        Sheet sheet = new Sheet(app, page.name());
        if (page.kind == Native.ALBUM) {
            sheet.item(R.drawable.next, tr("android.play_next"), () -> enqueue(page.handle(), -1, true));
            sheet.item(R.drawable.queue, tr("add_to_queue"), () -> enqueue(page.handle(), -1, false));
            if (settings.on("playlists_enabled")) {
                sheet.item(R.drawable.playlist_add, tr("add_to_playlist"),
                        () -> player.load(() -> tracks(page.handle()), this::addToPlaylist));
            }
            online("album", page.id, server -> {
                album(sheet, page.id, server);
                keep(sheet, "album", page.id, server);
                sheet.show();
            });
        } else {
            player.load(() -> Row.parse(rowOf(page.id)), row -> {
                if (row == null) return;
                collection(sheet, row);
                online("playlist", page.id, server -> {
                    playlist(sheet, row);
                    keep(sheet, "playlist", page.id, server);
                    sheet.show();
                });
            });
        }
    }

    private static String rowOf(long playlist) {
        long list = Native.list(Native.EVERY_PLAYLIST, 0, "");
        String found = null;
        for (int i = 0; i < Native.count(list) && found == null; i++) {
            Row row = Row.at(list, i);
            if (row.id == playlist) found = Native.row(list, i);
        }
        Native.close(list);
        return found;
    }

    /** The menu of the track that plays. Its row does not follow whether it is liked. */
    void playing(Row track, boolean liked) {
        Sheet sheet = new Sheet(app, track.title, track.detail);
        sheet.item(R.drawable.moon, tr("tools.tools_timer"), () -> app.open(ToolsPage.timer(app)));
        sheet.item(R.drawable.equalizer, tr("equalizer.title"), () -> app.open(new EqualizerPage(app)));
        boolean art = settings.on("cover_art_3d_enabled");
        sheet.item(R.drawable.cube, tr(art ? "phone.art_off" : "phone.art_title"), () -> change("cover_art_3d_enabled", !art));
        track(sheet, track, liked, ListPage.QUEUE);
        sheet.show();
    }

    /** Whether a USB DAC gets the music as it is, and what is in the way. */
    void exact() {
        player.exactState(now -> {
            Sheet sheet = new Sheet(app, now.optString("title"));
            sheet.add(app.ui.prose(now.optString("status"), 15, Theme.ON_POPOVER));
            JSONArray issues = now.optJSONArray("issues");
            for (int i = 0; issues != null && i < issues.length(); i++) {
                JSONArray issue = issues.optJSONArray(i);
                sheet.add(app.ui.prose("• " + issue.optString(0), 15, Theme.ON_POPOVER));
                sheet.add(app.ui.prose(issue.optString(1), 13, Theme.MUTED));
            }
            sheet.section(tr("bit_perfect.about_title"));
            List<String> texts = Json.texts(now.optJSONArray("about"));
            texts.add(now.optString("note"));
            for (String text : texts) {
                if (!text.isEmpty()) sheet.add(app.ui.prose(text, 13, Theme.MUTED));
            }
            sheet.show();
        });
    }

    /** What the 3D cover can be, and what to do with it. */
    void art(ArtView art) {
        Sheet sheet = new Sheet(app, tr("phone.art_title"), tr("phone.art_hint"));
        sheet.item(R.drawable.repeat, tr("phone.art_spin"), () -> art.touch(4));
        sheet.item(R.drawable.previous, tr("phone.art_reset"), () -> art.touch(3));
        sheet.item(R.drawable.image, tr("phone.art_off"), () -> change("cover_art_3d_enabled", false));
        sheet.item(R.drawable.chords, tr("phone.chords_detect"), () -> app.open(ChordsPage.of(app, null)));
        sheet.section(tr("phone.art_object"));
        String[] names = artNames();
        for (int i = 0; i < names.length; i++) pick(sheet, "cover_art_3d_style", ArtView.STYLES.get(i), names[i]);
        sheet.show();
    }

    /** In the order of {@link ArtView#STYLES}. */
    static String[] artNames() {
        return new String[] {tr("phone.art_cd"), tr("phone.art_vinyl"), tr("phone.art_floppy"), tr("phone.art_cube"),
            tr("phone.art_cassette")};
    }

    private void track(Sheet sheet, Row track, boolean liked, int where) {
        long id = track.id;
        if (id > 0) {
            if (settings.on("playlists_enabled")) {
                sheet.item(R.drawable.playlist_add, tr("add_to_playlist"), () -> addToPlaylist(List.of(id)));
            }
            if (settings.on("liked_enabled")) {
                sheet.item(liked ? R.drawable.heart_fill : R.drawable.heart,
                        tr(liked ? "remove_from_liked" : "add_to_liked"), () -> app.like(id, !liked));
            }
            if (where != Native.ALBUM) {
                sheet.item(R.drawable.albums, tr("track.go_to_album"), () -> openRelated(id, false));
            }
            sheet.item(R.drawable.artists, tr("track.go_to_artist"), () -> openRelated(id, true));
        }
        sheet.item(R.drawable.chords, tr("phone.chords_detect"), () -> app.open(ChordsPage.of(app, id)));
        sheet.item(R.drawable.info, tr("track.details"), () -> app.open(new DetailsPage(app, id)));
        if (id > 0 && !track.is(Row.CUE) && !track.is(Row.GONE) && !track.is(Row.REMOTE)) {
            sheet.item(R.drawable.edit, tr("edit_tags"), () -> app.open(new TagsPage(app, id, false)));
        }
    }

    void openRelated(long track, boolean artist) {
        player.load(() -> Row.parse(Native.related(track, artist)), row -> {
            if (row != null) app.open(new ListPage(app, row));
        });
    }

    // Playlists.

    private void playlist(Sheet sheet, Row row) {
        long id = row.id;
        boolean file = row.is(Row.FROM_FILE);
        boolean pinned = row.is(Row.PINNED);
        sheet.item(R.drawable.pin, tr(pinned ? "playlist.unpin" : "playlist.pin"),
                () -> app.edit("playlist.pin", Json.of("playlist", id, "on", !pinned)));
        sheet.item(R.drawable.folder, tr("playlist.move_to_group"), () -> chooseGroup(id));
        if (!file) {
            sheet.item(R.drawable.edit, tr("rename"), () -> Sheet.askText(app, tr("rename"), tr("playlist_name"),
                    row.title, tr("playlist.save"),
                    name -> app.edit("playlist.rename", Json.of("playlist", id, "name", name))));
        }
        sheet.item(R.drawable.image, tr("playlist.cover_label"), () -> chooseCover(id));
        sheet.item(R.drawable.spectrum, tr("playlist.theme_and_spectrum"), () -> app.open(new LookPage(app, row)));
        sheet.item(R.drawable.merge, tr("playlist.merge_with"), () -> chooseMerge(row));
        sheet.item(R.drawable.share, tr("android.export"), () -> app.exportPlaylist(id));
        if (!file && player.online.hasServers()) {
            sheet.item(R.drawable.repeat, tr("playlist.refresh"),
                    () -> app.call("sync.refresh", Json.of("playlist", id), done -> { }));
        }
        if (!file) {
            sheet.danger(R.drawable.trash, tr("delete"), () -> Sheet.ask(app, tr("playlist.delete_playlist_title"),
                    tr("playlist.delete_playlist_message_t", row.title), tr("delete"), () -> {
                        app.leavePlaylist(id);
                        app.edit("playlist.delete", Json.of("playlist", id));
                    }));
        }
    }

    private void chooseCover(long id) {
        new Sheet(app, tr("playlist.cover_label"))
                .item(R.drawable.image, tr("playlist.choose_image"), () -> app.pickCover(
                        file -> app.edit("playlist.cover", Json.of("playlist", id, "file", file))))
                .item(R.drawable.albums, tr("playlist.use_auto_cover"),
                        () -> app.edit("playlist.cover", Json.of("playlist", id)))
                .show();
    }

    private void chooseGroup(long playlist) {
        app.call("group.list", Json.of("playlist", playlist), groups -> {
            Sheet sheet = new Sheet(app, tr("playlist.move_to_group"));
            JSONArray list = (JSONArray) groups;
            boolean grouped = false;
            for (int i = 0; i < list.length(); i++) {
                JSONArray group = list.optJSONArray(i);
                grouped |= group.optBoolean(2);
                sheet.pick(group.optString(1), group.optBoolean(2), () -> app.edit("playlist.group",
                        Json.of("playlist", playlist, "group", group.optLong(0))));
            }
            if (grouped) {
                sheet.item(R.drawable.close, tr("playlist.remove_from_group"),
                        () -> app.edit("playlist.group", Json.of("playlist", playlist)));
            }
            sheet.item(R.drawable.plus, tr("playlist.new_group"), () -> newGroup(group -> app.edit("playlist.group",
                    Json.of("playlist", playlist, "group", group))));
            sheet.show();
        });
    }

    private void newGroup(Consumer<Object> then) {
        Sheet.askText(app, tr("playlist.new_group_title"), tr("playlist.group_name_placeholder"), "", tr("create"),
                name -> app.call("group.create", Json.of("name", name), then));
    }

    private void group(Row row) {
        new Sheet(app, row.title)
                .item(R.drawable.edit, tr("playlist.rename_group"), () -> Sheet.askText(app,
                        tr("playlist.rename_group_title"), tr("playlist.group_name_placeholder"), row.title,
                        tr("playlist.save"), name -> app.edit("group.rename", Json.of("group", row.id, "name", name))))
                .danger(R.drawable.trash, tr("playlist.delete_group"), () -> Sheet.ask(app,
                        tr("playlist.delete_group_title"), tr("playlist.delete_group_message"), tr("delete"),
                        () -> app.edit("group.delete", Json.of("group", row.id))))
                .show();
    }

    void fold(Row group) {
        JSONArray folded = settings.array("collapsed_playlist_groups"), next = new JSONArray();
        for (int i = 0; i < folded.length(); i++) {
            if (folded.optLong(i) != group.id) next.put(folded.optLong(i));
        }
        if (!group.is(Row.FOLDED)) next.put(group.id);
        settings.set("collapsed_playlist_groups", next);
        app.settingChanged("collapsed_playlist_groups");
    }

    void addPlaylist() {
        new Sheet(app, tr("tab_playlists"))
                .item(R.drawable.plus, tr("new_playlist"), () -> newPlaylist(List.of()))
                .item(R.drawable.folder, tr("playlist.new_group_tooltip"),
                        () -> newGroup(group -> app.libraryChanged()))
                .item(R.drawable.file, tr("import.import_tooltip"), app::importPlaylists)
                .item(R.drawable.sparkles, tr("import.ai_tooltip"), () -> app.open(ToolsPage.prompt(app)))
                .show();
    }

    private void newPlaylist(List<Long> tracks) {
        Sheet.askText(app, tr("name_new_playlist"), tr("playlist_name"), "", tr("create"),
                name -> app.edit("playlist.create", Json.of("name", name, "tracks", tracks)));
    }

    void saveQueue() {
        Sheet.askText(app, tr("save_queue_to_playlist"), tr("playlist_name"), "", tr("create"),
                name -> app.edit("playlist.from_queue", Json.of("name", name)));
    }

    private void ownPlaylists(Consumer<List<Row>> use) {
        player.load(() -> {
            long list = Native.list(Native.OWN_PLAYLISTS, 0, "");
            List<Row> rows = new ArrayList<>();
            for (int i = 0; i < Native.count(list); i++) rows.add(Row.at(list, i));
            Native.close(list);
            return rows;
        }, use);
    }

    private void addToPlaylist(List<Long> tracks) {
        ownPlaylists(rows -> {
            Sheet sheet = new Sheet(app, tr("add_to_playlist"));
            sheet.item(R.drawable.plus, tr("create_new_playlist"), () -> newPlaylist(tracks));
            for (Row row : rows) {
                sheet.item(R.drawable.playlists, row.title, () -> {
                    app.edit("playlist.add", Json.of("playlist", row.id, "tracks", tracks));
                    app.say(tr("android.added_to", row.title));
                });
            }
            sheet.show();
        });
    }

    private void chooseMerge(Row first) {
        player.load(() -> {
            long list = Native.list(Native.EVERY_PLAYLIST, 0, "");
            List<Row> rows = new ArrayList<>();
            for (int i = 0; i < Native.count(list); i++) {
                Row row = Row.at(list, i);
                if (row.id != first.id) rows.add(row);
            }
            Native.close(list);
            return rows;
        }, rows -> {
            if (rows.isEmpty()) {
                app.say(tr("playlist.merge_need_two_playlists"));
                return;
            }
            Sheet sheet = new Sheet(app, tr("playlist.merge_with"), first.title);
            for (Row row : rows) {
                sheet.item(R.drawable.playlists, row.title, () -> app.open(new MergePage(app, first, row)));
            }
            sheet.show();
        });
    }

    // How a list is shown.

    private Sheet pick(Sheet sheet, String key, String value, String label) {
        return sheet.pick(label, settings.text(key).equals(value), () -> change(key, value));
    }

    private Sheet flip(Sheet sheet, String key, String label) {
        return sheet.pick(label, settings.on(key), () -> change(key, !settings.on(key)));
    }

    private void change(String key, Object value) {
        settings.set(key, value);
        app.settingChanged(key);
    }

    private void direction(Sheet sheet, String key, String up, String down) {
        sheet.section(tr("android.order"));
        sheet.pick(up, !settings.on(key), () -> change(key, false));
        sheet.pick(down, settings.on(key), () -> change(key, true));
    }

    private void layout(Sheet sheet, String key) {
        pick(sheet, key, "grid", tr("view.grid"));
        pick(sheet, key, "list", tr("view.list"));
    }

    void viewOptions(int kind) {
        Sheet sheet = new Sheet(app, tr("view.view_options"));
        if (kind == Native.LIKED && player.online.hasServers()) {
            online("liked", 0, server -> {
                keep(sheet, "liked", 0, server);
                viewOptions(sheet, kind);
            });
        } else {
            viewOptions(sheet, kind);
        }
    }

    private void viewOptions(Sheet sheet, int kind) {
        switch (kind) {
            case Native.ALBUMS -> {
                layout(sheet, "albums_layout");
                sheet.section(tr("view.sort_by"));
                pick(sheet, "albums_sort", "artist", tr("view.artist"));
                pick(sheet, "albums_sort", "title", tr("view.title"));
                pick(sheet, "albums_sort", "year", tr("view.year"));
                boolean year = settings.text("albums_sort").equals("year");
                direction(sheet, "albums_sort_desc", tr(year ? "view.oldest_first" : "view.a_to_z"),
                        tr(year ? "view.newest_first" : "view.z_to_a"));
                sheet.section(tr("view.show"));
                flip(sheet, "albums_grouped", tr(year ? "view.group_by_decade" : "view.group_by_letter"));
                flip(sheet, "albums_show_artist", tr("view.artist"));
                flip(sheet, "albums_show_year", tr("view.year"));
                if (settings.text("albums_layout").equals("list")) {
                    flip(sheet, "albums_show_genre", tr("view.genre"));
                }
            }
            case Native.ARTISTS -> {
                layout(sheet, "artists_layout");
                sheet.section(tr("view.sort_by"));
                boolean count = settings.text("artists_sort").equals("tracks");
                pick(sheet, "artists_sort", "name", tr("view.name"));
                pick(sheet, "artists_sort", "tracks", tr("view.track_count"));
                direction(sheet, "artists_sort_desc", tr(count ? "view.fewest_first" : "view.a_to_z"),
                        tr(count ? "view.most_first" : "view.z_to_a"));
                sheet.section(tr("view.tag"));
                pick(sheet, "artists_grouping", "album_artist", tr("tag_album_artists"));
                pick(sheet, "artists_grouping", "track_artist", tr("tag_artists"));
                if (!count) {
                    sheet.section(tr("view.show"));
                    flip(sheet, "artists_grouped", tr("view.group_by_letter"));
                }
            }
            case Native.TRACKS -> {
                sheet.section(tr("view.sort_by"));
                String key = "all_tracks_sort", now = settings.text(key);
                String[][] sorts = {
                    {"title", "view.title"}, {"artist", "view.artist"}, {"album", "view.album"}, {"year", "view.year"},
                    {"duration", "track.duration"}, {"date_added", "playlist.sort_date_added"},
                    {"track_number", "tag_track_number"},
                };
                for (String[] sort : sorts) {
                    sheet.pick(tr(sort[1]), now.equals(sort[0]), () -> {
                        // As on the desktop, the newest come first, everything else goes up.
                        if (!now.equals(sort[0])) settings.set("all_tracks_sort_desc", sort[0].equals("date_added"));
                        change(key, sort[0]);
                    });
                }
                direction(sheet, "all_tracks_sort_desc", tr("playlist.sort_ascending"), tr("playlist.sort_descending"));
                columns(sheet, false);
            }
            case Native.GENRE -> {
                sheet.section(tr("view.sort_by"));
                pick(sheet, "genres_sort", "artist", tr("view.artist"));
                pick(sheet, "genres_sort", "year", tr("view.year"));
                direction(sheet, "genres_sort_desc", tr("playlist.sort_ascending"), tr("playlist.sort_descending"));
                columns(sheet, false);
            }
            default -> columns(sheet, true);
        }
        sheet.show();
    }

    private void columns(Sheet sheet, boolean unavailable) {
        sheet.section(tr("view.show"));
        flip(sheet, "playlists_show_artist", tr("view.artist"));
        flip(sheet, "playlists_show_album", tr("view.album"));
        flip(sheet, "playlists_show_year", tr("view.year"));
        flip(sheet, "show_track_duration", tr("track_duration"));
        if (unavailable) flip(sheet, "playlists_show_unavailable", tr("view.show_unavailable"));
    }

    // The spectrum, while music plays.

    static final String[] STYLES = {
        "cover", "silhouette", "zones", "analyzer", "monstercat", "sound_cloud", "gutter", "braindance",
        "wavetrain_3d", "wavetrain_ribbon_3d", "wavetrain_mesh_3d",
    };
    static final String[] COLORS = {
        "theme", "white", "cyan", "pink", "purple", "red", "orange", "lime", "rainbow",
    };

    static String[] styleNames() {
        return new String[] {
            tr("spectrum.style_cover"), tr("spectrum.style_silhouette"), tr("spectrum.style_zones"),
            tr("spectrum.style_analyzer"), "Monstercat", "SoundCloud", "Gutter", "Braindance",
            "3D Wavetrain", "3D Ribbon", "3D Mesh",
        };
    }

    void spectrum() {
        boolean on = settings.on("spectrum_visible");
        Sheet sheet = new Sheet(app, tr("spectrum.title"));
        sheet.item(R.drawable.spectrum, tr(on ? "spectrum.hide" : "spectrum.show"), () -> change("spectrum_visible", !on));
        sheet.item(R.drawable.settings, tr("settings"), () -> app.open(SettingsPage.spectrum(app)));
        sheet.section(tr("spectrum.style"));
        String[] names = styleNames();
        for (int i = 0; i < STYLES.length; i++) pick(sheet, "spectrum_style", STYLES[i], names[i]);
        sheet.show();
    }
}
