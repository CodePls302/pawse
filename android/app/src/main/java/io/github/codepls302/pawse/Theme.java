package io.github.codepls302.pawse;

import android.content.Context;
import android.content.res.Configuration;
import android.graphics.Bitmap;
import android.graphics.Color;

/**
 * The colours in use. Desktop Pawse's defaults, or, like its adaptive theme, the same
 * lightness steps tinted with the hue of the cover that is playing.
 */
final class Theme {
    static boolean dark;
    static int background, surface, line, text, muted, accent, onAccent;

    static final int BACKGROUND = 0, SURFACE = 1, TEXT = 2, MUTED = 3, ACCENT = 4;

    private Theme() {}

    static int color(int role) {
        return switch (role) {
            case BACKGROUND -> background;
            case SURFACE -> surface;
            case TEXT -> text;
            case MUTED -> muted;
            default -> accent;
        };
    }

    static void apply(Context context, Settings settings, Bitmap cover) {
        int choice = settings.number("theme");
        int night = context.getResources().getConfiguration().uiMode & Configuration.UI_MODE_NIGHT_MASK;
        dark = choice == Settings.THEME_DARK
                || choice == Settings.THEME_SYSTEM && night == Configuration.UI_MODE_NIGHT_YES;

        double[] tint = cover == null ? new double[2] : tint(cover);
        double hue = tint[0], strength = tint[1];
        if (dark) {
            background = oklch(0.15 + 0.02 * strength, 0.022 * strength, hue);
            surface = oklch(0.215 + 0.02 * strength, 0.026 * strength, hue);
            line = oklch(0.29 + 0.02 * strength, 0.026 * strength, hue);
            text = oklch(0.97, 0.012 * strength, hue);
            muted = oklch(0.70, 0.032 * strength, hue);
            accent = strength == 0 ? text : oklch(0.78, 0.13 * strength, hue);
            onAccent = oklch(0.2, 0.02 * strength, hue);
        } else {
            background = oklch(1 - 0.03 * strength, 0.012 * strength, hue);
            surface = oklch(0.965 - 0.03 * strength, 0.016 * strength, hue);
            line = oklch(0.915 - 0.03 * strength, 0.018 * strength, hue);
            text = oklch(0.2, 0.022 * strength, hue);
            muted = oklch(0.5, 0.03 * strength, hue);
            accent = strength == 0 ? text : oklch(0.52, 0.15 * strength, hue);
            onAccent = oklch(0.985, 0.01 * strength, hue);
        }
    }

    static int faded(int color, int alpha) {
        return color & 0xffffff | alpha << 24;
    }

    /** Hue in radians, and how much colour there is to speak of, 0 to 1. */
    private static double[] tint(Bitmap cover) {
        Bitmap small = Bitmap.createScaledBitmap(cover, 16, 16, true);
        double a = 0, b = 0, weight = 0;
        for (int y = 0; y < 16; y++) {
            for (int x = 0; x < 16; x++) {
                double[] lab = oklab(small.getPixel(x, y));
                double chroma = Math.hypot(lab[1], lab[2]);
                // Vivid pixels decide; averaging evenly turns most covers brown.
                a += lab[1] * chroma;
                b += lab[2] * chroma;
                weight += chroma;
            }
        }
        double chroma = weight == 0 ? 0 : Math.hypot(a, b) / weight;
        return new double[] {Math.atan2(b, a), Math.min(1, Math.max(0, (chroma - 0.015) / 0.05))};
    }

    private static double linear(int channel) {
        double value = channel / 255.0;
        return value <= 0.04045 ? value / 12.92 : Math.pow((value + 0.055) / 1.055, 2.4);
    }

    private static double[] oklab(int color) {
        double r = linear(Color.red(color)), g = linear(Color.green(color)), b = linear(Color.blue(color));
        double l = Math.cbrt(0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b);
        double m = Math.cbrt(0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b);
        double s = Math.cbrt(0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b);
        return new double[] {
            0.2104542553 * l + 0.7936177850 * m - 0.0040720468 * s,
            1.9779984951 * l - 2.4285922050 * m + 0.4505937099 * s,
            0.0259040371 * l + 0.7827717662 * m - 0.8086757660 * s,
        };
    }

    private static int oklch(double lightness, double chroma, double hue) {
        double a = chroma * Math.cos(hue), b = chroma * Math.sin(hue);
        double l = Math.pow(lightness + 0.3963377774 * a + 0.2158037573 * b, 3);
        double m = Math.pow(lightness - 0.1055613458 * a - 0.0638541728 * b, 3);
        double s = Math.pow(lightness - 0.0894841775 * a - 1.2914855480 * b, 3);
        return Color.rgb(
                encoded(4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s),
                encoded(-1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s),
                encoded(-0.0041960863 * l - 0.7034186147 * m + 1.7076147010 * s));
    }

    private static int encoded(double linear) {
        double value = linear <= 0.0031308 ? 12.92 * linear : 1.055 * Math.pow(linear, 1 / 2.4) - 0.055;
        return (int) Math.round(255 * Math.min(1, Math.max(0, value)));
    }
}
