package io.github.codepls302.pawse;

import static io.github.codepls302.pawse.Words.tr;

import android.app.Dialog;
import android.view.Gravity;
import android.view.View;
import android.view.Window;
import android.view.WindowManager;
import android.view.inputmethod.EditorInfo;
import android.widget.EditText;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;

import java.util.function.Consumer;

/**
 * What comes up from the bottom edge: a menu, a choice, a question. In the app's own colours,
 * which Android's dialogs and popup menus cannot take on.
 */
final class Sheet {
    private static final int MAX_WIDTH = 560;

    private final MainActivity app;
    private final Ui ui;
    final Dialog dialog;
    final LinearLayout column;

    Sheet(MainActivity app, CharSequence title, CharSequence detail) {
        this.app = app;
        ui = app.ui;
        dialog = new Dialog(app, R.style.Sheet);
        column = ui.column();
        column.setPadding(0, ui.px(10), 0, ui.px(14));
        if (title != null && title.length() > 0) {
            TextView name = ui.text(title, 18, Theme.ON_POPOVER, true);
            name.setMaxLines(3);
            name.setPadding(ui.px(20), ui.px(10), ui.px(20), 0);
            column.addView(name);
        }
        if (detail != null && detail.length() > 0) {
            TextView more = ui.prose(detail, 14, Theme.MUTED);
            more.setPadding(ui.px(20), ui.px(4), ui.px(20), 0);
            column.addView(more);
        }
        if (column.getChildCount() > 0) column.addView(new View(app), ui.size(1, ui.px(8)));
    }

    Sheet(MainActivity app, CharSequence title) {
        this(app, title, null);
    }

    Sheet item(int icon, String label, Runnable run) {
        return item(icon, label, Theme.ON_POPOVER, run);
    }

    Sheet danger(int icon, String label, Runnable run) {
        return item(icon, label, Theme.DANGER, run);
    }

    private Sheet item(int icon, String label, int role, Runnable run) {
        TextView name = ui.text(label, 16, role, false);
        name.setMaxLines(2);
        LinearLayout row = ui.row();
        row.setPadding(ui.px(20), ui.px(4), ui.px(20), ui.px(4));
        row.setMinimumHeight(ui.px(50));
        if (icon != 0) {
            ImageView image = Ui.colored(new ImageView(app), role == Theme.DANGER ? role : Theme.MUTED);
            image.setImageResource(icon);
            LinearLayout.LayoutParams square = ui.size(ui.px(22), ui.px(22));
            square.rightMargin = ui.px(18);
            row.addView(image, square);
        }
        row.addView(name, ui.rest());
        Ui.pressable(row, v -> {
            dialog.dismiss();
            run.run();
        });
        column.addView(row);
        return this;
    }

    /** One of several, of which one is in force. */
    Sheet pick(String label, boolean on, Runnable run) {
        item(0, label, on ? Theme.ACCENT : Theme.ON_POPOVER, run);
        LinearLayout row = (LinearLayout) column.getChildAt(column.getChildCount() - 1);
        row.setSelected(on);
        if (on) {
            ImageView check = Ui.colored(new ImageView(app), Theme.ACCENT);
            check.setImageResource(R.drawable.check);
            row.addView(check, ui.size(ui.px(22), ui.px(22)));
        }
        return this;
    }

    Sheet section(String name) {
        TextView view = ui.text(name, 13, Theme.MUTED, true);
        view.setPadding(ui.px(20), ui.px(14), ui.px(20), ui.px(4));
        column.addView(view);
        return this;
    }

    Sheet add(View view) {
        LinearLayout.LayoutParams params = ui.size(Ui.MATCH, Ui.WRAP);
        params.setMargins(ui.px(20), ui.px(4), ui.px(20), ui.px(4));
        column.addView(view, params);
        return this;
    }

    /** Two buttons at the end; the first only closes. */
    Sheet buttons(String cancel, String done, Runnable run) {
        TextView no = ui.button(cancel, false, v -> dialog.dismiss());
        TextView yes = ui.button(done, true, v -> {
            dialog.dismiss();
            run.run();
        });
        LinearLayout.LayoutParams first = ui.rest(), second = ui.rest();
        second.leftMargin = ui.px(10);
        LinearLayout row = ui.row();
        row.addView(no, first);
        row.addView(yes, second);
        column.addView(new View(app), ui.size(1, ui.px(8)));
        return add(row);
    }

    void show() {
        ScrollView scroll = new ScrollView(app);
        scroll.addView(column);
        float round = 22 * ui.dp;
        android.graphics.drawable.GradientDrawable shape =
                Ui.shape(0, Theme.color(Theme.POPOVER) | 0xff000000, 0);
        shape.setCornerRadii(new float[] {round, round, round, round, 0, 0, 0, 0});
        scroll.setBackground(shape);
        scroll.setClipToOutline(true);
        dialog.setContentView(scroll);
        Window window = dialog.getWindow();
        int width = app.getResources().getDisplayMetrics().widthPixels;
        window.setLayout(Math.min(width, ui.px(MAX_WIDTH)), WindowManager.LayoutParams.WRAP_CONTENT);
        window.setGravity(Gravity.BOTTOM);
        window.setNavigationBarColor(Theme.color(Theme.POPOVER) | 0xff000000);
        app.watch(dialog);
        dialog.show();
    }

    /** Yes or no. */
    static void ask(MainActivity app, String title, String detail, String yes, Runnable run) {
        new Sheet(app, title, detail).buttons(tr("cancel"), yes, run).show();
    }

    /** Only to be read. */
    static void tell(MainActivity app, String title, String detail) {
        Sheet sheet = new Sheet(app, title, detail);
        sheet.add(app.ui.button(tr("close_window"), true, v -> sheet.dialog.dismiss())).show();
    }

    static void askText(MainActivity app, String title, String hint, String value, String done, Consumer<String> use) {
        Sheet sheet = new Sheet(app, title);
        EditText field = app.ui.field(hint, value);
        field.setSingleLine();
        field.setSelectAllOnFocus(true);
        field.setImeOptions(EditorInfo.IME_ACTION_DONE);
        Runnable finish = () -> {
            String entered = field.getText().toString().trim();
            if (!entered.isEmpty()) use.accept(entered);
        };
        field.setOnEditorActionListener((view, action, event) -> {
            sheet.dialog.dismiss();
            finish.run();
            return true;
        });
        sheet.add(field).buttons(tr("cancel"), done, finish);
        sheet.dialog.getWindow().setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_STATE_VISIBLE
                | WindowManager.LayoutParams.SOFT_INPUT_ADJUST_RESIZE);
        sheet.show();
        field.requestFocus();
    }
}
