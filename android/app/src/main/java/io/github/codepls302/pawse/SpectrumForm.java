package io.github.codepls302.pawse;

import static io.github.codepls302.pawse.Words.tr;

import java.util.function.BiConsumer;
import java.util.function.Function;

/** What can be chosen about the spectrum: for the app, or for one playlist over that. */
final class SpectrumForm {
    private final Form form;
    /** The value in force, as text; null where a playlist leaves it to the app. */
    private final Function<String, String> now;
    private final BiConsumer<String, Object> set;
    private final boolean own;

    SpectrumForm(Form form, boolean own, Function<String, String> now, BiConsumer<String, Object> set) {
        this.form = form;
        this.own = own;
        this.now = now;
        this.set = set;
    }

    private void choice(String key, String name, String detail, String[] values, String[] labels) {
        String current = now.apply(key);
        if (own) {
            // "Like the app" comes first.
            values = with("", values);
            labels = with(tr("playlist.appearance_app_default"), labels);
        }
        form.choice(name, detail, values, labels, current == null ? "" : current,
                value -> set.accept(key, value.isEmpty() ? null : value));
    }

    private static String[] with(String first, String[] rest) {
        String[] all = new String[rest.length + 1];
        all[0] = first;
        System.arraycopy(rest, 0, all, 1, rest.length);
        return all;
    }

    private void toggle(String key, String name, String detail) {
        if (own) {
            choice(key, name, detail, new String[] {"true", "false"}, new String[] {tr("android.on"), tr("spectrum.tilt_off")});
        } else {
            form.toggle(name, detail, Boolean.parseBoolean(now.apply(key)), on -> set.accept(key, on));
        }
    }

    void fill() {
        toggle("visible", tr("spectrum.show"), null);
        choice("style", tr("spectrum.style"), tr("spectrum.style_desc"), Menus.STYLES, Menus.styleNames());
        choice("color", tr("android.color"), null, Menus.COLORS, new String[] {
            tr("theme"), "White", "Cyan", "Pink", "Purple", "Red", "Orange", "Lime", "Rainbow",
        });
        choice("gain", tr("android.height"), null, new String[] {"low", "normal", "high"}, new String[] {
            tr("tools.ai_prompt_detail_low"), tr("tools.ai_prompt_detail_medium"), tr("tools.ai_prompt_detail_high"),
        });
        choice("tilt", tr("spectrum.tilt"), tr("spectrum.tilt_desc"), new String[] {"off", "gentle", "standard"},
                new String[] {tr("spectrum.tilt_off"), "3 dB", "4.5 dB"});
        choice("smoothing", tr("spectrum.smoothing"), tr("spectrum.smoothing_desc"),
                new String[] {"auto", "third", "sixth", "twelfth"},
                new String[] {tr("spectrum.smoothing_auto"), "1/3", "1/6", "1/12"});
        choice("frame_rate", tr("spectrum.frame_rate"), tr("spectrum.frame_rate_desc"),
                new String[] {"high_refresh", "smooth", "efficient"}, new String[] {"120", "60", "30"});
        form.section(tr("spectrum.backdrop"));
        toggle("backdrop", tr("spectrum.backdrop"), tr("spectrum.backdrop_desc"));
    }
}
