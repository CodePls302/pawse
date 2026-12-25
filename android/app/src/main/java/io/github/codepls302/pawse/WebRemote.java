package io.github.codepls302.pawse;

import android.content.Context;
import android.database.ContentObserver;
import android.media.AudioManager;
import android.net.ConnectivityManager;
import android.net.LinkProperties;
import android.net.Network;
import android.net.NetworkCapabilities;
import android.net.NetworkRequest;
import android.os.Handler;
import android.os.Looper;
import android.provider.Settings.System;

import org.json.JSONArray;
import org.json.JSONObject;

import java.net.Inet4Address;
import java.net.InetAddress;
import java.net.NetworkInterface;
import java.net.SocketException;
import java.util.ArrayList;
import java.util.Collections;
import java.util.HashSet;
import java.util.List;
import java.util.Set;

/**
 * The page in the local network that shows and controls what plays. The server is native; here
 * is when it runs and under which addresses, and what a browser's wishes do to the player.
 *
 * <p>It runs while it is turned on and the app is in sight or its service lives. The service
 * stays for that, with its notification, also when nothing plays.
 */
final class WebRemote extends ConnectivityManager.NetworkCallback {
    private final Context context;
    private final Player player;
    private final ConnectivityManager connections;
    private final AudioManager audio;
    private final Handler main = new Handler(Looper.getMainLooper());
    private final ContentObserver volumeKeys = new ContentObserver(main) {
        @Override
        public void onChange(boolean self) {
            player.publish();
        }
    };

    // Main thread only.
    private boolean onScreen, service, watching;
    /** Where it can be reached, and what went wrong. */
    private volatile JSONObject state = new JSONObject();

    WebRemote(Context context, Player player) {
        this.context = context;
        this.player = player;
        connections = context.getSystemService(ConnectivityManager.class);
        audio = context.getSystemService(AudioManager.class);
    }

    boolean isOn() {
        return player.settings.on("remote_enabled");
    }

    boolean isServing() {
        return !addresses().isEmpty();
    }

    /** As one types them into a browser. */
    List<String> addresses() {
        return Json.texts(state.optJSONArray("urls"));
    }

    String problem() {
        return Json.text(state, "problem");
    }

    void setOnScreen(boolean visible) {
        onScreen = visible;
        update();
    }

    void setService(boolean alive) {
        service = alive;
        update();
    }

    /** After anything it depends on changed. */
    void update() {
        boolean wanted = isOn() && (onScreen || service);
        if (!wanted && !watching) return;
        if (wanted != watching) {
            watching = wanted;
            if (wanted) {
                connections.registerNetworkCallback(new NetworkRequest.Builder()
                        .addTransportType(NetworkCapabilities.TRANSPORT_WIFI)
                        .addTransportType(NetworkCapabilities.TRANSPORT_ETHERNET)
                        .removeCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)
                        .build(), this, main);
                context.getContentResolver().registerContentObserver(System.CONTENT_URI, true, volumeKeys);
            } else {
                connections.unregisterNetworkCallback(this);
                context.getContentResolver().unregisterContentObserver(volumeKeys);
            }
        }
        player.load(() -> Json.object(Native.call("remote.serve",
                Json.of("addresses", new JSONArray(wanted ? local() : List.of())).toString())), now -> {
            state = now;
            // From here on it outlives the activity.
            if (isServing() && !service && onScreen) PlaybackService.start(context);
            player.publish();
            player.online.changed("remote");
            player.tellWatchers();
        });
    }

    @Override
    public void onLinkPropertiesChanged(Network network, LinkProperties now) {
        update();
    }

    @Override
    public void onLost(Network network) {
        update();
    }

    /** The addresses of this phone in networks of its owner: not in the mobile one, not in a VPN. */
    @SuppressWarnings("deprecation") // The successor reports networks later, one by one.
    private List<String> local() {
        Set<String> others = new HashSet<>();
        for (Network network : connections.getAllNetworks()) {
            NetworkCapabilities kind = connections.getNetworkCapabilities(network);
            LinkProperties link = connections.getLinkProperties(network);
            if (kind == null || link == null) continue;
            if (kind.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR)
                    || kind.hasTransport(NetworkCapabilities.TRANSPORT_VPN)) others.add(link.getInterfaceName());
        }
        List<String> found = new ArrayList<>();
        try {
            for (NetworkInterface one : Collections.list(NetworkInterface.getNetworkInterfaces())) {
                if (!one.isUp() || one.isLoopback() || one.isPointToPoint() || others.contains(one.getName())) continue;
                for (InetAddress address : Collections.list(one.getInetAddresses())) {
                    // What is not a private address might be reached from anywhere.
                    if (address instanceof Inet4Address && address.isSiteLocalAddress()) found.add(address.getHostAddress());
                }
            }
        } catch (SocketException e) {
            android.util.Log.w("Pawse", "network interfaces", e);
        }
        return found;
    }

    /** From any thread: a browser wants something, see {@code WebRemote::hear}. */
    void happened(JSONObject wish) {
        switch (wish.optString("do")) {
            case "toggle" -> main.post(player::toggle);
            case "next" -> player.skip(true);
            case "previous" -> player.skip(false);
            case "seek" -> player.seek(wish.optLong("ms"));
            case "volume" -> main.post(() -> setVolume((float) wish.optDouble("volume")));
            case "wish" -> player.grantWish();
            case "publish" -> {
                if (wish.optBoolean("lyrics")) player.news("lyrics");
                else player.publish();
            }
            default -> { }
        }
    }

    boolean isVolumeLocked() {
        return player.isCasting() ? player.device().isNull("volume") : audio.isVolumeFixed();
    }

    float volume() {
        return player.isCasting() ? (float) player.device().optDouble("volume", 1) : player.phoneVolume();
    }

    private void setVolume(float volume) {
        if (isVolumeLocked()) return;
        if (player.isCasting()) {
            player.deviceVolume(volume);
        } else {
            int most = audio.getStreamMaxVolume(AudioManager.STREAM_MUSIC);
            try {
                audio.setStreamVolume(AudioManager.STREAM_MUSIC, Math.round(volume * most), 0);
            } catch (SecurityException e) {
                // Do not disturb is on, and it is not ours to end that.
                player.publish();
            }
        }
    }
}
