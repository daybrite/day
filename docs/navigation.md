---
title: "Navigation"
description: "Native sidebars, tabs, and push navigation from one declarative model, plus routes and deep-link intake."
---

<!--
Copyright © The Daybrite Project
SPDX-License-Identifier: CC-BY-SA-4.0
-->

# Navigation

Navigation connects the places in an app and gives people a way to return as they explore. Tabs,
sidebars, and paths through successive pages organize those destinations according to the app's
structure.

Navigation state lives in signals. Selecting a tab or pressing Back updates the signal; changing the
signal from app code updates the native container.

- **[`nav`](https://docs.rs/day-pieces/latest/day_pieces/fn.nav.html)** selects one destination, such as a tab or sidebar item. Its signal holds the active key.
- **[`nav_stack`](https://docs.rs/day-pieces/latest/day_pieces/fn.nav_stack.html)** holds a path of destinations in a `Signal<Vec<_>>`. Pushing or removing a key
  opens or closes a level of the native stack.

Keys implement [`Route`](#typed-routes). Start with strings, or use an app-defined enum when
you want the compiler to check destinations and their associated data. The string adapter
([`navigate`](https://docs.rs/day-pieces/latest/day_pieces/fn.navigate.html), [`nav_back`](https://docs.rs/day-pieces/latest/day_pieces/fn.nav_back.html), [`current_route`](https://docs.rs/day-pieces/latest/day_pieces/fn.current_route.html)) lets deep links and dayscript address either form.

The UI snippets use generated `res::str` accessors from an app's Fluent catalog; see the
[example messages](/docs/reference/localization#reference-example-messages) and [catalog setup](/docs/how-to/localization).

## Sidebar pull-to-refresh

[`nav`](https://docs.rs/day-pieces/latest/day_pieces/fn.nav.html)`(selection)`[`.refreshable`](https://docs.rs/day-pieces/latest/day_pieces/trait.NavBuilder.html#tymethod.refreshable)`(refreshing, action)` installs the native pull control on
UIKit ([`UIRefreshControl`](https://developer.apple.com/documentation/uikit/uirefreshcontrol)) and Android ([`SwipeRefreshLayout`](https://developer.android.com/reference/androidx/swiperefreshlayout/widget/SwipeRefreshLayout)) sidebar menus, including
lists shorter than the viewport. The native scroll view owns gesture arbitration: a pull
starts only at the top, without intercepting ordinary row taps, long presses or scrolling.
Android wraps the Material menu's RecyclerView inside its NavigationView, preserving the
navigation handle, presenter and context-menu ownership.

The app owns the reactive boolean and must set it synchronously when accepting work,
then clear it on success, failure or cancellation. `RefreshRequested` is a request event;
`RefreshPatch` renders state and never emits that event. Busy requests are ignored and
requests that start no work end the indicator immediately, even when the boolean remains
false. Programmatic refresh uses the same indicator. Bindings and callbacks belong to the
navigation scope; native targets/listeners are owned by the released sidebar view.

This currently applies to native sidebar menus on UIKit and Android. Tabs, composed
collapsible/reorderable sidebars, desktop, web and ArkUI do not provide this affordance.
Keep an explicit Refresh command for accessibility, keyboard use and other platforms.

## Compact sidebar activation

A row activation must present the resident content-list column even when its route is
already selected. Selection alone is insufficient: UIKit can show the feeds root after
initial split collapse or native Back while the model already considers the list selected.
For a merged content list in stack presentation, every native row selection that satisfies
[`ContentList::only_for`](https://docs.rs/day-pieces/latest/day_pieces/struct.ContentList.html#method.only_for) reissues `ListInStack(true)` without rebuilding that list. The native
stack remains authoritative for Back; this does not add a second stack mirror. UIKit
coalesces pending list requests with a generation ticket, waits for active push/pop transitions,
and checks the native stack for the list controller before showing the column. This avoids
queuing duplicate pushes when Back is immediately followed by another section selection.
A newer request, expansion or host disposal makes an older pending request inert. Test actual
row taps, especially the initially highlighted row, empty lists and Back/reselect cycles;
injecting a route change can miss this failure.

## Document tabs

[`document_tabs(tabs, new_label, close_label, title, content)`](https://docs.rs/day-pieces/latest/day_pieces/fn.document_tabs.html) hosts documents with independent
lifetimes. `TabSet<K>` owns their ordered stable keys and optional selected key; `K` implements
`Route`. Application payloads, undo history, persistence, pinning, and suspension remain app-owned.
Pass localized `res::str` accessors for the add/close labels and app-owned titles. Publication or
user-supplied document titles can pass through unchanged.

| Operation | Contract |
|---|---|
| [`TabSet::new()`](https://docs.rs/day-pieces/latest/day_pieces/struct.TabSet.html#method.new) | Starts empty with no selection. Own it above the host. |
| [`open(key, foreground)`](https://docs.rs/day-pieces/latest/day_pieces/struct.TabSet.html#method.open) | Adds an absent key once. A background open preserves selection unless the set was empty. |
| [`select(&key)`](https://docs.rs/day-pieces/latest/day_pieces/struct.TabSet.html#method.select) | Selects an existing identity; returns false for an unknown key. |
| [`move_to(&key, index)`](https://docs.rs/day-pieces/latest/day_pieces/struct.TabSet.html#method.move_to) | Moves to the final index, clamped to the last position; preserves selected identity. |
| [`select_next(backwards)`](https://docs.rs/day-pieces/latest/day_pieces/struct.TabSet.html#method.select_next) | Wraps through the collection; does nothing when empty. |
| [`close(&key)`](https://docs.rs/day-pieces/latest/day_pieces/struct.TabSet.html#method.close) | Accepts removal. If selected, chooses the following neighbor or the preceding last tab. The final close selects `None`. |
| [`keys()`](https://docs.rs/day-pieces/latest/day_pieces/struct.TabSet.html#method.keys), [`selected()`](https://docs.rs/day-pieces/latest/day_pieces/struct.TabSet.html#method.selected), [`contains(&key)`](https://docs.rs/day-pieces/latest/day_pieces/struct.TabSet.html#method.contains) | Read order, selection, or membership. |

The host builds each document once, including background documents. Reordering permutes resident
native pages with `NavPatch::Reorder`: each entry is an old resident-page index in the new order.
Closing disposes only that document's scope. Selection and native indices never identify payloads.
An [`.on_close(handler)`](https://docs.rs/day-pieces/latest/day_pieces/struct.DocumentTabs.html#method.on_close) callback receives a request; the app calls [`tabs.close(&key)`](https://docs.rs/day-pieces/latest/day_pieces/struct.TabSet.html#method.close) after it
accepts. Keeping the key vetoes the request. Without a handler, a request removes the key directly.
[`.on_new(handler)`](https://docs.rs/day-pieces/latest/day_pieces/struct.DocumentTabs.html#method.on_new) delegates creation and key allocation to the app.

[`.native`](https://docs.rs/day-pieces/latest/day_pieces/struct.DocumentTabs.html#method.native)`(|| preference`[`.get`](https://docs.rs/day-reactive/latest/day_reactive/struct.Signal.html#method.get)`())` changes presentation reactively. Supported toolkits use a native
in-window control or an OS window group. Unsupported toolkits keep the composed strip. Content,
scopes, and native handles survive each switch; only composed chrome is conditionally built.
[`.chrome(|actions| ...)`](https://docs.rs/day-pieces/latest/day_pieces/struct.DocumentTabs.html#method.chrome) replaces that strip; `TabActions` supplies `tabs`, `new_tab`, `close`,
`drag`, and `drop_before`. Drag payloads are host-scoped so equal keys in unrelated collections
cannot move each other's documents. [`.layout(|chrome, content| ...)`](https://docs.rs/day-pieces/latest/day_pieces/struct.DocumentTabs.html#method.layout) places the composed chrome.
The default strip is native buttons: the current document's is a selected button
([`button`](https://docs.rs/day-pieces/latest/day_pieces/fn.button.html)`(..)`[`.selected`](https://docs.rs/day-pieces/latest/day_pieces/trait.ButtonBuilder.html#tymethod.selected)`(..)`, [docs/buttons](buttons.md)), so it keeps its focus stop and activation, the
platform draws its own selected look, and assistive tech hears a selected tab in a tab list
(`Role::Tab`, `Role::TabList`). [`.strip_id(id!(docs))`](https://docs.rs/day-pieces/latest/day_pieces/struct.DocumentTabs.html#method.strip_id) gives the strip a declared ID.
Child IDs use the `document_tab`, `document_close`, and `document_new` families. For
document key `a`, the tab is `document_tab:docs%3Aa`; the colon in the combined host/key
is percent-encoded. Without an explicit strip ID, the host uses `document_strip:<n>`.
See [element IDs](element-ids.md) before writing script locators.

| Toolkit | Native document presentation |
|---|---|
| [AppKit](https://daybrite.dev/docs/reference/platforms/macos-appkit "toolkit:macos-appkit") | OS window tabs; composed mode parks pages in an NSTabView. |
| [Qt](https://daybrite.dev/docs/reference/platforms/linux-qt "toolkit:linux-qt") | [QTabWidget](https://doc.qt.io/qt-6/qtabwidget.html); [macOS](https://daybrite.dev/docs/reference/platforms/macos-appkit "toolkit:macos-appkit") can move documents into OS window tabs. |
| [GTK](https://daybrite.dev/docs/reference/platforms/linux-gtk "toolkit:linux-gtk") | AdwTabView/AdwTabBar, including [macOS](https://daybrite.dev/docs/reference/platforms/macos-appkit "toolkit:macos-appkit"). OS-window grouping is unsupported because GDK owns window decorations. |
| [WinUI](https://daybrite.dev/docs/reference/platforms/windows-winui "toolkit:windows-winui") | TabView with close requests and within-strip dragging. |
| [Android](https://daybrite.dev/docs/reference/platforms/android-material "toolkit:android-material") | Scrollable Material TabLayout with add/close controls and host-scoped long-press dragging. |
| [UIKit](https://daybrite.dev/docs/reference/platforms/ios-uikit "toolkit:ios-uikit"), [ArkUI](https://daybrite.dev/docs/reference/platforms/harmony-arkui "toolkit:harmony-arkui"), DOM | Composed strip; [UIKit](https://daybrite.dev/docs/reference/platforms/ios-uikit "toolkit:ios-uikit") uses a [UIViewController](https://developer.apple.com/documentation/uikit/uiviewcontroller) container for documents. |

Toolkit duties distinguish OS-window grouping ([`native_window_tabs`](https://docs.rs/day-spec/latest/day_spec/trait.Toolkit.html#method.native_window_tabs)) from in-window chrome
(`native_document_tabs`). Both default to false. `DocumentTabsConfig` carries localized labels
and add-button availability through `NavProps`; `NavMenuProps::document_keys` aligns stable keys
with rows. `DocumentTabsPatch` toggles native chrome while retaining pages. `day:tab-new`,
`day:tab-close`, and `day:tab-move` custom events carry the key (where applicable); move carries the
final destination index in `num`. These tags are protocol identifiers, not translated text.



## [`nav`](https://docs.rs/day-pieces/latest/day_pieces/fn.nav.html): one-of-N

```rust
let section = Signal::new("home".to_string());
nav(section) // adaptive by default; .style() pins a shape
    .title(res::str::app_title())
    .header(sidebar_header) // optional piece above the list
    .footer(sidebar_status) // pinned below the scrolling list, on the root page
    .item("home", res::str::home(), home_page)
    .item("settings", res::str::settings(), settings_page)
```

### Styles

| `NavStyle` | What it draws |
|---|---|
| `Automatic` **(default)** | The platform's answer at this width — see the ladder below. |
| `Tabs` | A tab bar at every size, however wide the window gets. |
| `Sidebar` | A NavigationSplitView: both panes where there is room, collapsing to a list that pushes the detail where there is not. |

`Automatic` walks one ladder, and only its bottom rung is platform-specific:

| window width | presentation |
|---|---|
| `Expanded` and wider (≥ 840pt) | `Split` — sidebar beside detail |
| `Medium` (600–839pt) | `Rail` — a narrow strip beside the content |
| `Compact` (< 600pt) | `Tabs` where a tab bar is the idiom, `Stack` where it is not |

That last row is `Cap::NavTabsAdaptive`, and it describes the platform rather than its widget
set. Every desktop can draw a tab bar (an app is free to pin `NavStyle::Tabs`), and none of
them grows one when its window is dragged narrow: a narrow Mail.app hides its sidebar and pushes.
The phones and the web are the opposite, and they are the surfaces whose window size ranges from
a phone to a desktop. So `Automatic` and `Sidebar` behave identically on a desktop, and differ on
iOS, Android, HarmonyOS and the web.

`Rail` is not gated by that capability: a narrow sidebar is an ordinary desktop shape, and on
Windows it is what [`NavigationView`](https://learn.microsoft.com/en-us/windows/windows-app-sdk/api/winrt/microsoft.ui.xaml.controls.navigationview) does at that width. A toolkit with no rail control rounds it
to a neighbor of its own choosing: macOS has nothing that is a vertical strip of icon-only
destinations, so appkit draws an ordinary sidebar there.

### Page residency

A presentation whose rows are the chrome (`Tabs`, `Rail`) keeps every visited page resident:
switching is a `NavPatch::Select`, nothing is torn down, and each tab keeps its scroll offset and
focused field, which is what every native tab container does. A `Split` or `Stack` presentation
keeps only the shown page and switches by pop-then-push.

Residency follows the presentation rather than the host. Making every nav page resident would
keep effects running for pages nobody is looking at; making none resident would rebuild a tab's
content on every tap. Splitting it this way means a morph only ever disposes pages that are not
on screen, or lazily builds ones that were not built yet; the visible page is never rebuilt,
which is the invariant a morph has to keep. Pages build on first visit.

A chrome presentation is the exception, because its bar needs an item per destination: every page
is built up front, in row order, before the initial selection is applied. `NavPatch::Select` names
a page by attach order while the chrome draws the rows, so page i has to be row i; that pairing
is all a suite has. Building the selected destination first (the selection a [`.restore(key)`](https://docs.rs/day-pieces/latest/day_pieces/trait.NavBuilder.html#tymethod.restore) came
back with, say) would attach it at index 0 and leave the bar highlighting the first row while
another destination's page is the one on screen.

The active key is a `Signal<String>`, two-way exactly like `Picker`/`Toggle`: set it and the UI
switches; the user picking natively writes it back (origin-tagged, no echo).

| Presentation | Native container |
|---|---|
| `Split` | a NavigationSplitView: [macOS](https://daybrite.dev/docs/reference/platforms/macos-appkit "toolkit:macos-appkit") [`NSSplitViewController`](https://developer.apple.com/documentation/appkit/nssplitviewcontroller) with a sidebar [`NSSplitViewItem`](https://developer.apple.com/documentation/appkit/nssplitviewitem) (system material, source-list [`NSOutlineView`](https://developer.apple.com/documentation/appkit/nsoutlineview), full-height under the titlebar) + detail; [GTK](https://daybrite.dev/docs/reference/platforms/linux-gtk "toolkit:linux-gtk") two nested [`GtkPaned`](https://docs.gtk.org/gtk4/class.Paned.html)s (sidebar | list | detail, every divider draggable); [Qt](https://daybrite.dev/docs/reference/platforms/linux-qt "toolkit:linux-qt") [`QSplitter`](https://doc.qt.io/qt-6/qsplitter.html); [iOS](https://daybrite.dev/docs/reference/platforms/ios-uikit "toolkit:ios-uikit") [`UISplitViewController`](https://developer.apple.com/documentation/uikit/uisplitviewcontroller); [Android](https://daybrite.dev/docs/reference/platforms/android-material "toolkit:android-material") a menu host, its rows docked beside the page in a wide window and a modal navigation drawer in a narrow one ([The navigation menu](#the-navigation-menu)). |
| `Stack` | one page at a time, back-navigable: [`UINavigationController`](https://developer.apple.com/documentation/uikit/uinavigationcontroller), [`AdwNavigationView`](https://gnome.pages.gitlab.gnome.org/libadwaita/doc/main/class.NavigationView.html), the [Android](https://daybrite.dev/docs/reference/platforms/android-material "toolkit:android-material") back stack, or a desktop back-header above the pages. |
| `Tabs` | the rows drawn as a tab bar: [`UITabBarController`](https://developer.apple.com/documentation/uikit/uitabbarcontroller) / Material [`NavigationBarView`](https://developer.android.com/reference/com/google/android/material/navigation/NavigationBarView) / [`NavigationView.PaneDisplayMode = Top`](https://learn.microsoft.com/en-us/windows/windows-app-sdk/api/winrt/microsoft.ui.xaml.controls.navigationview) / an [`NSTabView`](https://developer.apple.com/documentation/appkit/nstabview) on [macOS](https://daybrite.dev/docs/reference/platforms/macos-appkit "toolkit:macos-appkit") / an [`AdwViewSwitcher`](https://gnome.pages.gitlab.gnome.org/libadwaita/doc/main/class.ViewSwitcher.html) on [GTK](https://daybrite.dev/docs/reference/platforms/linux-gtk "toolkit:linux-gtk") / a [`QTabWidget`](https://doc.qt.io/qt-6/qtabwidget.html) on [Qt](https://daybrite.dev/docs/reference/platforms/linux-qt "toolkit:linux-qt") / a composed bar on Web. |
| `Rail` | the rows as a narrow strip: Material [`NavigationRailView`](https://developer.android.com/reference/com/google/android/material/navigationrail/NavigationRailView), `PaneDisplayMode = LeftCompact`, an [ArkUI](https://daybrite.dev/docs/reference/platforms/harmony-arkui "toolkit:harmony-arkui") vertical `Tabs`; **roundable** where a toolkit has none. |

[`nav`](https://docs.rs/day-pieces/latest/day_pieces/fn.nav.html) is one primitive, a selection-bound switcher, and a presentation is chrome plus page
lifetime rather than a different host. That is why a window crossing a breakpoint re-presents
(`NavPatch::Presentation`) rather than rebuilding: the pages it already has are re-homed, so
nothing loses a scroll offset, a focused field, or an animation in flight.

**What each toolkit draws.** The rows become the platform's destination chrome, and where a
platform has no such widget the presentation rounds to the neighbor it does have (`Rail` lands on
an ordinary sidebar on macOS and Qt). A toolkit that answers `Cap::NavTabs = Unsupported` sends
`Automatic` through the sidebar ladder instead, which is what every toolkit did before adaptive
navigation existed.

| Toolkit | Tabs presentation | Adaptive |
|---------|-------------------|----------|
| [macos-appkit](https://daybrite.dev/docs/reference/platforms/macos-appkit "toolkit:macos-appkit") | [`NSTabView`](https://developer.apple.com/documentation/appkit/nstabview) (top tabs on a bezel), the detail pages as its items; labels from the host's rows | no; a Mac narrows to a stack |
| [ios-uikit](https://daybrite.dev/docs/reference/platforms/ios-uikit "toolkit:ios-uikit") | [`UITabBarController`](https://developer.apple.com/documentation/uikit/uitabbarcontroller) in `.tabSidebar` mode, driven by [`UITab`](https://developer.apple.com/documentation/uikit/uitab) on [iOS](https://daybrite.dev/docs/reference/platforms/ios-uikit "toolkit:ios-uikit") 18+ and by `viewControllers` below it; see the iOS notes below | yes |
| [android-material](https://daybrite.dev/docs/reference/platforms/android-material "toolkit:android-material") | navigation suite: a [`BottomNavigationView`](https://developer.android.com/reference/com/google/android/material/bottomnavigation/BottomNavigationView) below 600dp, a [`NavigationRailView`](https://developer.android.com/reference/com/google/android/material/navigationrail/NavigationRailView) from 600dp, and from 840dp the rail with its menu button, which expands it in place. Tabs inside another container's page are a Material [`TabLayout`](https://developer.android.com/reference/com/google/android/material/tabs/TabLayout) above their content at every width. More than five destinations take the [menu form](#the-navigation-menu) instead | yes |
| [linux-gtk](https://daybrite.dev/docs/reference/platforms/linux-gtk "toolkit:linux-gtk") | [`AdwViewSwitcher`](https://gnome.pages.gitlab.gnome.org/libadwaita/doc/main/class.ViewSwitcher.html) over an [`AdwViewStack`](https://gnome.pages.gitlab.gnome.org/libadwaita/doc/main/class.ViewStack.html) of resident pages, each in a filling `DayCell` | no |
| [linux-qt](https://daybrite.dev/docs/reference/platforms/linux-qt "toolkit:linux-qt") | [`QTabWidget`](https://doc.qt.io/qt-6/qtabwidget.html) — [Qt](https://daybrite.dev/docs/reference/platforms/linux-qt "toolkit:linux-qt")'s own one-of-N container | no |
| [web-dom](https://daybrite.dev/docs/reference/platforms/web-dom "toolkit:web-dom") | a composed tab bar (`.day-nav.tabs`) | yes |
| [harmony-arkui](https://daybrite.dev/docs/reference/platforms/harmony-arkui "toolkit:harmony-arkui") | a composed suite over resident pages, built from Day's primitives ([ArkUI](https://daybrite.dev/docs/reference/platforms/harmony-arkui "toolkit:harmony-arkui")'s native node set has no tab container): a bottom bar on a compact window, a rail on a medium one, a sidebar column on an expanded one, by the host's width ([docs/size-classes](size-classes.md)) | yes |
| [windows-winui](https://daybrite.dev/docs/reference/platforms/windows-winui "toolkit:windows-winui") | the same [`NavigationView`](https://learn.microsoft.com/en-us/windows/windows-app-sdk/api/winrt/microsoft.ui.xaml.controls.navigationview) with `PaneDisplayMode = Top`; `Rail` is `LeftCompact`, a real rail | no |

Only the phones and the web grow a tab bar as the window narrows (`Cap::NavTabsAdaptive`); a
desktop may pin one with `NavStyle::Tabs`, but narrowing hides its sidebar and pushes.



> [!NOTE]
> **Renamed.** [`nav`](https://docs.rs/day-pieces/latest/day_pieces/fn.nav.html)`(sel)`[`.style`](https://docs.rs/day-pieces/latest/day_pieces/trait.NavBuilder.html#tymethod.style)`(Tabs)` was `tabs()`, and [`nav`](https://docs.rs/day-pieces/latest/day_pieces/fn.nav.html)`(sel)`[`.style`](https://docs.rs/day-pieces/latest/day_pieces/trait.NavBuilder.html#tymethod.style)`(Sidebar)` was [`nav()`](https://docs.rs/day-pieces/latest/day_pieces/fn.nav.html).

### The navigation menu

Android keeps a destination on screen at every width, and a sidebar's rows are its navigation
menu (`Cap::NavDrawer`). Day draws a `NavStyle::Sidebar` host there as a menu host:

- **From 840dp wide** (`SizeClass::EXPANDED_MIN_WIDTH`) the rows sit docked beside the page in
  Material's [`NavigationView`](https://developer.android.com/reference/com/google/android/material/navigation/NavigationView),
  and the app bar spans the page alone. Its menu button hides and shows the docked rows;
  [`.no_sidebar_toggle()`](https://docs.rs/day-pieces/latest/day_pieces/struct.Nav.html#method.no_sidebar_toggle)
  removes it.
- **Narrower**, the rows are a modal navigation drawer, a
  [`DrawerLayout`](https://developer.android.com/reference/androidx/drawerlayout/widget/DrawerLayout)
  opened by the app bar's menu button or an edge swipe. Picking a row closes it. The dividers
  between groups take `colorOutlineVariant`.
- **A pinned split**, a host the app gave
  [`.presentation(NavPresentation::Split)`](https://docs.rs/day-pieces/latest/day_pieces/struct.Nav.html#method.presentation),
  keeps the rows docked at every width.
- **A destination with a [content list](#the-content-list-three-panes)** keeps the menu
  in the drawer until the host can show the sidebar, list and detail together. Selecting a
  destination without a list restores the ordinary docking threshold.
- **On a pushed page** the drawer is locked and the app bar shows the up arrow: the menu belongs
  to the destination's root.

A [`nav_stack`](https://docs.rs/day-pieces/latest/day_pieces/fn.nav_stack.html) inside a
destination merges into the host, so a pushed page runs on Android's own back stack under the
one app bar. A system back at a destination's root returns to the
[home destination](#the-home-destination); on the home destination the back is the platform's
and leaves the app.

The same form applies to an adaptive or tab host with more than five destinations
(`NAV_BAR_MAX_DESTINATIONS`), since Material's navigation bar holds three to five and has no
overflow. [Document tabs](#document-tabs) keep their strip however many there are.

**The app bar.** The app bar is `colorSurface` while the page sits at its top and lifts to
`colorSurfaceContainer` once the page scrolls under it, a 150 ms tone change, as Material's top
app bar does. The page's scrolling content decides it: a scroll view that starts below the bar
lifts nothing. Every nav host claims its window's app bar once the window is visible, so an app
that starts with the screen off shows its own bar when the screen comes on.

On every other toolkit a narrow sidebar host collapses to a stack whose root is the rows.

### The home destination

[`.home(key)`](https://docs.rs/day-pieces/latest/day_pieces/struct.Nav.html#method.home) names the
destination a surface opens on when nothing else decides. The order is: a launch deep link, then
the selection a [`.restore(key)`](https://docs.rs/day-pieces/latest/day_pieces/trait.NavBuilder.html#tymethod.restore)
brought back, then the home destination, then the first row. It applies wherever the presentation
always shows a destination (a split, a tab bar, a rail); a stack whose root is the rows still
opens on the rows. A key with no row falls back to the first row.

```rust
nav(section)
    .home(Section::Inbox) // a typed nav over Option<Section> takes the bare key
    .restore("main_section")
    .items((
        item(Section::Inbox, res::str::inbox()).page(inbox_page),
        item(Section::Archive, res::str::archive()).page(archive_page),
    ))
```

On Android the home destination is also where back goes: from any other destination, a back at
its root selects home before a second back leaves the app, and the empty route resolves to it.
Without [`.home(..)`](https://docs.rs/day-pieces/latest/day_pieces/struct.Nav.html#method.home) the first row plays that part.

### Row size

On macOS the sidebar follows the system's **Sidebar icon size** setting (System Settings ›
Appearance), as Finder's and Mail's do, and changes with it while the app runs. The outline uses
the default [row size style](https://developer.apple.com/documentation/appkit/nstableview/rowsizestyle-swift.property),
so AppKit sets each row's height and its label's font: 24, 32 or 40 points tall for Small,
Medium and Large. A row's icon draws at the size AppKit draws an SF Symbol there (16 points at
Medium), measured from a system symbol rather than tabled. Day's icons are artwork that fills its
frame, and a Material Symbols glyph sits inside a margin of its grid, so each icon is measured
once and sized until its drawing, not its box, matches the symbol. Day also keeps a row's label
clear of its badge, and sizes the count two points under the label.

### Keyboard

A sidebar walks with the arrow keys: ↑/↓ move to the next destination, Home and End to the first
and last, and the selection reports exactly what a click on that row reports. The desktops get
this from the widget the style maps to (an [`NSOutlineView`](https://developer.apple.com/documentation/appkit/nsoutlineview) source list, a [`NavigationView`](https://learn.microsoft.com/en-us/windows/windows-app-sdk/api/winrt/microsoft.ui.xaml.controls.navigationview)) with
nothing of Day's in front of it: keys go to whatever has focus and no route sits above them
([docs/menus](menus.md)).

**[Web](https://daybrite.dev/docs/reference/platforms/web-dom "toolkit:web-dom")** has no such widget, so the toolkit builds the behavior: `.day-navmenu` carries the tab
stop and `role="listbox"`, its rows carry `role="option"` and `aria-selected`, and the shim moves
the selection by reporting the new index the way the click handler does. It also holds the focus
across the page swap its own key press caused: a detail pane can contain an element the browser
focuses as soon as it appears (a `<video>`, a web view's iframe), and without that the sidebar
would answer one arrow and then go quiet.

### Navigation title size

Use [`.title_mode()`](https://docs.rs/day-pieces/latest/day_pieces/struct.NavStack.html#method.title_mode)
on a stack or [a sidebar](https://docs.rs/day-pieces/latest/day_pieces/struct.Nav.html#method.title_mode)
to choose how its root title appears. A signal or closure can change the setting while
the app runs. The current selection and navigation path stay in place.

```rust
nav_stack(path, scroll(meetings))
    .title(res::str::daily_scrums())
    .title_mode(NavTitleMode::Large)
    .destination(meeting_detail)
```

| [`NavTitleMode`](https://docs.rs/day-spec/latest/day_spec/props/enum.NavTitleMode.html) | Behavior |
| --- | --- |
| `Automatic` | The default. Keeps the platform's existing behavior, including large searchable sidebars on iOS. |
| `Inline` | Keeps the title in the compact bar. |
| `Large` | Expands the title at the top and collapses it as the user scrolls, where supported. |

On iOS, put the list or vertical scroll view at the top of the page so UIKit can track
its scroll position. On Android, the title belongs to the root of the selected drawer
destination or standalone stack. The edge-to-edge overlay keeps its compact toolbar.
On HarmonyOS, ArkUI collapses the title when the content fills more than one screen.

Pushed pages default to compact titles. Set
[a page style](https://docs.rs/day-pieces/latest/day_pieces/struct.NavStack.html#method.page_style)
to request a large title for particular destinations on UIKit and Material. Day calls the
builder when it creates the page. It passes the root as `None` and a pushed route by
reference. Keep the root title setting on the stack.

```rust
nav_stack(path, meetings)
    .title(res::str::daily_scrums())
    .title_mode(NavTitleMode::Large)
    .page_style(|key| match key {
        Some(Page::Detail(_)) => PageStyle::new().title_mode(NavTitleMode::Large),
        Some(Page::Meeting(_)) => PageStyle::new().background(SystemColor::Background),
        _ => PageStyle::new(),
    })
    .destination(meeting_detail)
```

A [`PageStyle`](https://docs.rs/day-spec/latest/day_spec/props/struct.PageStyle.html) can
also fill the page background or hide the bar for an app-owned header. When hiding it,
include an accessible Back action. The native stack still handles system Back.
Other toolkits keep their normal navigation bars. A stack merged into an enclosing page uses that page's
bar. Tabs and toolkits without a collapsing bar keep their usual presentation. Check
`Cap::NavLargeTitle` before offering a title size setting.

### Immersive items ([`.immersive()`](https://docs.rs/day-pieces/latest/day_pieces/struct.NavItem.html#method.immersive))

[`item`](https://docs.rs/day-pieces/latest/day_pieces/fn.item.html)`(key, title)`[`.immersive`](https://docs.rs/day-pieces/latest/day_pieces/struct.NavItem.html#method.immersive)`()` marks that destination as an immersive-chrome page: on
UIKit and edge-to-edge Android, its pushed page paints behind the status and navigation
bars. The native navigation controls remain over the content. Desktop toolkits keep their
usual chrome. Android requires `[android] edge-to-edge = true` in `Day.toml`.

A [`nav_stack`](https://docs.rs/day-pieces/latest/day_pieces/fn.nav_stack.html) chooses this per page with
[`.immersive(predicate)`](https://docs.rs/day-pieces/latest/day_pieces/struct.NavStack.html#method.immersive).
The predicate receives `None` for its root and `Some(&key)` for a destination. It runs once
when that native page is created; an existing page keeps its choice through pushes and pops.
A merged stack's root inherits its enclosing page's presentation.

Use this for a photo or other decorative content at the top of a page. Keep controls and
text below the overlaid navigation bar. UIKit suppresses the top content inset for the page's
root scroll view while preserving bottom clearance for the home indicator and keyboard.
Android reports its top chrome through
[`day::safe_area()`](https://docs.rs/day-app/latest/day/fn.safe_area.html); ordinary pages in an
edge-to-edge Android app still need that top padding. UIKit handles ordinary page insets itself.

## [`nav_stack`](https://docs.rs/day-pieces/latest/day_pieces/fn.nav_stack.html): push/pop with a value path

```rust
let path = Signal::new(Vec::<String>::new());
nav_stack(path, home_view)
    .destination(|key| detail_view(key))
// push:  path.update(|p| p.push("item-42".into()));
// pop:   path.update(|p| { p.pop(); });
// the native back button writes the pop back into `path` (origin-tagged).
```

Day reconciles the native stack to `path` (keep the common prefix, pop the rest, push the new
suffix; the same diff `NavigationStack`/React-Navigation do). The native containers:
[`UINavigationController`](https://developer.apple.com/documentation/uikit/uinavigationcontroller) (iOS), [`AdwNavigationView`](https://gnome.pages.gitlab.gnome.org/libadwaita/doc/main/class.NavigationView.html) (GTK; a pushed page carries an
[`AdwHeaderBar`](https://gnome.pages.gitlab.gnome.org/libadwaita/doc/main/class.HeaderBar.html) with the page's title, in which the view draws its back button, over a filling
cell that reports the content's size under the bar — the root page is the content alone),
Android back-stack, and a
top-page-only presentation on macOS [`NSSplitView`](https://developer.apple.com/documentation/appkit/nssplitview) / Qt [`QSplitter`](https://doc.qt.io/qt-6/qsplitter.html) in stack mode. The path is
data, so deep-linking is "parse the URL into a path and `set` it," and the stack is unit-testable
without the framework.

## List and detail

Use [`list_detail`](https://docs.rs/day-pieces/latest/day_pieces/fn.list_detail.html) inside
a tab, drawer destination or window. Keep an optional typed route in a binding. Set it to
open a detail or clear it to return to the list. Native Back also clears the selection.

```rust
let selected = Signal::new(None::<MessageId>);
let position = ScrollState::new();
list_detail(
    selected,
    move |_| inbox(selected, position),
    move |id, layout| conversation(*id, layout),
)
.empty(first_message_preview)
.list_width(334.)
.title(res::str::inbox())
```

Compact and medium windows push the detail by default. Expanded windows show both
panes. [`.split_when()`](https://docs.rs/day-pieces/latest/day_pieces/struct.ListDetail.html#method.split_when)
can choose another threshold. Each builder receives the current
[`DetailLayout`](https://docs.rs/day-pieces/latest/day_pieces/enum.DetailLayout.html).
A preview leaves the selection empty. Narrowing a preview returns to the list, while an
explicit selection stays open. Keep per-tab selections, drafts and
[scroll memory](scroll.md#return-to-the-same-place) above the builders.

UIKit uses a native split controller. Composed columns share the width equally unless you
set a preferred list width. They provide their own headings. A separating vertical hinge
takes priority over the preferred width and gap.

## Commands on the chrome

There is no `bar_action`. A command that belongs on the chrome rather than in the page is a
TOOLBAR ITEM declared on the piece it acts on ([docs/toolbars](toolbars.md)), and which bar it
rides follows from that:

```rust
nav(section)
    .toolbar(
        toolbar_button(id!(add), res::str::add())
            .icon(Symbol::Add)
            .action(add_item),
    ) // the list's
    .destination(|k| page(k).toolbar(share_button())) // the page's
```

[`Nav::toolbar`](https://docs.rs/day-pieces/latest/day_pieces/struct.Nav.html#method.toolbar) and [`NavStack::toolbar`](https://docs.rs/day-pieces/latest/day_pieces/struct.NavStack.html#method.toolbar) put items on that host's own chrome — the sidebar column
where the presentation has one, the root list when it has collapsed. Items declared on a
destination page ride the detail. Both leave the bar when what they act on leaves the screen, so
neither needs a scope to be spelled out.

The affordance that shows and hides the sidebar is the toolkit's, not the app's: a
[`nav(Sidebar)`](https://docs.rs/day-pieces/latest/day_pieces/fn.nav.html) supplies it, and [`.no_sidebar_toggle()`](https://docs.rs/day-pieces/latest/day_pieces/trait.NavBuilder.html#tymethod.no_sidebar_toggle) suppresses it.

## Items are values ([`item`](https://docs.rs/day-pieces/latest/day_pieces/fn.item.html), [`nav_items`](https://docs.rs/day-pieces/latest/day_pieces/fn.nav_items.html), [`.items`](https://docs.rs/day-pieces/latest/day_pieces/trait.NavBuilder.html#tymethod.items))

An item is a value: [`item(key, title)`](https://docs.rs/day-pieces/latest/day_pieces/fn.item.html) with its decorations chained onto it ([`.icon(..)`](https://docs.rs/day-pieces/latest/day_pieces/struct.NavItem.html#method.icon),
[`.badge(..)`](https://docs.rs/day-pieces/latest/day_pieces/struct.NavItem.html#method.badge), [`.icon_tint(..)`](https://docs.rs/day-pieces/latest/day_pieces/struct.NavItem.html#method.icon_tint), [`.immersive()`](https://docs.rs/day-pieces/latest/day_pieces/struct.NavItem.html#method.immersive), [`.page(build)`](https://docs.rs/day-pieces/latest/day_pieces/struct.NavItem.html#method.page)). [`.items(..)`](https://docs.rs/day-pieces/latest/day_pieces/trait.NavBuilder.html#tymethod.items) takes one item, a
tuple of them, an `Option<NavItem>` (an item a platform may not want, such as
[`prefs.nav_item(Section::Settings)`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.Prefs.html#method.nav_item)), a `Vec`, or a data-driven [`nav_items(..)`](https://docs.rs/day-pieces/latest/day_pieces/fn.nav_items.html) block, in any
mix; the final list is the declaration order. [`.item(key, title, build)`](https://docs.rs/day-pieces/latest/day_pieces/trait.NavBuilder.html#tymethod.item) stays as the shorthand
for [`items`](https://docs.rs/day-pieces/latest/day_pieces/fn.items.html)`(`[`item`](https://docs.rs/day-pieces/latest/day_pieces/fn.item.html)`(key, title)`[`.page`](https://docs.rs/day-pieces/latest/day_pieces/struct.NavItem.html#method.page)`(build))`.

The opened page's navigation bar shows the item's title. [`.page_title(..)`](https://docs.rs/day-pieces/latest/day_pieces/struct.NavItem.html#method.page_title) gives the bar a
different one when the row needs more words than the bar has room for: a row reading
"About Day Showcase" opens a page titled "About", the way the platforms' own apps title
their About screens. It works on static items and on the rows of a `nav_items` block, and a
localized page title follows a language switch like the row does.

```rust
nav(section)
    .items((
        item(Section::Home, res::str::home()).icon(res::images::home).page(home_page),
        item(Section::Inbox, res::str::inbox()).icon(res::images::inbox).badge(move || unread.get().to_string()).page(inbox_page),
        prefs.nav_item(Section::Settings).map(|i| i.icon(res::images::settings)),
    ))
```

Items can also come from a signal, so a sidebar or tab set grows and shrinks with your data (a
rooms list, open documents). [`nav_items(reader, map)`](https://docs.rs/day-pieces/latest/day_pieces/fn.nav_items.html) is the data-driven block; static items and
blocks mix, and an item without a [`.page`](https://docs.rs/day-pieces/latest/day_pieces/struct.NavItem.html#method.page) is built by [`.destination`](https://docs.rs/day-pieces/latest/day_pieces/trait.NavBuilder.html#tymethod.destination) (like [`nav_stack`](https://docs.rs/day-pieces/latest/day_pieces/fn.nav_stack.html)).

```rust
let tabs = Signal::new(vec!["general".to_string(), "random".to_string()]);
nav(current)
    .style(NavStyle::Tabs)
    .items(nav_items(move || tabs.get(), |k: &String| item(k.clone(), k.clone())))
    .destination(|k: &String| room_page(k))
```

The row set re-derives whenever a block's signal changes: rows are added/removed on the native
widget, and if the selected key disappears the selection resets (to `None` for an `Option` key).
For a filtered sidebar whose current document should remain open, use
[`.retain_selection_when(|key| record_still_exists(key))`](https://docs.rs/day-pieces/latest/day_pieces/trait.NavBuilder.html#tymethod.retain_selection_when). On item-list changes, a true result
keeps that destination and its state alive while the native sidebar has no highlighted row.
Returning false preserves the normal fallback for deleted records. Supply [`.destination`](https://docs.rs/day-pieces/latest/day_pieces/trait.NavBuilder.html#tymethod.destination)
for dynamic keys.
The same effect resolves every row title tracked, so a runtime `set_locale` retitles the native
rows in place, static [`.item`](https://docs.rs/day-pieces/latest/day_pieces/trait.NavBuilder.html#tymethod.item)s included.
[`NavItem::icon`](https://docs.rs/day-pieces/latest/day_pieces/struct.NavItem.html#method.icon) also accepts an owned absolute path for downloaded image files. AppKit and
UIKit preserve the colors of these file icons; bundled symbolic icons still use template
rendering and [`icon_tint`](https://docs.rs/day-pieces/latest/day_pieces/struct.NavItem.html#method.icon_tint). Cache a thumbnail locally and change its filename when its bytes
change so native image caches invalidate. A missing/unreadable file has no image, so apps
should supply their own bundled fallback until the download is ready.

[`item`](https://docs.rs/day-pieces/latest/day_pieces/fn.item.html)`(key, title)`[`.icon`](https://docs.rs/day-pieces/latest/day_pieces/struct.NavItem.html#method.icon)`(name)` is the row spec; [`.icon_tint(color)`](https://docs.rs/day-pieces/latest/day_pieces/struct.NavItem.html#method.icon_tint) recolors the row's glyph
([docs/vectors](vectors.md)), [`.context_menu(vec![…])`](https://docs.rs/day-pieces/latest/day_pieces/struct.NavItem.html#method.context_menu) attaches a per-row context menu ([docs/menus](menus.md)),
and [`.immersive()`](https://docs.rs/day-pieces/latest/day_pieces/struct.NavItem.html#method.immersive) on it marks that row's pushed page immersive-chrome, same as the static
form above.

[`.badge(text)`](https://docs.rs/day-pieces/latest/day_pieces/struct.NavItem.html#method.badge) is the row's count or status word, drawn in the platform's own badge slot: the
source-list count on AppKit, a dim count in the GTK row and on Qt and the web, a [`UITab`](https://developer.apple.com/documentation/uikit/uitab)'s badge
on iPadOS and in the tab bar, a Material badge on Android's bottom bar and rail and a trailing
count in its drawer. Empty text is no badge, so a count can return `""` at zero rather than
switching the badge off. A badge that ticks (or a title that changes language) updates that row in
place on every toolkit that can (`NavMenuPatch::Items::rows_changed`), without rebuilding the
bar or replaying its selection animation.

[`.badge_icon(name)`](https://docs.rs/day-pieces/latest/day_pieces/struct.NavItem.html#method.badge_icon) puts a glyph at the row's trailing edge, with [`.badge_tint(color)`](https://docs.rs/day-pieces/latest/day_pieces/struct.NavItem.html#method.badge_tint) for a
color that carries meaning (a starred page's yellow star). It shares the trailing slot with the
text [`.badge(…)`](https://docs.rs/day-pieces/latest/day_pieces/struct.NavItem.html#method.badge) and is drawn after it, so a row can show a count and a status at once:

```rust
item(section, title)
    .icon(res::vectors::nav_grid)
    .badge_icon(res::vectors::star)
    .badge_tint(AMBER)
```

Both are template glyphs, so an untinted one takes the toolkit's neutral row color and follows
the theme; a tinted one keeps its color because the color carries meaning. Every toolkit draws it:
the trailing slot of the AppKit cell, the GTK row box, a [`QStyledItemDelegate`](https://doc.qt.io/qt-6/qstyleditemdelegate.html) on Qt (a
[`QListWidgetItem`](https://doc.qt.io/qt-6/qlistwidgetitem.html) has only the leading icon slot), the `end` compound drawable on Android, the
composed [`NavigationViewItem.Content`](https://learn.microsoft.com/en-us/windows/windows-app-sdk/api/winrt/microsoft.ui.xaml.controls.navigationviewitem) on WinUI, between label and chevron on ArkUI, a masked
element on Web, and a trailing [`UIImageView`](https://developer.apple.com/documentation/uikit/uiimageview) on UIKit, which is also where the nav badge slot
first appeared on that toolkit. A nav host used as a self-contained widget inside a
page that already routes should call [`.local()`](https://docs.rs/day-pieces/latest/day_pieces/trait.NavBuilder.html#tymethod.local) so it does not add a segment to [`current_route`](https://docs.rs/day-pieces/latest/day_pieces/fn.current_route.html) or
intercept [`navigate`](https://docs.rs/day-pieces/latest/day_pieces/fn.navigate.html).

### Items and sections

**Section headers.** [`nav`](https://docs.rs/day-pieces/latest/day_pieces/fn.nav.html)`(…)`[`.section`](https://docs.rs/day-pieces/latest/day_pieces/trait.NavBuilder.html#tymethod.section)`(title, content)` puts a header over `content`, which is
anything [`.items`](https://docs.rs/day-pieces/latest/day_pieces/trait.NavBuilder.html#tymethod.items) takes: one item, a tuple, an `Option`, a [`nav_items`](https://docs.rs/day-pieces/latest/day_pieces/fn.nav_items.html) block, or a mix. The header
rides the first row of the content (the first row of a data-driven block, wherever the data
starts). [`item`](https://docs.rs/day-pieces/latest/day_pieces/fn.item.html)`(key, title)`[`.section`](https://docs.rs/day-pieces/latest/day_pieces/struct.NavItem.html#method.section)`(title)` opens a header from inside a data-driven mapper, which
is how a derived list keeps its groups under a search filter: attach the header to the first
surviving row of each group, and a group whose rows are all filtered out disappears with them. Headers are a grouping hint: a toolkit
without grouped rows (a tab strip, a plain phone list) shows one flat list, so a header is never
the only way a row is reachable, and a row's icon tint is the grouping signal that survives
there. AppKit draws them as source-list group rows (small, bold, secondary, pinned as their
group scrolls under them); the outline keys its rows by index, not by title, so a header may
share its text with an item ("Controls" over Controls) without the two collapsing into one row.
UIKit and Android draw them as their platforms' own list headings, scrolling with the group
they open: on iOS the heading of a `UICollectionLayoutListConfiguration` section, in the
inset-grouped appearance at a compact width (the phone's grouped table) and the sidebar
appearance at a regular width (the Settings sidebar), with the configuration's own default
header content and nothing of Day's painted over it; on Android Material's `NavigationView`
subheader for each group. Neither pins a heading over the rows below it, because neither
platform's own lists do. GTK draws them
in its list box's header slot. Qt, whose [`QListWidget`](https://doc.qt.io/qt-6/qlistwidget.html) has no header slot, draws each as a small
bold dimmed item of its own that takes no click, hover or selection, and Web as a heading
element between the rows. Windows adds a [`NavigationViewItemHeader`](https://learn.microsoft.com/en-us/windows/windows-app-sdk/api/winrt/microsoft.ui.xaml.controls.navigationviewitemheader) to the pane's items (a disabled
item in the plain `ListView` sidebar), collapsing them while the pane is a tab strip or an icon
rail, and HarmonyOS a secondary-colored title above the group's first row. These four translate
indices at the list, so a row keeps the index Day gave it however many headings sit above it.

```rust
nav(section)
    .section(res::str::smart_feeds(), (
        item("today", res::str::today()).icon(res::images::today).page(today_page),
        item("unread", res::str::unread_feed()).icon(res::images::unread).page(unread_page),
    ))
    .section(res::str::feeds(), nav_items(move || st.feeds.get(), |f| item(f.id, f.name)))
```

**Sections without a heading.** [`.group(content)`](https://docs.rs/day-pieces/latest/day_pieces/struct.Nav.html#method.group)
opens a section with no title, for a short run of rows that belong together and need no name
(Settings and Help at the foot of a menu, say). [`item(key, title).divider()`](https://docs.rs/day-pieces/latest/day_pieces/struct.NavItem.html#method.divider)
does the same from inside a data-driven mapper. The rows part from the ones above in the
platform's way: Android's `NavigationView` draws a divider where the group changes, and iOS starts
a new list section with no heading, the gap between two grouped sections.

```rust
nav(section)
    .items((inbox, archive))
    .group((
        item("settings", res::str::settings()).page(settings_page),
        item("help", res::str::help()).page(help_page),
    ))
```

**A data-driven item is a label + optional icon**: the native sidebar/tab row. It is not an
arbitrary rich row (an avatar + preview + badge); a master list that needs those is a [`list`](https://docs.rs/day-pieces/latest/day_pieces/fn.list.html), and
combining a rich master list with native master-detail push is a separate, not-yet-built feature.

**Toolkit support (2026-07):** dynamic add/remove/reselect renders on [`macos-appkit`](https://daybrite.dev/docs/reference/platforms/macos-appkit "toolkit:macos-appkit"), [`linux-gtk`](https://daybrite.dev/docs/reference/platforms/linux-gtk "toolkit:linux-gtk"),
[`linux-qt`](https://daybrite.dev/docs/reference/platforms/linux-qt "toolkit:linux-qt"), and [`web-dom`](https://daybrite.dev/docs/reference/platforms/web-dom "toolkit:web-dom") (and their host variants), verified in the showcase walkthrough. The
[`ios-uikit`](https://daybrite.dev/docs/reference/platforms/ios-uikit "toolkit:ios-uikit") sidebar and tab selection are wired; dynamic rendering on the UIKit/Android/ArkUI/WinUI
tab widgets is in progress (those toolkits ignore the item-set patch until then, so the initial set
still shows). The item logic is toolkit-independent and covered by
`mock_e2e::nav_data_driven_items_reconcile`.

### [iOS](https://daybrite.dev/docs/reference/platforms/ios-uikit "toolkit:ios-uikit") tabs

Tabs use [`UITabBarController`](https://developer.apple.com/documentation/uikit/uitabbarcontroller).
On [iOS](https://daybrite.dev/docs/reference/platforms/ios-uikit "toolkit:ios-uikit") 18 and later, [UIKit](https://daybrite.dev/docs/reference/platforms/ios-uikit "toolkit:ios-uikit") can adapt the tab bar into a sidebar; older versions use the
conventional tab bar. Section headings do not collapse destinations into tab groups.

Author tab icons at their intended display size. A bundled vector's declared dimensions
can affect its native tab image size; see [Vectors](/docs/reference/vectors).

### [iOS](https://daybrite.dev/docs/reference/platforms/ios-uikit "toolkit:ios-uikit") sidebar

The sidebar uses a [`UICollectionView`](https://developer.apple.com/documentation/uikit/uicollectionview)
list with [UIKit](https://daybrite.dev/docs/reference/platforms/ios-uikit "toolkit:ios-uikit")'s sidebar appearance and section headings. A page rooted in a scroll view
extends beneath translucent navigation bars, with UIKit adjusting its scroll insets. Other
content is laid out inside the safe area. Avoid adding a second safe-area inset around a
navigation host.

### [Android](https://daybrite.dev/docs/reference/platforms/android-material "toolkit:android-material") sidebar

The sidebar uses Material's
[`NavigationView`](https://developer.android.com/reference/com/google/android/material/navigation/NavigationView),
including its 56dp row metrics, selected indicator, section headings, and scrolling behavior.
Rows are recycled; row actions and context menus follow the current item. Where the rows sit,
docked or in a drawer, is described under [The navigation menu](#the-navigation-menu).

## Back interception ([`on_back`](https://docs.rs/day-pieces/latest/day_pieces/trait.NavStackBuilder.html#tymethod.on_back))

[`NavStack::on_back`](https://docs.rs/day-pieces/latest/day_pieces/struct.NavStack.html#method.on_back) intercepts the user's back affordance (a native gesture/button, or [`nav_back()`](https://docs.rs/day-pieces/latest/day_pieces/fn.nav_back.html))
to run a policy before the pop. It does not run for a programmatic `path.set` (a write is not a
back), matching Jetpack Compose's `BackHandler`.

```rust
let dirty = Signal::new(false);
nav_stack(path, home_view)
    .destination(|k| detail_view(k))
    .on_back(move |req| {
        if dirty.get() {
            // confirm asynchronously, then perform the deferred pop on "yes"
            day::task(async move {
                if confirm(res::str::discard_changes()).await {
                    dirty.set(false);
                    req.proceed(); // performs the pop the guard consumed
                }
            });
            BackResponse::Handled // consume this back
        } else {
            BackResponse::Proceed // normal pop
        }
    });
```

The guard returns `Proceed` (pop now) or `Handled` (consume; the pop does not happen). A `Handled`
guard may hold the `BackRequest` and call [`proceed()`](https://docs.rs/day-pieces/latest/day_pieces/struct.BackRequest.html#method.proceed) later: the unsaved-changes → confirm → leave
flow. [`proceed()`](https://docs.rs/day-pieces/latest/day_pieces/struct.BackRequest.html#method.proceed) performs exactly the pop `Proceed` would have.

While a guard is armed above the root, Day tells the toolkit to stop auto-popping on a native
gesture and route the back through Day instead (`NavPatch::GuardTop`). What that means per toolkit:

| toolkit | native-gesture arming while guarded |
|---|---|
| [iOS](https://daybrite.dev/docs/reference/platforms/ios-uikit "toolkit:ios-uikit") ([UIKit](https://daybrite.dev/docs/reference/platforms/ios-uikit "toolkit:ios-uikit")) | swipe disabled; the back **button** is vetoed via a [`UINavigationController`](https://developer.apple.com/documentation/uikit/uinavigationcontroller) subclass's `navigationBar:shouldPopItem:`, which emits the back to Day |
| [Android](https://daybrite.dev/docs/reference/platforms/android-material "toolkit:android-material") | a higher-priority [`OnBackPressedCallback`](https://developer.android.com/reference/androidx/activity/OnBackPressedCallback) routes the system/gesture back and the toolbar up-arrow to Day (the predictive-back preview is unavailable while armed) |
| [HarmonyOS](https://daybrite.dev/docs/reference/platforms/harmony-arkui "toolkit:harmony-arkui") ([ArkUI](https://daybrite.dev/docs/reference/platforms/harmony-arkui "toolkit:harmony-arkui")) | the top `NavDestination`'s `onBackPressed` consumes the native back and defers to Day |
| [GTK](https://daybrite.dev/docs/reference/platforms/linux-gtk "toolkit:linux-gtk") | the top [`AdwNavigationPage`](https://gnome.pages.gitlab.gnome.org/libadwaita/doc/main/class.NavigationPage.html) sets `can-pop = false` (swipe/Escape disabled; the app drives back through its own control, which is guarded) |
| [macOS](https://daybrite.dev/docs/reference/platforms/macos-appkit "toolkit:macos-appkit") / [Qt](https://daybrite.dev/docs/reference/platforms/linux-qt "toolkit:linux-qt") / [WinUI](https://daybrite.dev/docs/reference/platforms/windows-winui "toolkit:windows-winui") / web | no-op — the back button already routes through Day, so the guard runs with no native arming needed |

The guard's logic (intercept, defer, proceed, never-on-programmatic-write) is identical everywhere
and covered by `mock_e2e::nav_stack_on_back_guard_intercepts_and_defers`.

A nav host arms the same patch for a reason of its own: while a detail is open beside a composed
content list, so the platform's back closes the detail instead of popping the page that holds
both (see `detail_visible` below). The host counts the requests to arm it, so a guarded stack
merged into the host and an open detail never disarm each other.

## Handling the system Back ([`on_system_back`](https://docs.rs/day-pieces/latest/day_pieces/trait.Decorate.html#method.on_system_back))

[`on_system_back(enabled, handler)`](https://docs.rs/day-pieces/latest/day_pieces/trait.Decorate.html#method.on_system_back) is Jetpack Compose's `BackHandler(enabled) { … }`. While the
decorated subtree is mounted and `enabled` holds, a back that no navigation surface takes runs
`handler` instead of the platform's default. On a phone that default is leaving the app. A
browser is the usual case: with no Back button, as in Chrome on Android, the system back goes
back in the page's history while the tab can.

```rust
browser_window(browser).on_system_back(
    move || browser.current().is_some_and(|t| t.can_go_back()),
    move || {
        if let Some(t) = browser.current_untracked() {
            t.go_back();
        }
    },
)
```

`enabled` is a constant, a `Signal`, or a closure, and Day follows it as it changes.

**Order.** A back goes through the same layers everywhere:

1. a presented [`cover`](https://docs.rs/day-pieces/latest/day_pieces/fn.cover.html) closes (or the stack inside it pops first, as above);
2. a pushed page pops, a guarded stack's [`on_back`](https://docs.rs/day-pieces/latest/day_pieces/struct.NavStack.html#method.on_back) decides, a phone's section page returns to its list;
3. the app's handler runs, chosen among those that are enabled and on screen (a handler in a
   tab the bar is not showing is off screen): the one in the topmost cover, then the one nested
   most deeply in the piece tree, then the most recently mounted;
4. the platform's default.

Nesting is counted in pieces, not navigation hosts. A handler on a piece inside a column is
deeper than a handler on that column's sibling, so it wins even when the sibling mounted later.
Each page a navigation host shows adds its own levels, so a handler inside a page beats one
beside the host. Day reads the depth when a back arrives, so a page that has moved since it
mounted, such as a document tab in a window of its own, is ranked where it is now. Handlers at
the same depth go to the most recently mounted, as with Compose's `BackHandler`.

Day follows each handler's `enabled` and the selection of every tab around it. Selecting a tab
from code, by writing its selection or calling `navigate`, arms or releases the platform's back
in the same turn as a tap on the tab does.

A handler takes only the back that would otherwise have left the app, so it never competes with
navigation. A page's own "discard your changes?" policy belongs on [`NavStack::on_back`](https://docs.rs/day-pieces/latest/day_pieces/struct.NavStack.html#method.on_back), which
runs before the pop.

**Which backs reach it.** Day's rail, [`nav_back()`](https://docs.rs/day-pieces/latest/day_pieces/fn.nav_back.html), runs the handler when no surface pops, so
dayscript's `nav_back: {}` and an app's own Back control reach it on every toolkit. dayscript's
`nav_back: { native: true }` reaches it through the platform's back where the toolkit has one.
Day arms the platform's back ([`Toolkit::set_system_back`](https://docs.rs/day-spec/latest/day_spec/trait.Toolkit.html#method.set_system_back)) only while some mounted handler is
enabled, and releases it as soon as none is:

| toolkit | system back while a handler is enabled |
|---|---|
| [Android](https://daybrite.dev/docs/reference/platforms/android-material "toolkit:android-material") | an [`OnBackPressedCallback`](https://developer.android.com/reference/androidx/activity/OnBackPressedCallback) added first, in `DayActivity.onCreate`, sits beneath every other: a cover's, a nav host's guard and section back, and the `FragmentManager`'s. It is enabled only while a handler is, so a pushed page still pops with the predictive-back preview, and a back that would leave the app still shows the "back to home" preview whenever no handler wants it. Enabled, it passes the press to Day as `NavBack` on `WINDOW_NODE`, and the predictive preview does not show for that press. |
| [HarmonyOS](https://daybrite.dev/docs/reference/platforms/harmony-arkui "toolkit:harmony-arkui") ([ArkUI](https://daybrite.dev/docs/reference/platforms/harmony-arkui "toolkit:harmony-arkui")) | the entry page's `onBackPress`, reached once `Navigation` has nothing to pop and no cover is up, consumes the back and passes it to Day. `nav_back: { native: true }` reaches the handler the same way; [ArkUI](https://daybrite.dev/docs/reference/platforms/harmony-arkui "toolkit:harmony-arkui") has no call that presses the system back, so the native form does not pop a destination there. |
| [iOS](https://daybrite.dev/docs/reference/platforms/ios-uikit "toolkit:ios-uikit") / [macOS](https://daybrite.dev/docs/reference/platforms/macos-appkit "toolkit:macos-appkit") / [GTK](https://daybrite.dev/docs/reference/platforms/linux-gtk "toolkit:linux-gtk") / [Qt](https://daybrite.dev/docs/reference/platforms/linux-qt "toolkit:linux-qt") / [WinUI](https://daybrite.dev/docs/reference/platforms/windows-winui "toolkit:windows-winui") | no system back to take: the handler runs for [`nav_back()`](https://docs.rs/day-pieces/latest/day_pieces/fn.nav_back.html) and dayscript's `nav_back` |
| [web](https://daybrite.dev/docs/reference/platforms/web-dom "toolkit:web-dom") | the browser's Back is history-based and left to the browser; the handler runs for [`nav_back()`](https://docs.rs/day-pieces/latest/day_pieces/fn.nav_back.html) |

The precedence, the enabled toggling, and both dayscript forms are covered by
`mock_e2e::system_back_handler_runs_after_covers_and_pushed_pages`,
`mock_e2e::system_back_arming_follows_enabled`, the `system_back` tests in day-pieces
(selecting a tab from code, and ranking by nesting), and day-script's
`nav_back_steps_reach_the_system_back_handler`.

## Routes: the string-route adapter (deep links & dayscript)

Each mounted surface registers a small adapter over its own signal, so a string route can
address the whole tree. The grammar:

```text
route    = segment *( "/" segment ) [ "?" query ]     e.g.  mail/inbox/msg-42?hint=shared
segment  = a nav host/tabs item key, or a stack destination key
query    = name "=" value *( "&" name "=" value )     (params for the destination builders)
```

Reserved characters inside a segment or param value (`/ ? & = %`) are percent-encoded;
`day_core::nav::{`[`parse_route`](https://docs.rs/day-core/latest/day_core/fn.parse_route.html), [`encode_route`](https://docs.rs/day-core/latest/day_core/fn.encode_route.html)`}` do this for you. Two addressing modes:

- **A single key is relative**: [`navigate("inbox")`](https://docs.rs/day-pieces/latest/day_pieces/fn.navigate.html) reaches the innermost surface first and
  falls through outward. For a [`nav`](https://docs.rs/day-pieces/latest/day_pieces/fn.nav.html)/tabs it sets the active key; a [`nav_stack`](https://docs.rs/day-pieces/latest/day_pieces/fn.nav_stack.html) claims only
  `""` (pop to root), so sibling keys fall through to the enclosing surface. This is what a
  button deep inside a page wants: address the nearest thing that knows the key.
- **A `/`-separated path is absolute**: [`navigate("mail/inbox/msg-42")`](https://docs.rs/day-pieces/latest/day_pieces/fn.navigate.html) anchors at the
  outermost surface that knows the first segment, resets every surface inside the anchor to its
  root, then feeds the remaining segments inward. Segments for surfaces that only mount as the
  outer switch takes effect are queued and consumed as those surfaces register. One string
  reaches a stack three levels deep on a cold start. A stack consumes absolute segments
  unconditionally (its destinations are open-ended); the explicit path is the stack's state
  (set-semantics: navigating `mail/inbox` while `mail/inbox/msg-42` shows pops the detail,
  and switching back into a resident tab with a deeper path, `settings/privacy` after an
  earlier `settings/general`, first pops that tab's stack to its root).
- **A fallback answers what nothing mounted knows**: a piece that presents a destination
  outside the app's navigation registers with [`day_core::register_nav_fallback`](https://docs.rs/day-core/latest/day_core/fn.register_nav_fallback.html) instead of
  `register_nav`. Either form of route reaches it only after every mounted surface has refused
  the first segment, however early it registered, and an absolute path's remaining segments go
  to its own `enter`. The Settings cover on a phone is one: `settings/search` selects an app's
  own `settings` section when the app has one (built yet or not) and presents the cover only
  when it has none. A fallback contributes nothing to
  [`current_route()`](https://docs.rs/day-pieces/latest/day_pieces/fn.current_route.html).

**Params** ride the query string: [`route_param("hint")`](https://docs.rs/day-pieces/latest/day_pieces/fn.route_param.html) / [`route_params()`](https://docs.rs/day-pieces/latest/day_pieces/fn.route_params.html) inside a destination
builder return the values of the navigation being applied. They describe the navigation in
flight; a push you perform by writing the path signal directly carries its data in your own
state instead.

- [`nav_back()`](https://docs.rs/day-pieces/latest/day_pieces/fn.nav_back.html): pops the innermost visible surface, falling through when it is already at its
  root. Inactive resident tabs are skipped. A presented cover and its inner navigation take
  precedence over the covered window: Back pops its inner stack first, then dismisses the cover.
  On a
  sidebar with a content list, an open detail is the innermost layer, whether it is pushed over
  the list in a collapsed stack or shown beside it in a split: the call closes it
  (`detail_visible` := false), the same place the native back lands, and only a second call
  leaves the section.
- [`navigate("")`](https://docs.rs/day-pieces/latest/day_pieces/fn.navigate.html): the root of the innermost surface that has somewhere to go back to. A
  [`nav_stack`](https://docs.rs/day-pieces/latest/day_pieces/fn.nav_stack.html) pops to its first page. A collapsed sidebar shows its rows, and a detail pushed
  over the section's content list closes on the way (`detail_visible` := false), so one call
  reaches the rows from an open detail on every toolkit. Inside a tab the content list is the
  root of the tab's own stack, and the call stops there.
- [`current_route()`](https://docs.rs/day-pieces/latest/day_pieces/fn.current_route.html): the **full** path, every mounted surface's contribution from outermost to
  innermost (`"mail/inbox/msg-42"`). It round-trips through [`navigate`](https://docs.rs/day-pieces/latest/day_pieces/fn.navigate.html), so persisting the *whole*
  route by hand is two lines: save [`current_route()`](https://docs.rs/day-pieces/latest/day_pieces/fn.current_route.html) on the way out ([day-part-preferences](/docs/reference/prefs) works),
  [`navigate(&saved)`](https://docs.rs/day-pieces/latest/day_pieces/fn.navigate.html) after the first mount on the way back. For a single surface, [`.restore`](https://docs.rs/day-pieces/latest/day_pieces/trait.NavBuilder.html#tymethod.restore)
  (below) does the same without the plumbing. dayscript's `assert_route` compares against the same
  full path.
- Startup deep links (`DAY_DEEPLINK`) and warm links (`RouteRequested`) route the
  same way. On hosts with no process environment the platform entry records the launch route
  with [`day_core::set_launch_deeplink`](https://docs.rs/day-core/latest/day_core/fn.set_launch_deeplink.html) instead; Web seeds it from the page's URL hash
  ([docs/web](web.md)), so `…/#controls` opens on that section. The OS side (scheme registration,
  per-platform intake, and testing) is [docs/deep-links](deep-links.md).
- The URL stays live both ways on Web: day-core reports every route change to the toolkit
  ([`Toolkit::set_route`](https://docs.rs/day-spec/latest/day_spec/trait.Toolkit.html#method.set_route): the hash updates as you navigate, one history entry per step), and a
  hash change the app didn't write (browser back/forward, a hand-edited URL) arrives as
  `Event::RouteRequested` and navigates. Other toolkits inherit the no-op default.

Because each surface owns its own signal, a [`nav(Tabs)`](https://docs.rs/day-pieces/latest/day_pieces/fn.nav.html) or a [`nav_stack`](https://docs.rs/day-pieces/latest/day_pieces/fn.nav_stack.html) nests inside a
[`nav(Sidebar)`](https://docs.rs/day-pieces/latest/day_pieces/fn.nav.html) section with no extra wiring. There is no global navigation controller
to arbitrate, only this string adapter for addressing.

**Sibling one-of-N surfaces need [`.local()`](https://docs.rs/day-pieces/latest/day_pieces/trait.NavBuilder.html#tymethod.local).** Every routed surface contributes to the full
route, so *two* [`nav`](https://docs.rs/day-pieces/latest/day_pieces/fn.nav.html)/tabs at the **same level** (a filter tab strip beside a main tab bar)
both feed [`current_route()`](https://docs.rs/day-pieces/latest/day_pieces/fn.current_route.html): you get `section/mainKey/filterKey`, and [`navigate("filterKey")`](https://docs.rs/day-pieces/latest/day_pieces/fn.navigate.html) is
ambiguous. Mark all but the primary one [`.local()`](https://docs.rs/day-pieces/latest/day_pieces/trait.NavBuilder.html#tymethod.local); it then drives its own signal without touching
the route. Its descendant stacks, selectors, and covers also keep their history local. Their
native controls and bound state continue to work. App route links address the routed hierarchy.
A nav host nested one level *deeper* inside a routed section (a `Tabs` inside a `Sidebar`) is the
opposite case and should stay routed; that cascade is what nesting is for. In debug builds,
two routed one-of-N surfaces at the same level log a warning naming this fix.

**Ordering caveat**: relative dispatch and the full route walk the registry in mount order,
which equals nesting depth for a single active chain. Two *sibling* surfaces mounted at once
(two independent stacks visible in one window) are ordered by mount time, not focus. Prefer
absolute routes (or drive the signals directly) in such layouts.

`day lint` cross-checks literal [`navigate("…")`](https://docs.rs/day-pieces/latest/day_pieces/fn.navigate.html) calls and dayscript `navigate:`/`assert_route:`
routes against the declared keys in your sources ([`.item("key", …)`](https://docs.rs/day-pieces/latest/day_pieces/trait.NavBuilder.html#tymethod.item) and [`item("key", …)`](https://docs.rs/day-pieces/latest/day_pieces/fn.item.html) call
sites, the literals in the first argument of [`nav_items(…)`](https://docs.rs/day-pieces/latest/day_pieces/fn.nav_items.html), as in
[`nav_items(|| vec![String::from("settings")], …)`](https://docs.rs/day-pieces/latest/day_pieces/fn.nav_items.html), and `routes! { … => "key" }` blocks): a route whose first segment nothing declares is reported
(`day::lint::unknown-route`) rather than failing silently at runtime.

## Restoring state across launches ([`.restore`](https://docs.rs/day-pieces/latest/day_pieces/trait.NavBuilder.html#tymethod.restore))

When you want a surface to reopen where the user left it, mark it with [`.restore(key)`](https://docs.rs/day-pieces/latest/day_pieces/trait.NavBuilder.html#tymethod.restore)
instead of wiring [`current_route()`](https://docs.rs/day-pieces/latest/day_pieces/fn.current_route.html) by hand:

```rust
nav(section).restore("nav.section")   // reopens on the last-viewed section
nav_stack(path, home).restore("mail.path")     // rebuilds the pushed path
```

The selected key (or the stack's `/`-joined path) is saved under `key` on every change and read
back at build. A pending launch deep link **wins**: a `DAY_DEEPLINK` (or a [`set_launch_deeplink`](https://docs.rs/day-core/latest/day_core/fn.set_launch_deeplink.html)
hint) routes one turn after mount, so [`.restore`](https://docs.rs/day-pieces/latest/day_pieces/trait.NavBuilder.html#tymethod.restore) steps aside and the link decides where the app
opens. A saved value that no longer fits (a nav host key whose item is gone, a stack segment that
no longer parses) is ignored rather than restoring a broken state.

[`.restore`](https://docs.rs/day-pieces/latest/day_pieces/trait.NavBuilder.html#tymethod.restore) reads and writes through the app's preferences: [`day::launch`](https://docs.rs/day-app/latest/day/fn.launch.html) installs
[`day::prefs::install_nav_store()`](https://docs.rs/day-app/latest/day/prefs/fn.install_nav_store.html) before the UI mounts unless the app installed a store of its
own with [`day_core::set_nav_store`](https://docs.rs/day-core/latest/day_core/fn.set_nav_store.html) first (or turned off the `day-app` crate's `prefs` feature).

The prefs store is disk-backed, so restore also survives an **[Android](https://daybrite.dev/docs/reference/platforms/android-material "toolkit:android-material") process death**: the OS
reclaims a backgrounded app and rebuilds it on return, and the value is still on disk. With no
store installed, [`.restore`](https://docs.rs/day-pieces/latest/day_pieces/trait.NavBuilder.html#tymethod.restore) is a silent no-op, so the same code compiles and runs on a target
where you don't want persistence: the Showcase installs the store on web only, where a reload is
routine, and starts fresh on native. To back [`.restore`](https://docs.rs/day-pieces/latest/day_pieces/trait.NavBuilder.html#tymethod.restore) with your own storage, implement
`day_core::NavStore` and hand it to [`day_core::set_nav_store`](https://docs.rs/day-core/latest/day_core/fn.set_nav_store.html).

## Typed routes

Route keys are data, and strings are their wire format. The `Route` trait carries the
two-way mapping:

```rust
pub trait Route: Clone + PartialEq + 'static {
    fn key(&self) -> String;                  // typed value → path segment
    fn from_key(key: &str) -> Option<Self>;   // path segment → typed value
    fn title(&self) -> String { self.key() }  // native nav-bar title (defaults to the key)
}
```

[`title()`](https://docs.rs/day-pieces/latest/day_pieces/trait.NavBuilder.html#tymethod.title) is the label a [stack](#nav_stack-pushpop-with-a-value-path) shows in the native navigation bar
for a pushed page. It defaults to the wire `key`, so override it to display a name when the key
is not presentable (e.g. a route that carries only an id can look the name up from your data).
The stack tracks [`title()`](https://docs.rs/day-pieces/latest/day_pieces/trait.NavBuilder.html#tymethod.title) separately from route equality. A route can read reactive metadata
and change its native header after a load without replacing the page. A merged stack only
updates the header while it owns the top page.

`String` implements it (the untyped baseline: every segment parses), and for plain enums the
`routes!` macro writes both sides:

```rust
day::routes! {
    pub enum Section { Home => "home", Stack => "stack" }
}

let section = Signal::new(None::<Section>); // None = the collapsed mobile list
nav(section)
    .item(Section::Home, res::str::home(), home_page) // compile-checked, no raw keys
    .item(Section::Stack, res::str::stack(), stack_page)
```

A sidebar [`nav`](https://docs.rs/day-pieces/latest/day_pieces/fn.nav.html) keys on `Option<Section>` (`None` ↔ `""`, the no-selection list state);
tabs always have a selection, so they key on the bare enum ([`Signal::new(Tab::One)`](https://docs.rs/day-reactive/latest/day_reactive/struct.Signal.html#method.new)). Blanket
impls cover both: `Option<R>` is a `Route` whenever `R` is, and [`.item`](https://docs.rs/day-pieces/latest/day_pieces/trait.NavBuilder.html#tymethod.item) takes the bare variant
either way.

**Variants carry data**: this is where typed routes improve on string encoding. Implement
`Route` by hand and put the payload in the variant:

```rust
enum Drill { Depth(u32), Item { id: u32 } }        // "3" ↔ Depth(3), "item-42" ↔ Item{id:42}

let path = Signal::new(Vec::<Drill>::new());
nav_stack(path, root).destination(|d: &Drill| match d {
    Drill::Depth(n)    => level_page(*n),          // parsed, not string-split
    Drill::Item { id } => item_page(*id),
})
// push: path.update(|p| p.push(Drill::Item { id: 42 }));
```

The destination builder receives the parsed value; encode/decode lives in exactly one place
(the `Route` impl). A typed stack also **validates** absolute routes: a segment `from_key`
rejects is refused (the navigation stops there) instead of pushing an unparsed key; a `String`
stack keeps its open-ended accept-anything behavior.

Typed absolute paths compose with [`route(…)`](https://docs.rs/day-pieces/latest/day_pieces/fn.route.html), and [`navigate_to`](https://docs.rs/day-pieces/latest/day_pieces/fn.navigate_to.html) is the typed relative form:

```rust
navigate_to(&Section::Home); // ≙ navigate("home")
route(&Section::Stack)
    .then(&Drill::Item { id: 42 })
    .param("hint", "linked")
    .navigate(); // ≙ navigate("stack/item-42?hint=linked")
nav_link_to(
    res::str::open_42(),
    route(&Section::Stack).then(&Drill::Item { id: 42 }),
)
```

Everything downstream is unchanged: [`current_route()`](https://docs.rs/day-pieces/latest/day_pieces/fn.current_route.html) still returns the encoded string (which
is what you persist), deep links and dayscript still speak segments, and the two layers meet
only at `key`/`from_key`. Mixed trees are fine: a typed nav host over a `String` stack, or
vice versa.

## Composition

On HarmonyOS, each realized stack owns an ArkTS `Navigation`/`NavPathStack` in
`DayNavigation.ets`, embedded at that stack's position in the Day tree through a
`BuilderNode`. Its root and pushed pages occupy separate `NodeContent` slots and
receive their actual content bounds, excluding native title bars. The window
itself mounts the Day tree and the full-window cover layer; it does not wrap all
tabs in a shared Navigation. This follows Harmony's component-level
[Navigation model](https://gitee.com/openharmony/docs/blob/f013f0d3312a247aac9c4eb1e6f29d636eafbeed/en/application-dev/ui/arkts-navigation-navigation.md).

Titles, search, guarded Back and pop acknowledgments are addressed to their owning
host. Switching tabs hides a resident stack without popping it. Late callbacks
from a disposed host cannot mutate a sibling stack. The bottom tab bar remains
composed from ArkUI nodes, with its highlight updated together with selection.
The [emulator regression fixture](../crates/day-toolkit-arkui/tests/navigation/README.md)
checks independent histories, hidden pushes, guarded Back and host reconstruction.

Resident tab pages also own their native frames. A page joining a tab host after
its initial layout receives a deferred report of the current page area, excluding
the tab bar. Day's initial full-host fallback must never overwrite that frame:
otherwise a nested scroll view thinks the area behind the tab bar is visible and
stops scrolling before its last control can be seen. The fixture also checks
native scroll bounds with wrapping and dynamically changing content.

Before this ownership fix, Harmony had one window-global navigation stack: the
last realized stack could name and control unrelated tabs. This affected
multi-host compositions such as Stanza's Library/Catalogs/Settings layout, rather
than implying that every single-stack Harmony app was broken.

To reproduce the Mail.app or Files.app navigation pattern, nest the containers:

```rust
nav(section)
    .style(NavStyle::Sidebar)
    .item("library", res::str::library(), || {
        nav_stack(lib_path, library_root).destination(detail)
    })
```

The sidebar selection drives which section shows; the selected section is itself a [`nav_stack`](https://docs.rs/day-pieces/latest/day_pieces/fn.nav_stack.html) that
drills down. Each surface owns its signal.

**Nested stacks share one native container on mobile.** When the enclosing host presents as a
push stack (a phone, or any window too narrow for two panes; see
[size classes](size-classes.md)), a [`nav_stack`](https://docs.rs/day-pieces/latest/day_pieces/fn.nav_stack.html) built inside one of its pages does **not** mint a second native
navigation controller; it pushes its own pages onto the enclosing host, so the whole chain
(list → section → drill-down) is one native stack with a single back button. The inner [`nav_stack`](https://docs.rs/day-pieces/latest/day_pieces/fn.nav_stack.html)
keeps its own path signal and route registration (so [`current_route()`](https://docs.rs/day-pieces/latest/day_pieces/fn.current_route.html), deep links, and
[`nav_back()`](https://docs.rs/day-pieces/latest/day_pieces/fn.nav_back.html) fall-through are unchanged); only the native container is shared. Where the
enclosing host presents as split panes a nested [`nav_stack`](https://docs.rs/day-pieces/latest/day_pieces/fn.nav_stack.html) is *not* merged; it renders in the
detail pane with its own back-header, which matches the desktop idiom. When the window crosses a
breakpoint and the host re-presents, the page holding the stack is rebuilt for the new shape:
merged when the host stacks, with its own header when it splits. The stack's path survives the
rebuild, so the page the user was on comes back on top ([size classes](size-classes.md#preserving-page-state)). A resident container
([`nav(Tabs)`](https://docs.rs/day-pieces/latest/day_pieces/fn.nav.html)) is a merge barrier: a [`nav_stack`](https://docs.rs/day-pieces/latest/day_pieces/fn.nav_stack.html) inside a tab keeps its own host.

## Split or stacked

A [`nav(Sidebar)`](https://docs.rs/day-pieces/latest/day_pieces/fn.nav.html) shows its list beside the selected page in a wide window and pushes the
page over the list in a narrow one. That follows the window, not the platform: it is resolved
from the window's size class and re-resolved whenever the window crosses a breakpoint, so one
[`nav`](https://docs.rs/day-pieces/latest/day_pieces/fn.nav.html) is right on a desktop, a tablet, and a phone. [`.presentation(…)`](https://docs.rs/day-pieces/latest/day_pieces/trait.NavBuilder.html#tymethod.presentation) pins it where the
content only works one way. [docs/size-classes](size-classes.md) is normative; it covers the
breakpoints, what survives a re-presentation, and which toolkits morph today.

## The content list (three panes)

> Native pane on macos-appkit (a real `contentList`
> [`NSSplitViewItem`](https://developer.apple.com/documentation/appkit/nssplitviewitem)), on Qt (the middle pane of the navigation [`QSplitter`](https://doc.qt.io/qt-6/qsplitter.html)) and
> ios-uikit ([`UISplitViewController`](https://developer.apple.com/documentation/uikit/uisplitviewcontroller) triple-column, merging into the stack at compact width);
> composed by the nav host everywhere else, including the mock.
> `Cap::NavContentList` carries the three-way answer. Since 2026-08 the composed compact flow
> is push navigation: a list-backed tab is a nested navigation controller, not a swap.

> [!IMPORTANT]
> A tab bar has nowhere to place the list as a column (on [`ios-uikit`](https://daybrite.dev/docs/reference/platforms/ios-uikit "toolkit:ios-uikit") a `Pane::List` page
> handed to a `.tabSidebar` controller becomes a stray tab), so a host presenting as tabs is
> never given the native pane. The nav host composes the flow instead, and with
> `detail_visible` the list-backed tab is a navigation controller of its own: the list at the
> tab's root under its own bar and title, the detail pushed over it with a native back. So an
> `Automatic` nav host declares the pane freely; a phone gets all three layers either way
> (the sections, the list, and the detail).

[`.content_list`](https://docs.rs/day-pieces/latest/day_pieces/trait.NavBuilder.html#tymethod.content_list)`(`[`ContentList::new`](https://docs.rs/day-pieces/latest/day_pieces/struct.ContentList.html#method.new)`(build))` gives a nav host the Mail shape: sidebar, content
list, detail (mailboxes, message list, message). The list is built once and stays resident for
the host's life; its content follows the app's own signals (the sidebar selection scoping it,
the row chosen from it), so switching sections re-scopes it without a rebuild. The pane's
configuration is one `ContentList` value with its own builders:

```rust
nav(section).style(NavStyle::Sidebar)
    .content_list(
        ContentList::new(timeline_pane)              // the middle column, built once
            .width(400.0)                            // preferred; drag limits are the backend's
            .only_for(|k| k != "settings")           // full-page sections collapse the pane
            .detail_visible(reader_open)             // the compact push gate, two-way
            .detail_title(move || open_title.get()), // the detail layer's bar, live
    )
    .items(…)
    .destination(…)                                  // the detail only; the list is not in here
```

- **Where the pane lands** is `Cap::NavContentList`'s answer. `Native` (macos-appkit, Qt,
  GTK): a real pane at every presentation, with a draggable divider on each side; a narrow
  window collapses the sidebar and keeps the list, as a narrow Mail.app does. On Qt the pane is
  the middle of the same three-pane [`QSplitter`](https://doc.qt.io/qt-6/qsplitter.html) the sidebar lives in, hidden on a host that
  declared no list, so pane indices and the back header never move; on GTK it is the start
  child of the inner of the host's two nested [`GtkPaned`](https://docs.gtk.org/gtk4/class.Paned.html)s, hidden the same way (since 2026-09;
  the toolkit notes below have the shape). `Emulated` (ios-uikit): a real
  column while expanded that merges into the navigation stack when the host collapses. A
  [`UISplitViewController`](https://developer.apple.com/documentation/uikit/uisplitviewcontroller) fixes its column count at creation, never shows the primary without
  the supplementary, and drops a controller re-mounted in another of its columns, so a
  destination without a list gets a double-column host and one with a list a triple-column
  host: a change between the two on a wide window rebuilds the host with fresh column
  controllers and moves the pages across, which is what SwiftUI does when a
  `NavigationSplitView` changes column count. Day's handle for the host is a container the
  split's view fills, so the rebuild never touches the tree. `Unsupported` (everything else): the nav host
  composes the list beside each list-backed destination. An adaptive Android menu host pairs
  the panes from 600dp of page width. Other composed layouts require the list's preferred
  width plus 200pt for the detail. Narrower pages use the gated push flow.
- **Adaptive mobile sidebars** give the list and detail the available space first. On iPad
  the sidebar button or edge gesture temporarily moves the pair aside. Android opens its
  navigation drawer. Choosing a row dismisses the sidebar, even when you choose the current
  row. UIKit still merges the columns into one stack at compact width.
  The sidebar docks when the host can fit a 320-point sidebar, the requested list width
  (clamped to 220–560 points) and 360 points for the detail. For example, a 400-point list
  docks the sidebar at 1,080 points. In a 768-point window the list gets 320 points and
  the detail gets 448. The list takes at most five twelfths of the available pair, subject
  to its minimum width and any separating hinge. Resizing keeps the selected destination.
- **[`ContentList::detail_visible`](https://docs.rs/day-pieces/latest/day_pieces/struct.ContentList.html#method.detail_visible) is the compact flow's gate**, two-way like every binding. Wide layouts
  never gate on it (the detail pane is always on screen, showing the app's empty state until a
  row is chosen), but a back still treats it as the open layer: while it is `true` beside the
  list, the back closes the detail (writes `false`) and only the next back leaves the section,
  so clear what the pane shows when the signal goes `false`. Where the list is composed into
  the destination's page, a platform back (Android's, HarmonyOS's) would pop that page, list
  and detail together, so the host arms `NavPatch::GuardTop` while a detail is open side by
  side and closes it through Day instead. Stacked, the content list is the top of the stack
  until the app writes `true` (a row was opened); the detail pushes then, and the platform's
  back writes `false` on the way
  out. Leaving the section while the detail is pushed writes `false` as well, whether a route
  to the root or your own code cleared the selection: the detail went with its section, and
  the section opens on its list the next time. A detail beside its list is a pane that stays,
  so there the signal is yours to clear. In a chrome presentation (a tab bar, a rail) the same flow runs inside the tab: the
  destination's page is a nested navigation host (a [`UINavigationController`](https://developer.apple.com/documentation/uikit/uinavigationcontroller) in the tab, a
  Material toolbar over the fragment back stack), so the tab gets a navigation bar, a title,
  and a native back, and the nav host's bar actions ride that bar (a tabs chrome otherwise
  draws none). Without `detail_visible` a stacked host behaves classically (the detail pushes
  on selection).
- **[`ContentList::detail_for(selection)`](https://docs.rs/day-pieces/latest/day_pieces/struct.ContentList.html#method.detail_for)** is `detail_visible` for a list whose selection is the
  detail's subject: it takes a `Binding<Option<T>>` and reads `true` while it holds a value.
  Writing `Some` opens the detail; the back's `false` writes `None`, which clears the selection
  too, so one signal serves the list ([`List::selection`](https://docs.rs/day-pieces/latest/day_pieces/struct.List.html#method.selection), [docs/list](list.md)), the detail
  and the gate. The `day new` starter uses it this way.
- **[`ContentList::detail_title`](https://docs.rs/day-pieces/latest/day_pieces/struct.ContentList.html#method.detail_title)** names the detail layer's navigation bar: the pushed editor on a phone,
  the detail page's bar wherever the toolkit titles one. Reactive like every title: a closure
  reading your own state retitles the live bar (`NavPatch::Title`) as that state changes, so
  the bar can carry the open item's name. Unset, the detail layer keeps its destination's
  title.
- **[`ContentList::only_for`](https://docs.rs/day-pieces/latest/day_pieces/struct.ContentList.html#method.only_for)** collapses the pane per destination (`NavPatch::ListVisible`): a
  settings page takes the whole detail area, and selecting a list-backed section brings the
  pane back.
- A host with a content list joins the split's default-selection rule at every presentation:
  the pane needs a selection to scope itself to, so a collapsed host opens on the list rather
  than on bare sidebar rows.
- The native resident pane (`Native`, and `Emulated` while expanded) is a merge barrier like a
  chrome page: a [`nav_stack`](https://docs.rs/day-pieces/latest/day_pieces/fn.nav_stack.html) inside it keeps its own container, with the desktop back header above
  its pages. The composed compact flow is the opposite: there the list is the root page of a
  push stack (the tab's own navigation controller, or the enclosing host's), so a [`nav_stack`](https://docs.rs/day-pieces/latest/day_pieces/fn.nav_stack.html) inside
  it merges, and a drill-down from the list (a category, then its stations) is real pushes with
  the native back, with the gated detail pushed on top of whatever the stack pushed.

Keyboard: pair the list's content with [`.focusable()`](https://docs.rs/day-pieces/latest/day_pieces/struct.DocumentTabs.html#method.focusable) + [`.focused(sig)`](https://docs.rs/day-pieces/latest/day_pieces/struct.DocumentTabs.html#method.focused) + [`.on_key(…)`](https://docs.rs/day-pieces/latest/day_pieces/struct.DocumentTabs.html#method.on_key)
([docs/focus](focus.md)) so the arrows walk the selection, and a `scroll_target` signal
(`ScrollTarget::Id`) to keep the selected row in view.

## Toolkit notes

Platform guidance: [Apple: navigation and search](https://developer.apple.com/design/human-interface-guidelines/navigation-and-search); [Windows: navigation design](https://learn.microsoft.com/en-us/windows/apps/design/basics/navigation-basics).

- **[GTK](https://daybrite.dev/docs/reference/platforms/linux-gtk "toolkit:linux-gtk")** adopts libadwaita throughout (`adw::Application` loads the Adwaita stylesheet). The
  window is an [`AdwApplicationWindow`](https://gnome.pages.gitlab.gnome.org/libadwaita/doc/main/class.ApplicationWindow.html) whose content is an [`AdwToolbarView`](https://gnome.pages.gitlab.gnome.org/libadwaita/doc/main/class.ToolbarView.html) (an [`AdwHeaderBar`](https://gnome.pages.gitlab.gnome.org/libadwaita/doc/main/class.HeaderBar.html)
  supplies the title, window controls, and drag; Day's content sits below it). Navigation:
  `Sidebar` → two nested [`GtkPaned`](https://docs.gtk.org/gtk4/class.Paned.html)s — sidebar | (list | detail) — with a user-draggable
  divider on each side, the AppKit [`NSSplitView`](https://developer.apple.com/documentation/appkit/nssplitview) shape; [`nav_stack`](https://docs.rs/day-pieces/latest/day_pieces/fn.nav_stack.html) → [`AdwNavigationView`](https://gnome.pages.gitlab.gnome.org/libadwaita/doc/main/class.NavigationView.html)
  (push/pop + back gesture; its `popped` signal writes native back into the path). A split
  pane's page (a [`GtkFixed`](https://docs.gtk.org/gtk4/class.Fixed.html)) sits in a filling `DayCell` — day-toolkit-gtk's custom container, which
  asks GTK for no size and hands its child the whole allocation — so a page's Day-laid frame
  never becomes a pane's GTK minimum; each cell carries its pane's honest minimum as its size
  request instead (`NAV_SIDEBAR_MIN_W`, `NAV_LIST_MIN_W`, and 200pt for the detail), no pane
  may shrink below it, and the divider stops there (the maximums are clamped on the position
  notify). Each pane cell reports its page's size from its own `size_allocate`, before it
  allocates the page, and day-core dispatches the report at once when its tree is free — so the
  page is re-laid inside the same GTK layout pass and follows a divider drag live, as AppKit's
  `setFrameSize:` report does. (Reporting from an idle after the position notify, as the first
  paned version did, trailed the divider by a frame or more.)
  The sidebar folds the way an AppKit split item does: when the window has no room for it
  beside the other panes' minimums it collapses, and it comes back at its last width once
  there is room again (24pt of slack keeps a resize on the threshold from flapping); the
  toolbar's sidebar toggle hides it independently, and a toggled-off sidebar stays off. The
  inner paned exists on every host, list or not — with no list page, or one collapsed by
  [`ContentList::only_for`](https://docs.rs/day-pieces/latest/day_pieces/struct.ContentList.html#method.only_for), GTK gives the detail the whole inner allocation and draws no handle — so
  the widget shape never changes under live pages. A stack page's [`GtkFixed`](https://docs.gtk.org/gtk4/class.Fixed.html) is wrapped in an
  [`AdwNavigationPage`](https://gnome.pages.gitlab.gnome.org/libadwaita/doc/main/class.NavigationPage.html). Tabs use an [`AdwViewStack`](https://gnome.pages.gitlab.gnome.org/libadwaita/doc/main/class.ViewStack.html) with a `.linked` toggle switcher; dialogs use
  [`AdwAlertDialog`](https://gnome.pages.gitlab.gnome.org/libadwaita/doc/main/class.AlertDialog.html) ([docs/dialogs](dialogs.md)).
  **Decision (2026-09): [`AdwOverlaySplitView`](https://gnome.pages.gitlab.gnome.org/libadwaita/doc/main/class.OverlaySplitView.html) is gone from this toolkit, with no flag to bring
  it back.** libadwaita pins sidebar widths by design (the GNOME HIG has no draggable
  sidebars), so the Adw split could never give Day's desktop apps the adjustable columns
  AppKit and Qt have, and its pane sizing — a min == max sidebar, a content pane whose minimum
  was its own Day frame — fought every relayout (the issue #19 reveal jump, the External-policy
  scroll windows it took to break minimum propagation). What the Adw split supplied that the
  paned does not — a slide on the sidebar toggle, and the adaptive `collapsed` breakpoint — is
  either not wanted (dayscript screenshots the instant a toggle returns) or done by the fold
  above. `DAY_GTK_SPLIT`, which used to select the paned, is no longer read.
> [!NOTE]
> **The [macOS](https://daybrite.dev/docs/reference/platforms/macos-appkit "toolkit:macos-appkit") sidebar does not survive an offscreen screenshot** (2026-08). `Sidebar` now hands
> its pane to a sidebar [`NSSplitViewItem`](https://developer.apple.com/documentation/appkit/nssplitviewitem), so [AppKit](https://daybrite.dev/docs/reference/platforms/macos-appkit "toolkit:macos-appkit") supplies the material (on macOS 26 a
> `NSContainerConcentricGlassEffectView` floating glass panel). That material samples what is
> behind the window, and the dayscript screenshot path renders the window offscreen
> (`cacheDisplayInRect`), where there is nothing to sample: the sidebar comes out a flat white
> block while the detail pane captures correctly. The window on screen is right; only the
> capture is wrong. This is the same trade the old inset-styled outline avoided by refusing
> material altogether, and it is why the gallery's macOS sidebar shots need a window-server
> capture rather than an offscreen one.

- **[macOS](https://daybrite.dev/docs/reference/platforms/macos-appkit "toolkit:macos-appkit") [`NSSplitView`](https://developer.apple.com/documentation/appkit/nssplitview) / [Qt](https://daybrite.dev/docs/reference/platforms/linux-qt "toolkit:linux-qt") [`QSplitter`](https://doc.qt.io/qt-6/qsplitter.html)** honor the resolved presentation: `Split` shows both panes; a
  [`nav_stack`](https://docs.rs/day-pieces/latest/day_pieces/fn.nav_stack.html) collapses the empty sidebar and stacks every page (top visible) in the detail pane,
  with a **back header** (chevron + centered title, hidden at the root) above the pages;
  desktop has no system back affordance, so a pushed page carries its own way out. The button
  emits the same `NavBack` event mobile back does, writing the pop into the path signal.
- **[Android](https://daybrite.dev/docs/reference/platforms/android-material "toolkit:android-material")** hosts each page in an androidx **Fragment** that retains its Day-owned view
  (the react-native-screens pattern: the FragmentManager owns when a page shows, Day owns
  what it shows). An adaptive host keeps its current section outside fragment history,
  matching Android’s [two-pane navigation guidance](https://developer.android.com/develop/ui/views/layout/twopane).
  Compact section Back clears the selector and explicitly closes the sliding pane; wide
  section changes replace the current content without accumulating history. Free pane
  dragging is locked so pane visibility cannot diverge from selection. Toolbar chrome uses
  the same conservative stacked default as the model before native measurement, then follows
  the settled presentation after every layout pass (even with unchanged outer bounds).
  Compact destinations and tiled nested pages expose a localized Up button. Only the tiled
  base section omits it, because its root list is already visible alongside it.
  A nested push is a `replace()` back-stack transaction carrying `MaterialSharedAxis`
  transitions. Each page view is a transition group, so the push and pop move the page as
  one view: left to the framework's default, the transition animates the page's leaf views
  individually, and Day's layout of those views in the frames after the push (and a native
  row's re-bind) cancelled the animators, so a page of settings rows appeared with no motion
  while a page of plain labels happened to fade. When one turn queues several pushes and
  pops on a host, only the last plays its transition and the ones before it land at once.
  A transaction that lands before the previous transition's first frame cancels it, and
  AndroidX Fragment 1.9.1 then leaves the leaving page's operation unfinished for about
  half a second; a system Back in that window threw `IllegalStateException` from
  `SpecialEffectsController.completeBack`. This gets the whole back behavior from the
  platform:
  `OnBackPressedDispatcher` dispatches hardware/gesture back on every API level, the
  FragmentManager **seeks the pop transition live under the predictive back gesture** on API
  34+ (progress, cancel, commit), and its back callback is enabled only while the back stack
  is non-empty, so the system's predictive back-to-home animation stays available at the
  root (apps opt in with `android:enableOnBackInvokedCallback="true"`; the scaffold does).
  Native pops are reported after fragment transactions settle as
  `NavBack { already_popped: true }`. Acknowledgements are tied to the removed page,
  consumed by either an answering `Popped` patch or page removal; owners that omit
  `Popped` cannot leave a stale counter that skips a later pop. Compact section Back
  uses an explicit [`OnBackPressedCallback`](https://developer.android.com/reference/androidx/activity/OnBackPressedCallback), not fragment history; it does not have a
  seekable fragment predictive animation. Nested pages retain fragment predictive Back.
  Rust-initiated pops run `popBackStack`. When testing on Android 13/14 (API 33/34), the system gates
  predictive-back animation behind Developer options → "Predictive back animations"
  (`adb shell settings put global enable_back_animation 1`), and gesture navigation must be
  active; Android 15+ enables it by default.
- **Mobile** presents the host as a native stack for both `Sidebar` (collapsed) and [`nav_stack`](https://docs.rs/day-pieces/latest/day_pieces/fn.nav_stack.html). A
  [`nav_stack`](https://docs.rs/day-pieces/latest/day_pieces/fn.nav_stack.html) nested inside such a host's page merges into it (one [`UINavigationController`](https://developer.apple.com/documentation/uikit/uinavigationcontroller) /
  `DayNavHost`, one back button) rather than nesting a second controller; see Composition. No
  toolkit change is involved: the shared host receives NAV_PAGE pushes/pops from both the outer
  surface and the inner stack identically to a single-surface stack.

## Standard symbols as icons

An item's [`.icon(..)`](https://docs.rs/day-pieces/latest/day_pieces/struct.NavItem.html#method.icon) takes an image name: a glyph from `resource/vectors/`, a file from
`resource/images/`, or a standard [`Symbol`](https://docs.rs/day-spec/latest/day_spec/enum.Symbol.html). A symbol names what the icon means, and each
toolkit draws its platform's own glyph for it:

```rust
item(Section::Settings, res::str::settings()).icon(Symbol::Settings)
```

| Toolkit | Draws |
| --- | --- |
| UIKit, AppKit | The SF Symbol, so the row matches the system's weight, size and tint |
| Material | The Material Symbol Day ships as the drawable `day_symbol_<name>` |
| GTK, Qt, web | Day's own outline of the symbol |
| WinUI, ArkUI | Nothing yet: the row shows its title alone |

A symbol becomes the image name `day_symbol_<name>` (`Symbol::ZoomIn` is `day_symbol_zoom_in`),
so it works wherever an image name does, such as a list item's icon or
[`image(..)`](https://docs.rs/day-pieces/latest/day_pieces/fn.image.html). An app that ships its own art under one of those names keeps
its own art on the toolkits that load icons from files.

Use a symbol where one fits, and a vector of your own for what only your app has. The set is
small: the commands and places most apps share ([Toolbars: icons](toolbars.md#icons)).

## Progress over sidebar icons

[`nav`](https://docs.rs/day-pieces/latest/day_pieces/fn.nav.html)`(selection)`[`.icon_progress`](https://docs.rs/day-pieces/latest/day_pieces/trait.NavBuilder.html#tymethod.icon_progress)`(move || active`[`.get`](https://docs.rs/day-reactive/latest/day_reactive/struct.Signal.html#method.get)`())` accepts a reactive closure returning
`Vec<(K, Option<f64>)>`: active route keys with `None` for indeterminate activity or
`Some(fraction)` for progress from zero to one. Omit a key when its work finishes. Invalid
fractions become indeterminate and finite fractions clamp to the valid range.

This binding is independent of [`.items`](https://docs.rs/day-pieces/latest/day_pieces/trait.NavBuilder.html#tymethod.items): it emits `NavMenuPatch::IconProgress` without
rebuilding the rows, loading their icons again, changing selection or requesting layout.
Changes to the row set re-map route keys to current indexes, so filtering and reordering
cannot move progress onto another item. A row revision also reapplies unchanged progress
after native rows are recreated. The binding is owned by the navigation scope.

AppKit and UIKit render a small, muted circular overlay over the existing leading icon.
An indeterminate quarter ring rotates in Core Animation; a known fraction fills the ring.
The background softens the icon beneath it. No Rust animation timer or canvas redraw loop
runs. Only changed visible cells receive updates, and newly displayed/reused cells receive
the stored state. Completion removes the layer/view and its animation. Text, badges and row
geometry stay unchanged. Other toolkits currently ignore this optional decoration.

## A spinner in the badge slot

[`nav`](https://docs.rs/day-pieces/latest/day_pieces/fn.nav.html)`(selection)`[`.badge_spinner`](https://docs.rs/day-pieces/latest/day_pieces/trait.NavBuilder.html#tymethod.badge_spinner)`(move || active`[`.get`](https://docs.rs/day-reactive/latest/day_reactive/struct.Signal.html#method.get)`())` accepts a reactive closure returning
`Vec<K>`: the route keys of the rows whose work is running. Each of those rows shows the
platform's small spinner where its badge stands, and shows the badge again when its key is
omitted. Use it when the badge is what the work will change: a feed's unread count while the
feed is fetched, an account's follower count while the account is read.

Like [`.icon_progress`](https://docs.rs/day-pieces/latest/day_pieces/trait.NavBuilder.html#tymethod.icon_progress), this binding is independent of [`.items`](https://docs.rs/day-pieces/latest/day_pieces/trait.NavBuilder.html#tymethod.items): it emits `NavMenuPatch::BadgeSpinner`
with the active row indexes and leaves the rows as they are. A change to the row set maps the
keys to their current indexes again, and a key with no row is dropped.

AppKit puts a small [`NSProgressIndicator`](https://developer.apple.com/documentation/appkit/nsprogressindicator) in the row's trailing accessories, ahead of a
status glyph, and UIKit puts a [`UIActivityIndicatorView`](https://developer.apple.com/documentation/uikit/uiactivityindicatorview) in the cell's trailing accessories.
The row's title ends before the spinner, as it does before a badge, and a row with no badge
shows the spinner too. On a selected AppKit row the spinner draws white on the accent fill in
both themes. A composed sidebar (collapsible sections, emulated reorder) draws the
[`spinner`](https://docs.rs/day-pieces/latest/day_pieces/fn.spinner.html) piece in the same place. The other native sidebars keep showing the badge.

## Activating a sidebar row

[`.on_activate`](https://docs.rs/day-pieces/latest/day_pieces/trait.NavBuilder.html#tymethod.on_activate)`(|key| …)` runs when a row is activated, which is more than selecting it:
a double-click on a desktop sidebar, the way Mail opens a mailbox in its own window. The
handler receives the row's route key, and the first click has already selected the row. A
double-click on a section header or on the empty area below the rows runs nothing.

At the toolkit boundary this is `Event::ListActivated(index)` from the `NAV_MENU` node, the
event a list sends for its rows ([list.md](list.md)). AppKit sends it from the outline view's
double action. The other toolkits do not send it yet, so keep the same command in the row's
context menu.

## Reordering sidebar destinations

Use [`.reorder_items(|key| is_movable(key), |moved, target| persist_move(moved, target))`](https://docs.rs/day-pieces/latest/day_pieces/trait.NavBuilder.html#tymethod.reorder_items) to
make contiguous runs of destinations draggable. Static headers and ineligible rows form
boundaries that no drop can cross. `target` names the row whose position the moved row takes,
in the pre-removal order. Keep the eligibility callback pure and persist changes in the commit
callback. `Cap::NavReorder` says how a toolkit does it:

- **Native** (AppKit, UIKit, Android): the sidebar stays the toolkit's own and drags its own
  rows. A row that cannot move does not lift.
  - AppKit: the source-list outline drags the rows in its own drag pipeline, with the gap
    Finder's sidebar shows, and a drop past the end of the run lands at that end. The sidebar
    keeps every native trait, the system Sidebar icon size among them.
  - UIKit: the sidebar list takes UIKit's drag and drop. A long press lifts a row, the list
    opens a gap under the finger, and the row settles into it. A row with a context menu still
    opens the menu when the press is held. UIKit owns the gap, so a place outside the row's run
    takes no drop.
  - Android: Material's NavigationView keeps its rows. A long press lifts a row onto a raised
    surface, the rows between part to show where it will land, and the row settles there. A
    long press on a row with a menu opens the menu as before, and the row drags when the finger
    moves on without leaving the screen, the way a home-screen icon does. A drop past the end
    of the run lands at that end.
- **Emulated** (GTK, Qt, WinUI, web, ArkUI): Day stands a reorderable list in for the sidebar,
  with long-press dragging on touch platforms.

A reorderable sidebar is addressable as `nav-reorder-list` for dayscript `reorder` steps either
way, and its indices include fixed section-header rows. A native one also answers to
`nav-menu`, so a `select` step written for a fixed sidebar keeps working when the app declares
reordering. The stand-in list's rows are also addressable as `sidebar:item:<key>` and
`sidebar:header:<id>`; a native sidebar's rows are not Day elements, so a script reaches them
through the sidebar itself (`select`, `reorder`). Tabs and rails remain fixed. Without the
option, the existing native sidebar widget is unchanged.

The three native sidebars place a drop by one set of rules, `day_spec::nav_drag`, so a run's
edges and a section's limits are the same on each.

### Moving rows between sections

[`.regroup_items(drag, dropped)`](https://docs.rs/day-pieces/latest/day_pieces/trait.NavBuilder.html#tymethod.regroup_items) lets a row cross section headers as well, so a reader can
drag a feed from one collection's section into another's. `drag` returns a
[`NavDrag`](https://docs.rs/day-pieces/latest/day_pieces/enum.NavDrag.html) for each row, and Day asks again whenever the rows change:

- `NavDrag::Reorder` rows move within their section and into other sections.
- `NavDrag::Regroup` rows move only into other sections. Use it when a section keeps the app's
  sorted order, so a drop inside it would be undone by the next sort.
- `NavDrag::Fixed` rows don't drag, and their section takes no drops.

A section takes a drop only when every row in it is `Reorder` or `Regroup`. Rows above the first
header form one unnamed section. `dropped` receives a
[`NavDrop`](https://docs.rs/day-pieces/latest/day_pieces/struct.NavDrop.html): the moved key, the destination's `section_id` (`None` for a section
declared without one and for the unnamed section), and `before`, the key the row now sits before
(`None` at the section's end). Day reports `before` for a sorted destination too; ignore it there
and insert at the sorted position. A drop back where the row started reports nothing. Apply the
move to the app's data; the sidebar then shows the new rows.

```rust
nav(selected)
    .items(nav_items(move || feed_rows(), |row| {
        let item = item(row.key.clone(), row.title.clone());
        if row.first_in_collection {
            item.section_id(format!("collection:{}", row.collection), row.collection_title.clone())
        } else {
            item
        }
    }))
    .regroup_items(
        |key| if is_feed(key) { NavDrag::Regroup } else { NavDrag::Fixed },
        move |drop| store.move_feed(drop.moved, drop.section, drop.before),
    )
```

`reorder_items` and `regroup_items` are alternatives. A nav that declares both keeps the one
declared last. `Cap::NavReorder` decides the path here too:

- **Native** (AppKit): the source-list outline offers the gaps of every section that takes a drop,
  with Finder's gap look. It offers no gap in a section that holds a fixed row, none above the
  first header unless rows sit there, and none in a sorted row's own section. A gap belongs to the
  nearest header above it, so the gap just above a header ends the previous section. A drop onto a
  header lands in that section's first gap. The outline reports the drop as
  `Event::NavRegroup { from, section, before }` in item indices, and the nav checks it against
  the rules above before it calls `dropped`.
- **Native** (UIKit): the list offers the same sections. UIKit names the row under the finger,
  so a row carried onto another takes that row's place. In the space under a section's last
  row, where UIKit names no row, the drop lands at that section's end. The list reports the
  same event.
- **Native** (Android): the rows part at the same gaps. The gap above a header ends the section
  before it, and the gap under a header starts that header's section. The sidebar reports the
  same event.
- **Emulated** (GTK, Qt, WinUI, web, ArkUI): the stand-in list lets a row cross header rows, and
  its guard applies the same rules.

A dayscript `reorder` step drives both paths with the same display rows, headers counted. The row
at `from` ends up at index `to`, as in any list reorder, and its section is the nearest header
above that place. Moving a row down onto a header row lands it as that section's first row;
moving it up onto a header row lands it at the end of the section above. A step the rules deny
fails, as a denied reorder does.

## Collapsible sidebar sections

Give each group a stable, unlocalized identity with [`.section_id("owner:daybrite", title,
content)`](https://docs.rs/day-pieces/latest/day_pieces/trait.NavBuilder.html#tymethod.section_id) on a `Nav`, or [`.section_id(id, title)`](https://docs.rs/day-pieces/latest/day_pieces/trait.NavBuilder.html#tymethod.section_id) on a dynamic `NavItem`. Collapsible headings
are one `Sections` value: [`.sections`](https://docs.rs/day-pieces/latest/day_pieces/trait.NavBuilder.html#tymethod.sections)`(`[`Sections::collapsible`](https://docs.rs/day-pieces/latest/day_pieces/struct.Sections.html#method.collapsible)`(collapsed))` takes the set of closed
groups as a `Signal<HashSet<String>>` or any other binding; absent IDs default to expanded.
Retain IDs for temporarily filtered-out groups. Heading identity is independent of the title
and first child; unkeyed [`.section(title)`](https://docs.rs/day-pieces/latest/day_pieces/trait.NavBuilder.html#tymethod.section) falls back to the first route and should not be used
for persistent dynamic groups. A collapsed group never removes its destinations from route
resolution or changes the selected detail page.

[`Sections::collapsible`](https://docs.rs/day-pieces/latest/day_pieces/struct.Sections.html#method.collapsible)`(set)`[`.on_change`](https://docs.rs/day-pieces/latest/day_pieces/struct.Sections.html#method.on_change)`(|id, expanded| ...)` runs after a user/script disclosure
changes state, with no callback echo when the app restores or writes the signal. Apps can
persist the signal in their preference store, scoped to an account where appropriate.
[`Sections::restored(key)`](https://docs.rs/day-pieces/latest/day_pieces/struct.Sections.html#method.restored) provides the same behavior through the installed `NavStore`, encoding
sorted IDs as length-prefixed records; it tolerates malformed saved data and uses a scope-owned
binding. [`.on_change`](https://docs.rs/day-pieces/latest/day_pieces/struct.Sections.html#method.on_change) chains onto either form.
Day-Hub saves groups per GitHub account; Day-Showcase saves stable group IDs in preferences.

The sidebar uses a two-level tree. AppKit retains genuine floating source-list group headers
and system disclosure controls; UIKit, GTK, Qt, WinUI and Android use their native tree/group
controls. DOM and ArkUI use composed disclosure. Tabs and rails do not gain disclosure.
When both options are supplied, collapsible sections take precedence over [`reorder_items`](https://docs.rs/day-pieces/latest/day_pieces/trait.NavBuilder.html#tymethod.reorder_items) and [`regroup_items`](https://docs.rs/day-pieces/latest/day_pieces/trait.NavBuilder.html#tymethod.regroup_items);
reordering and collapsing in the same sidebar is not currently supported. Apps such as
Day-News retain reordering until that combination is implemented.
