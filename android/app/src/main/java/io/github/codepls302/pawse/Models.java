package io.github.codepls302.pawse;

import static io.github.codepls302.pawse.Words.tr;

import android.net.ConnectivityManager;

/** The files that something needs that listens to music, which nobody downloads unasked. */
final class Models {
    private Models() {}

    static void ask(MainActivity app, String size, Runnable download) {
        String detail = tr("phone.model_ask_t", size);
        if (app.getSystemService(ConnectivityManager.class).isActiveNetworkMetered()) {
            detail += "\n\n" + tr("phone.model_metered");
        }
        Sheet.ask(app, tr("phone.model_download"), detail, tr("phone.model_download"), download);
    }
}
