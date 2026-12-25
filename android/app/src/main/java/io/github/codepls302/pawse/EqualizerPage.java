package io.github.codepls302.pawse;

import static io.github.codepls302.pawse.Words.tr;

import android.annotation.SuppressLint;
import android.graphics.Canvas;
import android.graphics.DashPathEffect;
import android.graphics.Paint;
import android.graphics.Path;
import android.view.MotionEvent;
import android.view.View;
import android.view.ViewConfiguration;
import android.widget.LinearLayout;
import android.widget.Switch;
import android.widget.TextView;

import org.json.JSONArray;
import org.json.JSONObject;

import java.util.ArrayList;
import java.util.List;
import java.util.Locale;

/** The desktop's parametric equalizer: bands to drag about on the curve they make together. */
final class EqualizerPage extends Page {
    private static final double LOW = 20, HIGH = 20_000, MAX_GAIN = 30, MIN_Q = 0.1, MAX_Q = 20;
    private static final int MAX_BANDS = 32, POINTS = 200;
    private static final String[] KINDS = {"peak", "low_shelf", "high_shelf", "low_pass", "high_pass"};
    private static final String[] KIND_NAMES = {"Peak", "Low shelf", "High shelf", "Low pass", "High pass"};

    private final Settings settings;
    private final Form form;
    private final Curve curve;
    private final TextView preamp, profile;
    private final LinearLayout editor;
    private final List<JSONObject> bands;
    private TextView chosenNumbers;
    private int chosen = -1;
    private final Switch enabled;
    private int asked;

    EqualizerPage(MainActivity app) {
        super(app);
        settings = player.settings;
        title = tr("equalizer.title");
        bands = Json.objects(settings.object("equalizer").optJSONArray("bands"));
        form = new Form(app);
        view = form.view;
        enabled = form.toggle(tr("equalizer.enable"), null, settings.object("equalizer").optBoolean("enabled"),
                on -> settings.set("equalizer", "enabled", on));
        curve = form.custom(new Curve());
        curve.getLayoutParams().height = ui.px(230);
        preamp = form.note("");
        editor = form.custom(ui.column());
        form.buttons(ui.button(tr("equalizer.add_band"), true, v -> add(1000, 0)),
                ui.button(tr("equalizer.clear"), false, v -> {
                    bands.clear();
                    chosen = -1;
                    changed(true);
                }));
        form.action(tr("equalizer.headphones"), "AutoEq", () -> app.open(FindPage.headphones(app, this::take)));
        profile = form.action(tr("android.profiles"), "", this::profiles);
        form.action(tr("equalizer.import"), "Equalizer APO", () -> app.files().readText("*/*", read ->
                app.call("eq.import", Json.of("name", read[0], "text", read[1]), answer ->
                        take((JSONArray) answer, read[0].replaceFirst("\\.[^.]*$", "")))));
        form.action(tr("equalizer.export"), "Equalizer APO", () -> app.call("eq.export", Json.of(), text ->
                app.files().writeText("text/plain", "equalizer.txt", text.toString())));
        showProfile();
        fillEditor();
        ask();
    }

    private void showProfile() {
        String name = Json.text(settings.object("equalizer"), "profile");
        profile.setText(name.isEmpty() ? tr("equalizer.no_profile") : name);
    }

    private void take(JSONArray next, String name) {
        bands.clear();
        bands.addAll(Json.objects(next));
        chosen = -1;
        settings.set("equalizer", "profile", name);
        settings.set("equalizer", "enabled", true);
        enabled.setChecked(true);
        changed(true);
        showProfile();
    }

    /** The bands are what plays from now on. */
    private void changed(boolean several) {
        settings.set("equalizer", "bands", new JSONArray(bands));
        if (several) fillEditor();
        else if (chosen >= 0 && chosenNumbers != null) chosenNumbers.setText(describe(bands.get(chosen)));
        curve.invalidate();
        ask();
    }

