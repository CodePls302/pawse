package io.github.codepls302.pawse;

import static io.github.codepls302.pawse.Words.tr;

import android.app.Activity;
import android.content.ActivityNotFoundException;
import android.content.ClipData;
import android.content.Intent;
import android.content.IntentSender;
import android.database.Cursor;
import android.net.Uri;
import android.os.Build;
import android.os.Environment;
import android.provider.DocumentsContract;
import android.provider.MediaStore;
import android.provider.OpenableColumns;

import org.json.JSONArray;
import org.json.JSONObject;

import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.function.BiConsumer;
import java.util.function.Consumer;

/**
 * Files that come from and go to elsewhere, through Android's own pickers: they need no
 * permission. The native side only reads paths, so what has none is copied to the cache.
 */
final class Files {
    private static final String[] PLAYLISTS = {"m3u", "m3u8", "pls"};
    private static final int MAX_TEXT = 1 << 20;

    private final MainActivity app;
    private final Map<Integer, Consumer<Intent>> waiting = new HashMap<>();
    private int last = 100;

    Files(MainActivity app) {
        this.app = app;
    }

    @SuppressWarnings("deprecation") // Its replacement is a library of its own.
    void start(Intent intent, Consumer<Intent> done) {
        waiting.put(++last, done);
        try {
            app.startActivityForResult(intent, last);
        } catch (ActivityNotFoundException e) {
            app.say(tr("android.no_picker"));
        }
    }

    /** One of Android's own questions; {@code then} runs if the answer is yes. */
    @SuppressWarnings("deprecation")
    void ask(IntentSender question, Runnable then) {
        waiting.put(++last, answer -> then.run());
        try {
            app.startIntentSenderForResult(question, last, null, 0, 0, 0);
        } catch (IntentSender.SendIntentException e) {
            waiting.remove(last);
            then.run();
        }
    }

    void result(int request, int result, Intent data) {
        Consumer<Intent> done = waiting.remove(request);
        if (done != null && result == Activity.RESULT_OK) done.accept(data == null ? new Intent() : data);
    }

    private static Intent open(String type) {
        return new Intent(Intent.ACTION_OPEN_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE).setType(type);
    }

    void pickImage(Consumer<String> use) {
        pick("image/*", "picked", use);
    }

    /** Hands over a copy, named {@code stem}. */
    void pick(String type, String stem, Consumer<String> use) {
        start(open(type), data -> app.player.load(() -> copy(data.getData(), stem), file -> {
            if (file == null) app.say(tr("playlist.cover_unreadable"));
            else use.accept(file);
        }));
    }

    /** The same with the name the file has, without its ending. */
    void pickNamed(String type, String stem, BiConsumer<String, String> use) {
        start(open(type), data -> app.player.load(() -> {
            String copy = copy(data.getData(), stem);
            return copy == null ? null : new String[] {copy, name(data.getData()).replaceFirst("\\.[^.]*$", "")};
        }, file -> {
            if (file == null) app.say(tr("tag_cover_unreadable"));
            else use.accept(file[0], file[1]);
        }));
    }

    /** A folder of the shared storage, as a path. */
    void pickFolder(Consumer<String> use) {
        start(new Intent(Intent.ACTION_OPEN_DOCUMENT_TREE), data -> {
            Uri tree = data.getData();
            String path = tree == null ? null : place(DocumentsContract.getTreeDocumentId(tree));
            if (path == null) app.say(tr("android.folder_elsewhere"));
            else use.accept(path);
        });
    }

    /** {@code primary:Music/Rock} is a folder of the storage called primary. */
    @SuppressWarnings("deprecation") // The one way to its path.
    private static String place(String document) {
        int colon = document.indexOf(':');
        if (colon < 0) return document.startsWith("/") ? document : null;
        String volume = document.substring(0, colon), rest = document.substring(colon + 1);
        if (volume.equals("raw")) return rest;
        String root = volume.equals("primary") ? Environment.getExternalStorageDirectory().getPath() : "/storage/" + volume;
        if (!new File(root).isDirectory()) return null;
        return rest.isEmpty() ? root : root + "/" + rest;
    }

