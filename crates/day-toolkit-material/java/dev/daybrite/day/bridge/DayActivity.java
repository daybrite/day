// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

package dev.daybrite.day.bridge;

import android.content.pm.ActivityInfo;
import android.content.pm.PackageManager;
import android.os.Bundle;
import android.util.DisplayMetrics;

/** The host Activity: creates the root DayFixed and, after first layout (so size/density are
 *  known), hands it to Rust. The app's cdylib name comes from the manifest meta-data key
 *  "day.lib". A FragmentActivity so DayNavHost pages ride the androidx FragmentManager back
 *  stack, which hands system back (all API levels), predictive back gesture seeking (34+),
 *  and root back-to-home to the platform (docs/navigation.md). */
public class DayActivity extends androidx.fragment.app.FragmentActivity {
    @Override protected void onCreate(Bundle savedInstanceState) {
        // Dynamic color (docs/color.md "The app tint"): an app that names no tint takes the
        // palette Android derives from the user's wallpaper, on Android 12 and later, as
        // Google's own apps do. `day build` writes the bool for such an app; the overlay goes
        // on before the first view resolves a color.
        int dynamic = getResources().getIdentifier("day_dynamic_color", "bool", getPackageName());
        if (dynamic != 0 && getResources().getBoolean(dynamic)) {
            com.google.android.material.color.DynamicColors.applyToActivityIfAvailable(this);
        }
        super.onCreate(savedInstanceState);
        // The app cdylib's name. A scaffolded app pins its `[lib] name` to this constant, so the
        // library is `libdayapp.so` whatever the package is called and the manifest need not
        // name it. The `day.lib` meta-data below still wins where an app predates that pin.
        String lib = "dayapp";
        try {
            ActivityInfo info = getPackageManager().getActivityInfo(
                    getComponentName(), PackageManager.GET_META_DATA);
            if (info.metaData != null && info.metaData.getString("day.lib") != null) {
                lib = info.metaData.getString("day.lib");
            }
        } catch (Exception e) {
            android.util.Log.w("Day", "day.lib metadata lookup failed; using \"" + lib + "\"", e);
        }
        System.loadLibrary(lib);

        // DAY_THEME forcing is the launcher's job (day-cli sets the device night mode over adb
        // before `am start`), not this activity's: UiModeManager.setApplicationNightMode
        // persists per-app across restarts, so a forced run would poison the next run's window
        // inflation with the old scheme. With no app-level override the theme follows the
        // system, coherently, from the first frame. An app-level pick made later
        // (DayBridge.setAppearance) lands as a uiMode configuration change, and
        // onConfigurationChanged recreates this activity through a crossfade.

        DayBridge.ctx = this;
        DayBridge.primaryCreated(this);
        // Before anything else adds a back callback, so the app's own sits beneath them all.
        DayBridge.installAppBack(this);
        DayBridge.fastAnimations = "1".equals(getIntent().getStringExtra("day.env.DAY_TEST_FAST"));
        lastNightMode = DayBridge.isDarkMode();
        lastLocales = getResources().getConfiguration().getLocales().toLanguageTags();
        lastFontScale = getResources().getConfiguration().fontScale;
        lastDensityDpi = getResources().getConfiguration().densityDpi;
        // The user's "Remove animations" switch has no configuration change to ride, so it is
        // watched directly (docs/accessibility.md); onDestroy takes the observer down.
        reduceMotionObserver = DayBridge.watchReduceMotion(this);
        // Navigation state saved before this process was reclaimed (DayBridge.navState). Restored
        // Before native starts, so the first build of a `.restore(key)` surface reads it. A cold
        // launch has no saved state and the map stays empty, which is how a fresh start stays
        // fresh.
        if (savedInstanceState != null) {
            Bundle nav = savedInstanceState.getBundle("day.nav");
            if (nav != null) {
                for (String key : nav.keySet()) {
                    String value = nav.getString(key);
                    if (value != null) DayBridge.navState.put(key, value);
                }
            }
        }
        final DayFixed root = new DayFixed(this);
        foldRoot = root;
        // A focusable root gives "focus nowhere" a home (docs/focus.md): resigning a field
        // hands focus here instead of snapping to the first focusable view.
        root.setFocusableInTouchMode(true);
        // RTL locales (docs/localization): mirror native widget internals (text alignment,
        // slider fill, back affordances) by flipping the view hierarchy's direction. Day's
        // absolute frames are direction-independent; the Rust layout engine mirrors those.
        String dayLocale = getIntent().getStringExtra("day.locale");
        if (dayLocale == null && getIntent().getExtras() != null) {
            dayLocale = getIntent().getExtras().getString("day.env.DAY_LOCALE");
        }
        if (dayLocale != null && isRtlLanguage(dayLocale)) {
            getWindow().getDecorView().setLayoutDirection(android.view.View.LAYOUT_DIRECTION_RTL);
            root.setLayoutDirection(android.view.View.LAYOUT_DIRECTION_RTL);
        }
        // Safe-area insets (DESIGN §7.7). Edge-to-edge is forced on for apps targeting SDK 35+
        // (Android 15+): the window draws under the status and navigation bars, and on Android 16
        // there is no longer a way to opt back out (setDecorFitsSystemWindows(true) no longer
        // reinstates the fit). Day positions every piece by absolute frame from its root's top-left
        // and has no safe-area model, so its top row would draw beneath the status bar. Rather than
        // depend on the platform's version-dependent auto-fit, make Day the sole inset authority:
        // keep the window edge-to-edge on every version, then consume the system-bar insets
        // ourselves: hold the root in a wrapper and set the root's margins to the status/navigation
        // -bar (and display-cutout) insets, keeping all Day content inside the safe area.
        // Immersive opt-in (docs/layout.md): <meta-data dev.daybrite.day.EDGE_TO_EDGE> in the
        // app manifest. The window's top goes edge-to-edge: the status bar turns transparent
        // (light icons) and Day content runs beneath it, padding itself by day::safe_area().
        // Bottom and sides stay margin-clamped as before.
        try {
            android.os.Bundle md = getPackageManager().getApplicationInfo(
                    getPackageName(), android.content.pm.PackageManager.GET_META_DATA).metaData;
            edgeToEdge = md != null && md.getBoolean("dev.daybrite.day.EDGE_TO_EDGE", false);
        } catch (Exception e) {
            edgeToEdge = false;
        }
        if (edgeToEdge) {
            getWindow().setStatusBarColor(android.graphics.Color.TRANSPARENT);
            new androidx.core.view.WindowInsetsControllerCompat(
                    getWindow(), getWindow().getDecorView()).setAppearanceLightStatusBars(false);
        }
        androidx.core.view.WindowCompat.setDecorFitsSystemWindows(getWindow(), false);
        final android.widget.FrameLayout wrapper = new android.widget.FrameLayout(this);
        wrapper.addView(root, new android.widget.FrameLayout.LayoutParams(
                android.view.ViewGroup.LayoutParams.MATCH_PARENT,
                android.view.ViewGroup.LayoutParams.MATCH_PARENT));
        setContentView(wrapper);
        DayKeyboard.install(getWindow().getDecorView());
        // A recreation (a theme or language switch): the previous activity's last frame goes
        // over the window now, before anything of this one draws, and comes down once the
        // re-mounted tree has settled (mountSettled).
        installRecreateOverlay();
        final DisplayMetrics dm = getResources().getDisplayMetrics();
        final String autodrive = getIntent().getStringExtra("day.autodrive");
        final String locale = getIntent().getStringExtra("day.locale");
        StringBuilder blob = new StringBuilder();
        // The app's private files and cache directories: Day's data and cache directories here
        // (day_spec::storage, docs/fs.md "Where files live"). First, so a `day launch --env`
        // value below, a test's scratch directory inside the sandbox, replaces them.
        blob.append("DAY_DATA_DIR=").append(getFilesDir().getAbsolutePath()).append('\n');
        blob.append("DAY_CACHE_DIR=").append(getCacheDir().getAbsolutePath()).append('\n');
        android.os.Bundle extras = getIntent().getExtras();
        if (extras != null) {
            for (String key : extras.keySet()) {
                if (key.startsWith("day.env.")) {
                    blob.append(key.substring(8)).append('=')
                        .append(extras.getString(key, "")).append('\n');
                }
            }
        }
        // Cold-start deep link (docs/navigation.md): the launch URI's host+path is the route.
        android.net.Uri data = getIntent().getData();
        if (data != null && !isDocumentIntent(getIntent())) {
            blob.append("DAY_OPEN_URL=").append(data.toString()).append('\n');
        }
        final String envBlobBase = blob.toString();
        final boolean freshLaunch = savedInstanceState == null;
        final DayActivity self = this;
        // The insets listener does exactly one job: keep the root's margins equal to the
        // system-bar (+ cutout) insets. Everything downstream is size-driven; no launch or
        // relayout choreography lives here, so a late or repeated inset pass (second pass on
        // some devices, rotation, bar changes) is handled the same as the first.
        androidx.core.view.ViewCompat.setOnApplyWindowInsetsListener(wrapper,
                new androidx.core.view.OnApplyWindowInsetsListener() {
            @Override public androidx.core.view.WindowInsetsCompat onApplyWindowInsets(
                    android.view.View v, androidx.core.view.WindowInsetsCompat insets) {
                androidx.core.graphics.Insets bars = insets.getInsets(
                        androidx.core.view.WindowInsetsCompat.Type.systemBars()
                        | androidx.core.view.WindowInsetsCompat.Type.displayCutout());
                // Keyboard avoidance (docs/focus.md): consume the IME inset too, so a raised
                // keyboard shrinks the root exactly like a taller navigation bar would: the
                // resize rail relayouts Day, and the platform ScrollView then scrolls the
                // focused field back into view (its stock resized-with-focus behavior).
                androidx.core.graphics.Insets ime = insets.getInsets(
                        androidx.core.view.WindowInsetsCompat.Type.ime());
                int bottom = Math.max(bars.bottom, ime.bottom);
                keyboardPx = bottom - bars.bottom;
                android.widget.FrameLayout.LayoutParams lp =
                        (android.widget.FrameLayout.LayoutParams) root.getLayoutParams();
                int top = edgeToEdge ? 0 : bars.top;
                statusInsetPx = bars.top;
                // A window with no navigation host carries the window toolbar itself
                // (docs/toolbars.md): the bar takes the top of the safe area, placed in this
                // same pass, and the root starts below it. 0 when the window has no such bar.
                int barPx = DayNavHost.WindowBar.layoutDocked(root, bars.left, top, bars.right);
                if (lp.leftMargin != bars.left || lp.topMargin != top + barPx
                        || lp.rightMargin != bars.right || lp.bottomMargin != bottom) {
                    lp.leftMargin = bars.left;
                    lp.topMargin = top + barPx;
                    lp.rightMargin = bars.right;
                    lp.bottomMargin = bottom;
                    root.setLayoutParams(lp);
                }
                if (edgeToEdge) {
                    DayNavHost.onStatusInset(self, statusInsetPx);
                    reportTopInset();
                }
                // The system bars may have hidden or shown (docs/windows.md, fullscreen).
                DayBridge.windowInsetsChanged(self);
                return androidx.core.view.WindowInsetsCompat.CONSUMED;
            }
        });
        // Size-driven start + resize: the root's first laid-out size starts native (posted, so
        // the traversal has finished and getWidth/Height are settled); every later size change
        // (a second inset pass shrinking the root into the safe area, rotation, bar changes)
        // flows to native as a window-resize event and Day relayouts. Native never needs to know
        // where the size came from, which is what makes edge-to-edge handling automatic instead
        // of a launch-time snapshot.
        final Runnable start = new Runnable() {
            public void run() {
                // A newer instance has taken Day over (a launch that clears the task, such as a
                // package update's relaunch, can create it before this one's first layout): the
                // tree belongs to that one. Mounting here would build its pages with the newer
                // instance's FragmentManager (DayBridge.ctx) over containers in this window,
                // which the FragmentManager cannot find when it next moves state, and a stop
                // then throws "No view found for id" and takes the process down.
                if (!isPrimary() || isFinishing()) return;
                // Composed here, not in onCreate: by the first laid-out size the inset pass has
                // run, so the seed (DAY_SAFE_AREA_TOP, points) carries the real status-bar
                // height plus the standard app-bar height. Live K_SAFE_AREA reports keep the
                // value exact afterwards.
                String envBlob = envBlobBase;
                if (edgeToEdge) {
                    android.util.TypedValue tv = new android.util.TypedValue();
                    int bar = 0;
                    if (getTheme().resolveAttribute(android.R.attr.actionBarSize, tv, true)) {
                        bar = android.util.TypedValue.complexToDimensionPixelSize(tv.data, dm);
                    }
                    envBlob = envBlob + "DAY_SAFE_AREA_TOP="
                            + ((statusInsetPx + bar) / dm.density) + "\n";
                }
                // A recreation mounts a whole new tree: forget the previous activity's hosts
                // first, or its dead nav host keeps the window toolbar (DayBridge.beginMount).
                DayBridge.beginMount();
                DayBridge.nativeStart(root, dm.density, root.getWidth(), root.getHeight(),
                        autodrive, locale, envBlob);
                // Native is ready now (docs/lifecycle.md). onStart/onResume already ran before this
                // post, so their events were dropped; synthesize the current active state.
                DayBridge.started = true;
                self.openDocumentIntent(self.getIntent());
                // Once per share: a recreation (theme, language, a reclaimed process) restores
                // state and must not hand the same text over again.
                if (freshLaunch) self.openShareIntent(self.getIntent());
                reportTopInset(); // deliver the initial safe area now that native listens
                self.reportFold();
                if (self.resumed) DayBridge.lifecycle(2); // DidBecomeActive
            }
        };
        final boolean[] launched = { false };
        root.sizeListener = new DayFixed.SizeListener() {
            @Override public void onSize(int w, int h) {
                if (!launched[0]) {
                    launched[0] = true;
                    root.post(start);
                } else {
                    DayBridge.resized(w, h, keyboardPx);
                    // The fold is reported against the root, which this resize moved or
                    // reshaped.
                    root.post(DayActivity.this::reportFold);
                }
            }
        };
    }

