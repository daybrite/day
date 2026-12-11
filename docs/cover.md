---
navTitle: "Covers"
title: "Fullscreen cover"
description: "The cover presentation: a fullscreen surface over everything, the system-gesture shield, hiding the status bar, and how each toolkit presents it."
---

<!--
Copyright © The Daybrite Project
SPDX-License-Identifier: CC-BY-SA-4.0
-->

# Fullscreen cover & the system-gesture shield

A cover presents a separate task over the current page, giving it room while keeping a way back to
the original context. A sheet uses a smaller presentation when the task can stay alongside some of
that context.

A [`cover`](https://docs.rs/day-pieces/latest/day_pieces/fn.cover.html) fills the window;
[`.sheet()`](https://docs.rs/day-pieces/latest/day_pieces/trait.CoverBuilder.html#tymethod.sheet)
and
[`.half_sheet()`](https://docs.rs/day-pieces/latest/day_pieces/trait.CoverBuilder.html#tymethod.half_sheet)
keep some of the underlying page visible. An app-owned signal controls presentation and dismissal.

```rust
let open = Signal::new(None::<Section>);          // Section: any Route type
zstack((
    home_page(open),
    cover(open, |section| game_page(*section))
        .background(|section| section.surface_color()),
))
// present:  open.set(Some(Section::Breakout));
// dismiss:  open.set(None);                       // e.g. from an in-content close button
```

- `Some(r)` builds `build(&r)` under the cover and presents it (slide-up where the platform
  animates modals). `None` dismisses it. Switching directly from `Some(a)` to `Some(b)`
  swaps the content and re-presents.
- [`.background(f)`](https://docs.rs/day-pieces/latest/day_pieces/trait.CoverBuilder.html#tymethod.background) paints the surface color edge-to-edge (under the status bar and home
  indicator) while the content itself is laid out inside the safe area. Without it the
  platform's default surface color shows in the unsafe regions.
- The builder runs inside the presented content's scope: state it restores, signals it
  creates, and cleanups it registers (e.g. a save-on-exit) live exactly as long as the
  presentation.
- The content is disposed only after the toolkit reports the hide transition finished
  (`Event::CoverHidden` on the cover node), so the surface never blanks mid-animation.
  Scope cleanups (the natural save-on-exit hook) run at that moment.

## Open or closed

A cover with one thing to show binds a `Binding<bool>` instead of a route: `true` presents,
`false` dismisses, and a native dismissal writes `false` back. The builder receives the unit
route [`Shown`](https://docs.rs/day-pieces/latest/day_pieces/struct.Shown.html), which it can
ignore.

```rust
let editing = Signal::new(false);
column((
    button(res::str::edit()).action(move || editing.set(true)),
    cover(editing, move |_| editor(editing)).sheet(),
))
```

A bool cover is a panel, not a place: it stays out of the app's route space, as an
[`unrouted`](https://docs.rs/day-pieces/latest/day_pieces/trait.CoverBuilder.html#tymethod.unrouted)
cover does, so [`navigate(..)`](https://docs.rs/day-pieces/latest/day_pieces/fn.navigate.html) never presents it and
[`current_route()`](https://docs.rs/day-pieces/latest/day_pieces/fn.current_route.html) does not name it.

## The `CoverHidden` delivery contract

App teardown hangs off this one event, so its delivery is a hard guarantee, not a
best-effort animation callback:

- **Toolkits must deliver it after every dismissal**, even when the platform loses the
  animation completion (UIKit drops transition completions under scripted bursts; Android
  cancels `withEndAction` when an animator is superseded). Both toolkits pair the normal
  completion with a delayed backstop that reports once the surface has verifiably left the
  screen.
- **The piece treats it as idempotent and orderable**: duplicates are no-ops, and a belated
  report from a previous dismissal cannot dispose content presented since (the closing
  gate). Toolkits may therefore over-report freely rather than risk under-reporting.
- The mock-toolkit e2e (`cover_cycle_keeps_siblings_alive_and_represents`) pins present →
  dismiss → re-present across double and late reports.

## The shield modifiers

Two `Decorate` modifiers protect a fullscreen interaction (a game, a drawing canvas) from
accidental exits. Both are registration-scoped: they apply while their subtree is mounted
and lift when it unmounts.

```rust
game_page()
    .defers_system_gestures(Edges::ALL)   // SwiftUI defersSystemGestures(on:)
    .interactive_dismiss_disabled()       // SwiftUI interactiveDismissDisabled()
```

- **[`defers_system_gestures(edges)`](https://docs.rs/day-pieces/latest/day_pieces/trait.Decorate.html#method.defers_system_gestures)** asks the OS to require a second swipe for its edge
  gestures on the given `Edges` (TOP/BOTTOM/LEADING/TRAILING/ALL). iOS defers the chosen
  screen edges (`preferredScreenEdgesDeferringSystemGestures` on the root and cover view
  controllers); Android enters swipe-to-reveal immersive mode while any request is live;
  desktop toolkits no-op. day-core keeps the union of all mounted requests and re-sends it
  through the [`Toolkit::defer_system_gestures`](https://docs.rs/day-spec/latest/day_spec/trait.Toolkit.html#method.defer_system_gestures) duty on every change.
- **[`interactive_dismiss_disabled()`](https://docs.rs/day-pieces/latest/day_pieces/trait.Decorate.html#method.interactive_dismiss_disabled)** blocks the *user-initiated* dismissal of the
  enclosing cover: Android's system back stops closing it (iOS sets
  `isModalInPresentation`, inert under the fullscreen style). Programmatic writes
  ([`open.set(None)`](https://docs.rs/day-reactive/latest/day_reactive/struct.Signal.html#method.set), dayscript [`nav_back`](https://docs.rs/day-pieces/latest/day_pieces/fn.nav_back.html)) still close it; ship an explicit close control.
  The state is queryable via [`day_core::shield::dismiss_disabled()`](https://docs.rs/day-core/latest/day_core/shield/fn.dismiss_disabled.html) (reactive: reads track
  a change counter).
- A presented cover answers the back before an app's
  [`on_system_back`](https://docs.rs/day-pieces/latest/day_pieces/trait.Decorate.html#method.on_system_back) handler does, on every rail: the cover closes first, and only
  the next back reaches the handler ([navigation](navigation.md#handling-the-system-back-on_system_back)).

## Hiding the status bar

[`status_bar_hidden(hidden)`](https://docs.rs/day-pieces/latest/day_pieces/trait.Decorate.html#method.status_bar_hidden) hides the system status bar while its subtree is mounted, the
analogue of SwiftUI's `statusBarHidden(_:)`. `hidden` is a `bool`, a `Signal<bool>`, or a
closure, so a setting can switch it while the page stays up:

```rust
reader_page()
    .status_bar_hidden(move || prefs.get().hide_status_bar)
```

The bar is hidden while any mounted request answers `true`, and it returns when the last one
unmounts or answers `false`. A request on a page lower in a navigation stack stays live while
pages are pushed over it, so put the modifier on the page that wants the whole screen: a cover,
a reader, or a game.

| Toolkit | Mechanism |
|---|---|
| [iOS](https://daybrite.dev/docs/reference/platforms/ios-uikit "toolkit:ios-uikit") | `prefersStatusBarHidden` on the window's root view controller and on each cover's view controller, updated with a fade |
| [Android](https://daybrite.dev/docs/reference/platforms/android-material "toolkit:android-material") | `WindowInsetsControllerCompat.hide(statusBars())`; a swipe from the top edge shows the bar briefly |
| [HarmonyOS](https://daybrite.dev/docs/reference/platforms/harmony-arkui "toolkit:harmony-arkui") | the window's `setSpecificSystemBarEnabled('status', …)`, called from the ArkTS host |
| desktop, web | nothing to hide; the modifier has no effect |

Check [`day_core::capability(Cap::StatusBarHidden)`](https://docs.rs/day-core/latest/day_core/fn.capability.html) before offering a setting for it: the three
toolkits above answer `Native`, and the rest answer `Unsupported`. day-core sends the current
answer through the [`Toolkit::set_status_bar_hidden`](https://docs.rs/day-spec/latest/day_spec/trait.Toolkit.html#method.set_status_bar_hidden) duty each time a request mounts, unmounts,
or changes, and [`day_core::shield::status_bar_hidden()`](https://docs.rs/day-core/latest/day_core/shield/fn.status_bar_hidden.html) reads it.

## Routes, dayscript, deep links

A mounted cover registers a string-route adapter ([docs/navigation](navigation.md)): [`navigate("<key>")`](https://docs.rs/day-pieces/latest/day_pieces/fn.navigate.html)
presents the parsed route, [`nav_back()`](https://docs.rs/day-pieces/latest/day_pieces/fn.nav_back.html) dismisses, and the presented key is the cover's
contribution to [`current_route()`](https://docs.rs/day-pieces/latest/day_pieces/fn.current_route.html). Games Fair's walkthrough drives games with plain
`- navigate: { route: breakout }` / `- nav_back:` steps.

### [`.unrouted()`](https://docs.rs/day-pieces/latest/day_pieces/trait.CoverBuilder.html#tymethod.unrouted): a cover that belongs to a control

[`cover`](https://docs.rs/day-pieces/latest/day_pieces/fn.cover.html)`(open, build)`[`.unrouted`](https://docs.rs/day-pieces/latest/day_pieces/trait.CoverBuilder.html#tymethod.unrouted)`()` skips that registration: [`navigate("<key>")`](https://docs.rs/day-pieces/latest/day_pieces/fn.navigate.html) does not reach it, it
contributes nothing to [`current_route()`](https://docs.rs/day-pieces/latest/day_pieces/fn.current_route.html), and [`nav_back()`](https://docs.rs/day-pieces/latest/day_pieces/fn.nav_back.html) walks past it. Interactive dismissal is
unaffected; Android's system back arrives as `Event::NavBack` on the cover's own node, which
never went through the adapter.

Reach for it whenever the cover belongs to a **control** rather than to the app: a color picker's
chooser ([docs/colorpicker](colorpicker.md)), a scrubber's fullscreen mode. Two things go wrong
otherwise.

The sharper problem is that a routed cover claims route segments through `R::from_key`, and the
untyped route is `String`, whose `from_key` accepts **anything**. So a routed [`cover(Signal<Option<String>>, …)`](https://docs.rs/day-pieces/latest/day_pieces/fn.cover.html)
claims every segment: mount one, and the app's next [`navigate("settings")`](https://docs.rs/day-pieces/latest/day_pieces/fn.navigate.html) presents that cover
keyed `"settings"` instead of going to settings. A piece that mounts a cover would be silently
rewriting its host app's navigation, which is what happened to the showcase's walkthrough
the first time the color picker's panel went in. A typed `Route` enum does not have this problem,
because its `from_key` rejects what is not its own; [`.unrouted()`](https://docs.rs/day-pieces/latest/day_pieces/trait.CoverBuilder.html#tymethod.unrouted) is the fix when the key is a
string, and the right answer regardless when the surface is not a destination.

The quieter problem is that [`current_route()`](https://docs.rs/day-pieces/latest/day_pieces/fn.current_route.html) naming a transient chooser makes a restored session
reopen it, and a "link me to this screen" URL point at a modal.

## How it works

- `kinds::COVER` is realized detached from the visible hierarchy (its `set_frame` is a
  toolkit no-op: the frame is native-owned). `CoverPatch::Present { background,
  dismiss_disabled }` shows it; `CoverPatch::Dismiss` hides it; `CoverPatch::
  DismissDisabled` tracks the shield while presented.
- Layout follows the nav-page contract: the toolkit reports the content container's
  safe-area size via `Event::FrameChanged`, and `CoverLayout` (day-core) lays the children
  out at that size. In the tree the cover node measures 0×0, so it never disturbs the
  layout it sits in.
- A native dismissal *request* (Android back) arrives as `Event::NavBack` on the cover
  node; the piece writes `None` into the signal unless dismissal is disabled, the same
  origin-tagged write-back discipline as every control.
- A presented cover is a touch boundary, including blank content and safe-area margins.
  Android's `DayCover.onTouchEvent` consumes events that descendants do not handle, after
  normal child dispatch. Background opacity alone does not stop taps reaching the page below;
  apps do not need dummy gesture handlers on headers or spacers. Hiding the cover restores
  interaction with the underlying page.

## Toolkit implementations

Platform guidance: [Apple: sheets](https://developer.apple.com/design/human-interface-guidelines/sheets); [Windows: dialogs](https://learn.microsoft.com/en-us/windows/apps/design/controls/dialogs-and-flyouts/dialogs).

| Toolkit | Present | Dismiss request | Hidden report |
|---|---|---|---|
| [uikit](https://daybrite.dev/docs/reference/platforms/ios-uikit "toolkit:ios-uikit") | `DayCoverVC` (fullscreen modal, a form sheet for [`.sheet()`](https://docs.rs/day-pieces/latest/day_pieces/trait.CoverBuilder.html#tymethod.sheet), or a page sheet for [`.half_sheet()`](https://docs.rs/day-pieces/latest/day_pieces/trait.CoverBuilder.html#tymethod.half_sheet)) over a `DayNavPageView`, through the dialog FIFO | none fullscreen; a sheet's pull-down arrives as `NavBack` from the presentation controller's delegate | dismiss completion block (immediate when the sheet is already down) |
| [android](https://daybrite.dev/docs/reference/platforms/android-material "toolkit:android-material") | `DayCover` shell re-homed onto the activity content root, slide-up `ValueAnimator` | [`OnBackPressedCallback`](https://developer.android.com/reference/androidx/activity/OnBackPressedCallback) → `NavBack` | slide-out completion, shell becomes GONE |
| [arkui](https://daybrite.dev/docs/reference/platforms/harmony-arkui "toolkit:harmony-arkui") | Stack re-homed into a dedicated full-window NodeContent layer above Navigation and its NavDestinations (no transition) | native Back targets the top cover, honoring the dismissal shield | posted immediately on dismiss |
| mock | patch recorded (`flag` = presented) | tests emit it | tests emit it |
| [AppKit](https://daybrite.dev/docs/reference/platforms/macos-appkit "toolkit:macos-appkit") / [GTK](https://daybrite.dev/docs/reference/platforms/linux-gtk "toolkit:linux-gtk") / [Qt](https://daybrite.dev/docs/reference/platforms/linux-qt "toolkit:linux-qt") / [WinUI](https://daybrite.dev/docs/reference/platforms/windows-winui "toolkit:windows-winui") / Web | topmost full-window child of the window content, opaque theme background by default (`Cap::Cover` = `Emulated`, no transition) | none | posted immediately on dismiss |

The toolkit owns the presented cover’s frame, including during window resizing. [GTK](https://daybrite.dev/docs/reference/platforms/linux-gtk "toolkit:linux-gtk") uses the
window content area. On [macOS](https://daybrite.dev/docs/reference/platforms/macos-appkit "toolkit:macos-appkit"), content lays out below the title bar while the background extends
under it. On Web, a cover opened as a window puts its toolbar, navigation title, and back
button in a strip above the content and reports the remaining content height.

## Modal sheet

[`cover`](https://docs.rs/day-pieces/latest/day_pieces/fn.cover.html)`(open, build)`[`.sheet`](https://docs.rs/day-pieces/latest/day_pieces/trait.CoverBuilder.html#tymethod.sheet)`()`[`.unrouted`](https://docs.rs/day-pieces/latest/day_pieces/trait.CoverBuilder.html#tymethod.unrouted)`()` uses the cover's signal, scoped child tree and dismissal
contract for a modal sheet: a data-entry form, or settings shown over the page they change. The
page stays in view behind the sheet but can't be used until it closes. The presentation is
fixed when the piece is built; omit [`.sheet()`](https://docs.rs/day-pieces/latest/day_pieces/trait.CoverBuilder.html#tymethod.sheet) to keep the fullscreen cover.

| Toolkit | Presentation |
|---|---|
| [appkit](https://daybrite.dev/docs/reference/platforms/macos-appkit "toolkit:macos-appkit") | a native sheet attached to the primary window, the window less a margin, at most 640 by 620 ([`SHEET_MAX`](https://docs.rs/day-spec/latest/day_spec/props/constant.SHEET_MAX.html)) |
| [uikit](https://daybrite.dev/docs/reference/platforms/ios-uikit "toolkit:ios-uikit") | `FormSheet` (a narrow modal panel on iPad, adapting to compact [windows](https://daybrite.dev/docs/reference/platforms/windows-winui "toolkit:windows-winui")); its pull-down arrives as the cover's back request, so the bound signal follows what the user did |
| [Android](https://daybrite.dev/docs/reference/platforms/android-material "toolkit:android-material"), [ArkUI](https://daybrite.dev/docs/reference/platforms/harmony-arkui "toolkit:harmony-arkui"), [GTK](https://daybrite.dev/docs/reference/platforms/linux-gtk "toolkit:linux-gtk"), [Qt](https://daybrite.dev/docs/reference/platforms/linux-qt "toolkit:linux-qt"), [WinUI](https://daybrite.dev/docs/reference/platforms/windows-winui "toolkit:windows-winui"), Web | composed (`Cap::CoverSheet` = `Unsupported`): on a window wider than compact, the cover turns clear and holds a dimmed fill (`SurfaceRole::Scrim`) with a rounded card in the window's own color (`SurfaceRole::Window`), centered at [AppKit](https://daybrite.dev/docs/reference/platforms/macos-appkit "toolkit:macos-appkit")'s proportions; on a compact window, the full-window cover |

On Web the fill frosts the page rather than dimming it: a light blur and tint that leave the
page recognizable but plainly out of reach. A sheet with toolbar items (a Done button) carries
its strip as the card's own header, with the title and, inside a stack, the back button, so
every control that acts on the sheet sits on the sheet. Escape closes the topmost sheet, and
on Web also a full-window cover that has a toolbar strip; both hear it as the back request.
It does on every desktop, whatever inside the sheet holds focus, a web view included: macOS
watches the sheet window's keys with a local event monitor, GTK with a capture-phase key
controller on the window, Qt with a window shortcut on the cover, WinUI with a keyboard
accelerator on it. A sheet with an alert or another sheet over it keeps its Escape for that.

The composed card decides compact or wide when the sheet opens, and keeps its place in the
window's center as the window resizes. Its controls are the content's own: give it a way out
(a Done or Cancel button), since there is no title bar to close it from. Android's system back
and HarmonyOS's back gesture still dismiss it, as they do any cover.
Conformance: `cover-sheet-composes-a-card-on-wide` measures the card's content against the page
on every toolkit that composes the sheet, and the mock.

The composed wide-window sheet has not been verified on WinUI, Android tablets, or HarmonyOS.

A navigation stack inside a cover keeps its chrome on the cover: its title, toolbar items (a
Done button, a segmented control) and bottom bar ride the cover's own navigation bar, never the
bar of the window underneath. On iOS the sheet's `UINavigationController` carries them, as a
page sheet in Safari or Mail does.

## Large sheet

[`cover`](https://docs.rs/day-pieces/latest/day_pieces/fn.cover.html)`(open, build)`[`.large_sheet`](https://docs.rs/day-pieces/latest/day_pieces/trait.CoverBuilder.html#tymethod.large_sheet)`()` is the modal sheet with more room: a document, a
web page, a preview that a form-sized panel would crowd. It implies [`.sheet()`](https://docs.rs/day-pieces/latest/day_pieces/trait.CoverBuilder.html#tymethod.sheet) and
keeps everything above, Escape included; only the size changes.

| Toolkit | Presentation |
|---|---|
| [appkit](https://daybrite.dev/docs/reference/platforms/macos-appkit "toolkit:macos-appkit") | the window sheet, the window less a margin, at most 1040 by 880 ([`LARGE_SHEET_MAX`](https://docs.rs/day-spec/latest/day_spec/props/constant.LARGE_SHEET_MAX.html)) |
| [uikit](https://daybrite.dev/docs/reference/platforms/ios-uikit "toolkit:ios-uikit") | `PageSheet`, the wider panel [iPadOS](https://daybrite.dev/docs/reference/platforms/ios-uikit "toolkit:ios-uikit") gives a document; a full-screen sheet on a phone |
| [Android](https://daybrite.dev/docs/reference/platforms/android-material "toolkit:android-material"), [ArkUI](https://daybrite.dev/docs/reference/platforms/harmony-arkui "toolkit:harmony-arkui"), [GTK](https://daybrite.dev/docs/reference/platforms/linux-gtk "toolkit:linux-gtk"), [Qt](https://daybrite.dev/docs/reference/platforms/linux-qt "toolkit:linux-qt"), [WinUI](https://daybrite.dev/docs/reference/platforms/windows-winui "toolkit:windows-winui"), Web | the composed card at the same size as on [macOS](https://daybrite.dev/docs/reference/platforms/macos-appkit "toolkit:macos-appkit"); on a compact window, the full-window cover |

## Half sheet

[`cover`](https://docs.rs/day-pieces/latest/day_pieces/fn.cover.html)`(open, build)`[`.half_sheet`](https://docs.rs/day-pieces/latest/day_pieces/trait.CoverBuilder.html#tymethod.half_sheet)`()` presents the bottom half of the window and leaves the content
above it on show: an inspector over the canvas it describes, a transport over the media it
controls. It implies [`.sheet()`](https://docs.rs/day-pieces/latest/day_pieces/trait.CoverBuilder.html#tymethod.sheet). The cover reports its own content size through `FrameChanged`
as every cover does, so the content lays out inside the sheet.

| Toolkit | Presentation | Dismissal |
|---|---|---|
| [uikit](https://daybrite.dev/docs/reference/platforms/ios-uikit "toolkit:ios-uikit") | `PageSheet` with the medium and large detents, medium selected, a grabber, and an undimmed backdrop unless outside-tap dismissal is enabled | the pull-down gesture, native backdrop taps when dimmed (reported as the cover's back request), programmatic |
| [android](https://daybrite.dev/docs/reference/platforms/android-material "toolkit:android-material") | the `DayCover` shell as a Material [`BottomSheetBehavior`](https://developer.android.com/reference/com/google/android/material/bottomsheet/BottomSheetBehavior) child of a [`CoordinatorLayout`](https://developer.android.com/reference/androidx/coordinatorlayout/widget/CoordinatorLayout) over the content root, initially half-height, expandable by dragging the handle upward to the available window height. It is dressed as Material's modal bottom sheet: `colorSurfaceContainerLow`, 28dp top corners, and a drag handle in a 48dp touch area; it stops widening at 640dp and centers in a wider window. With outside-tap dismissal enabled a scrim covers the page, fading in as the sheet rises, and a tap on it dismisses; otherwise there is no scrim and outside touches pass through | pulled down past the hide threshold (the back request), system back, programmatic |
| [dom](https://daybrite.dev/docs/reference/platforms/web-dom "toolkit:web-dom") | the cover element anchored to the bottom at half the viewport (`.day-half`), rounded, lifted, with a grabber strip | programmatic |
| [ArkUI](https://daybrite.dev/docs/reference/platforms/harmony-arkui "toolkit:harmony-arkui"), [GTK](https://daybrite.dev/docs/reference/platforms/linux-gtk "toolkit:linux-gtk"), [Qt](https://daybrite.dev/docs/reference/platforms/linux-qt "toolkit:linux-qt"), [WinUI](https://daybrite.dev/docs/reference/platforms/windows-winui "toolkit:windows-winui") | the emulated cover placed over the bottom half of its layer or content area | programmatic (Android-style back on [HarmonyOS](https://daybrite.dev/docs/reference/platforms/harmony-arkui "toolkit:harmony-arkui")) |
| [appkit](https://daybrite.dev/docs/reference/platforms/macos-appkit "toolkit:macos-appkit") | the native-sheet tier: a window sheet as for [`.sheet()`](https://docs.rs/day-pieces/latest/day_pieces/trait.CoverBuilder.html#tymethod.sheet), standing half the parent window's height | the sheet's own controls, programmatic |

The [`interactive_dismiss_disabled`](https://docs.rs/day-pieces/latest/day_pieces/trait.Decorate.html#method.interactive_dismiss_disabled) shield holds on every tier that has a gesture. A half sheet
has no toolbar strip of its own on Web; put the sheet's controls in its content.

Half-sheet geometry has not been verified on HarmonyOS, GTK, Qt, or WinUI.

## Outside taps

[`.dismiss_on_outside_tap()`](https://docs.rs/day-pieces/latest/day_pieces/trait.CoverBuilder.html#tymethod.dismiss_on_outside_tap)
opts a sheet into dismissal when the user taps the content outside it. The tap closes the
sheet through its binding and is consumed: it cannot also turn a book page or activate a
control underneath. Taps inside the sheet keep their normal behavior. The
[`interactive_dismiss_disabled`](https://docs.rs/day-pieces/latest/day_pieces/trait.Decorate.html#method.interactive_dismiss_disabled)
shield blocks this dismissal too, while still consuming the outside tap.

UIKit sheets, Android half sheets, and composed wide-window cards support this option.
On UIKit, the option keeps the system's default dimmed backdrop, which consumes outside taps
and dismisses the sheet natively. The existing presentation delegate updates the binding;
no custom gesture recognizer is needed. Other native sheet tiers retain their existing
behavior. Full-window covers have no outside region. Without this option, half sheets retain
their existing outside-touch behavior; composed cards keep the page beneath them blocked.
