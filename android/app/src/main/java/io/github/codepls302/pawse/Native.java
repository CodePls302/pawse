package io.github.codepls302.pawse;

import java.nio.ByteBuffer;

/**
 * The Rust side, {@code crates/pawse_android/src/jni.rs}, where every function is described.
 * Lists are handles that have to be {@link #close closed}. {@code at} is always the output's
 * playback head in frames.
 */
final class Native {
    static final int TRACKS = 0, ALBUMS = 1, ARTISTS = 2, PLAYLISTS = 3;
    static final int ALBUM = 4, ARTIST = 5, PLAYLIST = 6, LIKED = 7, SEARCH = 8;

    static final int SELECT = 0, REMOVE = 1, MOVE = 2, CLEAR = 3;

    static final int CREATE = 0, RENAME = 1, DELETE = 2, ADD_TRACK = 3, REMOVE_TRACK = 4;

    static {
        System.loadLibrary("pawse");
    }

    private Native() {}

    static native boolean open(String directory);
    static native void save(long positionMs);

    static native int scan(String roots, String files);
    static native int scanProgress();

    static native long list(int view, long argument, String query);
    static native long queueList();
    static native int count(long list);
    static native String row(long list, int index);
    static native void close(long list);

    static native boolean play(long list, int index, boolean shuffle);
    static native int enqueue(long list, int index, boolean next);
    static native boolean editQueue(int operation, int a, int b);
    static native void modes(boolean shuffle, int repeat);
    static native boolean skip(boolean forward, long positionMs);

    static native int start(long atMs);
    static native int switchOutput();
    static native int render(ByteBuffer buffer);
    static native boolean advance(long at);
    static native long nextChange(long at);
    static native boolean stale();
    static native void unload(long positionMs);

    static native boolean now(long at, long[] state);
    static native String track(long id);
    static native String format(long at);
    static native String takeError();
    static native byte[] cover(long id, int size);
    static native String related(long track, boolean artist);

    static native boolean liked(long track);
    static native void like(long track, boolean on);
    static native long editPlaylist(int operation, long playlist, long track, String name);

    static native void equalizer(float[] gains);
    static native void normalize(boolean on);
    static native void watchSpectrum(boolean on);
    static native boolean spectrum(long at, float seconds, float[] out);
}