    /** Edge-to-edge opt-in (manifest meta-data); see onCreate. */
    static boolean edgeToEdge;
    /** The current status-bar inset in px (edge-to-edge mode stashes it for the safe area). */
    static int statusInsetPx;
    /** How much of the root's bottom margin the soft keyboard adds, in px: 0 while it is down.
     *  Rides along with each resize so the size class leaves it out (docs/size-classes.md). */
    static int keyboardPx;

    /** Edge-to-edge mode: report the top chrome (status bar + any immersive nav app bar) to
     *  Rust as the app-visible safe area (K_SAFE_AREA, px; docs/layout.md). Bottom and sides
     *  remain margin-clamped, so they report zero. No-op before nativeStart. */
    static void reportTopInset() {
        if (!edgeToEdge || !DayBridge.started) return;
        int top = statusInsetPx + DayNavHost.immersiveTopExtraPx((DayActivity) DayBridge.primaryActivity.get());
        DayBridge.nativeOnEvent(0, DayBridge.K_SAFE_AREA, 0, top + ",0,0,0");
    }

    /** Whether Day's tree is mounted in this instance: the last one created. */
    private boolean isPrimary() {
        return DayBridge.primaryActivity.get() == this;
    }

    /** Whether the Activity is currently resumed (foreground + interactive). */
    private boolean resumed = false;

