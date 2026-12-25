package io.github.codepls302.pawse;

import android.app.ActivityManager;
import android.app.job.JobInfo;
import android.app.job.JobParameters;
import android.app.job.JobScheduler;
import android.app.job.JobService;
import android.content.ComponentName;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.os.BatteryManager;
import android.os.Build;
import android.os.PowerManager;
import android.os.Process;

/**
 * Analyses how the library sounds, one pass over what is new per job: as soon as the phone
 * charges, or at once when the listener says so. Stops when the phone gets hot or short of
 * memory, and then tries again later.
 */
public final class AnalysisJob extends JobService {
    private static final int CHARGING = 1, NOW = 2;
    private static final long TRY_AGAIN_MS = 10 * 60_000;
    private static final int CHECK_MS = 3000;
    /** For the network, its buffers and what is decoded, with something left for the others. */
    private static final long MEMORY_TO_START = 700L << 20, MEMORY_TO_GO_ON = 200L << 20;
    private static final int HOT_TENTHS = 430;
    private static final String PAUSED = "similar_paused";

    /** The text for why it is not at work although it was asked to be. */
    static volatile String waits;
    private volatile JobParameters running;

    static boolean isPaused(Player player) {
        return player.settings.kept.getBoolean(PAUSED, false);
    }

    static void pause(Player player, boolean on) {
        player.settings.kept.edit().putBoolean(PAUSED, on).apply();
        plan(player, !on);
    }

    /** Main thread. After everything that can bring something to analyse or forbid it. */
    static void plan(Player player, boolean now) {
        Context context = player.context;
        JobScheduler jobs = context.getSystemService(JobScheduler.class);
        waits = null;
        if (!Process.is64Bit() || !player.settings.on("similar_tracks_enabled") || isPaused(player)) {
            jobs.cancel(CHARGING);
            jobs.cancel(NOW);
            return;
        }
        for (int id : now ? new int[] {CHARGING, NOW} : new int[] {CHARGING}) {
            // Another of the same id would stop the one that runs.
            if (jobs.getPendingJob(id) != null) continue;
            JobInfo.Builder job = new JobInfo.Builder(id, new ComponentName(context, AnalysisJob.class))
                    .setBackoffCriteria(TRY_AGAIN_MS, JobInfo.BACKOFF_POLICY_LINEAR);
            if (id == NOW) job.setOverrideDeadline(0);
            else job.setRequiresCharging(true);
            jobs.schedule(job.build());
        }
    }

    @Override
    public boolean onStartJob(JobParameters job) {
        // The one that is at work does all there is to do.
        if (running != null) return false;
        running = job;
        Player player = Player.get(this);
        new Thread(() -> {
            Process.setThreadPriority(Process.THREAD_PRIORITY_BACKGROUND);
            player.awaitOpen();
            boolean again = work(player, job);
            // Not if it was stopped: then this job is over already.
            if (running != job) return;
            running = null;
            jobFinished(job, again);
        }, "analysis-job").start();
        return true;
    }

    private boolean work(Player player, JobParameters job) {
        waits = obstacle(MEMORY_TO_START);
        if (waits != null) {
            player.online.changed("similar");
            return true;
        }
        boolean[] again = new boolean[1];
        Thread analysis = new Thread(() -> {
            // What it starts inherits this.
            Process.setThreadPriority(Process.THREAD_PRIORITY_BACKGROUND);
            again[0] = Native.call("similar.analyse", "{}").equals("true");
        }, "analysis");
        analysis.start();
        while (analysis.isAlive()) {
            try {
                analysis.join(CHECK_MS);
            } catch (InterruptedException e) {
                break;
            }
            waits = obstacle(MEMORY_TO_GO_ON);
            if (waits != null || running != job) Native.call("similar.stop", "{}");
        }
        return again[0] || waits != null;
    }

    private String obstacle(long needed) {
        ActivityManager.MemoryInfo memory = new ActivityManager.MemoryInfo();
        getSystemService(ActivityManager.class).getMemoryInfo(memory);
        if (memory.lowMemory || memory.availMem < memory.threshold + needed) return "phone.similar_memory";
        if (Build.VERSION.SDK_INT >= 29) {
            int heat = getSystemService(PowerManager.class).getCurrentThermalStatus();
            if (heat >= PowerManager.THERMAL_STATUS_MODERATE) return "phone.similar_hot";
        }
        Intent battery = registerReceiver(null, new IntentFilter(Intent.ACTION_BATTERY_CHANGED));
        boolean hot = battery != null && battery.getIntExtra(BatteryManager.EXTRA_TEMPERATURE, 0) >= HOT_TENTHS;
        return hot ? "phone.similar_hot" : null;
    }

    @Override
    public boolean onStopJob(JobParameters job) {
        // The loop above sees it, and what was analysed so far is kept.
        running = null;
        Player player = Player.get(this);
        return player.settings.on("similar_tracks_enabled") && !isPaused(player);
    }
}
