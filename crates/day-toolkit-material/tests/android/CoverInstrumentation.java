// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0
package dev.daybrite.day.bridge;

import android.app.Activity;
import android.app.Instrumentation;
import android.content.Intent;
import android.os.Bundle;
import android.os.SystemClock;
import android.view.MotionEvent;
import android.view.View;
import android.view.ViewGroup;
import android.widget.FrameLayout;
import java.util.concurrent.Callable;
import java.util.concurrent.FutureTask;

/** Real Material gestures and hit testing; all content is synthetic fixture data. */
public final class CoverInstrumentation extends Instrumentation {
    private Sheet activeSheet;
    private final StringBuilder dragTrace = new StringBuilder();
    private static final class Sheet extends DayCover {
        int requests;
        Sheet(Activity activity, boolean outside) { super(activity, 0, true, outside); }
        @Override void requestDismiss() { requests++; }
    }
    private <T> T onUi(Callable<T> work) throws Exception {
        FutureTask<T> task = new FutureTask<>(work);
        runOnMainSync(task);
        return task.get();
    }
    private void await(Callable<Boolean> condition, String reason) throws Exception {
        long deadline = SystemClock.uptimeMillis() + 10000;
        do {
            if (onUi(condition)) return;
            SystemClock.sleep(30);
        } while (SystemClock.uptimeMillis() < deadline);
        throw new AssertionError(reason);
    }
    private void touch(float x, float from, float to, int duration) {
        long down = SystemClock.uptimeMillis();
        int steps = duration == 0 ? 1 : 90;
        for (int i = 0; i <= steps + 1; i++) {
            int action = i == 0 ? MotionEvent.ACTION_DOWN
                    : i == steps + 1 ? MotionEvent.ACTION_UP : MotionEvent.ACTION_MOVE;
            float y = from + (to - from) * Math.min(i, steps) / steps;
            MotionEvent event = MotionEvent.obtain(down, SystemClock.uptimeMillis(), action, x, y, 0);
            event.setSource(android.view.InputDevice.SOURCE_TOUCHSCREEN);
            sendPointerSync(event);
            if (duration > 0) runOnMainSync(() -> dragTrace.append(activeSheet.getTop()).append(","));
            event.recycle();
            if (duration > 0) SystemClock.sleep(duration / steps);
        }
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
            int[] underlying = {0};
            View background = onUi(() -> {
                View view = new View(activity);
                view.setOnClickListener(v -> underlying[0]++);
                ((ViewGroup)activity.findViewById(android.R.id.content)).addView(view,
                        new FrameLayout.LayoutParams(-1, -1));
                return view;
            });
            for (boolean outside : new boolean[]{true, false}) {
                Sheet sheet = onUi(() -> {
                    Sheet s = new Sheet(activity, outside);
                    s.present(false);
                    return s;
                });
                activeSheet = sheet;
                ViewGroup host = onUi(() -> (ViewGroup)sheet.getParent());
                await(() -> Math.abs(sheet.getTop() - host.getHeight()/2) < 3
                        && sheet.content.getHeight() > 0
                        && sheet.content.getBottom() + sheet.getTop() <= host.getHeight()
                        && DayCover.slidesInFlight == 0,
                        "sheet must open at half height and finish its transition");
                int height = onUi(host::getHeight);
                int[] location = onUi(() -> { int[] p = new int[2]; host.getLocationOnScreen(p); return p; });
                float x = location[0] + onUi(host::getWidth) / 2f;
                float outsideY = location[1] + height / 4f;
                int halfContent = onUi(sheet.content::getHeight);
                // A tap on an inert part of the sheet is consumed, not treated as outside.
                float insideY = location[1] + height * .7f;
                touch(x, insideY, insideY, 0);
                if (onUi(() -> sheet.requests) != 0 || underlying[0] != 0)
                    throw new AssertionError("inside taps escaped the sheet");
                onUi(() -> { sheet.setDismissDisabled(true); return null; });
                touch(x, outsideY, outsideY, 0);
                if (onUi(() -> sheet.requests) != 0 || underlying[0] != (outside ? 0 : 1))
                    throw new AssertionError("shield or outside touch ownership failed");
                onUi(() -> { sheet.setDismissDisabled(false); return null; });
                touch(x, outsideY, outsideY, 0);
                if (onUi(() -> sheet.requests) != (outside ? 1 : 0))
                    throw new AssertionError("outside tap request did not match opt-in");
                if (underlying[0] != (outside ? 0 : 2))
                    throw new AssertionError("dismissal tap also activated underlying content");
                float grabY = location[1] + onUi(sheet::getTop)
                        + 12 * activity.getResources().getDisplayMetrics().density;
                touch(x, grabY, location[1] + 30, 600);
                try {
                    await(() -> sheet.getTop() < height / 5 && sheet.content.getHeight() > halfContent * 1.5,
                            "dragging the handle must expand the content viewport");
                } catch (AssertionError error) {
                    throw new AssertionError(error.getMessage() + onUi(() -> " top=" + sheet.getTop()
                            + " content=" + sheet.content.getHeight() + " halfContent=" + halfContent
                            + " host=" + host.getHeight()) + " trace=" + dragTrace, error);
                }
                await(() -> sheet.content.getBottom() + sheet.getTop() <= host.getHeight(),
                        "expanded content must fit the visible window");
                onUi(() -> { sheet.dismissCover(); return null; });
                await(() -> !sheet.presented && DayCover.slidesInFlight == 0,
                        "dismissal must settle and release the cover");
                int before = underlying[0];
                touch(x, outsideY, outsideY, 0);
                if (underlying[0] != before + 1) throw new AssertionError("closed sheet still intercepts taps");
                onUi(() -> { sheet.present(false); return null; });
                await(() -> Math.abs(sheet.getTop() - host.getHeight()/2) < 3 && DayCover.slidesInFlight == 0,
                        "reopening an expanded sheet must start at half height");
                onUi(() -> {
                    sheet.dismissCover();
                    return null;
                });
                await(() -> !sheet.presented, "second dismissal must finish");
                onUi(() -> { ((ViewGroup)host.getParent()).removeView(host); return null; });
                underlying[0] = 0;
            }
            onUi(() -> { ((ViewGroup)background.getParent()).removeView(background); return null; });
            result.putString("stream", "PASS Android native sheet expansion, viewport, outside taps, shield and reopening\n");
            finish(Activity.RESULT_OK, result);
        } catch (Throwable error) {
            result.putString("stream", android.util.Log.getStackTraceString(error));
            finish(Activity.RESULT_CANCELED, result);
        }
    }
}
