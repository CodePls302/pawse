package io.github.codepls302.pawse;

import static io.github.codepls302.pawse.Words.tr;

import android.content.Context;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.view.View;
import android.widget.LinearLayout;

import org.json.JSONArray;
import org.json.JSONObject;

import java.util.function.Consumer;

/** Every theme with its colours. For the app, or for one playlist. */
final class ThemePage extends Page {
    static final String LIGHT = "Default Light", DARK = "Default Dark";

    private final Consumer<String> chosen;
    private final Form form;

    /** Without {@code chosen} it changes the app's own theme. {@code now} may be null for none. */
    ThemePage(MainActivity app, String now, Consumer<String> chosen) {
        super(app);
        this.chosen = chosen;
        title = tr("theme");
        form = new Form(app);
        view = form.view;
        String current = chosen == null ? player.settings.text("theme") : now;
        if (chosen != null) row(tr("playlist.appearance_app_default"), null, current == null, null);
        row(name("system"), "system", "system".equals(current), null);
        row(name(LIGHT), LIGHT, LIGHT.equals(current), new int[] {0xffffffff, 0xff0a0a0a, 0xff171717, 0xffe5e5e5});
        row(name(DARK), DARK, DARK.equals(current), new int[] {0xff0a0a0a, 0xfffafafa, 0xfffafafa, 0xff262626});
        app.call("themes", Json.of(), answer -> {
            for (JSONObject theme : Json.objects((JSONArray) answer)) {
                JSONArray list = theme.optJSONArray("colors");
                int[] colors = new int[list.length()];
                for (int i = 0; i < colors.length; i++) colors[i] = list.optInt(i);
                String name = theme.optString("name");
                row(name, name, name.equals(current), colors);
            }
        });
    }

    static String name(String key) {
        return switch (key) {
            case "system" -> tr("system");
            case LIGHT -> tr("android.light");
            case DARK -> tr("android.dark");
            default -> key;
        };
    }

    private void row(String name, String key, boolean on, int[] colors) {
        LinearLayout row = ui.row();
        row.setPadding(ui.px(20), 0, ui.px(20), 0);
        row.setMinimumHeight(ui.px(54));
        row.addView(ui.text(name, 16, on ? Theme.ACCENT : Theme.TEXT, on), ui.rest());
        if (colors != null) row.addView(new Swatch(app, colors), ui.size(ui.px(84), ui.px(28)));
        row.setSelected(on);
        Ui.pressable(row, v -> {
            if (chosen == null) {
                player.settings.set("theme", key);
                app.settingChanged("theme");
            } else {
                chosen.accept(key);
            }
            app.close(this);
        });
        form.column.addView(row);
    }

    /** Background, text, accent and quiet surface. */
    private static final class Swatch extends View {
        private final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final int[] colors;

        Swatch(Context context, int[] colors) {
            super(context);
            this.colors = colors;
        }

        @Override
        protected void onDraw(Canvas canvas) {
            float height = getHeight(), line = height / 28;
            paint.setStyle(Paint.Style.FILL);
            paint.setColor(colors[0]);
            canvas.drawRoundRect(line, line, getWidth() - line, height - line, height / 2, height / 2, paint);
            for (int i = 1; i < 4; i++) {
                paint.setColor(colors[i]);
                canvas.drawCircle(getWidth() * i / 4f, height / 2, height * 0.22f, paint);
            }
            paint.setStyle(Paint.Style.STROKE);
            paint.setStrokeWidth(line);
            paint.setColor(Theme.color(Theme.LINE));
            canvas.drawRoundRect(line, line, getWidth() - line, height - line, height / 2, height / 2, paint);
        }
    }
}
