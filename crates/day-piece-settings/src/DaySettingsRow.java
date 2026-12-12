// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

// The day-piece-settings crate's Android row (docs/settings.md): a Material 3 list item in the
// preference-screen idiom. One class draws every line of a settings page: the preference row
// itself (headline, supporting text, an optional leading icon, a trailing chevron on a row that
// pushes a page), the category header above a group of rows, the footnote under one, and the
// large About header the root list starts with. Bundled here and folded into the app's Gradle
// build via [package.metadata.day.android]. The row is a DayFixed, so the Day control the Rust
// side mounts as its child (the real switch, slider or field, carrying the row's element
// id) is placed by day's layout engine exactly like any other Day child; the texts and the icon
// are the row's own, drawn from offscreen-measured TextViews and a Drawable so they never shift
// the index of a Day child. A tappable row wears the theme's `selectableItemBackground` ripple;
// day wires the click itself (`enableGesture`) when the Rust side attaches a tap, a choice
// row opens Material's single-choice dialog, the way a ListPreference does, and a text or number
// row opens a dialog holding its editor, the way an EditTextPreference does. Uses only
// day-toolkit-material's public Java surface.
package dev.daybrite.day.piece.settings;

import android.content.Context;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.graphics.Path;
import android.graphics.drawable.BitmapDrawable;
import android.graphics.drawable.Drawable;
import android.util.TypedValue;
import android.view.View;
import android.view.ViewGroup;
import android.widget.ImageView;
import android.widget.TextView;

import com.google.android.material.color.MaterialColors;

import dev.daybrite.day.bridge.DayBridge;
import dev.daybrite.day.bridge.DayFixed;

/** One line of a settings page: a preference row, a category header, a footnote or the About
 *  header. Texts and icon leading (drawn natively), a Day child or a chevron trailing. */
public final class DaySettingsRow extends DayFixed {
    /** Row styles (the Rust side's `Style`). */
    static final int STYLE_ITEM = 0, STYLE_CATEGORY = 1, STYLE_NOTE = 2, STYLE_HEADER = 3;
    /** Flag bits (the Rust side's `flags`). */
    static final int F_CHEVRON = 1, F_DESTRUCTIVE = 2, F_RIPPLE = 4,
            F_TEMPLATE_ICON = 16, F_FIRST = 32, F_PICTURE = 64, F_CHOICE = 128, F_TEXT = 256,
            F_SECURE = 512, F_NUMBER = 1024;
    /** The most values a number dialog lists one by one when it steps by more than one. */
    static final int MAX_STEPPED_VALUES = 2000;
    /** M3 list-item metrics, in dp (lib-android.rs holds the same numbers). */
    static final float PAD_H = 16f, GAP = 16f, CHEVRON = 24f, TEXT_GAP = 2f, ICON = 24f,
            HEADER_ICON = 56f, HEADER_ICON_RADIUS = 12f, PICTURE = 40f, PICTURE_RADIUS = 9f;
    static final float ITEM_PAD_V = 8f, HEADER_PAD_V = 16f, CATEGORY_TOP = 24f,
            CATEGORY_TOP_FIRST = 8f, CATEGORY_BOTTOM = 8f, NOTE_TOP = 8f, NOTE_BOTTOM = 12f;

    private final TextView headline;
    private final TextView supporting;
    private Drawable icon;
    private final int style;
    private final int flags;
    private final Paint chevronPaint = new Paint(Paint.ANTI_ALIAS_FLAG);
    private final Path chevronPath = new Path();
    private final float density;
    /** The Day node a choice row reports its pick to (DayBridge.K_SELECTION_CHANGED). */
    private final long node;
    private String[] choices = new String[0];
    private int selected = -1;
    /** A text row's value and its placeholder (`F_TEXT`). */
    private String text = "", hint = "";
    /** A number row's value, bounds and step (`F_NUMBER`). */
    private double number, low, high, step = 1;

