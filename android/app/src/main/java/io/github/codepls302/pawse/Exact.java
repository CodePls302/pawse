package io.github.codepls302.pawse;

import android.annotation.TargetApi;
import android.media.AudioDeviceInfo;
import android.media.AudioFormat;
import android.media.AudioManager;
import android.media.AudioMixerAttributes;
import android.media.AudioTrack;
import android.os.Build;

import org.json.JSONObject;

/**
 * A USB DAC that gets the samples as they are: since Android 14 an app can ask for a way past
 * the mixer, at one sample rate and one kind of integers. For the playback thread, except for
 * the static part.
 */
@TargetApi(34)
final class Exact {
    /** Why there is none, by the names in {@code exact.rs}. */
    static final String OFF = "off", TOO_OLD = "android", NO_DAC = "no_dac", REFUSED = "refused", RATE = "rate",
            UNCONFIRMED = "unconfirmed", ELSEWHERE = "elsewhere";

    private final AudioManager audio;
    final AudioDeviceInfo device;
    private final AudioMixerAttributes way;

    private Exact(AudioManager audio, AudioDeviceInfo device, AudioMixerAttributes way) {
        this.audio = audio;
        this.device = device;
        this.way = way;
    }

    /** Null if there is no way for stereo at {@code rate}. */
    static Exact open(AudioManager audio, AudioDeviceInfo device, int rate) {
        if (Build.VERSION.SDK_INT < 34 || device == null) return null;
        AudioMixerAttributes best = null;
        for (AudioMixerAttributes way : audio.getSupportedMixerAttributes(device)) {
            if (way.getMixerBehavior() != AudioMixerAttributes.MIXER_BEHAVIOR_BIT_PERFECT) continue;
            AudioFormat format = way.getFormat();
            if (format.getSampleRate() != rate || format.getChannelMask() != AudioFormat.CHANNEL_OUT_STEREO) continue;
            // The widest: the next track may have more bits, and zeros behind them change nothing.
            if (width(format) > (best == null ? 0 : width(best.getFormat()))) best = way;
        }
        if (best == null || !audio.setPreferredMixerAttributes(Output.Phone.attributes(), device, best)) return null;
        return new Exact(audio, device, best);
    }

    /** Bytes per sample; 0 for what {@link Native#pack} cannot write. */
    private static int width(AudioFormat format) {
        return switch (format.getEncoding()) {
            case AudioFormat.ENCODING_PCM_16BIT -> 2;
            case AudioFormat.ENCODING_PCM_24BIT_PACKED -> 3;
            case AudioFormat.ENCODING_PCM_32BIT -> 4;
            default -> 0;
        };
    }

    int width() {
        return width(way.getFormat());
    }

    AudioFormat format() {
        return way.getFormat();
    }

    /** Whether Android says that the samples of {@code track} go to the DAC as they are. */
    boolean isConfirmed(AudioTrack track) {
        AudioMixerAttributes now = audio.getPreferredMixerAttributes(Output.Phone.attributes(), device);
        AudioDeviceInfo routed = track.getRoutedDevice();
        return way.equals(now) && routed != null && routed.getId() == device.getId()
                && track.getSampleRate() == way.getFormat().getSampleRate()
                && track.getAudioFormat() == way.getFormat().getEncoding();
    }

    void close() {
        audio.clearPreferredMixerAttributes(Output.Phone.attributes(), device);
    }

    static boolean isUsb(AudioDeviceInfo device) {
        return switch (device.getType()) {
            case AudioDeviceInfo.TYPE_USB_DEVICE, AudioDeviceInfo.TYPE_USB_HEADSET -> true;
            default -> false;
        };
    }

    /** The DAC the music goes to; null if it goes elsewhere. */
    static AudioDeviceInfo dac(AudioManager audio, Outputs outputs) {
        AudioDeviceInfo wanted = outputs.preferred();
        if (wanted != null) return isUsb(wanted) ? wanted : null;
        for (AudioDeviceInfo device : audio.getDevices(AudioManager.GET_DEVICES_OUTPUTS)) {
            if (isUsb(device)) return device;
        }
        return null;
    }

    /**
     * What Android has to do with the sound right now, for {@code exact.state}. Any thread.
     * {@code phone} is the output in use, if it is this phone's.
     */
    static JSONObject state(Player player, AudioManager audio, Output.Phone phone) {
        if (!player.settings.on("exact_usb")) return Json.of("why", OFF);
        if (Build.VERSION.SDK_INT < 34) return Json.of("why", TOO_OLD);
        if (player.isCasting()) return Json.of("why", ELSEWHERE);
        AudioDeviceInfo dac = dac(audio, player.outputs);
        if (dac == null) return Json.of("why", NO_DAC);
        String name = Outputs.name(dac);
        Exact exact = phone == null ? null : phone.exact;
        if (exact == null) {
            boolean any = false;
            for (AudioMixerAttributes way : audio.getSupportedMixerAttributes(dac)) {
                any |= way.getMixerBehavior() == AudioMixerAttributes.MIXER_BEHAVIOR_BIT_PERFECT;
            }
            return Json.of("device", name, "why", !any ? REFUSED : phone == null ? UNCONFIRMED : RATE);
        }
        if (!phone.isExact()) return Json.of("device", name, "why", UNCONFIRMED);
        return Json.of("device", name, "bits", exact.width() * 8, "volume", player.phoneVolume() * phone.volume(),
                "muted", audio.isStreamMute(AudioManager.STREAM_MUSIC));
    }
}
