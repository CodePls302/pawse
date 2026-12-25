package io.github.codepls302.pawse;

import static io.github.codepls302.pawse.Words.tr;

import android.annotation.SuppressLint;
import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.Context;
import android.content.Intent;
import android.content.pm.ServiceInfo;
import android.graphics.Bitmap;
import android.graphics.drawable.Icon;
import android.media.MediaMetadata;
import android.media.session.MediaSession;
import android.media.session.PlaybackState;
import android.os.Build;
import android.os.Handler;
import android.os.IBinder;
import android.os.Looper;

/**
 * Keeps the process alive while music plays, and is the player's face to the system: media
 * session, notification, lock screen, headset buttons.
 *
 * <p>Progress is not pushed. The session gets a position and a speed when something changes,
 * and the system extrapolates.
 */
public final class PlaybackService extends Service {
    private static final String CHANNEL = "playback";
    private static final int NOTIFICATION = 1;
    private static final long KEEP_AFTER_PAUSE_MS = 10 * 60_000L;

    private static final String PREVIOUS = "previous", TOGGLE = "toggle", NEXT = "next", QUIT = "quit";

    private final Handler main = new Handler(Looper.getMainLooper());
    private final Runnable quit = this::stopSelf;
    private final Runnable watcher = this::update;
    private final long[] state = new long[Player.STATE];
    private Player player;
    private MediaSession session;
    private Row shown;
    private Bitmap cover;
    private Boolean wasPlaying;

    static void start(Context context) {
        context.startForegroundService(new Intent(context, PlaybackService.class));
    }

    @Override
    public void onCreate() {
        player = Player.get(this);
        NotificationChannel channel =
                new NotificationChannel(CHANNEL, tr("android.playback"), NotificationManager.IMPORTANCE_LOW);
        channel.setShowBadge(false);
        getSystemService(NotificationManager.class).createNotificationChannel(channel);

        session = new MediaSession(this, "Pawse");
        session.setCallback(new MediaSession.Callback() {
            @Override
            public void onPlay() {
                player.play();
            }

            @Override
            public void onPause() {
                player.pause();
            }

            @Override
            public void onStop() {
                player.pause();
                stopSelf();
            }

            @Override
            public void onSkipToNext() {
                player.skip(true);
            }

            @Override
            public void onSkipToPrevious() {
                player.skip(false);
            }

            @Override
            public void onSeekTo(long ms) {
                player.seek(ms);
            }
        });
        session.setSessionActivity(PendingIntent.getActivity(
                this, 0, new Intent(this, MainActivity.class), PendingIntent.FLAG_IMMUTABLE));
        session.setActive(true);
        player.watch(watcher);
    }

    @Override
    public int onStartCommand(Intent intent, int flags, int id) {
        String action = intent == null ? null : intent.getAction();
        if (action != null) {
            switch (action) {
                case PREVIOUS -> player.skip(false);
                case TOGGLE -> player.toggle();
                case NEXT -> player.skip(true);
                default -> {
                    player.pause();
                    stopSelf();
                }
            }
        }
        wasPlaying = null;
        update();
        return START_NOT_STICKY;
    }

    @Override
    public IBinder onBind(Intent intent) {
        return null;
    }

    /** Swiped out of recents: go on playing, but do not linger if there is nothing to hear. */
    @Override
    public void onTaskRemoved(Intent root) {
        if (!player.isPlaying()) stopSelf();
    }

    @Override
    public void onDestroy() {
        main.removeCallbacks(quit);
        player.unwatch(watcher);
        session.release();
    }

