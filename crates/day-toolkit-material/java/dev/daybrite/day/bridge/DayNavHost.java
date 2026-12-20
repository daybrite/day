// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

package dev.daybrite.day.bridge;

import android.content.Context;
import android.os.Bundle;
import android.view.LayoutInflater;
import android.view.Menu;
import android.view.MenuItem;
import android.view.SubMenu;
import android.view.View;
import android.view.ViewGroup;
import android.widget.FrameLayout;
import android.widget.EditText;
import android.widget.LinearLayout;
import android.text.Editable;
import android.text.TextWatcher;
import com.google.android.material.textfield.TextInputEditText;
import com.google.android.material.textfield.TextInputLayout;
import android.util.TypedValue;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.WeakHashMap;

import androidx.fragment.app.Fragment;
import androidx.activity.OnBackPressedCallback;
import androidx.fragment.app.FragmentActivity;
import androidx.fragment.app.FragmentManager;
import com.google.android.material.appbar.AppBarLayout;
import com.google.android.material.appbar.CollapsingToolbarLayout;
import com.google.android.material.appbar.MaterialToolbar;
import com.google.android.material.transition.MaterialSharedAxis;

/**
 * Navigation host (docs/navigation.md): an M3 app bar ({@link AppBarLayout} hosting a
 * {@link MaterialToolbar} — title + up arrow) over a page container that is managed by the
 * host's child {@link FragmentManager}. Each Day page rides in a {@link PageFragment} that
 * retains its Rust-owned view (the react-native-screens pattern); a nested push is a back-stack
 * transaction with {@link MaterialSharedAxis} transitions. That buys the whole back story
 * from the system — androidx Fragment seeks the pop transition under the predictive back
 * gesture (progress, cancel, commit) on API 34+, dispatches the hardware/gesture back on
 * every API level via {@link androidx.activity.OnBackPressedDispatcher}, and keeps the
 * predictive back-to-home animation available at the root (its callback is enabled only
 * while the back stack is non-empty). No manual gesture math anywhere.
 *
 * Native pops (gesture, back button, toolbar up) happen first and are then REPORTED to Rust
 * as NavBack with already_popped=1. An answering Popped patch, when the owner sends one, is
 * absorbed by {@link #nativePoppedPages} instead of popping again; removing that same page
 * also consumes its acknowledgement. Rust-initiated pops (dayscript, signal writes) run
 * through {@link #pop} → popBackStack, tagged in {@link #pendingPops} so the back-stack
 * listener does not re-report them.
 *
 * A host with a sidebar is a MENU HOST (docs/navigation.md "The navigation menu"): a
 * destination stays on screen at every width and the sidebar's rows are its navigation menu.
 * From {@link #dockMinDp} wide the rows sit docked beside the page, with the app bar over the
 * page alone; narrower, and wherever the shown destination brings panes of its own, they are a
 * modal navigation drawer ({@link androidx.drawerlayout.widget.DrawerLayout}) that the app
 * bar's menu button opens over the page. The selected destination stays outside fragment
 * history: a system back at its root goes to Rust, which returns to the home destination, and
 * on the home destination the back is the platform's and leaves the app.
 */
public class DayNavHost extends LinearLayout {

    /** Choose a live, visible navigation surface in the activity receiving the intent
     *  or system inset. A dismissed cover can no longer receive its window's events. */
    static DayNavHost visibleHost(FragmentActivity activity) {
        if (activity == null) return null;
        FragmentManager manager = activity.getSupportFragmentManager();
        Fragment primary = manager.getPrimaryNavigationFragment();
        if (primary instanceof StackFragment) {
            DayNavHost host = ((StackFragment) primary).host;
            if (host != null && host.isShown()) return host;
        }
        List<Fragment> fragments = manager.getFragments();
        for (int i = fragments.size() - 1; i >= 0; i--) {
            Fragment fragment = fragments.get(i);
            if (fragment instanceof StackFragment) {
                DayNavHost host = ((StackFragment) fragment).host;
                if (host != null && host.isShown()) return host;
            }
        }
        return null;
    }

    /** The window root whose toolbar this host carries (DayBridge.navHostAttached), null
     *  while it carries none. */
    java.lang.ref.WeakReference<View> toolbarRoot;

    /** Immersive mode: the extra top chrome the floating app bar adds (px; 0 when stacked). */
    static int immersiveTopExtraPx(FragmentActivity activity) {
        DayNavHost h = visibleHost(activity);
        if (h == null || !DayActivity.edgeToEdge) return 0;
        // The app bar's height already includes its status-inset padding — report only the
        // chrome below the status bar, which the activity adds separately.
        return Math.max(0, h.appBar.getHeight() - DayActivity.statusInsetPx);
    }

    /** Edge-to-edge inset pass: keep the floating app bar's title row below the status bar. */
    static void onStatusInset(FragmentActivity activity, int px) {
        DayNavHost h = visibleHost(activity);
        if (h != null && DayActivity.edgeToEdge && h.appBar.getPaddingTop() != px) {
            h.appBar.setPadding(0, px, 0, 0);
            if (h.listColumn != null) h.listColumn.setPadding(0, px, 0, 0);
        }
    }
    /** page view → its host, for removePage routing even after the view is detached. */
    static final WeakHashMap<View, DayNavHost> pageHosts = new WeakHashMap<>();

    final MaterialToolbar toolbar;
    /** The bottom app bar for items placed `Bottom` (docs/toolbars.md), made the first time
     *  any are, and hidden while none are. */
    private com.google.android.material.bottomappbar.BottomAppBar bottomBar;
    /** The bottom bar's status view, if it carries one. */
    private LinearLayout bottomStatus;
    final AppBarLayout appBar;
    /** The window toolbar on this host's app bar (docs/toolbars.md) — the shared painter, bound
     *  to the bar this host already has. Assigned with `toolbar`, in the constructor. */
    private WindowBar windowBar;
    /** The pinned inline search field (docs/search.md): an outlined box over the list. Null
     *  until `setSearch` runs, and null for good when the chrome scrolls (see {@link #searchBar}). */
    TextInputLayout searchLayout;
    /** The field's editor: the box's, or the search view's. */
    EditText searchEdit;
    /** Whichever control sits in the app bar, the box or the search bar; null until `setSearch`. */
    View searchField;
    /** Scrolling chrome's search (docs/search.md): Material's search bar, the pill under the
     *  title that scrolls away with it, and the full-screen search view it expands into, which
     *  borrows the root list for its results while it is up. Null in pinned mode. */
    com.google.android.material.search.SearchBar searchBar;
    com.google.android.material.search.SearchView searchView;
    /** Where the root list lives while the search view is down: its parent, position and layout
     *  params, so the list goes back exactly where it came from. */
    private ViewGroup listHome;
    private int listHomeIndex;
    private ViewGroup.LayoutParams listHomeParams;
    /** System Back while the search view is up collapses it, as Material's own apps do. */
    private OnBackPressedCallback searchBackCallback;
    /** Suppresses the echo while day writes the app's query back into the field. */
    boolean searchSyncing;
    private androidx.coordinatorlayout.widget.CoordinatorLayout scrollingChrome;
    private View scrollingContent;
    private int chromeOffset;
    private boolean scrollingSearchShown;
    private boolean largeTitle;
    private CollapsingToolbarLayout collapsingTitle;
    final FrameLayout pages;
    /// The menu host's frame (see the class comment): the page column as its content and
    /// {@link #sheet} as its start drawer. NULL for a host that is a stack at every size (a
    /// `nav_stack()`, a nav pinned to one): pages only, with no rows to place.
    final androidx.drawerlayout.widget.DrawerLayout drawer;
    /// The drawer's sheet. Material's NavigationView with an empty menu, used as a container:
    /// it brings the M3 drawer surface and shape, the 360dp width limit, and the predictive
    /// back that shrinks the sheet under the gesture. NULL alongside `drawer`.
    final com.google.android.material.navigation.NavigationView sheet;
    /// Where the rows sit while docked, beside the page column. NULL alongside `drawer`.
    final FrameLayout dockSlot;
    /// The rows' container: the Pane::Sidebar page's permanent home. The page is a plain child
    /// here, not a fragment, so the container is free to move between the sheet and the dock.
    /// NULL alongside `drawer`.
    final FrameLayout listPane;
    /// What moves between {@link #sheet} and {@link #dockSlot}: the inline search field over
    /// {@link #listPane}, so the field travels with the rows it filters. NULL alongside `drawer`.
    final LinearLayout listColumn;
    /// The column that carries the app bar, the pages and a bottom bar: this host itself, or a
    /// menu host's page column, so the bar sits over the page and never over docked rows.
    private final LinearLayout chrome;
    /// The app pinned a split: the rows stay docked at every width.
    private final boolean pinnedDock;
    /// The host width, dp, from which the rows dock (`SizeClass::EXPANDED_MIN_WIDTH`).
    private final float dockMinDp;
    private final float listDockMinDp;
    /// Docked rows get a button that hides them (`NavProps::sidebar_toggle`). The drawer's
    /// menu button does not ask: it is the only way to the rows.
    private final boolean dockButton;
    /// The menu button's accessibility label.
    private final String menuLabel;
    /// The rows are in the dock, not the sheet.
    private boolean docked;
    /// Docked, and hidden with the menu button.
    private boolean dockHidden;
    /// The shown destination fills the page area with panes of its own
    /// (`NavPatch::SidebarYields`): reserve room for the list and detail before docking.
    private boolean yields;
    /// A back at the shown destination's root returns to the home destination
    /// (`NavPatch::SectionBack`); false on the home destination itself.
    private boolean sectionBack;
    /// A destination has been shown, so the next one arrives with a transition.
    private boolean sectionShown;
    /// System Back while the drawer is open closes it. Added when the drawer opens, so it
    /// sits above every callback added before, and removed when it closes.
    private OnBackPressedCallback drawerBackCallback;
    private boolean dockPosted;
    final long hostNode;
    String rootTitle; // not final: NavPatch::Title retitles the root live
    private final FragmentManager owners;
    private final StackFragment owner;
    private final FrameLayout ownerSlot;
    private static long nextPush;
    private FragmentManager fm;
    private final ArrayDeque<Runnable> pendingPages = new ArrayDeque<>();
    /** Pushes and pops still in {@link #pendingPages}; see {@link #movePage}. */
    private int queuedMoves;
    private boolean drainPosted;
    private boolean released;
    private final int containerId;
    /** Back-stack names used by Android fragment diagnostics. */
    private final String prefix;
    private final ArrayList<PageFragment> frags = new ArrayList<>();
    private final ArrayList<String> titles = new ArrayList<>();
    /** Per-pushed-page immersive-chrome flags, parallel to `titles`; root policy is separate. */
    private final ArrayList<Boolean> immersives = new ArrayList<>();
    private boolean rootImmersive = false;

    private boolean topImmersive() {
        return immersives.isEmpty() ? rootImmersive : immersives.get(immersives.size() - 1);
    }
    /** Back-stack entries of ours the listener has already accounted for. */
    private int knownEntries;
    /** Pops the native side already performed — absorb the answering Popped patch. */
    private final ArrayList<PageFragment> nativePoppedPages = new ArrayList<>();
    /** Adaptive hosts have a selected section, not a history entry for that section. */
    private OnBackPressedCallback sectionBackCallback;
    /** Back guard (docs/navigation.md): while armed, a native back must not pop — it emits
     *  NavBack{already_popped=0} so Rust's guard decides. */
    private boolean guarded;
    /** Added LAZILY on the first arm so it lands after the FragmentManager's own back callback
     *  (OnBackPressedDispatcher is LIFO), giving ours priority while enabled. */
    private OnBackPressedCallback guardCallback;
    /** Pops we initiated via popBackStack — the listener must not re-report them. */
    private int pendingPops;

