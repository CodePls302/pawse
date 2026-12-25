package io.github.codepls302.pawse;

/** One list row, as {@code rows.rs} encodes it. */
final class Row {
    static final char TRACK = 't', ALBUM = 'a', ARTIST = 'r', PLAYLIST = 'p', GENRE = 'g', GROUP = 'f', HEADER = 'h';

    /** Flags. */
    static final char GONE = 'u', PINNED = 'p', FROM_FILE = 'f', FOLDED = 'c', LIKE = 'l', STYLED = 's', CHOSEN = 'x', CUE = 'q', REMOTE = 'r';

    private static final long[] NONE = {};

    final char kind;
    final long id;
    /** None, one, or up to four that make a mosaic. */
    final long[] covers;
    final String title, detail, lead, trail, flags, key;

    private Row(String[] fields) {
        kind = fields[0].charAt(0);
        id = Long.parseLong(fields[1]);
        covers = covers(fields[2]);
        title = fields[3];
        detail = fields[4];
        lead = fields[5];
        trail = fields[6];
        flags = fields[7];
        key = fields[8];
    }

    static long[] covers(String joined) {
        if (joined.isEmpty()) return NONE;
        String[] ids = joined.split(",");
        long[] covers = new long[ids.length];
        for (int i = 0; i < ids.length; i++) covers[i] = Long.parseLong(ids[i]);
        return covers;
    }

    static Row parse(String encoded) {
        return encoded == null ? null : new Row(encoded.split("\u001f", -1));
    }

    static Row at(long list, int index) {
        return parse(Native.row(list, index));
    }

    /** The first cover, or 0. */
    long cover() {
        return covers.length == 0 ? 0 : covers[0];
    }

    boolean is(char flag) {
        return flags.indexOf(flag) >= 0;
    }

    /** The view listing what is inside this row. */
    int inside() {
        return switch (kind) {
            case ALBUM -> Native.ALBUM;
            case ARTIST -> Native.ARTIST;
            case GENRE -> Native.GENRE;
            default -> Native.PLAYLIST;
        };
    }
}