    @SuppressLint("NotificationPermission") // Media session notifications need none.
    private void update() {
        boolean playing = player.isPlaying();
        player.now(state);
        Row row = player.current();
        if (row != shown) {
            boolean sameCover = shown != null && row != null && shown.cover() == row.cover();
            shown = row;
            if (!sameCover) {
                cover = row == null || row.cover() == 0 ? null : Covers.cached(row.cover(), 1);
                if (cover == null && row != null && row.cover() != 0) {
                    Covers.load(row.cover(), 1, () -> shown == row, bitmap -> {
                        cover = bitmap;
                        describe();
                        getSystemService(NotificationManager.class)
                                .notify(NOTIFICATION, notification(player.isPlaying()));
                    });
                }
            }
            describe();
        }
        session.setPlaybackState(new PlaybackState.Builder()
                .setActions(PlaybackState.ACTION_PLAY | PlaybackState.ACTION_PAUSE
                        | PlaybackState.ACTION_PLAY_PAUSE | PlaybackState.ACTION_STOP
                        | PlaybackState.ACTION_SKIP_TO_NEXT | PlaybackState.ACTION_SKIP_TO_PREVIOUS
                        | PlaybackState.ACTION_SEEK_TO)
                .setState(!playing ? PlaybackState.STATE_PAUSED
                        : player.isBuffering() ? PlaybackState.STATE_BUFFERING : PlaybackState.STATE_PLAYING,
                        state[1], playing && !player.isBuffering() ? 1 : 0)
                .build());

        Notification notification = notification(playing);
        if (wasPlaying == null || playing && !wasPlaying) {
            if (Build.VERSION.SDK_INT >= 29) {
                startForeground(NOTIFICATION, notification, ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK);
            } else {
                startForeground(NOTIFICATION, notification);
            }
        } else {
            getSystemService(NotificationManager.class).notify(NOTIFICATION, notification);
        }
        // Stay for a while after a pause so that the headset can resume, then leave. A paused
        // service does no work; this is about not occupying the notification shade for good.
        if (wasPlaying == null || wasPlaying != playing) {
            main.removeCallbacks(quit);
            if (!playing) main.postDelayed(quit, KEEP_AFTER_PAUSE_MS);
        }
        wasPlaying = playing;
    }

    private void describe() {
        MediaMetadata.Builder metadata = new MediaMetadata.Builder();
        if (shown != null) {
            metadata.putString(MediaMetadata.METADATA_KEY_TITLE, shown.title)
                    .putString(MediaMetadata.METADATA_KEY_ARTIST, shown.detail)
                    .putLong(MediaMetadata.METADATA_KEY_DURATION, Long.parseLong(shown.trail))
                    .putBitmap(MediaMetadata.METADATA_KEY_ALBUM_ART, cover);
        }
        session.setMetadata(metadata.build());
    }

    private Notification notification(boolean playing) {
        return new Notification.Builder(this, CHANNEL)
                .setSmallIcon(R.drawable.paw)
                .setContentTitle(shown == null ? "Pawse" : shown.title)
                .setContentText(shown == null ? null : shown.detail)
                .setLargeIcon(cover)
                .setContentIntent(session.getController().getSessionActivity())
                .setDeleteIntent(intent(QUIT))
                .setVisibility(Notification.VISIBILITY_PUBLIC)
                .setCategory(Notification.CATEGORY_TRANSPORT)
                .setShowWhen(false)
                .setOngoing(playing)
                .addAction(action(R.drawable.previous, tr("previous"), PREVIOUS))
                .addAction(playing
                        ? action(R.drawable.pause, tr("pause"), TOGGLE)
                        : action(R.drawable.play, tr("play"), TOGGLE))
                .addAction(action(R.drawable.next, tr("next"), NEXT))
                .setStyle(new Notification.MediaStyle()
                        .setMediaSession(session.getSessionToken())
                        .setShowActionsInCompactView(0, 1, 2))
                .build();
    }

    private Notification.Action action(int icon, String title, String action) {
        return new Notification.Action.Builder(Icon.createWithResource(this, icon), title, intent(action)).build();
    }

    private PendingIntent intent(String action) {
        return PendingIntent.getService(
                this, 0, new Intent(this, PlaybackService.class).setAction(action), PendingIntent.FLAG_IMMUTABLE);
    }
}
