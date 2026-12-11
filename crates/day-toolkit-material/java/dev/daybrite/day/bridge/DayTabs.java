// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

package dev.daybrite.day.bridge;

import android.content.Context;
import android.graphics.drawable.Drawable;
import android.graphics.drawable.ShapeDrawable;
import android.graphics.drawable.shapes.OvalShape;
import android.view.Menu;
import android.view.MenuItem;
import android.view.View;
import android.view.ViewGroup;
import android.widget.FrameLayout;
import android.widget.LinearLayout;
import java.util.ArrayList;

import com.google.android.material.bottomnavigation.BottomNavigationView;
import com.google.android.material.navigation.NavigationBarView;
import com.google.android.material.navigationrail.NavigationRailView;

/**
 * The navigation suite (docs/navigation.md): resident pages in a {@link FrameLayout}, with the
 * destination chrome drawn in whichever form Material asks for at the current width: a
 * {@link BottomNavigationView} when compact, a {@link NavigationRailView} at medium, and the
 * rail with its menu button, which expands it in place, when expanded. Tabs inside another
 * container's page are Material's tab row above their content at every width. It is the
 * View-system equivalent of Compose's {@code NavigationSuiteScaffold}, and the counterpart of
 * what UIKit's {@code UITabBarController.Mode.tabSidebar} does on iOS.
 *
 * <p>Two things follow from being one container rather than three. The host reports {@code Tabs}
 * once and keeps it at every width (the chrome changes, the presentation does not), which is why
 * day-core keeps the pages resident and drives them with {@code NavPatch::Select} instead of
 * push/pop. And the chrome is the row list: the bar's items come from the host's nav menu through
 * {@link #setRows}, and a tap reports against that menu's node, so a tab tap and a sidebar row
 * click are one event to everything above this backend.
 */
public class DayTabs extends LinearLayout {
    /** Chrome forms, in window-size-class order (M3: compact &lt; 600dp &lt;= medium &lt; 840dp). */
    private static final int FORM_BAR = 0, FORM_RAIL = 1, FORM_RAIL_MENU = 2;
    /** Tabs that belong to one page, not to the app: Material's tab row above their content. */
    private static final int FORM_TABS = 3;
    /** M3 window size class breakpoints, in dp. */
    private static final int MEDIUM_MIN_DP = 600, EXPANDED_MIN_DP = 840;
    /** A tab row this short gives each tab an equal share; a longer one scrolls. */
    private static final int FIXED_TABS_MAX = 4;

    final long hostNode;
    /** Who a tap reports against: the nav menu's node once {@link #setRows} has run. */
    private long menuNode;
    private final FrameLayout pages;
    private final ArrayList<View> pageViews = new ArrayList<>();
    private final ArrayList<String> titles = new ArrayList<>();
    private final ArrayList<String> iconNames = new ArrayList<>();
    /** Each row's badge text ("" for none), index aligned with {@link #titles}. */
    private final ArrayList<String> badges = new ArrayList<>();
    // Material assigns each menu item's ID to its native row view. Row indices collide with
    // generateViewId() IDs used by FragmentManager containers (especially the leading drawer,
    // which findViewById visits first). Allocate from the same namespace as those containers.
    private final ArrayList<Integer> itemIds = new ArrayList<>();
    private int selected;
    /** True while select() applies a programmatic selection (suppresses the item listener). */
    private boolean syncing;
    private int form = -1;
    private View chrome;
    private boolean documentMode;
    private boolean documentChrome = true;
    void documentChrome(boolean visible) {
        documentChrome = visible;
        if (documentMode && getChildCount() > 1)
            getChildAt(0).setVisibility(visible ? VISIBLE : GONE);
    }
    private String newLabel, closeLabel;
    private boolean canAdd;
    private final ArrayList<String> documentKeys = new ArrayList<>();
    private static final class TabDrag {
        final DayTabs owner;
        final String key;
        TabDrag(DayTabs owner, String key) {
            this.owner = owner;
            this.key = key;
        }
    }

    /** The expanding rail's menu button, named for assistive technology. */
    private final String menuLabel;
    /** Whether these tabs sit inside another navigation container's page (see onMeasure). */
    private boolean nested;
    private boolean placed;

