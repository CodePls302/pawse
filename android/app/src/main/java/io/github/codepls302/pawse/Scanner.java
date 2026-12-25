package io.github.codepls302.pawse;

import android.Manifest;
import android.annotation.SuppressLint;
import android.content.Context;
import android.content.SharedPreferences;
import android.content.pm.PackageManager;
import android.database.Cursor;
import android.net.Uri;
import android.os.Build;
import android.os.Environment;
import android.provider.MediaStore;

import java.io.File;
import java.util.LinkedHashSet;
import java.util.Set;

/**
 * Finds the music. Android keeps an index of every file already, so nothing is walked: this
 * reads that index and hands the paths to Pawse's own indexer for the tags.
 */
final class Scanner {
    static final Uri AUDIO = MediaStore.Audio.Media.EXTERNAL_CONTENT_URI;

    /** Files Android does not consider media, which the app sees with full access only. */
    private static final String[] UNRECOGNISED = {
        "ape", "dsf", "dff", "wv", "cue", "mka", "caf", "mp1", "mp2",
    };

    private static final String[] PLAYLISTS = {"m3u", "m3u8", "pls"};

    private Scanner() {}

    static String permission() {
        return Build.VERSION.SDK_INT >= 33
                ? Manifest.permission.READ_MEDIA_AUDIO
                : Manifest.permission.READ_EXTERNAL_STORAGE;
    }

    /** Writing tags takes a permission of its own before Android 11, which asks per file. */
    static String[] permissions() {
        return Build.VERSION.SDK_INT >= 30
                ? new String[] {permission()}
                : new String[] {permission(), Manifest.permission.WRITE_EXTERNAL_STORAGE};
    }

    static boolean allowed(Context context) {
        return fullAccess() || context.checkSelfPermission(permission()) == PackageManager.PERMISSION_GRANTED;
    }

    static boolean fullAccess() {
        return Build.VERSION.SDK_INT >= 30 && Environment.isExternalStorageManager();
    }

    /** Returns whether the library changed. Blocks; reports through {@link Native#scanProgress}. */
    static boolean scan(Context context, SharedPreferences kept, boolean playlists, boolean force) {
        String roots = String.join("\u001e", roots(context));
        String state = null;
        if (Build.VERSION.SDK_INT >= 30) {
            // The index counts its changes, so an unchanged library costs one call.
            // The number changes when this class looks for more than it did.
            state = "2 " + MediaStore.getVersion(context) + ' '
                    + MediaStore.getGeneration(context, MediaStore.VOLUME_EXTERNAL_PRIMARY)
                    + ' ' + fullAccess() + ' ' + playlists + ' ' + roots;
            if (!force && state.equals(kept.getString("scanned", null))) return false;
        }
        StringBuilder files = new StringBuilder();
        collect(context, AUDIO, MediaStore.Audio.Media.IS_MUSIC + " != 0", files);
        if (fullAccess() || Build.VERSION.SDK_INT < 30) {
            StringBuilder names = new StringBuilder(MediaStore.Files.FileColumns.MEDIA_TYPE + " != "
                    + MediaStore.Files.FileColumns.MEDIA_TYPE_AUDIO + " AND (0");
            for (String extension : UNRECOGNISED) names.append(ending(extension));
            collect(context, MediaStore.Files.getContentUri("external"), names.append(')').toString(), files);
        }
        if (playlists) {
            StringBuilder names = new StringBuilder("(0");
            for (String extension : PLAYLISTS) names.append(ending(extension));
            collect(context, MediaStore.Files.getContentUri("external"), names.append(')').toString(), files);
        }
        int result = Native.scan(roots, files.toString());
        if (result >= 0 && state != null) kept.edit().putString("scanned", state).apply();
        return result > 0;
    }

    private static String ending(String extension) {
        return " OR " + MediaStore.Files.FileColumns.DATA + " LIKE '%." + extension + "'";
    }

    // The path is what the decoder opens. It works under scoped storage for media the app
    // may read; the column is deprecated for writing.
    @SuppressLint("InlinedApi")
    @SuppressWarnings("deprecation")
    private static void collect(Context context, Uri table, String where, StringBuilder out) {
        String[] columns = {
            MediaStore.MediaColumns.DATA, MediaStore.MediaColumns.DATE_MODIFIED, MediaStore.MediaColumns.SIZE,
        };
        try (Cursor cursor = context.getContentResolver().query(table, columns, where, null, null)) {
            while (cursor != null && cursor.moveToNext()) {
                String path = cursor.getString(0);
                if (path == null) continue;
                out.append(path).append('\u001f').append(cursor.getLong(1))
                        .append('\u001f').append(cursor.getLong(2)).append('\u001e');
            }
        }
    }

    /** The volumes mounted now, e.g. {@code /storage/emulated/0} and a memory card. */
    private static Set<String> roots(Context context) {
        Set<String> roots = new LinkedHashSet<>();
        for (File directory : context.getExternalFilesDirs(null)) {
            String path = directory == null ? "" : directory.getPath();
            int end = path.indexOf("/Android/");
            if (end > 0) roots.add(path.substring(0, end));
        }
        return roots;
    }
}
