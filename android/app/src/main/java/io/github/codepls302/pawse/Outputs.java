package io.github.codepls302.pawse;

import static io.github.codepls302.pawse.Words.tr;

import android.annotation.SuppressLint;
import android.content.SharedPreferences;
import android.media.AudioDeviceInfo;
import android.media.AudioManager;

import java.util.LinkedHashMap;
import java.util.Map;

/** What the phone can play through, and which of it the listener wants. */
final class Outputs {
    private static final String WANTED = "output_device";

    private final AudioManager audio;
    private final SharedPreferences kept;

    Outputs(AudioManager audio, SharedPreferences kept) {
        this.audio = audio;
        this.kept = kept;
    }

    /** By a name that is the same the next time it is plugged in. */
    Map<String, AudioDeviceInfo> all() {
        Map<String, AudioDeviceInfo> all = new LinkedHashMap<>();
        for (AudioDeviceInfo device : audio.getDevices(AudioManager.GET_DEVICES_OUTPUTS)) {
            String name = name(device);
            if (name != null) all.putIfAbsent(device.getType() + ":" + name, device);
        }
        return all;
    }

    /** Null for what is not for music. */
    @SuppressLint("SwitchIntDef")
    static String name(AudioDeviceInfo device) {
        String product = device.getProductName().toString().trim();
        return switch (device.getType()) {
            case AudioDeviceInfo.TYPE_BUILTIN_SPEAKER -> tr("phone.output_speaker");
            case AudioDeviceInfo.TYPE_WIRED_HEADPHONES, AudioDeviceInfo.TYPE_WIRED_HEADSET ->
                    tr("phone.output_headphones");
            case AudioDeviceInfo.TYPE_BLUETOOTH_A2DP, AudioDeviceInfo.TYPE_HEARING_AID,
                    AudioDeviceInfo.TYPE_BLE_HEADSET, AudioDeviceInfo.TYPE_BLE_SPEAKER -> product.isEmpty() ? "Bluetooth" : product;
            case AudioDeviceInfo.TYPE_USB_DEVICE, AudioDeviceInfo.TYPE_USB_HEADSET, AudioDeviceInfo.TYPE_USB_ACCESSORY,
                    AudioDeviceInfo.TYPE_DOCK -> product.isEmpty() ? "USB" : product;
            case AudioDeviceInfo.TYPE_HDMI, AudioDeviceInfo.TYPE_HDMI_ARC, AudioDeviceInfo.TYPE_HDMI_EARC -> "HDMI";
            case AudioDeviceInfo.TYPE_LINE_ANALOG, AudioDeviceInfo.TYPE_LINE_DIGITAL, AudioDeviceInfo.TYPE_AUX_LINE ->
                    product.isEmpty() ? "Line" : product;
            default -> null;
        };
    }

    /** One of {@link #all}, or empty to leave it to Android. */
    String wanted() {
        return kept.getString(WANTED, "");
    }

    void want(String key) {
        kept.edit().putString(WANTED, key).apply();
    }

    /** Null if there is no wish, or if it is not plugged in. */
    AudioDeviceInfo preferred() {
        String wanted = wanted();
        return wanted.isEmpty() ? null : all().get(wanted);
    }
}
