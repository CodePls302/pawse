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
import android.os.SystemClock;

import org.json.JSONObject;

import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.util.ArrayList;
import java.util.List;
import java.util.TimeZone;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.LinkedBlockingQueue;
import java.util.concurrent.ThreadPoolExecutor;
import java.util.concurrent.TimeUnit;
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

    /** How much {@link Native#now} has to say. */
    static final int STATE = 11;

    /** What happens once everything written has been heard. */
    private static final int NOT_ENDING = 0, SWITCHING = 1, FINISHING = 2, BREAKING = 3;
    /** Waiting for the network: before a track has begun, or in the middle of one. */
    private static final int NOT_WAITING = 0, STARTING = 1, DRY = 2;

    @SuppressLint("StaticFieldLeak") // It holds the application context.
    private static Player instance;

    static synchronized Player get(Context context) {
        if (instance == null) instance = new Player(context.getApplicationContext());
        return instance;
    }

    /** The native side has news; it can only come from a player that opened it. */
    static void happened(JSONObject event) {
        instance.online.happened(event);
    }

    final Context context;
    final Settings settings;
    final Online online;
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
    private int waiting = NOT_WAITING;
    /** Meant to play, but silent until more has arrived. */
    private volatile boolean buffering;
    /** Where the head was when nothing more had arrived. */
    private long dryAt = -1;
    private volatile boolean onScreen;
    private volatile long pendingMs = -1;
    private volatile String error;
    private volatile Row current;
    private long currentSlot = -1;
    private float volume = 1;
    /** The slot whose listen is being counted, for the history. */
    private long heardSlot = -1;

    /** Reads the library for the views, so that neither they nor playback wait for it. */
    private final ExecutorService reader = Executors.newSingleThreadExecutor();
    /** For what takes seconds, such as writing tags. Its thread goes when it is not needed. */
    private final ThreadPoolExecutor slow =
            new ThreadPoolExecutor(1, 1, 5, TimeUnit.SECONDS, new LinkedBlockingQueue<>());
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
        settings = new Settings(context, reader);
        online = new Online(context, this);
        slow.allowCoreThreadTimeOut(true);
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
            Native.open(context.getNoBackupFilesDir().getPath(), context.getCacheDir().getPath());
            opened.countDown();
            online.open(slow);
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

    boolean isOpen() {
        return opened.getCount() == 0;
    }

    /** Off the main thread, once the library is there. */
    void whenOpen(Runnable work) {
        worker.post(work);
    }

    // What the views and the media session ask. Main thread.

    boolean isPlaying() {
        return playing;
    }

    /** Whether it would play if the network were faster. */
    boolean isBuffering() {
        return playing && buffering;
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
        long[] state = new long[STATE];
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

    /** Like {@link #load}, for work that nobody should wait behind. */
    <T> void loadSlowly(Supplier<T> work, Consumer<T> done) {
        slow.execute(() -> {
            awaitOpen();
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
    void play(long list, int index, boolean shuffle, int source, long id, String name) {
        // A plain tap on a track keeps shuffle the way it is set.
        worker.post(() -> {
            if (Native.play(list, index, shuffle || (index >= 0 && shuffled()), source, id, name)) {
                restart(0);
                main.post(this::play);
            }
        });
    }

    private static boolean shuffled() {
        long[] state = new long[STATE];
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
            if (output == null && waiting == NOT_WAITING && !restart(position())) return;
            wakeLock.acquire(10 * 60_000L);
            playing = true;
            online.watch(true);
            buffering = waiting == STARTING;
            sound();
            listen();
            tickTimer();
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
            if (output != null) output.pause();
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
            if (output == null && waiting == NOT_WAITING) {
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
            online.watch(onScreen || playing);
            if (output != null) output.setBufferSizeInFrames(target());
        });
    }

    /** The playback head, or -1 while nothing sounds. For the spectrum. */
    long audible() {
        return playing && !buffering ? head() : -1;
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
        if (track == null) return 0;
        try {
            return wraps + (track.getPlaybackHeadPosition() & 0xffffffffL);
        } catch (IllegalStateException released) {
            return 0; // By the worker, while the main thread was asking.
        }
    }

    /** The head is a 32-bit count, which a long day of hi-res music overflows. */
    private void watchForWrap() {
        int head = output.getPlaybackHeadPosition();
        if (Integer.compareUnsigned(head, lastHead) < 0) wraps += 1L << 32;
        lastHead = head;
    }

    private long position() {
        long[] state = new long[STATE];
        Native.now(head(), state);
        return state[1];
    }

    private int target() {
        long frames = (long) rate * (onScreen ? BUFFER_MS_ON_SCREEN : BUFFER_MS) / 1000;
        return (int) Math.min(frames, output.getBufferCapacityInFrames());
    }

    /**
     * Load the queue's current track at {@code ms}, keeping the playing or paused state.
     * Returns whether there is something to play, now or once it has arrived.
     */
    private boolean restart(long ms) {
        worker.removeCallbacks(fill);
        if (output != null) {
            output.pause();
            output.flush();
        }
        resetClock();
        waiting = NOT_WAITING;
        int next = Native.start(ms);
        pendingMs = -1;
        report();
        if (next == 0) {
            finish(false);
            return false;
        }
        if (next == Native.BROKEN) {
            giveUp(ms);
            return false;
        }
        if (next == Native.WAITING) {
            waiting = STARTING;
            buffering = playing;
        } else {
            open(next);
        }
        if (playing) {
            sound();
        } else {
            worker.removeCallbacks(release);
            worker.postDelayed(release, RELEASE_AFTER_MS);
        }
        listen();
        Native.save(ms);
        changed();
        return true;
    }

    /** What was waited for may be there. From any thread. */
    void arrived() {
        worker.post(() -> {
            if (waiting == STARTING) {
                int next = Native.arrive();
                report();
                if (next == Native.WAITING) return;
                waiting = NOT_WAITING;
                if (next <= 0) {
                    if (next == 0) finish(false);
                    else giveUp(position());
                    return;
                }
                open(next);
                if (playing) sound();
                listen();
                changed();
            } else if (waiting == DRY && playing) {
                fill();
            }
        });
    }

    private void sound() {
        if (output == null || waiting == STARTING) return;
        fill();
        if (output != null && !buffering) output.play();
    }

    /** Everything that had arrived is played. {@link #arrived} goes on. */
    private void hold() {
        worker.removeCallbacks(fill);
        output.pause();
        buffering = true;
        listen();
        changed();
    }

    /** The server stayed away: stop here, and try again when asked to play. */
    private void giveUp(long ms) {
        closeOutput();
        Native.giveUp(ms);
        waiting = NOT_WAITING;
        resetClock();
        stopped();
        Native.save(ms);
        main.post(() -> {
            if (!playing) pause();
        });
    }

    private void resetClock() {
        written = 0;
        wraps = 0;
        lastHead = 0;
        ending = NOT_ENDING;
        buffering = false;
        dryAt = -1;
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
        output.setVolume(volume);
    }

    private void closeOutput() {
        AudioTrack last = output;
        output = null;
        if (last != null) last.release();
    }

    private void fill() {
        worker.removeCallbacks(fill);
        if (!playing || output == null || waiting == STARTING) return;
        watchForWrap();
        long head = head();
        if (Native.advance(head)) {
            listen();
            Native.save(0);
            changed();
        }
        if (ending != NOT_ENDING && head >= endsAt) {
            if (ending == FINISHING) {
                finish(true);
                return;
            }
            if (ending == BREAKING) {
                giveUp(position());
                return;
            }
            output.pause();
            output.flush();
            resetClock();
            int next = Native.switchOutput();
            if (next <= 0) {
                finish(true);
                return;
            }
            open(next);
            output.play();
            changed();
            head = 0;
        }
        long before = written;
        waiting = NOT_WAITING;
        while (true) {
            if (!chunk.hasRemaining()) refill();
            if (waiting == DRY) break;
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
        if (waiting == DRY && written == before) {
            // A head that stands still has not enough in front of it to start.
            if (head >= written || head == dryAt) {
                hold();
                return;
            }
            dryAt = head;
            wait = (written - head) * 1000 / rate + 1;
        } else {
            dryAt = -1;
            if (buffering) {
                buffering = false;
                output.play();
                listen();
                changed();
            }
        }
        long change = Native.nextChange(head);
        if (change >= 0) wait = Math.min(wait, change + 1);
        if (ending != NOT_ENDING) wait = Math.min(wait, (endsAt - head) * 1000 / rate + 1);
        worker.postDelayed(fill, Math.max(wait, 5));
        long[] state = new long[STATE];
        Native.now(head, state);
        online.streaming(state[10] != 0);
    }

    // The listening history is kept by the native side, which only has to know what is heard.

    private void listen() {
        long[] state = new long[STATE];
        long slot = Native.now(head(), state) ? state[7] : -1;
        if (slot != heardSlot) {
            heardSlot = slot;
            Native.heard(slot == -1 ? 0 : state[0]);
        }
        Native.hearing(playing && !buffering);
    }

    private void forgetHeard() {
        heardSlot = -1;
        Native.heard(0);
    }

    // The sleep timer. The native side decides; this comes back when it says so.

    private final Runnable tickTimer = this::tickTimer;

    private JSONObject askTimer(String action, int minutes) {
        long local = System.currentTimeMillis();
        local = (local + TimeZone.getDefault().getOffset(local)) / 1000;
        JSONObject tick = Json.object(Native.call("timer." + action, Json.of("uptime", SystemClock.elapsedRealtime(),
                "local", local, "playing", playing, "minutes", minutes).toString()));
        worker.removeCallbacks(tickTimer);
        volume = (float) tick.optDouble("volume", 1);
        if (output != null) output.setVolume(volume);
        if (tick.optBoolean("pause")) main.post(this::pause);
        else if (playing && !tick.isNull("again")) worker.postDelayed(tickTimer, tick.optLong("again"));
        return tick;
    }

    private void tickTimer() {
        askTimer("tick", 0);
    }

    /** {@code state}, {@code start}, {@code track}, {@code extend} or {@code cancel}. */
    void timer(String action, int minutes, Consumer<JSONObject> done) {
        worker.post(() -> {
            JSONObject state = askTimer(action, minutes);
            // Stopping after the track may mean the next one is buffered in vain.
            if (output != null && Native.stale()) restart(position());
            main.post(() -> done.accept(state));
        });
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
            if (frames == Native.WAITING) {
                waiting = DRY;
                chunk.limit(0);
                return;
            }
            ending = frames == 0 ? FINISHING : frames == Native.BROKEN ? BREAKING : SWITCHING;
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
        worker.removeCallbacks(tickTimer);
        playing = false;
        buffering = false;
        Native.hearing(false);
        wakeLock.release();
        online.streaming(false);
        online.watch(onScreen);
        changed();
    }

    /** The queue is over: rewind to its start and wait there. */
    private void finish(boolean rewind) {
        forgetHeard();
        waiting = NOT_WAITING;
        if (rewind) Native.finished();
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
        if (playing || output == null && waiting == NOT_WAITING) return;
        long at = position();
        waiting = NOT_WAITING;
        closeOutput();
        resetClock();
        Native.unload(at);
    }
}
