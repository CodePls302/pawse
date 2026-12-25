package io.github.codepls302.pawse;

import static io.github.codepls302.pawse.Words.tr;

import android.animation.ValueAnimator;
import android.annotation.SuppressLint;
import android.app.Activity;
import android.app.Dialog;
import android.content.Context;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.content.res.Configuration;
import android.database.ContentObserver;
import android.graphics.Bitmap;
import android.graphics.Insets;
import android.graphics.drawable.ColorDrawable;
import android.media.AudioManager;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.text.Editable;
import android.text.InputType;
import android.text.TextWatcher;
import android.view.Gravity;
import android.view.KeyEvent;
import android.view.View;
import android.view.WindowInsets;
import android.view.WindowInsetsController;
import android.view.inputmethod.EditorInfo;
import android.view.inputmethod.InputMethodManager;
import android.widget.EditText;
import android.widget.FrameLayout;
import android.widget.HorizontalScrollView;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.TextView;
import android.widget.Toast;
import android.window.OnBackInvokedCallback;
import android.window.OnBackInvokedDispatcher;

import org.json.JSONArray;
import org.json.JSONObject;

import java.util.ArrayList;
import java.util.List;
import java.util.function.Consumer;

/** The window: a top bar with the tabs, the page on top of the stack, and the mini player. */
public final class MainActivity extends Activity {
    /** What the first page can be: its name in the settings, its label, what turns it off, its list. */
    private record Tab(String name, String label, String wanted, int kind) {}

    private static final int TOOLS = -1;
    private static final Tab[] TABS = {
        new Tab("albums", "tab_albums", null, Native.ALBUMS),
        new Tab("artists", "tab_artists", null, Native.ARTISTS),
        new Tab("genres", "tab_genres", "genres_enabled", Native.GENRES),
        new Tab("tracks", "all_tracks", null, Native.TRACKS),
        new Tab("liked", "tab_liked", "liked_enabled", Native.LIKED),
        new Tab("playlists", "tab_playlists", "playlists_enabled", Native.PLAYLISTS),
        new Tab("tools", "tools.tools", "tools_enabled", TOOLS),
    };
    private static final int RESCAN_DELAY_MS = 2000;

    /** One at a time, also across a recreated activity. Main thread only. */
    private static boolean scanning;
    private static boolean scanAgain;
    @SuppressLint("StaticFieldLeak") // Only between onStart and onStop.
    private static MainActivity shown;
    /** Something was told while the app was out of sight. */
    private static boolean missed;

    /** For who has something to tell from outside, if the app is in sight. Main thread. */
    static void show(Consumer<MainActivity> use) {
        if (shown != null) use.accept(shown);
        else missed = true;
    }

    Ui ui;
    Player player;
    Motion motion;
    Menus menus;
    private Files files;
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
    private FrameLayout stage;
    private Backdrop backdrop;
    private LinearLayout root, bar, tabs, mini;
    private HorizontalScrollView tabStrip;
    private FrameLayout content;
    private TextView status, miniTitle, miniArtist;
    private ImageView miniCover, miniPlay;
    private View miniProgress;
    private WindowInsets insets;
    private Row playing;
    private final long[] state = new long[Player.STATE];
    private boolean visible, asked, bare;
    private String looked = "", look = "", working = "";
    private Object back;
    private final List<Dialog> dialogs = new ArrayList<>();

