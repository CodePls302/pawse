package io.github.codepls302.pawse;

import android.annotation.SuppressLint;
import android.app.Activity;
import android.app.AlertDialog;
import android.content.Context;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.content.res.Configuration;
import android.database.ContentObserver;
import android.graphics.Bitmap;
import android.graphics.Insets;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.text.Editable;
import android.text.InputType;
import android.text.TextWatcher;
import android.view.ContextThemeWrapper;
import android.view.Gravity;
import android.view.Menu;
import android.view.View;
import android.view.WindowInsets;
import android.view.WindowInsetsController;
import android.view.inputmethod.EditorInfo;
import android.view.inputmethod.InputMethodManager;
import android.widget.EditText;
import android.widget.FrameLayout;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.PopupMenu;
import android.widget.TextView;
import android.widget.Toast;
import android.window.OnBackInvokedCallback;
import android.window.OnBackInvokedDispatcher;

import java.util.ArrayList;
import java.util.List;
import java.util.function.Consumer;

/** The window: a top bar, the page on top of the stack, and the mini player. */
public final class MainActivity extends Activity {
    private static final int[] TAB_ICONS = {
        R.drawable.albums, R.drawable.artists, R.drawable.notes, R.drawable.playlists,
    };
    private static final int[] TAB_VIEWS = {Native.ALBUMS, Native.ARTISTS, Native.TRACKS, Native.PLAYLISTS};
    private static final String[] TAB_NAMES = {"Albums", "Artists", "Tracks", "Playlists"};
    private static final String[] SORTS = {"Title", "Artist", "Album", "Date added"};
    private static final int RESCAN_DELAY_MS = 2000;

    /** One at a time, also across a recreated activity. Main thread only. */
    private static boolean scanning;
    @SuppressLint("StaticFieldLeak") // Only between onStart and onStop.
    private static MainActivity shown;

    Ui ui;
    Player player;
    private final Handler main = new Handler(Looper.getMainLooper());
    private final List<Page> pages = new ArrayList<>();
    private final Runnable playerChanged = this::playerChanged;
    private final Runnable progress = this::progress;
    private final Runnable rescan = () -> scan(false);
    private final ContentObserver observer = new ContentObserver(main) {
        @Override
        public void onChange(boolean self) {
            main.removeCallbacks(rescan);
            main.postDelayed(rescan, RESCAN_DELAY_MS);
        }
    };
    private LinearLayout root, bar, mini;
    private FrameLayout content;
    private TextView status, miniTitle, miniArtist;
    private ImageView miniCover, miniPlay;
    private View miniProgress;
    private Row playing;
    private Bitmap tint;
    private final long[] state = new long[8];
    private boolean visible, asked;
    private Object back;

