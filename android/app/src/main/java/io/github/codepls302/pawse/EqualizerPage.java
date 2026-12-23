package io.github.codepls302.pawse;

import android.view.Gravity;
import android.view.View;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.SeekBar;
import android.widget.Switch;
import android.widget.TextView;

/** Ten octave bands, through the desktop's equalizer. */
final class EqualizerPage extends Page {
    /** Either way, in tenths of a dB. */
    private static final int REACH = 120;
    private static final String[] NAMES = {
        "31", "62", "125", "250", "500", "1k", "2k", "4k", "8k", "16k",
    };

    private final int[] gains;
    private final SeekBar[] bars = new SeekBar[Settings.BANDS];
    private final Switch on;

    EqualizerPage(MainActivity app) {
        super(app);
        title = "Equalizer";
        gains = player.settings.gains();
        LinearLayout column = ui.column();
        column.setPadding(ui.px(16), 0, ui.px(16), ui.px(16));
        on = SettingsPage.toggle(app, "Equalizer", player.settings.on("equalizer", false), value -> {
            player.settings.set("equalizer", value);
            player.settings.applySound();
        });
        column.addView(on);
        for (int band = 0; band < Settings.BANDS; band++) column.addView(slider(band));
        ScrollView scroll = new ScrollView(app);
        scroll.addView(column);
        view = scroll;
    }

    private View slider(int band) {
        TextView name = ui.text(NAMES[band], 13, Theme.MUTED, false);
        TextView value = ui.text("", 13, Theme.TEXT, false);
        value.setGravity(Gravity.END);
        SeekBar bar = Ui.colored(new SeekBar(app), Theme.ACCENT);
        bars[band] = bar;
        bar.setMax(2 * REACH);
        bar.setContentDescription(NAMES[band] + " hertz");
        bar.setOnSeekBarChangeListener(new SeekBar.OnSeekBarChangeListener() {
            @Override
            public void onProgressChanged(SeekBar bar, int progress, boolean byUser) {
                int gain = Math.round((progress - REACH) / 5f) * 5;
                value.setText(String.format(java.util.Locale.ROOT, "%+.1f dB", gain / 10f));
                if (!byUser) return;
                gains[band] = gain;
                if (!on.isChecked()) on.setChecked(true);
                player.settings.setGains(gains);
            }

            @Override
            public void onStartTrackingTouch(SeekBar bar) {}

            @Override
            public void onStopTrackingTouch(SeekBar bar) {}
        });
        value.setText("+0.0 dB");
        bar.setProgress(gains[band] + REACH);
        LinearLayout row = ui.row();
        row.setMinimumHeight(ui.px(48));
        row.addView(name, ui.size(ui.px(36), Ui.WRAP));
        row.addView(bar, ui.rest());
        row.addView(value, ui.size(ui.px(68), Ui.WRAP));
        return row;
    }

    @Override
    void actions(LinearLayout bar) {
        TextView reset = ui.text("Reset", 14, Theme.MUTED, true);
        reset.setPadding(ui.px(14), ui.px(14), ui.px(14), ui.px(14));
        reset.setBackground(Ui.ripple(null, null));
        reset.setOnClickListener(v -> {
            java.util.Arrays.fill(gains, 0);
            for (SeekBar slider : bars) slider.setProgress(REACH);
            player.settings.setGains(gains);
        });
        bar.addView(reset);
    }
}
