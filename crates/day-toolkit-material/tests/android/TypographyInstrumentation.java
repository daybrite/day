// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0
package dev.daybrite.day.bridge;

import android.app.Activity;
import android.app.Instrumentation;
import android.content.Intent;
import android.graphics.Paint;
import android.os.Bundle;
import android.text.Layout;
import android.view.View;
import android.view.ViewGroup;
import android.widget.EditText;
import android.widget.TextView;
import java.util.concurrent.FutureTask;

/** Measure native layout after changing one mounted view. All text is synthetic fixture data. */
public final class TypographyInstrumentation extends Instrumentation {
    private static void check(boolean condition, String reason) {
        if (!condition) throw new AssertionError(reason);
    }

    private static int height(View v, int width) {
        v.measure(View.MeasureSpec.makeMeasureSpec(width, View.MeasureSpec.EXACTLY),
                View.MeasureSpec.makeMeasureSpec(0, View.MeasureSpec.UNSPECIFIED));
        return v.getMeasuredHeight();
    }

    private static void testLabel() {
        TextView t = (TextView) DayBridge.makeLabel("Fixture");
        t.setLayoutParams(new ViewGroup.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT));
        DayBridge.setLabelRole(t, 1.5f, 0.5f / 16);
        DayBridge.setLabelBalanced(t);
        check(t.getBreakStrategy() == Layout.BREAK_STRATEGY_BALANCED, "heading strategy");
        for (float size : new float[] {16, 24}) {
            DayBridge.setLabelFont(t, size, 1f, 400, false, null, false);
            float normal = t.getTextSize();
            DayBridge.setLabelFont(t, size, 0.75f, 400, false, null, false);
            check(Math.abs(t.getTextSize() - normal * 0.75f) < 0.01f, "scale after SP conversion");
            DayBridge.setLabelFont(t, size, 1f, 400, false, null, false);
            Paint.FontMetricsInt metrics = t.getPaint().getFontMetricsInt();
            int natural = metrics.descent - metrics.ascent;
            int step = (int) Math.ceil(t.getTextSize() * 1.5f);
            int width = (int) Math.ceil(t.getPaint().measureText("Fixture ")) + 4;
            DayBridge.setLabel(t, "Fixture Fixture");
            check(height(t, 3 * width) == natural, "one line should have no outer leading");
            int two = height(t, width);
            check(t.getLineCount() == 2 && two == natural + step, "two lines after reflow: " + two);
            check(t.getLayout().getLineBaseline(1) - t.getLayout().getLineBaseline(0) == step,
                    "baseline distance, expected " + step);
            DayBridge.setLabel(t, "Fixture Fixture Fixture");
            check(height(t, width) == natural + 2 * step, "three lines after a text patch");
            check(t.getLayout().getLineBaseline(2) - t.getLayout().getLineBaseline(1) == step,
                    "last baseline distance");
            DayBridge.setLabel(t, "Fixture Fixture");
            DayBridge.setLabelParagraph(t, 0, 0, 0, 2);
            int full = Math.round(2 * t.getTextSize());
            check(height(t, width) == 2 * full, "explicit leading on both lines");
            DayBridge.setLabel(t, "Fixture");
            check(height(t, width) == full, "explicit leading even on one line");
            DayBridge.setLabelParagraph(t, 0, 0, 0, 0);
            check(height(t, width) == natural, "reset restores the role");
        }
    }

    private static EditText editor(View v) {
        if (v instanceof EditText) return (EditText) v;
        if (v instanceof ViewGroup) {
            ViewGroup group = (ViewGroup) v;
            for (int i = 0; i < group.getChildCount(); i++) {
                EditText child = editor(group.getChildAt(i));
                if (child != null) return child;
            }
        }
        return null;
    }

    private static void testField() {
        View field = DayBridge.makeTextField(0, "", "Hint", "", true, false);
        EditText e = editor(field);
        int bare = height(field, 800);
        check(bare >= Math.round(48 * e.getResources().getDisplayMetrics().density),
                "plain target too small");
        check(e.getPaddingStart() == 0, "unexpected inner horizontal inset");
        DayBridge.setTextFieldLabel(field, "Label");
        check(height(field, 800) >= bare && e.getPaddingTop() > 0, "form padding");
        DayBridge.setTextFieldLabel(field, "");
        check(height(field, 800) == bare && editor(field) == e, "plain editor restored");
    }

    @Override public void onCreate(Bundle args) { super.onCreate(args); start(); }
    @Override public void onStart() {
        Bundle result = new Bundle();
        try {
            Intent intent = getTargetContext().getPackageManager()
                    .getLaunchIntentForPackage(getTargetContext().getPackageName());
            startActivitySync(intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));
            waitForIdleSync();
            FutureTask<Void> work = new FutureTask<>(() -> {
                testLabel();
                testField();
                return null;
            });
            runOnMainSync(work);
            work.get();
            result.putString("stream", "PASS Android native label and field measurements\n");
            finish(Activity.RESULT_OK, result);
        } catch (Throwable error) {
            result.putString("stream", android.util.Log.getStackTraceString(error));
            finish(Activity.RESULT_CANCELED, result);
        }
    }
}
