// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

// The picker piece's Android factory, bundled with the day-piece-picker crate and pulled into the
// app's Gradle build automatically (via [package.metadata.day.android] → day-pieces.json), with no
// edits to day-toolkit-material. It uses only day-toolkit-material's public Java surface: DayBridge.ctx (the Android
// Context) and DayBridge.nativeOnEvent (the event trampoline). This is the reference pattern for a
// standalone piece that carries both its front-end (Rust) and its backend (Java) toolkit code.
package dev.daybrite.day.piece.picker;

import android.text.InputType;
import android.view.View;
import android.view.ViewGroup;
import android.widget.LinearLayout;
import android.widget.RadioGroup;
import android.widget.TextView;

import com.google.android.material.button.MaterialButton;
import com.google.android.material.button.MaterialButtonToggleGroup;
import com.google.android.material.radiobutton.MaterialRadioButton;
import com.google.android.material.textfield.MaterialAutoCompleteTextView;
import com.google.android.material.textfield.TextInputLayout;

import java.util.Collections;
import java.util.Set;
import java.util.WeakHashMap;

import dev.daybrite.day.bridge.DayBridge;

public final class DayPicker {
    // style 0 = menu (Material's exposed dropdown menu), 1 = segmented (a connected button
    // group with one button checked), 2 = inline (a RadioGroup of Material radio buttons). All
    // report selection via DayBridge.nativeOnEvent kind 4 (SelectionChanged), like any
    // built-in. A disabled picker (PickerProps::enabled false) is built enabled and then
    // switched off, the same path PickerPatch::Enabled takes. `label` is the form row's label
    // (PickerProps::label), which the menu shows as its floating label.
    public static View makePicker(final long id, int style, String joinedItems, int selected,
            boolean enabled, String label) {
        View v = build(id, style, split(joinedItems), selected, label);
        MADE.add(v);
        if (!enabled) setPickerEnabled(v, false);
        return v;
    }

    private static String[] split(String joinedItems) {
        return joinedItems.isEmpty() ? new String[0] : joinedItems.split("\n");
    }

    /** A menu picker's selected index: its field shows text, not a position. */
    private static final WeakHashMap<View, Integer> MENU_SELECTED = new WeakHashMap<>();

    private static MaterialAutoCompleteTextView menuField(View box) {
        return (MaterialAutoCompleteTextView) ((TextInputLayout) box).getEditText();
    }