    // Every touch the window receives reaches Day's input observers after the views had it:
    // the input kind and the presses (docs/gestures.md "Press", "Input kind").
    @Override public boolean dispatchTouchEvent(android.view.MotionEvent ev) {
        boolean handled = super.dispatchTouchEvent(ev);
        DayBridge.observeTouch(ev);
        return handled;
    }
    @Override public boolean dispatchGenericMotionEvent(android.view.MotionEvent ev) {
        DayBridge.observeGenericMotion(ev);
        return super.dispatchGenericMotionEvent(ev);
    }
    /** A press does not outlast its window's focus (a dialog, a menu, another app). */
    @Override public void onWindowFocusChanged(boolean hasFocus) {
        super.onWindowFocusChanged(hasFocus);
        if (!hasFocus) DayBridge.cancelPresses();
    }

    // Activity lifecycle → day lifecycle phases (docs/lifecycle.md). Codes match day_spec::Lifecycle.
    @Override protected void onStart() {
        super.onStart();
        DayBridge.lifecycle(4); // WillEnterForeground
        watchFold(true);
    }
    @Override protected void onResume() {
        super.onResume();
        // The top-resumed activity provides the widget-creation Context (docs/windows.md) —
        // unless a newer instance has taken Day over (see onDestroy): the one being replaced
        // can still resume once on its way out, and its context would build the new tree's
        // views against a fragment manager whose window does not hold them.
        if (isPrimary()) DayBridge.ctx = this;
        resumed = true;
        DayBridge.lifecycle(2); // DidBecomeActive
    }
    @Override protected void onPause() { DayBridge.lifecycle(3); resumed = false; super.onPause(); }   // WillResignActive
    @Override protected void onStop() {
        watchFold(false);
        DayBridge.lifecycle(5); // DidEnterBackground
        super.onStop();
    }