    public DayTabs(Context ctx, long hostNode, int initial, String menuLabel) {
        super(ctx);
        this.hostNode = hostNode;
        this.menuLabel = menuLabel;
        this.menuNode = hostNode;
        this.selected = Math.max(0, initial);
        pages = new FrameLayout(ctx);
        // A form is applied on the first measure, when there is a width to judge. Starting at the
        // compact one means the first frame is never chrome-less on a phone, which is most of them.
        applyForm(FORM_BAR);
    }

    void documents(String newLabel, String closeLabel, boolean canAdd) {
        this.newLabel = newLabel;
        this.closeLabel = closeLabel;
        this.canAdd = canAdd;
        documentMode = true;
        form = -1;
        applyForm(FORM_BAR);
    }
    void documentKeys(String keys) {
        documentKeys.clear();
        for (String key : split(keys)) documentKeys.add(key);
        if (documentMode)
            fillChrome();
    }
    private void documentEvent(String tag, String key, int index) {
        DayBridge.nativeOnEvent(hostNode, DayBridge.K_CUSTOM, index, tag + ":" + key);
    }
    void reorder(String order) {
        ArrayList<View> old = new ArrayList<>(pageViews);
        pageViews.clear();
        if (!order.isEmpty())
            for (String index : order.split(",")) pageViews.add(old.get(Integer.parseInt(index)));
    }

    /**
     * The destination rows: titles and bundled icon names, unit-separator joined and index
     * aligned, plus the node a tap reports against. This is the host's nav menu handing its rows
     * to the chrome that will draw them.
     */
    void setRows(String joinedTitles, String joinedIcons, String joinedBadges, long menuNode) {
        titles.clear();
        iconNames.clear();
        for (String t : split(joinedTitles)) {
            titles.add(t);
        }
        for (String i : split(joinedIcons)) {
            iconNames.add(i);
        }
        while (itemIds.size() < titles.size()) itemIds.add(View.generateViewId());
        while (itemIds.size() > titles.size()) itemIds.remove(itemIds.size() - 1);
        if (menuNode != 0) {
            this.menuNode = menuNode;
        }
        // Null keeps the counts already held: a rebuilt row set is followed by its badges.
        if (joinedBadges != null) {
            badges.clear();
            for (String b : split(joinedBadges)) badges.add(b);
        }
        fillChrome();
    }

    /**
     * New titles for the listed rows of the same row set (NavMenuPatch::Items `rows_changed`):
     * set on the items the chrome already shows. Rebuilding the bar instead re-lays its items
     * and replays the selection indicator's animation, which a ticking badge must not do.
     */
    void updateRows(int[] rows, String joinedTitles) {
        String[] next = joinedTitles.isEmpty() ? new String[0] : joinedTitles.split("\u001f", -1);
        Menu menu = chrome instanceof NavigationBarView ? ((NavigationBarView) chrome).getMenu()
                : null;
        for (int i : rows) {
            if (i < 0 || i >= titles.size() || i >= next.length) continue;
            titles.set(i, next[i]);
            MenuItem item = menu == null ? null : menu.findItem(itemIds.get(i));
            if (item != null) item.setTitle(next[i]);
        }
        // The document tab strip is not menu-backed: its tabs carry their titles as views.
        if (menu == null) fillChrome();
    }

    /** Whether `v` is the chrome this suite draws its rows in. */
    boolean isChrome(View v) {
        return v == chrome;
    }

    /** The rows' badge texts (an unread count), unit-separator joined like the titles. */
    void setBadges(String joinedTexts) {
        badges.clear();
        for (String t : split(joinedTexts)) {
            badges.add(t);
        }
        applyBadges();
    }

