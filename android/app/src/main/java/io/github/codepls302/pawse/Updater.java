package io.github.codepls302.pawse;

import static io.github.codepls302.pawse.Words.tr;

import android.annotation.SuppressLint;
import android.app.PendingIntent;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.pm.PackageInfo;
import android.content.pm.PackageInstaller;
import android.content.pm.PackageManager;
import android.content.pm.Signature;
import android.content.pm.SigningInfo;
import android.net.ConnectivityManager;
import android.net.Uri;
import android.os.Build;
import android.widget.TextView;

import org.json.JSONArray;
import org.json.JSONObject;

import java.io.File;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.nio.file.Files;
import java.util.Arrays;
import java.util.HashSet;
import java.util.Set;

/**
 * New versions of the app: looks for one when the app is opened, and fetches and installs it
 * only when the listener says so. {@code updates.rs} finds it and checks what was published;
 * here is what only Android can say about an APK, and the way to its installer.
 */
final class Updater {
    static final int PERMISSION = 77;
    private static final String CHECKED = "update_checked", TOLD = "update_told";
    private static final long EVERY_MS = 6 * 60 * 60_000L;

    /** The listener wants it, and is only waited for or for the download. Main thread. */
    private static boolean wanted;

    private final MainActivity app;
    private final Settings settings;
    private final TextView line;
    private JSONObject state = new JSONObject();

    Updater(MainActivity app, Form form) {
        this.app = app;
        settings = app.player.settings;
        form.section(tr("phone.update_title"));
        form.toggle("auto_update", tr("automatic_updates"), tr("automatic_updates_desc"));
        line = form.action(tr("check_for_updates"), tr("phone.update_none_desc"), this::tapped);
        look();
    }

    // Looking for one.

    private static JSONObject about(Context context) {
        return Json.of("code", code(installed(context, 0)), "abis", new JSONArray(Arrays.asList(Build.SUPPORTED_ABIS)));
    }

    /** Whenever the app comes to the front. */
    static void onStart(MainActivity app) {
        Settings settings = app.player.settings;
        long now = System.currentTimeMillis(), last = settings.kept.getLong(CHECKED, 0);
        if (!settings.on("auto_update") || !settings.on("onboarding_complete")) return;
        if (now - last < EVERY_MS && now >= last) return;
        if (app.getSystemService(ConnectivityManager.class).getActiveNetwork() == null) return;
        settings.kept.edit().putLong(CHECKED, now).apply();
        app.ask("update.check", about(app), answer -> {
            String version = Json.text((JSONObject) answer, "version");
            // Once per version. After that the settings say so.
            if (version.isEmpty() || version.equals(settings.kept.getString(TOLD, ""))) return;
            settings.kept.edit().putString(TOLD, version).apply();
            app.say(tr("phone.update_available_t", version));
        }, error -> android.util.Log.i("pawse", "no update: " + error));
    }

    void look() {
        app.call("update.state", Json.of(), answer -> show((JSONObject) answer));
    }

    private void show(JSONObject now) {
        state = now;
        String version = Json.text(now, "version"), fetching = Json.text(now, "fetching");
        if (version.isEmpty()) return;
        String next = !Json.text(now, "failure").isEmpty() ? Json.text(now, "failure")
                : !fetching.isEmpty() ? fetching
                : !Json.text(now, "file").isEmpty() ? tr("phone.update_tap_ready")
                : tr("phone.update_tap_t", now.optString("size"));
        line.setText(tr("phone.update_available_t", version) + "\n" + next);
        if (wanted && fetching.isEmpty()) {
            wanted = false;
            if (!Json.text(now, "file").isEmpty()) install(app, now);
        }
    }

    private void tapped() {
        String version = Json.text(state, "version");
        if (!Json.text(state, "fetching").isEmpty()) {
            wanted = false;
            app.call("update.stop", Json.of(), done -> look());
        } else if (!Json.text(state, "file").isEmpty()) {
            install(app, state);
        } else if (!version.isEmpty()) {
            offer(version);
        } else {
            line.setText(tr("phone.update_checking"));
            app.ask("update.check", about(app), answer -> {
                JSONObject now = (JSONObject) answer;
                show(now);
                if (Json.text(now, "version").isEmpty()) line.setText(tr("up_to_date"));
                else offer(Json.text(now, "version"));
            }, line::setText);
        }
    }

    private void offer(String version) {
        String detail = tr("phone.update_ask_t", state.optString("size"));
        if (app.getSystemService(ConnectivityManager.class).isActiveNetworkMetered()) {
            detail += "\n\n" + tr("phone.model_metered");
        }
        Sheet.ask(app, tr("phone.update_available_t", version), detail, tr("phone.update_download"), () -> {
            wanted = true;
            app.call("update.fetch", Json.of(), done -> look());
        });
    }

    // Installing it.

    /** After a look into the file, and once Android lets the app. */
    private static void install(MainActivity app, JSONObject update) {
        File file = new File(Json.text(update, "file"));
        app.player.loadSlowly(() -> refusal(app.getApplicationContext(), file, update.optLong("code")), refusal -> {
            if (app.isDestroyed()) return;
            if (refusal != null) {
                app.call("update.discard", Json.of(), done -> { });
                Sheet.tell(app, tr("phone.update_title"), tr(refusal));
            } else if (app.getPackageManager().canRequestPackageInstalls()) {
                hand(app, file);
            } else {
                Sheet.ask(app, tr("phone.update_permission"), tr("phone.update_permission_desc"),
                        tr("phone.update_open_settings"), () -> askPermission(app));
            }
        });
    }

