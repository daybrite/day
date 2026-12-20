---
title: "Size classes"
description: "Compact to expanded: how day re-presents navigation when the window crosses a size-class boundary."
---

<!--
Copyright © The Daybrite Project
SPDX-License-Identifier: CC-BY-SA-4.0
-->

# Size classes and re-presenting navigation

The space available to an app changes as windows resize, devices rotate, or another app shares the
screen. Size classes group those changes into layout choices, such as showing related panes together
or one at a time.

Day resolves navigation layout from the window’s **size class** and updates it when the class
changes. A [`nav`](https://docs.rs/day-pieces/latest/day_pieces/fn.nav.html) in a wide window shows
its list beside the selected page; in a narrow window, it shows the list and then opens the selected
page over it.

## The breakpoints

`SizeClass` buckets a window's size in points. The numbers are Android's window size classes, used
verbatim on every toolkit:

| `WidthClass` | points | typically |
|---|---|---|
| `Compact` | `< 600` | phone portrait |
| `Medium` | `600–839` | tablet portrait, a narrow desktop window |
| `Expanded` | `840–1199` | tablet landscape, a typical desktop window |
| `Large` | `1200–1599` | a large desktop window |
| `ExtraLarge` | `≥ 1600` | maximized on a big display |

| `HeightClass` | points | typically |
|---|---|---|
| `Compact` | `< 480` | phone landscape |
| `Medium` | `480–899` | phone portrait, tablet landscape |
| `Expanded` | `≥ 900` | tablet portrait, most desktop [windows](https://daybrite.dev/docs/reference/platforms/windows-winui "toolkit:windows-winui") |

One table across every toolkit means one answer: a 700pt window is `Medium` on a Mac, in a
browser, and on a tablet, so an app that lays out from the class gets the same layout at the same
size everywhere. Apple publishes two buckets rather than five; those map onto this table instead
of replacing it, with `Compact` the compact one and everything wider regular.

Apps read the class with [`day::size_class()`](https://docs.rs/day-app/latest/day/fn.size_class.html). The read is tracked, so a piece that lays out from
it rebuilds when the window crosses a breakpoint. It answers `None` on a toolkit that reports no
window geometry.

```rust
let two_up = day::size_class().is_some_and(|c| c.width >= WidthClass::Expanded);
```

## Window scope

The class belongs to a **window**. One process can show two windows in different classes at the
same moment (a narrow window beside a wide one, iPadOS Stage Manager, Android split-screen), and
an app keyed off a single global would lay the second window out for the first one's size. The
signal is keyed by window root, alongside the safe-area insets, and both scope the way toolbars do
(`day_core::toolbar`): a read during a window's content build means *that* window.

The value is derived in day-core from `Event::WindowResized`, which every toolkit already emits.
A toolkit reports geometry and never a class, which keeps the breakpoint table in day-core alone.

The soft keyboard does not change the class. Android, UIKit and ArkUI shrink the content area
while the keyboard is up ([keyboard avoidance](focus.md#mobile-keyboards)), and on a landscape
tablet that leaves less than 480 points, but the window is still a tablet, as it is to UIKit's
trait collection. Each of those toolkits calls
[`day_core::note_keyboard_overlap`](https://docs.rs/day-core/latest/day_core/fn.note_keyboard_overlap.html)
with the keyboard's height just before it reports the shrunken size, and day-core adds that
height back before bucketing. Without it, a layout keyed off the class swaps while the user
types, and the swap can rebuild the field that raised the keyboard.

## Adaptive navigation

A [`nav`](https://docs.rs/day-pieces/latest/day_pieces/fn.nav.html) presents as `Split` (list beside detail), `Stack` (one page at a time,
back-navigable), `Tabs` (the rows as a tab bar) or `Rail` (the rows as a narrow strip). Left alone
it resolves that automatically:

```rust
nav(section)                       // automatic: follows the window
nav(section).presentation(NavPresentation::Split)   // pinned
```

Resolution answers four questions in order:

1. Did the app pin one? If so, that one, clamped to something the toolkit can draw.
2. Can this toolkit draw split panes at all (`Cap::NavSplit`)? If not, it stays single-pane.
3. Which style is it? `Tabs` is a tab bar at every size; `Sidebar` is the `Split` ↔ `Stack`
   presentation.
4. `Automatic` walks the full ladder: `Split` when expanded, `Rail` at medium, and when compact
   either `Tabs` or `Stack`; `Cap::NavTabsAdaptive` decides which, because growing a tab bar
   from a narrowed window is idiomatic on the phones and the web and is not on any desktop
   ([docs/navigation](navigation.md)).

Pin one when the content only works one way, such as a settings sidebar whose detail is
meaningless on its own or a wizard that has to stay a stack. A pin is still a preference: a
toolkit with no split container stacks whatever it is asked for.

### Preserving page state

When the class crosses a breakpoint the host is **re-presented**: `NavPatch::Presentation` tells
the toolkit to rebuild its own chrome and re-home the pages it already has. No page is torn down
and rebuilt, because a rebuild would drop every scroll offset, text selection, and focused
field, and would restart any animation in flight.

One page is the exception: a page holding a [`nav_stack`](https://docs.rs/day-pieces/latest/day_pieces/fn.nav_stack.html). That stack was built for the
presentation it met ([docs/navigation](navigation.md)): beside a split it has its own header in the detail pane, and
under a stack it merges into the host's. Kept across the morph, the first would sit under the
host's bar as a second bar and back button, and the second would leave its pages in the wrong
column. So that page alone is rebuilt for the new presentation. The stack's path is app state
and survives, so its pushed pages come back on top; what the rebuilt pages held themselves
(scroll offsets, a field's focus) does not.

Re-homing works because a page's `Pane` is a fact about the model rather than about the
current drawing. A nav host's list page is `Pane::Sidebar` whether the host is split or stacked; the
presentation decides only where the pane lands:

| pane | `Split` | `Stack` | `Tabs` | `Rail` |
|---|---|---|---|---|
| `Sidebar` | its own splitter pane | the root of the stack | not drawn; the rows are the tab bar | not drawn; the rows are the rail |
| `Detail` | the detail pane | pushed above the root | the tab's content area | the content beside the rail |

`Tabs` and `Rail` differ only in where the rows are drawn, which is why they share a code path in
the pieces layer and in every toolkit: both hide the sidebar page and render its rows as chrome.

Selection is carried across, with one asymmetry:

- **Narrowing** keeps the selection. The detail becomes the top of the stack, which is
  where the user already was.
- **Widening** with nothing selected picks the first item, because a split presentation has no
  way to draw an empty detail pane. This is the same rule the initial build uses.

## Per-toolkit support

`Cap::NavRepresent` says whether a toolkit re-presents a live host. It gates more than the patch:
on `Unsupported`, presentation resolves from `Cap::NavSplit` alone and the window's size never
enters into it. A toolkit that cannot change its presentation must not have it decided by
something that changes underneath, or a window launched narrow would be stuck stacked with no way
back.

| toolkit | `NavSplit` | `NavRepresent` | notes |
|---|---|---|---|
| [web-dom](https://daybrite.dev/docs/reference/platforms/web-dom "toolkit:web-dom") | ✅ | ✅ | the shim rebuilds chrome; page elements move between containers intact |
| [macos-appkit](https://daybrite.dev/docs/reference/platforms/macos-appkit "toolkit:macos-appkit") | ✅ | ✅ | one [`NSSplitViewController`](https://developer.apple.com/documentation/appkit/nssplitviewcontroller) either way — a stack is that split with its sidebar item collapsed |
| [linux-qt](https://daybrite.dev/docs/reference/platforms/linux-qt "toolkit:linux-qt") / [macos-qt](https://daybrite.dev/docs/reference/platforms "toolkit:macos-qt") | ✅ | ✅ | one [`QSplitter`](https://doc.qt.io/qt-6/qsplitter.html) either way, back header installed in both |
| [linux-gtk](https://daybrite.dev/docs/reference/platforms/linux-gtk "toolkit:linux-gtk") | ✅ | — | see below |
| [windows-winui](https://daybrite.dev/docs/reference/platforms/windows-winui "toolkit:windows-winui") | ✅ | — | a [`NavigationView`](https://learn.microsoft.com/en-us/windows/windows-app-sdk/api/winrt/microsoft.ui.xaml.controls.navigationview) owns its own `PaneDisplayMode`; re-presenting means driving that rather than re-homing pages |
| [ios-uikit](https://daybrite.dev/docs/reference/platforms/ios-uikit "toolkit:ios-uikit") | ✅ | **observed** | [`UISplitViewController`](https://developer.apple.com/documentation/uikit/uisplitviewcontroller), both columns navigation controllers. An expand leaves pages pushed while collapsed in the primary column; Day moves them back to the secondary before reporting the change |
| [android-material](https://daybrite.dev/docs/reference/platforms/android-material "toolkit:android-material") | ✅ | **observed** | a menu host, `DayNavHost` over a [`DrawerLayout`](https://developer.android.com/reference/androidx/drawerlayout/widget/DrawerLayout): a destination is always shown, and its rows dock from 840dp on ordinary pages or when all three columns fit on content-list pages. At narrower widths the rows appear in a modal drawer ([docs/navigation](navigation.md#the-navigation-menu)) |
| [harmony-arkui](https://daybrite.dev/docs/reference/platforms/harmony-arkui "toolkit:harmony-arkui") | ✅ | **observed** | [ArkUI](https://daybrite.dev/docs/reference/platforms/harmony-arkui "toolkit:harmony-arkui") `Navigation` in `NavigationMode.Auto`: the nav bar (the rows) tiles beside the content where `navBarWidth` + `minContentWidth` fit, stacks otherwise; `onNavigationModeChange` reports which, through `navModeChanged`. A literal `Stack` host (a nested [`nav_stack`](https://docs.rs/day-pieces/latest/day_pieces/fn.nav_stack.html)) runs `NavigationMode.Stack` |

[GTK](https://daybrite.dev/docs/reference/platforms/linux-gtk "toolkit:linux-gtk") is the odd one out among the desktops. Everywhere else both presentations are the same
container with different chrome, so a morph re-homes pages inside a host Day already holds. On
GTK they are different widgets (nested [`GtkPaned`](https://docs.gtk.org/gtk4/class.Paned.html)s for the split, [`AdwNavigationView`](https://gnome.pages.gitlab.gnome.org/libadwaita/doc/main/class.NavigationView.html) for the
stack), and Day holds the host handle, so it cannot be swapped underneath. The route there is
a stack presentation re-homing the split's pages under the same host, which is a restructure
of a working toolkit rather than an addition to it. What a narrowing GTK window does get is
the AppKit-style fold ([docs/navigation](navigation.md), toolkit notes): the sidebar
collapses when the window has no room for it beside the other panes' minimums, and returns
when there is room again — the presentation stays `Split` throughout.

> [!NOTE]
> The mobile toolkits run the **opposite** policy from the desktop ones; `NavRepresent = Emulated`
> records that. Their platforms ship adaptive containers that already do this
> morph natively, with the right animation and the right gesture: [`UISplitViewController`](https://developer.apple.com/documentation/uikit/uisplitviewcontroller) collapses
> and expands on its own as a Pro Max iPhone rotates between compact and regular width, and
> Android's menu host docks or hides its rows as its own width crosses 840dp. Day observes and reconciles;
> it never pushes a presentation at them, because that would be a second copy of the state racing
> the platform's animation.

This policy determines one lowering rule: an `Emulated` toolkit's adaptive host is lowered
with `presentation: Split` (meaning "build the adaptive container") even when the window is compact at
build time, because the container collapses itself. `Stack` in `NavProps` is thereby literal: it
marks a host that is a stack at *every* size (a pinned request, or the nested [`nav_stack()`](https://docs.rs/day-pieces/latest/day_pieces/fn.nav_stack.html) piece
under a split host), and the toolkit realizes it as a plain navigation controller.

## Mobile [windows](https://daybrite.dev/docs/reference/platforms/windows-winui "toolkit:windows-winui")

Mobile apps can run in resizable [windows](https://daybrite.dev/docs/reference/platforms/windows-winui "toolkit:windows-winui"), split-screen layouts, and rotated or folded devices.
Use the app window's available size rather than its device name or physical screen size.

### [Android](https://daybrite.dev/docs/reference/platforms/android-material "toolkit:android-material"): survive the resize

Entering split-screen, or dragging a desktop-windowing edge across a size bucket, changes
`screenLayout` and `smallestScreenSize`. An activity that has not claimed those in
`android:configChanges` is **destroyed and recreated**. Day survives that (a recreation re-mounts
the tree, the path a theme switch takes on purpose: [settings](settings.md), "Appearance on
[Android](https://daybrite.dev/docs/reference/platforms/android-material "toolkit:android-material")"), but a resize is not a reason to rebuild the app, so the scaffold's manifest claims them,
`day lint` fails a manifest that does not (`day::lint::android-not-resizable`), and the resize
reaches Day as a window resize with everything still in place.

The `<layout>` element carries the window's minimum and its desktop-windowing default, and
`PROPERTY_SUPPORTS_MULTI_INSTANCE_SYSTEM_UI` (API 35+) lets the system UI offer a second
window for an app that supports one. `resizeableActivity` is not declared, because it already
defaults to true at `targetSdk` 24+ and API 36 ignores it.

### [iOS](https://daybrite.dev/docs/reference/platforms/ios-uikit "toolkit:ios-uikit"): measure the scene, not the screen

[`UIScreen`](https://developer.apple.com/documentation/uikit/uiscreen)'s bounds are the display. A scene has not filled the display since iPad multitasking,
and on [iPadOS](https://daybrite.dev/docs/reference/platforms/ios-uikit "toolkit:ios-uikit") 26 it usually does not even at launch. Measured on an iPad Pro 13-inch, a Day app
opens into a **635×1376pt window on a 1032×1376pt screen**. Sizing the window from the screen made
the first size class wrong by 397 points, so a nav host resolved a three-column split for a window
that had room for two and then corrected itself once the first layout pass ran.

day-toolkit-uikit takes its launch geometry from the scene's own coordinate space
(`effectiveGeometry.coordinateSpace` on [iOS](https://daybrite.dev/docs/reference/platforms/ios-uikit "toolkit:ios-uikit") 26+, the direct property below it; the same value either
way). `DayHolderView` reports every later change against **its own scene**, which matters as soon as
there are two [windows](https://daybrite.dev/docs/reference/platforms/windows-winui "toolkit:windows-winui"): reporting a secondary's geometry against the primary re-framed the wrong
window's root view and re-bucketed the wrong window's class.

### Declaring a minimum size

One declaration serves both layers. [Android](https://daybrite.dev/docs/reference/platforms/android-material "toolkit:android-material") reads it from the manifest at build time and [iOS](https://daybrite.dev/docs/reference/platforms/ios-uikit "toolkit:ios-uikit") at
run time:

```toml
[window]
width = 960          # also the desktop-windowing default size
height = 640
min_width = 320
min_height = 400
```

`day build` writes the `<layout>` element's attributes and the [iOS](https://daybrite.dev/docs/reference/platforms/ios-uikit "toolkit:ios-uikit") `Info.plist` keys day-toolkit-uikit
reads back for [`UIWindowScene.sizeRestrictions`](https://developer.apple.com/documentation/uikit/uiwindowscene). An app that sets `WindowOptions.min_size` in Rust
still wins over both. On iOS the minimum is a **preference the system satisfies on a best-effort
basis**; laying out sensibly at whatever size arrives is still the app's job.

### What still works on an older OS

Nothing here raises a floor. [Android](https://daybrite.dev/docs/reference/platforms/android-material "toolkit:android-material")'s `minSdk` stays 24 and everything used is API 24+ except the
multi-instance `<property>` (API 35+, and older platforms skip unknown tags). [iOS](https://daybrite.dev/docs/reference/platforms/ios-uikit "toolkit:ios-uikit") deploys to 15.0
and needs no gated API on the critical path, because the class comes from geometry rather than from
[UIKit](https://daybrite.dev/docs/reference/platforms/ios-uikit "toolkit:ios-uikit") traits: the scene's coordinate space reads the same from iOS 15 to iOS 27. The one API
newer than the floor ([`UITabBarController.mode`](https://developer.apple.com/documentation/uikit/uitabbarcontroller), annotated `ios(18.0)`) is guarded on
`respondsToSelector:` rather than on a version number, which is the fact the call depends
on. It responds on iOS 15.5 and 17.5 as well; gating it on the version instead made
those releases *worse*, because the resolver's fallback lowers a different host shape.

## Folds

A foldable phone held open has a fold or hinge across its screen. [`day::fold()`](https://docs.rs/day-app/latest/day/fn.fold.html)
says where it lies in the current window, or answers `None` where no fold crosses the window: a
device without one, the outer screen of a foldable, a window beside the hinge in split screen. The
read is tracked like [`size_class()`](https://docs.rs/day-app/latest/day/fn.size_class.html), so a piece that reads it lays out again as the device opens,
folds, or changes posture.

| [`Fold`](https://docs.rs/day-spec/latest/day_spec/struct.Fold.html) field | Meaning |
| --- | --- |
| `bounds` | Where the fold lies, in points in the window's content coordinates, never mirrored. A seamless fold is a line with no width; a hinge between two screens is as wide as the gap. |
| `window` | The size of the window content `bounds` is measured in. |
| `vertical` | The fold runs top to bottom, as on a book-style device held open, rather than across, as on a flip phone or a device held like a laptop. |
| `posture` | `FoldPosture::Flat`, or `HalfOpened` while the device is part way open. |
| `separating` | The fold divides the window into two areas that content belongs in separately: always while half open, and whenever a hinge hides part of the window. A flat, seamless screen reports `false`, and content may run across it. |

[`Fold::span(rtl)`](https://docs.rs/day-spec/latest/day_spec/struct.Fold.html#method.span) gives the fold's start and end along the axis it divides, measured from the
leading edge, so a layout written leading-to-trailing can use it under a right-to-left locale
too.

```rust
// A two-pane layout that puts its divider on a separating fold.
let split_at = day::fold()
    .filter(|f| f.separating && f.vertical)
    .map(|f| f.span(day::is_rtl()));
```

Day uses it in one place: a [content list](navigation.md#the-content-list-three-panes) composed
from Day's own pieces (Android's) puts its edge on a vertical, separating fold that crosses it.
The list ends where the fold starts and the page starts where the fold ends, so neither runs
under the hinge. It does so only while both sides keep at least the 200-point minimum a detail
needs; otherwise the list keeps its own width. To find the fold within its own width, the list
asks the toolkit where its page sits in the window ([`Toolkit::origin_in_window`](https://docs.rs/day-spec/latest/day_spec/trait.Toolkit.html#method.origin_in_window), which Android
answers from the view's place under Day's root view), so a pane on either side of the page
does not move the split off the hinge.

| Toolkit | Source |
| --- | --- |
| [Android](https://daybrite.dev/docs/reference/platforms/android-material "toolkit:android-material") | Jetpack WindowManager's `WindowInfoTracker`: its `FoldingFeature` while the activity is started, reported again after each resize. |
| [iOS](https://daybrite.dev/docs/reference/platforms/ios-uikit "toolkit:ios-uikit") | From iOS 27.1, on a foldable iPhone: the display's division region (`reservedRegionsOfKind:options:`, inactive regions included, so a device opened flat reports a fold that does not separate), and the hinge's status from a `UIHingeInteraction` for the posture. The fold separates while the region is active, while the device is half open, and while an active occlusion region hides part of the screen. A closed device runs the app on its outer screen, with no fold. Reported on each layout pass of the window and on each hinge update. |
| every other toolkit | none: [`day::fold()`](https://docs.rs/day-app/latest/day/fn.fold.html) answers `None` |

## Default spacing

On iOS and macOS, a [`row`](https://docs.rs/day-pieces/latest/day_pieces/fn.row.html) or
[`column`](https://docs.rs/day-pieces/latest/day_pieces/fn.column.html) leaves 8 points between ordinary
views. A [`spacer`](https://docs.rs/day-pieces/latest/day_pieces/fn.spacer.html) takes at least 8 points
and replaces the gaps on either side. In a column, neighboring labels sit closer
together. The distance from a label to an image or divider follows the label’s
current font size, even when it wraps. A background, horizontal padding or a width
constraint keeps the label’s text spacing. Vertical padding or a fixed height makes
the label count as a box.
Other platforms start with zero spacing.

```rust
column((
    label(title).font(Font::Headline),
    label(subtitle),
    divider(),
    label(description),
))
.align(HAlign::Leading)
.padded()
```

Use [`.padded()`](https://docs.rs/day-pieces/latest/day_pieces/trait.Decorate.html#method.padded)
for the toolkit's standard content inset. Day resolves it when the piece mounts.
All current toolkits use 16 logical units per edge. Choose
[`.padding(Space::L)`](https://docs.rs/day-pieces/latest/day_pieces/trait.Decorate.html#method.padding)
to keep that spacing step even if a toolkit changes its default.
Set [`.spacing(0.0)`](https://docs.rs/day-pieces/latest/day_pieces/trait.ColumnBuilder.html#tymethod.spacing)
for flush edges, or pass a step or a distance for a uniform gap. Explicit spacing
also lets a spacer shrink to zero. Wrapped rows use the ordinary horizontal gap
and the line spacing you supply.

A [`divider`](https://docs.rs/day-pieces/latest/day_pieces/fn.divider.html) takes one display pixel
on iOS and one point at accessibility text sizes. On macOS it takes one point.

## Row fit policies

A [`row`](https://docs.rs/day-pieces/latest/day_pieces/fn.row.html) keeps its children on one line no matter what. That is the right contract for a label
beside a value, and the wrong one for five buttons on a phone: the line overflows the window and
the remaining controls land offscreen. [`.fit(RowFit::…)`](https://docs.rs/day-pieces/latest/day_pieces/trait.RowBuilder.html#tymethod.fit) names what should happen instead, with the same children and the same
call shape:

```rust
row((a, b, c)).spacing(Space::S)                                  // RowFit::Clip, the default
row((chips,)).spacing(Space::S).fit(RowFit::Wrap { run_spacing: 8.0 })
row((keys,)).spacing(Space::S).fit(RowFit::WrapColumns { run_spacing: 8.0 })
adaptive((label, control)).spacing(Space::S)                 // a column on a compact window
row((chips,)).spacing(Space::S).fit(RowFit::Scroll)
```

`Clip` is the default: one line at natural sizes, and whatever does not fit lands offscreen. In
debug builds the engine logs the overflow once per container, naming the dayscript ids in reach
(`day layout: children overflow their container …`), so the silent version of this failure no
longer exists. Release builds skip the check entirely.

`Wrap` breaks onto additional lines where the next child would overflow, like wrapped text, the
shape a chip row, a button strip, or a tag cloud wants. Lines are `run_spacing` apart, and
children align within their line via [`.align(VAlign::…)`](https://docs.rs/day-pieces/latest/day_pieces/trait.AdaptiveBuilder.html#tymethod.align). A line breaks on the
children's natural widths. A child that grows ([`.grow(Dimension::Width)`](https://docs.rs/day-pieces/latest/day_pieces/trait.Decorate.html#method.grow)) then takes a share
of what its line has left, so every line ends flush with the trailing edge:

```rust
row((tiles,)).spacing(Space::S).fit(RowFit::Wrap { run_spacing: 8.0 })
// each tile: …min_width(50.0).grow(Dimension::Width)
```

reads "at least 50 points, then share the line". A weight changes the shares:
[`.grow(Dimension::Width.weight(2.0))`](https://docs.rs/day-pieces/latest/day_pieces/trait.Decorate.html#method.grow) takes twice what a plain
[`.grow(Dimension::Width)`](https://docs.rs/day-pieces/latest/day_pieces/trait.Decorate.html#method.grow) beside it takes, in a wrapping row and in a plain `row` or `column` alike. A [`spacer()`](https://docs.rs/day-pieces/latest/day_pieces/fn.spacer.html)
contributes nothing to a wrapping row, and a single child wider than the window still
overflows.

`WrapColumns` wraps the same way but into aligned columns: every cell takes the widest child's
width, and each line holds as many as the window fits. `Wrap` keeps each child at its natural
width, so the lines come out ragged, which is right for chips of unequal weight and wrong for a set
of peers that should read as a grid (a keypad, a palette, a row of equal choices):

```text
Wrap          [Item 1][ Item 2 ][Item 3][ Item 4 ]     WrapColumns   [ Item 1 ][ Item 2 ][ Item 3 ]
              [ Item 5 ][Item 6][ Item 7 ]                           [ Item 4 ][ Item 5 ][ Item 6 ]
```

The column count follows the available width, so it re-flows as the window changes. Left at
that, the columns keep the widest child's width and whatever width is left over trails the last
column. When any child grows ([`.grow(Dimension::Width)`](https://docs.rs/day-pieces/latest/day_pieces/trait.Decorate.html#method.grow)), the widest child's width becomes the narrowest a column
gets instead, and the columns stretch to share the whole width. That is the adaptive grid a
gallery of tiles wants, SwiftUI's `GridItem(.adaptive(minimum:))`: tiles that can grow fill each
line edge to edge, and a line with fewer tiles than columns leaves the rest of its columns
empty. No column is wider than the line, though: on a window narrower than the widest child, the
cells take the window's width and their text wraps.

```rust
row((tiles,))
    .spacing(Space::L)
    .fit(RowFit::WrapColumns { run_spacing: 16.0 })
// each tile: …min_width(120.0).grow(Dimension::Width), with anything inside that should scale sized from it
```

An authored, fixed column count with per-cell spans is a different job; that is
[`grid`](grid.md), whose children are rows rather than items.

## Lanes

A page of cards wants columns that each stack their own cards, as many as the window has room
for. [`lanes`](https://docs.rs/day-pieces/latest/day_pieces/fn.lanes.html) is that container:

```rust
scroll(
    lanes(cards)
        .lane_width(320.0)
        .max_lanes(3)
        .spacing(Space::L)
        .padding(20.0),
)
```

The container has one lane for every `lane_width` (plus gap) that fits the width it is given,
at least one and at most `max_lanes`, and the lanes share that width equally. Children are
dealt in turn: the first to the first lane, the second to the second, and so on, each under
the last child of its lane. [`.balanced()`](https://docs.rs/day-pieces/latest/day_pieces/trait.LanesBuilder.html#tymethod.balanced)
puts each child in the lane that is shortest so far instead, which evens the lanes out when
the cards differ in height. [`.run_spacing`](https://docs.rs/day-pieces/latest/day_pieces/trait.LanesBuilder.html#tymethod.run_spacing)
sets the gap between the cards of a lane apart from the gap between lanes.

The lane count is decided during layout. Dragging a window across a breakpoint moves the same
children to their new lanes: no card is rebuilt, so a card keeps its scroll position, its
text, and every other piece of state. That is the difference from choosing a column count
with `switch` on the size class, which builds a new set of columns and new cards with them.

Lanes are a layout, not a recycling view: every child is built. A long feed in several
columns is a job for a recycling grid, which Day does not have yet.

A row that should become a leading-aligned column while the window's width class is compact
(the shape a label-plus-control-plus-result line wants, where wrapping members independently
would tear apart what reads as one sentence) is [`adaptive`](https://docs.rs/day-pieces/latest/day_pieces/fn.adaptive.html)`((label, control, result))`[`.spacing`](https://docs.rs/day-pieces/latest/day_pieces/trait.AdaptiveBuilder.html#tymethod.spacing)`(Space::S)`,
with [`.stack_at(class)`](https://docs.rs/day-pieces/latest/day_pieces/trait.AdaptiveBuilder.html#tymethod.stack_at) naming the widest class that stacks (default `Compact`) and [`.align(VAlign)`](https://docs.rs/day-pieces/latest/day_pieces/trait.AdaptiveBuilder.html#tymethod.align)
the cross-axis alignment of the row arrangement (stacked, the children align leading). An [`adaptive`](https://docs.rs/day-pieces/latest/day_pieces/fn.adaptive.html)
is re-laid out, never rebuilt, when the window crosses the breakpoint, so its children keep
their local state (a focused field stays focused).

`Scroll` keeps the single line and makes it a horizontal scroll strip: one row tall, filling the
width it is given, with the tail a swipe away instead of gone. It is the policy for rows whose order
matters more than their visibility, such as a timeline, a filmstrip, or a rail of shortcuts.

The showcase's Layout page renders one row under each policy with a live component count, which
is the quickest way to see the difference.

## Platform guidance

- [Apple: layout](https://developer.apple.com/design/human-interface-guidelines/layout)
- [Android: adaptive layouts](https://developer.android.com/guide/topics/large-screens/support-different-screen-sizes)