    // Folds (docs/size-classes.md "Folds"): Jetpack WindowManager reports each display
    // feature crossing this window, and a foldable's hinge is a FoldingFeature: where it lies,
    // which way it runs, and whether the device is half open. Native hears it as
    // K_FOLD_CHANGED, in px against the day root, and sets `day::fold()` from it.

    /** The day root the fold is measured against. */
    private DayFixed foldRoot;
    private androidx.window.java.layout.WindowInfoTrackerCallbackAdapter foldTracker;
    private androidx.window.layout.WindowLayoutInfo foldInfo;
    private final androidx.core.util.Consumer<androidx.window.layout.WindowLayoutInfo> foldListener =
            info -> {
                foldInfo = info;
                reportFold();
            };

    /** Start or stop listening while the activity is visible, as WindowManager asks. A device
     *  without the window extensions reports no features, which is the same as no fold. */
    private void watchFold(boolean on) {
        try {
            if (on) {
                if (foldTracker == null) {
                    foldTracker = new androidx.window.java.layout.WindowInfoTrackerCallbackAdapter(
                            androidx.window.layout.WindowInfoTracker.Companion.getOrCreate(this));
                }
                foldTracker.addWindowLayoutInfoListener(this,
                        androidx.core.content.ContextCompat.getMainExecutor(this), foldListener);
            } else if (foldTracker != null) {
                foldTracker.removeWindowLayoutInfoListener(foldListener);
            }
        } catch (Throwable t) {
            android.util.Log.w("Day", "fold tracking unavailable", t);
        }
    }

    /** Send the current fold to native: `left,top,right,bottom,width,height,vertical,
     *  half_opened,separating` in px against the day root, or empty when none crosses it. */
    void reportFold() {
        if (!DayBridge.started || foldRoot == null || !isPrimary()) return;
        String text = "";
        if (foldInfo != null) {
            for (androidx.window.layout.DisplayFeature f : foldInfo.getDisplayFeatures()) {
                if (!(f instanceof androidx.window.layout.FoldingFeature)) continue;
                androidx.window.layout.FoldingFeature fold = (androidx.window.layout.FoldingFeature) f;
                android.graphics.Rect b = fold.getBounds();
                int[] at = new int[2];
                foldRoot.getLocationInWindow(at);
                boolean vertical = fold.getOrientation()
                        == androidx.window.layout.FoldingFeature.Orientation.VERTICAL;
                boolean half = fold.getState()
                        == androidx.window.layout.FoldingFeature.State.HALF_OPENED;
                text = (b.left - at[0]) + "," + (b.top - at[1]) + "," + (b.right - at[0]) + ","
                        + (b.bottom - at[1]) + "," + foldRoot.getWidth() + ","
                        + foldRoot.getHeight() + "," + (vertical ? 1 : 0) + "," + (half ? 1 : 0)
                        + "," + (fold.isSeparating() ? 1 : 0);
                break;
            }
        }
        DayBridge.nativeOnEvent(0, DayBridge.K_FOLD_CHANGED, 0, text);
    }