    @Override
    protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        player = Player.get(this);
        ui = new Ui(this);
        Theme.apply(this, player.settings, null);
        root = Ui.colored(ui.column(), Theme.BACKGROUND);
        bar = ui.row();
        bar.setPadding(ui.px(6), 0, ui.px(6), 0);
        root.addView(bar, ui.size(Ui.MATCH, ui.px(56)));
        content = new FrameLayout(this);
        root.addView(content, new LinearLayout.LayoutParams(Ui.MATCH, 0, 1));
        status = ui.text("", 13, Theme.MUTED, false);
        status.setGravity(Gravity.CENTER);
        status.setPadding(0, ui.px(6), 0, ui.px(6));
        status.setVisibility(View.GONE);
        root.addView(status);
        root.addView(mini = miniPlayer());
        root.setOnApplyWindowInsetsListener((view, insets) -> {
            pad(insets);
            return insets;
        });
        setContentView(root);
        restyle();
        home();
    }

    @SuppressWarnings("deprecation") // The replacement starts with Android 11.
    private void pad(WindowInsets insets) {
        if (Build.VERSION.SDK_INT >= 30) {
            Insets bars = insets.getInsets(WindowInsets.Type.systemBars()
                    | WindowInsets.Type.displayCutout() | WindowInsets.Type.ime());
            root.setPadding(bars.left, bars.top, bars.right, bars.bottom);
        } else {
            root.setPadding(insets.getSystemWindowInsetLeft(), insets.getSystemWindowInsetTop(),
                    insets.getSystemWindowInsetRight(), insets.getSystemWindowInsetBottom());
        }
    }

    @Override
    protected void onStart() {
        super.onStart();
        visible = true;
        shown = this;
        player.watch(playerChanged);
        player.setOnScreen(true);
        playerChanged();
        if (Scanner.allowed(this)) {
            getContentResolver().registerContentObserver(Scanner.AUDIO, true, observer);
            if (!pages.isEmpty() && pages.get(0) instanceof WelcomePage) home();
            for (Page page : pages) if (page instanceof SettingsPage) page.reload();
            main.post(progress);
            scan(false);
        } else if (!asked) {
            askForAccess();
        }
    }

    @Override
    protected void onStop() {
        super.onStop();
        visible = false;
        shown = null;
        player.unwatch(playerChanged);
        player.setOnScreen(false);
        getContentResolver().unregisterContentObserver(observer);
        main.removeCallbacksAndMessages(null);
    }

    @Override
    protected void onDestroy() {
        for (Page page : pages) page.closed();
        super.onDestroy();
    }

    @Override
    public void onTrimMemory(int level) {
        super.onTrimMemory(level);
        if (level >= TRIM_MEMORY_BACKGROUND) Covers.trim();
    }

    @Override
    public void onConfigurationChanged(Configuration configuration) {
        super.onConfigurationChanged(configuration);
        for (Page page : pages) page.resized();
        restyle();
    }

    boolean visible() {
        return visible;
    }

    // Access and scanning.

    private void askForAccess() {
        asked = true;
        requestPermissions(new String[] {Scanner.permission()}, 0);
    }

    @Override
    public void onRequestPermissionsResult(int request, String[] permissions, int[] results) {
        if (results.length > 0 && results[0] == PackageManager.PERMISSION_GRANTED) {
            home();
            getContentResolver().registerContentObserver(Scanner.AUDIO, true, observer);
            scan(false);
        }
    }

    private final class WelcomePage extends Page {
        WelcomePage() {
            super(MainActivity.this);
            ImageView paw = Ui.colored(new ImageView(app), Theme.ACCENT);
            paw.setImageResource(R.drawable.paw);
            TextView text = ui.text("Pawse plays the music on this device.\nIt needs your permission to read it.",
                    16, Theme.MUTED, false);
            text.setMaxLines(6);
            text.setGravity(Gravity.CENTER);
            text.setPadding(ui.px(32), ui.px(20), ui.px(32), ui.px(24));
            LinearLayout column = ui.column();
            column.setGravity(Gravity.CENTER);
            column.addView(paw, ui.size(ui.px(72), ui.px(72)));
            column.addView(text);
            column.addView(ui.button("Allow access", true, v -> {
                if (shouldShowRequestPermissionRationale(Scanner.permission())) {
                    askForAccess();
                } else {
                    // Refused for good: Android no longer shows the question.
                    startActivity(new Intent(android.provider.Settings.ACTION_APPLICATION_DETAILS_SETTINGS,
                            Uri.fromParts("package", getPackageName(), null)));
                }
            }), ui.size(Ui.WRAP, Ui.WRAP));
            view = column;
        }
    }

    boolean scanning() {
        return scanning;
    }

    void scan(boolean force) {
        if (scanning || !Scanner.allowed(this)) return;
        scanning = true;
        main.post(progress);
        Context context = getApplicationContext();
        Player player = this.player;
        Thread thread = new Thread(() -> {
            player.awaitOpen();
            boolean changed = Scanner.scan(context, player.settings, force);
            new Handler(Looper.getMainLooper()).post(() -> {
                scanning = false;
                if (changed) {
                    Covers.trim();
                    player.libraryChanged();
                }
                MainActivity app = shown;
                if (app == null) return;
                app.progress();
                // Lists opened during the scan show what there was of the library then.
                for (Page page : app.pages) page.reload();
                if (force && !changed) app.say("Nothing new");
            });
        }, "scan");
        thread.setPriority(Thread.MIN_PRIORITY + 1);
        thread.start();
    }

    private void progress() {
        main.removeCallbacks(progress);
        int read = scanning ? Native.scanProgress() : 0;
        status.setVisibility(read > 0 ? View.VISIBLE : View.GONE);
        if (read > 0) status.setText("Reading music… " + read);
        if (scanning) main.postDelayed(progress, 250);
    }

    void say(String text) {
        Toast.makeText(this, text, Toast.LENGTH_SHORT).show();
    }

    // Pages.

    private void home() {
        int tab = player.settings.number("tab");
        Page page = Scanner.allowed(this) ? new ListPage(this, TAB_VIEWS[tab], null) : new WelcomePage();
        for (Page old : pages) old.closed();
        pages.clear();
        open(page);
    }

    void open(Page page) {
        pages.add(page);
        showTop();
    }

    void close(Page page) {
        if (pages.size() < 2 || !pages.remove(page)) return;
        page.closed();
        showTop();
    }

    private Page top() {
        return pages.get(pages.size() - 1);
    }

    private void showTop() {
        Page page = top();
        content.removeAllViews();
        // It may have been off screen when the theme changed.
        Ui.restyle(page.view);
        page.playerChanged();
        if (page != top()) return;
        content.addView(page.view);
        page.shown();
        bar.removeAllViews();
        if (pages.size() > 1) {
            boolean down = page instanceof NowPlayingPage;
            addIcon(ui.icon(down ? R.drawable.down : R.drawable.back, "Back", Theme.TEXT, v -> goBack()));
            if (page instanceof SearchPage search) {
                bar.addView(search.field, ui.rest());
            } else {
                TextView title = ui.text(page.title, 18, Theme.TEXT, true);
                title.setPadding(ui.px(6), 0, ui.px(6), 0);
                bar.addView(title, ui.rest());
            }
            page.actions(bar);
        } else if (page instanceof ListPage list) {
            for (int i = 0; i < TAB_ICONS.length; i++) {
                int tab = i;
                boolean here = list.kind == TAB_VIEWS[i];
                ImageView icon = ui.icon(TAB_ICONS[i], TAB_NAMES[i], here ? Theme.ACCENT : Theme.MUTED, v -> {
                    player.settings.set("tab", tab);
                    home();
                });
                icon.setSelected(here);
                icon.setAlpha(here ? 1f : 0.55f);
                addIcon(icon);
            }
            bar.addView(new View(this), ui.rest());
            page.actions(bar);
            addIcon(ui.icon(R.drawable.search, "Search", Theme.MUTED, v -> open(new SearchPage())));
            addIcon(ui.icon(R.drawable.settings, "Settings", Theme.MUTED, v -> open(new SettingsPage(this))));
        }
        for (int i = 0; i < bar.getChildCount(); i++) {
            if (bar.getChildAt(i) instanceof ImageView icon) {
                icon.getLayoutParams().width = icon.getLayoutParams().height = ui.px(48);
            }
        }
        if (page instanceof SearchPage search) search.focus();
        else getSystemService(InputMethodManager.class).hideSoftInputFromWindow(root.getWindowToken(), 0);
        showMini();
        listenForBack(pages.size() > 1);
    }

    private void addIcon(View icon) {
        bar.addView(icon);
    }

    private void goBack() {
        close(top());
    }

    /** Only while there is a page to leave, so that otherwise the system animates leaving the app. */
    private void listenForBack(boolean on) {
        if (Build.VERSION.SDK_INT < 33 || on == (back != null)) return;
        OnBackInvokedDispatcher dispatcher = getOnBackInvokedDispatcher();
        if (on) {
            OnBackInvokedCallback callback = this::goBack;
            dispatcher.registerOnBackInvokedCallback(OnBackInvokedDispatcher.PRIORITY_DEFAULT, callback);
            back = callback;
        } else {
            dispatcher.unregisterOnBackInvokedCallback((OnBackInvokedCallback) back);
            back = null;
        }
    }

    @SuppressLint("GestureBackNavigation") // Android 12 and older; newer ones use the callback.
    @SuppressWarnings("deprecation")
    @Override
    public void onBackPressed() {
        if (pages.size() > 1) goBack();
        else super.onBackPressed();
    }

    private final class SearchPage extends Page {
        final EditText field = Ui.colored(new EditText(MainActivity.this), Theme.TEXT);
        private final ListPage results;

        SearchPage() {
            super(MainActivity.this);
            results = new ListPage(app, Native.SEARCH, null);
            view = results.view;
            field.setHint("Search");
            field.setTextSize(17);
            field.setBackground(null);
            field.setSingleLine();
            field.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS);
            field.setImeOptions(EditorInfo.IME_ACTION_SEARCH | EditorInfo.IME_FLAG_NO_EXTRACT_UI);
            field.addTextChangedListener(new TextWatcher() {
                @Override
                public void beforeTextChanged(CharSequence text, int start, int count, int after) {}

                @Override
                public void onTextChanged(CharSequence text, int start, int before, int count) {}

                @Override
                public void afterTextChanged(Editable text) {
                    results.search(text.toString());
                }
            });
            field.setOnEditorActionListener((view, action, event) -> {
                getSystemService(InputMethodManager.class).hideSoftInputFromWindow(view.getWindowToken(), 0);
                return true;
            });
        }

        void focus() {
            if (field.length() > 0) return;
            field.requestFocus();
            field.post(() -> getSystemService(InputMethodManager.class).showSoftInput(field, 0));
        }

        @Override
        void shown() {
            results.shown();
        }

        @Override
        void playerChanged() {
            results.playerChanged();
        }

        @Override
        void reload() {
            results.reload();
        }

        @Override
        void closed() {
            results.closed();
        }
    }

    // The mini player.

    private LinearLayout miniPlayer() {
        miniCover = new ImageView(this);
        miniCover.setScaleType(ImageView.ScaleType.CENTER_CROP);
        ListPage.round(miniCover, ui.px(6));
        miniTitle = ui.text("", 14, Theme.TEXT, true);
        miniArtist = ui.text("", 12, Theme.MUTED, false);
        miniPlay = ui.icon(R.drawable.play, "Play", Theme.ACCENT, v -> player.toggle());
        View next = ui.icon(R.drawable.next, "Next", Theme.TEXT, v -> player.skip(true));
        LinearLayout row = ui.row();
        row.setPadding(ui.px(12), 0, ui.px(6), 0);
        LinearLayout.LayoutParams square = ui.size(ui.px(44), ui.px(44));
        square.rightMargin = ui.px(12);
        row.addView(miniCover, square);
        row.addView(ui.column(miniTitle, miniArtist), ui.rest());
        row.addView(miniPlay, ui.size(ui.px(48), ui.px(48)));
        row.addView(next, ui.size(ui.px(48), ui.px(48)));
        miniProgress = Ui.colored(new View(this), Theme.ACCENT);
        miniProgress.setPivotX(0);
        LinearLayout mini = Ui.colored(ui.column(), Theme.SURFACE);
        mini.addView(miniProgress, ui.size(Ui.MATCH, ui.px(2)));
        mini.addView(row, ui.size(Ui.MATCH, ui.px(62)));
        mini.setContentDescription("Now playing");
        mini.setOnClickListener(v -> open(new NowPlayingPage(this)));
        mini.setVisibility(View.GONE);
        return mini;
    }

    private void showMini() {
        boolean wanted = playing != null && !(top() instanceof NowPlayingPage);
        mini.setVisibility(wanted ? View.VISIBLE : View.GONE);
        miniTick();
    }

    private final Runnable miniTick = this::miniTick;

    private void miniTick() {
        main.removeCallbacks(miniTick);
        if (playing == null || mini.getVisibility() != View.VISIBLE || !player.now(state)) return;
        miniProgress.setScaleX(Math.min(1, state[1] / Math.max(1f, Float.parseFloat(playing.trail))));
        if (visible && player.isPlaying()) main.postDelayed(miniTick, 1000);
    }

    private void playerChanged() {
        Row row = player.current();
        if (row != playing) {
            boolean sameCover = row != null && playing != null && row.cover == playing.cover;
            playing = row;
            if (row != null) {
                miniTitle.setText(row.title);
                miniArtist.setText(row.detail);
            }
            if (!sameCover) {
                showCover(null);
                if (row != null && row.cover != 0) Covers.load(row.cover, 1, () -> playing == row, this::showCover);
            }
        }
        miniPlay.setImageResource(player.isPlaying() ? R.drawable.pause : R.drawable.play);
        miniPlay.setContentDescription(player.isPlaying() ? "Pause" : "Play");
        String error = player.takeError();
        if (error != null) say(error);
        for (Page page : new ArrayList<>(pages)) page.playerChanged();
        showMini();
    }

    private void showCover(Bitmap cover) {
        tint = cover;
        if (cover == null) miniCover.setImageResource(R.drawable.notes);
        else miniCover.setImageBitmap(cover);
        miniCover.setImageTintList(cover == null
                ? android.content.res.ColorStateList.valueOf(Theme.muted) : null);
        if (player.settings.on("adaptive", false)) restyle();
    }

    // Colours.

    @SuppressWarnings("deprecation") // Android 15 draws behind the bars; older ones need a colour.
    void restyle() {
        Theme.apply(this, player.settings, player.settings.on("adaptive", false) ? tint : null);
        Ui.restyle(root);
        getWindow().setBackgroundDrawable(new android.graphics.drawable.ColorDrawable(Theme.background));
        getWindow().setStatusBarColor(Theme.background);
        getWindow().setNavigationBarColor(Theme.background);
        View decor = getWindow().getDecorView();
        if (Build.VERSION.SDK_INT >= 30) {
            int light = WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS
                    | WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS;
            decor.getWindowInsetsController().setSystemBarsAppearance(Theme.dark ? 0 : light, light);
        } else {
            decor.setSystemUiVisibility(Theme.dark ? 0
                    : View.SYSTEM_UI_FLAG_LIGHT_STATUS_BAR | View.SYSTEM_UI_FLAG_LIGHT_NAVIGATION_BAR);
        }
    }

    /** For dialogs and menus, which are the system's own. */
    private Context themed() {
        return new ContextThemeWrapper(this, Theme.dark
                ? android.R.style.Theme_Material : android.R.style.Theme_Material_Light);
    }

    AlertDialog.Builder dialog() {
        return new AlertDialog.Builder(this, Theme.dark
                ? android.R.style.Theme_Material_Dialog_Alert : android.R.style.Theme_Material_Light_Dialog_Alert);
    }

    // Menus.

    private static final class Actions {
        final PopupMenu menu;
        final List<Runnable> work = new ArrayList<>();

        Actions(Context context, View anchor) {
            menu = new PopupMenu(context, anchor, Gravity.END);
            menu.setOnMenuItemClickListener(item -> {
                work.get(item.getItemId()).run();
                return true;
            });
        }

        Actions add(String title, Runnable action) {
            menu.getMenu().add(Menu.NONE, work.size(), Menu.NONE, title);
            work.add(action);
            return this;
        }
    }

    void sortMenu(View anchor) {
        Actions actions = new Actions(themed(), anchor);
        for (int i = 0; i < SORTS.length; i++) {
            int sort = i;
            actions.add(SORTS[i], () -> {
                player.settings.set("sort", sort);
                top().reload();
            });
            actions.menu.getMenu().getItem(i).setCheckable(true).setChecked(i == player.settings.number("sort"));
        }
        actions.menu.show();
    }

    /** What can be done with a row of a list. */
    void menu(ListPage page, RowView view) {
        Row row = view.row;
        int index = view.index;
        Actions actions = new Actions(themed(), view);
        if (page.kind == ListPage.QUEUE) {
            actions.add("Remove", () -> player.editQueue(() -> Native.editQueue(Native.REMOVE, index, 0)));
            if (index > 0) {
                actions.add("Move up", () -> player.editQueue(() -> Native.editQueue(Native.MOVE, index, index - 1)));
            }
            actions.add("Move down", () -> player.editQueue(() -> Native.editQueue(Native.MOVE, index, index + 1)));
        } else if (row.kind == Row.TRACK) {
            long list = page.handle();
            actions.add("Play next", () -> enqueue(list, index, true));
            actions.add("Add to queue", () -> enqueue(list, index, false));
            if (page.kind == Native.PLAYLIST) {
                actions.add("Remove from playlist",
                        () -> edit(() -> Native.editPlaylist(Native.REMOVE_TRACK, page.id, row.id, "")));
            }
        } else {
            actions.add("Play", () -> withTracks(row, list -> player.play(list, -1, false)));
            actions.add("Shuffle", () -> withTracks(row, list -> player.play(list, -1, true)));
            actions.add("Play next", () -> withTracks(row, list -> enqueue(list, -1, true)));
            actions.add("Add to queue", () -> withTracks(row, list -> enqueue(list, -1, false)));
        }
        if (row.kind == Row.PLAYLIST) {
            actions.add("Rename", () -> askName("Rename playlist", row.title,
                    name -> edit(() -> Native.editPlaylist(Native.RENAME, row.id, 0, name))));
            actions.add("Delete", () -> dialog()
                    .setMessage("Delete “" + row.title + "”? Its tracks stay in the library.")
                    .setNegativeButton("Cancel", null)
                    .setPositiveButton("Delete", (dialog, button) ->
                            edit(() -> Native.editPlaylist(Native.DELETE, row.id, 0, "")))
                    .show());
        }
        if (row.kind == Row.TRACK) addTrackActions(actions, row);
        actions.menu.show();
    }

    void trackMenu(View anchor, Row track) {
        if (track == null) return;
        Actions actions = new Actions(themed(), anchor);
        addTrackActions(actions, track);
        actions.menu.show();
    }

    private void addTrackActions(Actions actions, Row track) {
        actions.add("Add to playlist…", () -> addToPlaylist(track.id));
        actions.add("Like or unlike", () -> player.load(() -> Native.liked(track.id), on -> {
            like(track.id, !on);
            say(on ? "Unliked" : "Liked");
        }));
        actions.add("Go to album", () -> openRelated(track.id, false));
        actions.add("Go to artist", () -> openRelated(track.id, true));
    }

    private void enqueue(long list, int index, boolean next) {
        player.editQueue(() -> {
            int count = Native.enqueue(list, index, next);
            main.post(() -> say(count == 1 ? "1 track queued" : count + " tracks queued"));
            return false;
        });
    }

    private void withTracks(Row row, Consumer<Long> use) {
        player.load(() -> Native.list(row.inside(), row.id, ""), list -> {
            use.accept(list);
            player.close(list);
        });
    }

    void openRelated(long track, boolean artist) {
        player.load(() -> Row.parse(Native.related(track, artist)), row -> {
            if (row != null) open(new ListPage(this, row.inside(), row));
        });
    }

    void like(long track, boolean on) {
        edit(() -> Native.like(track, on));
    }

    /** Change the library, then show it. */
    private void edit(Runnable change) {
        player.load(() -> {
            change.run();
            return null;
        }, done -> {
            for (Page page : pages) {
                if (page instanceof ListPage list && (list.kind == Native.PLAYLISTS
                        || list.kind == Native.PLAYLIST || list.kind == Native.LIKED)) page.reload();
            }
        });
    }

    private void addToPlaylist(long track) {
        player.load(() -> {
            long list = Native.list(Native.PLAYLISTS, 0, "");
            List<Row> rows = new ArrayList<>();
            for (int i = 0; i < Native.count(list); i++) {
                Row row = Row.at(list, i);
                if (row.kind == Row.PLAYLIST) rows.add(row);
            }
            Native.close(list);
            return rows;
        }, rows -> {
            CharSequence[] names = new CharSequence[rows.size() + 1];
            names[0] = "New playlist…";
            for (int i = 0; i < rows.size(); i++) names[i + 1] = rows.get(i).title;
            dialog().setTitle("Add to playlist").setItems(names, (dialog, picked) -> {
                if (picked == 0) newPlaylist(track);
                else edit(() -> Native.editPlaylist(Native.ADD_TRACK, rows.get(picked - 1).id, track, ""));
            }).show();
        });
    }

    /** With {@code track} in it, unless that is 0. */
    void newPlaylist(long track) {
        askName("New playlist", "", name -> edit(() -> {
            long id = Native.editPlaylist(Native.CREATE, 0, 0, name);
            if (track != 0) Native.editPlaylist(Native.ADD_TRACK, id, track, "");
        }));
    }

    private void askName(String title, String name, Consumer<String> done) {
        EditText field = new EditText(themed());
        field.setText(name);
        field.setHint("Name");
        field.setSingleLine();
        field.setSelectAllOnFocus(true);
        FrameLayout frame = new FrameLayout(this);
        frame.setPadding(ui.px(20), ui.px(8), ui.px(20), 0);
        frame.addView(field);
        AlertDialog dialog = dialog().setTitle(title).setView(frame)
                .setNegativeButton("Cancel", null)
                .setPositiveButton("OK", (d, button) -> {
                    String entered = field.getText().toString().trim();
                    if (!entered.isEmpty()) done.accept(entered);
                })
                .create();
        dialog.getWindow().setSoftInputMode(android.view.WindowManager.LayoutParams.SOFT_INPUT_STATE_VISIBLE);
        dialog.show();
        field.requestFocus();
    }
}