    /** One question at a time; while a finger moves the answers would pile up. */
    private void ask() {
        if (++asked > 1) return;
        app.call("eq.curve", Json.of("points", POINTS), answer -> {
            boolean again = asked > 1;
            asked = 0;
            JSONObject response = (JSONObject) answer;
            JSONArray values = response.optJSONArray("curve");
            for (int i = 0; i < POINTS; i++) curve.values[i] = (float) values.optDouble(i);
            curve.invalidate();
            double db = response.optDouble("preamp");
            preamp.setText(tr("equalizer.preamp_t", number(db, 1)) + "\n" + tr("equalizer.preamp_tip"));
            if (again) ask();
        });
    }

    private static String number(double value, int digits) {
        return String.format(Locale.getDefault(), "%." + digits + "f", value);
    }

    private void add(double hz, double gain) {
        if (bands.size() >= MAX_BANDS) return;
        bands.add(Json.of("kind", "peak", "freq", hz, "gain", gain, "q", 1.0, "enabled", true));
        chosen = bands.size() - 1;
        settings.set("equalizer", "enabled", true);
        changed(true);
    }

    // The chosen band, in numbers.

    private void fillEditor() {
        editor.removeAllViews();
        if (bands.isEmpty()) {
            editor.addView(ui.prose(tr("android.no_bands"), 14, Theme.MUTED));
            return;
        }
        for (int i = 0; i < bands.size(); i++) {
            int at = i;
            JSONObject band = bands.get(i);
            LinearLayout row = ui.row();
            row.setMinimumHeight(ui.px(46));
            row.addView(ui.text(kind(band), 15, i == chosen ? Theme.ACCENT : Theme.TEXT, i == chosen), ui.rest());
            TextView numbers = ui.text(describe(band), 13, Theme.MUTED, false);
            if (i == chosen) chosenNumbers = numbers;
            row.addView(numbers);
            row.addView(ui.icon(R.drawable.close, tr("equalizer.remove_band"), Theme.MUTED, v -> {
                bands.remove(at);
                chosen = -1;
                changed(true);
            }), ui.size(ui.px(44), ui.px(44)));
            Ui.pressable(row, v -> {
                chosen = chosen == at ? -1 : at;
                fillEditor();
                curve.invalidate();
            });
            editor.addView(row);
            if (i == chosen) addSliders(band);
        }
    }

    private static String kind(JSONObject band) {
        for (int i = 0; i < KINDS.length; i++) if (KINDS[i].equals(band.optString("kind"))) return KIND_NAMES[i];
        return "";
    }

    private static boolean hasGain(JSONObject band) {
        return !band.optString("kind").endsWith("_pass");
    }

    private static String describe(JSONObject band) {
        double hz = band.optDouble("freq");
        String text = hz < 1000 ? Math.round(hz) + " Hz" : number(hz / 1000, 1) + " kHz";
        if (hasGain(band)) text += "  " + (band.optDouble("gain") > 0 ? "+" : "") + number(band.optDouble("gain"), 1) + " dB";
        return text + "  Q " + number(band.optDouble("q"), 2);
    }

    private void addSliders(JSONObject band) {
        Form inner = new Form(app);
        inner.choice(tr("equalizer.column_type"), null, KINDS, KIND_NAMES, band.optString("kind"), kind -> {
            Json.put(band, "kind", kind);
            changed(true);
        });
        slider(inner, tr("equalizer.column_freq"), band, "freq", LOW, HIGH, 0);
        if (hasGain(band)) {
            inner.slider(tr("equalizer.column_gain"), null, -(float) MAX_GAIN, (float) MAX_GAIN, 0.1f,
                    (float) band.optDouble("gain"), value -> number(value, 1), value -> {
                        Json.put(band, "gain", Math.round(value * 10) / 10.0);
                        changed(false);
                    });
        }
        slider(inner, "Q", band, "q", MIN_Q, MAX_Q, 2);
        inner.toggle(tr("scrobble_enabled"), null, band.optBoolean("enabled", true), on -> {
            Json.put(band, "enabled", on);
            changed(false);
        });
        inner.view.removeAllViews();
        inner.column.setPadding(0, 0, 0, 0);
        editor.addView(inner.column);
    }

    /** For what the ear measures in steps of the same ratio. */
    private void slider(Form form, String name, JSONObject band, String key, double low, double high, int digits) {
        double span = Math.log(high / low);
        form.slider(name, null, 0, 1, 0.002f, (float) (Math.log(band.optDouble(key) / low) / span),
                share -> number(low * Math.exp(span * share), digits), share -> {
                    double scale = Math.pow(10, digits);
                    Json.put(band, key, Math.round(low * Math.exp(span * share) * scale) / scale);
                    changed(false);
                });
    }

