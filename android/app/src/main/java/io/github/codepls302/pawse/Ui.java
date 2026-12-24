package io.github.codepls302.pawse;

import android.content.Context;
import android.content.res.ColorStateList;
import android.graphics.Color;
import android.graphics.Outline;
import android.graphics.Typeface;
import android.graphics.drawable.ColorDrawable;
import android.graphics.drawable.Drawable;
import android.graphics.drawable.GradientDrawable;
import android.graphics.drawable.RippleDrawable;
import android.text.TextUtils;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.view.ViewOutlineProvider;
import android.widget.AbsListView;
import android.widget.EditText;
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
    static final int MATCH = ViewGroup.LayoutParams.MATCH_PARENT, WRAP = ViewGroup.LayoutParams.WRAP_CONTENT;

    /** The faces and the text size the listener chose, see {@link Fonts}. */
    static Typeface plain = Typeface.DEFAULT, medium = Typeface.create("sans-serif-medium", Typeface.NORMAL);
    static float textScale = 1;

    private static final int FILLED = 100, PILL = 101, BOX = 102, FIELD = 103;

    private final Context context;
    final float dp;

    Ui(Context context) {
        this.context = context;
        dp = context.getResources().getDisplayMetrics().density;
    }

    int px(float size) {
        return Math.round(size * dp);
    }

    /** One line, cut off at the end. */
    TextView text(CharSequence value, float sp, int role, boolean bold) {
        TextView view = new TextView(context);
        view.setText(value);
        view.setTextSize(sp * textScale);
        view.setMaxLines(1);
        view.setEllipsize(TextUtils.TruncateAt.END);
        view.setTypeface(bold ? medium : plain);
        return colored(view, role);
    }

    /** As many lines as it takes. */
    TextView prose(CharSequence value, float sp, int role) {
        TextView view = text(value, sp, role, false);
        view.setMaxLines(Integer.MAX_VALUE);
        view.setEllipsize(null);
        view.setLineSpacing(0, 1.15f);
        return view;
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
        TextView view = text(label, 14, filled ? FILLED : PILL, true);
        view.setGravity(Gravity.CENTER);
        view.setPadding(px(20), px(4), px(20), px(4));
        view.setMinHeight(px(44));
        view.setOnClickListener(click);
        return view;
    }

    EditText field(String hint, String value) {
        EditText view = new EditText(context);
        view.setHint(hint);
        view.setText(value);
        view.setTextSize(16 * textScale);
        view.setTypeface(plain);
        view.setPadding(px(14), px(11), px(14), px(11));
        return colored(view, FIELD);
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

    /** A column on a rounded surface. */
    LinearLayout box(View... children) {
        return colored(column(children), BOX);
    }

    LinearLayout.LayoutParams size(int width, int height) {
        return new LinearLayout.LayoutParams(width, height);
    }

    /** Takes what is left of a row. */
    LinearLayout.LayoutParams rest() {
        return new LinearLayout.LayoutParams(0, WRAP, 1);
    }

    LinearLayout.LayoutParams below(float gap) {
        LinearLayout.LayoutParams params = size(MATCH, WRAP);
        params.topMargin = px(gap);
        return params;
    }

    static void round(View view, float radius) {
        view.setClipToOutline(true);
        view.setOutlineProvider(new ViewOutlineProvider() {
            @Override
            public void getOutline(View view, Outline outline) {
                outline.setRoundRect(0, 0, view.getWidth(), view.getHeight(), radius);
            }
        });
    }

    static Drawable ripple(Drawable content, Drawable mask) {
        return new RippleDrawable(ColorStateList.valueOf(0x33888888), content, mask);
    }

    /** For something as wide as the page that can be pressed. */
    static void pressable(View view, View.OnClickListener click) {
        view.setBackground(ripple(null, new ColorDrawable(Color.WHITE)));
        view.setOnClickListener(click);
    }

    void prepare(AbsListView list) {
        list.setSelector(ripple(null, new ColorDrawable(Color.WHITE)));
        list.setDrawSelectorOnTop(true);
        list.setFastScrollEnabled(true);
        list.setScrollBarStyle(View.SCROLLBARS_OUTSIDE_OVERLAY);
        list.setClipToPadding(false);
    }

    static <V extends View> V colored(V view, int role) {
        view.setTag(role);
        paint(view, role);
        return view;
    }

    static void restyle(View view) {
        if (view.getTag() instanceof Integer role) paint(view, role);
        else if (view.willNotDraw()) view.setBackground(view.getBackground());
        else view.invalidate();
        if (view instanceof ViewGroup group) {
            for (int i = 0; i < group.getChildCount(); i++) restyle(group.getChildAt(i));
        }
    }

    private GradientDrawable shape(float radius, int color) {
        return shape(radius * dp, color, 0);
    }

    static GradientDrawable shape(float radius, int color, int line) {
        GradientDrawable shape = new GradientDrawable();
        shape.setCornerRadius(radius);
        shape.setColor(color);
        if (line != 0) shape.setStroke(line, Theme.color(Theme.LINE));
        return shape;
    }

    private static void paint(View view, int role) {
        float dp = view.getResources().getDisplayMetrics().density;
        if (role == FILLED || role == PILL) {
            Drawable pill = shape(1000, Theme.color(role == FILLED ? Theme.ACCENT : Theme.SURFACE), 0);
            ((TextView) view).setTextColor(Theme.color(role == FILLED ? Theme.ON_ACCENT : Theme.ON_SURFACE));
            view.setBackground(ripple(pill, pill));
            return;
        }
        if (role == BOX) {
            int fill = Theme.faded(Theme.color(Theme.SURFACE), 150);
            view.setBackground(shape(14 * dp, fill, 0));
            return;
        }
        if (role == FIELD) {
            // Setting a background resets the padding.
            int left = view.getPaddingLeft(), top = view.getPaddingTop();
            view.setBackground(shape(10 * dp, Theme.faded(Theme.color(Theme.SURFACE), 150), Math.round(dp)));
            view.setPadding(left, top, left, top);
            role = Theme.TEXT;
        }
        ColorStateList color = ColorStateList.valueOf(Theme.color(role));
        int accent = Theme.color(Theme.ACCENT), muted = Theme.color(Theme.MUTED);
        if (view instanceof ImageView image) {
            image.setImageTintList(color);
        } else if (view instanceof SeekBar bar) {
            bar.setProgressTintList(color);
            bar.setThumbTintList(color);
            bar.setProgressBackgroundTintList(ColorStateList.valueOf(muted));
        } else if (view instanceof TextView text) {
            text.setTextColor(color);
            text.setHintTextColor(muted);
            if (view instanceof EditText) {
                text.setHighlightColor(Theme.faded(accent, 80));
                if (android.os.Build.VERSION.SDK_INT >= 29) {
                    text.setTextCursorDrawable(cursor(dp, accent));
                }
            }
            if (view instanceof Switch toggle) {
                int[][] states = {{android.R.attr.state_checked}, {}};
                toggle.setThumbTintList(new ColorStateList(states, new int[] {accent, muted}));
                toggle.setTrackTintList(new ColorStateList(states,
                        new int[] {Theme.faded(accent, 110), Theme.color(Theme.LINE)}));
            }
        } else {
            view.setBackgroundColor(Theme.color(role));
        }
    }

    private static Drawable cursor(float dp, int color) {
        GradientDrawable cursor = shape(0, color, 0);
        cursor.setSize(Math.round(2 * dp), 0);
        return cursor;
    }
}
