package io.github.codepls302.pawse;

import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.os.Handler;
import android.os.Looper;
import android.util.LruCache;

import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.function.BooleanSupplier;
import java.util.function.Consumer;

/** Cover art, decoded off the main thread and cached by size in memory. */
final class Covers {
    private static final Handler MAIN = new Handler(Looper.getMainLooper());
    private static final ExecutorService LOADER = Executors.newFixedThreadPool(2);
    private static final LruCache<Long, Bitmap> CACHE =
            new LruCache<>((int) Math.min(Runtime.getRuntime().maxMemory() / 12, 24 << 20)) {
                @Override
                protected int sizeOf(Long key, Bitmap bitmap) {
                    return bitmap.getAllocationByteCount();
                }
            };

    private Covers() {}

    private static long key(long id, int size) {
        return id * 2 + size;
    }

    static Bitmap cached(long id, int size) {
        return CACHE.get(key(id, size));
    }

    static void trim() {
        CACHE.evictAll();
    }

    /** {@code size}: 0 for a row, 1 for a tile. Reads the library, so mind the thread. */
    static Bitmap load(long id, int size) {
        if (id == 0) return null;
        Bitmap bitmap = cached(id, size);
        if (bitmap == null) {
            bitmap = decode(Native.cover(id, size), 0, size == 0);
            if (bitmap != null) CACHE.put(key(id, size), bitmap);
        }
        return bitmap;
    }

    /** Calls back on the main thread, unless {@code wanted} says no by the time it is up. */
    static void load(long id, int size, BooleanSupplier wanted, Consumer<Bitmap> done) {
        LOADER.execute(() -> {
            if (!wanted.getAsBoolean()) return;
            Bitmap bitmap = load(id, size);
            if (bitmap != null) MAIN.post(() -> {
                if (wanted.getAsBoolean()) done.accept(bitmap);
            });
        });
    }

    /** The picture from the file itself, no larger than needed for {@code width}. */
    static void original(long track, int width, Consumer<Bitmap> done) {
        LOADER.execute(() -> {
            Bitmap bitmap = decode(Native.cover(track, 2), width, false);
            if (bitmap != null) MAIN.post(() -> done.accept(bitmap));
        });
    }

    private static Bitmap decode(byte[] bytes, int width, boolean small) {
        if (bytes == null) return null;
        BitmapFactory.Options options = new BitmapFactory.Options();
        // Half the memory, for the size at which nobody sees the difference.
        if (small) options.inPreferredConfig = Bitmap.Config.RGB_565;
        if (width > 0) {
            options.inJustDecodeBounds = true;
            BitmapFactory.decodeByteArray(bytes, 0, bytes.length, options);
            options.inJustDecodeBounds = false;
            options.inSampleSize = Math.max(1, Integer.highestOneBit(Math.max(1, options.outWidth / width)));
        }
        return BitmapFactory.decodeByteArray(bytes, 0, bytes.length, options);
    }
}