    @Override protected void onDestroy() {
        DayBridge.unwatchReduceMotion(this, reduceMotionObserver);
        reduceMotionObserver = null;
        // A crossfade still up comes down with its activity. The handoff slot stays: a
        // recreation that interrupted the fade has just filled it for the next activity.
        dropRecreateOverlay();
        // Only a real finish is a termination; a config-change recreation is not. Nor is the
        // finish of an instance a newer one has replaced: a launch that clears the task (a
        // package update's relaunch, a notification's) creates the new instance first, which
        // mounts Day's tree in itself, and only then finishes this one. Ending the app here
        // would stop the runtime under the window still on screen.
        if (isFinishing() && isPrimary()) {
            releaseRecreateShot();
            DayBridge.lifecycle(7); // WillTerminate
            DayBridge.lifecycle(8); // DidExit: nothing of the app runs after onDestroy
        }
        super.onDestroy();
    }

    /** Carry Day's navigation state (DayBridge.navState) into the task's saved instance state, so
     *  a process the system reclaims while backgrounded comes back on the page the user left. */
    @Override protected void onSaveInstanceState(Bundle out) {
        super.onSaveInstanceState(out);
        if (DayBridge.navState.isEmpty()) return;
        Bundle nav = new Bundle();
        for (java.util.Map.Entry<String, String> e : DayBridge.navState.entrySet()) {
            nav.putString(e.getKey(), e.getValue());
        }
        out.putBundle("day.nav", nav);
    }

    /** Configuration changes the manifest keeps us alive through (orientation, uiMode, density,
     *  fontScale …). Size changes already ride the root's onSizeChanged, but a light/dark switch
     *  has no size to report, so without this nothing downstream learns it happened and
     *  `day::dark_mode()` stays stuck on the scheme the app launched in.
     *
     *  A light/dark or language switch recreates the activity, through a crossfade
     *  (docs/settings.md "Appearance on Android"). A Material DayNight theme picks its variant
     *  when the activity's theme is resolved, which is at creation, so a uiMode change alone
     *  leaves every native view (and every view inflated after it) on the colors chosen at
     *  startup: the app bar restyles and the list beneath it does not. `uiMode` and `locale`
     *  stay in the manifest's configChanges so the platform does not recreate us by itself;
     *  Day does it here, once the new configuration is in hand, which is what makes an
     *  app-level pick (`DayBridge.setAppearance`) and the user flipping the system theme land
     *  the same way, and is also what Android itself does for an app that leaves the change
     *  to the platform. Day's tree is rebuilt from `onCreate`, the same path a cold start
     *  takes, and that path is a re-mount rather than a second launch: root-scope state
     *  survives, the app's `root()` runs again, and the route the user was on is saved before
     *  the teardown and restored after the rebuild (DayBridge.willRecreate, mountSettled). The
     *  same re-mount re-reads the language list and re-resolves the app's catalog. */
    @Override public void onConfigurationChanged(android.content.res.Configuration newConfig) {
        super.onConfigurationChanged(newConfig);
        boolean night = (newConfig.uiMode & android.content.res.Configuration.UI_MODE_NIGHT_MASK)
                == android.content.res.Configuration.UI_MODE_NIGHT_YES;
        // The language list too: `locale` is in the manifest's configChanges, so a new system
        // language (or a per-app one, Android 13+) arrives here instead of recreating us. Left
        // unhandled, the app kept the language it launched in until its process died, and
        // reopening it from the launcher resumed that process: the phone said French, the app
        // said English (docs/localization.md).
        String locales = newConfig.getLocales().toLanguageTags();
        boolean nightChanged = night != lastNightMode;
        boolean localesChanged = !locales.equals(lastLocales);
        // The text size too (`fontScale`): a text view holds its size in pixels, converted
        // from sp when it was set, so the views already built keep the old size, and so do
        // Day's measurements of them. The re-mount rebuilds both at the new scale, and a list's
        // content-sized rows with them (docs/list.md "Row heights").
        boolean fontScaleChanged = newConfig.fontScale != lastFontScale;
        // Display size can change with identical window pixels and fontScale. Both the
        // native controls and Day's dp conversion (nativeStart) need the new density.
        boolean densityChanged = newConfig.densityDpi != lastDensityDpi;
        if (!nightChanged && !localesChanged && !fontScaleChanged && !densityChanged) return;
        lastNightMode = night;
        lastLocales = locales;
        lastFontScale = newConfig.fontScale;
        lastDensityDpi = newConfig.densityDpi;
        // The change an app-level pick asked for has arrived; the recreation takes over the
        // idle gate from here (recreating()).
        recreateArmed = false;
        DayBridge.main.removeCallbacks(DISARM);
        beginRecreate(nightChanged);
    }

