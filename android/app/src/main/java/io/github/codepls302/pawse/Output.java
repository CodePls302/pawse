package io.github.codepls302.pawse;

import android.media.AudioAttributes;
import android.media.AudioDeviceInfo;
import android.media.AudioFormat;
import android.media.AudioTrack;

import java.nio.ByteBuffer;

/**
 * Where {@link Player} puts the samples: stereo frames of floats. For the playback thread,
 * except for {@link #head}.
 */
interface Output {
    int FRAME = 2 * Float.BYTES;

    int rate();

    /** Frames heard since the last {@link #flush}. */
    long head();

    /** Takes what there is room for. Returns the bytes, or less than none if the output died. */
    int write(ByteBuffer chunk);

    /** When to write again with {@code queued} frames written, but not heard. */
    long refillAfter(long queued);

    void play();

    void pause();

    /** Nothing more to play for now. {@link #play} goes on. */
    void hold();

    /** Stop, and forget what was written. */
    void flush();

    void setVolume(float volume);

    void setOnScreen(boolean on);

    void release();

    /** The phone itself, and what is plugged into it or paired with it. */
    final class Phone implements Output {
        private static final int BUFFER_MS = 2000;
        private static final int BUFFER_MS_ON_SCREEN = 500;
        private static final int MAX_BUFFER_BYTES = 3 << 20;

        /** The way past the mixer; null for the usual one. */
        final Exact exact;
        private final AudioTrack track;
        private final int rate;
        /** What of the last chunk is not written yet, in the form a DAC takes. */
        private final ByteBuffer packed;
        private volatile long wraps;
        private volatile float volume = 1;
        private int lastHead;

        /** With {@code exact} the output is for its device alone. */
        Phone(int rate, boolean onScreen, AudioDeviceInfo wanted, Exact exact) {
            this.rate = rate;
            this.exact = exact;
            int frame = exact == null ? FRAME : 2 * exact.width();
            int bytes = (int) Math.min((long) rate * frame * BUFFER_MS / 1000, MAX_BUFFER_BYTES / frame * frame);
            AudioTrack.Builder builder = new AudioTrack.Builder()
                    .setAudioAttributes(attributes())
                    .setBufferSizeInBytes(bytes);
            if (exact == null) {
                packed = null;
                builder.setAudioFormat(new AudioFormat.Builder()
                                .setEncoding(AudioFormat.ENCODING_PCM_FLOAT)
                                .setSampleRate(rate)
                                .setChannelMask(AudioFormat.CHANNEL_OUT_STEREO)
                                .build())
                        .setPerformanceMode(AudioTrack.PERFORMANCE_MODE_POWER_SAVING);
            } else {
                packed = ByteBuffer.allocateDirect(Player.CHUNK_FRAMES * frame);
                packed.limit(0);
                wanted = exact.device;
                // Any other wish, such as saving power, would lead back to a mixer.
                builder.setAudioFormat(exact.format());
            }
            track = builder.build();
            setOnScreen(onScreen);
            if (wanted != null) track.setPreferredDevice(wanted);
        }

        static AudioAttributes attributes() {
            return new AudioAttributes.Builder()
                    .setUsage(AudioAttributes.USAGE_MEDIA)
                    .setContentType(AudioAttributes.CONTENT_TYPE_MUSIC)
                    .build();
        }

        void prefer(AudioDeviceInfo device) {
            if (exact == null) track.setPreferredDevice(device);
        }

        boolean isExact() {
            try {
                return exact != null && exact.isConfirmed(track);
            } catch (IllegalStateException released) {
                return false; // By the worker, while somebody was asking.
            }
        }

        float volume() {
            return volume;
        }

        @Override
        public int rate() {
            return rate;
        }

        @Override
        public long head() {
            try {
                return wraps + (track.getPlaybackHeadPosition() & 0xffffffffL);
            } catch (IllegalStateException released) {
                return 0; // By the worker, while the main thread was asking.
            }
        }

        @Override
        public int write(ByteBuffer chunk) {
            // The head is a 32-bit count, which a long day of hi-res music overflows.
            int head = track.getPlaybackHeadPosition();
            if (Integer.compareUnsigned(head, lastHead) < 0) wraps += 1L << 32;
            lastHead = head;
            if (exact == null) return track.write(chunk, chunk.remaining(), AudioTrack.WRITE_NON_BLOCKING);
            // The chunk that comes is the rest of the last one, or a new one.
            if (!packed.hasRemaining()) {
                packed.clear();
                packed.limit(Native.pack(chunk, chunk.position(), chunk.remaining(), exact.width(), packed));
            }
            int bytes = track.write(packed, packed.remaining(), AudioTrack.WRITE_NON_BLOCKING);
            if (bytes < 0) return bytes;
            int taken = bytes / exact.width() * Float.BYTES;
            chunk.position(chunk.position() + taken);
            return taken;
        }

        @Override
        public long refillAfter(long queued) {
            return queued * 500 / rate;
        }

        @Override
        public void play() {
            track.play();
        }

        /** The mixer fades a track it is told to pause, so this does not click. */
        @Override
        public void pause() {
            track.pause();
        }

        @Override
        public void hold() {
            track.pause();
        }

        @Override
        public void flush() {
            track.pause();
            track.flush();
            wraps = 0;
            lastHead = 0;
            if (packed != null) packed.limit(0);
        }

        @Override
        public void setVolume(float volume) {
            this.volume = volume;
            track.setVolume(volume);
        }

        /** With the app in sight the buffer is kept short, so an equalizer move is heard soon. */
        @Override
        public void setOnScreen(boolean on) {
            long frames = (long) rate * (on ? BUFFER_MS_ON_SCREEN : BUFFER_MS) / 1000;
            track.setBufferSizeInFrames((int) Math.min(frames, track.getBufferCapacityInFrames()));
        }

        @Override
        public void release() {
            track.release();
            if (exact != null) exact.close();
        }
    }

    /** An AirPlay speaker, which the native side talks to. */
    final class Speaker implements Output {
        private final int rate;

        Speaker(int rate) {
            this.rate = rate;
        }

        @Override
        public int rate() {
            return rate;
        }

        @Override
        public long head() {
            return Native.castHead();
        }

        @Override
        public int write(ByteBuffer chunk) {
            int bytes = Native.castWrite(chunk, chunk.position(), chunk.remaining());
            chunk.position(chunk.position() + bytes);
            return bytes;
        }

        /** What was sent already is still {@code queued}, but leaves room behind it. */
        @Override
        public long refillAfter(long queued) {
            return Math.min(queued * 500 / rate, 200);
        }

        @Override
        public void play() {
            Native.castOrder(Native.PLAY);
        }

        @Override
        public void pause() {
            Native.castOrder(Native.PAUSE);
        }

        @Override
        public void hold() {}

        @Override
        public void flush() {
            Native.castOrder(Native.FLUSH);
        }

        @Override
        public void setVolume(float volume) {
            Native.castFade(volume);
        }

        @Override
        public void setOnScreen(boolean on) {}

        /** Not for good: the next one plays on where this was. */
        @Override
        public void release() {
            Native.castOrder(Native.PAUSE);
            Native.castOrder(Native.FLUSH);
            Native.castOrder(Native.REST);
        }
    }
}