    void readText(String type, Consumer<String[]> use) {
        start(open(type), data -> app.player.load(() -> {
            try {
                return new String[] {name(data.getData()), new String(bytes(data.getData()), StandardCharsets.UTF_8)};
            } catch (IOException e) {
                return null;
            }
        }, read -> {
            if (read == null) app.say(tr("tag_cover_unreadable"));
            else use.accept(read);
        }));
    }

    void writeText(String type, String name, String text) {
        write(type, name, text.getBytes(StandardCharsets.UTF_8));
    }

    /** What is in {@code file}, which is gone after that. */
    void write(String name, File file) {
        app.player.load(() -> {
            try {
                byte[] bytes = java.nio.file.Files.readAllBytes(file.toPath());
                file.delete();
                return bytes;
            } catch (IOException e) {
                return null;
            }
        }, bytes -> {
            if (bytes == null) app.say(tr("android.not_saved"));
            // By its real type Android calls a .mid file .rtx.
            else write("application/octet-stream", name, bytes);
        });
    }

    private void write(String type, String name, byte[] bytes) {
        Intent intent = new Intent(Intent.ACTION_CREATE_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE)
                .setType(type).putExtra(Intent.EXTRA_TITLE, name);
        start(intent, data -> app.player.load(() -> {
            try (OutputStream out = app.getContentResolver().openOutputStream(data.getData(), "wt")) {
                if (out == null) return false;
                out.write(bytes);
                return true;
            } catch (IOException | SecurityException e) {
                return false;
            }
        }, done -> app.say(tr(done ? "android.saved" : "android.not_saved"))));
    }

    void exportPlaylist(long id) {
        app.call("playlist.export", Json.of("playlist", id), answer -> {
            JSONObject list = (JSONObject) answer;
            String name = list.optString("name").replaceAll("[\\\\/:*?\"<>|]", "_");
            // Not the official type of these: with that Android appends an ending of its own.
            writeText("application/octet-stream", name + ".m3u8", list.optString("text"));
        });
    }