    private static View build(final long id, int style, String[] items, int selected, String label) {
        if (style == 0) {
            final TextInputLayout box = new TextInputLayout(DayBridge.ctx, null,
                    com.google.android.material.R.attr.textInputOutlinedExposedDropdownMenuStyle);
            if (label == null || label.isEmpty()) box.setHintEnabled(false);
            else box.setHint(label);
            MaterialAutoCompleteTextView field = new MaterialAutoCompleteTextView(box.getContext());
            // A menu, not a field to type in: no keyboard, no caret.
            field.setInputType(InputType.TYPE_NULL);
            field.setSingleLine(true);
            field.setSimpleItems(items);
            if (selected >= 0 && selected < items.length) field.setText(items[selected], false);
            MENU_SELECTED.put(box, selected);
            field.setOnItemClickListener((parent, row, position, rowId) -> {
                MENU_SELECTED.put(box, position);
                DayBridge.nativeOnEvent(id, 4, position, null);
            });
            box.addView(field, new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
            return box;
        } else if (style == 1) {
            // Material's connected button group. Under the Expressive theme the toggle group
            // is that group: 2dp apart, inner corners that round fully on the checked button.
            MaterialButtonToggleGroup group = new MaterialButtonToggleGroup(DayBridge.ctx);
            group.setSingleSelection(true);
            group.setSelectionRequired(true);
            for (int i = 0; i < items.length; i++) group.addView(segment(group, items[i], i));
            if (selected >= 0 && selected < items.length) group.check(selected + 1);
            group.addOnButtonCheckedListener((g, checkedId, isChecked) -> {
                // Day's own check (setPickerSelected) is not the user's choice.
                if (ECHO.equals(g.getTag())) return;
                if (isChecked && checkedId > 0) DayBridge.nativeOnEvent(id, 4, checkedId - 1, null);
            });
            return group;
        } else {
            RadioGroup g = new RadioGroup(DayBridge.ctx);
            for (int i = 0; i < items.length; i++) g.addView(radio(items[i], i));
            if (selected >= 0 && selected < items.length) g.check(selected + 1);
            g.setOnCheckedChangeListener(new RadioGroup.OnCheckedChangeListener() {
                public void onCheckedChanged(RadioGroup grp, int checkedId) {
                    // Day's own check (setPickerSelected) runs inside a patch, and reporting it
                    // back from there re-enters Day mid-patch, which blocked the main thread.
                    // Only the user's choice is reported.
                    if (ECHO.equals(grp.getTag())) return;
                    if (checkedId > 0) DayBridge.nativeOnEvent(id, 4, checkedId - 1, null);
                }
            });
            return g;
        }
    }

    /** One button of the connected group: Material's tonal button, checkable, one line. */
    private static MaterialButton segment(MaterialButtonToggleGroup group, String title, int index) {
        MaterialButton b = new MaterialButton(DayBridge.ctx, null,
                com.google.android.material.R.attr.materialButtonTonalStyle);
        b.setId(index + 1); // 0 is "no id"; offset by 1
        b.setText(title);
        b.setMaxLines(1);
        b.setEllipsize(android.text.TextUtils.TruncateAt.END);
        // The group's 88dp-wide buttons would push four options off a phone.
        b.setMinWidth(0);
        b.setMinimumWidth((int) (48 * DayBridge.ctx.getResources().getDisplayMetrics().density));
        b.setEnabled(group.isEnabled());
        b.setLayoutParams(new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT));
        return b;
    }

    /** One option of the radio group, the whole row its target (Material: 48dp at least). */
    private static MaterialRadioButton radio(String title, int index) {
        MaterialRadioButton rb = new MaterialRadioButton(DayBridge.ctx);
        rb.setText(title);
        rb.setId(index + 1); // 0 is "no id"; offset by 1
        rb.setMinHeight((int) (48 * DayBridge.ctx.getResources().getDisplayMetrics().density));
        return rb;
    }

    // New option labels, in place (PickerPatch::Options). The menu swaps its items; the button
    // group and the radio group relabel what they have and add or drop the tail. The selection
    // survives where the index still exists.
    public static void setPickerOptions(View v, long id, String joinedItems) {
        String[] items = split(joinedItems);
        if (v instanceof TextInputLayout) {
            MaterialAutoCompleteTextView field = menuField(v);
            Integer was = MENU_SELECTED.get(v);
            int keep = Math.max(was == null ? 0 : was, 0);
            field.setSimpleItems(items);
            if (items.length > 0) {
                keep = Math.min(keep, items.length - 1);
                MENU_SELECTED.put(v, keep);
                field.setText(items[keep], false);
            } else {
                field.setText("", false);
            }
        } else if (v instanceof RadioGroup) {
            RadioGroup g = (RadioGroup) v;
            int keep = Math.max(g.getCheckedRadioButtonId() - 1, 0);
            for (int i = 0; i < items.length; i++) {
                if (i < g.getChildCount()) {
                    ((TextView) g.getChildAt(i)).setText(items[i]);
                } else {
                    MaterialRadioButton rb = radio(items[i], i);
                    rb.setEnabled(g.isEnabled()); // a disabled picker's new option stays off
                    g.addView(rb);
                }
            }
            while (g.getChildCount() > items.length) g.removeViewAt(g.getChildCount() - 1);
            if (items.length > 0) check(g, Math.min(keep, items.length - 1));
        } else if (v instanceof MaterialButtonToggleGroup) {
            MaterialButtonToggleGroup group = (MaterialButtonToggleGroup) v;
            int keep = Math.max(group.getCheckedButtonId() - 1, 0);
            for (int i = 0; i < items.length; i++) {
                if (i < group.getChildCount()) ((TextView) group.getChildAt(i)).setText(items[i]);
                else group.addView(segment(group, items[i], i));
            }
            while (group.getChildCount() > items.length) group.removeViewAt(group.getChildCount() - 1);
            if (items.length > 0) check(group, Math.min(keep, items.length - 1));
        }
    }