    private DaySettingsRow(Context c, String title, String caption, String iconName, int style,
                           int flags, boolean enabled, long node) {
        super(c);
        this.style = style;
        this.flags = flags;
        this.node = node;
        density = c.getResources().getDisplayMetrics().density;
        setWillNotDraw(false);

        int onSurface = MaterialColors.getColor(c,
                com.google.android.material.R.attr.colorOnSurface, 0xFF000000);
        int onSurfaceVariant = MaterialColors.getColor(c,
                com.google.android.material.R.attr.colorOnSurfaceVariant, 0xFF444444);
        int primary = MaterialColors.getColor(c, androidx.appcompat.R.attr.colorPrimary, 0xFF6750A4);
        int error = MaterialColors.getColor(c, androidx.appcompat.R.attr.colorError, 0xFFB3261E);

        headline = new TextView(c);
        supporting = new TextView(c);
        // The texts are drawn by hand and never added as children, so they get the params a parent
        // would give them: a later setText (a language change) reads them and threw without.
        for (TextView t : new TextView[]{headline, supporting}) {
            t.setLayoutParams(new ViewGroup.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT));
        }
        switch (style) {
            case STYLE_CATEGORY:
                // The preference category: a title-small line in the primary color.
                applyAppearance(headline, com.google.android.material.R.attr.textAppearanceTitleSmall);
                headline.setTextColor(primary);
                break;
            case STYLE_HEADER:
                applyAppearance(headline, com.google.android.material.R.attr.textAppearanceTitleLarge);
                headline.setTextColor(onSurface);
                break;
            default:
                applyAppearance(headline, com.google.android.material.R.attr.textAppearanceBodyLarge);
                headline.setTextColor((flags & F_DESTRUCTIVE) != 0 ? error : onSurface);
        }
        applyAppearance(supporting, com.google.android.material.R.attr.textAppearanceBodyMedium);
        supporting.setTextColor(onSurfaceVariant);
        setTexts(title, caption);

        // The leading glyph: a staged drawable (a group's vector, the app icon, a Material Symbol
        // of day-toolkit-material's), through the bridge's own resolution. A template glyph takes the
        // list item's icon color; the app icon keeps its authored colors.
        Drawable d = null;
        if (iconName != null && !iconName.isEmpty()) {
            View iv = DayBridge.makeImage(iconName, 0, 0);
            if (iv instanceof ImageView) d = ((ImageView) iv).getDrawable();
            if (d != null) {
                d = d.mutate();
                if ((flags & F_TEMPLATE_ICON) != 0) d.setTint(onSurfaceVariant);
            }
        }
        icon = d;

        chevronPaint.setStyle(Paint.Style.STROKE);
        chevronPaint.setStrokeWidth(2f * density);
        chevronPaint.setStrokeCap(Paint.Cap.ROUND);
        chevronPaint.setStrokeJoin(Paint.Join.ROUND);
        chevronPaint.setColor(onSurfaceVariant);

