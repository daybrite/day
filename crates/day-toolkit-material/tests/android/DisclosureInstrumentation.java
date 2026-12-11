// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0
package dev.daybrite.day.bridge;

import android.app.Activity;
import android.app.Instrumentation;
import android.content.Intent;
import android.os.Bundle;
import android.view.View;
import android.view.accessibility.AccessibilityNodeInfo;
import android.widget.TextView;
import android.graphics.drawable.Drawable;
import java.util.concurrent.FutureTask;

/** Exercise actual Material buttons. All titles, icons and IDs here are test fixtures. */
public final class DisclosureInstrumentation extends Instrumentation {
    @Override public void onCreate(Bundle args) { super.onCreate(args); start(); }

    @Override public void onStart() {
        Bundle result = new Bundle();
        try {
            Intent launch = getTargetContext().getPackageManager().getLaunchIntentForPackage(getTargetContext().getPackageName());
            launch.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
            startActivitySync(launch);
            waitForIdleSync();
            FutureTask<Void> test = new FutureTask<>(() -> {
                TextView ordinary = (TextView) DayBridge.makeButton(1, "Fixture", 0, false, false);
                DayBridge.setButtonContent(ordinary, "Fixture", "day_symbol_edit", false);
                Drawable original = ordinary.getCompoundDrawablesRelative()[0];
                if (original == null) throw new AssertionError("Missing original leading icon");
                for (int state : new int[]{0, 1, 0}) {
                    DayBridge.setA11y(ordinary, null, null, null, null, 0, 0, false, -1, state);
                    if (ordinary.getCompoundDrawablesRelative()[0] != original || ordinary.getCompoundDrawablesRelative()[2] != null)
                        throw new AssertionError("Accessibility changed the ordinary button's icon");
                    AccessibilityNodeInfo info = ordinary.createAccessibilityNodeInfo();
                    int action = state == 1 ? AccessibilityNodeInfo.ACTION_COLLAPSE : AccessibilityNodeInfo.ACTION_EXPAND;
                    if ((info.getActions() & action) == 0) throw new AssertionError("Missing disclosure action");
                    if (android.os.Build.VERSION.SDK_INT >= 36 && info.getExpandedState() !=
                            (state == 1 ? AccessibilityNodeInfo.EXPANDED_STATE_FULL : AccessibilityNodeInfo.EXPANDED_STATE_COLLAPSED))
                        throw new AssertionError("Wrong expanded state");
                }
                DayBridge.setButtonContent(ordinary, "Edited", "day_symbol_edit", false);
                if (ordinary.getCompoundDrawablesRelative()[0] == null || ordinary.getCompoundDrawablesRelative()[2] != null)
                    throw new AssertionError("Retitling replaced the ordinary button's icon");

                TextView header = (TextView) DayBridge.makeDisclosure(2, "Details", false);
                Drawable closed = header.getCompoundDrawablesRelative()[2];
                if (closed == null) throw new AssertionError("Missing trailing expand indicator");
                DayBridge.setDisclosureExpanded(header, true);
                Drawable open = header.getCompoundDrawablesRelative()[2];
                if (open == null || open == closed) throw new AssertionError("Missing collapse indicator");
                DayBridge.setDisclosureTitle(header, "More details");
                if (!header.getText().toString().equals("More details") || header.getCompoundDrawablesRelative()[2] != open)
                    throw new AssertionError("Retitling disturbed the disclosure indicator");
                return null;
            });
            runOnMainSync(test);
            test.get();
            result.putString("stream", "PASS Android native Material disclosure indicators and independent accessibility state\n");
            finish(Activity.RESULT_OK, result);
        } catch (Throwable error) {
            result.putString("stream", android.util.Log.getStackTraceString(error));
            finish(Activity.RESULT_CANCELED, result);
        }
    }
}