    private static void askPermission(MainActivity app) {
        Uri self = Uri.fromParts("package", app.getPackageName(), null);
        try {
            app.startActivityForResult(
                    new Intent(android.provider.Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, self), PERMISSION);
        } catch (android.content.ActivityNotFoundException e) {
            app.say(tr("phone.update_failed_t", e.getMessage()));
        }
    }

    /** Back from there. */
    static void permitted(MainActivity app) {
        if (!app.getPackageManager().canRequestPackageInstalls()) return;
        app.call("update.state", Json.of(), answer -> {
            if (!Json.text((JSONObject) answer, "file").isEmpty()) install(app, (JSONObject) answer);
        });
    }

    /** Why this file must not go to the installer. Android would refuse most of it as well. */
    private static String refusal(Context context, File file, long expected) {
        int signatures = Build.VERSION.SDK_INT >= 28
                ? PackageManager.GET_SIGNING_CERTIFICATES : signaturesBefore28();
        PackageInfo update = context.getPackageManager().getPackageArchiveInfo(file.getPath(), signatures);
        PackageInfo own = installed(context, signatures);
        if (update == null || !context.getPackageName().equals(update.packageName)) return "phone.update_wrong_app";
        Set<Signature> signers = signers(update);
        if (signers.isEmpty() || !signers.equals(signers(own))) return "phone.update_wrong_key";
        if (code(update) != expected || code(update) <= code(own)) return "phone.update_not_newer";
        return null;
    }

    @SuppressWarnings("deprecation") // All there is on Android 8.
    private static int signaturesBefore28() {
        return PackageManager.GET_SIGNATURES;
    }

    @SuppressLint("PackageManagerGetSignatures") // All of them are compared, not one of them.
    private static PackageInfo installed(Context context, int flags) {
        try {
            return context.getPackageManager().getPackageInfo(context.getPackageName(), flags);
        } catch (PackageManager.NameNotFoundException impossible) {
            throw new IllegalStateException(impossible);
        }
    }

    @SuppressWarnings("deprecation")
    private static Set<Signature> signers(PackageInfo app) {
        Signature[] all;
        if (Build.VERSION.SDK_INT >= 28) {
            SigningInfo info = app.signingInfo;
            all = info == null ? null : info.getApkContentsSigners();
        } else {
            all = app.signatures;
        }
        return all == null ? Set.of() : new HashSet<>(Arrays.asList(all));
    }

    @SuppressWarnings("deprecation")
    private static long code(PackageInfo app) {
        return Build.VERSION.SDK_INT >= 28 ? app.getLongVersionCode() : app.versionCode;
    }

    /** From here on it is Android's: it asks the listener, and checks the signature again. */
    private static void hand(MainActivity app, File file) {
        Context context = app.getApplicationContext();
        app.player.loadSlowly(() -> {
            PackageInstaller installer = context.getPackageManager().getPackageInstaller();
            for (PackageInstaller.SessionInfo old : installer.getMySessions()) {
                installer.abandonSession(old.getSessionId());
            }
            PackageInstaller.SessionParams params =
                    new PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL);
            params.setAppPackageName(context.getPackageName());
            params.setSize(file.length());
            if (Build.VERSION.SDK_INT >= 31) {
                params.setRequireUserAction(PackageInstaller.SessionParams.USER_ACTION_REQUIRED);
            }
            try (PackageInstaller.Session session = installer.openSession(installer.createSession(params))) {
                try (InputStream in = Files.newInputStream(file.toPath());
                        OutputStream out = session.openWrite("pawse", 0, file.length())) {
                    byte[] buffer = new byte[1 << 16];
                    for (int read; (read = in.read(buffer)) > 0; ) out.write(buffer, 0, read);
                    session.fsync(out);
                }
                // Android puts what happened into it.
                int flags = PendingIntent.FLAG_UPDATE_CURRENT
                        | (Build.VERSION.SDK_INT >= 31 ? PendingIntent.FLAG_MUTABLE : 0);
                session.commit(PendingIntent.getBroadcast(context, 0, new Intent(context, Answer.class), flags)
                        .getIntentSender());
                return null;
            } catch (IOException | RuntimeException e) {
                return String.valueOf(e.getMessage());
            }
        }, error -> {
            if (error != null) app.say(tr("phone.update_failed_t", error));
        });
    }

    /** What Android's installer says to it. */
    public static final class Answer extends BroadcastReceiver {
        @Override
        @SuppressWarnings("deprecation") // The replacement starts with Android 13.
        public void onReceive(Context context, Intent answer) {
            int status = answer.getIntExtra(PackageInstaller.EXTRA_STATUS, PackageInstaller.STATUS_FAILURE);
            if (status == PackageInstaller.STATUS_PENDING_USER_ACTION) {
                Intent question = answer.getParcelableExtra(Intent.EXTRA_INTENT);
                if (question != null) MainActivity.show(app -> app.startActivity(question));
            } else if (status != PackageInstaller.STATUS_SUCCESS
                    && status != PackageInstaller.STATUS_FAILURE_ABORTED) {
                String why = answer.getStringExtra(PackageInstaller.EXTRA_STATUS_MESSAGE);
                MainActivity.show(app -> app.say(tr("phone.update_failed_t", String.valueOf(why))));
            }
        }
    }
}
