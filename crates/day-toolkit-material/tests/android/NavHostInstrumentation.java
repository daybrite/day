// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0
package dev.daybrite.day.bridge;

import android.app.Activity;
import android.app.Application;
import android.app.Instrumentation;
import android.content.Intent;
import android.os.Bundle;
import android.os.SystemClock;
import android.view.KeyEvent;
import android.view.View;
import android.view.ViewGroup;
import android.widget.FrameLayout;
import java.util.ArrayDeque;
import java.util.IdentityHashMap;
import java.util.concurrent.Callable;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.FutureTask;

/** Exercised through Android's system Back dispatcher; all pages are synthetic. */
public final class NavHostInstrumentation extends Instrumentation {
    private Activity activity;
    private FrameLayout scene;
    private final IdentityHashMap<DayNavHost, ArrayDeque<View>> pages = new IdentityHashMap<>();

    private <T> T ui(Callable<T> action) throws Exception {
        FutureTask<T> task = new FutureTask<>(action);
        runOnMainSync(task);
        return task.get();
    }

    private DayNavHost open(long id) {
        DayNavHost host = new DayNavHost(activity, id, "Test navigation", 0, 0f, 0f, false, "Menu");
        scene.addView(host, new FrameLayout.LayoutParams(-1, -1));
        host.add(new View(activity));
        pages.put(host, new ArrayDeque<>());
        return host;
    }

    private View push(DayNavHost host) {
        View page = new View(activity);
        host.add(page);
        host.push("Test page", false);
        pages.get(host).push(page);
        return page;
    }

    private void dispose(DayNavHost host) {
        // Day detaches native subtree roots before releasing individual handles.
        scene.removeView(host);
        DayBridge.releaseView(host);
        pages.remove(host);
    }

    private void await(Callable<Boolean> condition, String failure) throws Exception {
        long until = SystemClock.uptimeMillis() + 4000;
        do {
            if (ui(condition)) return;
            SystemClock.sleep(30);
        } while (SystemClock.uptimeMillis() < until);
        throw new AssertionError(failure);
    }

    private void back(DayNavHost host) throws Exception {
        SystemClock.sleep(500); // Complete the prior Material transition before the next gesture.
        int depth = ui(host::depth);
        sendKeyDownUpSync(KeyEvent.KEYCODE_BACK);
        await(() -> host.depth() == depth - 1, "System Back did not pop the expected host");
        // A real Day binding receives NavBack and then releases this page's native subtree.
        ui(() -> { host.removePage(pages.get(host).pop()); return null; });
    }

    private void refreshScrollingMenu() throws Exception {
        String titles = "A\u001fB\u001fC\u001fD\u001fE\u001fF\u001fG";
        View menu = ui(() -> {
            View view = DayBridge.makeNavMenu(-1005, titles, "", "");
            DayBridge.setNavRefreshing(view, false);
            scene.addView(view, new FrameLayout.LayoutParams(380, 600));
            return view;
        });
        waitForIdleSync();
        for (int i = 0; i < 20; i++) {
            final boolean bottom = i % 2 != 0;
            ui(() -> {
                DayBridge.setNavMenuSelected(menu, bottom ? 6 : 0);
                if (!bottom) DayBridge.updateNavMenu(menu, titles, "", "");
                if (!DayBridge.navScrollToEdge(menu, bottom)) throw new AssertionError("Missing menu list");
                return null;
            });
            // Refresh again while RecyclerView is laying out the previous selection.
            SystemClock.sleep(25);
        }
        waitForIdleSync();
        ui(() -> { scene.removeView(menu); return null; });
    }

