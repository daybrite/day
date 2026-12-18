// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0
package dev.daybrite.day.bridge;

import android.app.Activity;
import android.app.Instrumentation;
import android.content.Context;
import android.content.Intent;
import android.os.Bundle;
import android.os.SystemClock;
import android.view.View;
import android.view.ViewGroup;
import android.widget.FrameLayout;
import java.util.concurrent.Callable;
import java.util.concurrent.FutureTask;

/** A layout request raised while Day places views inside Android's layout pass must not
 *  leave the containers above it waiting for a pass that never comes: what is placed in them
 *  afterwards is still laid out. All content is synthetic fixture data. */
public final class FixedLayoutInstrumentation extends Instrumentation {
    /** A group that gives its child new layout params each time it is measured, as Material's
     *  button group does with its buttons' margins. */
    private static final class Restless extends FrameLayout {
        Restless(Context context) {
            super(context);
            addView(new View(context), new FrameLayout.LayoutParams(-1, -1));
        }
        @Override protected void onMeasure(int widthSpec, int heightSpec) {
            View child = getChildAt(0);
            child.setLayoutParams(child.getLayoutParams());
            super.onMeasure(widthSpec, heightSpec);
        }
    }
    private <T> T onUi(Callable<T> work) throws Exception {
        FutureTask<T> task = new FutureTask<>(work);
        runOnMainSync(task);
        return task.get();
    }
    private void await(Callable<Boolean> condition, String reason) throws Exception {
        long deadline = SystemClock.uptimeMillis() + 5000;
        do {
            if (onUi(condition)) return;
            SystemClock.sleep(30);
        } while (SystemClock.uptimeMillis() < deadline);
        throw new AssertionError(reason);
    }
    @Override public void onCreate(Bundle args) { super.onCreate(args); start(); }
    @Override public void onStart() {
        Bundle result = new Bundle();
        try {
            Intent intent = getTargetContext().getPackageManager()
                    .getLaunchIntentForPackage(getTargetContext().getPackageName());
            intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
            Activity activity = startActivitySync(intent);
            waitForIdleSync();
            // The shell is where Day's pass starts (a cover's content pane, a navigation
            // page); `outer` and `pane` are two containers of the tree inside it.
            DayFixed shell = new DayFixed(activity);
            DayFixed outer = new DayFixed(activity);
            DayFixed pane = new DayFixed(activity);
            Restless group = new Restless(activity);
            boolean[] placed = {false};
            onUi(() -> {
                pane.addView(group);
                outer.addView(pane);
                shell.addView(outer);
                shell.addOnLayoutChangeListener((v, l, t, r, b, ol, ot, or, ob) -> {
                    int w = r - l, h = b - t;
                    if (placed[0] || w == 0 || h == 0) return;
                    placed[0] = true;
                    // What Day's pass does when the shell takes its size: place each
                    // container, measure what is in it, then place that.
                    shell.setChildFrame(outer, 0, 0, w, h);
                    outer.setChildFrame(pane, 0, 0, w, h);
                    group.measure(View.MeasureSpec.makeMeasureSpec(w, View.MeasureSpec.AT_MOST),
                            View.MeasureSpec.makeMeasureSpec(0, View.MeasureSpec.UNSPECIFIED));
                    pane.setChildFrame(group, 0, 0, w, 100);
                });
                ((ViewGroup) activity.findViewById(android.R.id.content)).addView(shell,
                        new FrameLayout.LayoutParams(-1, -1));
                return null;
            });
            await(() -> placed[0] && group.getWidth() > 0, "the pass inside the layout never ran");
            await(() -> !pane.isLayoutRequested() && !outer.isLayoutRequested(),
                    "a container kept its layout request after the pass that placed it");
            // What a later change does, outside any layout pass: a new view, then its frame.
            View late = new View(activity);
            onUi(() -> {
                pane.addView(late);
                pane.setChildFrame(late, 10, 200, 300, 50);
                return null;
            });
            await(() -> late.getWidth() == 300 && late.getHeight() == 50
                            && late.getLeft() == 10 && late.getTop() == 200,
                    "a view placed after the pass was never laid out");
            onUi(() -> { ((ViewGroup) shell.getParent()).removeView(shell); return null; });
            result.putString("stream",
                    "PASS Android native layout requests raised inside a layout pass\n");
            finish(Activity.RESULT_OK, result);
        } catch (Throwable error) {
            result.putString("stream", android.util.Log.getStackTraceString(error));
            finish(Activity.RESULT_CANCELED, result);
        }
    }
}