    /**
     * Put the badges on whichever chrome is showing: a Material badge on a bar or rail item or
     * on a tab. A count that reads as a number uses the badge's number form, which Material
     * abbreviates past its maximum.
     */
    private void applyBadges() {
        if (chrome instanceof NavigationBarView) {
            NavigationBarView bar = (NavigationBarView) chrome;
            for (int i = 0; i < itemIds.size(); i++) {
                int id = itemIds.get(i);
                if (bar.getMenu().findItem(id) == null) continue;
                String text = i < badges.size() ? badges.get(i) : "";
                if (text.isEmpty()) {
                    bar.removeBadge(id);
                    continue;
                }
                com.google.android.material.badge.BadgeDrawable badge = bar.getOrCreateBadge(id);
                try {
                    badge.setNumber(Integer.parseInt(text.trim()));
                } catch (NumberFormatException e) {
                    badge.setText(text);
                }
                badge.setContentDescriptionForText(text);
            }
        } else if (chrome instanceof com.google.android.material.tabs.TabLayout && !documentMode) {
            com.google.android.material.tabs.TabLayout bar =
                    (com.google.android.material.tabs.TabLayout) chrome;
            for (int i = 0; i < bar.getTabCount(); i++) {
                com.google.android.material.tabs.TabLayout.Tab tab = bar.getTabAt(i);
                String text = i < badges.size() ? badges.get(i) : "";
                if (tab == null) continue;
                if (text.isEmpty()) {
                    tab.removeBadge();
                    continue;
                }
                com.google.android.material.badge.BadgeDrawable badge = tab.getOrCreateBadge();
                try {
                    badge.setNumber(Integer.parseInt(text.trim()));
                } catch (NumberFormatException e) {
                    badge.setText(text);
                }
                badge.setContentDescriptionForText(text);
            }
        }
    }

    void removePage(View page) {
        int index = pageViews.indexOf(page);
        if (index >= 0) {
            pageViews.remove(index);
            if (index < selected)
                selected--;
            selected = Math.min(selected, Math.max(0, pageViews.size() - 1));
        }
        pages.removeView(page);
        showPage(selected);
    }

