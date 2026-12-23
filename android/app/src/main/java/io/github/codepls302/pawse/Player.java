package io.github.codepls302.pawse;

import android.annotation.SuppressLint;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.media.AudioAttributes;
import android.media.AudioFocusRequest;
import android.media.AudioFormat;
import android.media.AudioManager;
import android.media.AudioTrack;
import android.os.Handler;
import android.os.HandlerThread;
import android.os.Looper;
import android.os.PowerManager;
import android.os.Process;

import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.util.ArrayList;
import java.util.List;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.function.Consumer;
import java.util.function.Supplier;

/**
 * Drives the native player and owns the audio output.
 *
 * <p>One thread, asleep unless there is something to do. While playing it fills the output's
 * buffer and sleeps until that is half empty: twice a second or so with the app on screen,
 * where changes should be heard soon, and about once a second in the background. Paused, it
 * does not wake up at all. Everything that touches the output or the decoder is posted to it,
 * so nothing here needs a lock.
 */
final class Player {
    private static final int FRAME = 2 * Float.BYTES;
    private static final int CHUNK_FRAMES = 8192;
    private static final int BUFFER_MS = 2000;
    private static final int BUFFER_MS_ON_SCREEN = 500;
    private static final int MAX_BUFFER_BYTES = 3 << 20;
    private static final int RELEASE_AFTER_MS = 30_000;

    private static final int NOT_ENDING = 0, SWITCHING = 1, FINISHING = 2;

    @SuppressLint("StaticFieldLeak") // It holds the application context.
    private static Player instance;

    static synchronized Player get(Context context) {
        if (instance == null) instance = new Player(context.getApplicationContext());
        return instance;
    }

    final Context context;
    final Settings settings;
    private final Handler main = new Handler(Looper.getMainLooper());
    private final Handler worker;
    private final AudioManager audio;
    private final PowerManager.WakeLock wakeLock;
    private final List<Runnable> watchers = new ArrayList<>();

    // Touched by the worker only, except where volatile.
    private final ByteBuffer chunk =
            ByteBuffer.allocateDirect(CHUNK_FRAMES * FRAME).order(ByteOrder.nativeOrder());
    private volatile AudioTrack output;
    private int rate;
    private long written;
    private int ending = NOT_ENDING;
    private long endsAt;
    private volatile long wraps;
    private int lastHead;
    private volatile boolean playing;
    private volatile boolean onScreen;
    private volatile long pendingMs = -1;
    private volatile String error;
    private volatile Row current;
    private long currentSlot = -1;

    /** Reads the library for the views, so that neither they nor playback wait for it. */
    private final ExecutorService reader = Executors.newSingleThreadExecutor();
    private final CountDownLatch opened = new CountDownLatch(1);

    // Main thread only.
    private boolean resumeOnFocus;
    private boolean listening;
    private final AudioFocusRequest focus;
    private final BroadcastReceiver unplugged = new BroadcastReceiver() {
        @Override
        public void onReceive(Context context, Intent intent) {
            pause();
        }
    };

    private final Runnable fill = this::fill;
    private final Runnable release = this::release;

