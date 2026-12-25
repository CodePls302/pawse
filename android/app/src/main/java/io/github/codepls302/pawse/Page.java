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

    /** The native side did something nobody here waited for; {@code events.rs} has the names. */
    void changed(String what) {}

    /** The window has another size. */
    void resized() {}

    /** The colours or the spectrum's place are others. The views have been repainted. */
    void styled() {}

    /** On screen, for the first time or again. */
    void shown() {}

    /** Off screen, also because the app is. */
    void hidden() {}

    void closed() {}

    /** One of the settings has another value. */
    void settingChanged(String key) {}

    /** The keyboard asks for the row above (-1) or below (1). False if there are no rows. */
    boolean step(int by) {
        return false;
    }

    /** Back was asked for. True if the page did something else than close. */
    boolean back() {
        return false;
    }

    /** Whether the app's own bars go away for this page. */
    boolean bare() {
        return false;
    }
}