    @Override
    protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        player = Player.get(this);
        motion = new Motion(player);
        menus = new Menus(this);
        files = new Files(this);
        Theme.start(player.settings.kept.getString("look", null), night());
        build();
        home();
        if (saved == null) opened(getIntent());
    }

    /** Everything that holds a string or a font, so also after a change of those. */
    private void build() {
        Fonts.apply(this, player.settings);
        ui = new Ui(this);
        stage = new FrameLayout(this);
        stage.addView(backdrop = new Backdrop(this));
        root = ui.column();
        bar = ui.row();
        bar.setPadding(ui.px(6), 0, ui.px(6), 0);
        root.addView(bar, ui.size(Ui.MATCH, ui.px(56)));
        tabs = ui.row();
        tabs.setPadding(ui.px(8), 0, ui.px(8), 0);
        tabStrip = new HorizontalScrollView(this);
        tabStrip.setHorizontalScrollBarEnabled(false);
        tabStrip.addView(tabs);
        root.addView(tabStrip, ui.size(Ui.MATCH, Ui.WRAP));
        content = new FrameLayout(this);
        root.addView(content, new LinearLayout.LayoutParams(Ui.MATCH, 0, 1));
        status = ui.text("", 13, Theme.MUTED, false);
        status.setGravity(Gravity.CENTER);
        status.setPadding(0, ui.px(6), 0, ui.px(6));
        status.setVisibility(View.GONE);
        root.addView(status);
        root.addView(mini = miniPlayer());
        stage.addView(root);
        stage.setOnApplyWindowInsetsListener((view, now) -> {
            insets = now;
            pad();
            return now;
        });
        setContentView(stage);
        playing = null;
        styled();
    }

    /** Another language or font: only new views have it. */
    void rebuild() {
        for (Page page : pages) page.closed();
        pages.clear();
        build();
        home();
        playerChanged();
    }

    @SuppressWarnings("deprecation") // The replacement starts with Android 11.
    private void pad() {
        if (insets == null) return;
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
        call("servers.catch_up", Json.of(), done -> { });
        jobs();
        Updater.onStart(this);
        if (missed) {
            missed = false;
            libraryChanged();
            for (String what : new String[] {"servers", "scrobbling", "jobs"}) changed(what);
        }
        if (Scanner.allowed(this)) {
            watchLibrary();
            for (Page page : pages) if (page instanceof SettingsPage) page.reload();
        } else if (!asked && player.settings.on("onboarding_complete") && !player.online.hasServers()) {
            askForAccess();
        }
    }

    private void watchLibrary() {
        getContentResolver().registerContentObserver(Scanner.AUDIO, true, observer);
        if (!pages.isEmpty() && pages.get(0) instanceof WelcomePage page) page.reload();
        main.post(progress);
        scan(false);
    }

    @Override
    protected void onStop() {
        super.onStop();
        visible = false;
        shown = null;
        if (!pages.isEmpty()) top().hidden();
        player.unwatch(playerChanged);
        player.setOnScreen(false);
        getContentResolver().unregisterContentObserver(observer);
        main.removeCallbacksAndMessages(null);
    }

    @Override
    protected void onDestroy() {
        for (Dialog dialog : dialogs) dialog.dismiss();
        for (Page page : pages) page.closed();
        super.onDestroy();
    }

    /** Closed with the activity, should it go first. */
    void watch(Dialog dialog) {
        dialogs.removeIf(old -> !old.isShowing());
        dialogs.add(dialog);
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

    // Asking the native side.

    /** Run a command and hand over what it says. What goes wrong is shown. */
    void call(String name, JSONObject arguments, Consumer<Object> done) {
        player.load(() -> Json.read(Native.call(name, arguments.toString())), answer -> take(answer, done, this::say));
    }

    /** For commands that take their time. */
    void callSlowly(String name, JSONObject arguments, Consumer<Object> done, Runnable failed) {
        ask(name, arguments, done, error -> {
            say(error);
            if (failed != null) failed.run();
        });
    }

    /** Like {@link #callSlowly}, for a page with a place of its own for what goes wrong. */
    void ask(String name, JSONObject arguments, Consumer<Object> done, Consumer<String> failed) {
        player.loadSlowly(() -> Json.read(Native.call(name, arguments.toString())),
                answer -> take(answer, done, failed));
    }

    private void take(Object answer, Consumer<Object> done, Consumer<String> failed) {
        if (isDestroyed()) return;
        if (answer instanceof JSONObject object && !object.isNull("error")) failed.accept(object.optString("error"));
        else done.accept(answer);
    }

    /** Change playlists or likes, then show it. */
    void edit(String name, JSONObject arguments) {
        call(name, arguments, done -> libraryChanged());
    }

    /** The lists are out of date, and maybe the queue with a playlist it plays. */
    void libraryChanged() {
        for (Page page : pages) page.reload();
        player.libraryChanged();
        restyle();
    }

    void like(long track, boolean on) {
        player.load(() -> {
            Native.like(track, on);
            return null;
        }, done -> {
            for (Page page : pages) page.reload();
        });
    }

    void settingChanged(String key) {
        for (Page page : new ArrayList<>(pages)) page.settingChanged(key);
        switch (key) {
            case "crossfade", "volume_normalization", "queue_deduplication" -> player.editQueue(() -> false);
            case "sleep_timer" -> player.timer("state", 0, state -> { });
            case "genres_enabled", "liked_enabled", "playlists_enabled", "tools_enabled" -> showTop();
            default -> restyle();
        }
    }

    void changed(String what) {
        for (Page page : new ArrayList<>(pages)) page.changed(what);
        if (what.equals("jobs")) jobs();
    }

    /** What the native side is busy with, which a tap on the line at the bottom stops. */
    private void jobs() {
        call("job.list", Json.of(), answer -> {
            JSONArray first = ((JSONArray) answer).optJSONArray(0);
            working = first == null ? "" : first.optString(1);
            status.setOnClickListener(first == null ? null : v ->
                    call("job.stop", Json.of("job", first.optString(0)), done -> { }));
            status.setClickable(first != null);
            progress();
        });
    }

    // Access and scanning.

    void askForAccess() {
        asked = true;
        requestPermissions(Scanner.permissions(), 0);
    }

    boolean refusedForGood() {
        return asked && !shouldShowRequestPermissionRationale(Scanner.permission());
    }

    @Override
    public void onRequestPermissionsResult(int request, String[] permissions, int[] results) {
        if (results.length > 0 && results[0] == PackageManager.PERMISSION_GRANTED) watchLibrary();
    }

    boolean scanning() {
        return scanning;
    }

    void scan(boolean force) {
        if (!Scanner.allowed(this)) return;
        if (scanning) {
            // What was just set, such as a folder, came too late for the scan that is running.
            scanAgain |= force;
            return;
        }
        scanning = true;
        main.post(progress);
        Context context = getApplicationContext();
        Player player = this.player;
        boolean playlists = player.settings.on("folder_playlists");
        Thread thread = new Thread(() -> {
            player.awaitOpen();
            boolean changed = Scanner.scan(context, player.settings.kept, playlists, force);
            new Handler(Looper.getMainLooper()).post(() -> {
                scanning = false;
                AnalysisJob.plan(player, false);
                if (changed) {
                    Covers.trim();
                    player.libraryChanged();
                }
                MainActivity app = shown;
                if (app == null) return;
                app.progress();
                // Lists opened during the scan show what there was of the library then.
                for (Page page : app.pages) page.reload();
                if (force) app.say(tr(changed ? "library_updated" : "library_up_to_date"));
                if (scanAgain) {
                    scanAgain = false;
                    app.scan(true);
                }
            });
        }, "scan");
        thread.setPriority(Thread.MIN_PRIORITY + 1);
        thread.start();
    }

    private void progress() {
        main.removeCallbacks(progress);
        int read = scanning && player.isOpen() ? Native.scanProgress() : 0;
        String text = read > 0 ? tr("library_updating") + " " + read : working;
        status.setVisibility(text.isEmpty() ? View.GONE : View.VISIBLE);
        status.setText(text);
        if (scanning) main.postDelayed(progress, 250);
    }

    void say(String text) {
        Toast.makeText(this, text, Toast.LENGTH_SHORT).show();
    }

    // Files in and out.

    @Override
    protected void onActivityResult(int request, int result, Intent data) {
        if (request == Updater.PERMISSION) Updater.permitted(this);
        else files.result(request, result, data);
    }

    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        opened(intent);
    }

    private void opened(Intent intent) {
        if (intent == null) return;
        files.opened(intent);
        // Not again when the activity comes back.
        intent.setAction(Intent.ACTION_MAIN);
    }

    void pickCover(Consumer<String> use) {
        files.pickImage(use);
    }

    void importPlaylists() {
        files.importPlaylists();
    }

    void exportPlaylist(long id) {
        files.exportPlaylist(id);
    }

    Files files() {
        return files;
    }

    // Pages.

    private static Page first(MainActivity app, Tab tab) {
        return tab.kind == TOOLS ? new ToolsPage(app) : new ListPage(app, tab.kind);
    }

    private boolean wanted(Tab tab) {
        return tab.wanted == null || player.settings.on(tab.wanted);
    }

    private Tab tab() {
        String name = player.settings.text("tab");
        for (Tab tab : TABS) if (tab.name.equals(name) && wanted(tab)) return tab;
        return TABS[0];
    }

    /** Somebody whose music is all on a server has no need to let the app see files. */
    private boolean welcomes() {
        return !player.settings.on("onboarding_complete") || !Scanner.allowed(this) && !player.online.hasServers();
    }

    void home() {
        Page page = welcomes() ? new WelcomePage(this) : first(this, tab());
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
        if (top() instanceof WelcomePage && !welcomes()) home();
        else showTop();
    }

    /** It is about to be deleted. */
    void leavePlaylist(long id) {
        for (Page page : new ArrayList<>(pages)) {
            if (page instanceof ListPage list && list.kind == Native.PLAYLIST && list.id == id) close(page);
        }
    }

    Page top() {
        return pages.get(pages.size() - 1);
    }

    boolean isTop(Page page) {
        return !pages.isEmpty() && top() == page;
    }

    void showTop() {
        Page page = top();
        content.removeAllViews();
        // It may have been off screen when the theme changed.
        Ui.restyle(page.view);
        page.playerChanged();
        if (page != top()) return;
        content.addView(page.view);
        page.shown();
        showBar();
        if (page instanceof SearchPage search) search.focus();
        else getSystemService(InputMethodManager.class).hideSoftInputFromWindow(root.getWindowToken(), 0);
        showMini();
        listenForBack(pages.size() > 1);
        backdrop.follow(page instanceof NowPlayingPage || page instanceof LyricsPage);
    }

    /** Also when a page wants the window for itself, or gives it back. */
    void showBar() {
        Page page = top();
        bar.removeAllViews();
        boolean first = pages.size() == 1, welcome = page instanceof WelcomePage;
        bar.setVisibility(page.bare() || welcome ? View.GONE : View.VISIBLE);
        tabStrip.setVisibility(first && !welcome ? View.VISIBLE : View.GONE);
        if (!first) {
            boolean down = page instanceof NowPlayingPage;
            bar.addView(ui.icon(down ? R.drawable.down : R.drawable.back, tr("android.back"), Theme.TEXT, v -> goBack()));
            if (page instanceof SearchPage search) {
                bar.addView(search.field, ui.rest());
            } else {
                TextView title = ui.text(page.title, 18, Theme.TEXT, true);
                title.setPadding(ui.px(6), 0, ui.px(6), 0);
                bar.addView(title, ui.rest());
            }
            page.actions(bar);
        } else if (!welcome) {
            TextView title = ui.text("Pawse", 20, Theme.TEXT, true);
            title.setPadding(ui.px(12), 0, ui.px(6), 0);
            bar.addView(title, ui.rest());
            page.actions(bar);
            bar.addView(ui.icon(R.drawable.search, tr("android.search"), Theme.MUTED, v -> open(new SearchPage())));
            bar.addView(ui.icon(R.drawable.settings, tr("settings"), Theme.MUTED, v -> open(new SettingsPage(this))));
            fillTabs();
        }
        for (int i = 0; i < bar.getChildCount(); i++) {
            if (bar.getChildAt(i) instanceof ImageView icon) {
                icon.getLayoutParams().width = icon.getLayoutParams().height = ui.px(48);
            }
        }
        if (bare != page.bare()) {
            bare = page.bare();
            showSystemBars(!bare || !player.settings.text("full_screen_mode").equals("system"));
        }
    }

    private void fillTabs() {
        tabs.removeAllViews();
        Tab here = tab();
        for (Tab tab : TABS) {
            if (!wanted(tab)) continue;
            boolean on = tab == here;
            TextView label = ui.text(tr(tab.label), 15, on ? Theme.ACCENT : Theme.MUTED, on);
            label.setGravity(Gravity.CENTER);
            label.setPadding(ui.px(12), 0, ui.px(12), 0);
            label.setMinHeight(ui.px(42));
            label.setSelected(on);
            label.setBackground(Ui.ripple(null, new ColorDrawable(-1)));
            label.setOnClickListener(v -> {
                player.settings.set("tab", tab.name);
                home();
            });
            tabs.addView(label);
            if (on) {
                label.post(() -> tabStrip.scrollTo(label.getLeft() - (tabStrip.getWidth() - label.getWidth()) / 2, 0));
            }
        }
    }

    @SuppressWarnings("deprecation") // The replacement starts with Android 11.
    private void showSystemBars(boolean on) {
        View decor = getWindow().getDecorView();
        if (Build.VERSION.SDK_INT >= 30) {
            WindowInsetsController controller = decor.getWindowInsetsController();
            controller.setSystemBarsBehavior(WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE);
            if (on) controller.show(WindowInsets.Type.systemBars());
            else controller.hide(WindowInsets.Type.systemBars());
        } else {
            int full = View.SYSTEM_UI_FLAG_FULLSCREEN | View.SYSTEM_UI_FLAG_HIDE_NAVIGATION
                    | View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY;
            int now = decor.getSystemUiVisibility();
            decor.setSystemUiVisibility(on ? now & ~full : now | full);
        }
    }

    private void goBack() {
        if (!top().back()) close(top());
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

    /** What a field says, as it is typed. */
    static final class Typed implements TextWatcher {
        private final Consumer<String> use;

        Typed(Consumer<String> use) {
            this.use = use;
        }

        @Override
        public void beforeTextChanged(CharSequence text, int start, int count, int after) {}

        @Override
        public void onTextChanged(CharSequence text, int start, int before, int count) {}

        @Override
        public void afterTextChanged(Editable text) {
            use.accept(text.toString());
        }
    }

    private final class SearchPage extends Page {
        final EditText field = Ui.colored(new EditText(MainActivity.this), Theme.TEXT);
        private final ListPage results;

        SearchPage() {
            super(MainActivity.this);
            results = new ListPage(app, Native.SEARCH);
            view = results.view;
            field.setHint(tr("search_placeholder"));
            field.setTextSize(17 * Ui.textScale);
            field.setTypeface(Ui.plain);
            field.setBackground(null);
            field.setSingleLine();
            field.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS);
            field.setImeOptions(EditorInfo.IME_ACTION_SEARCH | EditorInfo.IME_FLAG_NO_EXTRACT_UI);
            field.addTextChangedListener(new Typed(results::search));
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
        boolean step(int by) {
            return results.step(by);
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
        Ui.round(miniCover, ui.px(6));
        miniTitle = ui.text("", 14, Theme.TEXT, true);
        miniArtist = ui.text("", 12, Theme.MUTED, false);
        miniPlay = ui.icon(R.drawable.play, tr("play"), Theme.ACCENT, v -> player.toggle());
        View next = ui.icon(R.drawable.next, tr("next"), Theme.TEXT, v -> player.skip(true));
        LinearLayout row = ui.row();
        row.setPadding(ui.px(12), ui.px(4), ui.px(6), ui.px(4));
        row.setMinimumHeight(ui.px(62));
        LinearLayout.LayoutParams square = ui.size(ui.px(44), ui.px(44));
        square.rightMargin = ui.px(12);
        row.addView(miniCover, square);
        row.addView(ui.column(miniTitle, miniArtist), ui.rest());
        row.addView(miniPlay, ui.size(ui.px(48), ui.px(48)));
        row.addView(next, ui.size(ui.px(48), ui.px(48)));
        miniProgress = Ui.colored(new View(this), Theme.ACCENT);
        miniProgress.setPivotX(0);
        LinearLayout mini = Ui.colored(ui.column(), Theme.BAR);
        mini.addView(miniProgress, ui.size(Ui.MATCH, ui.px(2)));
        mini.addView(row, ui.size(Ui.MATCH, Ui.WRAP));
        mini.setContentDescription(tr("settings_now_playing"));
        mini.setOnClickListener(v -> open(new NowPlayingPage(this)));
        mini.setVisibility(View.GONE);
        return mini;
    }

    private void showMini() {
        Page top = top();
        boolean wanted = playing != null && !(top instanceof NowPlayingPage) && !(top instanceof LyricsPage)
                && !(top instanceof WelcomePage);
        mini.setVisibility(wanted ? View.VISIBLE : View.GONE);
        miniTick();
    }

    private final Runnable miniTick = this::miniTick;

    private void miniTick() {
        main.removeCallbacks(miniTick);
        if (playing == null || mini.getVisibility() != View.VISIBLE || !player.now(state)) return;
        miniProgress.setScaleX(Math.min(1, state[1] / Math.max(1f, Float.parseFloat(playing.trail))));
        if (visible && player.isPlaying() && !player.isBuffering()) main.postDelayed(miniTick, 1000);
    }

    private void playerChanged() {
        Row row = player.current();
        if (row != playing) {
            boolean sameCover = row != null && playing != null && row.cover() == playing.cover();
            playing = row;
            if (row != null) {
                miniTitle.setText(row.title);
            }
            if (!sameCover) {
                showCover(null);
                if (row != null && row.cover() != 0) {
                    Covers.load(row.cover(), 1, () -> playing == row, this::showCover);
                }
            }
        }
        if (row != null) miniArtist.setText(player.isBuffering() ? tr("android.buffering") : row.detail);
        miniPlay.setImageResource(player.isPlaying() ? R.drawable.pause : R.drawable.play);
        miniPlay.setContentDescription(tr(player.isPlaying() ? "pause" : "play"));
        String error = player.takeError();
        if (error != null) say(tr("playback_failed_title") + ": " + error);
        for (Page page : new ArrayList<>(pages)) page.playerChanged();
        showMini();
        motion.wake();
        restyle();
    }

    private void showCover(Bitmap cover) {
        if (cover == null) miniCover.setImageResource(R.drawable.notes);
        else miniCover.setImageBitmap(cover);
        miniCover.setImageTintList(cover == null
                ? android.content.res.ColorStateList.valueOf(Theme.color(Theme.MUTED)) : null);
        backdrop.setCover(cover);
    }

    // Colours.

    private boolean night() {
        return (getResources().getConfiguration().uiMode & Configuration.UI_MODE_NIGHT_MASK)
                == Configuration.UI_MODE_NIGHT_YES;
    }

    /** Ask what the app should look like now, which may depend on what is playing. */
    void restyle() {
        player.now(state);
        long cover = playing == null ? 0 : playing.cover();
        JSONObject scene = Json.of("playing", player.isPlaying(), "dark", night(), "cover", cover,
                "still", !ValueAnimator.areAnimatorsEnabled());
        String asked = scene.toString();
        looked = asked;
        player.load(() -> looked.equals(asked) ? Native.call("look", asked) : null, answer -> {
            backdrop.settingsChanged();
            if (answer == null || answer.equals(look) || isDestroyed()) return;
            look = answer;
            Theme.apply(Json.object(answer));
            player.settings.kept.edit().putString("look", answer).apply();
            styled();
        });
    }

    @SuppressWarnings("deprecation") // Android 15 draws behind the bars; older ones need a colour.
    private void styled() {
        Ui.restyle(stage);
        for (Page page : pages) page.styled();
        getWindow().setBackgroundDrawable(new ColorDrawable(Theme.color(Theme.BACKGROUND)));
        getWindow().setStatusBarColor(0);
        getWindow().setNavigationBarColor(0);
        View decor = getWindow().getDecorView();
        if (Build.VERSION.SDK_INT >= 30) {
            getWindow().setDecorFitsSystemWindows(false);
            int light = WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS
                    | WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS;
            decor.getWindowInsetsController().setSystemBarsAppearance(Theme.dark ? 0 : light, light);
        } else {
            int light = View.SYSTEM_UI_FLAG_LIGHT_STATUS_BAR | View.SYSTEM_UI_FLAG_LIGHT_NAVIGATION_BAR;
            int now = decor.getSystemUiVisibility() | View.SYSTEM_UI_FLAG_LAYOUT_STABLE
                    | View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN | View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION;
            decor.setSystemUiVisibility(Theme.dark ? now & ~light : now | light);
        }
        motion.wake();
    }

    // The keyboard.

    @Override
    public boolean onKeyDown(int code, KeyEvent event) {
        if (shortcut(code, event)) return true;
        return super.onKeyDown(code, event);
    }

    /** The desktop's, for what no focused view wanted. */
    private boolean shortcut(int code, KeyEvent event) {
        boolean control = event.isCtrlPressed() || event.isMetaPressed();
        switch (code) {
            case KeyEvent.KEYCODE_J -> {
                return top().step(1);
            }
            case KeyEvent.KEYCODE_K -> {
                return top().step(-1);
            }
            case KeyEvent.KEYCODE_ESCAPE -> {
                if (pages.size() < 2) return false;
                goBack();
            }
            case KeyEvent.KEYCODE_DPAD_RIGHT, KeyEvent.KEYCODE_DPAD_LEFT -> {
                int way = code == KeyEvent.KEYCODE_DPAD_RIGHT ? 1 : -1;
                if (control) player.skip(way > 0);
                else if (player.now(state)) player.seek(Math.max(0, state[1] + way * SEEK_MS));
            }
            default -> {
                return false;
            }
        }
        return true;
    }

    private static final int SEEK_MS = 5000;

    /** Before the views, which keep some keys for themselves: a list the arrows, a button Space. */
    @Override
    public boolean dispatchKeyEvent(KeyEvent event) {
        boolean typing = getCurrentFocus() instanceof EditText;
        int code = event.getKeyCode();
        boolean arrow = code >= KeyEvent.KEYCODE_DPAD_UP && code <= KeyEvent.KEYCODE_DPAD_RIGHT;
        // A focused button would take Space for a press; Enter does that already.
        if (!typing && code == KeyEvent.KEYCODE_SPACE) {
            if (event.getAction() == KeyEvent.ACTION_DOWN && event.getRepeatCount() == 0) player.toggle();
            return true;
        }
        if (!typing && arrow && event.getAction() == KeyEvent.ACTION_DOWN) {
            if (event.isAltPressed() && code <= KeyEvent.KEYCODE_DPAD_DOWN) {
                return top().step(code == KeyEvent.KEYCODE_DPAD_DOWN ? 1 : -1);
            }
            // Up and down alone move through the rows, so the volume takes Control.
            if (event.isCtrlPressed() && code >= KeyEvent.KEYCODE_DPAD_LEFT) return shortcut(code, event);
            if (event.isCtrlPressed()) {
                getSystemService(AudioManager.class).adjustStreamVolume(AudioManager.STREAM_MUSIC,
                        code == KeyEvent.KEYCODE_DPAD_UP ? AudioManager.ADJUST_RAISE : AudioManager.ADJUST_LOWER,
                        AudioManager.FLAG_SHOW_UI);
                return true;
            }
        }
        return super.dispatchKeyEvent(event);
    }
}