    void importPlaylists() {
        start(open("*/*").putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true), data -> importPlaylists(uris(data)));
    }

    private void importPlaylists(List<Uri> uris) {
        app.player.load(() -> {
            JSONArray files = new JSONArray(), places = new JSONArray();
            for (Uri uri : uris) {
                String copy = copy(uri, "playlist" + files.length());
                if (copy == null) continue;
                files.put(copy);
                // Its entries are relative to where it really lies.
                String place = path(uri);
                places.put(place == null ? copy : place);
            }
            return Json.of("files", files, "places", places);
        }, files -> app.call("playlist.import", files, note -> {
            app.say(note.toString());
            app.libraryChanged();
        }));
    }

    private static List<Uri> uris(Intent intent) {
        List<Uri> uris = new ArrayList<>();
        ClipData clip = intent.getClipData();
        for (int i = 0; clip != null && i < clip.getItemCount(); i++) {
            Uri uri = clip.getItemAt(i).getUri();
            if (uri != null) uris.add(uri);
        }
        if (uris.isEmpty() && intent.getData() != null) uris.add(intent.getData());
        return uris;
    }

    /** Another app asks to play or import something. */
    void opened(Intent intent) {
        String action = intent.getAction();
        if (!Intent.ACTION_VIEW.equals(action) && !Intent.ACTION_SEND.equals(action)
                && !Intent.ACTION_SEND_MULTIPLE.equals(action)) {
            return;
        }
        List<Uri> uris = uris(intent), playlists = new ArrayList<>(), tracks = new ArrayList<>();
        for (Uri uri : uris) {
            String name = name(uri).toLowerCase(Locale.ROOT);
            boolean playlist = false;
            for (String ending : PLAYLISTS) playlist |= name.endsWith("." + ending);
            (playlist ? playlists : tracks).add(uri);
        }
        if (!playlists.isEmpty()) importPlaylists(playlists);
        if (tracks.isEmpty()) return;
        app.player.loadSlowly(() -> {
            List<String> paths = new ArrayList<>();
            for (Uri uri : tracks) {
                String path = path(uri);
                if (path == null || !new File(path).canRead()) path = copy(uri, "guest" + paths.size());
                if (path != null) paths.add(path);
            }
            Object ids = Json.read(Native.call("welcome", Json.of("files", paths).toString()));
            if (!(ids instanceof JSONArray list) || list.length() == 0) return 0L;
            long[] all = new long[list.length()];
            for (int i = 0; i < all.length; i++) all[i] = list.optLong(i);
            return Native.listOf(all);
        }, list -> {
            if (list == 0) {
                app.say(tr("tag_cover_unreadable"));
                return;
            }
            app.player.play(list, 0, false, 0, 0, "");
            app.player.close(list);
        });
    }

    // Reading what a URI points to. Not on the main thread.

    private String name(Uri uri) {
        if ("content".equals(uri.getScheme())) {
            try (Cursor cursor = app.getContentResolver().query(uri, new String[] {OpenableColumns.DISPLAY_NAME},
                    null, null, null)) {
                if (cursor != null && cursor.moveToFirst() && cursor.getString(0) != null) return cursor.getString(0);
            } catch (RuntimeException e) {
                // Another app's provider: anything can go wrong in there.
            }
        }
        String last = uri.getLastPathSegment();
        return last == null ? "" : last.substring(last.lastIndexOf('/') + 1);
    }

    @SuppressWarnings("deprecation") // The path works for reading, which is all this is for.
    private String path(Uri uri) {
        if ("file".equals(uri.getScheme())) return uri.getPath();
        String authority = String.valueOf(uri.getAuthority());
        try {
            if (authority.equals("com.android.externalstorage.documents")) {
                return place(DocumentsContract.getDocumentId(uri));
            }
            if (Build.VERSION.SDK_INT >= 29 && authority.equals("com.android.providers.media.documents")) {
                uri = MediaStore.getMediaUri(app, uri);
                authority = uri == null ? "" : String.valueOf(uri.getAuthority());
            }
            if (!authority.equals(MediaStore.AUTHORITY)) return null;
            String[] column = {MediaStore.MediaColumns.DATA};
            try (Cursor cursor = app.getContentResolver().query(uri, column, null, null, null)) {
                return cursor != null && cursor.moveToFirst() ? cursor.getString(0) : null;
            }
        } catch (RuntimeException e) {
            return null;
        }
    }

    private byte[] bytes(Uri uri) throws IOException {
        try (InputStream in = app.getContentResolver().openInputStream(uri)) {
            if (in == null) throw new IOException();
            ByteArrayOutputStream out = new ByteArrayOutputStream();
            byte[] buffer = new byte[8192];
            for (int n; (n = in.read(buffer)) > 0 && out.size() < MAX_TEXT; ) out.write(buffer, 0, n);
            return out.toByteArray();
        } catch (SecurityException e) {
            throw new IOException(e);
        }
    }

    /** Named after {@code stem} with the ending it has, over the copy made before. */
    private String copy(Uri uri, String stem) {
        if (uri == null) return null;
        String name = name(uri);
        int dot = name.lastIndexOf('.');
        String ending = dot < 0 ? "" : name.substring(dot).replaceAll("[^.A-Za-z0-9]", "");
        // The name is shown for a track without tags, so that one keeps it.
        String own = stem.startsWith("guest") && dot > 0 ? name.replaceAll("[/\\\\]", "_") : stem + ending;
        File folder = new File(app.getCacheDir(), "opened/" + stem);
        folder.mkdirs();
        File file = new File(folder, own);
        try (InputStream in = app.getContentResolver().openInputStream(uri);
                OutputStream out = new FileOutputStream(file)) {
            if (in == null) return null;
            byte[] buffer = new byte[1 << 16];
            for (int n; (n = in.read(buffer)) > 0; ) out.write(buffer, 0, n);
            return file.getPath();
        } catch (IOException | RuntimeException e) {
            return null;
        }
    }
}