    private void savedState(DayNavHost host) throws Exception {
        CountDownLatch saved = new CountDownLatch(1);
        Application.ActivityLifecycleCallbacks listener = new Application.ActivityLifecycleCallbacks() {
            public void onActivitySaveInstanceState(Activity a, Bundle b) {
                if (a == activity) saved.countDown();
            }
            public void onActivityCreated(Activity a, Bundle b) {}
            public void onActivityStarted(Activity a) {}
            public void onActivityResumed(Activity a) {}
            public void onActivityPaused(Activity a) {}
            public void onActivityStopped(Activity a) {}
            public void onActivityDestroyed(Activity a) {}
        };
        activity.getApplication().registerActivityLifecycleCallbacks(listener);
        try {
            ui(() -> {
                push(host);
                activity.startActivity(new Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_HOME));
                return null;
            });
            if (!saved.await(5, TimeUnit.SECONDS)) throw new AssertionError("Activity never saved state");
            View next = ui(() -> {
                host.pop();
                host.removePage(pages.get(host).pop());
                push(host);
                View top = push(host);
                if (host.depth() != 1) throw new AssertionError("Mutations applied to saved FragmentManager");
                return top;
            });
            Intent bringBack = activity.getPackageManager().getLaunchIntentForPackage(activity.getPackageName());
            bringBack.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_REORDER_TO_FRONT);
            getTargetContext().startActivity(bringBack);
            await(() -> host.depth() == 2 && next.isShown(), "Queued model changes missing after resume");
            back(host);
            back(host);
        } finally {
            activity.getApplication().unregisterActivityLifecycleCallbacks(listener);
        }
    }

    @Override public void onCreate(Bundle args) { super.onCreate(args); start(); }

    @Override public void onStart() {
        Bundle result = new Bundle();
        try {
            Intent launch = getTargetContext().getPackageManager()
                    .getLaunchIntentForPackage(getTargetContext().getPackageName());
            launch.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
            activity = startActivitySync(launch);
            waitForIdleSync();
            DayNavHost main = ui(() -> {
                scene = new FrameLayout(activity);
                ((ViewGroup) activity.findViewById(android.R.id.content)).addView(scene,
                        new FrameLayout.LayoutParams(-1, -1));
                return open(-1001);
            });
            refreshScrollingMenu();
            // AndroidX attaches the root during its own FragmentTransaction. A view or
            // fragment lifecycle observer can synchronously request another Day page there.
            DayNavHost observer = ui(() -> {
                DayNavHost host = new DayNavHost(activity, -1004, "Lifecycle observer", 0, 0f, 0f, false, "Menu");
                scene.addView(host);
                pages.put(host, new ArrayDeque<>());
                host.add(new View(activity) {
                    boolean requested;
                    @Override protected void onAttachedToWindow() {
                        super.onAttachedToWindow();
                        if (!requested) {
                            requested = true;
                            push(host);
                        }
                    }
                });
                return host;
            });
            await(() -> observer.depth() == 1, "Push requested from root attachment was lost");
            back(observer);
            ui(() -> { dispose(observer); return null; });

            View mainPage = ui(() -> push(main));
            DayNavHost modal = ui(() -> {
                DayNavHost top = open(-1002);
                push(top);
                push(top);
                return top;
            });

            // The cover's Done and system Back both release its native subtree once hidden.
            // A regular navigation transition can detach that subtree without releasing it.
            ui(() -> { scene.removeView(modal); scene.addView(modal); return null; });
            back(modal);
            await(() -> main.depth() == 1 && mainPage.isShown(),
                    "Temporary detach or modal Back discarded the underlying page");
            ui(() -> { dispose(modal); return null; });
            await(() -> main.depth() == 1 && mainPage.isShown(), "Modal dismissal popped the main page");
            back(main);

            DayNavHost sibling = ui(() -> {
                push(main);
                DayNavHost next = open(-1003);
                push(next);
                return next;
            });
            back(sibling);
            back(main); // the sibling is still mounted at its root.

            // An offscreen or hidden guarded sibling must not consume system Back.
            ui(() -> {
                push(main); push(sibling);
                sibling.setGuard(true);
                sibling.setVisibility(View.GONE);
                return null;
            });
            back(main);
            await(() -> sibling.depth() == 1, "Hidden sibling lost its retained page");
            ui(() -> {
                sibling.setVisibility(View.VISIBLE);
                sibling.setGuard(false);
                return null;
            });
            back(sibling);

            // Three writes can share a single reducer turn. An earlier queued primary
            // switch must not win over the final push or over the return to the sibling.
            ui(() -> { push(main); push(sibling); push(main); return null; });
            back(main);
            back(sibling);
            back(main);

            // Transfer a retained page while both host queues have work. The old host's
            // eventual native removal must not erase the receiving host's ownership.
            View transferred = ui(() -> push(main));
            await(() -> main.depth() == 1, "Transfer source did not show its page");
            ui(() -> {
                main.pop();
                main.removePage(pages.get(main).pop());
                sibling.add(transferred);
                sibling.push("Transferred page", false);
                pages.get(sibling).push(transferred);
                return null;
            });
            await(() -> sibling.depth() == 1 && transferred.isShown()
                    && DayNavHost.pageHosts.get(transferred) == sibling, "Transferred page lost its new host");
            back(sibling);

            savedState(main);

            // A permanently removed host can be below a sibling with two live entries.
            ui(() -> { push(main); push(sibling); push(sibling); dispose(main); return null; });
            back(sibling);
            back(sibling);
            ui(() -> {
                dispose(sibling);
                ((ViewGroup)scene.getParent()).removeView(scene);
                return null;
            });
            result.putString("stream", "PASS Android native navigation history after host release and reattachment\n");
            finish(Activity.RESULT_OK, result);
        } catch (Throwable error) {
            result.putString("stream", android.util.Log.getStackTraceString(error));
            finish(Activity.RESULT_CANCELED, result);
        }
    }
}
