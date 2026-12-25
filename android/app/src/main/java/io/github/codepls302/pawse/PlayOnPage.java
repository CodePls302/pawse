package io.github.codepls302.pawse;

import static io.github.codepls302.pawse.Words.tr;

import android.media.AudioDeviceCallback;
import android.media.AudioDeviceInfo;
import android.media.AudioManager;
import android.net.wifi.WifiManager;
import android.view.View;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.SeekBar;
import android.widget.TextView;

import org.json.JSONObject;

import java.util.Map;

/** Where the music plays: the phone and what is connected to it, or a device in the network. */
final class PlayOnPage extends Page {
    /** Announcements are lost at times, so the devices are asked again while this is open. */
    private static final int ASK_EVERY_MS = 7000;

    private final Form form;
    private final LinearLayout list;
    private final SeekBar volume;
    private final View volumeRow;
    private final WifiManager.MulticastLock multicast;
    private final Runnable ask = this::ask;
    private final AudioDeviceCallback plugged = new AudioDeviceCallback() {
        @Override
        public void onAudioDevicesAdded(AudioDeviceInfo[] added) {
            fill();
        }

        @Override
        public void onAudioDevicesRemoved(AudioDeviceInfo[] removed) {
            fill();
        }
    };
    private boolean looking;

    PlayOnPage(MainActivity app) {
        super(app);
        title = tr("phone.cast_title");
        multicast = app.getApplicationContext().getSystemService(WifiManager.class).createMulticastLock("pawse:devices");
        multicast.setReferenceCounted(false);
        form = new Form(app);
        view = form.view;
        list = ui.column();
        form.column.addView(list);
        volume = form.slider(tr("volume"), null, 0, 1, 0.02f, 0, at -> Math.round(at * 100) + " %",
                at -> player.deviceVolume(at));
        volumeRow = (View) volume.getParent();
        view.addOnAttachStateChangeListener(new View.OnAttachStateChangeListener() {
            @Override
            public void onViewAttachedToWindow(View v) {
                look();
            }

            @Override
            public void onViewDetachedFromWindow(View v) {
                hidden();
            }
        });
        fill();
    }

    private AudioManager audio() {
        return app.getSystemService(AudioManager.class);
    }

    private void look() {
        if (looking || !view.isAttachedToWindow() || !app.visible()) return;
        looking = true;
        audio().registerAudioDeviceCallback(plugged, null);
        if (player.settings.on("cast_enabled")) {
            // Many phones only listen to multicast on request, and it costs battery.
            multicast.acquire();
            ask();
        }
    }

    private void ask() {
        app.call("cast.search", Json.of(), done -> player.deviceChanged());
        view.postDelayed(ask, ASK_EVERY_MS);
    }

    @Override
    void hidden() {
        if (!looking) return;
        looking = false;
        view.removeCallbacks(ask);
        audio().unregisterAudioDeviceCallback(plugged);
        multicast.release();
        app.call("cast.end_search", Json.of(), done -> { });
    }

    @Override
    void playerChanged() {
        look();
        fill();
    }

    @Override
    void changed(String what) {
        if (what.equals("cast") || what.equals("volume")) fill();
    }

    private void fill() {
        JSONObject device = player.device();
        list.removeAllViews();
        boolean here = !player.isCasting();
        String wanted = player.outputs.wanted();
        Map<String, AudioDeviceInfo> outputs = player.outputs.all();
        if (!outputs.containsKey(wanted)) wanted = "";
        row(R.drawable.phone, tr("phone.cast_this_phone"), "", here && wanted.isEmpty(), () -> player.playOn(""));
        if (outputs.size() > 1) {
            for (Map.Entry<String, AudioDeviceInfo> output : outputs.entrySet()) {
                row(0, Outputs.name(output.getValue()), "", here && wanted.equals(output.getKey()),
                        () -> player.playOn(output.getKey()));
            }
        }
        boolean casts = device.optBoolean("enabled");
        String active = Json.text(device, "active"), connecting = Json.text(device, "connecting");
        for (JSONObject found : Json.objects(device.optJSONArray("found"))) {
            String id = Json.text(found, "id"), kind = Json.text(found, "kind");
            row(R.drawable.cast, Json.text(found, "name"),
                    id.equals(connecting) ? tr("cast.connecting") : kind, id.equals(active), () -> connect(id));
        }
        if (casts && !device.has("found") || device.optBoolean("looking")) note(tr("cast.searching"));
        else if (casts && device.optJSONArray("found").length() == 0) note(tr("cast.none_found"));
        boolean loud = !here && !device.isNull("volume");
        volumeRow.setVisibility(loud ? View.VISIBLE : View.GONE);
        if (loud && !volume.isPressed()) {
            float now = (float) device.optDouble("volume");
            volume.setProgress(Math.round(now / 0.02f));
            ((TextView) ((LinearLayout) ((LinearLayout) volumeRow).getChildAt(0)).getChildAt(1))
                    .setText(Math.round(now * 100) + " %");
        }
    }

    private void connect(String id) {
        app.call("cast.connect", Json.of("device", id, "volume", player.phoneVolume()), done -> player.deviceChanged());
    }

    private void note(String text) {
        TextView view = ui.prose(text, 13, Theme.MUTED);
        view.setPadding(ui.px(60), ui.px(10), ui.px(20), ui.px(10));
        list.addView(view);
    }

    private void row(int icon, String name, String detail, boolean on, Runnable run) {
        LinearLayout row = ui.row();
        row.setPadding(ui.px(20), ui.px(6), ui.px(20), ui.px(6));
        row.setMinimumHeight(ui.px(56));
        ImageView image = Ui.colored(new ImageView(app), on ? Theme.ACCENT : Theme.MUTED);
        if (icon != 0) image.setImageResource(icon);
        LinearLayout.LayoutParams square = ui.size(ui.px(22), ui.px(22));
        square.rightMargin = ui.px(18);
        row.addView(image, square);
        LinearLayout text = ui.column(ui.text(name, 16, on ? Theme.ACCENT : Theme.TEXT, false));
        if (!detail.isEmpty()) text.addView(ui.text(detail, 13, Theme.MUTED, false));
        row.addView(text, ui.rest());
        if (on) {
            ImageView check = Ui.colored(new ImageView(app), Theme.ACCENT);
            check.setImageResource(R.drawable.check);
            row.addView(check, ui.size(ui.px(22), ui.px(22)));
        }
        row.setSelected(on);
        Ui.pressable(row, v -> run.run());
        list.addView(row);
    }
}
