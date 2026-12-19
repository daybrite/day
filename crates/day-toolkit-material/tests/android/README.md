<!--
Copyright © The Daybrite Project
SPDX-License-Identifier: CC-BY-SA-4.0
-->

# Native Android instrumentation tests

These instrumentation tests open real Android popups inside an installed debug Day app.
They cover lazy providers, repeated summons, local touch coordinates, accessibility
summons, empty results, replacement, reentrant removal, view release, row rebinding,
and coexistence with row clicks and declared tap gestures. The runner compiles a temporary
test APK and removes it after execution. It stops the target app and preserves its data.
Use an isolated test app, then relaunch it after the run.

Build and install the app against this checkout first. Set `JAVA_HOME` to a JDK and
`ANDROID_HOME` to an SDK containing platform 36 and build tools. Pass the app’s compiled
Java classes and the debug keystore that signed its APK (the default is
`debug.keystore` in `ANDROID_USER_HOME`, or in `~/.android` when that is unset, with the
standard Android debug password). Android refuses to start the test when the two APKs are
signed with different keys. Gradle signs from `$XDG_CONFIG_HOME/.android` instead once that
folder holds a file, so pass `--keystore` or set `ANDROID_USER_HOME` for the build there.

```sh
python3 crates/day-toolkit-material/tests/android/run-native.py \
  --serial emulator-5556 \
  --package dev.daybrite.news.automerge.android \
  --classes ../Day-News/build/android/app/build/intermediates/javac/debug/compileDebugJavaWithJavac/classes
```

The instrumentation invokes native `View.performLongClick` and checks the resulting
`PopupMenu`; it does not use DayScript’s direct model dispatch. Also exercise a physical
long press and scroll in the app: the fixture cannot verify an app’s own row bindings,
menu actions, or touch interception by its complete view hierarchy.

## Label and field measurements

Use `--test Typography` with the command above. It measures a real label at
different widths and font sizes, checks the outer edges and baseline distance
before and after an explicit line height, and exercises balanced wrapping.
It also checks the editor inside a plain field when a form label comes and goes.
The strings in the test are synthetic fixtures.

## Drag handlers keep their touch stream

`--test DragHold` runs `DragHoldInstrumentation.java`: a piece with a drag handler inside
Day's scroll view inside its pull-to-refresh, driven by touches injected through the input
pipeline. It checks that the drag receives every move and no cancel, that the page neither
scrolls nor refreshes under it, and that the same swipes on a piece with only a tap handler
still scroll the page and pull to refresh. It then checks drags declared along one axis
(`DayBridge.setDragAxis`, what `.on_drag_along` sets): a row that drags sideways inside a
vertical scroll view keeps a horizontal swipe, uncancelled and with the page still, and gives a
vertical swipe to the scroll view, which scrolls; a column that drags vertically inside a
horizontal scroll view does the same the other way round. The app must include the
pull-to-refresh piece.

```sh
python3 crates/day-toolkit-material/tests/android/run-native.py --test DragHold \
  --serial emulator-5554 --package <app id> --classes <app classes>
```

Use `--test Feedback` to check that setting and clearing a tooltip preserves an existing
long-click listener and that a Material Snackbar appears inside the activity and expires.
Run this case on API 24 or 25 to exercise the AndroidX compatibility listener.

## Expandable sheets and outside taps

`--test Cover` injects real taps and handle drags into a Material half sheet. It checks the
initial half height, expansion and visible content viewport, inside touch ownership,
opt-in outside dismissal, the dismissal shield, release of the touch barrier after closing,
and reopening at half height. The fixture records dismissal requests; app-level tests must
also verify that the binding closes the sheet and retains the reader's position.

## Navigation host disposal

`--test NavHost` pushes pages on two live navigation hosts. Android's system Back must
return to the underlying page when one host closes or reaches its root. The same test
temporarily detaches and reattaches a host, hides a guarded host, pushes twice on
different stacks in the same event, and releases an older host while a sibling still has
two pages to pop. It sends the Activity to Home, changes the requested pages after Android
saves the Activity, then returns and checks that both restored pages respond to Back.

## Layout requests inside a layout pass

`--test FixedLayout` builds two `DayFixed` containers and a group that gives its child new
layout params each time it is measured, as Material's button group does. It places them the
way Day does when a cover takes its size, from inside Android's layout pass, and checks that
neither container is left waiting for a layout afterwards and that a view added and placed
later is laid out. Without that, a list rebuilt in a sheet keeps a zero frame.
