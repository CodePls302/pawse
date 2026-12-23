package io.github.codepls302.pawse;

import android.content.Context;
import android.content.res.ColorStateList;
import android.graphics.Color;
import android.graphics.Typeface;
import android.graphics.drawable.ColorDrawable;
import android.graphics.drawable.Drawable;
import android.graphics.drawable.GradientDrawable;
import android.graphics.drawable.RippleDrawable;
import android.text.TextUtils;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.widget.AbsListView;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.SeekBar;
import android.widget.Switch;
import android.widget.TextView;

/**
 * Builds the few kinds of view there are. A view's tag is its colour from {@link Theme}, so
 * a change of theme is a walk over what is on screen, with nothing rebuilt.
 */
final class Ui {
    static final Typeface MEDIUM = Typeface.create("sans-serif-medium", Typeface.NORMAL);
    static final int MATCH = ViewGroup.LayoutParams.MATCH_PARENT, WRAP = ViewGroup.LayoutParams.WRAP_CONTENT;

    private final Context context;
    final float dp;

    Ui(Context context) {
        this.context = context;
        dp = context.getResources().getDisplayMetrics().density;
    }

    int px(float size) {
        return Math.round(size * dp);
    }

    TextView text(CharSequence value, float sp, int role, boolean medium) {
        TextView view = new TextView(context);
        view.setText(value);
        view.setTextSize(sp);
        view.setMaxLines(1);
        view.setEllipsize(TextUtils.TruncateAt.END);
        if (medium) view.setTypeface(MEDIUM);
        return colored(view, role);
    }

    ImageView icon(int drawable, String label, int role, View.OnClickListener click) {
        ImageView view = new ImageView(context);
        view.setImageResource(drawable);
        view.setScaleType(ImageView.ScaleType.FIT_CENTER);
        view.setContentDescription(label);
        view.setTooltipText(label);
        view.setBackground(ripple(null, null));
        view.setPadding(px(12), px(12), px(12), px(12));
        view.setOnClickListener(click);
        return colored(view, role);
    }

    /** A pill: filled with the accent colour, or quiet. */
    TextView button(String label, boolean filled, View.OnClickListener click) {
        TextView view = text(label, 14, filled ? FILLED : QUIET, true);
        view.setGravity(Gravity.CENTER);
        view.setPadding(px(22), 0, px(22), 0);
        view.setMinHeight(px(44));
        view.setOnClickListener(click);
        restyle(view);
        return view;
    }

    LinearLayout row(View... children) {
        LinearLayout row = new LinearLayout(context);
        row.setGravity(Gravity.CENTER_VERTICAL);
        for (View child : children) row.addView(child);
        return row;
    }

    LinearLayout column(View... children) {
        LinearLayout column = new LinearLayout(context);
        column.setOrientation(LinearLayout.VERTICAL);
        for (View child : children) column.addView(child);
        return column;
    }

    LinearLayout.LayoutParams size(int width, int height) {
        return new LinearLayout.LayoutParams(width, height);
    }

    /** Takes what is left of a row. */
    LinearLayout.LayoutParams rest() {
        return new LinearLayout.LayoutParams(0, WRAP, 1);
    }

    static Drawable ripple(Drawable content, Drawable mask) {
        return new RippleDrawable(ColorStateList.valueOf(0x33888888), content, mask);
    }

    void prepare(AbsListView list) {
        list.setSelector(ripple(null, new ColorDrawable(Color.WHITE)));
        list.setDrawSelectorOnTop(true);
        list.setFastScrollEnabled(true);
        list.setScrollBarStyle(View.SCROLLBARS_OUTSIDE_OVERLAY);
        list.setClipToPadding(false);
    }

    private static final int FILLED = 100, QUIET = 101;

    static <V extends View> V colored(V view, int role) {
        view.setTag(role);
        paint(view, role);
        return view;
    }

    static void restyle(View view) {
        if (view.getTag() instanceof Integer role) paint(view, role);
        else if (view instanceof RowView || view instanceof SpectrumView) view.invalidate();
        if (view instanceof ViewGroup group) {
            for (int i = 0; i < group.getChildCount(); i++) restyle(group.getChildAt(i));
        }
    }

    private static void paint(View view, int role) {
        ColorStateList color = ColorStateList.valueOf(Theme.color(role));
        if (role == FILLED || role == QUIET) {
            GradientDrawable pill = new GradientDrawable();
            pill.setCornerRadius(1000);
            pill.setColor(role == FILLED ? Theme.accent : Theme.surface);
            ((TextView) view).setTextColor(role == FILLED ? Theme.onAccent : Theme.text);
            view.setBackground(ripple(pill, pill));
        } else if (view instanceof ImageView image) {
            image.setImageTintList(color);
        } else if (view instanceof SeekBar bar) {
            bar.setProgressTintList(color);
            bar.setThumbTintList(color);
            bar.setProgressBackgroundTintList(ColorStateList.valueOf(Theme.muted));
        } else if (view instanceof TextView text) {
            text.setTextColor(color);
            text.setHintTextColor(Theme.muted);
            if (view instanceof Switch toggle) {
                int[][] states = {{android.R.attr.state_checked}, {}};
                toggle.setThumbTintList(new ColorStateList(states, new int[] {Theme.accent, Theme.muted}));
                toggle.setTrackTintList(new ColorStateList(states,
                        new int[] {Theme.faded(Theme.accent, 110), Theme.line}));
            }
        } else {
            view.setBackgroundColor(Theme.color(role));
        }
    }
}