    private Player(Context context) {
        this.context = context;
        settings = new Settings(context);
        audio = context.getSystemService(AudioManager.class);
        wakeLock = context.getSystemService(PowerManager.class)
                .newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "pawse:playback");
        wakeLock.setReferenceCounted(false);
        chunk.limit(0);
        focus = new AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN)
                .setAudioAttributes(attributes())
                .setOnAudioFocusChangeListener(this::onFocus, main)
                .build();
        HandlerThread thread = new HandlerThread("playback", Process.THREAD_PRIORITY_AUDIO);
        thread.start();
        worker = new Handler(thread.getLooper());
        // First in line, so nothing can reach the native side before it is open.
        worker.post(() -> {
            Native.open(context.getFilesDir().getPath());
            settings.applySound();
            opened.countDown();
            changed();
        });
        reader.execute(this::awaitOpen);
    }

    private static AudioAttributes attributes() {
        return new AudioAttributes.Builder()
                .setUsage(AudioAttributes.USAGE_MEDIA)
                .setContentType(AudioAttributes.CONTENT_TYPE_MUSIC)
                .build();
    }

    // What the views and the media session ask. Main thread.

    boolean isPlaying() {
        return playing;
    }

    /** The audible track, its length in milliseconds in {@code trail}; null without one. */
    Row current() {
        return current;
    }

    /** Fills {@code state} as {@link Native#now} describes. False with an empty queue. */
    boolean now(long[] state) {
        if (opened.getCount() != 0) return false;
        boolean any = Native.now(head(), state);
        long pending = pendingMs;
        if (pending >= 0) state[1] = pending;
        return any;
    }

    String format() {
        return Native.format(head());
    }

    String takeError() {
        String last = error;
        error = null;
        return last;
    }

    /** {@code watcher} runs on the main thread whenever the track, state or queue changes. */
    void watch(Runnable watcher) {
        watchers.add(watcher);
    }

    void unwatch(Runnable watcher) {
        watchers.remove(watcher);
    }

    private void changed() {
        long[] state = new long[8];
        if (!Native.now(head(), state)) {
            current = null;
        } else if (current == null || currentSlot != state[7] || current.id != state[0]) {
            current = Row.parse(Native.track(state[0]));
        }
        currentSlot = state[7];
        main.post(() -> {
            for (Runnable watcher : new ArrayList<>(watchers)) watcher.run();
        });
    }

    /** Do {@code work} off the main thread, then hand its result to {@code done} on it. */
    <T> void load(Supplier<T> work, Consumer<T> done) {
        reader.execute(() -> {
            T result = work.get();
            main.post(() -> done.accept(result));
        });
    }

    void awaitOpen() {
        try {
            opened.await();
        } catch (InterruptedException impossible) {
            Thread.currentThread().interrupt();
        }
    }

    // Commands. Main thread.

    /** Replace the queue with a list and play it, from a row or, with -1, from anywhere. */
    void play(long list, int index, boolean shuffle) {
        // A plain tap on a track keeps shuffle the way it is set.
        worker.post(() -> {
            if (Native.play(list, index, shuffle || (index >= 0 && shuffled()))) {
                restart(0);
                main.post(this::play);
            }
        });
    }

    private static boolean shuffled() {
        long[] state = new long[8];
        Native.now(0, state);
        return state[4] != 0;
    }

    void play() {
        resumeOnFocus = false;
        if (current == null) return;
        if (audio.requestAudioFocus(focus) != AudioManager.AUDIOFOCUS_REQUEST_GRANTED) return;
        try {
            PlaybackService.start(context);
        } catch (IllegalStateException backgrounded) {
            return; // Android does not let the app start playing now.
        }
        if (!listening) {
            context.registerReceiver(unplugged, new IntentFilter(AudioManager.ACTION_AUDIO_BECOMING_NOISY));
            listening = true;
        }
        worker.post(() -> {
            worker.removeCallbacks(release);
            if (output == null && !restart(resumePosition())) return;
            wakeLock.acquire(10 * 60_000L);
            playing = true;
            fill();
            if (output != null) output.play();
            changed();
        });
    }

    void pause() {
        resumeOnFocus = false;
        audio.abandonAudioFocusRequest(focus);
        halt();
    }

    private void halt() {
        if (listening) {
            context.unregisterReceiver(unplugged);
            listening = false;
        }
        worker.post(() -> {
            if (!playing) return;
            // The mixer fades a track it is told to pause, so this does not click.
            output.pause();
            stopped();
            Native.save(position());
            worker.postDelayed(release, RELEASE_AFTER_MS);
        });
    }

    /** Jump to a place in the queue. */
    void select(int index) {
        worker.post(() -> {
            if (Native.editQueue(Native.SELECT, index, 0)) restart(0);
            main.post(this::play);
        });
    }

    void toggle() {
        if (playing) pause();
        else play();
    }

    void skip(boolean forward) {
        worker.post(() -> {
            if (Native.skip(forward, position())) restart(0);
        });
    }

    void seek(long ms) {
        pendingMs = ms;
        worker.post(() -> {
            if (output == null) {
                Native.unload(ms);
                pendingMs = -1;
                changed();
            } else {
                restart(ms);
            }
        });
    }

    void modes(boolean shuffle, int repeat) {
        editQueue(() -> {
            Native.modes(shuffle, repeat);
            return false;
        });
    }

    interface QueueEdit {
        /** Returns whether the current track is another one now. */
        boolean run();
    }

    void editQueue(QueueEdit edit) {
        worker.post(() -> {
            if (edit.run()) {
                restart(0);
            } else if (output != null && Native.stale()) {
                // Part of a track that is no longer next is in the buffer already.
                restart(position());
            }
            Native.save(position());
            changed();
        });
    }

    /** After a scan: the current track may be gone or have other tags. */
    void libraryChanged() {
        editQueue(() -> {
            current = null;
            return false;
        });
    }

    /** Close a list, behind any command that still uses it. */
    void close(long list) {
        if (list != 0) worker.post(() -> Native.close(list));
    }

    /** With the app in sight the buffer is kept short, so an equalizer move is heard soon. */
    void setOnScreen(boolean visible) {
        onScreen = visible;
        worker.post(() -> {
            if (output != null) output.setBufferSizeInFrames(target());
        });
    }

    /** The playback head, or -1 while nothing sounds. For the spectrum. */
    long audible() {
        return playing ? head() : -1;
    }

    private void onFocus(int change) {
        switch (change) {
            case AudioManager.AUDIOFOCUS_GAIN -> {
                if (resumeOnFocus) play();
            }
            case AudioManager.AUDIOFOCUS_LOSS -> pause();
            case AudioManager.AUDIOFOCUS_LOSS_TRANSIENT -> {
                boolean resume = playing;
                halt();
                resumeOnFocus = resume;
            }
            default -> { } // Ducking is the system's job since Android 8.
        }
    }

    // The worker.

    private long head() {
        AudioTrack track = output;
        return track == null ? 0 : wraps + (track.getPlaybackHeadPosition() & 0xffffffffL);
    }

    /** The head is a 32-bit count, which a long day of hi-res music overflows. */
    private void watchForWrap() {
        int head = output.getPlaybackHeadPosition();
        if (Integer.compareUnsigned(head, lastHead) < 0) wraps += 1L << 32;
        lastHead = head;
    }

    private long position() {
        long[] state = new long[8];
        Native.now(head(), state);
        return state[1];
    }

    private long resumePosition() {
        return output == null ? position() : 0;
    }

    private int target() {
        long frames = (long) rate * (onScreen ? BUFFER_MS_ON_SCREEN : BUFFER_MS) / 1000;
        return (int) Math.min(frames, output.getBufferCapacityInFrames());
    }

    /** Load the queue's current track at {@code ms}, keeping the playing or paused state. */
    private boolean restart(long ms) {
        worker.removeCallbacks(fill);
        if (output != null) {
            output.pause();
            output.flush();
        }
        resetClock();
        int next = Native.start(ms);
        pendingMs = -1;
        report();
        if (next == 0) {
            finish(false);
            return false;
        }
        open(next);
        if (playing) {
            fill();
            if (output != null) output.play();
        } else {
            worker.removeCallbacks(release);
            worker.postDelayed(release, RELEASE_AFTER_MS);
        }
        Native.save(ms);
        changed();
        return true;
    }

    private void resetClock() {
        written = 0;
        wraps = 0;
        lastHead = 0;
        ending = NOT_ENDING;
        chunk.position(0).limit(0);
    }

    private void open(int wanted) {
        if (output != null && rate == wanted) return;
        closeOutput();
        rate = wanted;
        int bytes = (int) Math.min((long) rate * FRAME * BUFFER_MS / 1000, MAX_BUFFER_BYTES);
        output = new AudioTrack.Builder()
                .setAudioAttributes(attributes())
                .setAudioFormat(new AudioFormat.Builder()
                        .setEncoding(AudioFormat.ENCODING_PCM_FLOAT)
                        .setSampleRate(rate)
                        .setChannelMask(AudioFormat.CHANNEL_OUT_STEREO)
                        .build())
                .setBufferSizeInBytes(bytes)
                .setPerformanceMode(AudioTrack.PERFORMANCE_MODE_POWER_SAVING)
                .build();
        output.setBufferSizeInFrames(target());
    }

    private void closeOutput() {
        if (output == null) return;
        output.release();
        output = null;
    }

    private void fill() {
        worker.removeCallbacks(fill);
        if (!playing || output == null) return;
        watchForWrap();
        long head = head();
        if (Native.advance(head)) {
            Native.save(0);
            changed();
        }
        if (ending != NOT_ENDING && head >= endsAt) {
            if (ending == FINISHING) {
                finish(true);
                return;
            }
            output.pause();
            output.flush();
            resetClock();
            open(Native.switchOutput());
            output.play();
            changed();
            head = 0;
        }
        while (true) {
            if (!chunk.hasRemaining()) refill();
            int bytes = output.write(chunk, chunk.remaining(), AudioTrack.WRITE_NON_BLOCKING);
            if (bytes < 0) {
                // The output died, e.g. with the device it was routed to. Build another.
                long at = position();
                closeOutput();
                restart(at);
                return;
            }
            written += bytes / FRAME;
            if (chunk.hasRemaining()) break;
        }
        wakeLock.acquire(10 * 60_000L);
        long wait = (written - head) * 500 / rate;
        long change = Native.nextChange(head);
        if (change >= 0) wait = Math.min(wait, change + 1);
        if (ending != NOT_ENDING) wait = Math.min(wait, (endsAt - head) * 1000 / rate + 1);
        worker.postDelayed(fill, Math.max(wait, 5));
    }

    private void refill() {
        chunk.clear();
        if (ending == NOT_ENDING) {
            int frames = Native.render(chunk);
            report();
            if (frames > 0) {
                chunk.limit(frames * FRAME);
                return;
            }
            ending = frames < 0 ? SWITCHING : FINISHING;
            endsAt = written;
        }
        // Silence pushes the last of the music out while the head keeps counting.
        chunk.asLongBuffer().put(new long[chunk.capacity() / Long.BYTES]);
    }

    private void report() {
        String message = Native.takeError();
        if (message != null) {
            error = message;
            changed();
        }
    }

    private void stopped() {
        worker.removeCallbacks(fill);
        playing = false;
        wakeLock.release();
        changed();
    }

    /** The queue is over: rewind to its start and wait there. */
    private void finish(boolean rewind) {
        if (rewind) Native.editQueue(Native.SELECT, 0, 0);
        closeOutput();
        Native.unload(0);
        resetClock();
        stopped();
        Native.save(0);
        main.post(() -> {
            if (!playing) pause();
        });
    }

    /** Paused for a while: give the output, the file and the decoder back. */
    private void release() {
        if (playing || output == null) return;
        long at = position();
        closeOutput();
        resetClock();
        Native.unload(at);
    }
}
