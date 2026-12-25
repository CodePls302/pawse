package io.github.codepls302.pawse;

import android.content.Context;
import android.media.MediaScannerConnection;
import android.net.ConnectivityManager;
import android.net.Network;
import android.net.NetworkCapabilities;
import android.net.wifi.WifiManager;
import android.os.Handler;
import android.os.Looper;

import org.json.JSONObject;

import java.io.File;
import java.util.ArrayList;
import java.util.List;

/**
 * What the native side needs of Android to talk to anybody: the key of the accounts, the state
 * of the network, and somebody to tell when something happened.
 *
 * <p>The network is watched only while the app is on screen or plays.
 */
final class Online {
    private static final int NONE = 0, METERED = 1, FREE = 2;
    private static final String SERVERS = "servers";

    private final Context context;
    private final Player player;
    private final ConnectivityManager connections;
    private final WifiManager.WifiLock wifi;
    private final Handler main = new Handler(Looper.getMainLooper());
    private boolean watching;
    private int link = -1;

    private final ConnectivityManager.NetworkCallback watcher = new ConnectivityManager.NetworkCallback() {
        @Override
        public void onCapabilitiesChanged(Network network, NetworkCapabilities now) {
            tell(kind(now));
        }

        @Override
        public void onLost(Network network) {
            tell(NONE);
        }
    };

    @SuppressWarnings("deprecation") // Its successor only works with the screen on.
    Online(Context context, Player player) {
        this.context = context;
        this.player = player;
        connections = context.getSystemService(ConnectivityManager.class);
        wifi = context.getSystemService(WifiManager.class)
                .createWifiLock(WifiManager.WIFI_MODE_FULL_HIGH_PERF, "pawse:streaming");
        wifi.setReferenceCounted(false);
    }

    /** Playback thread, right after the library. */
    void open(java.util.concurrent.Executor later) {
        tell(kind(connections.getNetworkCapabilities(connections.getActiveNetwork())));
        // Making the key takes the keystore a moment, and nothing waits for the first one.
        if (Keys.exists(context)) connect();
        else later.execute(this::connect);
    }

    private void connect() {
        byte[] key = Keys.get(context);
        if (key == null) return;
        setServers(Native.connect(context, key));
        java.util.Arrays.fill(key, (byte) 0);
    }

    /** Whether there is a server, as far as is known before the library is open. */
    boolean hasServers() {
        return player.settings.kept.getBoolean(SERVERS, false);
    }

    void setServers(boolean any) {
        if (any != hasServers()) player.settings.kept.edit().putBoolean(SERVERS, any).apply();
    }

    private static int kind(NetworkCapabilities network) {
        if (network == null || !network.hasCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)) return NONE;
        return network.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED) ? FREE : METERED;
    }

    private synchronized void tell(int now) {
        if (link == now) return;
        link = now;
        Native.network(now);
    }

    /** Playback thread. */
    void watch(boolean on) {
        if (on == watching) return;
        watching = on;
        if (on) {
            connections.registerDefaultNetworkCallback(watcher);
            // Without any network the callback stays silent.
            if (connections.getActiveNetwork() == null) tell(NONE);
        } else {
            connections.unregisterNetworkCallback(watcher);
        }
    }

    /** Keeps Wi-Fi at full speed with the screen off, for as long as a track is on its way. */
    void streaming(boolean on) {
        if (on == wifi.isHeld()) return;
        if (on) wifi.acquire();
        else wifi.release();
    }

    /** From {@link Native#event}, on whatever thread that is. */
    void happened(JSONObject event) {
        String text = Json.text(event, "text"), what = Json.text(event, "what");
        switch (event.optString("event")) {
            case "audio" -> player.arrived();
            case "library" -> main.post(() -> {
                player.libraryChanged();
                AnalysisJob.plan(player, false);
                MainActivity.show(app -> app.libraryChanged());
            });
            case "files" -> index(new File(Json.text(event, "folder")));
            case "cast" -> player.castHappened();
            case "remote" -> player.webRemote.happened(event);
            case "say" -> say(text);
            default -> changed(what);
        }
    }

    void say(String text) {
        main.post(() -> MainActivity.show(app -> app.say(text)));
    }

    void changed(String what) {
        main.post(() -> {
            if (what.equals("cast") || what.equals("volume")) player.deviceChanged();
            if (what.startsWith("lyrics")) player.news("lyrics");
            MainActivity.show(app -> app.changed(what));
        });
    }

    /** Tell Android of files it has not seen; its index then has the library updated. */
    private void index(File folder) {
        List<String> files = new ArrayList<>();
        File[] all = folder.listFiles();
        for (File file : all == null ? new File[0] : all) files.add(file.getPath());
        if (files.isEmpty()) return;
        MediaScannerConnection.scanFile(context, files.toArray(new String[0]), null,
                (path, uri) -> {
                    if (path.equals(files.get(files.size() - 1))) main.post(() -> MainActivity.show(app -> app.scan(false)));
                });
    }
}