    /** The night-mode bit the window is currently themed for; seeded in onCreate. */
    private boolean lastNightMode = false;
    /** The animator-duration-scale observer this activity registered; null once destroyed. */
    private android.database.ContentObserver reduceMotionObserver;
    /** The language list the app was built in (BCP-47, comma-joined); seeded in onCreate. */
    private String lastLocales = "";
    /** The system text scale the app was built at; seeded in onCreate. */
    private float lastFontScale = 1f;
    private int lastDensityDpi;

    // --- Recreation through a crossfade (docs/settings.md "Appearance on Android") ---------
    //
    // recreate() tears the window down and builds it again from onCreate, and the Day tree is
    // re-mounted on the new one a frame or more later (the root's first laid-out size starts
    // native). Left bare, that showed as a flash: one or two frames of the new theme's empty
    // window ground, then the content. Instead the outgoing activity captures its window as its
    // last act, the next activity lays that capture over everything from its first frame, and
    // once the re-mounted tree has built, restored its route and laid out, the capture fades
    // out over the new content. The whole switch reads as one crossfade, which is also how
    // the platform's own activity-recreation transition reads elsewhere.

    /** The outgoing activity's last frame, captured just before `recreate()`; the next
     *  `onCreate` takes it as the crossfade's top layer. One per process, held only between the
     *  capture and the moment the overlay takes it (or a finishing activity's destruction). */
    private static android.graphics.Bitmap recreateShot;
    /** A recreation the platform has been asked for but has not delivered yet
     *  (DayBridge.setAppearance, until its uiMode configuration change arrives). */
    private static boolean recreateArmed;
    /** The window capture is in progress, or the recreation it precedes has not reached the
     *  next activity's onCreate yet. */
    private static boolean snapshotPending;
    /** An activity is showing the crossfade overlay. */
    private static boolean overlayUp;
    /** The overlay this activity shows, and the bitmap it owns; null once the fade is done. */
    private android.widget.ImageView recreateOverlay;
    private android.graphics.Bitmap overlayShot;
    /** The capture stays until the re-mounted tree settles; a tree that never does (a root()
     *  that fails to build) must not leave the previous frame on screen for good. */
    private final Runnable overlayFallback = new Runnable() {
        @Override public void run() { fadeRecreateOverlay(); }
    };
    /** armRecreate's grace period ran out without a configuration change. */
    private static final Runnable DISARM = new Runnable() {
        @Override public void run() { recreateArmed = false; }
    };

    /** DayBridge.setAppearance asked the platform for a new uiMode: a configuration change,
     *  and the recreation it triggers, are on their way. Disarmed when the change arrives, or
     *  after a grace period when the platform had nothing to change after all (System picked
     *  while the system already matches the explicit choice it replaces). Gates uiIdle, so a
     *  scripted theme switch's `wait_idle` spans the whole recreation. */
    static void armRecreate() {
        recreateArmed = true;
        DayBridge.main.removeCallbacks(DISARM);
        DayBridge.main.postDelayed(DISARM, 1500);
    }

    /** Whether a recreation is pending or in flight (DayBridge.uiIdle). */
    static boolean recreating() {
        return recreateArmed || snapshotPending || overlayUp;
    }

    /** Capture the window as it is, then recreate. The capture is asynchronous on API 26+
     *  (PixelCopy reads the composited surface, elevation shadows and all), so the recreation
     *  waits for it; a window with no surface to copy from, or an older device, draws the
     *  decor into the bitmap instead. */
    private void beginRecreate(final boolean nightChanged) {
        // A second change while a capture is pending: the one recreation reads the newest
        // configuration anyway.
        if (snapshotPending) return;
        snapshotPending = true;
        // A fade still running from the previous recreation would be captured over the tree;
        // the tree itself is what the next crossfade starts from.
        dropRecreateOverlay();
        releaseRecreateShot();
        final android.view.View decor = getWindow().getDecorView();
        final int w = decor.getWidth();
        final int h = decor.getHeight();
        android.graphics.Bitmap shot = null;
        if (w > 0 && h > 0) {
            try {
                shot = android.graphics.Bitmap.createBitmap(w, h,
                        android.graphics.Bitmap.Config.ARGB_8888);
            } catch (OutOfMemoryError e) {
                android.util.Log.w("Day", "no memory for the recreation crossfade; recreating bare");
            }
        }
        if (shot == null) {
            finishRecreate(nightChanged, null);
            return;
        }
        final android.graphics.Bitmap target = shot;
        if (android.os.Build.VERSION.SDK_INT >= 26) {
            try {
                android.view.PixelCopy.request(getWindow(), target,
                        new android.view.PixelCopy.OnPixelCopyFinishedListener() {
                            @Override public void onPixelCopyFinished(int result) {
                                if (isDestroyed()) {
                                    // Gone for another reason while the copy ran.
                                    target.recycle();
                                    snapshotPending = false;
                                    return;
                                }
                                if (result != android.view.PixelCopy.SUCCESS) drawInto(decor, target);
                                finishRecreate(nightChanged, target);
                            }
                        }, DayBridge.main);
                return;
            } catch (IllegalArgumentException e) {
                // The window has no surface to copy from (not showing); draw it instead.
            }
        }
        drawInto(decor, target);
        finishRecreate(nightChanged, target);
    }

