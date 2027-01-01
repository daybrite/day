---
navTitle: "CLI"
title: CLI & projects
description: The Day command-line tool, the conventional project layout, Day.toml, and dayscript.
order: 30
section: Reference
---

<!--
Copyright © The Daybrite Project
SPDX-License-Identifier: CC-BY-SA-4.0
-->

Day's command-line tools create, build, run, and package app projects. The same commands support
interactive development and automated checks.

This reference covers the `day` commands and the project settings they use.

## Defaults and errors

Keep the CLI and app framework revision aligned. Replace angle-bracket placeholders and `…`
with your project values before running a command.

| Command or option | Default / requirement |
| --- | --- |
| `build -t TARGET` | Target required; repeatable; debug profile by default |
| `launch -t TARGET` | Target optional; defaults to the host desktop toolkit; debug profile |
| `launch --memory-profile` | true; disable with `--memory-profile=false` |
| `launch --script PATH` | Repeatable; scripted dialogs by default when scripts run |
| `launch --fast` / `--dialogs` | Require `--script`; dialogs accepts `scripted` or `native` |
| `launch --dir DIR` | Requires `--git` |
| `--format json` | NDJSON result events; inspect the current command schema before parsing it |
| `--progress` / `--no-progress` | Progress panel drawn in an interactive terminal outside CI; `DAY_PROGRESS=1` or `0` sets it from the environment |
| `doctor --toolkit TOOLKIT` | Toolkit selector, not necessarily a target ID ([`harmonyos`](https://daybrite.dev/docs/reference/platforms/harmony-arkui "toolkit:harmony-arkui"), not [`harmony-arkui`](https://daybrite.dev/docs/reference/platforms/harmony-arkui "toolkit:harmony-arkui")) |

Exit codes from `ErrKind::exit_code`: 0 success; 1 general failure; 2 invocation/configuration;
3 environment; 4 build/artifact generation; 5 script failure or generated-output drift;
6 signing/notarization; 10 lint findings. Handle the command's result, not just stdout text.

Source: [CLI parser and exit-code map](https://github.com/daybrite/day/blob/main/crates/day-cli/src/cli.rs)
and [target resolution](https://github.com/daybrite/day/blob/main/crates/day-cli/src/targets.rs).

## The commands

`day --help` groups commands by task. Use `day help <command>` for its options and subcommands,
for example `day help icon new`. A target flag is `-t` or `--target`. It takes a target name such
as [`macos-gtk`](https://daybrite.dev/docs/reference/platforms "toolkit:macos-gtk"), or a toolkit alone, which means that toolkit on this machine: `-t gtk` is
`macos-gtk` on a Mac and [`linux-gtk`](https://daybrite.dev/docs/reference/platforms/linux-gtk "toolkit:linux-gtk") on Linux, and `-t dom` is [`web-dom`](https://daybrite.dev/docs/reference/platforms/web-dom "toolkit:web-dom") everywhere. The older
`-p` and `--platform` spellings are no longer accepted; use `-t` or `--target`.
`icon`, `sign`, and `project` require a subcommand; bare `day doctor` runs quick toolchain checks.
`day doctor verify` builds and packages test apps and can take several minutes.

```bash
day new                      # interactive: scaffold an app, a piece, or a part
day new app my-app           # scaffold a new app non-interactively (--no-website: no site config; --no-github: no git repository, .gitignore or workflow)
day project add-target android-material   # add a target to an existing app
day project add-extension widget           # add an iOS/macOS app extension
day localize list|check|add|remove # add --workspace to include member crates’ Fluent catalogs
day prepare                  # render the derived host files (icon catalogs, mipmaps) under build/day/host (--check: CI gate)
day open -t <target>         # prepare, then open the host project in Xcode / Android Studio / DevEco
day icon build              # render platform icons from the source icon
day icon new                # create a seeded source icon and render its platform icons
day icon check              # check for icon drift without writing files (exit 5)
day build   -t macos-appkit  # build one target
day launch  -t macos-gtk     # build + run on a target
day launch  --git <url>      # clone a repository and run the app in it — no checkout needed
day launch  --day-src <path|url>  # run this app against another day, for one build
day launch  --patch-local <checkout>  # run against a local day, piece, or part checkout, for one build (repeatable)
day build   -t macos-appkit --flavor custom  # build the Day-custom.toml flavor of this app (/docs/how-to/flavors)
day pack    -t macos-appkit  # build + sign + produce a distributable artifact (.dmg here)
day sign check              # report release-signing readiness without printing secrets
day rebuild <artifact>       # rebuild a shipped artifact from its provenance and compare the bytes
day lint                     # check ids, Fluent coverage, project shape (--fix applies what it can)
day devices list             # simulators, emulators and phones a mobile target can launch onto
day devices boot -t ios-uikit <id>  # start a simulator/AVD so it can be launched onto
day doctor                   # check toolchains for every target
day doctor verify           # doctor, then scaffold + build + pack a throwaway app per target
day stop --all               # stop running launches (sessions in build/day/sessions.json)
day clean                    # remove all build artifacts (build/, target/, gradle/hvigor outputs); --dry-run lists them
day relaunch --all-running   # stop + rebuild + relaunch — "apply my changes"
day drive -t <t> --steps-json '…'   # drive a running app with dayscript steps
day test -t <t> [FILTER…]    # run the app's #[day::test] cases on a target; --list names them
day patch --local <checkout> # build against a local day (or piece) checkout; repeatable (--check: verify)
day patch --git <url>[@<ref>] # build against a fork of day, for the whole graph; commit the table
day mcp-server               # serve Day tools to AI agents (Model Context Protocol, stdio)
day version                  # print the CLI version, build profile, and git ref (always the commit)
day upgrade                  # install the newest day CLI, the way this one was installed (--check: only report)
```

`--flavor <name>` applies to every command, not only `build`: it layers `Day-<name>.toml` over
`Day.toml` so one source tree ships as several apps. [Build flavors](/docs/how-to/flavors) covers the
file and what each key changes.

`day patch --local <checkout>` writes the local source overrides and the path
`build/day/local/Cargo.lock` to `.cargo/config.toml`. Cargo uses this development lockfile
until you remove the generated config. The project's `Cargo.lock` keeps its published pins.
Run `day patch --check` to verify the sources and upgrade an older Day-generated local config.
Use `day patch --status` for a read-only report of the current resolution mode, active
lockfile and independent workspace lock check. Add `--format json` for scripts. A missing
lock or failed release check returns exit code 1.
[Developing Day and an app together](/contributing/local-development) covers multiple checkouts,
one-off builds, forks, and checking the release lock before publishing.

`day pack` produces a standalone, installable package per [target](/docs/reference/glossary#target). See
[Packaging & distribution](/docs/how-to/packaging) for formats, signing, and CI:

| target | artifact |
|---|---|
| [`macos-appkit`](https://daybrite.dev/docs/reference/platforms/macos-appkit "toolkit:macos-appkit") | `.dmg` (codesign → notarize → staple) |
| [`ios-uikit`](https://daybrite.dev/docs/reference/platforms/ios-uikit "toolkit:ios-uikit") | `.ipa` (App Store export; without signing config, an unsigned device `.ipa` named `<stem>-ios-uikit-unsigned.ipa`) |
| [`android-material`](https://daybrite.dev/docs/reference/platforms/android-material "toolkit:android-material") | `.apk` + `.aab` (release-signed) |
| [`linux-gtk`](https://daybrite.dev/docs/reference/platforms/linux-gtk "toolkit:linux-gtk") / [`linux-qt`](https://daybrite.dev/docs/reference/platforms/linux-qt "toolkit:linux-qt") | single-file `.flatpak` bundle **and** a `.appimage` |
| [`windows-winui`](https://daybrite.dev/docs/reference/platforms/windows-winui "toolkit:windows-winui") | self-contained `.msix` + NSIS `-setup.exe` |
| [`harmony-arkui`](https://daybrite.dev/docs/reference/platforms/harmony-arkui "toolkit:harmony-arkui") | `.hap` |
| [`web-dom`](https://daybrite.dev/docs/reference/platforms/web-dom "toolkit:web-dom") | none — `day build` already emits a self-contained static `dist/` |

Run `day new` with no arguments to be walked through choosing what to create (app / piece / part) and
which platforms and [toolkits](/docs/reference/glossary#toolkit) to support. Every question has an equivalent flag, so the same choices
can be made non-interactively, e.g. `day new app my-app --toolkit ios-uikit --toolkit macos-appkit
--appid com.example.myapp --title "My App"`. Before Day 1.0, scaffolds depend on the Day crates
from crates.io with `"0.*"`. Commit `Cargo.lock` to retain a tested dependency set; `--git`
takes dependencies from the day git repository instead.

`--appid` has to name an id every chosen target accepts, since one id serves them all. Android and
HarmonyOS read it as a Java package name, so each segment starts with a letter and carries no
hyphen (`io.github.fair_starter`, not `io.github.fair-starter`); Apple also takes hyphens. `day
new` refuses an id a chosen target would reject, and derives one that works when the flag is
left out.

`day new app` scaffolds a small working starter: Welcome, an Items list with a name-and-done
editor, and Settings. It uses one main window, saves items and the last navigation section,
and includes [locales](/docs/reference/glossary#locale) and a portable [dayscript](/docs/reference/glossary#dayscript)
smoke test (`day launch -t <target> --script dayscript/demo.yaml`). Day derives native build
projects under `build/`; app-owned host sources and configuration stay under `platform/`.
A GitHub Actions workflow builds and tests the declared targets through the shared
[`dayapp.yml`](/docs/how-to/github-actions) workflow
as soon as the repository is pushed. The interactive run asks whether to set that repository up:
yes initializes git in the new directory and ships `.gitignore` with the workflow, no leaves all
three out. `--github` and `--no-github` answer for it; `--no-input` takes yes. The scaffold
comes from a **template**: a plain
directory tree whose file contents *and paths* are rendered with mustache-style placeholders:

| placeholder | what it renders to |
|---|---|
| `{{name}}` | the cargo package name, lowercase kebab |
| `{{repo}}` | the name as typed, case intact — the scaffold directory and the Pages path |
| `{{repo_no_hyphens}}` | the name as typed with hyphens removed, preserving case (`App-Name` → `AppName`); no other normalization |
| `{{ident}}` | the crate's Rust extern name (hyphens → underscores) |
| `{{snake}}` / `{{pascal}}` | a snake_case stem and its PascalCase form |
| `{{title}}` | the app's display name |
| `{{id}}` | the application id, reverse-DNS |
| `{{org}}` | the id's organization segment, which the generated website claims as its Pages host |
| `{{scheme}}` | the deep-link scheme derived from the name |
| `{{day_dep}}` / `{{day_build_dep}}` / `{{day_piece_deps}}` | dependency lines for the source the app was scaffolded against (git, crates.io, or a local checkout) |
| `{{targets_toml}}` | the chosen targets, quoted, for `Day.toml` |
| `{{targets_list}}` | the same targets bare, for a CI workflow's `targets:` input |
| `{{day_ci_version}}` | the `day-version` a CI workflow installs: the release or git pin the dep names, else `main` |
| `{{deploy_web}}` | `true` when [`web-dom`](https://daybrite.dev/docs/reference/platforms/web-dom "toolkit:web-dom") is among the targets, for a CI workflow's `deploy-web:` input |
| `{{first_target}}` | the first chosen target, for the commands a README prints |

The built-in template is embedded in the
CLI (a fresh `cargo install day-cli` scaffolds offline); bring your own with:

```bash
day new app my-app --template ./my-template          # a local directory
day new app my-app --template https://github.com/you/tpl#v1   # a git repo (optional #ref)
```

`day new piece` also writes `demo/` beside the crate: the same app template, cut to one page that
shows the piece, with a `dayscript/demo.yaml` walkthrough. A native piece's demo targets the
platforms its toolkits draw on, and a composite piece's demo targets all of them. The demo depends
on the piece by path, so `day launch -t <target> --script dayscript/demo.yaml`, run from `demo/`,
builds the code you are editing. `--no-demo` leaves it out.

`day new --describe` prints the questions themselves (every kind's fields, their options, and the
flag each one fills) as a versioned JSON document. It takes no project, so an editor can read it
to build its own New Project dialog without copying the target list into a second place. The VS
Code extension's wizard is rendered entirely from it.

```bash
day new --describe | jq '.kinds[] | {id, fields: [.fields[].id]}'
```

Template conventions: a trailing `.hbs` on a filename is stripped after rendering (use
`Cargo.toml.hbs` so tooling doesn't mistake the template for a Rust package), `_gitignore`
becomes `.gitignore`, `_vscode/` and `_github/` become `.vscode/` and `.github/`, non-UTF-8 files
(icons) copy verbatim, and an unknown `{{placeholder}}` is an error rather than silent empty
output. A literal `{{` is written `\{{`, which is what a GitHub Actions expression in a template's
workflow needs (`flavors: $\{{ github.ref }}` scaffolds as `flavors: ${{ github.ref }}`), and
`{{!-- a note --}}` is a comment the scaffolded app never sees. Files under `platform/<os>/` belong
to that OS's targets and are only scaffolded for targets that need them.

A template can keep or drop part of a file with `{{#if name}} … {{else}} … {{/if}}`: the first
part is kept when the placeholder's value is not empty, and the `{{else}}` part, which is
optional, when it is empty. `{{#unless name}} … {{/unless}}` is the reverse. Blocks nest, and a
block tag alone on its line leaves no blank line behind. These tags and their whitespace rules
follow Handlebars; its other syntax (`{{#each}}`, partials, helpers) is an error that names the
tag.

A template repository's own `.git`, `target/` and `.github/` are skipped on load: the workflows
under `.github/` are that repository's CI, and the ones a scaffolded app should get travel as
`_github/`.

Add a platform later with **`day project add-target <target>`** (repeatable / comma-separated):
it appends the target to `Day.toml`'s `[app] targets` array (via toml_edit, so your comments
and formatting survive) and materializes app-owned native host sources from the template,
never overwriting existing files. Pass the same `--template` the app was created with if it
wasn't the built-in one. Build project files are derived on demand: Apple `.xcodeproj`
folders under `build/day/xcode/`, Android Gradle files under `build/android/`, and HarmonyOS
hvigor files under `build/day/harmony/project/`.

Add `--persist-native-project` to `add-target` to create a checked-in project under
`platform/` for manual customization; existing projects take precedence. The older
`--persist-xcode-project` spelling remains an alias. `day open -t android-material` (or another
native target) prepares and opens the selected project; `--print-path` returns its path
without opening the IDE. Edits to generated files are disposable; edit a persistent
project when Day's configuration cannot express the customization you need.
Apple projects require `project.xcproj`; Day does not migrate older native project layouts.

Add an iOS or macOS app extension (a widget, a share extension, a Safari web extension, and
[more](/docs/how-to/app-extensions)) with **`day project add-extension <kind>`**: it declares the
extension in `Day.toml` and writes starter Swift under `platform/<os>/<Name>/`;
`--list` shows every kind.

Use `day sign check` to check signing configuration, or `day sign status <id>` to query a
notarization submission. See [signing configuration](/docs/how-to/packaging#signing-configuration).

CI and editor integrations check for the commands they need. If a command is unavailable,
update the CLI from the same Day checkout or Git revision as the integration. Metadata JSON
and MCP tool names remain stable.

### Running a repository directly

`day launch --git <url>` runs an app you haven't checked out. It clones the repository, finds the
Day project inside it, and launches that. With no `-t`, it builds for your host's default
toolkit, so trying a sample app is one command:

```bash
day launch --git https://github.com/daybrite/Day-Rise.git
day launch --git https://github.com/daybrite/Day-Rise.git@main       # a branch, tag, or commit
day launch --git https://github.com/daybrite/Day-Skies.git -t ios-uikit --env WEATHER_MOCK=1
```

The checkout is cached per URL and ref, under `$XDG_CACHE_HOME/day/git/…` when that's set and
your platform's cache directory otherwise (`~/Library/Caches/day` on macOS, `~/.cache/day` on
Linux, `%LOCALAPPDATA%\day\cache` on Windows). Every run prints the path:

```text
     Cloning daybrite/Day-Rise @ main
    Checkout ~/Library/Caches/day/git/github.com/daybrite/Day-Rise/main
  Defaulting macos-appkit (no --target given)
    Building macos-appkit (xcodebuild Debug, macosx)
   Launching macos-appkit
```

The first run downloads and compiles every dependency, which takes a few minutes. In a terminal,
a two-line progress panel under the status lines shows the current step and how long it has
taken, with what the tool is working on beneath. While git clones or cargo compiles, the bar fills
and the panel counts the work done and estimates how long is left; when one crate or the final
link holds the build for a while, the second line shows how long it has been at it:

```text
   Compiling ━━━━━━━━━━━━━━━━━━━━━━━━━━╸─────────────  65%  448/513  1:04  about 40 s left
             day-piece-webview · day-piece-lottie · day-showcase
```

Each step that finishes leaves one line behind, such as
`Compiled 513 build units in 2:39`. The panel isn't drawn when the output goes to a file or a
pipe, or in a CI job (`CI` or a CI service's own variable is set), where each redraw would land
in the log as a line of its own. Pass `--no-progress` to turn it off in a terminal, or
`--progress` to draw it anyway; `DAY_PROGRESS=0` and `DAY_PROGRESS=1` do the same from the
environment. Under `--verbose` the panel gives way to each tool's full output.

That path is a working checkout, so `cd` there and start editing. The build tree lives inside it,
which is why the second run is an incremental compile rather than a fresh one. A later run
fetches and fast-forwards; once you've edited or committed in the checkout, it stops updating and
builds what's on disk, telling you so. Nothing is ever reset or force-updated. `Cargo.lock` is the
one exception: building here is what rewrites it, so it doesn't count as your edit, and it's
discarded when an incoming commit carries a new one. `--dir <d>` clones somewhere you name instead
of the cache, and `day stop --project <that path>` ends a `--detach`ed run.

Each ref gets its own checkout, and a build tree runs to a couple of GB per target, so
`Day-Rise.git` and `Day-Rise.git@main` cost twice what one of them does; pick a spelling and keep
to it. `day clean` works on projects, not on this cache; to reclaim the space, delete the printed
directory, or all of them at once:

```bash
rm -rf "${XDG_CACHE_HOME:-~/Library/Caches}/day/git"    # ~/.cache/day/git on Linux
```

For a repository holding more than one Day project, `--project` selects one by its path within the
repo; without it, an ambiguous repository lists what it found.

`--script` works too, and a relative path that isn't in your current directory is looked up in the
checkout, so a repository's own walkthrough runs by the name it has there:

```bash
day launch --git https://github.com/daybrite/Day-Showcase.git --script dayscript/walkthrough.yaml
```

`--git` builds and runs code from a URL. Pass URLs you trust, the same way you would with
`cargo install --git`.

### Trying another version of Day itself

`--day-src` points the app's `day` dependencies somewhere else for one build. It takes a path to a
day checkout, or a git URL with an optional `@<ref>` — a branch, a tag, a commit, or someone else's
fork. It's on `day build` and `day launch` both, since answering "does this branch fix the bug?"
means building with each version and looking at both:

```bash
day launch --day-src ../day                                               # a local checkout
day launch --day-src https://github.com/daybrite/day.git@experimental-nav  # a branch
day launch --day-src https://github.com/someone/day.git@fix-482            # a PR fork
```

`--patch-local <checkout>` is the same idea for anything `day patch --local` takes: a day checkout,
or an external piece or part the app depends on, each recognized by what it carries. It
repeats, and it sits beside `--day-src`, so a framework branch and the piece you are changing
against it can be tried in one run:

```bash
day launch --patch-local ../day                                            # same as --day-src ../day
day launch --patch-local ../day-piece-lottie                               # just the piece
day launch --day-src https://github.com/daybrite/day.git@experimental-nav \
           --patch-local ../day-piece-lottie                               # a branch, plus the piece
```

`--day-src` and `--patch-local` apply only to this build or launch. Day passes Cargo a
temporary configuration with its own lockfile in `build/day/day-src/<slug>/Cargo.lock`.
The slug identifies the combination of checkouts. The first build starts with a copy of the
project's `Cargo.lock` when present and updates the patched dependencies. Subsequent builds
with the same checkouts reuse the result. A different checkout gets its own lock.
If you already use `day patch --local`, the flags take precedence for this run.
The release and persistent development lockfiles stay untouched.

Each combination of sources gets its own build tree under `build/day/day-src/<slug>/`, so two
versions can be compared without either one's compile throwing away the other's:

```text
     Day src https://github.com/daybrite/day.git @ main
    Checkout ~/Library/Caches/day/git/github.com/daybrite/day/main
     Patched 33 crate(s) → https://github.com/daybrite/day.git @ main
   Launching macos-appkit
```

Both apps can run at once, and in a debug build each window's title says which framework it came
from — `Day Rise (0.1.0+main-2d77edbf/appkit)` beside `Day Rise (0.1.0+day-4aea8304/appkit)`.
Switching back to a version you've already built is an incremental compile, not a fresh one.

On Android and HarmonyOS only the Rust half is isolated; Gradle and hvigor keep their own shared
build directories, so the packaging step re-runs when you switch. And `day pack` takes neither
`--day-src` nor `--patch-local`, so a shipped artifact always records the framework that built it.

`day launch` streams the app's stdout/stderr back to your terminal and can drive it with a script:

```bash
# run a dayscript walkthrough after launch, capturing localized screenshots
day launch -t macos-gtk --script dayscript/walkthrough.yaml --locale fr

# capture variants of the same walkthrough: `--variant` names the screenshot subdirectory
# (build/day/screenshots/<target>/<variant>/) and DAY_THEME forces the theme on every backend
day launch -t macos-gtk --script dayscript/walkthrough.yaml --variant dark --env DAY_THEME=dark

# variant loops share one binary: build once, then
# `--skip-build` reuses the artifact — on iOS this pays xcodebuild once instead of per variant
day build -t ios-uikit
day launch -t ios-uikit --skip-build --script dayscript/walkthrough.yaml --variant dark --env DAY_THEME=dark

# --record captures what you do into a replayable dayscript: drive the app by hand, and the file
# is rewritten continuously (see the dayscript "Recording" guide)
day launch -t macos-appkit --record recording.yaml

# --grant marks a permission allowed on the device before the app starts, so a script that uses
# the camera never meets the OS prompt it cannot dismiss (Android and the iOS Simulator)
day launch -t android-material --grant camera --script dayscript/capture.yaml
```

`--grant` takes the portable names from `[permissions]` in `Day.toml` (`camera`, `microphone`,
`photos`, `location-when-in-use`, …) and sets the device's own consent record between the
install and the start: `pm grant` on Android, `simctl privacy grant` on the iOS Simulator. A
target with no tool for it refuses the flag before building: HarmonyOS, a physical iPhone, macOS,
the web, and the camera on the simulator, which has no camera at all. The
[permissions guide](/docs/how-to/guide-permissions#testing-past-the-prompt) has the details.

CI runs each showcase walkthrough once per theme × locale (`light`/`dark` × en/fr/ar/zh-CN) with
one command: `day launch --themes light,dark --locales en,fr,ar,zh-CN --script …` builds once and
expands the matrix internally, naming each run's variant `<theme>` (for the default locale) or
`<theme>-<locale>`. The [gallery](/examples) lets you flip every screenshot between those variants.

A scripted run captures the desktop toolkits and the web build at 2560×1600 pixels, a
1280×800-point window at 2×. `--capture-size 2880x1800`, the `DAY_CAPTURE_SIZE` variable, or a
`[screenshots]` table in `Day.toml` changes it, and `window` captures at the app's own
`[window]` size ([capture size](/docs/how-to/dayscript#capture-size)).

### Simulators, emulators, and devices

For HarmonyOS, run `day devices boot -t harmony-arkui --headless` to start the configured
Oniro image without a window. It always waits for boot readiness, so `--wait` is accepted but
unnecessary. There is one image, and its screen is whatever size the emulator is given, so
`--device` names a panel rather than a device: `phone` (360x720, the default), `tablet`
(1280x800), or a literal `WxH`, and `--orientation` turns it. `ID` and `--os` are rejected for
this target.

On Android, `--orientation portrait` or `landscape` pins the display, and the pin stays in the
virtual device's data across reboots. `day devices boot -t android-material --orientation auto` releases
it, so turning the emulator turns the app again.


Without a device flag, a launch goes to every runtime of that kind it can see: every booted iOS
simulator, every connected Android device and emulator. That suits a capture sweep. To target one
phone, name it with a flag. Selection is one flag per runtime, so a single command can send each
`-t` somewhere different:

| Flag | Selects | Find them with |
| --- | --- | --- |
| `--ios-device <name\|udid>` | a physical iPhone or iPad | `xcrun devicectl list devices` |
| `--ios-simulator <name\|udid>` | one booted simulator | `xcrun simctl list devices booted` |
| `--android-device <serial>` | one device or emulator | `adb devices` |
| `--ohos-device <key>` | one [OpenHarmony](https://daybrite.dev/docs/reference/platforms/harmony-arkui "toolkit:harmony-arkui") device or emulator | `hdc list targets` |

Or ask Day, which lists all three from any directory:

```bash
day devices list                      # every mobile target
day devices list -t ios-uikit         # just one
day --format json devices list        # for editors and scripts

# start something to launch onto: a simulator, an AVD, or the OpenHarmony emulator
day devices boot -t ios-uikit  C4C903E3-95E1-40F3-A3F8-45D3EAE035BB
day devices boot -t android-material Pixel_9_API_36

# and stop one when you are done with it
day devices shutdown -t ios-uikit  "iPhone 16 Pro"
day devices shutdown -t android-material Pixel_9_API_36
```

Booted simulators, attached phones, running emulators and reachable hdc targets come back under
`devices`; simulators and AVDs that exist but are not running come back under `bootable`. Both
halves name the flag that selects a device, so an editor can show a row for one before it has
booted. A target whose toolchain is missing reports `available: false` with a note, instead of
looking like nothing is plugged in.

`day devices boot` starts one of the `bootable` entries. On iOS an app cannot be installed onto a
shut-down simulator, so boot one before `day launch`. With `--wait`, booting an Android emulator
also turns off its "isn't responding" and crash dialogs and its "Viewing full screen" hint, as
`day launch` does on every emulator, so they stay out of screenshots. Physical devices keep their
own settings.

`--headless` boots with no window, which is what a CI runner wants: it starts an Android emulator
without one and keeps the iOS simulator's UI app closed. Leave it off at a desk, where the boot
opens that app so you can watch your app arrive.

`day launch` restarts an Android emulator that `day devices boot` started if it stops answering.
When adb still cannot reach the emulator after a reconnect, the launch stops it, boots the same
AVD under the same serial, and continues with the install. A headless emulator on a CI runner
occasionally freezes like this between two walkthrough variants. An emulator started some other
way is left running, and the launch reports the problem instead.

Which app shows the simulator depends on the Xcode. Up to Xcode 26 it is `Simulator.app`, opened
directly. Xcode 27 replaced it with **Device Hub**, which shows the one device it is told about,
so Day opens it on the device being booted
(`open -a DeviceHub.app "devices://manage/select?id=<udid>"`). Day picks whichever the selected
Xcode ships, and `day doctor` names it as `simulator-ui`.

`day launch -t ios-uikit` brings that window up too when it is launching onto a single simulator,
so an app started against an already-booted device is something you can watch. A run that targets
several simulators at once (a capture sweep) opens none of them.

Device Hub shows nothing for a device that is still booting and does not correct itself
afterwards, so a boot that is going to open a window waits for the device first. `--headless`
skips both the wait and the window.

To tap and type in the app, use a simulator on iOS 18 or newer. Device Hub shows a simulator on
iOS 17 or older but can't send it touches or keys, so Day prints a warning when it opens one.

> [!WARNING] Experimental: iOS simulators on Linux
> On Linux the same commands list, boot, and stop the simulators of
> [x86Sim](https://github.com/x86sim/x86sim), which run without a window. `day devices boot` prints
> the command that shows one. See [iOS on Linux](/docs/how-to/guide-ios-linux).

`day devices shutdown` is the other direction. Both spellings of an Android emulator work — the adb
serial the listing reports, or the AVD name you booted it by — and the command waits until the
emulator has gone, so the next listing describes the machine you are about to act on. Stopping
something that is already stopped succeeds. Physical phones are refused; unplug one instead. The
OpenHarmony emulator has no stop yet; close its window.

`--android-device` and `--ohos-device` take precedence over `ANDROID_SERIAL` and
`DAY_OHOS_TARGET`, so an exported value keeps working as the default and the flag overrides it for
one run. `--device` names the device for every mobile platform launched: an iOS simulator
name or UDID, an Android serial, or an OpenHarmony key, with a platform's own flag taking
precedence. A device named any of these ways must be connected and ready, or the launch fails
before building; it never falls back to another device.

Whichever device a run names is also the one its dayscript talks to and its screenshots come
from; the port forward and the capture follow the selection rather than whichever device
enumerated first.

```bash
# every booted simulator — the default, and what a screenshot sweep wants
day launch -t ios-uikit

# one booted simulator, by name or UDID
day launch -t ios-uikit --ios-simulator "iPhone 16 Pro"

# a physical iPhone
day launch -t ios-uikit --ios-device "iPhone 13 mini"

# one Android device or emulator, by adb serial
day launch -t android-material --android-device 19091FDF600BAY

# one OpenHarmony device or emulator, by hdc connect key
day launch -t harmony-arkui --ohos-device 127.0.0.1:55555

# both phones at once, from one command, with the logs interleaved
day launch -t ios-uikit    --ios-device "iPhone 13 mini" \
           -t android-material  --android-device 19091FDF600BAY

# start them and get the shell back rather than staying attached to the logs
day launch -t ios-uikit --ios-device "iPhone 13 mini" --detach

# drive a device run with a dayscript, the same as a simulator run
day launch -t ios-uikit --ios-device "iPhone 13 mini" --script dayscript/demo.yaml

# a phone and a desktop together, to compare the same screen side by side
day launch -t ios-uikit --ios-device "iPhone 13 mini" -t macos-appkit
```

Every target reports the same way. Day reports each step itself, and the tools underneath it
(`adb`, `devicectl`, `simctl`) stay quiet unless they fail, at which point their output is the
diagnostic. The two-phone command above prints:

```text
     Signing Showcase.app (Day Showcase iOS Development)
  Installing ios-uikit on iPhone 13 mini
   Launching ios-uikit (dev.daybrite.showcase) on device iPhone 13 mini
  Installing android-material on 19091FDF600BAY
   Launching android-material (dev.daybrite.showcase) on 19091FDF600BAY (arm64-v8a)
```

and then streams both apps' stdout and stderr, each line prefixed with the target it came from
(`[ios-uikit]`, `[android-material]`), so two phones running at once read apart. Ctrl-C stops the run
and takes the log watchers with it.

### What a physical [iOS](https://daybrite.dev/docs/reference/platforms/ios-uikit "toolkit:ios-uikit") device needs

Naming `--ios-device` also changes the build: the `iphoneos` SDK instead of the simulator's, and
signing against a real identity, where a simulator build signs ad-hoc. Day signs the bundle after the build
against a development provisioning profile installed for the app's bundle id. The profile supplies
both the signing identity (matched by fingerprint, so a machine holding several development
certificates picks the right one) and the entitlements, so the signature cannot claim something its
profile does not grant.

So the prerequisites are a paired device and a profile that covers this app and lists that device.
Install one by double-clicking the `.mobileprovision`; without a match, the launch stops and says
so rather than falling back to a simulator. Push is the case where the two halves have to agree:
if `Day.toml` declares `notifications`, the build fails when the profile has no `aps-environment`,
instead of installing an app that cannot register.

Pressing Run in Xcode needs one thing more, because Xcode signs during the build rather than after
it: a development team. Set it in `platform/ios/DayApp.local.xcconfig`, which `DayApp.xcconfig`
includes last and `.gitignore` already covers:

```text
DEVELOPMENT_TEAM = ABCDE12345
```

That file belongs to your checkout, so a fork can sign with its own team, and with a bundle id its
profile covers, while the committed project stays as it is.

Apple reports a locked device as `RequestDenied`; Day translates it:

```text
[ios-uikit] the device is locked — unlock it and run again (iOS will not launch an app onto a locked screen)
```

Installing works on a locked phone; launching does not.

## Checking the machine

`day doctor` reports what each toolkit needs and what's missing. `day doctor verify` tests the answer by
doing the work: it runs the doctor checks, then for every target this machine supports it scaffolds
a throwaway app in a temporary directory, builds it, and packages it. Each target's build time and
packaged size are printed at the end.

```bash
day doctor verify                                   # every target this machine can build
day doctor verify -t ios-uikit,macos-appkit         # only these
day doctor verify --no-pack --profile release       # stop after the build; use the release profile
day doctor verify --day-version latest              # the newest release, not the CLI you have
```

Run it with no arguments and a target whose prerequisites are missing is skipped, with the same fix
line `day doctor` would print. Name targets with `-t` and a missing prerequisite is an error
instead, since you said those targets work here. `--strict` fails the run on any target this
machine could have checked but isn't set up for (a target that only builds on another OS is never
counted).
The scheduled workflow in the `day` repository uses it to check each platform-toolkit pair
against a freshly installed CLI. Under GitHub Actions the per-target table goes to the job summary.

The scaffolded projects are deleted at the end unless you pass `--keep`.

### Checking a specific version of Day

`--day-version` picks which Day to verify. It sets both halves (the `day` CLI that
scaffolds, builds, and packs, and the `day` your app depends on), so you never test one against the
other:

```bash
day doctor verify --day-version main       # the main branch on GitHub
day doctor verify --day-version X.Y.Z      # that release
day doctor verify --day-version latest     # the newest release on crates.io
day doctor verify --day-version a1b2c3d    # that commit
```

Unless the CLI you're running is already the version you named, the command installs it into the run's
temporary directory (`cargo install`), so nothing on your PATH changes. The same spec goes to
`day new --day-version`, which is available on its own if you only want to pin a project:

```bash
day new app my-app --day-version main       # day = { package = "day-app", git = "…", branch = "main" }
day new app my-app --day-version X.Y.Z      # day = { package = "day-app", version = "X.Y.Z" }
```

A release selects the matching crates.io version. Add `--git` to select its `vX.Y.Z` Git tag
instead. A branch or commit selects the Git source automatically.

## Upgrading the CLI

`day upgrade` installs the newest version of the `day` CLI. `day upgrade --check` reports whether
there is one and installs nothing; add `--format json` to read the answer from a script.

```bash
day upgrade --check
day upgrade
```

The command updates `day` from the place it was installed from, and prints the `cargo` command it
runs. Cargo compiles the new version, which takes a few minutes.

| Installed with | What `day upgrade` does |
| --- | --- |
| `cargo install day-cli` | Installs the newest crates.io release |
| `cargo install --git … --branch <name>`, or the default branch | Rebuilds from the newest commit on that branch |
| `cargo install --git … --tag <tag>` or `--rev <commit>` | Stops, because a tag or commit stays at one version |
| A checkout of the `day` repository | Stops and names the checkout to update |
| Anything else, such as a downloaded binary | Stops, because Cargo has no record of installing it |

When it stops, it changes nothing, prints how to update that installation, and returns exit code 3.
To move any of them to the newest release, run `cargo install day-cli --force`.

`day upgrade` changes the CLI only. An app keeps its Day version in `Cargo.lock`; run
`cargo update` in the app to move it.

Other commands check crates.io in the background and mention a newer release when they finish.
Set `DAY_NO_UPDATE_CHECK=1` to turn that check off; `day upgrade` still works.

## The conventional project

A Day project is a normal Cargo package plus a small `Day.toml`: the project marker and the home of
everything Day-specific. `name` and `version` are derived from Cargo.toml's `[package]` and never
restated, so identity can't drift. Any `[app]` property can be overridden per platform, per toolkit,
or per target (`[app.ios]`, `[app.qt]`, `[app.macos-appkit]`), with the most specific table winning.
The build tool reads the resolved values when it derives platform metadata (an Android build's label
and applicationId, for example).

```toml
# Day.toml
schema = 1

[app]
id = "dev.daybrite.showcase"
title = "Day Showcase"
build = 1
targets = [
  "macos-appkit",
  "macos-gtk",
  "macos-qt",
  "ios-uikit",
  "android-material",
]

[window]
width = 480
height = 640

# Example: a different display title on iOS only.
[app.ios]
title = "Showcase Mobile"
```

`[app] tint` sets the app's accent color on every platform, as one hex color
(`tint = "#0A84FF"`) or one per appearance (`tint = { light = "#0A62D0", dark = "#5AA9FF" }`).
Each toolkit applies it through its own theme; see [the app tint](/docs/reference/color#the-app-tint).

`[window]` sets the main window's size and minimum size in points (`width`, `height`,
`min_width`, `min_height`). The generated `res::window_options()` carries them into the desktop
window, and `day build` writes them into the Android manifest and the iOS Info.plist, so a
resizable window on any platform starts and stops at the same sizes.

`day metadata` prints the project's identity, targets, and per-target resolved values;
`--json` emits a versioned, machine-readable envelope (this is what the VS Code extension
consumes instead of parsing Day.toml itself, and it also carries the full target catalog).
`day lint` validates the manifest's structure. Unknown targets and override tables that name
no known platform/toolkit/target are findings, and so is an `[app] id` a declared target does not
accept: `day::lint::app-id` resolves the id per target and holds Android and HarmonyOS to a Java
package name, which is the check `day new` runs on `--appid`.

### Releasing a new version

`day metadata --version-bump patch|minor|major` moves the app to its next release: the
version in Cargo.toml (the app's own `[package] version`, or the `[workspace.package] version` it
inherits) and the `[app] build` number in Day.toml, which every store requires to grow with each
upload. `--version-set X.Y.Z` and `--build-set N` set either one directly; a new version takes the
next build number unless `--build-set` names one. The edits keep both files' comments and layout,
and Day refreshes the workspace `Cargo.lock` offline. When a Day-generated local checkout
patch is active, the version bump runs Cargo outside its configuration directory to update
the release pins. A later local build updates the development lockfile.

The git flags turn the change into a release:

```sh
day metadata --version-bump minor --git-commit                 # commit "v2.3.0"
day metadata --version-bump minor --git-commit-comment "Ship"  # commit with that message
day metadata --version-bump minor --git-tag                    # commit, and tag it v2.3.0
day metadata --version-bump minor --git-push                   # commit, tag, and push both
```

Each flag implies the ones above it. The worktree must be clean, and the tag must not exist yet;
both are checked before any file changes. The push is atomic, so the branch and the tag reach the
remote together or not at all, and it goes to the current branch's upstream (else `origin`). Git
runs attached to your terminal, so a credential prompt, an SSH passphrase or a signing PIN is asked
and answered there as it would be outside Day. When a step fails, the error says what already
happened and the command that finishes the job.

## Store listings

An app that ships to the App Store or Google Play keeps its whole listing in `store/storefront.toml`
(or `store/storefront.yaml`, the same tree in YAML): the submission info, the text in every locale, and
the screenshots each listing shows. The text is `[storefront.metadata]` (the default locale) with
a table per other locale carrying what differs, `name`, `subtitle`, `short`, `description`,
`keywords` (a list), `release-notes` and the URLs; a target's or a store's own `metadata` table
specializes the wording for that storefront; any field may be `<field>-ref = "store/…"`, a
project file holding the text; and a locale may live in `store/storefront.<tag>.toml` beside the main
file. `day new app` scaffolds it for any app with a mobile target, `day store init` adds it to an
existing one, and `day store migrate` folds the older `store/<locale>/*.txt` layout into it.

The two stores differ in field names, length limits (release notes: 4000 characters on the App
Store, 500 on Google Play), which fields exist, and how a locale is spelled (`zh-CN` here is
`zh-Hans` to Apple). `day store stage` resolves all of it, generating a ready-to-run
fastlane project per target under `build/day/store/<target>/`, with `validate` and `upload` lanes.
`day pack` runs the same generation, so a packaged build already has its listing beside it.

`day lint` checks the listing against the stores' rules before an upload can reject it: length
limits per store, the fields each store's record cannot do without, URL format, leftover `TODO`
placeholders, and locale parity with the app's translations, so a new app locale also requires a
listing in that locale. Each finding names its place, `store/storefront.toml [storefront.metadata.fr]
description` or the referenced file.

`day store export` writes the listing resolved per target, store and locale as one JSON document,
with the stores' rules in force, which is what the app's website is built from and what a release
carries as `storefront.json`. `day store stage` refuses a listing with any lint error, and
placeholder text unless `--allow-placeholders`. Everything the CLI knows about a store is data
(`store-rules.toml`: label, targets, layout, fields and limits, locale spellings, screenshot
sizes), replaceable with `--rules FILE`, `DAY_STORE_RULES` or a project's `store/rules.toml`. See
[App Store Submissions](/docs/how-to/app-store-submissions) for account setup and release uploads.

The listing's screenshots come from the walkthrough's captures, chosen in `store/storefront.toml`
`[storefront.<target>.<store>.screenshots]`: per device kind (or `default`), the `screenshot:`
steps to show, in order, each in the light theme or `{ name = "…", theme = "dark" }`; the
target's own `[storefront.<target>.screenshots]` is what its website page shows, one row per
device kind. Submission metadata sits beside it in `submission-info` tables, shared, per target
or per store. `day screenshot index` resolves that into
`gallery.json`, `day store screenshots <gallery.json | URL>` checks each list against the
store's sizes and coverage rules (the rules file the CLI embeds; `--rules FILE` names another),
and `day store stage --screenshots <gallery.json | URL>` places it where fastlane uploads it. See
[Store listings](/docs/how-to/store) for the full field table and the credential variables.

`day screenshot pack --root <tree>… --out screenshots.tar.xz` bundles capture trees as a
plain tar.xz of uncompressed PNG files, about a ninth of the PNG files' size, opening with a
`SHA256SUMS`; `--index` carries a merged `gallery.json` inside and `--each <dir>` also writes one
bundle per tree. `day screenshot unpack screenshots.tar.xz --out <dir>` verifies every file and
writes the captures back as compact PNG files; `--check` verifies only. See
[Screenshot bundle](/docs/reference/screenshot-archive) for the format.

In CI, `day lint --strict` turns any finding into a failure (exit 10). A fresh scaffold trips one
rule, because the listing text it ships is still `TODO`. Pass `--allow store-placeholder` to let
that one code stand while every other rule still fails the run. An allowed code is still reported,
as one line carrying its count and a sample, so an `--allow` nobody has revisited stays visible.

## Linting

`day lint` reads the project's sources, catalogs and manifest, and reports what it finds. Each
finding carries a code you can `--allow`, and the file, line and column it is about:

```text
error   day::lint::unknown-route     navigate: route "settings/theme" starts with "settings", which no `.item(…)` or `routes! { … }` declares (src/lib.rs:88)
warning day::lint::unused-key        resource/locales/en: history_hint is never referenced (resource/locales/en/app.ftl:434)
```

A finding is an **error** when it names something that does not exist, or that will misbehave once
the app runs: a [route](/docs/reference/glossary#route) nothing declares navigates nowhere, an undeclared permission terminates the
app on iOS, an unknown target in `Day.toml` is not read. Coverage gaps and store copy are
**warnings**. Both kinds fail `--strict`, so the split changes what you read rather than what CI
does.

One rule that would pass that test stays a warning anyway. `unknown-key` (a [`tr("…")`](https://docs.rs/day-app/latest/day/fn.tr.html) with no
message, which renders the key itself on screen) is found by scanning for the literal after [`tr("`](https://docs.rs/day-app/latest/day/fn.tr.html),
and that two-character name turns up inside other identifiers, where what follows it is not always a
key.

Some findings come with a repair. `day lint --fix` applies them and reports each one:

```text
$ day lint --fix
fixed   day::lint::store-whitespace     store/metadata/en/description.txt: Trim the surrounding whitespace
```

A rule proposes a fix only where there is one right answer and applying it cannot lose anything you
wrote (trimming stray whitespace around a store text kept in its own file).
Anything that would need a decision, or that would add text you did not write, reports and waits
for you. A code you passed to `--allow` is never rewritten.

### The default app lints

`day new` writes a short `[lints.clippy]` table into the app's `Cargo.toml`, on top of Clippy's
defaults, and a `clippy.toml` that exempts tests:

| Lint | What it reports |
|---|---|
| `dbg_macro`, `todo`, `unimplemented` | debugging and placeholder macros left in the code |
| `undocumented_unsafe_blocks` | an `unsafe` block with no `// SAFETY:` comment |
| `unwrap_used` | `unwrap()` outside tests, which ends the app with no explanation |

`day lint` checks that the table still carries each of them at `warn` or stricter
(`clippy-baseline`) and that `clippy.toml` has the settings they rely on (`clippy-config`).
`day lint --fix` adds whatever is absent, so an app picks up a lint added in a later Day release
with one command. A stricter table passes, including Clippy's `pedantic` group beside the list.
The group does not replace the list, because it does not include these lints. A lint you set to
`allow` is reported and left as you wrote it; pass `--allow clippy-baseline` to let that stand
under `--strict`.

`day lint --json` emits a versioned envelope instead of the report (every finding with its place,
its severity, and its fix); the
[VS Code extension](https://github.com/daybrite/day-vscode) draws its
squiggles and quick fixes from it:

```json
{
  "schema": 1,
  "findings": [
    {
      "code": "day::lint::store-whitespace",
      "severity": "warning",
      "message": "store/metadata/en/description.txt ([storefront.metadata] description-ref): leading or trailing whitespace",
      "waived": false,
      "file": "store/metadata/en/description.txt",
      "line": 1,
      "column": 1,
      "fix": {
        "title": "Trim the surrounding whitespace",
        "file": "store/metadata/en/description.txt",
        "contents": "What Day Rise does.\n"
      }
    }
  ],
  "counts": { "errors": 0, "warnings": 1, "waived": 0, "fixable": 1 }
}
```

Waived findings appear too, marked `"waived": true`, so a tool can show them greyed instead of
hiding an `--allow` that has outlived its reason.

Under GitHub Actions, findings also become annotations on the lines they name, plus a summary table
on the run page.

One [toolkit](/docs/reference/glossary#toolkit) feature is enabled per binary; `day launch -t <target>` selects it, so the AppKit build
contains only AppKit code and the Android build only its JNI bridge. The full directory anatomy,
the per-target build pipelines, and how [resources](/docs/reference/glossary#resource) are packaged are covered in
[Project structure & builds](/docs/reference/project-structure).

## dayscript

**dayscript** is a YAML language that drives and asserts a *running* app over a socket, using the
same script on every platform. Pieces are addressed by the same stable [`.id`](https://docs.rs/day-pieces/latest/day_pieces/trait.Decorate.html#method.id) you give them in Rust,
and routes are the same keys your [`nav`](https://docs.rs/day-pieces/latest/day_pieces/fn.nav.html)/[`nav_stack`](https://docs.rs/day-pieces/latest/day_pieces/fn.nav_stack.html) use. It has its own guide: [Testing with
dayscript](/docs/how-to/dayscript).

## Tests in the app

`day test -t <target>` builds the app, launches it, and runs its `#[day::test]` cases inside
it: pages driven on the real toolkit, and headless logic in the app's own environment. One line
per test, the evidence and captures beside the run's screenshots. A test is named after its
function (`button_press` runs as `button-press`), a GUI case's page shows alone in the app's
[`day::test_host`](https://docs.rs/day-app/latest/day/fn.test_host.html), and a case that panics or passes its time limit (`--case-timeout`, 30 s by
default) fails without stopping the run. The guide is
[Tests in the app](/docs/how-to/testing).

## Continuous integration

Use the shared [GitHub Actions workflow](/docs/how-to/github-actions) to build an app, run dayscripts,
capture screenshots and publish packages. [App Store Submissions](/docs/how-to/app-store-submissions)
covers signing credentials and store uploads.

In a CI job, `day` leaves out the live progress panel and prints only its ordinary status lines,
so the job's log stays readable. It recognizes the `CI` variable that most services set, plus the
services' own variables (such as `GITHUB_ACTIONS`, `TF_BUILD` and `JENKINS_URL`).

Day's own CI tests the Showcase app across platforms. Its captures populate this site's
[gallery](/examples); [Platform support](/docs/reference/platforms) describes the supported targets.

## [Android](https://daybrite.dev/docs/reference/platforms/android-material "toolkit:android-material") target naming

Use [`android-material`](https://daybrite.dev/docs/reference/platforms/android-material "toolkit:android-material") for the [Android](https://daybrite.dev/docs/reference/platforms/android-material "toolkit:android-material") target and `material` for its toolkit and Cargo
feature. The tooling temporarily accepts `android-mdc` and `mdc`, warns that they are
deprecated, and writes canonical target names. Mixed spellings in target lists select one
target; conflicting override keys are rejected. These aliases do not apply to Rust package
names, imports, or Cargo features. They will be removed in the next announced breaking
tooling release after one release of overlap.
