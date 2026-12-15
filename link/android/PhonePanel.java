package icu.demacia1314.codex;

import android.content.Context;
import android.content.res.ColorStateList;
import android.graphics.*;
import android.graphics.drawable.*;
import android.os.SystemClock;
import android.view.Gravity;
import android.view.View;
import android.widget.*;

/** A single Phone Use decision. Untrusted app labels are confined to the
 * scrollable body. The close, deny and action buttons never scroll with it. */
final class PhonePanel extends LinearLayout {
    private final boolean light;
    private final Typeface font;
    private final int ink, muted, accent, tile, red;
    private final LinearLayout list, header, footer;
    private final ScrollView detail;
    private long attached;
    private boolean done;
    PhonePanel(Context c, boolean light, Typeface font, String title, String stop, Runnable onStop) {
        super(c);
        this.light = light;
        this.font = font;
        ink = light ? 0xff14212d : 0xffedf6f6;
        muted = light ? 0xff465d67 : 0xffa6b8c1;
        accent = light ? 0xff00684c : 0xff49edb1;
        tile = light ? 0xffe5eff2 : 0xff1b292f;
        red = light ? 0xffa0223b : 0xffff92a4;
        setOrientation(VERTICAL);
        setPadding(dp(12), dp(3), dp(12), dp(12));
        header = row();
        int res = getResources().getIdentifier("terminal", "drawable", c.getPackageName());
        if (res != 0) {
            ImageView mark = new ImageView(c);
            mark.setImageResource(res);
            LayoutParams lp = new LayoutParams(dp(38), dp(38));
            lp.leftMargin = -dp(6);
            header.addView(mark, lp);
        }
        header.addView(text(title, 15, ink, true), new LayoutParams(0, -2, 1));
        header.addView(button(stop, red, 0, onStop, false));
        addView(header, -1, -2);
        View rule = new View(c);
        rule.setBackgroundColor(light ? 0xffc1d7db : 0xff2c4149);
        addView(rule, -1, dp(1));
        detail = new ScrollView(c);
        detail.setScrollBarSize(dp(2));
        detail.setOverScrollMode(OVER_SCROLL_IF_CONTENT_SCROLLS);
        detail.setVerticalFadingEdgeEnabled(true);
        detail.setFadingEdgeLength(dp(5));
        list = new LinearLayout(c);
        list.setOrientation(VERTICAL);
        list.setPadding(0, dp(9), 0, dp(6));
        detail.addView(list, -1, -2);
        addView(detail, -1, -2);
        footer = row();
        addView(footer, -1, -2);
    }
    private int dp(int n) { return Math.round(n * getResources().getDisplayMetrics().density); }
    private LinearLayout row() {
        LinearLayout r = new LinearLayout(getContext());
        r.setGravity(Gravity.CENTER_VERTICAL);
        return r;
    }
    private TextView text(String value, float size, int color, boolean bold) {
        TextView v = new TextView(getContext());
        v.setText(value);
        v.setTextSize(size);
        v.setTextColor(color);
        v.setTypeface(font, bold ? Typeface.BOLD : Typeface.NORMAL);
        v.setIncludeFontPadding(false);
        v.setTextDirection(TEXT_DIRECTION_FIRST_STRONG_LTR);
        return v;
    }
    private TextView button(String value, int ink, int fill, Runnable choose, boolean positive) {
        TextView v = text(value, 14, ink, true);
        v.setPadding(dp(8), dp(5), dp(8), dp(5));
        v.setGravity(Gravity.CENTER);
        v.setMinWidth(dp(46)); v.setMinHeight(dp(46));
        v.setFilterTouchesWhenObscured(true);
        GradientDrawable base = new GradientDrawable();
        base.setCornerRadius(dp(7));
        base.setColor(fill);
        v.setBackground(new RippleDrawable(ColorStateList.valueOf(0x29000000 | (ink & 0xffffff)),
            fill == 0 ? null : base, null));
        v.setOnClickListener(b -> {
            if (done || !isAttachedToWindow()) return;
            // Don't let the same double tap approve two different requests.
            if (positive && SystemClock.uptimeMillis() - attached < 240) return;
            // During the second inspection the user can still deny or stop.
            if (positive) {
                if (!b.isEnabled()) return;
                b.setEnabled(false);
                v.setText("…");
            } else done = true;
            choose.run();
        });
        return v;
    }
    @Override protected void onAttachedToWindow() {
        super.onAttachedToWindow();
        attached = SystemClock.uptimeMillis();
    }
    void app(String pkg) {
        TextView name = text(pkg, 13, accent, true);
        name.setPadding(dp(2), 0, dp(2), dp(6));
        list.addView(name, -1, -2);
    }
    void note(String value) {
        TextView v = text(value, 14, ink, false);
        v.setPadding(dp(2), dp(3), dp(2), dp(7));
        list.addView(v, -1, -2);
    }
    void control(int index, String name, String action) {
        LinearLayout line = row();
        line.setPadding(dp(8), dp(6), dp(8), dp(6));
        GradientDrawable bg = new GradientDrawable();
        bg.setColor(tile); bg.setCornerRadius(dp(5));
        line.setBackground(bg);
        if (index >= 0) {
            TextView id = text(String.valueOf(index), 13, light ? 0xff6245a2 : 0xffc4afff, true);
            id.setGravity(Gravity.CENTER);
            line.addView(id, dp(24), -2);
        }
        LinearLayout body = new LinearLayout(getContext());
        body.setOrientation(VERTICAL);
        body.setPadding(dp(4), 0, dp(3), 0);
        if (!name.isEmpty()) body.addView(text(name, 14, ink, true), -1, -2);
        if (!action.isEmpty()) body.addView(text(action, 12, muted, false), -1, -2);
        line.addView(body, new LayoutParams(0, -2, 1));
        LayoutParams lp = new LayoutParams(-1, -2);
        lp.bottomMargin = dp(5);
        list.addView(line, lp);
    }
    void actions(String deny, Runnable reject, String yes, Runnable confirm) {
        LayoutParams left = new LayoutParams(0, -2, .36f);
        left.rightMargin = dp(7);
        footer.addView(button(deny, ink, tile, reject, false), left);
        footer.addView(button(yes, light ? Color.WHITE : 0xff062d23,
            light ? 0xff007254 : 0xff32e7a1, confirm, true), new LayoutParams(0, -2, .64f));
    }
    boolean fits() {
        return detail.getMeasuredHeight() >= dp(36) && getMeasuredHeight() >=
            getPaddingTop() + header.getMeasuredHeight() + detail.getMeasuredHeight()
                + footer.getMeasuredHeight() + dp(1) + getPaddingBottom();
    }
    @Override protected void onMeasure(int width, int height) {
        // Reserve space for all decisions even in landscape or with large type.
        int inner = Math.max(1, MeasureSpec.getSize(width) - getPaddingLeft() - getPaddingRight());
        int lineWidth = MeasureSpec.makeMeasureSpec(inner, MeasureSpec.EXACTLY);
        header.measure(lineWidth, 0);
        footer.measure(lineWidth, 0);
        int reserve = header.getMeasuredHeight() + footer.getMeasuredHeight()
            + getPaddingTop() + getPaddingBottom() + dp(1);
        int limit = MeasureSpec.getMode(height) == MeasureSpec.UNSPECIFIED ? dp(256)
            : Math.max(1, Math.min(dp(256), MeasureSpec.getSize(height) - reserve));
        detail.measure(lineWidth, MeasureSpec.makeMeasureSpec(limit, MeasureSpec.AT_MOST));
        detail.getLayoutParams().height = detail.getMeasuredHeight();
        super.onMeasure(width, height);
    }
}
