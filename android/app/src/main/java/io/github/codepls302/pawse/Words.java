package io.github.codepls302.pawse;

import java.util.HashMap;
import java.util.Map;

/** The interface's strings, which the {@code i18n} crate has for both apps. Main thread. */
final class Words {
    private static final Map<String, String> KNOWN = new HashMap<>();

    private Words() {}

    /** After a change of language. */
    static void forget() {
        KNOWN.clear();
    }

    /** By the desktop's name for it. A test looks up every name used with this method. */
    static String tr(String name) {
        return KNOWN.computeIfAbsent(name, Native::text);
    }

    /** With every {@code {}} filled in, in order. */
    static String tr(String name, Object... values) {
        String text = tr(name);
        for (Object value : values) {
            int at = text.indexOf("{}");
            if (at >= 0) text = text.substring(0, at) + value + text.substring(at + 2);
        }
        return text;
    }
}
