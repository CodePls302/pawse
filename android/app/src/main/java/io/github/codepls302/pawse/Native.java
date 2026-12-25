package io.github.codepls302.pawse;

import android.content.Context;

import java.nio.ByteBuffer;

/**
 * The Rust side, {@code crates/pawse_android/src/jni.rs}, where every function is described.
 * Lists are handles that have to be {@link #close closed}. {@code at} is always the output's
 * playback head in frames.
 */
final class Native {
    static final int TRACKS = 0, ALBUMS = 1, ARTISTS = 2, PLAYLISTS = 3, ALBUM = 4, ARTIST = 5;
    static final int PLAYLIST = 6, LIKED = 7, SEARCH = 8, GENRES = 9, GENRE = 10;
    static final int OWN_PLAYLISTS = 11, COVERLESS = 12, EVERY_PLAYLIST = 13;

    static final int SELECT = 0, REMOVE = 1, MOVE = 2, CLEAR = 3;

    static final int REPEAT_ALL = 1, REPEAT_ONE = 2, STOP_AFTER_TRACK = 3;

    /** From {@link #start}, {@link #arrive} and {@link #render}, for what comes over the network. */
    static final int WAITING = -2, BROKEN = -3;

    /** For {@link #castOrder}. */
    static final int PLAY = 0, PAUSE = 1, FLUSH = 2, REST = 3;

    static final int SPECTRUM = 0, LIVE_WAVE = 1, RESTING_WAVE = 2;

    static {
        System.loadLibrary("pawse");
    }

    private Native() {}

    /** The one call the other way, from any thread: {@code events.rs}. */
    @SuppressWarnings("unused")
    static void event(String event) {
        Player.happened(Json.object(event));
    }

    // These work before the library is open, and on the main thread.
    static native String init(String directory, String locale, String oldSettings);
    static native String set(String key, String value);
    static native void saveSettings();
    static native String text(String name);
    static native String nTracks(int count);

    static native boolean open(String privateDirectory, String cacheDirectory);
    static native boolean connect(Context context, byte[] key);
    static native void network(int link);
    static native String call(String name, String arguments);
    static native void save(long positionMs);

    static native int scan(String roots, String files);
    static native int scanProgress();

    static native long list(int view, long argument, String text);
    static native String summary(int view, long argument, String text);
    static native long listOf(long[] tracks);
    static native long queueList();
    static native int count(long list);
    static native int[] headings(long list);
    static native String row(long list, int index);
    static native void close(long list);

    static native boolean play(long list, int index, boolean shuffle, int source, long id, String name);
    static native int enqueue(long list, int index, boolean next);
    static native boolean editQueue(int operation, int a, int b);
    static native void modes(boolean shuffle, int repeat);
    static native boolean skip(boolean forward, long positionMs);

    static native int start(long atMs);
    static native int arrive();
    static native void giveUp(long positionMs);
    static native int switchOutput();
    static native int render(ByteBuffer buffer);
    static native void finished();
    static native boolean advance(long at);
    static native long nextChange(long at);
    static native boolean stale();
    static native void unload(long positionMs);
    static native void heard(long track);
    static native void hearing(boolean on);

    // The device that is played on instead of the phone.
    static native int pack(ByteBuffer buffer, int offset, int bytes, int width, ByteBuffer out);
    static native int castWrite(ByteBuffer buffer, int offset, int bytes);
    static native long castHead();
    static native void castOrder(int order);
    static native boolean castLoad(long atMs, boolean playing);
    static native boolean castSeek(long ms);
    static native void castFade(float factor);
    static native boolean followOn();

    static native boolean now(long at, long[] state);
    static native String track(long id);
    static native String format(long at);
    static native String takeError();
    static native byte[] cover(long id, int size);
    static native String related(long track, boolean artist);

    static native boolean liked(long track);
    static native void like(long track, boolean on);

    static native void watchSpectrum(boolean on);
    static native boolean spectrum(long at, float seconds, float width);
    static native int draw(int picture, float width, float height, float density, float touch,
            float[] corners, int[] colors);
    static native String labels();
    static native void glyphs(float[] widths);
    // The cover as an object.
    static native String artShader(int which);
    static native byte[] artModel(int style);
    static native byte[] artCover(int[] pixels, int width);
    static native int artFrame(int style, float seconds, boolean playing, int size, float[] globals);
    static native void artTouch(int what, float x, float y, float seconds);

    static native void glow(float width, float height, int columns, int[] pixels);
}