    /** A resident destination page, in row order: page i is row i. */
    void addPage(View page) {
        pages.addView(page, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
        pageViews.add(page);
        page.setVisibility(pageViews.size() - 1 == selected ? View.VISIBLE : View.GONE);
        if (page.getVisibility() == View.VISIBLE) fitPage(page);
    }

    /**
     * The page whose rows became the chrome. It is kept in the hierarchy but never shown: the
     * chrome draws its rows, so drawing them a second time as a list would be the same navigation
     * twice. Staying attached is what lets its nav menu find this suite when it arrives.
     */
    void addChromePage(View page) {
        pages.addView(page, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
        page.setVisibility(View.GONE);
    }

    /** Show destination `index` (from a programmatic NavPatch::Select), without echoing to Rust. */
    void select(int index) {
        if (index < 0) return;
        selected = index;
        syncing = true;
        try {
            if (index >= itemIds.size()) {
                // Selection can arrive before the rows; retain it for fillChrome().
            } else if (chrome instanceof NavigationBarView) {
                ((NavigationBarView) chrome).setSelectedItemId(itemIds.get(index));
            } else if (chrome instanceof com.google.android.material.tabs.TabLayout) {
                com.google.android.material.tabs.TabLayout tab =
                        (com.google.android.material.tabs.TabLayout) chrome;
                if (index < tab.getTabCount())
                    tab.selectTab(tab.getTabAt(index));
            }
        } finally {
            syncing = false;
        }
        showPage(index);
    }

    // --- chrome ---------------------------------------------------------------------------

    @Override protected void onSizeChanged(int w, int h, int ow, int oh) {
        super.onSizeChanged(w, h, ow, oh);
        applyForm(formFor(w));
    }

    /**
     * The chrome a width calls for. Tabs inside another container's page are that page's own
     * and take Material's tab row at every width; the app's top-level destinations take the
     * navigation bar, the rail, and from an expanded window the rail with its menu button.
     */
    private int formFor(int widthPx) {
        if (nested) return FORM_TABS;
        int dp = (int) (widthPx / getResources().getDisplayMetrics().density);
        return dp >= EXPANDED_MIN_DP ? FORM_RAIL_MENU : dp >= MEDIUM_MIN_DP ? FORM_RAIL : FORM_BAR;
    }

    /**
     * Where these tabs sit is known once they are attached, and the first measure is the
     * first moment after that: early enough that no frame shows the wrong chrome.
     */
    @Override protected void onMeasure(int widthSpec, int heightSpec) {
        if (!placed && isAttachedToWindow()) {
            placed = true;
            boolean inside = false;
            for (android.view.ViewParent p = getParent(); p != null; p = p.getParent()) {
                if (p instanceof DayNavHost || p instanceof DayTabs) {
                    inside = true;
                    break;
                }
            }
            if (inside != nested) {
                nested = inside;
                applyForm(formFor(MeasureSpec.getSize(widthSpec)));
            }
        }
        super.onMeasure(widthSpec, heightSpec);
    }

    @Override protected void onDetachedFromWindow() {
        super.onDetachedFromWindow();
        placed = false;
    }

    private com.google.android.material.tabs.TabLayout newTabStrip(Context ctx) {
        com.google.android.material.tabs.TabLayout tabs =
                new com.google.android.material.tabs.TabLayout(ctx);
        tabs.addOnTabSelectedListener(
                new com.google.android.material.tabs.TabLayout.OnTabSelectedListener() {
                    public void onTabSelected(com.google.android.material.tabs.TabLayout.Tab tab) {
                        if (!syncing) pick(tab.getPosition());
                    }
                    public void onTabUnselected(com.google.android.material.tabs.TabLayout.Tab tab) {}
                    public void onTabReselected(com.google.android.material.tabs.TabLayout.Tab tab) {}
                });
        return tabs;
    }

    /** Swap the chrome for the form this width calls for, carrying the rows and selection over. */
    private void applyForm(int next) {
        if (documentMode)
            next = FORM_BAR;
        if (next == form) return;
        form = next;
        removeAllViews();
        Context ctx = getContext();
        if (documentMode) {
            com.google.android.material.tabs.TabLayout tabs = newTabStrip(ctx);
            tabs.setTabMode(com.google.android.material.tabs.TabLayout.MODE_SCROLLABLE);
            chrome = tabs;
            setOrientation(VERTICAL);
            LinearLayout strip = new LinearLayout(ctx);
            strip.setGravity(android.view.Gravity.CENTER_VERTICAL);
            strip.addView(chrome, new LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
            if (canAdd) {
                android.widget.ImageButton add = new android.widget.ImageButton(ctx);
                add.setImageResource(android.R.drawable.ic_input_add);
                add.setImageTintList(tabs.getTabTextColors());
                add.setContentDescription(newLabel);
                androidx.appcompat.widget.TooltipCompat.setTooltipText(add, newLabel);
                add.setBackgroundColor(android.graphics.Color.TRANSPARENT);
                add.setOnClickListener(v -> documentEvent("day:tab-new", "", 0));
                strip.addView(add, new LayoutParams(dp(48), dp(48)));
            }
            addView(strip,
                    new LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT,
                            ViewGroup.LayoutParams.WRAP_CONTENT));
            addView(pages, new LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f));
            documentChrome(documentChrome);
            fillChrome();
            return;
        }
        if (next == FORM_TABS) {
            chrome = newTabStrip(ctx);
            setOrientation(VERTICAL);
            addView(chrome, new LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
            addView(pages, new LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f));
            fillChrome();
            return;
        }
        switch (next) {
            case FORM_RAIL: chrome = new NavigationRailView(ctx); break;
            case FORM_RAIL_MENU: {
                // Material's expanding rail: collapsed until its menu button opens it, and
                // beside the page either way (the rail is not modal).
                final NavigationRailView rail = new NavigationRailView(ctx);
                com.google.android.material.button.MaterialButton menu =
                        new com.google.android.material.button.MaterialButton(ctx, null,
                                com.google.android.material.R.attr.materialIconButtonStyle);
                menu.setIcon(DayBridge.drawableByName(ctx, "day_nav_menu"));
                menu.setContentDescription(menuLabel);
                androidx.appcompat.widget.TooltipCompat.setTooltipText(menu, menuLabel);
                menu.setOnClickListener(v -> {
                    if (rail.isExpanded()) rail.collapse();
                    else rail.expand();
                });
                rail.addHeaderView(menu);
                chrome = rail;
                break;
            }
            default: {
                BottomNavigationView bar = new BottomNavigationView(ctx);
                bar.setLabelVisibilityMode(NavigationBarView.LABEL_VISIBILITY_LABELED);
                chrome = bar;
                break;
            }
        }
        ((NavigationBarView) chrome).setOnItemSelectedListener(
                new NavigationBarView.OnItemSelectedListener() {
                    @Override public boolean onNavigationItemSelected(MenuItem item) {
                        pick(itemIds.indexOf(item.getItemId()));
                        return true;
                    }
                });
        // The bar sits under the content; the rail sits beside it, on the leading edge, the
        // arrangement each form is drawn for.
        setOrientation(next == FORM_BAR ? VERTICAL : HORIZONTAL);
        if (next == FORM_BAR) {
            addView(pages, new LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f));
            addView(chrome, new LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
        } else {
            addView(chrome, new LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.MATCH_PARENT));
            addView(pages, new LayoutParams(0, ViewGroup.LayoutParams.MATCH_PARENT, 1f));
        }
        fillChrome();
    }

