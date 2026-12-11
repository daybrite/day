// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

// The day-piece-activity crate's Android backend, bundled here and folded into the app's Gradle
// build via [package.metadata.day.android], with no edits to day-toolkit-material. It uses only
// day-toolkit-material's public Java surface: DayBridge.ctx (the Context). android.widget.ProgressBar's
// default style is a circular indeterminate spinner, so the piece adds no Gradle dependencies and no
// permissions. See docs/extending.md + docs/activity.md.
package dev.daybrite.day.piece.activity;

import android.view.View;

import com.google.android.material.progressindicator.CircularProgressIndicator;

import dev.daybrite.day.bridge.DayBridge;

/** Material's circular progress indicator, indeterminate, as an activity spinner. */
public final class DayActivity {
    private DayActivity() {}

    public static View makeActivity(boolean animating, boolean large) {
        CircularProgressIndicator bar = new CircularProgressIndicator(DayBridge.ctx);
        bar.setIndeterminate(true);
        float d = DayBridge.ctx.getResources().getDisplayMetrics().density;
        // Material's sizes: 40dp with a 4dp track, and 28dp with a 3dp track for the small
        // one that sits beside a line of text.
        bar.setIndicatorSize((int) ((large ? 40 : 24) * d));
        bar.setTrackThickness((int) ((large ? 4 : 3) * d));
        bar.setIndicatorInset((int) ((large ? 4 : 2) * d));
        setActivityAnimating(bar, animating);
        return bar;
    }

    /**
     * An indeterminate indicator animates while `VISIBLE`. The closest to a stopped-but-present
     * spinner is `INVISIBLE`, which keeps the view's layout box (so surrounding layout does not
     * jump) while hiding the animation. setFrame never forces visibility, so this sticks across
     * relayouts.
     */
    public static void setActivityAnimating(View view, boolean animating) {
        if (!(view instanceof CircularProgressIndicator)) {
            return;
        }
        view.setVisibility(animating ? View.VISIBLE : View.INVISIBLE);
    }
}