        if ((flags & (F_RIPPLE | F_CHOICE | F_TEXT | F_NUMBER)) != 0) {
            // The whole row is the tap target: the themed ripple says so. Day wires the click
            // itself when the Rust side attaches a tap; a choice row opens its dialog.
            TypedValue tv = new TypedValue();
            if (c.getTheme().resolveAttribute(android.R.attr.selectableItemBackground, tv, true)) {
                Drawable ripple = c.getDrawable(tv.resourceId);
                if (ripple != null) setForeground(ripple);
            }
        }
        if ((flags & F_CHOICE) != 0) {
            // The list preference: the single-choice dialog, titled with the row, the current
            // option checked. A pick closes it and reports; Cancel changes nothing.
            setClickable(true);
            setOnClickListener(new View.OnClickListener() {
                public void onClick(View v) {
                    if (!isEnabled() || choices.length == 0) return;
                    androidx.appcompat.app.AlertDialog shown =
                            new com.google.android.material.dialog.MaterialAlertDialogBuilder(getContext())
                            .setTitle(headline.getText())
                            .setSingleChoiceItems(choices, selected, (dialog, which) -> {
                                dialog.dismiss();
                                if (which != selected) {
                                    DayBridge.nativeOnEvent(DaySettingsRow.this.node,
                                            DayBridge.K_SELECTION_CHANGED, which, null);
                                }
                            })
                            .setNegativeButton(android.R.string.cancel, null)
                            .show();
                    radios(shown.getListView());
                }
            });
        }
        if ((flags & (F_TEXT | F_NUMBER)) != 0) {
            setClickable(true);
            setOnClickListener(new View.OnClickListener() {
                public void onClick(View v) {
                    if (!isEnabled()) return;
                    if ((DaySettingsRow.this.flags & F_TEXT) != 0) editText();
                    else editNumber();
                }
            });
        }
        setRowEnabled(enabled);
    }

    /** The dialog's content inset: Material's 24 dp at the sides, 8 dp above the field. */
    private android.widget.FrameLayout dialogBody(Context c, View editor) {
        android.widget.FrameLayout body = new android.widget.FrameLayout(c);
        int side = Math.round(24 * density), top = Math.round(8 * density);
        body.setPadding(side, top, side, 0);
        body.addView(editor, new android.widget.FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
        return body;
    }

    /** The text preference's dialog: the row's title, a Material field holding the value
     *  (selected, with the keyboard up), and Cancel and OK. OK, or the keyboard's Done, reports
     *  the text; Cancel changes nothing. A secure row hides the characters behind the field's
     *  show-password toggle. */
    private void editText() {
        com.google.android.material.dialog.MaterialAlertDialogBuilder builder =
                new com.google.android.material.dialog.MaterialAlertDialogBuilder(getContext());
        Context c = builder.getContext();
        com.google.android.material.textfield.TextInputLayout box =
                new com.google.android.material.textfield.TextInputLayout(c);
        final com.google.android.material.textfield.TextInputEditText edit =
                new com.google.android.material.textfield.TextInputEditText(box.getContext());
        edit.setSingleLine(true);
        edit.setImeOptions(android.view.inputmethod.EditorInfo.IME_ACTION_DONE);
        if ((flags & F_SECURE) != 0) {
            edit.setInputType(android.text.InputType.TYPE_CLASS_TEXT
                    | android.text.InputType.TYPE_TEXT_VARIATION_PASSWORD);
            box.setEndIconMode(com.google.android.material.textfield.TextInputLayout.END_ICON_PASSWORD_TOGGLE);
        }
        // The box is a LinearLayout underneath and casts its field's params to that class.
        box.addView(edit, new android.widget.LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
        // The dialog's title names the value, so the box floats no label of its own.
        box.setHintEnabled(false);
        edit.setHint(hint);
        edit.setText(text);
        edit.selectAll();
        final androidx.appcompat.app.AlertDialog shown = builder
                .setTitle(headline.getText())
                .setView(dialogBody(c, box))
                .setNegativeButton(android.R.string.cancel, null)
                .setPositiveButton(android.R.string.ok, (dialog, which) -> commitText(edit))
                .create();
        edit.setOnEditorActionListener((view, action, event) -> {
            if (action != android.view.inputmethod.EditorInfo.IME_ACTION_DONE) return false;
            commitText(edit);
            shown.dismiss();
            return true;
        });
        if (shown.getWindow() != null) {
            shown.getWindow().setSoftInputMode(
                    android.view.WindowManager.LayoutParams.SOFT_INPUT_STATE_ALWAYS_VISIBLE);
        }
        shown.show();
        edit.requestFocus();
    }

    private void commitText(android.widget.EditText edit) {
        String now = edit.getText() == null ? "" : edit.getText().toString();
        if (!now.equals(text)) {
            DayBridge.nativeOnEvent(node, DayBridge.K_TEXT_CHANGED, 0, now);
        }
    }

    /** The number preference's dialog: the row's title over the platform's number wheel, at the
     *  current value, and Cancel and OK. OK reports the value as a slider's release would. */
    private void editNumber() {
        com.google.android.material.dialog.MaterialAlertDialogBuilder builder =
                new com.google.android.material.dialog.MaterialAlertDialogBuilder(getContext());
        Context c = builder.getContext();
        final android.widget.NumberPicker wheel = new android.widget.NumberPicker(c);
        long count = step > 0 ? (long) Math.floor((high - low) / step) + 1 : 1;
        // Whole steps of one pick the number itself; a larger step lists each value it reaches,
        // up to a bound past which the wheel takes every number and OK rounds to a step.
        final boolean listed = step != 1 && count <= MAX_STEPPED_VALUES;
        if (listed) {
            String[] shownValues = new String[(int) count];
            for (int i = 0; i < count; i++) shownValues[i] = format(low + i * step);
            wheel.setMinValue(0);
            wheel.setMaxValue((int) count - 1);
            wheel.setDisplayedValues(shownValues);
            wheel.setValue((int) Math.max(0, Math.min(count - 1, Math.round((number - low) / step))));
        } else {
            wheel.setMinValue((int) Math.ceil(low));
            wheel.setMaxValue((int) Math.floor(high));
            wheel.setValue((int) Math.max(wheel.getMinValue(),
                    Math.min(wheel.getMaxValue(), Math.round(number))));
        }
        wheel.setWrapSelectorWheel(false);
        wheel.setDescendantFocusability(ViewGroup.FOCUS_BLOCK_DESCENDANTS);
        android.widget.FrameLayout body = new android.widget.FrameLayout(c);
        body.setPadding(0, Math.round(8 * density), 0, 0);
        body.addView(wheel, new android.widget.FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT,
                android.view.Gravity.CENTER_HORIZONTAL));
        builder.setTitle(headline.getText())
                .setView(body)
                .setNegativeButton(android.R.string.cancel, null)
                .setPositiveButton(android.R.string.ok, (dialog, which) -> {
                    double picked;
                    if (listed) {
                        picked = low + wheel.getValue() * step;
                    } else if (step > 0 && step != 1) {
                        picked = Math.min(high, low + Math.round((wheel.getValue() - low) / step) * step);
                    } else {
                        picked = wheel.getValue();
                    }
                    if (picked != number) {
                        DayBridge.nativeOnEvent(node, DayBridge.K_VALUE_CHANGED, picked, null);
                        DayBridge.nativeOnEvent(node, DayBridge.K_VALUE_COMMITTED, picked, null);
                    }
                })
                .show();
    }

    /** A number as the row shows it: whole numbers without a fraction. */
    private static String format(double v) {
        return v == Math.rint(v) ? Long.toString((long) v) : Double.toString(v);
    }

    /** The radio glyph on each row of a single-choice dialog. Material's row layout names it
     *  through an AppCompat attribute that only an AppCompat inflater applies, and this host's
     *  inflater leaves the rows plain CheckedTextViews: the list showed bare labels. Each row
     *  takes the theme's own radio indicator, which follows the row's checked state. */
    private static void radios(android.widget.ListView list) {
        if (list == null) return;
        for (int i = 0; i < list.getChildCount(); i++) radio(list.getChildAt(i));
        list.setOnHierarchyChangeListener(new ViewGroup.OnHierarchyChangeListener() {
            public void onChildViewAdded(View parent, View child) { radio(child); }
            public void onChildViewRemoved(View parent, View child) {}
        });
    }

    private static void radio(View row) {
        if (!(row instanceof android.widget.CheckedTextView)) return;
        TextView t = (TextView) row;
        if (t.getCompoundDrawablesRelative()[0] != null) return;
        android.content.res.TypedArray a = row.getContext().obtainStyledAttributes(
                new int[] { android.R.attr.listChoiceIndicatorSingle });
        Drawable d = a.getDrawable(0);
        a.recycle();
        if (d == null) return;
        t.setCompoundDrawablesRelativeWithIntrinsicBounds(d, null, null, null);
        t.setCompoundDrawablePadding(Math.round(20 * row.getResources().getDisplayMetrics().density));
    }

    private static void applyAppearance(TextView t, int attr) {
        TypedValue tv = new TypedValue();
        if (t.getContext().getTheme().resolveAttribute(attr, tv, true) && tv.resourceId != 0) {
            t.setTextAppearance(tv.resourceId);
        }
    }

    // --- the factory and commands the Rust arm calls (lib-android.rs) ---

    public static View makeRow(String title, String caption, String icon, int style, int flags,
                               boolean enabled, long node) {
        return new DaySettingsRow(DayBridge.ctx, title, caption, icon, style, flags, enabled, node);
    }

    /** A choice row's options (newline-joined) and the selected one. */
    public static void setRowChoice(View v, String joined, int selected) {
        if (!(v instanceof DaySettingsRow)) return;
        DaySettingsRow r = (DaySettingsRow) v;
        r.choices = joined.isEmpty() ? new String[0] : joined.split("\n", -1);
        r.selected = selected;
    }

    /** A text row's value and placeholder (`F_TEXT`). */
    public static void setRowText(View v, String text, String hint) {
        if (!(v instanceof DaySettingsRow)) return;
        DaySettingsRow r = (DaySettingsRow) v;
        r.text = text == null ? "" : text;
        r.hint = hint == null ? "" : hint;
    }

    /** A number row's value, bounds and step (`F_NUMBER`). */
    public static void setRowNumber(View v, double value, double low, double high, double step) {
        if (!(v instanceof DaySettingsRow)) return;
        DaySettingsRow r = (DaySettingsRow) v;
        r.number = value;
        r.low = low;
        r.high = high;
        r.step = step;
    }

    public static void setRowTexts(View v, String title, String caption) {
        if (v instanceof DaySettingsRow) ((DaySettingsRow) v).setTexts(title, caption);
    }

    public static void setRowEnabled(View v, boolean on) {
        if (v instanceof DaySettingsRow) ((DaySettingsRow) v).setRowEnabled(on);
    }

    /** The leading picture from encoded bytes (a PNG or JPEG thumbnail). Bytes the platform
     *  cannot decode leave the picture slot empty. */
    public static void setRowPicture(View v, byte[] bytes) {
        if (!(v instanceof DaySettingsRow) || bytes == null) return;
        DaySettingsRow r = (DaySettingsRow) v;
        Bitmap b = BitmapFactory.decodeByteArray(bytes, 0, bytes.length);
        if (b == null) return;
        r.icon = new BitmapDrawable(r.getResources(), b);
        if (!r.isEnabled()) r.icon.setAlpha(97);
        r.invalidate();
    }

    /** The natural (unwrapped) width of the text block, in dp. */
    public static float rowTextWidth(View v) {
        if (!(v instanceof DaySettingsRow)) return 0f;
        DaySettingsRow r = (DaySettingsRow) v;
        return Math.max(r.natural(r.headline), r.natural(r.supporting)) / r.density;
    }

    /** The text block's height when wrapped at `wDp`, in dp (0 when both lines are empty). */
    public static float rowTextHeight(View v, float wDp) {
        if (!(v instanceof DaySettingsRow)) return 0f;
        DaySettingsRow r = (DaySettingsRow) v;
        return r.textHeight(Math.max(0, Math.round(wDp * r.density))) / r.density;
    }

    // --- the row itself ---

    private void setTexts(String title, String caption) {
        headline.setText(title);
        headline.setVisibility(title.isEmpty() ? GONE : VISIBLE);
        supporting.setText(caption);
        supporting.setVisibility(caption.isEmpty() ? GONE : VISIBLE);
        setContentDescription(title.isEmpty() ? caption
                : caption.isEmpty() ? title : title + ". " + caption);
        invalidate();
    }

    private void setRowEnabled(boolean on) {
        // M3 disabled content: 38% opacity on the texts and the icon; the Day control greys
        // itself. A disabled row neither ripples nor fires its click.
        float alpha = on ? 1f : 0.38f;
        headline.setAlpha(alpha);
        supporting.setAlpha(alpha);
        if (icon != null) icon.setAlpha(on ? 255 : 97);
        setEnabled(on);
        invalidate();
    }

    private int natural(TextView t) {
        if (t.getVisibility() == GONE) return 0;
        t.measure(MeasureSpec.makeMeasureSpec(0, MeasureSpec.UNSPECIFIED),
                  MeasureSpec.makeMeasureSpec(0, MeasureSpec.UNSPECIFIED));
        return t.getMeasuredWidth();
    }

    /** Measures both texts wrapped at `wPx` and returns the block height (lines plus gap). */
    private int textHeight(int wPx) {
        int h = 0;
        int lines = 0;
        for (TextView t : new TextView[]{headline, supporting}) {
            if (t.getVisibility() == GONE) continue;
            t.measure(MeasureSpec.makeMeasureSpec(wPx, MeasureSpec.AT_MOST),
                      MeasureSpec.makeMeasureSpec(0, MeasureSpec.UNSPECIFIED));
            h += t.getMeasuredHeight();
            lines++;
        }
        if (lines == 2) h += Math.round(TEXT_GAP * density);
        return h;
    }

    private boolean picture() {
        return (flags & F_PICTURE) != 0;
    }

    private float iconSize() {
        return style == STYLE_HEADER ? HEADER_ICON : picture() ? PICTURE : ICON;
    }

    /** Where the text column starts: past the padding and the icon slot. A picture row keeps
     *  its slot while the picture is absent, so its texts line up with its neighbors'. */
    private int textLeft() {
        int x = Math.round(PAD_H * density);
        if (icon != null || picture()) x += Math.round((iconSize() + GAP) * density);
        return x;
    }

    /** The text column's trailing edge, measured from the leading edge as {@link #textLeft} is:
     *  short of a Day child that shares its vertical band, and of the chevron. A right-to-left
     *  row has its control on the left, so a child's distance is taken from the right there;
     *  taking its left edge in both directions left Arabic rows a column of no width, and
     *  their titles were never drawn. */
    private int textRight(int textTop, int textBottom) {
        int right = getWidth() - Math.round(PAD_H * density);
        if ((flags & F_CHEVRON) != 0) right -= Math.round((CHEVRON + GAP) * density);
        int gap = Math.round(GAP * density);
        boolean rtl = getLayoutDirection() == LAYOUT_DIRECTION_RTL;
        for (int i = 0; i < getChildCount(); i++) {
            View c = getChildAt(i);
            if (c.getVisibility() == GONE) continue;
            boolean overlaps = c.getTop() < textBottom && c.getBottom() > textTop;
            int near = rtl ? getWidth() - c.getRight() : c.getLeft();
            if (overlaps) right = Math.min(right, near - gap);
        }
        return right;
    }

    /** The top padding of a header-style line (a category, a footnote). */
    private int lineTop() {
        float dp = style == STYLE_CATEGORY
                ? ((flags & F_FIRST) != 0 ? CATEGORY_TOP_FIRST : CATEGORY_TOP)
                : NOTE_TOP;
        return Math.round(dp * density);
    }

    @Override protected void onDraw(Canvas canvas) {
        super.onDraw(canvas);
        int padV = Math.round((style == STYLE_HEADER ? HEADER_PAD_V : ITEM_PAD_V) * density);
        int left = textLeft();
        boolean chevron = (flags & F_CHEVRON) != 0;
        // First pass at the full width to find the band the texts occupy, then narrow the
        // column past any Day child beside it and lay the lines out for real.
        int fullW = Math.max(0, getWidth() - left - Math.round(PAD_H * density)
                - (chevron ? Math.round((CHEVRON + GAP) * density) : 0));
        int th = textHeight(fullW);
        boolean beside = false;
        for (int i = 0; i < getChildCount(); i++) {
            View c = getChildAt(i);
            if (c.getVisibility() != GONE && c.getTop() < padV + th) { beside = true; break; }
        }
        int right = textRight(padV, padV + th);
        int w = Math.max(0, right - left);
        th = textHeight(w);
        int y;
        if (style == STYLE_CATEGORY || style == STYLE_NOTE) {
            y = lineTop();
        } else {
            // Beside a control (or alone): centered in the row. Above a stacked control: at the top.
            boolean centered = beside || getChildCount() == 0;
            y = centered ? Math.max(padV, (getHeight() - th) / 2) : padV;
        }
        boolean rtl = getLayoutDirection() == LAYOUT_DIRECTION_RTL;
        int textTop = y;
        for (TextView t : new TextView[]{headline, supporting}) {
            if (t.getVisibility() == GONE) continue;
            int tw = Math.min(w, t.getMeasuredWidth());
            int x = rtl ? getWidth() - left - tw : left;
            t.layout(0, 0, tw, t.getMeasuredHeight());
            canvas.save();
            canvas.translate(x, y);
            t.draw(canvas);
            canvas.restore();
            y += t.getMeasuredHeight() + Math.round(TEXT_GAP * density);
        }
        if (icon != null) {
            // Centered on the text block, in the leading slot.
            int size = Math.round(iconSize() * density);
            int iconLeft = rtl ? getWidth() - Math.round(PAD_H * density) - size
                    : Math.round(PAD_H * density);
            int iconTop = textTop + (th - size) / 2;
            if (style == STYLE_HEADER) iconTop = Math.max(padV, (getHeight() - size) / 2);
            icon.setBounds(iconLeft, iconTop, iconLeft + size, iconTop + size);
            if (style == STYLE_HEADER || picture()) {
                // The app icon as a rounded tile, the launcher's shape; a picture likewise.
                float r = (style == STYLE_HEADER ? HEADER_ICON_RADIUS : PICTURE_RADIUS) * density;
                canvas.save();
                Path clip = new Path();
                clip.addRoundRect(iconLeft, iconTop, iconLeft + size, iconTop + size, r, r, Path.Direction.CW);
                canvas.clipPath(clip);
                icon.draw(canvas);
                canvas.restore();
            } else {
                icon.draw(canvas);
            }
        }
        if (chevron) {
            float size = CHEVRON * density;
            float cx = rtl ? Math.round(PAD_H * density) + size / 2f
                    : getWidth() - Math.round(PAD_H * density) - size / 2f;
            float cy = getHeight() / 2f;
            float half = 5f * density;
            float dir = rtl ? -1f : 1f;
            chevronPath.reset();
            chevronPath.moveTo(cx - dir * half / 2f, cy - half);
            chevronPath.lineTo(cx + dir * half / 2f, cy);
            chevronPath.lineTo(cx - dir * half / 2f, cy + half);
            canvas.drawPath(chevronPath, chevronPaint);
        }
    }
}