    /** Build the current chrome's menu from the rows, and restore the selection into it. */
    private void fillChrome() {
        if (chrome == null) return;
        if (chrome instanceof com.google.android.material.tabs.TabLayout) {
            com.google.android.material.tabs.TabLayout bar =
                    (com.google.android.material.tabs.TabLayout) chrome;
            syncing = true;
            bar.removeAllTabs();
            if (!documentMode) {
                // A few tabs share the row's width; more than that scroll, each at its own.
                boolean fixed = titles.size() <= FIXED_TABS_MAX;
                bar.setTabMode(fixed ? com.google.android.material.tabs.TabLayout.MODE_FIXED
                        : com.google.android.material.tabs.TabLayout.MODE_SCROLLABLE);
                bar.setTabGravity(fixed ? com.google.android.material.tabs.TabLayout.GRAVITY_FILL
                        : com.google.android.material.tabs.TabLayout.GRAVITY_START);
            }
            for (int i = 0; i < titles.size(); i++) {
                final int at = i;
                final String title = titles.get(i);
                com.google.android.material.tabs.TabLayout.Tab tab = bar.newTab().setText(title);
                if (!documentMode && i < iconNames.size()) {
                    Drawable glyph = DayBridge.drawableByName(getContext(), iconNames.get(i));
                    if (glyph != null) tab.setIcon(glyph);
                }
                if (i < documentKeys.size()) {
                    final String key = documentKeys.get(i);
                    LinearLayout row = new LinearLayout(getContext());
                    row.setGravity(android.view.Gravity.CENTER_VERTICAL);
                    android.widget.TextView label = new android.widget.TextView(getContext());
                    label.setGravity(android.view.Gravity.CENTER_VERTICAL);
                    label.setText(title);
                    label.setMaxLines(1);
                    label.setMaxWidth(dp(200));
                    label.setEllipsize(android.text.TextUtils.TruncateAt.END);
                    label.setTextColor(bar.getTabTextColors());
                    row.addView(
                            label, new LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, dp(48)));
                    android.widget.ImageButton close = new android.widget.ImageButton(getContext());
                    close.setImageResource(android.R.drawable.ic_menu_close_clear_cancel);
                    close.setImageTintList(bar.getTabTextColors());
                    close.setBackgroundColor(android.graphics.Color.TRANSPARENT);
                    close.setContentDescription(closeLabel + ": " + title);
                    androidx.appcompat.widget.TooltipCompat.setTooltipText(close, closeLabel);
                    close.setOnClickListener(v -> documentEvent("day:tab-close", key, 0));
                    row.addView(close, new LayoutParams(dp(48), dp(48)));
                    row.setOnClickListener(v -> bar.selectTab(tab));
                    row.setOnLongClickListener(v
                            -> v.startDragAndDrop(android.content.ClipData.newPlainText("", key),
                                    new View.DragShadowBuilder(v), new TabDrag(this, key), 0));
                    row.setOnDragListener((v, event) -> {
                        Object local = event.getLocalState();
                        if (!(local instanceof TabDrag) || ((TabDrag) local).owner != this)
                            return false;
                        if (event.getAction() == android.view.DragEvent.ACTION_DROP) {
                            documentEvent("day:tab-move", ((TabDrag) local).key, at);
                        }
                        return true;
                    });
                    tab.setCustomView(row);
                }
                bar.addTab(tab, false);
            }
            syncing = false;
            applyBadges();
            reselect();
            return;
        }
        Menu menu = ((NavigationBarView) chrome).getMenu();
        menu.clear();
        // Only the bottom bar caps its item count. Extra destinations stay resident and
        // reachable by route or deep link; they get no bar item, and the rail shows them all.
        int max = ((NavigationBarView) chrome).getMaxItemCount();
        for (int i = 0; i < titles.size() && i < max; i++) {
            MenuItem item = menu.add(0, itemIds.get(i), i, titles.get(i));
            Drawable icon = i < iconNames.size()
                    ? DayBridge.drawableByName(getContext(), iconNames.get(i))
                    : null;
            if (icon != null) {
                item.setIcon(icon);
            } else {
                // The navigation bar reserves icon space whether or not there is a glyph, so a
                // title-only destination gets a small dot rather than a ragged gap.
                ShapeDrawable dot = new ShapeDrawable(new OvalShape());
                dot.setIntrinsicWidth(dp(10));
                dot.setIntrinsicHeight(dp(10));
                item.setIcon(dot);
            }
        }
        if (titles.size() > max) {
            android.util.Log.w("Day", "nav suite: " + (titles.size() - max) + " destination(s) "
                    + "past the bottom bar's max of " + max + "; resident but with no bar item");
        }
        applyBadges();
        reselect();
    }

    /**
     * Restore the selection after the chrome was rebuilt, kept within the destinations that
     * exist. A destination exists once its row or its page does: a new document's page and its
     * selection arrive before the row-title update that still lists the old rows, and clamping
     * to those rows alone moved the selection back onto the previous page.
     */
    private void reselect() {
        int count = Math.max(titles.size(), pageViews.size());
        if (count > 0) select(Math.min(selected, count - 1));
    }

    /** A chrome tap: show the page, and report it unless we are the ones who moved the selection. */
    private void pick(int index) {
        if (index < 0 || index >= itemIds.size()) return;
        showPage(index);
        if (!syncing) {
            selected = index;
            DayBridge.nativeOnEvent(menuNode, DayBridge.K_SELECTION_CHANGED, (double) index, null);
        }
    }

    private void showPage(int index) {
        for (int i = 0; i < pageViews.size(); i++) {
            View page = pageViews.get(i);
            if (i != index && page.getVisibility() == View.VISIBLE) DayKeyboard.endEditing(page);
            page.setVisibility(i == index ? View.VISIBLE : View.GONE);
        }
        if (index >= 0 && index < pageViews.size()) {
            fitPage(pageViews.get(index));
            DayBridge.windowToolbarFollow(pageViews.get(index));
        }
    }

    /**
     * Make sure a page that just became visible gets laid out at the page area's size. A page
     * shown during a layout pass, after the page area had already laid out its children, was
     * otherwise never laid out at all: its request was dropped with the pass and it stayed
     * visible at 0x0. A cold deep link to a tab hit this whenever a second inset pass resized the
     * window as the link was applied (a blank Settings page).
     *
     * Posted, never done in place: selection arrives inside a Rust tree patch, and laying the
     * page out there would bind its list rows while the tree is borrowed. day-core skips those
     * binds (try_with_tree) and RecyclerView never asks again, so the rows stayed empty.
     */
    private void fitPage(final View page) {
        pages.post(() -> {
            if (page.getVisibility() != View.VISIBLE || page.getParent() != pages) return;
            if (page.getWidth() == pages.getWidth() && page.getHeight() == pages.getHeight()) return;
            page.requestLayout();
        });
    }

    private static String[] split(String joined) {
        return joined == null || joined.isEmpty() ? new String[0] : joined.split("\u001f");
    }

    private int dp(int v) {
        return (int) (v * getResources().getDisplayMetrics().density);
    }
}
