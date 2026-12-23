package io.github.codepls302.pawse;

import android.view.View;
import android.widget.LinearLayout;

/** One screen of the app, on a stack in {@link MainActivity}. */
abstract class Page {
    final MainActivity app;
    final Ui ui;
    final Player player;
    String title = "";
    View view;

    Page(MainActivity app) {
        this.app = app;
        ui = app.ui;
        player = app.player;
    }

    /** Fill the end of the top bar. */
    void actions(LinearLayout bar) {}

    /** The track, the play state or the queue changed. */
    void playerChanged() {}

    /** The library changed. */
    void reload() {}

    /** The window has another size. */
    void resized() {}

    /** On screen, for the first time or again. */
    void shown() {}

    void closed() {}
}