    // Saved ones.

    private void profiles() {
        app.call("eq.profiles", Json.of(), answer -> {
            List<String> names = Json.texts((JSONArray) answer);
            Sheet sheet = new Sheet(app, tr("android.profiles"), names.isEmpty() ? tr("equalizer.no_profiles") : null);
            String now = Json.text(settings.object("equalizer"), "profile");
            for (String name : names) {
                sheet.pick(name, name.equals(now), () -> app.call("eq.load", Json.of("name", name),
                        bands -> take((JSONArray) bands, name)));
            }
            sheet.item(R.drawable.plus, tr("equalizer.save_as"), () -> Sheet.askText(app, tr("equalizer.save_title"),
                    tr("equalizer.name_placeholder"), now, tr("equalizer.save"), name -> save(name, names)));
            if (names.contains(now)) {
                sheet.danger(R.drawable.trash, tr("equalizer.delete_profile_t", now), () -> Sheet.ask(app,
                        tr("equalizer.delete_title_t", now), null, tr("delete"),
                        () -> app.call("eq.delete", Json.of("name", now), done -> {
                            settings.set("equalizer", "profile", null);
                            showProfile();
                        })));
            }
            sheet.show();
        });
    }

    private void save(String name, List<String> names) {
        Runnable write = () -> app.call("eq.save", Json.of("name", name), kept -> {
            settings.set("equalizer", "profile", kept);
            showProfile();
        });
        boolean taken = names.stream().anyMatch(name::equalsIgnoreCase);
        if (taken) Sheet.ask(app, name, tr("android.replace_profile"), tr("equalizer.save"), write);
        else write.run();
    }

    // The curve.

    private final class Curve extends View {
        private static final int REACH = 48;
        private static final int[] GRID = {50, 100, 200, 500, 1000, 2000, 5000, 10_000};
        final float[] values = new float[POINTS];
        private final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final Path path = new Path();
        private final DashPathEffect dashes = new DashPathEffect(new float[] {3 * ui.dp, 3 * ui.dp}, 0);
        private float downX, downY;
        private boolean moved, onBand;

        Curve() {
            super(app);
            setContentDescription(tr("equalizer.title"));
        }

        /** The scale goes as far as the curve needs, in steps. */
        private double range() {
            double most = 6;
            for (float value : values) most = Math.max(most, Math.abs(value));
            for (JSONObject band : bands) if (hasGain(band)) most = Math.max(most, Math.abs(band.optDouble("gain")));
            return moved ? held : Math.min(36, Math.ceil(most * 1.15 / 6) * 6);
        }

        private double held = 12;

        private float x(double hz) {
            return (float) (getWidth() * Math.log(hz / LOW) / Math.log(HIGH / LOW));
        }

        private float y(double db) {
            float room = getHeight() - 18 * ui.dp;
            return (float) (room / 2 * (1 - db / range()));
        }

