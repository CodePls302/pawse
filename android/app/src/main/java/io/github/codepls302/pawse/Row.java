package io.github.codepls302.pawse;

/** One list row, as {@code rows.rs} encodes it. */
final class Row {
    static final char TRACK = 't', ALBUM = 'a', ARTIST = 'r', PLAYLIST = 'p', LIKED = 'l', HEADER = 'h';

    final char kind;
    final long id;
    final long cover;
    final String title;
    final String detail;
    final String lead;
    final String trail;

    private Row(String[] fields) {
        kind = fields[0].charAt(0);
        id = Long.parseLong(fields[1]);
        cover = Long.parseLong(fields[2]);
        title = fields[3];
        detail = fields[4];
        lead = fields[5];
        trail = fields[6];
    }

    static Row parse(String encoded) {
        return encoded == null ? null : new Row(encoded.split("\u001f", -1));
    }

    static Row at(long list, int index) {
        return parse(Native.row(list, index));
    }

    /** The view listing what is inside this row. */
    int inside() {
        return switch (kind) {
            case ALBUM -> Native.ALBUM;
            case ARTIST -> Native.ARTIST;
            case LIKED -> Native.LIKED;
            default -> Native.PLAYLIST;
        };
    }
}
