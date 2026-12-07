---
navTitle: "Dayscript"
title: Testing with dayscript
description: "The YAML automation language that drives a running Day app: steps, assertions, screenshots, and how it works."
order: 23
section: How-to guides
---

<!--
Copyright © The Daybrite Project
SPDX-License-Identifier: CC-BY-SA-4.0
-->

**dayscript** is Day’s YAML format for testing a running app. A script can navigate, enter text,
tap controls, check results, and capture screenshots. The engine runs inside the app and finds
controls by stable identifiers, so a walkthrough can be reused across targets. Wait steps check
conditions rather than depending on fixed delays.

The UI snippets use generated `res::str` accessors from an app's Fluent catalog; see the
[example messages](/docs/reference/localization#reference-example-messages) and [catalog setup](/docs/how-to/localization).

## A script

Give the controls you want to test stable IDs. The counter from
[Update state](/docs/tutorials/state) already declares them on its label and button:

```rust
label(res::str::counter_value(count)).id(id!(counter_label)),
button(res::str::add_one())
    .action(move || count.update(|n| *n += 1))
    .id(id!(increment_button)),
```

Keep these two pieces inside the existing [`column`](https://docs.rs/day-pieces/latest/day_pieces/fn.column.html). Save this script as
`dayscript/counter.yaml`:

```yaml
name: counter
flow:
  - wait_for:     { id: increment_button }
  - tap:          { id: increment_button }
  - assert_text:  { id: counter_label, key: counter_value, args: { count: 1 } }
  - screenshot:  counter
```

The script waits for the button, presses it once, checks the label, and captures the result.
It assumes a fresh launch with the count at zero.

> [!TIP]
> **Test identity and meaning separately.** `id!(increment_button)` declares the control's
> identity; YAML uses its canonical spelling, `increment_button`. `assert_text` resolves
> `counter_value` with the supplied arguments in the active locale. Avoid English text
> assertions for translated UI. IDs are not translated and do not replace accessible labels.
> See [element IDs](/docs/reference/element-ids) and [localization](/docs/how-to/localization).

Run it on a configured target:

```bash
day launch -t macos-appkit --script dayscript/counter.yaml
day launch -t android-material --script dayscript/counter.yaml
```

`day launch` builds, starts the app with scripting enabled, executes the steps, and
exits nonzero if any assertion fails (exit code 5). Screenshots land under
`build/day/screenshots/<target>/<subdir>/`, where the subdirectory is the `--variant` name when
given, else the [locale](/docs/reference/glossary#locale), else `default`. Several `--script` flags run in sequence, and
`--locale` makes the run a localization test at the same time; assertions can reference [Fluent](/docs/reference/glossary#fluent)
keys instead of literal strings, so the same script passes in every language.

For a walkthrough whose later steps require earlier navigation or downloads to succeed,
add `on_failure: stop` beside `name`:

```yaml
name: reader
on_failure: stop
flow:
  - tap: { id: open_book }
  - wait_for: { id: book_webview, timeout_secs: 60 }
  - screenshot: reading
```

A failure stops the remaining steps in that script. The summary reports them as aborted;
independent scripts and locale/theme variants can still run. The default is
`on_failure: continue`, which collects all assertion failures. A single retryable failure
can still trigger Day's existing one-time retry of the variant.

A `screenshot:` step can carry what the gallery shows about the capture, and what the store
listing takes from it:

```yaml
- screenshot: { name: home, title: Home, caption: "Every game one tap away.", store: 1 }
```

`title` and `caption` (a string, or a map keyed by locale) label the capture on the app's site;
`source` names the file the screen is drawn from. Which captures the App Store and Google Play
listings show, and which the website's page for each target shows, is declared apart from the
walkthrough, in `store/storefront.toml` `[storefront]`, by naming these steps
([store listings](/docs/how-to/store#screenshots)); the older `store: N` key on a step is ignored with
a warning. The keys never reach the app: the runner strips them and folds them into the
target's `gallery.json` (a run on a device profile writes `<target>/<device>/gallery.json`, so
two profiles never share one file).

The runner rewrites each capture as a normalized PNG: 8-bit RGB, or RGBA when a pixel is
translucent, tagged sRGB, with the pixels unchanged. Every target's files then have the same
shape whichever tool captured them. Set `DAY_SCREENSHOT_RAW=1` to keep the capture tool's file.

For a long iOS screenshot run on Xcode 27, start one XCTest capture session for the booted
simulator. The session captures the whole display after each render checkpoint and can serve
several launches from the same shell script. The first screenshot of each launch uses
`simctl` so the system launch transition has time to finish.

```sh
day screenshot ios-session -- day launch -t ios-uikit --script dayscript/walkthrough.yaml
```

With several simulators booted, pass the same `--ios-simulator UDID` to both commands.
If XCTest cannot supply a frame, Day uses `simctl` for that shot and the rest of the session.
Capture timings in the DayScript log include saving the image. Raw captures use `simctl`.

## The step vocabulary

| Group | Steps |
|---|---|
| Waiting | `wait_for` (an id appears; `timeout_secs` raises its budget), `wait_idle`, `pause` |
| Acting | `tap` (`repeat`), `input`, `set_value`, `toggle`, `select`, `activate` (invoke a list row without changing selection), `submit`, `focus`, `scroll_to` (to an `edge`, an `x`/`y` offset, or an element to reveal; a list takes `top` and `bottom`, and an element in a list row reveals the row), `reorder` (list row `from` → `to`), `drag` (`velocity` sets the release velocity), `hover` (`at`, or `leave`), `pan` (`by`), `pinch` (`scale`), `rotate` (`rotation`, in radians), `press` (the pointer going down, or `release: true`), `long_press`, `double_tap`, `touches` (one contact per entry of `points`, all in one `phase`), `pointer` (the `kind` of input device in use: `touch`, `mouse` or `stylus`), `drop` (`files` or `text` over a drop target; `phase` is `drop`, `enter` or `leave`), `key` (a key for the focused element; `phase` is `down`, `repeat` or `up`) |
| Navigation | `navigate`, `nav_back`, `assert_route` |
| Window chrome | `menu` (`item`/`key`/`path`), `context_menu` (an element's context menu or a `menu_button`'s menu: `id`, then `item_id`/`item`/`key`), `toolbar` (`item`, plus `text`/`key` or `on`), `close_window` (`window`; omitted: the initial window, which ends the app — pair with `expect_exit`; [GTK](https://daybrite.dev/docs/reference/platforms/linux-gtk "toolkit:linux-gtk") today) |
| Asserting | `assert_visible`, `assert_hidden` (missing, empty, or hidden natively), `assert_text` (`timeout_secs` raises its budget), `assert_value`, `assert_focused`, `assert_no_placeholders` (`allow` lists expected gaps) |
| Web views | `web_eval` (`id`, `script`, `text`/`contains`; `timeout_secs` raises its budget for cold engine startup or slow page loads) |
| Dialogs | `assert_presented`, `respond` (a `button` index, prompt `text`, file `path`, or `dismiss`) |
| Evidence | `memory_usage` (log current app memory, optionally enforce `fail_if_above`), `screenshot` (`window` captures a secondary window), `a11y_audit`, `assert_native` (the widget's own text, value, checked, enabled or visible state, as the platform reports it), `assert_frame` (size and relative position, in Day and natively), `sample_pixel` (the color at a point of a capture), `assert_displayed` (the opacity, translation, size or background an element shows at that moment, mid-animation included; read once, within `tolerance`), `assert_opened_url` (a URL the app opened during a `run_tests` run), `assert_announced` (text the app announced to the screen reader during the run) |
| Exit | `expect_exit` (the app must terminate within `within` seconds; always the last step) |

`input`, `assert_text`, and `toolbar` accept a Fluent `key` (with `args`) in place of literal
text, resolved in the run's locale, so one script passes in every language.

`nav_back` reads the window's width class the same way the app does. A window wide enough to keep
the detail beside the list never pushed a page, so the step passes there without moving anything,
while a compact window still fails when it finds nothing to pop. One script can therefore drive a
phone and a tablet, since the same build stacks on one and splits on the other.

A bare `nav_back` pops the navigation model and updates the toolkit. `nav_back:
{ native: true }` presses the platform's back instead — the navigation bar's button on iOS, the
system back on Android — so the toolkit handles the back action: the bar's veto for a guarded
page, the native pop, and the report back to Day. That is the code a real tap runs and the bare
step never reaches, which is why a walkthrough that guards a page should back out of it both
ways. Desktops have no native back for a nested stack, so gate the step `only_on: [uikit, material]`.
The native form waits for the toolkit's transitions to settle before pressing, as `screenshot`
does, so it never races the push it is meant to undo.

Both forms also reach an app's
[`on_system_back`](https://docs.rs/day-pieces/latest/day_pieces/trait.Decorate.html#method.on_system_back)
handler when nothing is left to pop: a browser's Back that goes back in the page, for example.
On HarmonyOS, `native: true` reaches only that handler, since ArkUI has no call that presses
the system back.

Every locating step waits (bounded, five seconds by default) rather than failing instantly, so
scripts need no hand-tuned sleeps. Acting steps synthesize Day events on the
main thread between reactive updates. `tap` waits for native navigation to settle and for the
control to have a nonzero frame and be enabled. Those checks happen before dispatch, so a
pending button is not reported as successfully pressed and an accepted action is not replayed.
`wait_idle` also waits for native transitions. For a slow emulator, a screenshot can give
its native render checkpoint more time with `screenshot: { name: details, timeout_secs: 30 }`.
These checks do not detect occlusion or replace
native hit testing. Native behavior can still differ between toolkits,
so run the walkthrough on the targets you intend to ship.
Target elements by ids you know to be interactive, and scroll explicitly when a step needs an
element brought into view.

Any step can be gated per target: `skip_on:` drops it where it names, and `only_on:` is its
mirror, keeping the step only where it names. Both take a target ([`web-dom`](https://daybrite.dev/docs/reference/platforms/web-dom "toolkit:web-dom")), a toolkit
(`uikit`), or a platform, the first part of a target name: `ios`, `android`, `macos`, `linux`,
`windows`, `harmony`, `web`. Opt a step in by platform when it belongs to a few places
(`only_on: [ios, web]`), and opt it out when one place lacks what it needs (`skip_on:
[web-dom]`). A token that names nothing is reported as a likely misspelling. One walkthrough then
covers every [toolkit](/docs/reference/glossary#backend). Use `winui` or [`windows-winui`](https://daybrite.dev/docs/reference/platforms/windows-winui "toolkit:windows-winui") to
match the Windows WinUI target.

The same two gates match a [build flavor](/docs/how-to/flavors), written `flavor:<name>`, with
`flavor:none` for the base app. A paid build and a free one then share one walkthrough:

```yaml
- assert_text: { id: welcome_title, text: "Welcome to Notes", skip_on: [flavor:paid] }
- assert_text: { id: welcome_title, text: "Welcome to Notes Pro", only_on: [flavor:paid] }
```

They also match an environment variable, written `env:<NAME>`. The gate holds while `NAME`
is set to anything other than empty, `0`, `false`, `no` or `off`. It reads the value from the
run's `--env NAME=…` first, then from the environment `day` itself runs in. Use it for a
section you want to switch on or off without naming targets:

```yaml
- navigate: { route: physics, skip_on: [env:SHOWCASE_SKIP_PHYSICS] }
```

```sh
day launch --script dayscript/walkthrough.yaml --env SHOWCASE_SKIP_PHYSICS=1
```

In CI, the workflow's `launch-env` input passes the same `--env` to every scripted launch.

They also match the run's layout direction, written `rtl` or `ltr`. The direction comes from the
language of the run's locale (`--locale`, or the app's default locale without one), the same way
the app decides it at launch. Use it for a step whose result depends on reading direction, such
as an arrow key in a row that mirrors under Arabic or Hebrew:

```yaml
- key: { key: ArrowRight, skip_on: [rtl] }
- key: { key: ArrowLeft, skip_on: [ltr] }
- assert_text: { id: planet_name, key: planet_saturn }
```

## Run reports and background memory sampling

`day launch --script dayscript/walkthrough.yaml` profiles memory by default and saves a
separate JSON report for each script invocation under `build/day/reports/dayscript/`.
The report includes duration, passed/skipped/failed/aborted steps, individual step results,
target/device/locale/variant, observed hardware and emulator details, and memory samples
with min/max/average/end bytes. Retries receive separate report files.

When the app crashes, `day` prints the crash report it finds and skips the remaining
theme/locale variants. One crash on [`harmony-arkui`](https://daybrite.dev/docs/reference/platforms/harmony-arkui "toolkit:harmony-arkui")
is the exception: the OpenHarmony emulator's software GL driver (`kms_swrast_dri.so`) aborts
now and then on the web view's GPU thread. For that report, `day` prints
`warning: known emulator GL driver crash (…) — relaunching this variant once` and runs the
variant again from a fresh launch. The relaunch decides the result, and both attempts' reports
carry a `relaunch` object. A second crash in that variant fails the run as any other crash does.

Sampling runs every second throughout the script, including pauses and long steps. Set
`DAY_SCRIPT_MEMORY_INTERVAL_MS` on the **host CLI** to choose 100–60000 milliseconds.
These are sampled values: the maximum can miss peaks between samples, and the average is
the arithmetic mean of available samples. End is the last observation; unavailable readings
are null. Web timers can be delayed while the browser is blocked or throttled.

Reports are checkpointed as samples and step results arrive. If the app crashes, the last
readings survive and the report is marked interrupted. If the CLI itself is killed, the
last checkpoint remains marked running, which the CI summary treats as interrupted.
Unstarted scripts remain explicitly marked `not_run`.

`--memory-profile=false` disables the launch summary and automatic local reports. Set
host `DAY_SCRIPT_REPORT=1` to retain script reports independently of that flag. Native apps
also append launch-wide statistics to their normal exit log; an abrupt kill cannot emit
that lifecycle log. Scripted launches print the host's last observations on connection loss.
A browser tab has no reliable process-exit callback; its scripted reports still work.

In `daybrite/actions`'s `dayapp.yml`, `dayscript_report_summary: true` (the default) downloads
reports after all build jobs finish and writes a Markdown table grouped by script. Failed
and interrupted runs remain visible. Reports are uploaded regardless of job success or
this input; `false` only skips summary assembly. Older CLI/runtime versions that cannot
report are shown as unavailable rather than reconstructed from console logs.

## Memory budgets

Log a snapshot of the app's current memory with `memory_usage`. Add `fail_if_above` to
fail the step if the reading is strictly greater than a limit; equality passes.

```yaml
- memory_usage:
- memory_usage: { fail_if_above: 500MB }
```

Limits accept integer bytes or case-insensitive size strings: `1G` and `1GB` mean
1,000,000,000 bytes; `1GiB` means 1,073,741,824 bytes. `K`/`KB`, `M`/`MB`, `T`/`TB`
and `KiB`/`MiB`/`TiB` work too. Decimal fractions such as `1.5GB` must resolve to whole
bytes. Invalid, negative or overflowing limits are rejected before the flow starts.

Use existing target gates for tighter mobile budgets and unrestricted desktop logging:

```yaml
- memory_usage: # Every target logs; no limit.
- memory_usage: { fail_if_above: 250MB, only_on: [ios, android, harmony] }
```

Add another gated step for any target needing a different limit. The runner and app log
print decimal MB, exact bytes and the measurement kind; `day drive` also returns them in
reply `data` (`bytes`, `limit_bytes`, `metric`, `message`). The host YAML runner applies
target gates; direct engine requests and in-process playback use the supplied limit.

This measures the current process: physical footprint on Apple (resident size fallback),
RSS on Linux/Android/HarmonyOS, working set on Windows. Separate WebView/helper processes
are excluded. On web it measures **Wasm linear memory only**, excluding JS, DOM and browser
memory, so budgets are not directly comparable across platforms.

An exceeded budget or unavailable reading fails immediately without retry. This samples
once, without forcing garbage collection or checking the peak between steps. Add
`wait_idle` beforehand when you want the UI to settle before measuring.

## How it works

The engine lives in `day-script`, compiled into your app. It activates only when the launcher enables it: the
launcher passes a localhost port and a one-time token through the environment; without them the
engine never binds a socket, in debug or release. Steps arrive as JSON over that socket and
execute on the main thread between [reactive](/docs/reference/glossary#reactive) flushes:

```text
day launch --script …          your app process
┌───────────────┐   localhost  ┌────────────────────────────────┐
│ script runner │ ───────────► │ day-script engine              │
│ (in the CLI)  │  step + token│  id → node (day-core index)    │
└───────────────┘ ◄─────────── │  synthesize Day event / assert │
        reply: ok / error / png└────────────────────────────────┘
```

A `tap` runs the same action path a user's tap would; `input` goes through the controlled-text
machinery; `screenshot` asks the toolkit for a native window snapshot. Because steps interleave
with the reactive turn, "wait until idle" has a real definition (the reactive queue is empty and
layout is clean) rather than a timeout heuristic.

## What it's for beyond tests

The same scripts serve several jobs:

- **CI walkthroughs:** every push builds the showcase on all targets and runs the walkthrough;
  the [gallery](/examples) is those screenshots. A content-validation step catches blank captures.
  On an Android emulator, `day` turns off the system's "isn't responding" and crash dialogs and
  its "Viewing full screen" hint, and closes any of them already on screen before each
  screenshot. One launch covers the whole appearance matrix: `day launch --themes light,dark --locales
  en,fr,ar` builds once and runs the script per theme × locale, naming each variant's
  screenshot directory after it.
- **Iteration:** Day has no hot reload, so `--script goto-settings.yaml` after each relaunch puts
  you back on the screen you're editing.
- **Accessibility audits:** the `a11y_audit` step diffs the native accessibility tree against
  your declarations ([details](/docs/how-to/accessibility#auditing-the-native-tree)).
- **Agent verification:** AI coding agents use dayscript to check their own work: write a
  change, run a script, read the assertions ([for agents](/docs/reference/for-agents)).

## Capture size

A scripted run captures the desktop toolkits and the web build at a stated pixel size:
2560×1600 by default, which is a 1280×800-point window rendered at 2×. It is one of the four
sizes the Mac App Store takes for a screenshot (1280×800, 1440×900, 2560×1600, 2880×1800), and
every desktop-class target produces the same size, so a gallery row lines up across platforms.
Phones and tablets capture their device's own panel.

Change it per app in `Day.toml`:

```toml
[screenshots]
desktop-size = "2880x1800"   # pixels; "window" captures at the app's own [window] size
desktop-scale = 2            # the window is desktop-size / desktop-scale points
```

or for one run, with a flag or an environment variable, which is how a CI workflow overrides it
without editing the app:

```sh
day launch -t macos-appkit --script dayscript/walkthrough.yaml --capture-size 1440x900@1
DAY_CAPTURE_SIZE=window day launch -t linux-gtk --script dayscript/walkthrough.yaml
```

The flag wins over the variable, and the variable over `Day.toml`. A size has to be a whole
number of points at its scale; `2561x1600` is refused.

`day launch` passes the window to the app as `DAY_WINDOW` and the scale as `DAY_CAPTURE_SCALE`.
Set `DAY_WINDOW` yourself (`--env DAY_WINDOW=500x640`) and yours is kept, which is how a
narrow-layout run stays narrow. How each target reaches the scale:

| target | how |
| --- | --- |
| [`linux-gtk`](https://daybrite.dev/docs/reference/platforms/linux-gtk "toolkit:linux-gtk"), [`macos-gtk`](https://daybrite.dev/docs/reference/platforms "toolkit:macos-gtk") | renders its own snapshot through a scale transform, on any display, a 1× xvfb included |
| [`linux-qt`](https://daybrite.dev/docs/reference/platforms/linux-qt "toolkit:linux-qt"), [`macos-qt`](https://daybrite.dev/docs/reference/platforms "toolkit:macos-qt") | renders the widget into a pixmap with that device pixel ratio |
| [`web-dom`](https://daybrite.dev/docs/reference/platforms/web-dom "toolkit:web-dom") | the driver browser's viewport and device scale factor |
| [`macos-appkit`](https://daybrite.dev/docs/reference/platforms/macos-appkit "toolkit:macos-appkit") | reads the window server's pixels, so the scale is the display's. Where no attached display has it (a CI runner's is 1×), `day launch` creates a HiDPI virtual display for the run and the app opens its window there. Where the window server will not run that display at 2× (GitHub's [macOS](https://daybrite.dev/docs/reference/platforms/macos-appkit "toolkit:macos-appkit") runners), it runs it at 1×, which still holds the whole window: a 1280×800-point capture is then 1280×800 pixels. `DAY_CAPTURE_DISPLAY=native` turns that off; `=virtual` forces it |
| [`windows-winui`](https://daybrite.dev/docs/reference/platforms/windows-winui "toolkit:windows-winui") | reads the window's real pixels at the desktop's scale, frame included. At 100% scaling the default capture is 1280×800, which the Mac App Store also takes |

## Recording

`day::record` captures the taps, edits, selections, row activations, and navigation an app receives and turns them
back into a dayscript. It observes the one point every backend funnels its events through, so it
needs no per-toolkit code.

Record headlessly from the CLI:

```bash
day launch -t macos-appkit --record recording.yaml
```

Drive the app by hand; `recording.yaml` is rewritten as you go and holds everything up to the last
action even if the app is killed. Because it's an ordinary dayscript, you replay it on any target:

```bash
day launch -t android-material --script recording.yaml
```

Or record and replay inside the app. [`day::record::start_into(buffer)`](https://docs.rs/day-app/latest/day/record/fn.start_into.html) streams the script into a
`Signal<String>` you can bind a [`text_area`](https://docs.rs/day-pieces/latest/day_pieces/fn.text_area.html) to; [`day::play_script(&yaml)`](https://docs.rs/day-app/latest/day/fn.play_script.html) replays one in-process
through the same engine `--script` drives. The showcase's **Scripting** page is a working example
(Record, move around, Stop, edit, Play). `exclude_prefix` keeps a UI's own record and stop controls
out of its recording.

The recorder skips the same gestures the engine cannot inject. It captures actions on elements
you gave ids; positional taps, slider drags, and native OS chrome are not recorded, so a recording
is a starting point you edit rather than a pixel-exact replay.

### Logging actions without recording

The same observer can log instead of capture. [`day::record::log_actions(true)`](https://docs.rs/day-app/latest/day/record/fn.log_actions.html), or
`DAY_LOG_ACTIONS=1` on any Day app without a rebuild, echoes every action to stdout in the same
vocabulary and keeps nothing:

```text
dayscript ▸ navigate → dates  "Date & time"
dayscript ▸ tap list-shuffle  "Shuffle"
dayscript ▸ select unit-picker = 1  "Units"
```

The log shows the actions a recording would capture. Use it to preview a walkthrough or
include the interaction sequence in a bug report. The Showcase turns it on at launch; `DAY_LOG_ACTIONS=0`
silences it. Logging and recording are independent: start a recording underneath a log and each
action still prints once, with the prefix naming the mode (`day record ▸`).

## Limits

dayscript can only see what Day owns. It cannot type through the native IME, verify the software
keyboard, drive OS permission prompts or file dialogs, or assert native animations. The project's
practice is scripted coverage for everything Day-side plus a short manual pass per platform for
those native surfaces. A permission prompt can be avoided rather than driven: `day launch --grant
camera` marks the permission allowed on the device before the app starts, on Android and the iOS
Simulator ([the CLI guide](/docs/reference/cli#the-commands)), so a script that takes a photo or records
audio runs the real path. Unit-level testing below the UI has a separate tool: the [mock
toolkit](/contributing/rendering#the-mock-toolkit) runs your Pieces headlessly in `cargo test`.

## Dialogs and file pickers

`day launch --script flow.yaml` defaults to **scripted** Day presentations. Alerts,
confirmations, prompts, action sheets and open/save file pickers enter the same pending
request registry and await the script's explicit answer, but no native dialog is opened.
This avoids stranded system picker windows and exercises the app's real continuation
(including file reads/writes). It does not test the native dialog's appearance, focus,
permissions, filters or document-provider integration.

```yaml
flow:
  - tap: { id: btn_open_file }
  - assert_presented: {}
  - respond: { dismiss: true }
  - assert_text: { id: files_status, text: "open-cancel" }
  - assert_not_presented:
```

Use `respond: { path: "fixture.txt" }` to choose a file, `respond: { text: "Ada" }`
for a prompt, or `respond: { button: 1 }` for a dialog button. Relative paths resolve
under the app's writable temp directory. Requests are never automatically accepted or
cancelled: omitting `respond` leaves the app's future pending.

For native integration tests, launch with `--dialogs native`. The equivalent workflow
input is `launch-env: DAY_TEST_DIALOGS=native`. The CLI flag takes precedence over an
explicit environment value; otherwise script launches supply `DAY_TEST_DIALOGS=scripted`.
Ordinary interactive launches remain native, even though their dayscript engine is enabled.
This policy is independent of `--fast` and requires rebuilding the app with mode support;
older apps ignore the environment setting.

A script or `day drive` can change the policy before opening a dialog:

```yaml
  - dialog_mode: { mode: scripted }
  - tap: { id: btn_prompt }
  - assert_presented: {}
  - respond: { text: "Ada" }
  - assert_not_presented:
  - dialog_mode: { mode: native }
```

The step overrides the launch policy for subsequent presentations. Switching modes with
an unanswered request fails: respond to it first. The policy lasts for the app process or
until another `dialog_mode` step. When `--keep-alive` hands the app over after its scripts,
the CLI switches it back to `native`, so a person using the app sees its prompts. An explicit
`--dialogs` (or `--env DAY_TEST_DIALOGS=…`) keeps that mode instead, for `day drive` sessions
that answer with `respond`; the restore is also skipped while a request is unanswered, and the
CLI says so. Browser hosts initialize the same policy through their host environment.
`assert_presented` and `assert_not_presented` inspect Day's **request registry**, not OS
windows; they do not establish that a native dialog is visible or has physically closed.

Native dismissal remains toolkit-dependent. Android finishes its document-picker activity;
GTK deliberately avoids cancelling already-shown file pickers because that cancellation
reproduced a GTK crash, and Harmony's document-picker bridge currently has no dismissal
hook. Scripted mode prevents those native windows from opening at all. Native-mode tests
on these paths still need user or platform automation for dismissal.

OS permission prompts, authentication UI, external applications, and dialogs opened
directly by third-party code do not use Day's presentation registry and are unaffected.
Use explicit platform permission setup or platform UI automation for those tests.