    /** The views makePicker built, so readNative can tell a picker from any other view of its
     *  class. Weak: a released picker drops out with its view. UI thread only. */
    private static final Set<View> MADE = Collections.newSetFromMap(new WeakHashMap<View, Boolean>());

    /** Switch input on or off (PickerProps::enabled, PickerPatch::Enabled). The menu takes it
     *  on its box; the button group and the radio group take it on the group and on every
     *  option, because a ViewGroup's enabled flag does not stop its children's clicks. */
    public static void setPickerEnabled(View v, boolean on) {
        v.setEnabled(on);
        if (v instanceof TextInputLayout || !(v instanceof ViewGroup)) return;
        ViewGroup g = (ViewGroup) v;
        for (int i = 0; i < g.getChildCount(); i++) g.getChildAt(i).setEnabled(on);
    }

    /** Is this a view makePicker built? */
    public static boolean isPicker(View v) {
        return MADE.contains(v);
    }

    /** The selected option as the picker shows it, for DayBridge.readNative: the menu's text,
     *  the checked radio button's label, or the checked segment's label. Null when nothing is
     *  selected or the view is not one of these. */
    public static String selectedText(View v) {
        if (v instanceof TextInputLayout) {
            return menuField(v).getText().toString();
        } else if (v instanceof RadioGroup) {
            RadioGroup g = (RadioGroup) v;
            int checked = g.getCheckedRadioButtonId();
            View b = checked > 0 ? g.findViewById(checked) : null;
            return b instanceof TextView ? ((TextView) b).getText().toString() : null;
        } else if (v instanceof MaterialButtonToggleGroup) {
            int checked = ((MaterialButtonToggleGroup) v).getCheckedButtonId();
            View b = checked > 0 ? v.findViewById(checked) : null;
            return b instanceof TextView ? ((TextView) b).getText().toString() : null;
        }
        return null;
    }

    /** The tag a programmatic check leaves for its own listener (see build). */
    private static final Object ECHO = new Object();

    private static void check(View group, int idx) {
        // check() calls the listener synchronously; the tag tells it this one is Day's.
        group.setTag(ECHO);
        try {
            if (group instanceof RadioGroup) ((RadioGroup) group).check(idx + 1);
            else ((MaterialButtonToggleGroup) group).check(idx + 1);
        } finally {
            group.setTag(null);
        }
    }

    public static void setPickerSelected(View v, int idx) {
        if (v instanceof TextInputLayout) {
            MaterialAutoCompleteTextView field = menuField(v);
            Integer was = MENU_SELECTED.get(v);
            if (was != null && was == idx) return; // nothing moves
            if (idx < 0 || field.getAdapter() == null || idx >= field.getAdapter().getCount()) return;
            MENU_SELECTED.put(v, idx);
            // `false`: no filtering pass, and no listener of the user's own runs.
            field.setText(String.valueOf(field.getAdapter().getItem(idx)), false);
        } else if (v instanceof RadioGroup) {
            RadioGroup g = (RadioGroup) v;
            if (idx < 0 || g.getCheckedRadioButtonId() == idx + 1) return;
            check(g, idx);
        } else if (v instanceof MaterialButtonToggleGroup) {
            MaterialButtonToggleGroup group = (MaterialButtonToggleGroup) v;
            if (idx < 0 || group.getCheckedButtonId() == idx + 1) return;
            check(group, idx);
        }
    }
}