        @Override
        protected void onDraw(Canvas canvas) {
            int muted = Theme.color(Theme.MUTED), accent = Theme.color(Theme.ACCENT);
            float width = getWidth(), bottom = getHeight() - 18 * ui.dp;
            paint.setStyle(Paint.Style.FILL);
            paint.setTypeface(Ui.plain);
            paint.setTextSize(10 * ui.dp);
            paint.setStrokeWidth(ui.dp);
            for (int hz : GRID) {
                paint.setColor(Theme.faded(muted, 40));
                canvas.drawLine(x(hz), 0, x(hz), bottom, paint);
                paint.setColor(muted);
                String label = hz < 1000 ? String.valueOf(hz) : hz / 1000 + "k";
                canvas.drawText(label, x(hz) - paint.measureText(label) / 2, getHeight() - 4 * ui.dp, paint);
            }
            double range = range();
            for (int i = -2; i <= 2; i++) {
                double db = range * i / 3;
                paint.setColor(Theme.faded(muted, i == 0 ? 110 : 40));
                canvas.drawLine(0, y(db), width, y(db), paint);
                paint.setColor(muted);
                canvas.drawText((db > 0 ? "+" : "") + Math.round(db), 2 * ui.dp, y(db) - 2 * ui.dp, paint);
            }
            path.rewind();
            for (int i = 0; i < POINTS; i++) {
                float px = width * i / (POINTS - 1), py = Math.min(bottom, Math.max(0, y(values[i])));
                if (i == 0) path.moveTo(px, py);
                else path.lineTo(px, py);
            }
            paint.setStyle(Paint.Style.STROKE);
            paint.setStrokeWidth(2 * ui.dp);
            paint.setColor(accent);
            canvas.drawPath(path, paint);
            for (int i = 0; i < bands.size(); i++) {
                JSONObject band = bands.get(i);
                float bx = x(band.optDouble("freq")), by = y(hasGain(band) ? band.optDouble("gain") : 0);
                boolean on = band.optBoolean("enabled", true);
                if (i == chosen) {
                    paint.setPathEffect(dashes);
                    paint.setStrokeWidth(ui.dp);
                    canvas.drawLine(bx, 0, bx, bottom, paint);
                    paint.setPathEffect(null);
                }
                paint.setStyle(Paint.Style.FILL);
                paint.setColor(on ? accent : muted);
                canvas.drawCircle(bx, by, (i == chosen ? 10 : 7) * ui.dp, paint);
                paint.setColor(Theme.color(Theme.BACKGROUND));
                canvas.drawCircle(bx, by, (i == chosen ? 4 : 3) * ui.dp, paint);
                paint.setStyle(Paint.Style.STROKE);
                paint.setColor(accent);
            }
        }

        /** Drag a point, or tap an empty place to put one there. */
        @SuppressLint("ClickableViewAccessibility") // The sliders below do the same.
        @Override
        public boolean onTouchEvent(MotionEvent event) {
            switch (event.getAction()) {
                case MotionEvent.ACTION_DOWN -> {
                    downX = event.getX();
                    downY = event.getY();
                    held = range();
                    onBand = false;
                    float nearest = REACH * ui.dp / 2;
                    for (int i = 0; i < bands.size(); i++) {
                        JSONObject band = bands.get(i);
                        float away = (float) Math.hypot(x(band.optDouble("freq")) - downX,
                                y(hasGain(band) ? band.optDouble("gain") : 0) - downY);
                        if (away > nearest) continue;
                        nearest = away;
                        chosen = i;
                        onBand = true;
                    }
                    if (onBand) {
                        getParent().requestDisallowInterceptTouchEvent(true);
                        fillEditor();
                        invalidate();
                    }
                }
                case MotionEvent.ACTION_MOVE -> {
                    int slop = ViewConfiguration.get(getContext()).getScaledTouchSlop();
                    if (!onBand || !moved && Math.hypot(event.getX() - downX, event.getY() - downY) < slop) return true;
                    moved = true;
                    JSONObject band = bands.get(chosen);
                    double share = Math.min(1, Math.max(0, event.getX() / getWidth()));
                    Json.put(band, "freq", (double) Math.round(LOW * Math.pow(HIGH / LOW, share)));
                    if (hasGain(band)) {
                        double room = getHeight() - 18 * ui.dp;
                        double gain = held * (1 - 2 * event.getY() / room);
                        gain = Math.min(MAX_GAIN, Math.max(-MAX_GAIN, Math.min(held, Math.max(-held, gain))));
                        Json.put(band, "gain", Math.round(gain * 10) / 10.0);
                    }
                    changed(false);
                }
                case MotionEvent.ACTION_UP -> {
                    if (moved) {
                        moved = false;
                        fillEditor();
                    } else if (!onBand && Math.hypot(event.getX() - downX, event.getY() - downY) < 12 * ui.dp) {
                        double hz = LOW * Math.pow(HIGH / LOW, Math.min(1, Math.max(0, downX / getWidth())));
                        double gain = held * (1 - 2 * downY / (getHeight() - 18 * ui.dp));
                        add(Math.round(hz), Math.round(gain * 10) / 10.0);
                    }
                    invalidate();
                }
                default -> moved = false;
            }
            return true;
        }
    }
}