    /** Software fallback for the capture: the view hierarchy drawn into the bitmap. */
    private static void drawInto(android.view.View view, android.graphics.Bitmap into) {
        try {
            view.draw(new android.graphics.Canvas(into));
        } catch (RuntimeException e) {
            android.util.Log.w("Day", "window capture for the recreation crossfade failed", e);
        }
    }

    /** The capture is in hand (or was not possible): report the appearance, save the route,
     *  recreate. The appearance report comes this late on purpose, so the capture never shows
     *  a canvas day-core already repainted in the new scheme. */
    private void finishRecreate(boolean nightChanged, android.graphics.Bitmap shot) {
        recreateShot = shot;
        if (nightChanged) DayBridge.appearanceChanged();
        DayBridge.willRecreate();
        recreate();
    }

    /** onCreate: take the capture the previous activity left and lay it over the window, above
     *  the content view and the window toolbar a nav host docks beside it, before this
     *  activity's first frame. Opaque and touch-absorbing until the fade starts: nothing under
     *  it is on screen for the user to aim at yet. */
    private void installRecreateOverlay() {
        snapshotPending = false;
        android.graphics.Bitmap shot = recreateShot;
        recreateShot = null;
        if (shot == null) return;
        android.widget.ImageView overlay = new android.widget.ImageView(this);
        overlay.setImageBitmap(shot);
        overlay.setScaleType(android.widget.ImageView.ScaleType.FIT_XY);
        overlay.setClickable(true);
        ((android.view.ViewGroup) getWindow().getDecorView()).addView(overlay,
                new android.widget.FrameLayout.LayoutParams(
                        android.view.ViewGroup.LayoutParams.MATCH_PARENT,
                        android.view.ViewGroup.LayoutParams.MATCH_PARENT));
        recreateOverlay = overlay;
        overlayShot = shot;
        overlayUp = true;
        DayBridge.main.postDelayed(overlayFallback, 4000);
    }

    /** The re-mounted tree's first build has settled and its route is restored
     *  (DayBridge.mountSettled, from Rust): once the next traversal has laid it out, start the
     *  fade. Posted first, so a page a restored route pushed through the fragment manager is
     *  committed before the frame the fade starts on. */
    void mountSettled() {
        if (recreateOverlay == null) return;
        final android.view.View decor = getWindow().getDecorView();
        decor.post(new Runnable() {
            @Override public void run() {
                if (recreateOverlay == null) return;
                decor.getViewTreeObserver().addOnPreDrawListener(
                        new android.view.ViewTreeObserver.OnPreDrawListener() {
                    @Override public boolean onPreDraw() {
                        decor.getViewTreeObserver().removeOnPreDrawListener(this);
                        fadeRecreateOverlay();
                        return true;
                    }
                });
                decor.invalidate();
            }
        });
    }

    /** Fade the capture out over the new content (250 ms), or drop it at once for a user who
     *  removed animations (DayBridge.reduceMotion, docs/accessibility.md). */
    private void fadeRecreateOverlay() {
        final android.widget.ImageView overlay = recreateOverlay;
        if (overlay == null) return;
        DayBridge.main.removeCallbacks(overlayFallback);
        if (DayBridge.reduceMotion()) {
            dropRecreateOverlay();
            return;
        }
        overlay.setClickable(false);
        overlay.animate().alpha(0f).setDuration(250)
                .setInterpolator(new android.view.animation.LinearInterpolator())
                .withEndAction(new Runnable() {
                    @Override public void run() { dropRecreateOverlay(); }
                })
                .start();
    }

    /** Remove the overlay and release its bitmap. Safe to call at any point, repeatedly. */
    private void dropRecreateOverlay() {
        android.widget.ImageView overlay = recreateOverlay;
        android.graphics.Bitmap shot = overlayShot;
        recreateOverlay = null;
        overlayShot = null;
        DayBridge.main.removeCallbacks(overlayFallback);
        if (overlay != null) {
            overlay.animate().cancel();
            overlay.setImageDrawable(null);
            android.view.ViewParent parent = overlay.getParent();
            if (parent instanceof android.view.ViewGroup) {
                ((android.view.ViewGroup) parent).removeView(overlay);
            }
            overlayUp = false;
        }
        if (shot != null) shot.recycle();
    }

    /** Release a capture no activity took (a recreation that never reached onCreate). */
    private static void releaseRecreateShot() {
        android.graphics.Bitmap shot = recreateShot;
        recreateShot = null;
        if (shot != null) shot.recycle();
    }

    @Override public void onTrimMemory(int level) {
        super.onTrimMemory(level);
        DayBridge.lifecycle(6); // DidReceiveMemoryWarning
    }

