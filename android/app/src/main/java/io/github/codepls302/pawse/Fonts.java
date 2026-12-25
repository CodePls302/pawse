package io.github.codepls302.pawse;

import android.content.Context;
import android.graphics.Typeface;
import android.os.Build;

import java.io.File;

/**
 * The app's typeface. The desktop looks its fonts up on the system; Android has only its own
 * few, so the free ones of the desktop's list come along in the assets, and any other can be
 * picked as a file.
 */
final class Fonts {
    /** A setting's value, what it is called, and where it is: a family of the system or an asset. */
    record Font(String key, String name, String family, String asset) {}

    static final Font[] ALL = {
        new Font("system", null, "sans-serif", null),
        new Font("serif", "Serif", "serif", null),
        new Font("condensed", "Condensed", "sans-serif-condensed", null),
        new Font("monospace", "Monospace", "monospace", null),
        new Font("casual", "Casual", "casual", null),
        new Font("jet_brains_mono", "JetBrains Mono", null, "JetBrainsMono.ttf"),
        new Font("fira_code", "Fira Code", null, "FiraCode.ttf"),
        new Font("share_tech_mono", "Share Tech Mono", null, "ShareTechMono.ttf"),
        new Font("vt323", "VT323", null, "VT323.ttf"),
        new Font("orbitron", "Orbitron", null, "Orbitron.ttf"),
        new Font("space_mono", "Space Mono", null, "SpaceMono.ttf"),
        new Font("ibm_plex_mono", "IBM Plex Mono", null, "IBMPlexMono.ttf"),
        new Font("rajdhani", "Rajdhani", null, "Rajdhani.ttf"),
        new Font("major_mono", "Major Mono", null, "MajorMono.ttf"),
    };
    /** The one the listener picked. */
    static final String OWN = "file";

    private static String used = "";

    private Fonts() {}

    static File own(Context context) {
        return new File(context.getFilesDir(), "font");
    }

    static void apply(Context context, Settings settings) {
        Ui.textScale = switch (settings.text("font_scale")) {
            case "medium" -> 1.1f;
            case "large" -> 1.2f;
            default -> 1;
        };
        String key = settings.text("app_font");
        if (key.equals(used) && !key.equals(OWN)) return;
        used = key;
        Picture.forget();
        Typeface regular = load(context, key);
        if (regular == null) {
            Ui.plain = Typeface.DEFAULT;
            Ui.medium = Typeface.create("sans-serif-medium", Typeface.NORMAL);
        } else {
            Ui.plain = regular;
            // Synthesised where the font has no such weight.
            Ui.medium = Build.VERSION.SDK_INT >= 28
                    ? Typeface.create(regular, 600, false) : Typeface.create(regular, Typeface.BOLD);
        }
    }

    /** Null for the system's, also when a file is no font. */
    private static Typeface load(Context context, String key) {
        try {
            if (key.equals(OWN)) {
                Typeface own = Typeface.createFromFile(own(context));
                return own == Typeface.DEFAULT ? null : own;
            }
            for (Font font : ALL) {
                if (!font.key.equals(key) || key.equals("system")) continue;
                return font.asset == null ? Typeface.create(font.family, Typeface.NORMAL)
                        : Typeface.createFromAsset(context.getAssets(), "fonts/" + font.asset);
            }
        } catch (RuntimeException e) {
            // No such file, or not a font.
        }
        return null;
    }
}