    /** `form`: 0 a stack at every size, 1 a menu host whose rows dock from `dockMinDp`, 2 a
     *  menu host whose rows stay docked (the app pinned a split). */
    public DayNavHost(Context ctx, long hostNode, String title, int form, float dockMinDp,
            float listDockMinDp, boolean dockButton, String menuLabel) {
        super(ctx);
        setOrientation(VERTICAL);
        this.hostNode = hostNode;
        this.rootTitle = title;
        this.prefix = "day-nav-" + hostNode + "-";
        this.pinnedDock = form == 2;
        this.dockMinDp = dockMinDp;
        this.listDockMinDp = listDockMinDp;
        this.dockButton = dockButton;
        this.menuLabel = menuLabel;

        toolbar = new MaterialToolbar(ctx);
        windowBar = new WindowBar(toolbar);
        windowBar.host = this;
        toolbar.setTitle(title);
        toolbar.setNavigationOnClickListener(new OnClickListener() {
            @Override public void onClick(View v) {
                // At a destination's root the icon is the menu button, not a back.
                if (drawer != null && titles.size() <= 1) {
                    toggleMenu();
                    return;
                }
                if (titles.isEmpty()) return;
                if (guarded) {
                    // Route through Rust's guard instead of popping (docs/navigation.md).
                    DayBridge.nativeOnEvent(hostNode, DayBridge.K_NAV_BACK, 0.0, null);
                } else {
                    // Pop natively (animated); the back-stack listener reports it to Rust.
                    fm.popBackStack();
                }
            }
        });
        // Allocated before the bar, which names it as the view whose scrolling lifts it.
        containerId = View.generateViewId();
        appBar = new AppBarLayout(ctx);
        appBar.addView(toolbar, new AppBarLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
        // LIFT ON SCROLL (docs/toolbars.md) — Material 3's answer to the same question iOS
        // answers with a bar that blends into the content until you scroll: at rest the bar is
        // `colorSurface`, the same tone as the panes below it, so there is no band across the
        // window; once a scrolling child passes beneath it, `AppBarLayout` raises it to
        // `colorSurfaceContainer` and the separation appears exactly when it means something.
        //
        // It matters most on a tablet. A full-width bar in a different color above two tiled
        // panes reads as a stripe between the content and the status bar rather than as chrome
        // belonging to either pane; toned with the panes, it reads as their shared header.
        appBar.setLiftOnScroll(true);
        appBar.setLiftOnScrollTargetViewId(containerId);

        pages = new FrameLayout(ctx);
        pages.setId(containerId);
        // Day owns the outer host view. AndroidX owns this inner container and all its
        // page transactions, including their removal when the complete host is released.
        ownerSlot = new FrameLayout(ctx);
        ownerSlot.setId(View.generateViewId());
        owner = new StackFragment();
        owner.host = this;
        owner.content = pages;
        owners = ((FragmentActivity) ctx).getSupportFragmentManager();
        owners.beginTransaction().setReorderingAllowed(true).add(ownerSlot, owner, null)
                .commitAllowingStateLoss();
        final float density = ctx.getResources().getDisplayMetrics().density;
        if (form != 0) {
            listPane = new FrameLayout(ctx);
            // A column, so an inline search field can sit above the rows (see setSearch).
            listColumn = new LinearLayout(ctx);
            listColumn.setOrientation(VERTICAL);
            listColumn.addView(listPane, new LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f));
            if (DayActivity.edgeToEdge) listColumn.setPadding(0, DayActivity.statusInsetPx, 0, 0);
            chrome = new LinearLayout(ctx);
            chrome.setOrientation(VERTICAL);
            dockSlot = new FrameLayout(ctx);
            LinearLayout body = new LinearLayout(ctx);
            body.setOrientation(HORIZONTAL);
            body.addView(dockSlot, new LayoutParams(
                    Math.round(DOCK_MIN_DP * density), ViewGroup.LayoutParams.MATCH_PARENT));
            body.addView(chrome, new LayoutParams(0, ViewGroup.LayoutParams.MATCH_PARENT, 1f));
            drawer = new androidx.drawerlayout.widget.DrawerLayout(ctx) {
                @Override protected void onMeasure(int w, int h) {
                    // DrawerLayout refuses anything but exact sizes, and a host can be asked
                    // what it would like before Day places it.
                    super.onMeasure(
                            MeasureSpec.makeMeasureSpec(MeasureSpec.getSize(w), MeasureSpec.EXACTLY),
                            MeasureSpec.makeMeasureSpec(MeasureSpec.getSize(h), MeasureSpec.EXACTLY));
                }
                @Override protected void onLayout(boolean changed, int l, int t, int r, int b) {
                    super.onLayout(changed, l, t, r, b);
                    // The host's width decides where the rows go. Moving them is a change to
                    // the hierarchy, so it waits for this pass to finish.
                    if (wantsDock() != docked || dockWidthPx() != dockSlot.getLayoutParams().width) {
                        postDock();
                    }
                }
            };
            // Material 3's scrim: 32% of the scrim role, where the framework's own is 60% black.
            drawer.setScrimColor(0x52000000);
            drawer.addView(body, new androidx.drawerlayout.widget.DrawerLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
            sheet = new com.google.android.material.navigation.NavigationView(ctx);
            androidx.drawerlayout.widget.DrawerLayout.LayoutParams sp =
                    new androidx.drawerlayout.widget.DrawerLayout.LayoutParams(
                            ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.MATCH_PARENT);
            sp.gravity = android.view.Gravity.START;
            drawer.addView(sheet, sp);
            drawer.addDrawerListener(new androidx.drawerlayout.widget.DrawerLayout.SimpleDrawerListener() {
                @Override public void onDrawerOpened(View v) {
                    syncDrawerBack();
                }
                @Override public void onDrawerClosed(View v) {
                    syncDrawerBack();
                    // The rows keep the keyboard no longer than they are on screen.
                    DayKeyboard.endEditing(listColumn);
                }
                @Override public void onDrawerStateChanged(int state) {
                    syncDrawerBack();
                }
            });
            addView(drawer, new LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f));
        } else {
            // A permanent stack: pages only, no rows to place.
            listPane = null;
            listColumn = null;
            dockSlot = null;
            sheet = null;
            drawer = null;
            chrome = this;
        }

        if (DayActivity.edgeToEdge) {
            // Immersive (docs/layout.md): the page container fills the host and the app bar
            // floats transparent above it — page content runs under the status bar and
            // toolbar, padding itself by day::safe_area(). The app bar carries the status-bar
            // inset as top padding so the title row sits below the system chrome.
            appBar.setElevation(0f);
            toolbar.setBackgroundColor(android.graphics.Color.TRANSPARENT);
            appBar.setPadding(0, DayActivity.statusInsetPx, 0, 0);
            appBar.addOnLayoutChangeListener(new OnLayoutChangeListener() {
                @Override public void onLayoutChange(View v, int l, int t, int r, int b,
                        int ol, int ot, int or, int ob) {
                    if ((b - t) != (ob - ot)) DayActivity.reportTopInset();
                }
            });
            FrameLayout overlay = new FrameLayout(ctx);
            overlay.addView(ownerSlot, new FrameLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
            overlay.addView(appBar, new FrameLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
            chrome.addView(overlay, new LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f));
        } else {
            chrome.addView(appBar, new LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT,
                    ViewGroup.LayoutParams.WRAP_CONTENT));
            chrome.addView(ownerSlot, new LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f));
        }
        if (drawer != null) {
            sectionBackCallback = new OnBackPressedCallback(false) {
                @Override public void handleOnBackPressed() {
                    DayBridge.nativeOnEvent(hostNode, DayBridge.K_NAV_BACK, 0.0, null);
                }
            };
            ((FragmentActivity) ctx).getOnBackPressedDispatcher()
                    .addCallback(sectionBackCallback);
            // Where the rows start: the window's width stands in for the host's until the
            // first layout, so a tablet never opens on a drawer it then has to dock.
            applyDock();
        }
        syncChrome();
    }

    private void ownerMounted() {
        fm = owner.getChildFragmentManager();
        fm.addOnBackStackChangedListener(new FragmentManager.OnBackStackChangedListener() {
            // Predictive-gesture pops commit on their own schedule, so reconcile from every
            // hook and once more next tick — resync() is idempotent (knownEntries guard).
            @Override public void onBackStackChanged() {
                resync();
                pages.post(resyncRunnable);
            }
            @Override public void onBackStackChangeCommitted(
                    androidx.fragment.app.Fragment f, boolean pop) {
                // This hook precedes the settled history/view state. Reconcile only
                // after FragmentManager completes its transaction.
                pages.post(resyncRunnable);
            }
        });
        resumePages();
    }

    private void resumePages() {
        // Both model observers and lifecycle methods can run inside a FragmentManager
        // transaction. Reconcile on the next UI turn, after AndroidX finishes dispatching.
        if (released || drainPosted || pendingPages.isEmpty()) return;
        drainPosted = true;
        ((FragmentActivity) getContext()).getWindow().getDecorView().post(this::drainPages);
    }

    private void drainPages() {
        while (!released && fm != null && !fm.isDestroyed() && !fm.isStateSaved()
                && !pendingPages.isEmpty()) {
            pendingPages.removeFirst().run();
        }
        drainPosted = false;
    }

    private void changePage(Runnable action) {
        if (released) return;
        // AndroidX forbids a pop after onSaveInstanceState. Preserve both the model
        // order and each retained page until the owner has a writable child manager.
        pendingPages.addLast(action);
        resumePages();
    }

    /** Queue a push or a pop. Only the last move a drain applies plays its transition; the
     *  ones before it land at once ({@link #queuedMoves} is above zero while they run).
     *
     *  The rule prevents a crash. A push or pop animates two fragments under one merged
     *  transition, and that transition starts at the container's next draw. A second
     *  transaction before that draw cancels it, and AndroidX Fragment 1.9.1 then completes
     *  only the entering fragment's operation: both register on one cancellation signal,
     *  which keeps a single listener. The leaving fragment's operation stays "running" until
     *  the orphaned transition ends about half a second later, and a system Back inside that
     *  window destroys the fragment's view and then asks the operation for it
     *  (IllegalStateException from SpecialEffectsController.completeBack). Two pushes in one
     *  reducer turn followed by Back did exactly that. */
    private void movePage(Runnable move) {
        if (released) return;
        queuedMoves++;
        changePage(() -> {
            queuedMoves--;
            move.run();
        });
    }

    /** Android dispatches predictive Back to the primary fragment's child manager. When
     *  stacks overlap, the latest visible push wins; popping it reveals the preceding one. */
    private Fragment backOwner() {
        StackFragment latest = null;
        long order = 0;
        for (Fragment f : owners.getFragments()) {
            if (!(f instanceof StackFragment)) continue;
            StackFragment stack = (StackFragment) f;
            if (stack.getView() == null || !stack.getView().isShown() || stack.pushOrder.isEmpty()) continue;
            long last = stack.pushOrder.get(stack.pushOrder.size() - 1);
            if (last > order) {
                latest = stack;
                order = last;
            }
        }
        return latest;
    }

    private void refreshBackOwner() {
        if (owners.isDestroyed()) return;
        Fragment target = backOwner();
        Fragment current = owners.getPrimaryNavigationFragment();
        if (current != target && (target != null || current instanceof StackFragment)) {
            // Called on the window queue, after same-turn pushes, pops and detachments.
            owners.beginTransaction().setPrimaryNavigationFragment(target).commitNowAllowingStateLoss();
        }
    }

    /** Permanent Day handle release. A temporary view detach (a transition or reparent)
     *  keeps the same owner fragment, its pages, and their native back history. */
    void release() {
        if (released) return;
        released = true;
        pages.removeCallbacks(resyncRunnable);
        if (sectionBackCallback != null) sectionBackCallback.remove();
        if (guardCallback != null) guardCallback.remove();
        if (searchBackCallback != null) searchBackCallback.remove();
        if (drawerBackCallback != null) {
            drawerBackCallback.remove();
            drawerBackCallback = null;
        }
        frags.clear();
        pendingPages.clear();
        queuedMoves = 0;
        pageHosts.entrySet().removeIf(entry -> entry.getValue() == this);
        owner.host = null;
        if (owners.isDestroyed()) return;
        owner.pushOrder.clear();
        View decor = ((FragmentActivity) getContext()).getWindow().getDecorView();
        owners.beginTransaction().remove(owner)
                .runOnCommit(() -> decor.post(this::refreshBackOwner)).commitAllowingStateLoss();
    }

    private int myEntries() {
        return fm == null ? 0 : fm.getBackStackEntryCount();
    }

    private final Runnable resyncRunnable = new Runnable() {
        @Override public void run() {
            resync();
        }
    };

    /** Reconcile bookkeeping with the back stack. Pops the native container performed
     *  (gesture, back button, up arrow) are reported to Rust on the next main-loop tick:
     *  this can run while the FragmentManager is still executing, and Rust's reaction
     *  (removing the page subtree) lands back in fragment transactions — re-entrant
     *  execution is an IllegalStateException. */
    /**
     * The inline search field belongs to the TOP-LEVEL list only (docs/search.md): it filters
     * that list, so on a pushed detail page there is nothing for it to filter. Driven from
     * `resync`, the one place the stack depth is reconciled, so every route in — push, pop,
     * predictive-back — obeys the same rule.
     */
    /** A stack whose root page is its list? A menu host never is: its rows live in the menu
     *  and a destination is always on screen. */
    private boolean stacked() {
        return drawer == null;
    }

    /** Navigation controls must not inherit the root search area's scroll offset.
     * Keep the same MaterialToolbar (and its actions) outside CoordinatorLayout on
     * destinations and tiled layouts. Only the compact root lends it to AppBarLayout.
     * This structural separation also protects Up from a late root fling/snap callback. */
    private void syncToolbarPlacement(int depth) {
        boolean pinned = depth > 0 || !stacked();
        ViewGroup parent = (ViewGroup) toolbar.getParent();
        ViewGroup target = pinned ? this : appBar;
        if (parent == target) return;
        parent.removeView(toolbar);
        if (pinned) {
            addView(toolbar, indexOfChild(scrollingChrome), new LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
            toolbar.setBackgroundColor(themeColor(
                    com.google.android.material.R.attr.colorSurface, 0xFFFFFFFF));
        } else {
            appBar.addView(toolbar, 0, new AppBarLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
            toolbar.setBackgroundColor(android.graphics.Color.TRANSPARENT);
        }
        appBar.setExpanded(true, false);
    }

    private void syncSearchVisibility(int depth) {
        if (searchField != null) {
            // Tiled, the list it filters never leaves the screen, so the field stays too.
            boolean show = depth == 0 || !stacked();
            searchField.setVisibility(show ? View.VISIBLE : View.GONE);
            if (searchView != null) {
                if (collapsingTitle == null) syncToolbarPlacement(depth);
                boolean scroll = show && !searchEditing();
                int flags = scroll ? AppBarLayout.LayoutParams.SCROLL_FLAG_SCROLL
                        | AppBarLayout.LayoutParams.SCROLL_FLAG_ENTER_ALWAYS
                        | AppBarLayout.LayoutParams.SCROLL_FLAG_SNAP : 0;
                for (View child : new View[] { toolbar, searchField }) {
                    if (child.getParent() != appBar) continue;
                    AppBarLayout.LayoutParams lp = (AppBarLayout.LayoutParams) child.getLayoutParams();
                    if (lp.getScrollFlags() != flags) { lp.setScrollFlags(flags); child.setLayoutParams(lp); }
                }
                AppBarLayout.LayoutParams searchParams = (AppBarLayout.LayoutParams) searchField.getLayoutParams();
                int width = !stacked() ? Math.round(NAV_SIDEBAR_DP * getResources().getDisplayMetrics().density)
                        : ViewGroup.LayoutParams.MATCH_PARENT;
                if (searchParams.width != width) { searchParams.width = width; searchField.setLayoutParams(searchParams); }
                if (!scroll || show != scrollingSearchShown) appBar.setExpanded(true, false);
                scrollingSearchShown = show;
            }
        }
    }

    /** Whether the user is in the middle of a search: the search view is up, or the pinned box's
     *  editor holds focus. The app bar must not scroll away under either. */
    private boolean searchEditing() {
        return searchView != null ? searchShowing() : searchEdit != null && searchEdit.hasFocus();
    }

    private boolean searchShowing() {
        if (searchView == null) return false;
        com.google.android.material.search.SearchView.TransitionState state =
                searchView.getCurrentTransitionState();
        return state == com.google.android.material.search.SearchView.TransitionState.SHOWING
                || state == com.google.android.material.search.SearchView.TransitionState.SHOWN;
    }

    /** Collapse the search view, for a navigation that leaves the list it searches. */
    private void dismissSearchView() {
        if (searchShowing()) searchView.hide();
    }

    private void resync() {
        if (released) return;
        int now = myEntries();
        if (owner.pushOrder.size() > now) {
            owner.pushOrder.subList(now, owner.pushOrder.size()).clear();
            // An AndroidX callback can run inside a parent transaction; change primary
            // navigation after both managers have completed their work.
            updateBackAfterLayout();
        }
        while (knownEntries > now) {
            knownEntries--;
            int index = knownEntries + 1 + (drawer != null ? 1 : 0);
            final PageFragment popped = index < frags.size() ? frags.get(index) : null;
            if (!titles.isEmpty()) titles.remove(titles.size() - 1);
            if (!immersives.isEmpty()) immersives.remove(immersives.size() - 1);
            if (pendingPops > 0) {
                pendingPops--;
            } else {
                pages.post(new Runnable() {
                    @Override public void run() {
                        // A deferred callback for a released page must not pop a new one.
                        if (popped == null || !frags.contains(popped)) return;
                        nativePoppedPages.add(popped);
                        // kind 5 = NavBack; num 1.0 = the native container already popped.
                        DayBridge.nativeOnEvent(hostNode, DayBridge.K_NAV_BACK, 1.0, null);
                    }
                });
            }
        }
        knownEntries = now;
        syncChrome();
    }

    int depth() {
        return titles.size();
    }

    /** Whether a system back would do something here — pop a page, or ask an armed guard —
     *  rather than fall through to the activity (DayBridge.nativeBack). */
    boolean canBack() {
        if (guarded || myEntries() > 0) return true;
        if (drawer == null) return depth() > 0;
        return menuOpen() || (sectionBack && depth() == 1);
    }

    private void syncSectionBack() {
        if (sectionBackCallback != null) {
            sectionBackCallback.setEnabled(isShown() && sectionBack && !guarded
                    && titles.size() == 1 && myEntries() == 0);
        }
    }

    /** `NavPatch::SectionBack`: whether a back at the shown destination's root returns to the
     *  home destination (Rust decides which one that is). */
    void setSectionBack(boolean on) {
        sectionBack = on;
        syncSectionBack();
    }

    /** A list-backed destination needs room for three columns before the sidebar docks. */
    void setSidebarYields(boolean on) {
        if (yields == on) return;
        yields = on;
        postDock();
    }

    /** `NavPatch::RowActivated`: a row was picked, so a menu over the page closes. */
    void rowActivated() {
        if (drawer != null && !docked) drawer.closeDrawer(sheet);
    }

    /** The menu button, and dayscript's `toolbar: day::sidebar_toggle`: open or close the
     *  drawer, or show or hide the docked rows. False on a host with no menu. */
    boolean toggleMenu() {
        if (drawer == null) return false;
        if (docked) {
            dockHidden = !dockHidden;
            dockSlot.setVisibility(dockHidden ? GONE : VISIBLE);
            syncChrome();
        } else if (drawer.isDrawerOpen(sheet)) {
            drawer.closeDrawer(sheet);
        } else {
            DayKeyboard.endEditing(pages);
            drawer.openDrawer(sheet);
        }
        return true;
    }

    /** The drawer is open over the page, or on its way there. */
    private boolean menuOpen() {
        return drawer != null && !docked && drawer.isDrawerVisible(sheet);
    }

    private void syncDrawerBack() {
        boolean open = menuOpen() && isShown() && !released;
        if (open == (drawerBackCallback != null)) return;
        if (!open) {
            drawerBackCallback.remove();
            drawerBackCallback = null;
            return;
        }
        drawerBackCallback = new OnBackPressedCallback(true) {
            @Override public void handleOnBackPressed() {
                drawer.closeDrawer(sheet);
            }
        };
        ((FragmentActivity) getContext()).getOnBackPressedDispatcher()
                .addCallback(drawerBackCallback);
    }

    /** Should the rows be docked beside the page now? */
    private boolean wantsDock() {
        if (pinnedDock) return true;
        return hostWidthDp() >= (yields ? listDockMinDp : dockMinDp);
    }

    /** The host's width, dp; the window's until the first layout. */
    private float hostWidthDp() {
        return getWidth() > 0
                ? getWidth() / getResources().getDisplayMetrics().density
                : getResources().getConfiguration().screenWidthDp;
    }

    /** The docked rows' width: three tenths of the host, held between Material's compact
     *  drawer and its 360dp container. */
    private int dockWidthPx() {
        float dp = Math.max(DOCK_MIN_DP, Math.min(DOCK_MAX_DP, hostWidthDp() * 0.3f));
        return Math.round(dp * getResources().getDisplayMetrics().density);
    }

    private void postDock() {
        if (dockPosted || released) return;
        dockPosted = true;
        post(() -> {
            dockPosted = false;
            applyDock();
        });
    }

    /** Put the rows where the width says: in the dock beside the page, or in the drawer's
     *  sheet. One view moves; the rows inside it are the same views either way. */
    private void applyDock() {
        if (drawer == null || released) return;
        boolean dock = wantsDock();
        ViewGroup home = dock ? dockSlot : sheet;
        if (listColumn.getParent() != home) {
            if (dock) drawer.closeDrawer(sheet, false);
            ViewGroup from = (ViewGroup) listColumn.getParent();
            if (from != null) from.removeView(listColumn);
            home.addView(listColumn, new FrameLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
        }
        if (dock != docked) {
            docked = dock;
            dockHidden = false;
        }
        int width = dockWidthPx();
        ViewGroup.LayoutParams lp = dockSlot.getLayoutParams();
        if (lp.width != width) {
            lp.width = width;
            dockSlot.setLayoutParams(lp);
        }
        dockSlot.setVisibility(docked && !dockHidden ? VISIBLE : GONE);
        syncChrome();
    }

    private final Runnable updateBack = this::syncBack;

    private void syncBack() {
        if (released || owners.isDestroyed()) return;
        syncSectionBack();
        if (drawer != null) syncDrawerBack();
        if (guardCallback != null) guardCallback.setEnabled(guarded && isShown());
        if (searchBackCallback != null) searchBackCallback.setEnabled(searchShowing() && isShown());
        refreshBackOwner();
    }

    private void updateBackAfterLayout() {
        // A page can detach during a transition or reparent. Post to the window, since a
        // detached host's own queue might never run. Inspect final visibility for every stack.
        if (owners == null || released) return;
        View decor = ((FragmentActivity) getContext()).getWindow().getDecorView();
        decor.removeCallbacks(updateBack);
        decor.post(updateBack);
    }

    @Override protected void onVisibilityChanged(View changed, int visibility) {
        super.onVisibilityChanged(changed, visibility);
        syncSectionBack();
        updateBackAfterLayout();
    }

    @Override protected void onAttachedToWindow() {
        super.onAttachedToWindow();
        syncSectionBack();
        updateBackAfterLayout();
        DayBridge.navHostAttached(this);
    }

    /** A host that attached while its window was not visible (the app started with the screen
     *  off) is not shown, so it left the window's docked bar in place; it claims the bar once
     *  the window shows. navHostAttached keeps every rule it has: an owner already in place
     *  stays, and a host on a hidden tab page is still not shown and still declines. */
    @Override protected void onWindowVisibilityChanged(int visibility) {
        super.onWindowVisibilityChanged(visibility);
        if (visibility == VISIBLE && toolbarRoot == null) DayBridge.navHostAttached(this);
    }

    @Override protected void onDetachedFromWindow() {
        DayBridge.navHostDetached(this);
        super.onDetachedFromWindow();
        updateBackAfterLayout();
    }

    /** Arm/disarm the back guard (NavPatch::GuardTop). While armed, the system/gesture back and
     *  the toolbar up-arrow route to Rust as NavBack{already_popped=0} so the app's guard
     *  decides; a Proceed then calls navPop (docs/navigation.md). The predictive-back preview is
     *  unavailable while armed (our callback owns the gesture). */
    void setGuard(boolean on) {
        this.guarded = on;
        if (guardCallback == null) {
            if (!on) return; // never armed yet — nothing to toggle
            guardCallback = new OnBackPressedCallback(false) {
                @Override public void handleOnBackPressed() {
                    DayBridge.nativeOnEvent(hostNode, DayBridge.K_NAV_BACK, 0.0, null);
                }
            };
            ((FragmentActivity) getContext()).getOnBackPressedDispatcher()
                    .addCallback(guardCallback);
        }
        guardCallback.setEnabled(on && isShown());
        syncSectionBack();
    }

    /** Live retitle of the current top (`NavPatch::Title`): the root title when nothing is
     *  pushed, else the top entry — then re-sync the toolbar. */
    void retitle(String title) {
        changePage(() -> retitlePage(title));
    }

    private void retitlePage(String title) {
        if (titles.isEmpty()) {
            rootTitle = title;
        } else {
            titles.set(titles.size() - 1, title);
        }
        syncChrome();
    }

    /**
     * Install the inline search over the navigation list (docs/search.md).
     *
     * Two forms. With scrolling chrome (`Search::reveal(Scrolls)` or `OnPull`), it is Material's
     * own search: a {@code SearchBar} under the title that scrolls away with it and returns on a
     * pull, and the full-screen {@code SearchView} it expands into when tapped
     * ({@link #installScrollingSearch}). Pinned, it is a Material `TextInputLayout` with a search
     * icon and a clear button, filtering the list in place under a bar that stays put: the list
     * underneath is the result set, and a pinned field reads as part of it.
     */
    void setSearch(final long id, String prompt, String text, boolean hidesOnScroll,
            boolean initiallyHidden) {
        if (searchField != null) {
            return; // already installed
        }
        // A menu host's rows are a menu, not a page under the app bar: its field stays pinned
        // over them, in the drawer and in the dock.
        if (hidesOnScroll && !DayActivity.edgeToEdge && drawer == null) {
            installScrollingSearch(id, prompt, text);
            syncSearchVisibility(depth());
            if (initiallyHidden) {
                // `SearchReveal::OnPull`: the bar starts scrolled away with the title row, and
                // the first scroll up brings it back, Material's enter-always behavior. After
                // the first layout, since a collapse before the app bar has a height is lost.
                appBar.post(() -> appBar.setExpanded(false, false));
            }
            return;
        }
        TextInputLayout box = DayBridge.makeSearchBox(getContext(), prompt);
        EditText edit = box.getEditText();
        edit.setImeOptions(android.view.inputmethod.EditorInfo.IME_ACTION_SEARCH);
        edit.setInputType(android.text.InputType.TYPE_CLASS_TEXT);
        if (text != null && !text.isEmpty()) {
            edit.setText(text);
        }
        edit.addTextChangedListener(new TextWatcher() {
            @Override public void beforeTextChanged(CharSequence s, int a, int b, int c) {}
            @Override public void onTextChanged(CharSequence s, int a, int b, int c) {}
            @Override public void afterTextChanged(Editable e) {
                if (!searchSyncing) {
                    DayBridge.nativeOnEvent(id, DayBridge.K_SEARCH_CHANGED, 0.0, e.toString());
                }
            }
        });
        // The keyboard's Search key (or a hardware Enter) submits the text (docs/search.md):
        // num 1 = submitted. Every change already went out from the watcher above, so this
        // follows the last of them. The keyboard goes away, as after any search.
        edit.setOnEditorActionListener((v, actionId, event) -> {
            boolean enter = event != null && event.getKeyCode() == android.view.KeyEvent.KEYCODE_ENTER;
            if (actionId != android.view.inputmethod.EditorInfo.IME_ACTION_SEARCH && !enter) {
                return false;
            }
            if (event != null && event.getAction() != android.view.KeyEvent.ACTION_DOWN) {
                return true; // the Enter key's release, after its press already submitted
            }
            DayBridge.nativeOnEvent(id, DayBridge.K_SEARCH_CHANGED, 1.0, v.getText().toString());
            android.view.inputmethod.InputMethodManager keyboard =
                    (android.view.inputmethod.InputMethodManager) getContext().getSystemService(
                            android.content.Context.INPUT_METHOD_SERVICE);
            if (keyboard != null) keyboard.hideSoftInputFromWindow(v.getWindowToken(), 0);
            return true;
        });
        int pad = (int) TypedValue.applyDimension(
                TypedValue.COMPLEX_UNIT_DIP, 12f, getResources().getDisplayMetrics());
        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT);
        // Over a menu's rows the field starts where their indicator does, 12dp in and down.
        lp.setMargins(pad, listColumn != null ? pad : pad / 2, pad, pad / 2);
        box.setLayoutParams(lp);
        searchLayout = box;
        searchField = box;
        searchEdit = edit;
        if (listColumn != null) {
            // Inside the list pane, above the list: the field belongs to the surface it filters
            // (docs/search.md), and tiled that surface is one pane rather than the whole window.
            listColumn.addView(box, 0);
        } else {
            // No pane to belong to — directly under the app bar, part of the list's own chrome.
            int at = indexOfChild(appBar) + 1;
            addView(box, at < 0 ? 0 : at);
        }
        // A surface can be built with pages already stacked (a launch deep link), so start from
        // the current depth rather than assuming the root.
        syncSearchVisibility(depth());
    }

    /**
     * Scrolling chrome: Material's search bar in the app bar, and its search view.
     *
     * The app bar (title, actions, and the search bar under them) rides a `CoordinatorLayout`
     * with scroll/enter-always/snap flags, so it scrolls away as the root list scrolls and comes
     * back on the first pull, the behavior Material gives a search bar in a top app bar. Only
     * nested scrolls that start in the root list move it (see the behavior below), never a
     * destination page's.
     *
     * The search bar is a launcher, not a field: tapping it expands the search view over the
     * whole host, keyboard up, and the query is typed there. Material's search view shows its own
     * results, and here the results ARE the navigation list the query filters, so the list is
     * lent to the search view while it is up (its view moves into the search view's content,
     * fragment and all) and returned to its pane as the view collapses. Choosing a row navigates,
     * which collapses the view as well. The query stays in the search bar's text when the view
     * collapses, so the pill reads as the active filter, and the view's own clear button empties
     * it.
     */
    private void installScrollingSearch(final long id, String prompt, String text) {
        Context ctx = getContext();
        int pad = (int) TypedValue.applyDimension(
                TypedValue.COMPLEX_UNIT_DIP, 12f, getResources().getDisplayMetrics());
        String hint = prompt == null ? "" : prompt;
        final com.google.android.material.search.SearchBar bar =
                new com.google.android.material.search.SearchBar(ctx);
        bar.setHint(hint);
        final com.google.android.material.search.SearchView view =
                new com.google.android.material.search.SearchView(ctx);
        view.setHint(hint);
        view.setAutoShowKeyboard(true);
        final EditText edit = view.getEditText();
        edit.setImeOptions(android.view.inputmethod.EditorInfo.IME_ACTION_SEARCH);
        if (text != null && !text.isEmpty()) {
            bar.setText(text);
            edit.setText(text);
        }
        edit.addTextChangedListener(new TextWatcher() {
            @Override public void beforeTextChanged(CharSequence s, int a, int b, int c) {}
            @Override public void onTextChanged(CharSequence s, int a, int b, int c) {}
            @Override public void afterTextChanged(Editable e) {
                bar.setText(e.toString());
                if (!searchSyncing) {
                    DayBridge.nativeOnEvent(id, DayBridge.K_SEARCH_CHANGED, 0.0, e.toString());
                }
            }
        });
        // The keyboard's Search key submits (num 1 = submitted; docs/search.md) and collapses the
        // view onto the filtered list, which is what the query was for.
        edit.setOnEditorActionListener((v, actionId, event) -> {
            boolean enter = event != null && event.getKeyCode() == android.view.KeyEvent.KEYCODE_ENTER;
            if (actionId != android.view.inputmethod.EditorInfo.IME_ACTION_SEARCH && !enter) {
                return false;
            }
            if (event != null && event.getAction() != android.view.KeyEvent.ACTION_DOWN) {
                return true;
            }
            DayBridge.nativeOnEvent(id, DayBridge.K_SEARCH_CHANGED, 1.0, v.getText().toString());
            view.hide();
            return true;
        });

        installScrollingChrome();
        AppBarLayout.LayoutParams searchParams = new AppBarLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        searchParams.setMargins(pad, pad / 2, pad, pad / 2);
        appBar.addView(bar, searchParams);
        // After the app bar, so the expanded view draws over it.
        scrollingChrome.addView(view, new androidx.coordinatorlayout.widget.CoordinatorLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
        view.setupWithSearchBar(bar);
        view.addTransitionListener((sv, previous, now) -> {
            switch (now) {
                case SHOWING:
                    lendListToSearchView();
                    break;
                case HIDING:
                    returnListFromSearchView();
                    break;
                default:
                    break;
            }
            if (searchBackCallback != null) {
                searchBackCallback.setEnabled(
                        searchShowing() && isShown());
            }
            syncSearchVisibility(depth());
        });
        searchBackCallback = new OnBackPressedCallback(false) {
            @Override public void handleOnBackPressed() {
                view.hide();
            }
        };
        ((FragmentActivity) ctx).getOnBackPressedDispatcher().addCallback(searchBackCallback);
        searchBar = bar;
        searchView = view;
        searchField = bar;
        searchEdit = edit;
    }

    /** The root list the search filters: a menu host's rows, else the pages. */
    private View rootList() {
        return listPane != null ? listPane : pages;
    }

    /** Move the root list into the search view's content, remembering where it came from. */
    private void lendListToSearchView() {
        View list = rootList();
        ViewGroup parent = (ViewGroup) list.getParent();
        if (parent == null || listHome != null) return;
        listHome = parent;
        listHomeIndex = parent.indexOfChild(list);
        listHomeParams = list.getLayoutParams();
        parent.removeView(list);
        searchView.addView(list, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
    }

    /** Put the root list back where {@link #lendListToSearchView} found it. */
    private void returnListFromSearchView() {
        View list = rootList();
        if (listHome == null) return;
        ViewGroup parent = (ViewGroup) list.getParent();
        if (parent != null) parent.removeView(list);
        listHome.addView(list, Math.min(listHomeIndex, listHome.getChildCount()), listHomeParams);
        listHome = null;
    }

    /** Match the chrome position to a programmatic jump to either end of the root list. */
    void scrollNavigationChrome(boolean bottom) {
        if (scrollingChrome != null && !searchEditing()) appBar.setExpanded(!bottom, false);
    }

    /** Keep pinned page footers inside the viewport as the app bar grows/shrinks. */
    private void sizeScrollingContent() {
        if (scrollingChrome.getHeight() <= 0) return;
        int height = Math.max(0, scrollingChrome.getHeight() - appBar.getHeight() - chromeOffset);
        ViewGroup.LayoutParams lp = scrollingContent.getLayoutParams();
        if (lp.height != height) {
            lp.height = height;
            scrollingContent.setLayoutParams(lp);
            // The app bar reports its offset from inside the coordinator's own layout pass (a
            // pending `setExpanded(false)` is applied there), and a layout requested during a
            // pass is dropped once the pass clears the flags. The content then keeps the height
            // it had beside the expanded bar, short by the bar's height, until the next scroll.
            // Ask again after the pass.
            if (scrollingChrome.isInLayout()) {
                scrollingChrome.post(scrollingContent::requestLayout);
            }
        }
    }

    void focusSearch() {
        if (searchEdit == null || searchField.getVisibility() != View.VISIBLE) return;
        if (searchView != null) {
            if (!searchShowing()) searchView.show();
            return;
        }
        searchEdit.requestFocus();
        searchEdit.selectAll();
        android.view.inputmethod.InputMethodManager keyboard =
            (android.view.inputmethod.InputMethodManager) getContext().getSystemService(
                android.content.Context.INPUT_METHOD_SERVICE);
        if (keyboard != null) keyboard.showSoftInput(searchEdit,
            android.view.inputmethod.InputMethodManager.SHOW_IMPLICIT);
    }

    /** Day writing the app's query back in — guarded so the watcher does not echo it. */
    void setSearchText(String text) {
        if (searchEdit == null) {
            return;
        }
        String next = text == null ? "" : text;
        if (next.contentEquals(searchEdit.getText())) {
            return;
        }
        searchSyncing = true;
        searchEdit.setText(next);
        if (searchBar != null) searchBar.setText(next);
        searchSyncing = false;
    }

    /** Set the window toolbar (docs/toolbars.md) from day-toolkit-material's `serialize_toolbar` spec and
     *  repaint the app bar. The spec is retained because the bar's menu is shared with the page's
     *  own bar actions, and either side changing repaints both. */
    void setWindowToolbar(String spec) {
        windowBar.setSpec(spec);
        paintBarMenu();
    }

    /** Paint the app bar's menu: the window toolbar's items, then the page's own bar actions.
     *
     *  One bar per window, the app bar, at every width — the same place day-toolkit-uikit puts it
     *  (docs/toolbars.md). Day used to dock a second MaterialToolbar under the pages, which read
     *  as a phone's bottom bar and, tiled on a tablet, as a strip of icons stranded below both
     *  panes with the titled bar above them empty. An action belongs in the top app bar on
     *  Android, and what the bar cannot fit belongs in its overflow.
     *
     *  The toolbar's items lead and the bar actions trail, so a page's own action keeps the
     *  position it had before the window had a toolbar at all. {@link WindowBar#paint} lays the
     *  window's own items down and answers where they end. */
    private void paintBarMenu() {
        windowBar.paint();
        syncBarActions();
    }

    /** The bottom bar (docs/toolbars.md "Placement"): Material's BottomAppBar under the pages,
     *  laid out the way Mail lays out its own. The item before the status is the bar's
     *  navigation icon at the leading edge, the status (a `label` item) sits centered between
     *  the ends, and the items after it are the bar's actions at the trailing edge, always
     *  shown. Hidden while no item is placed there. */
    void paintBottom(WindowBar bar, List<String[]> recs) {
        bar.statuses.clear();
        if (recs.isEmpty()) {
            if (bottomBar != null) bottomBar.setVisibility(GONE);
            return;
        }
        Context ctx = getContext();
        if (bottomBar == null) {
            bottomBar = new com.google.android.material.bottomappbar.BottomAppBar(ctx);
            // Material 3 puts a bottom bar's actions at its start, leaving the end to a floating
            // action button; with no such button, AUTO puts them at the end, where Mail-shaped
            // bars keep them and where the centered status expects them.
            bottomBar.setMenuAlignmentMode(
                    com.google.android.material.bottomappbar.BottomAppBar.MENU_ALIGNMENT_MODE_AUTO);
        }
        // The last child, under the pages, whichever layout the host's chrome took since.
        if (indexOfChild(bottomBar) != getChildCount() - 1) {
            removeView(bottomBar);
            addView(bottomBar, new LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT,
                    ViewGroup.LayoutParams.WRAP_CONTENT));
        }
        bottomBar.setVisibility(VISIBLE);
        Menu menu = bottomBar.getMenu();
        menu.clear();
        bottomBar.setNavigationIcon(null);
        bottomBar.setNavigationOnClickListener(null);
        if (bottomStatus != null) {
            bottomBar.removeView(bottomStatus);
            bottomStatus = null;
        }
        int status = -1;
        for (int i = 0; i < recs.size(); i++) {
            if (recs.get(i).length > 1 && recs.get(i)[1].equals("label")) {
                status = i;
                break;
            }
        }
        // Material 3's bottom bar draws every icon on it, its navigation icon included, in
        // colorOnSurfaceVariant; the actions take the same so the ends match.
        int tint = com.google.android.material.color.MaterialColors.getColor(
                bottomBar, com.google.android.material.R.attr.colorOnSurfaceVariant);
        boolean leading = false;
        int order = 1;
        for (int i = 0; i < recs.size(); i++) {
            String[] f = recs.get(i);
            final String id = f[0];
            String kind = f.length > 1 ? f[1] : "";
            String label = f.length > 2 ? f[2] : "";
            String icon = f.length > 3 ? f[3] : "";
            boolean enabled = f.length > 4 && f[4].equals("1");
            final long action = f.length > 5 ? WindowBar.parseActionId(f[5]) : 0L;
            String extra = f.length > 6 ? f[6] : "";
            if (i == status) {
                bottomStatus = makeStatus(ctx, label);
                bottomBar.addView(bottomStatus, new androidx.appcompat.widget.Toolbar.LayoutParams(
                        ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT,
                        android.view.Gravity.CENTER));
                bar.statuses.put(id, bottomStatus);
                continue;
            }
            if (!kind.equals("button") && !kind.equals("toggle")) continue;
            android.graphics.drawable.Drawable glyph = DayBridge.drawableByName(ctx, icon);
            if (glyph != null) {
                glyph = glyph.mutate();
                glyph.setTint(tint);
            }
            if (i < status && !leading && glyph != null) {
                // The leading item: the bar's navigation icon, at its start.
                leading = true;
                bottomBar.setNavigationIcon(glyph);
                bottomBar.setNavigationContentDescription(label);
                bottomBar.setNavigationOnClickListener(new OnClickListener() {
                    @Override public void onClick(View v) {
                        DayBridge.nativeOnEvent(action, DayBridge.K_MENU_ACTION, 0.0, "");
                    }
                });
                continue;
            }
            MenuItem it = menu.add(Menu.NONE, Menu.NONE, order++, label);
            it.setEnabled(enabled);
            if (glyph != null) {
                it.setIcon(glyph);
                it.setShowAsAction(MenuItem.SHOW_AS_ACTION_ALWAYS);
            } else {
                it.setShowAsAction(MenuItem.SHOW_AS_ACTION_ALWAYS | MenuItem.SHOW_AS_ACTION_WITH_TEXT);
            }
            final boolean toggle = kind.equals("toggle");
            if (toggle) {
                it.setCheckable(true);
                it.setChecked(extra.equals("1"));
                WindowBar.paintToggle(it);
            }
            it.setOnMenuItemClickListener(new MenuItem.OnMenuItemClickListener() {
                @Override public boolean onMenuItemClick(MenuItem mi) {
                    if (toggle) {
                        boolean on = !mi.isChecked();
                        mi.setChecked(on);
                        WindowBar.paintToggle(mi);
                        DayBridge.nativeOnEvent(action, DayBridge.K_TOOLBAR_CHANGED,
                                on ? 1.0 : 0.0, "on");
                    } else {
                        DayBridge.nativeOnEvent(action, DayBridge.K_MENU_ACTION, 0.0, "");
                    }
                    return true;
                }
            });
            bar.items.put(id, it);
        }
    }

    /** The bottom bar's status: one line per line of `text`, the first in the body style and the
     *  rest in the smaller, quieter label style, each ellipsized at its end inside the room
     *  between the bar's icons. */
    private static LinearLayout makeStatus(Context ctx, String text) {
        LinearLayout status = new LinearLayout(ctx);
        status.setOrientation(VERTICAL);
        status.setGravity(android.view.Gravity.CENTER);
        fillStatus(status, text);
        return status;
    }

    static void fillStatus(LinearLayout status, String text) {
        String[] lines = text.split("\n", -1);
        Context ctx = status.getContext();
        for (int i = 0; i < lines.length; i++) {
            android.widget.TextView line;
            if (i < status.getChildCount()) {
                line = (android.widget.TextView) status.getChildAt(i);
            } else {
                line = new android.widget.TextView(ctx);
                line.setSingleLine(true);
                line.setEllipsize(android.text.TextUtils.TruncateAt.END);
                line.setGravity(android.view.Gravity.CENTER);
                line.setTextAppearance(i == 0
                        ? com.google.android.material.R.style.TextAppearance_Material3_BodyMedium
                        : com.google.android.material.R.style.TextAppearance_Material3_LabelMedium);
                line.setTextColor(com.google.android.material.color.MaterialColors.getColor(
                        status, i == 0 ? com.google.android.material.R.attr.colorOnSurface
                                : com.google.android.material.R.attr.colorOnSurfaceVariant));
                status.addView(line, new LinearLayout.LayoutParams(
                        ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT));
            }
            line.setText(lines[i]);
        }
        while (status.getChildCount() > lines.length) {
            status.removeViewAt(status.getChildCount() - 1);
        }
        status.setContentDescription(text.replace('\n', ' '));
    }

    /** A targeted change to one live item: op 0 = enabled, 1 = toggle on, 2 = segment index,
     *  3 = focus the search field. */
    void updateWindowToolbar(String id, int op, double num) {
        windowBar.update(id, op, num);
    }

    /** The app wrote a page search field's text (docs/search.md). */
    void updateWindowToolbarText(String id, String text) {
        windowBar.updateText(id, text);
    }

    /** The window toolbar (docs/toolbars.md) painted onto one Material bar: the spec day-toolkit-material
     *  serializes, the live items it produced, and the targeted updates that follow.
     *
     *  Written once and used twice. A window whose content is a navigation host paints it onto
     *  the host's own app bar, ahead of the page's `bar_action`s. A window with NO navigation
     *  host — one canvas or one form filling the window — gets a bar of its own across the top
     *  ({@link #dock}), because `Cap::Toolbar` answered `Native` before the app built that
     *  window and the app skipped its in-content strip on that answer; dropping the items would
     *  leave it with no commands at all. day-toolkit-uikit gives such a window a navigation bar the same
     *  way. */
    static final class WindowBar {
        private final MaterialToolbar toolbar;
        /** The bar's own container when this is a docked bar; null on a nav host's app bar. */
        private AppBarLayout docked;
        /** The navigation host whose app bar this is, which also carries the bottom bar; null
         *  on a docked bar, where `Bottom` items fold into the overflow as before. */
        DayNavHost host;
        /** The bottom bar's status views, by day id, so new words go into the live view. */
        final HashMap<String, LinearLayout> statuses = new HashMap<>();
        /** The spec as the app last set it, retained so the menu can be repainted from it
         *  whenever the page's own bar actions change. Empty until an app sets one. */
        private String spec = "";
        /** Live toolbar items by their day id, for targeted updates. */
        final HashMap<String, MenuItem> items = new HashMap<>();
        /** Each segmented item's per-segment glyphs, in order, so a change of selection can
         *  lend the new segment's art to the control's own item. */
        final HashMap<String, List<android.graphics.drawable.Drawable>> segmentGlyphMap = new HashMap<>();
        /** The color the bar's glyphs were last tinted to; 0 before the first tint. */
        int lastTint = 0;
        /** A segmented item's segments, in order, for `updateWindowToolbar` op 2. */
        final HashMap<String, List<MenuItem>> segmentItems = new HashMap<>();
        /** A segmented item's declared label, empty when it brought none — see `nameSegmentHead`. */
        final HashMap<String, String> segmentLabels = new HashMap<>();
        /** Each item's UNTINTED glyph. The items share a bar with whatever else is on it, so they
         *  need the same re-tint against what is behind them — a bundled glyph is authored dark
         *  and vanishes on a dark bar. */
        final HashMap<MenuItem, android.graphics.drawable.Drawable> glyphs = new HashMap<>();

        // ── The page's search field (docs/search.md, "Page search") ─────────────────────
        //
        // A collapsible `SearchView` action: the magnifier in the bar, which expands into a
        // field across the whole app bar, with the toolbar's own collapse arrow and the system
        // back to close it. Collapsing clears the query, as a mail app's search does, so a
        // collapsed field never hides a filter still in force.
        //
        // The one item on this bar with state of its own (the user's typing, the caret, the
        // keyboard), so it is the one item a repaint does not rebuild: the MenuItem and its
        // SearchView stay while the spec carries a search record, and leave with it.

        /** Menu item id of the search action, the only item on the bar with one (the others
         *  are `Menu.NONE`), so a repaint can remove everything else around it. */
        private static final int SEARCH_ITEM = 0x5EA4C4;
        private MenuItem searchItem;
        private androidx.appcompat.widget.SearchView searchView;
        /** The search item's dispatch action, current as of the last paint. */
        private long searchAction;
        /** The text Day holds for the field: what the spec or a patch last said, or what the
         *  field last reported. A change equal to it is not sent again. */
        private String searchText = "";
        /** Day is writing the field (or collapsing it as its item leaves): its listeners stay
         *  quiet. */
        private boolean searchSyncing;
        /** Closes the expanded field on the system back, ahead of the navigation's own back,
         *  while the field is open. A toolbar that is not the activity's action bar does not
         *  collapse its action view on back by itself. */
        private androidx.activity.OnBackPressedCallback searchBack;

        WindowBar(MaterialToolbar toolbar) {
            this.toolbar = toolbar;
        }

        void setSpec(String spec) {
            this.spec = spec == null ? "" : spec;
        }

        /** Paint the spec into the bar's (cleared) menu.
         *
         *  The spec is `\u001e` between items, `\u001f` between fields (id, kind, label, icon,
         *  enabled, action, extra). Buttons and toggles become actions; a menu becomes a submenu
         *  built like the app menu; a segmented item becomes a submenu of radio choices; spaces
         *  and separators are the bar's own business and are skipped. */
        void paint() {
            Menu menu = toolbar.getMenu();
            if (searchItem == null) {
                menu.clear();
            } else {
                // Everything but the search action, which keeps its field (see above).
                for (int i = menu.size() - 1; i >= 0; i--) {
                    MenuItem it = menu.getItem(i);
                    if (it != searchItem) menu.removeItem(it.getItemId());
                }
            }
            boolean searched = false;
            items.clear();
            segmentItems.clear();
            segmentLabels.clear();
            segmentGlyphMap.clear();
            glyphs.clear();
            Context ctx = toolbar.getContext();
            // Order 0 is the search action's: the first action after the title, where Android
            // apps keep it.
            int order = 1;
            int groupSeq = 1;
            ArrayList<String[]> bottom = new ArrayList<>();
            for (String rec : spec.split("\u001e", -1)) {
                if (rec.isEmpty()) continue;
                String[] f = rec.split("\u001f", -1);
                String id = f[0];
                String kind = f.length > 1 ? f[1] : "";
                final String label = f.length > 2 ? f[2] : "";
                String icon = f.length > 3 ? f[3] : "";
                boolean enabled = f.length > 4 && f[4].equals("1");
                final long action = f.length > 5 ? parseActionId(f[5]) : 0L;
                String extra = f.length > 6 ? f[6] : "";
                // The item's placement (docs/toolbars.md). `Primary` is what a Material app bar
                // shows as an action come what may; `Secondary` is what it folds into the
                // overflow first; `Automatic` keeps the old rule — an icon earns a slot IF ROOM,
                // and a wordless item would be a blank square, so it goes to the overflow.
                String placement = f.length > 7 ? f[7] : "auto";
                if (placement.equals("bottom")) {
                    // The bottom bar's, where there is one (paintBottom); otherwise folded into
                    // the overflow, which is where a bar with no bottom bar put them before.
                    if (host != null) {
                        bottom.add(f);
                        continue;
                    }
                    placement = "secondary";
                }
                android.graphics.drawable.Drawable glyph = DayBridge.drawableByName(ctx, icon);
                if (kind.equals("button") || kind.equals("toggle")) {
                    MenuItem it = menu.add(Menu.NONE, Menu.NONE, order++, label);
                    it.setEnabled(enabled);
                    showAsAction(it, glyph, placement);
                    final boolean toggle = kind.equals("toggle");
                    if (toggle) {
                        it.setCheckable(true);
                        it.setChecked(extra.equals("1"));
                        paintToggle(it);
                    }
                    it.setOnMenuItemClickListener(new MenuItem.OnMenuItemClickListener() {
                        @Override public boolean onMenuItemClick(MenuItem mi) {
                            if (toggle) {
                                boolean on = !mi.isChecked();
                                mi.setChecked(on);
                                paintToggle(mi);
                                DayBridge.nativeOnEvent(action, DayBridge.K_TOOLBAR_CHANGED,
                                        on ? 1.0 : 0.0, "on");
                            } else {
                                DayBridge.nativeOnEvent(action, DayBridge.K_MENU_ACTION, 0.0, "");
                            }
                            return true;
                        }
                    });
                    items.put(id, it);
                } else if (kind.equals("menu")) {
                    SubMenu sm = menu.addSubMenu(Menu.NONE, Menu.NONE, order++, label);
                    MenuItem it = sm.getItem();
                    it.setEnabled(enabled);
                    showAsAction(it, glyph, placement);
                    DayBridge.buildMenu(sm, extra);
                    items.put(id, it);
                } else if (kind.equals("segmented")) {
                    String[] seg = extra.split("\u001d", -1);
                    int selected = 0;
                    try {
                        selected = Integer.parseInt(seg[0]);
                    } catch (NumberFormatException e) {
                        // an unreadable index selects the first segment
                    }
                    SubMenu sm = menu.addSubMenu(Menu.NONE, Menu.NONE, order++, label);
                    final MenuItem head = sm.getItem();
                    head.setEnabled(enabled);
                    // Each segment is `title` 0x1C `icon`. The control itself carries no glyph;
                    // the segment in force lends it one, so the bar shows the setting as an icon
                    // button that opens the choices — the Material shape of a chooser.
                    final ArrayList<android.graphics.drawable.Drawable> segmentGlyphs = new ArrayList<>();
                    for (int i = 1; i < seg.length; i++) {
                        int cut = seg[i].indexOf('\u001c');
                        String segIcon = cut >= 0 ? seg[i].substring(cut + 1) : "";
                        seg[i] = cut >= 0 ? seg[i].substring(0, cut) : seg[i];
                        segmentGlyphs.add(DayBridge.drawableByName(ctx, segIcon));
                    }
                    if (glyph == null && selected >= 0 && selected < segmentGlyphs.size()) {
                        glyph = segmentGlyphs.get(selected);
                    }
                    showAsAction(head, glyph, placement);
                    segmentGlyphMap.put(id, segmentGlyphs);
                    final ArrayList<MenuItem> segments = new ArrayList<>();
                    // A segmented control carries no label of its own — it is a row of choices, and
                    // the platforms that draw one draw the choices (day-pieces `toolbar_segmented`).
                    // Folded into a menu there is no row to draw them on, and a submenu must be
                    // named or Android renders an empty line with an arrow. The choice in force is
                    // the name: "Dark >" opening Light/System/Dark reads as the setting it is.
                    int group = groupSeq++;
                    for (int i = 1; i < seg.length; i++) {
                        final int idx = i - 1;
                        MenuItem s = sm.add(group, Menu.NONE, i, seg[i]);
                        s.setCheckable(true);
                        s.setChecked(idx == selected);
                        s.setOnMenuItemClickListener(new MenuItem.OnMenuItemClickListener() {
                            @Override public boolean onMenuItemClick(MenuItem mi) {
                                checkSegment(segments, idx);
                                nameSegmentHead(head, segments, label);
                                lendSegmentGlyph(head, segmentGlyphs, idx);
                                DayBridge.nativeOnEvent(action, DayBridge.K_TOOLBAR_CHANGED,
                                        idx, "sel");
                                return true;
                            }
                        });
                        segments.add(s);
                    }
                    sm.setGroupCheckable(group, true, true);
                    items.put(id, head);
                    segmentItems.put(id, segments);
                    segmentLabels.put(id, label);
                    nameSegmentHead(head, segments, label);
                } else if (kind.equals("label")) {
                    MenuItem it = menu.add(Menu.NONE, Menu.NONE, order++, label);
                    it.setEnabled(false);
                    it.setShowAsAction(MenuItem.SHOW_AS_ACTION_NEVER);
                    items.put(id, it);
                } else if (kind.equals("search") && !searched) {
                    searched = true;
                    int cut = extra.indexOf('\u001d');
                    String text = cut >= 0 ? extra.substring(0, cut) : extra;
                    String hint = cut >= 0 ? extra.substring(cut + 1) : label;
                    paintSearch(menu, ctx, label, hint, text, glyph, enabled, action);
                    items.put(id, searchItem);
                }
                // "sep", "space", "flex": the app bar spaces its own actions.
            }
            if (!searched) dropSearch(menu);
            if (host != null) host.paintBottom(this, bottom);
        }

        /** Put the page's search action on the bar, or bring the one already there up to date. */
        private void paintSearch(Menu menu, Context ctx, String label, String hint, String text,
                android.graphics.drawable.Drawable glyph, boolean enabled, long action) {
            searchAction = action;
            if (searchItem == null) {
                final androidx.appcompat.widget.SearchView sv =
                        new androidx.appcompat.widget.SearchView(ctx);
                sv.setIconifiedByDefault(true);
                sv.setMaxWidth(Integer.MAX_VALUE);
                sv.setImeOptions(android.view.inputmethod.EditorInfo.IME_ACTION_SEARCH
                        | android.view.inputmethod.EditorInfo.IME_FLAG_NO_EXTRACT_UI);
                sv.setInputType(android.text.InputType.TYPE_CLASS_TEXT);
                sv.setOnQueryTextListener(
                        new androidx.appcompat.widget.SearchView.OnQueryTextListener() {
                    @Override public boolean onQueryTextChange(String q) {
                        if (!searchSyncing) sendSearchText(q);
                        return true;
                    }
                    @Override public boolean onQueryTextSubmit(String q) {
                        // The text first, if the field has not reported it, then the
                        // submission (docs/search.md); the keyboard then goes away, as after
                        // any search, and the field stays open with the query that ran.
                        sendSearchText(q);
                        DayBridge.nativeOnEvent(searchAction, DayBridge.K_TOOLBAR_CHANGED, 0.0,
                                "submit:" + q);
                        sv.clearFocus();
                        return true;
                    }
                });
                MenuItem it = menu.add(Menu.NONE, SEARCH_ITEM, 0, label);
                it.setActionView(sv);
                it.setShowAsAction(MenuItem.SHOW_AS_ACTION_IF_ROOM
                        | MenuItem.SHOW_AS_ACTION_COLLAPSE_ACTION_VIEW);
                it.setOnActionExpandListener(new MenuItem.OnActionExpandListener() {
                    @Override public boolean onMenuItemActionExpand(MenuItem mi) {
                        armSearchBack(true);
                        return true;
                    }
                    @Override public boolean onMenuItemActionCollapse(MenuItem mi) {
                        // The SearchView empties itself as it collapses, and that change goes
                        // out like any other: closing the field clears the search.
                        armSearchBack(false);
                        return true;
                    }
                });
                searchItem = it;
                searchView = sv;
                // A field arriving on the bar shows whatever Day already holds for it.
                searchText = "";
            }
            searchItem.setTitle(label);
            searchItem.setEnabled(enabled);
            searchView.setQueryHint(hint);
            if (glyph != null) {
                glyphs.put(searchItem, glyph);
                searchItem.setIcon(glyph);
            }
            showSearchText(text);
        }

        /** The field reported `q`: send it, unless Day holds that text already. */
        private void sendSearchText(String q) {
            if (q.equals(searchText)) return;
            searchText = q;
            DayBridge.nativeOnEvent(searchAction, DayBridge.K_TOOLBAR_CHANGED, 0.0, "text:" + q);
        }

        /** Show Day's text in the field without the field reporting it back. A non-empty query
         *  opens the field, so the query in force is always on screen (a page coming back with
         *  its search still applied, or the app setting one); an empty one closes a field the
         *  user is not typing in. Opening it this way does not raise the keyboard. */
        private void showSearchText(String text) {
            if (searchItem == null) return;
            String next = text == null ? "" : text;
            searchText = next;
            searchSyncing = true;
            try {
                if (!next.isEmpty() && !searchItem.isActionViewExpanded()) {
                    searchItem.expandActionView();
                    searchView.setQuery(next, false);
                    searchView.clearFocus();
                } else if (next.isEmpty() && searchItem.isActionViewExpanded()
                        && !searchView.hasFocus()) {
                    searchItem.collapseActionView();
                } else if (!next.contentEquals(searchView.getQuery())) {
                    searchView.setQuery(next, false);
                }
            } finally {
                searchSyncing = false;
            }
        }

        /** The spec no longer has a search record (its page left, or withdrew the field): take
         *  the action off the bar. Closing it here is not the user clearing the search, so it is
         *  not reported; the page's query stays the app's, and comes back with the page. */
        private void dropSearch(Menu menu) {
            if (searchItem == null) return;
            searchSyncing = true;
            try {
                searchItem.collapseActionView();
            } finally {
                searchSyncing = false;
            }
            armSearchBack(false);
            menu.removeItem(SEARCH_ITEM);
            glyphs.remove(searchItem);
            searchItem = null;
            searchView = null;
            searchText = "";
        }

        /** Hold the system back for the open field (true) or hand it back (false). Added at each
         *  opening, so it sits above every navigation callback registered before it. */
        private void armSearchBack(boolean on) {
            if (searchBack != null) {
                searchBack.remove();
                searchBack = null;
            }
            if (!on) return;
            Context c = toolbar.getContext();
            while (c instanceof android.content.ContextWrapper
                    && !(c instanceof androidx.activity.ComponentActivity)) {
                c = ((android.content.ContextWrapper) c).getBaseContext();
            }
            if (!(c instanceof androidx.activity.ComponentActivity)) return;
            searchBack = new androidx.activity.OnBackPressedCallback(true) {
                @Override public void handleOnBackPressed() {
                    if (searchItem != null) searchItem.collapseActionView();
                }
            };
            ((androidx.activity.ComponentActivity) c).getOnBackPressedDispatcher()
                    .addCallback(searchBack);
        }

        /** The app wrote the search field's text (ToolbarPatch::Text). */
        void updateText(String id, String text) {
            LinearLayout status = statuses.get(id);
            if (status != null) {
                // New words for the bottom bar's status, into the live view: a repaint of the
                // whole bar would rebuild its buttons for every step of a sync.
                fillStatus(status, text);
                return;
            }
            if (items.get(id) != null && items.get(id) == searchItem) showSearchText(text);
        }

        /** A targeted change to one live item: op 0 = enabled, 1 = toggle on, 2 = segment index. */
        void update(String id, int op, double num) {
            MenuItem it = items.get(id);
            if (it == null) return;
            if (op == 0) {
                it.setEnabled(num != 0.0);
            } else if (op == 3) {
                // Find (docs/search.md): open the field, keep its query, select it and raise
                // the keyboard.
                if (it != searchItem) return;
                searchSyncing = true;
                try {
                    if (!it.isActionViewExpanded()) {
                        it.expandActionView();
                        searchView.setQuery(searchText, false);
                    }
                } finally {
                    searchSyncing = false;
                }
                View field = searchView.findViewById(androidx.appcompat.R.id.search_src_text);
                if (field instanceof EditText) {
                    field.requestFocus();
                    ((EditText) field).selectAll();
                    android.view.inputmethod.InputMethodManager keyboard =
                            (android.view.inputmethod.InputMethodManager) field.getContext()
                                    .getSystemService(Context.INPUT_METHOD_SERVICE);
                    if (keyboard != null) keyboard.showSoftInput(field,
                            android.view.inputmethod.InputMethodManager.SHOW_IMPLICIT);
                }
            } else if (op == 1) {
                it.setChecked(num != 0.0);
                paintToggle(it);
            } else if (op == 2) {
                List<MenuItem> segments = segmentItems.get(id);
                if (segments != null) {
                    checkSegment(segments, (int) num);
                    // An unlabeled control is named by the segment in force, so a change the APP
                    // made has to rename it too — not only one the user tapped. Its glyph moves
                    // the same way.
                    nameSegmentHead(it, segments, segmentLabels.get(id));
                    List<android.graphics.drawable.Drawable> segGlyphs = segmentGlyphMap.get(id);
                    if (segGlyphs != null) {
                        lendSegmentGlyph(it, segGlyphs, (int) num);
                    }
                }
            }
        }

        /** Re-tint every glyph on this bar to `color`, the way {@link DayNavHost#syncBarActions}
         *  does for the app bar it shares with the page's own actions. */
        void tint(int color) {
            lastTint = color;
            for (java.util.Map.Entry<MenuItem, android.graphics.drawable.Drawable> e
                    : glyphs.entrySet()) {
                android.graphics.drawable.Drawable d = e.getValue().mutate();
                d.setTint(color);
                e.getKey().setIcon(d);
                // Tinting replaced the icon, so a toggle's on/off opacity has to be re-applied.
                if (e.getKey().isCheckable()) {
                    paintToggle(e.getKey());
                }
            }
        }

        private static long parseActionId(String s) {
            try {
                return Long.parseLong(s);
            } catch (NumberFormatException e) {
                return 0L;
            }
        }

        /** An item with a glyph shows as an icon; without one, as its text — and only while the
         *  bar has room for it, since words are wide: the rest fold into the bar's overflow menu
         *  rather than running off its trailing edge. */
        private void showAsAction(MenuItem it, android.graphics.drawable.Drawable glyph,
                String placement) {
            if ("secondary".equals(placement)) {
                // The app asked for this one to fold first (docs/toolbars.md). It reads as a
                // full menu row in the overflow, which is what a de-emphasized command wants.
                it.setShowAsAction(MenuItem.SHOW_AS_ACTION_NEVER);
                if (glyph != null) {
                    glyphs.put(it, glyph);
                    it.setIcon(glyph);
                }
                return;
            }
            if (glyph != null) {
                glyphs.put(it, glyph);
                it.setIcon(glyph);
                if ("primary".equals(placement)) {
                    // The one action this chrome is really offering: it keeps its slot however
                    // crowded the bar gets.
                    it.setShowAsAction(MenuItem.SHOW_AS_ACTION_ALWAYS);
                    return;
                }
                // IF_ROOM, not ALWAYS: the app bar carries the destination's title as well, and a
                // window toolbar is long enough (the Showcase declares eight items) that forcing
                // every one into the bar would leave no room to read where you are. What does not
                // fit folds into the overflow, in declaration order — which is why an app declares
                // its least-used items last.
                it.setShowAsAction(MenuItem.SHOW_AS_ACTION_IF_ROOM);
            } else if ("primary".equals(placement)) {
                // The one action this chrome offers, in words: a sheet's Done. It shows as its
                // text however crowded the bar is, as Material's own dialogs carry their
                // confirming action, rather than hiding behind the overflow's ⋮.
                it.setShowAsAction(MenuItem.SHOW_AS_ACTION_ALWAYS | MenuItem.SHOW_AS_ACTION_WITH_TEXT);
            } else {
                // No glyph, no place in the bar. A Material top app bar carries icon buttons and
                // sends the rest to its overflow; a titled text action sits there as wide as its
                // label, and two of them squeezed the Showcase's own title to "Day Showc…" on a
                // phone. In the overflow the same item reads as a full menu row. An app that
                // marks one Primary gets it in the bar regardless (above).
                it.setShowAsAction(MenuItem.SHOW_AS_ACTION_NEVER);
            }
        }

        /** A toggle's state, drawn as the glyph's opacity: full when on, dimmed when off. */
        static void paintToggle(MenuItem it) {
            android.graphics.drawable.Drawable d = it.getIcon();
            // 60%, not the 43% it was: at that the glyph read as a disabled action.
            if (d != null) d.setAlpha(it.isChecked() ? 255 : 153);
        }

        private static void checkSegment(List<MenuItem> segments, int idx) {
            for (int i = 0; i < segments.size(); i++) segments.get(i).setChecked(i == idx);
        }

        /** Put the segment in force's glyph on the control's own item, tinted like the rest of
         *  the bar, so the icon button says which choice is on. A segment without art leaves the
         *  head as it was. */
        private void lendSegmentGlyph(MenuItem head, List<android.graphics.drawable.Drawable> segGlyphs, int idx) {
            if (idx < 0 || idx >= segGlyphs.size()) return;
            android.graphics.drawable.Drawable g = segGlyphs.get(idx);
            if (g == null) return;
            android.graphics.drawable.Drawable prior = glyphs.get(head);
            glyphs.put(head, g);
            if (prior != null && lastTint != 0) {
                android.graphics.drawable.Drawable d = g.mutate();
                d.setTint(lastTint);
                head.setIcon(d);
            } else {
                head.setIcon(g);
            }
        }

        /** Title the row a segmented control folds into, when the control brought no label of its
         *  own: the segment in force names it, so the row says what the setting IS and reads as a
         *  value to change rather than a blank line. A labeled control keeps its label. */
        private static void nameSegmentHead(MenuItem head, List<MenuItem> segments, String label) {
            if (label != null && !label.isEmpty()) return;
            for (MenuItem s : segments) {
                if (s.isChecked()) {
                    head.setTitle(s.getTitle());
                    return;
                }
            }
        }

        /** The color a bar's glyphs take, derived from what is actually behind them: the bundled
         *  glyphs are authored dark, so a dark bar needs light ones. Relative luminance, Rec. 709. */
        static int glyphColorFor(int bg) {
            double lum = (0.2126 * android.graphics.Color.red(bg)
                    + 0.7152 * android.graphics.Color.green(bg)
                    + 0.0722 * android.graphics.Color.blue(bg)) / 255.0;
            return lum < 0.5 ? 0xFFFFFFFF : 0xFF1C1B1F;
        }

        // ── A window with no navigation host ────────────────────────────────────────────
        //
        // Keyed by the day root the bar belongs to, which is the handle `setWindowToolbar`
        // receives. Weak, because the activity owns both views and outlives nothing here.

        static final WeakHashMap<View, WindowBar> DOCKED = new WeakHashMap<>();

        /** Give this window a bar of its own across the top, or repaint the one it has. The day
         *  root gives up the strip: the activity's inset listener asks {@link #layoutDocked} for
         *  the height and starts the root below it, so the content the bar acts on is never
         *  underneath it. */
        static void dock(View root, String spec) {
            WindowBar bar = DOCKED.get(root);
            if (bar == null) {
                if (!(root.getParent() instanceof ViewGroup)) return;
                ViewGroup wrapper = (ViewGroup) root.getParent();
                Context ctx = root.getContext();
                MaterialToolbar tb = new MaterialToolbar(ctx);
                AppBarLayout appBar = new AppBarLayout(ctx);
                appBar.addView(tb, new AppBarLayout.LayoutParams(
                        ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
                wrapper.addView(appBar, new FrameLayout.LayoutParams(
                        ViewGroup.LayoutParams.MATCH_PARENT, barHeightPx(ctx)));
                bar = new WindowBar(tb);
                bar.docked = appBar;
                DOCKED.put(root, bar);
            }
            bar.setSpec(spec);
            bar.paint();
            bar.tint(glyphColorFor(themeColor(root.getContext(),
                    com.google.android.material.R.attr.colorSurface, 0xFFFFFFFF)));
            androidx.core.view.ViewCompat.requestApplyInsets((View) root.getParent());
        }

        /** Take this window's own bar away and give the strip back to the day root — when the app
         *  clears its toolbar, and when a navigation host appears to carry the items instead. */
        static void undock(View root) {
            WindowBar bar = DOCKED.remove(root);
            if (bar == null || bar.docked == null) return;
            ViewGroup parent = (ViewGroup) bar.docked.getParent();
            if (parent != null) {
                parent.removeView(bar.docked);
                androidx.core.view.ViewCompat.requestApplyInsets(parent);
            }
            bar.docked = null;
        }

        /** A targeted update for a window that has no navigation host. */
        static void updateDocked(View root, String id, int op, double num) {
            WindowBar bar = DOCKED.get(root);
            if (bar != null) bar.update(id, op, num);
        }

        /** A search field's text, for a window that has no navigation host. */
        static void updateDockedText(View root, String id, String text) {
            WindowBar bar = DOCKED.get(root);
            if (bar != null) bar.updateText(id, text);
        }

        /** Place the docked bar inside the current safe area and answer the height the day root
         *  owes it — 0 when this window has no bar of its own. Called from the activities' inset
         *  listeners, which own the root's margins, so the bar and the root are placed together. */
        static int layoutDocked(View root, int left, int top, int right) {
            WindowBar bar = DOCKED.get(root);
            if (bar == null || bar.docked == null) return 0;
            int h = barHeightPx(root.getContext());
            FrameLayout.LayoutParams lp =
                    (FrameLayout.LayoutParams) bar.docked.getLayoutParams();
            if (lp.leftMargin != left || lp.topMargin != top || lp.rightMargin != right
                    || lp.height != h) {
                lp.leftMargin = left;
                lp.topMargin = top;
                lp.rightMargin = right;
                lp.height = h;
                bar.docked.setLayoutParams(lp);
            }
            return h;
        }

        /** A Material top app bar's own height, from the theme (`actionBarSize`). */
        private static int barHeightPx(Context ctx) {
            TypedValue tv = new TypedValue();
            if (ctx.getTheme().resolveAttribute(
                    androidx.appcompat.R.attr.actionBarSize, tv, true)) {
                return TypedValue.complexToDimensionPixelSize(
                        tv.data, ctx.getResources().getDisplayMetrics());
            }
            return Math.round(56f * ctx.getResources().getDisplayMetrics().density);
        }

        private static int themeColor(Context ctx, int attr, int fallback) {
            TypedValue tv = new TypedValue();
            if (ctx.getTheme().resolveAttribute(attr, tv, true)) {
                if (tv.type >= TypedValue.TYPE_FIRST_COLOR_INT
                        && tv.type <= TypedValue.TYPE_LAST_COLOR_INT) {
                    return tv.data;
                }
                if (tv.resourceId != 0) {
                    return ctx.getColor(tv.resourceId);
                }
            }
            return fallback;
        }
    }

    /** Re-tint every glyph on the app bar — the window toolbar's and the page's own — to the bar's
     *  Current color, and hide the list-only actions off the list.
     *  Driven from {@link #syncChrome}, which already runs on every push, pop and re-present —
     *  the three moments that change what is behind these glyphs or which page they are on. */
    private void syncBarActions() {
        int color = barGlyphColor();
        toolbar.setNavigationIconTint(color);
        toolbar.setTitleTextColor(color);
        toolbar.setSubtitleTextColor(color);
        windowBar.tint(color);
    }

    /** The color the bar's own glyphs take, derived from what is actually behind them.
     *
     *  Not a constant, and not "white when edge-to-edge": the app bar is `colorPrimary` under
     *  edge-to-edge, a dark scrim over an immersive page, and the theme's surface otherwise — and
     *  that surface follows the system light/dark setting. The bundled glyphs are authored dark,
     *  so leaving them untinted (which is what everything except the edge-to-edge case used to do)
     *  puts a black icon on a near-black bar in dark mode. */
    private int barGlyphColor() {
        return WindowBar.glyphColorFor(barBackgroundColor());
    }

    /** What the app bar is actually painted with right now — the same three cases
     *  {@link #syncChrome} paints, read back rather than re-derived. */
    private int barBackgroundColor() {
        if (DayActivity.edgeToEdge) {
            boolean topImmersive = topImmersive();
            // The immersive chrome is a black scrim gradient; the ordinary bar is the M3
            // surface tone, which is what lets it lift rather than stand apart.
            return topImmersive
                    ? 0xFF000000
                    : themeColor(com.google.android.material.R.attr.colorSurface, 0xFFFFFFFF);
        }
        android.graphics.drawable.Drawable d = appBar.getBackground();
        if (d instanceof android.graphics.drawable.ColorDrawable) {
            return ((android.graphics.drawable.ColorDrawable) d).getColor();
        }
        return themeColor(com.google.android.material.R.attr.colorSurface, 0xFFFFFFFF);
    }

    private int themeColor(int attr, int fallback) {
        android.util.TypedValue tv = new android.util.TypedValue();
        if (getContext().getTheme().resolveAttribute(attr, tv, true)) {
            if (tv.type >= android.util.TypedValue.TYPE_FIRST_COLOR_INT
                    && tv.type <= android.util.TypedValue.TYPE_LAST_COLOR_INT) {
                return tv.data;
            }
            if (tv.resourceId != 0) {
                return getContext().getColor(tv.resourceId);
            }
        }
        return fallback;
    }

    /** The docked rows' narrowest and widest, dp: Material's compact drawer and its
     *  navigation-drawer container width. */
    private static final float DOCK_MIN_DP = 280f;
    private static final float DOCK_MAX_DP = 360f;
    /** The search field's width beside tiled chrome, dp. */
    private static final float NAV_SIDEBAR_DP = 280f;

    /** Whether the app bar shows its scrolled tone (liftFor). */
    private boolean barLifted;

    /**
     * A page's own scroll view moved (DayBridge.makeScroll): tone the app bar over it.
     * `AppBarLayout` lifts for a scrolling child of its coordinator, and a Day page scrolls
     * inside a view of its own further down, so the bar never left its resting color.
     */
    static void pageScrolled(View scroller, int y) {
        for (android.view.ViewParent p = scroller.getParent(); p != null; p = p.getParent()) {
            if (p instanceof DayNavHost) {
                ((DayNavHost) p).liftFor(scroller, y);
                return;
            }
        }
    }

    /** Material's top app bar: surface at rest, surfaceContainer once content has scrolled
     *  under it. Only the scroller that reaches the bar decides; one further down the page
     *  (a list inside a card) leaves the bar alone. */
    private void liftFor(View scroller, int y) {
        if (appBar == null || appBar.getHeight() == 0 || (DayActivity.edgeToEdge && topImmersive())) return;
        int[] at = new int[2], bar = new int[2];
        scroller.getLocationInWindow(at);
        appBar.getLocationInWindow(bar);
        float slop = 8 * getResources().getDisplayMetrics().density;
        if (at[1] > bar[1] + appBar.getHeight() + slop) return;
        setBarLifted(y > 0);
    }

    private void setBarLifted(boolean lifted) {
        if (barLifted == lifted || appBar == null) return;
        barLifted = lifted;
        int from = themeColor(com.google.android.material.R.attr.colorSurface, 0xFFFFFFFF);
        int to = themeColor(com.google.android.material.R.attr.colorSurfaceContainer, 0xFFF3EDF7);
        android.animation.ValueAnimator tone = android.animation.ValueAnimator.ofObject(
                new android.animation.ArgbEvaluator(), lifted ? from : to, lifted ? to : from);
        tone.setDuration(150);
        tone.addUpdateListener(a -> appBar.setBackgroundColor((Integer) a.getAnimatedValue()));
        tone.start();
    }

    /** After the page on screen changed: the bar's tone follows the scroll position of the
     *  page now under it. */
    private void refreshLift() {
        post(() -> {
            if (pages == null) return;
            View scroller = firstScroller(pages, 6);
            setBarLifted(scroller != null && scroller.isShown() && scroller.getScrollY() > 0);
        });
    }

    private static View firstScroller(View v, int depth) {
        if (v instanceof android.widget.ScrollView && v.isShown()) return v;
        if (depth == 0 || !(v instanceof ViewGroup)) return null;
        ViewGroup g = (ViewGroup) v;
        for (int i = g.getChildCount() - 1; i >= 0; i--) {
            View found = firstScroller(g.getChildAt(i), depth - 1);
            if (found != null) return found;
        }
        return null;
    }

    // Both the root search bar and the large title use Material nested scrolling.
    // The content slot must keep its actual visible height for Day's pinned footers.
    private void installScrollingChrome() {
        if (scrollingChrome != null) return;
        Context ctx = getContext();
        scrollingContent = ownerSlot;
        chrome.removeView(appBar);
        chrome.removeView(scrollingContent);
        scrollingChrome = new androidx.coordinatorlayout.widget.CoordinatorLayout(ctx);
        androidx.coordinatorlayout.widget.CoordinatorLayout.LayoutParams contentParams =
                new androidx.coordinatorlayout.widget.CoordinatorLayout.LayoutParams(
                        ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT);
        contentParams.setBehavior(new AppBarLayout.ScrollingViewBehavior());
        scrollingChrome.addView(scrollingContent, contentParams);
        androidx.coordinatorlayout.widget.CoordinatorLayout.LayoutParams barParams =
                new androidx.coordinatorlayout.widget.CoordinatorLayout.LayoutParams(
                        ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        barParams.setBehavior(new AppBarLayout.Behavior() {
            @Override public boolean onStartNestedScroll(
                    androidx.coordinatorlayout.widget.CoordinatorLayout parent, AppBarLayout child,
                    View directTargetChild, View target, int axes, int type) {
                View feedPage = collapsingTitle != null ? pages : rootList();
                View current = target;
                while (current != feedPage && current.getParent() instanceof View) {
                    current = (View) current.getParent();
                }
                return current == feedPage && (collapsingTitle != null
                        || (searchView != null && depth() == 0 && searchField.getVisibility() == View.VISIBLE))
                        && !searchEditing()
                        && super.onStartNestedScroll(parent, child, directTargetChild, target, axes, type);
            }
        });
        scrollingChrome.addView(appBar, barParams);
        chrome.addView(scrollingChrome, new LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f));
        appBar.addOnOffsetChangedListener((b, offset) -> {
            chromeOffset = offset;
            sizeScrollingContent();
        });
        scrollingChrome.addOnLayoutChangeListener((v, l, t, r, b, ol, ot, or, ob) -> sizeScrollingContent());
    }

    void setLargeTitle(boolean large) {
        changePage(() -> {
            largeTitle = large;
            syncChrome();
        });
    }

    private void syncTitle(String title) {
        // A drawer's first destination is the root visible above its content.
        // An immersive overlay owns the entire screen and cannot lend out its toolbar.
        // A native pop updates the title stack before Rust removes the outgoing
        // fragment. Use the visible depth, never the last allocated fragment.
        int index = titles.size();
        View page = index < frags.size() ? frags.get(index).content : null;
        boolean large = index <= (stacked() ? 0 : 1)
                ? largeTitle : page instanceof DayFixed && ((DayFixed) page).largePageTitle;
        boolean contentOnly = page instanceof DayFixed && ((DayFixed) page).contentOnly;
        appBar.setVisibility(contentOnly ? View.GONE : View.VISIBLE);
        boolean expand = large && !contentOnly && !DayActivity.edgeToEdge && !title.isEmpty();
        if (expand && collapsingTitle == null) {
            installScrollingChrome();
            ((ViewGroup) toolbar.getParent()).removeView(toolbar);
            collapsingTitle = new CollapsingToolbarLayout(getContext());
            collapsingTitle.setExpandedTitleTextAppearance(
                    com.google.android.material.R.style.TextAppearance_Material3_HeadlineMedium);
            collapsingTitle.setCollapsedTitleTextAppearance(
                    com.google.android.material.R.style.TextAppearance_Material3_TitleLarge);
            int inset = getResources().getDimensionPixelSize(
                    com.google.android.material.R.dimen.m3_appbar_expanded_title_margin_horizontal);
            int bottom = getResources().getDimensionPixelSize(
                    com.google.android.material.R.dimen.m3_appbar_expanded_title_margin_bottom);
            collapsingTitle.setExpandedTitleMargin(inset, 0, inset, bottom);
            // The title helper inserts a match-parent dummy view into the toolbar.
            // WRAP_CONTENT would then measure to the full expanded height, leaving
            // zero scroll range and a permanently transparent title in fade mode.
            int compact = getResources().getDimensionPixelSize(
                    com.google.android.material.R.dimen.m3_appbar_size_compact);
            CollapsingToolbarLayout.LayoutParams bar = new CollapsingToolbarLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, compact);
            bar.setCollapseMode(CollapsingToolbarLayout.LayoutParams.COLLAPSE_MODE_PIN);
            toolbar.setTitle(null);
            toolbar.setBackgroundColor(android.graphics.Color.TRANSPARENT);
            collapsingTitle.addView(toolbar, bar);
            AppBarLayout.LayoutParams lp = new AppBarLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, getResources().getDimensionPixelSize(
                            com.google.android.material.R.dimen.m3_appbar_size_large));
            lp.setScrollFlags(AppBarLayout.LayoutParams.SCROLL_FLAG_SCROLL
                    | AppBarLayout.LayoutParams.SCROLL_FLAG_EXIT_UNTIL_COLLAPSED
                    | AppBarLayout.LayoutParams.SCROLL_FLAG_SNAP);
            appBar.addView(collapsingTitle, 0, lp);
            appBar.setExpanded(true, false);
        } else if (!expand && collapsingTitle != null) {
            // Remove Material's title placeholder before reusing the toolbar for a detail.
            collapsingTitle.setTitleEnabled(false);
            collapsingTitle.removeView(toolbar);
            appBar.removeView(collapsingTitle);
            collapsingTitle = null;
            AppBarLayout.LayoutParams lp = new AppBarLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            lp.setScrollFlags(0);
            appBar.addView(toolbar, 0, lp);
            appBar.setExpanded(true, false);
        }
        if (collapsingTitle != null) collapsingTitle.setTitle(title);
        else toolbar.setTitle(title);
    }

    private void syncChrome() {
        syncTitle(titles.isEmpty() ? rootTitle : titles.get(titles.size() - 1));
        syncSearchVisibility(depth());
        refreshLift();
        if (drawer == null) {
            showUpArrow(!titles.isEmpty());
        } else if (titles.size() > 1) {
            // A page pushed inside a destination goes back up to it.
            showUpArrow(true);
        } else {
            // A destination's root wears the menu button (docs/navigation.md "The navigation
            // menu"): it opens the drawer, or hides and shows the docked rows where the app
            // left that button on.
            showMenuButton(!docked || dockButton);
        }
        if (drawer != null) {
            // The drawer opens from a destination's root only: its edge swipe on a pushed page
            // would compete with the page's own back gesture, and docked rows have no sheet.
            int lock = docked || titles.size() > 1
                    ? androidx.drawerlayout.widget.DrawerLayout.LOCK_MODE_LOCKED_CLOSED
                    : androidx.drawerlayout.widget.DrawerLayout.LOCK_MODE_UNLOCKED;
            if (drawer.getDrawerLockMode(sheet) != lock) drawer.setDrawerLockMode(lock, sheet);
        }
        // Edge-to-edge mode: per-page chrome (docs/navigation.md). An immersive page keeps the
        // floating scrim bar over full-bleed content; unmarked pages get a solid surface bar,
        // which also backs the status-bar area (the app bar carries the status inset as padding).
        if (DayActivity.edgeToEdge) {
            boolean topImmersive =
                    topImmersive();
            if (topImmersive) {
                appBar.setLiftOnScroll(false);
                appBar.setLifted(false);
                appBar.setBackground(new android.graphics.drawable.GradientDrawable(
                        android.graphics.drawable.GradientDrawable.Orientation.TOP_BOTTOM,
                        new int[] { 0x66000000, 0x00000000 }));
            } else {
                // Surface, not `colorPrimary`: an M3 top app bar shares the content's tone and
                // earns its separation by lifting (see the constructor). A primary-colored band
                // is the Material 2 look, and on a tiled tablet it reads as a stripe.
                appBar.setBackgroundColor(themeColor(
                        com.google.android.material.R.attr.colorSurface, 0xFFFFFFFF));
                appBar.setLiftOnScroll(true);
            }
        }
        // After the background above: the glyph color is derived from it, and the list-only items
        // depend on the depth this method just re-read.
        syncBarActions();
        syncSectionBack();
    }

    /** Register the Rust-owned page view. The root page becomes a fragment immediately; a
     *  pushed page parks in the container as a raw hidden child until push() presents it —
     *  the patch order is add-then-push, and keeping the view attached in between lets a nav
     *  host nested inside the page register its own container with the FragmentManager. */
    void add(View page) {
        pageHosts.put(page, this);
        changePage(() -> addPage(page));
    }

    private void addPage(View page) {
        page.setLayoutParams(new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
        // The page moves as ONE view under the push/pop transition. Without this the
        // transition framework animates the page's leaf views one by one, and Day lays those
        // out (and a native row re-binds them) in the frames right after the push, which
        // clobbers the per-view animators: a page of native settings rows appeared with no
        // motion at all while a page of plain labels happened to fade.
        if (page instanceof ViewGroup) ((ViewGroup) page).setTransitionGroup(true);
        PageFragment f = new PageFragment(page);
        frags.add(f);
        if (frags.size() == 1) {
            if (drawer != null) {
                // A menu host's first page is the Pane::Sidebar page, the rows. A plain child
                // of the list pane, never a fragment: the pane moves between the drawer and the
                // dock, and no transaction ever replaces what is in it.
                clearMenuInset(page);
                listPane.addView(page);
                return;
            }
            rootImmersive = page instanceof DayFixed && ((DayFixed) page).immersivePage;
            syncChrome();
            // A plain stack host's root page, which lives in the pages container.
            fm.beginTransaction().setReorderingAllowed(true)
                    .add(containerId, f).commitNowAllowingStateLoss();
        } else {
            page.setVisibility(View.GONE);
            pages.addView(page);
        }
    }

    /** Present the most recently added page (Pushed patch): a replace() back-stack transaction
     *  with the Material shared-axis X motion. The reversal of this transaction IS the pop —
     *  played by popBackStack and seeked live by the system under a predictive back gesture.
     *  (replace, not show/hide: fragment predictive back seeks lifecycle operations; the
     *  covered page detaches and its fragment re-serves the retained view on return.) */
    void push(String title, boolean immersive) {
        // Separate host queues can drain in a different order than a single model turn.
        // Keep the requested global order for native Back selection.
        long order = ++nextPush;
        movePage(() -> pushPage(title, immersive, order));
    }

    private void pushPage(String title, boolean immersive, long order) {
        int n = frags.size();
        if (n < 2) return;
        dismissSearchView();
        PageFragment top = frags.get(n - 1);
        PageFragment prev = frags.get(n - 2);
        View v = top.content;
        if (v.getParent() == pages) pages.removeView(v); // the fragment owns it from here
        v.setVisibility(View.VISIBLE);
        boolean skip = DayBridge.skipTransitions();
        // A push another move follows lands at once (movePage). Its pop, which comes later
        // and by itself, still plays.
        boolean forward = !skip && queuedMoves == 0;
        // A menu host's first level is its selected destination, not a push: a peer of the one
        // it replaces. Material moves between peers with a fade through, and the first
        // destination of all simply appears with the window.
        boolean destination = drawer != null && titles.isEmpty();
        if (destination) {
            boolean fade = forward && sectionShown;
            sectionShown = true;
            top.setEnterTransition(fade
                    ? new com.google.android.material.transition.MaterialFadeThrough() : null);
            top.setReturnTransition(null);
            prev.setExitTransition(null);
            rootImmersive = immersive;
        } else {
            top.setEnterTransition(forward ? new MaterialSharedAxis(MaterialSharedAxis.X, true) : null);
            top.setReturnTransition(skip ? null : new MaterialSharedAxis(MaterialSharedAxis.X, false));
            prev.setExitTransition(forward ? new MaterialSharedAxis(MaterialSharedAxis.X, true) : null);
            prev.setReenterTransition(skip ? null : new MaterialSharedAxis(MaterialSharedAxis.X, false));
        }
        titles.add(title);
        immersives.add(immersive);
        androidx.fragment.app.FragmentTransaction transaction = fm.beginTransaction()
                .setReorderingAllowed(true).replace(containerId, top);
        // The selected destination stays out of FragmentManager history. Only the pages
        // pushed inside it (an article, an editor) are entries a back pops.
        if (!destination) {
            owner.pushOrder.add(order);
            updateBackAfterLayout();
            transaction.addToBackStack(prefix + titles.size());
        }
        transaction.commitAllowingStateLoss();
        // Execute now (commitNow can't take a back stack): the entry must be registered
        // before the next resync(), or the count mismatch reads as a phantom pop.
        fm.executePendingTransactions();
        syncChrome();
    }

    /** Rust-initiated pop (Popped patch). A pop the native container already performed
     *  (gesture / back button / toolbar up) was reported with already_popped and is absorbed
     *  here; anything else pops the back stack, which plays the push's reversal. Immediate so
     *  the fragment state is settled when Rust's removePage follows in the same patch batch
     *  (the exit transition still plays out visually). */
    void pop() {
        movePage(this::popPage);
    }

    private void popPage() {
        if (!nativePoppedPages.isEmpty()) {
            nativePoppedPages.remove(0);
            return;
        }
        if (drawer != null && titles.size() == 1 && myEntries() == 0) {
            // The selected destination is leaving for another one, which the next push shows.
            titles.clear();
            immersives.clear();
            syncChrome();
            return;
        }
        if (myEntries() == 0) return;
        if (queuedMoves > 0) {
            // Another move follows in this drain, so this pop lands at once (movePage). The
            // page beneath gets its reenter transition back from the next push over it.
            Fragment top = fm.findFragmentById(containerId);
            if (top != null) top.setReturnTransition(null);
            int index = frags.indexOf(top);
            if (index > 0) frags.get(index - 1).setReenterTransition(null);
        }
        pendingPops++;
        fm.popBackStackImmediate();
    }

    /** Rust removed the page subtree. A popped page's fragment is already gone (the pop
     *  destroyed it); this covers the bookkeeping plus teardown of a still-presented page or
     *  a parked never-pushed one. */
    void removePage(View page) {
        // The same view can already belong to another host by the time this queue drains.
        pageHosts.remove(page, this);
        changePage(() -> releasePage(page));
    }

    private void releasePage(View page) {
        for (int i = frags.size() - 1; i >= 0; i--) {
            PageFragment f = frags.get(i);
            if (f.content == page) {
                // Some Rust owners omit Popped after a native pop; others acknowledge
                // before removing the page. Either path must consume only THIS page.
                nativePoppedPages.remove(f);
                frags.remove(i);
                if (f.isAdded()) {
                    fm.beginTransaction().setReorderingAllowed(true)
                            .remove(f).commitNowAllowingStateLoss();
                } else if (page.getParent() == pages) {
                    pages.removeView(page);
                } else if (listPane != null && page.getParent() == listPane) {
                    listPane.removeView(page);
                }
                break;
            }
        }
    }

    /** A menu host's navigation icon at a destination's root: the menu button, which wears
     *  Material's "menu open" glyph while it would hide docked rows. */
    private void showMenuButton(boolean show) {
        if (!show) {
            showUpArrow(false);
            return;
        }
        String glyph = docked && !dockHidden ? "day_nav_menu_open" : "day_nav_menu";
        android.graphics.drawable.Drawable icon = DayBridge.drawableByName(getContext(), glyph);
        if (icon != null) {
            icon = icon.mutate();
            icon.setTint(barGlyphColor());
        }
        toolbar.setNavigationIcon(icon);
        toolbar.setNavigationContentDescription(menuLabel);
    }

    /** `makeNavMenu` pads its rows to clear an app bar floating over them (edge to edge). A
     *  menu host's bar sits over the page column alone, so its rows start at the top. */
    private static void clearMenuInset(View v) {
        if (v instanceof com.google.android.material.navigation.NavigationView) {
            v.setPadding(0, 0, 0, 0);
        } else if (v instanceof ViewGroup) {
            ViewGroup g = (ViewGroup) v;
            for (int i = 0; i < g.getChildCount(); i++) clearMenuInset(g.getChildAt(i));
        }
    }

    private void showUpArrow(boolean show) {
        if (show) {
            // The M3 (AppCompat-based) theme sets the appcompat attr; fall back to the framework's.
            TypedValue tv = new TypedValue();
            if (!getContext().getTheme().resolveAttribute(
                    androidx.appcompat.R.attr.homeAsUpIndicator, tv, true)) {
                getContext().getTheme().resolveAttribute(
                        android.R.attr.homeAsUpIndicator, tv, true);
            }
            toolbar.setNavigationIcon(tv.resourceId);
            toolbar.setNavigationContentDescription(androidx.appcompat.R.string.abc_action_bar_up_description);
        } else {
            toolbar.setNavigationIcon(null);
            toolbar.setNavigationContentDescription(null);
        }
    }

    /** The fragment manager for this host lives exactly as long as the Day handle.
     *  Recreated fragments have no Day content until the new Day tree mounts. */
    public static final class StackFragment extends Fragment {
        final ArrayList<Long> pushOrder = new ArrayList<>();
        DayNavHost host;
        View content;
        @Override public View onCreateView(LayoutInflater inflater, ViewGroup container,
                Bundle savedInstanceState) {
            // A restored legacy tree has no retained Day widgets; its empty surface
            // still permits child state restoration until beginMount removes this owner.
            return content != null ? content : new FrameLayout(inflater.getContext());
        }
        @Override public void onViewCreated(View view, Bundle state) {
            super.onViewCreated(view, state);
            if (host != null) host.ownerMounted();
        }
        @Override public void onStart() {
            super.onStart();
            if (host != null) host.resumePages();
        }
        @Override public void onResume() {
            super.onResume();
            if (host != null) host.resumePages();
        }
    }

    /** A fragment that retains and re-serves its Rust-owned page view (the
     *  react-native-screens pattern) — the FragmentManager owns when it shows, Day owns what
     *  it shows. Public with a no-arg constructor per the Fragment contract: the framework
     *  re-instantiates these on an activity recreation (the theme switch, docs/settings.md
     *  "Appearance on Android") with no content, and `DayBridge.beginMount` removes those restored shells before the
     *  new tree registers its own. */
    public static class PageFragment extends Fragment {
        View content;

        public PageFragment() {}

        PageFragment(View content) {
            this.content = content;
        }

        @Override public void onPause() {
            // replace/pop removes the outgoing fragment. An activity pause alone must
            // preserve editing (e.g. the user briefly switches apps or opens a permission UI).
            if (isRemoving()) DayKeyboard.endEditing(content);
            super.onPause();
        }

        @Override public View onCreateView(LayoutInflater inflater, ViewGroup container,
                Bundle savedInstanceState) {
            if (content == null) return new View(inflater.getContext());
            ViewGroup p = (ViewGroup) content.getParent();
            if (p != null) p.removeView(content);
            // The shared-axis transitions animate transforms on this RETAINED view; an
            // interrupted transition (pop mid-push, seek cut short) leaves its last values
            // behind, and the next transition builds on them — a compounding leftward drift.
            // Every appearance starts from identity.
            content.setTranslationX(0f);
            content.setTranslationY(0f);
            content.setScaleX(1f);
            content.setScaleY(1f);
            content.setAlpha(1f);
            return content;
        }
    }
}