    /** The route inside a deep-link URI (docs/deep-links.md): host + path + query. The query
     *  carries the route params, still encoded; the route parser percent-decodes, not this
     *  layer. */
    static String uriRoute(android.net.Uri uri) {
        String host = uri.getHost() == null ? "" : uri.getHost();
        String path = uri.getPath() == null ? "" : uri.getPath();
        String query = uri.getEncodedQuery();
        return host + path + (query == null ? "" : "?" + query);
    }

    /** App menu (docs/menus.md): the global menu maps to the app-bar overflow (⋮). Rebuilt whenever
     *  DayBridge.setAppMenu invalidates it. No spec → no overflow item shown. */
    /** Whether the language subtag of {@code locale} writes right-to-left. */
    private static boolean isRtlLanguage(String locale) {
        String lang = locale.replace('_', '-').split("-")[0].toLowerCase(java.util.Locale.ROOT);
        switch (lang) {
            case "ar": case "he": case "iw": case "fa": case "ur":
            case "ps": case "sd": case "ug": case "yi": case "dv": case "ku":
                return true;
            default:
                return false;
        }
    }

    @Override public boolean onCreateOptionsMenu(android.view.Menu menu) {
        if (DayBridge.appMenuSpec != null && !DayBridge.appMenuSpec.isEmpty()) {
            DayBridge.buildMenu(menu, DayBridge.appMenuSpec);
            return true;
        }
        return false;
    }

    /** Storage Access Framework results (docs/files.md) route back to DayBridge. */
    @Override protected void onActivityResult(int requestCode, int resultCode,
            android.content.Intent data) {
        super.onActivityResult(requestCode, resultCode, data);
        DayBridge.onFileResult(requestCode, resultCode, data);
    }

    private static boolean isDocumentIntent(android.content.Intent intent) {
        android.net.Uri uri = intent.getData();
        return android.content.Intent.ACTION_VIEW.equals(intent.getAction()) && uri != null
            && ("content".equals(uri.getScheme()) || "file".equals(uri.getScheme()));
    }

    /** Keep provider I/O off the main thread and consume its temporary read grant now. */
    private boolean openDocumentIntent(android.content.Intent intent) {
        if (!isDocumentIntent(intent)) return false;
        final android.net.Uri uri = intent.getData();
        new Thread(() -> {
            java.io.File copy = null;
            String locator = uri.toString(); // Failed copies reach the app as unreadable locators.
            try {
                copy = java.io.File.createTempFile("day-document-", ".data", getCacheDir());
                try (java.io.InputStream in = getContentResolver().openInputStream(uri);
                     java.io.OutputStream out = new java.io.FileOutputStream(copy)) {
                    if (in == null) throw new java.io.IOException("Provider returned no stream");
                    byte[] buffer = new byte[65536];
                    long total = 0;
                    for (int n; (n = in.read(buffer)) != -1;) {
                        total += n;
                        if (total > 512L * 1024 * 1024) throw new java.io.IOException("Document exceeds staging limit");
                        out.write(buffer, 0, n);
                    }
                }
                locator = copy.getAbsolutePath();
            } catch (java.io.IOException | SecurityException error) {
                if (copy != null) copy.delete();
                android.util.Log.w("Day", "Document import failed", error);
            }
            final String result = locator;
            runOnUiThread(() -> DayBridge.nativeOnEvent(0, DayBridge.K_DOCUMENT_OPENED, 0.0, result));
        }, "day-document-import").start();
        return true;
    }

    /** Text from another app's share sheet (Day.toml share_target, docs/deep-links.md):
     *  EXTRA_TEXT, and EXTRA_SUBJECT after the unit separator when there is one. Rust sends a
     *  web link in it to on_open_url and other text to on_shared_text. */
    private boolean openShareIntent(android.content.Intent intent) {
        if (!android.content.Intent.ACTION_SEND.equals(intent.getAction())) return false;
        CharSequence text = intent.getCharSequenceExtra(android.content.Intent.EXTRA_TEXT);
        CharSequence subject = intent.getCharSequenceExtra(android.content.Intent.EXTRA_SUBJECT);
        if (text == null && subject == null) return true;
        String payload = text == null ? "" : text.toString();
        if (subject != null) payload = payload + (char) 0x1f + subject;
        DayBridge.nativeOnEvent(0, DayBridge.K_SHARED_TEXT, 0.0, payload);
        return true;
    }

    /** Warm deep link (launchMode=singleTask): route to the running nav host. */
    @Override protected void onNewIntent(android.content.Intent intent) {
        super.onNewIntent(intent);
        setIntent(intent);
        if (openDocumentIntent(intent)) return;
        if (openShareIntent(intent)) return;
        android.net.Uri data = intent.getData();
        DayNavHost nav = DayNavHost.visibleHost(this);
        if (data != null) {
            // kind 7 = deep link; the nav host piece handles RouteRequested.
            DayBridge.nativeOnEvent(nav == null ? 0 : nav.hostNode, DayBridge.K_DEEPLINK, 0.0, data.toString());
        }
    }
}
