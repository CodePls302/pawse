package io.github.codepls302.pawse;

import static io.github.codepls302.pawse.Words.tr;

import android.content.ClipData;
import android.content.ClipboardManager;
import android.graphics.Bitmap;
import android.graphics.Color;
import android.view.View;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.TextView;

import org.json.JSONArray;
import org.json.JSONObject;

/** What a file is, technically, down to a picture of its sound. */
final class DetailsPage extends Page {
    private final long track;
    private final Form form;

    DetailsPage(MainActivity app, long track) {
        super(app);
        this.track = track;
        title = tr("track.details_title");
        form = new Form(app);
        view = form.view;
        app.call("details", Json.of("track", track), answer -> fill((JSONObject) answer));
    }

    private void fill(JSONObject details) {
        TextView name = ui.text(Json.text(details, "title"), 20, Theme.TEXT, true);
        name.setMaxLines(4);
        LinearLayout text = ui.column(name, ui.text(Json.text(details, "artists"), 15, Theme.MUTED, false));
        LinearLayout head = ui.row();
        long cover = details.optLong("cover");
        if (cover != 0) {
            LinearLayout.LayoutParams square = ui.size(ui.px(96), ui.px(96));
            square.rightMargin = ui.px(16);
            head.addView(new Mosaic(app, new long[] {cover}), square);
        }
        head.addView(text, ui.rest());
        form.custom(head);
        JSONArray rows = details.optJSONArray("rows");
        for (int i = 0; rows != null && i < rows.length(); i++) {
            JSONArray row = rows.optJSONArray(i);
            TextView value = ui.prose(row.optString(1), 15, Theme.TEXT);
            value.setTextIsSelectable(true);
            LinearLayout line = ui.row();
            TextView label = ui.text(row.optString(0), 13, Theme.MUTED, false);
            label.setMaxLines(2);
            line.addView(label, new LinearLayout.LayoutParams(0, Ui.WRAP, 0.42f));
            line.addView(value, new LinearLayout.LayoutParams(0, Ui.WRAP, 0.58f));
            form.custom(line);
        }
        String path = Json.text(details, "path");
        if (path.isEmpty()) return;
        form.buttons(ui.button(tr("track.copy_path"), false, v -> copy(app, path)));
        form.section(tr("track_spectrum.setting_label"));
        TextView note = form.note(tr("track_spectrum.analyzing"));
        app.callSlowly("graph", Json.of("track", track), answer -> {
            JSONObject graph = (JSONObject) answer;
            ImageView picture = new ImageView(app);
            picture.setScaleType(ImageView.ScaleType.FIT_XY);
            picture.setImageBitmap(paint(graph));
            picture.setContentDescription(tr("track_spectrum.setting_label"));
            Ui.round(picture, ui.px(10));
            form.custom(picture);
            picture.getLayoutParams().height = ui.px(180);
            note.setText(String.format(java.util.Locale.ROOT, "0 – %.1f kHz", graph.optInt("rate") / 2000f));
        }, () -> note.setText(tr("track_spectrum.decode_failed")));
    }

    static void copy(MainActivity app, String text) {
        app.getSystemService(ClipboardManager.class).setPrimaryClip(ClipData.newPlainText("Pawse", text));
        // Newer versions show that themselves.
        if (android.os.Build.VERSION.SDK_INT < 33) app.say(tr("copied_to_clipboard"));
    }

    /** Time to the right, pitch upwards, from the background to the accent colour to its light. */
    private static Bitmap paint(JSONObject graph) {
        int slices = Math.max(1, graph.optInt("slices")), bands = Math.max(1, graph.optInt("bands"));
        String cells = graph.optString("cells");
        int[] colors = new int[slices * bands];
        int low = Theme.color(Theme.SURFACE), high = Theme.color(Theme.ACCENT);
        int top = Theme.dark ? Color.WHITE : Color.BLACK;
        for (int slice = 0; slice < slices; slice++) {
            for (int band = 0; band < bands; band++) {
                int at = 2 * (slice * bands + band);
                if (at + 2 > cells.length()) continue;
                float strength = Integer.parseInt(cells.substring(at, at + 2), 16) / 255f;
                colors[(bands - 1 - band) * slices + slice] = strength < 0.75f
                        ? Theme.mix(low, high, strength / 0.75f) : Theme.mix(high, top, (strength - 0.75f) * 1.6f);
            }
        }
        return Bitmap.createBitmap(colors, slices, bands, Bitmap.Config.ARGB_8888);
    }
}
