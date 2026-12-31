---
title: "Environment variables"
description: "Every environment variable day reads: toolchain and SDK discovery, capture and theming overrides, and CI switches."
---

<!--
Copyright © The Daybrite Project
SPDX-License-Identifier: CC-BY-SA-4.0
-->

# Environment variables: toolchain & SDK discovery

Build tools need to locate the SDKs, compilers, and native libraries required by a target.
Environment variables let a developer override Day's automatic discovery when those tools are
installed in a different location.

Day locates host toolchains and SDKs through one shared implementation
(`crates/day-toolchain`), used by the `day` CLI, by every crate build script that compiles its
own native shim (day-toolkit-xaml-sys, the `day-piece-*`/`day-tweak-*` crates, and the scaffolds
`day new` generates). Two rules apply everywhere:

1. **An environment variable always wins** over probing.
2. **Defaults derive from the platform's environment** (`%ProgramFiles%`, `$HOME`,
   `%LOCALAPPDATA%`), never from a literal install path, so a relocated install needs only one
   variable set.

Build scripts emit `cargo:rerun-if-env-changed=` for their overrides, so changing one re-runs
the affected script instead of keeping stale results.

## [macOS](https://daybrite.dev/docs/reference/platforms/macos-appkit "toolkit:macos-appkit") and [iOS](https://daybrite.dev/docs/reference/platforms/ios-uikit "toolkit:ios-uikit")

Building [`macos-appkit`](https://daybrite.dev/docs/reference/platforms/macos-appkit "toolkit:macos-appkit") or [`ios-uikit`](https://daybrite.dev/docs/reference/platforms/ios-uikit "toolkit:ios-uikit") requires **full Xcode 27 or newer**. Day's
[macOS](https://daybrite.dev/docs/reference/platforms/macos-appkit "toolkit:macos-appkit") and [iOS](https://daybrite.dev/docs/reference/platforms/ios-uikit "toolkit:ios-uikit") templates use `DayApp.xcodeproj/project.xcproj`, Xcode 27's JSON5
project format. The project is derived under `build/day/xcode/<platform>/` by default;
`day project add-target <target> --persist-xcode-project` creates an app-owned override
under `platform/`. `day open -t <target>` prepares and opens either form.
Command-line tools alone cannot build these hosts.

Select the installation with `sudo xcode-select -s /Applications/Xcode.app`, or set
`DEVELOPER_DIR=/path/to/Xcode.app/Contents/Developer` for one shell. Run
`day doctor --toolkit appkit --toolkit uikit` to check the selected Xcode version.

Day requires `project.xcproj`. A PBX-only persistent project fails lint and native builds.
Remove the `.xcodeproj` folder to use automatic generation, or convert a customized project
with Xcode 27 before using Day:

```sh
xcodebuild -project platform/macos/DayApp.xcodeproj -convert-project "Xcode Project"
xcodebuild -project platform/ios/DayApp.xcodeproj -convert-project "Xcode Project"
```

Review the conversion before removing any remaining legacy file. `day lint` uses
[ycode](https://github.com/marcprux/ycode) to parse the JSON5 project and validate
Runner, configurations, Rust/resource callbacks, script sandboxing, and DayPieces
references. Generated packages and assets need not exist for linting a fresh checkout.

## [Windows](https://daybrite.dev/docs/reference/platforms/windows-winui "toolkit:windows-winui")

| Variable | Meaning | Fallback when unset |
|---|---|---|
| `DAY_CPPWINRT` | Exact C++/WinRT header dir (`…\Include\<ver>\cppwinrt`). An override that fails validation (`winrt/base.h` missing) is an error, not silently ignored. | scan below |
| `DAY_WINDOWS_KITS_ROOT` | The `…\Windows Kits\10` root (headers **and** bin tools resolve under it) | `WindowsSdkDir`, then `%ProgramFiles(x86)%`/`%ProgramFiles%` + `Windows Kits\10` |
| `WindowsSdkDir` | MS-standard (set by Visual Studio developer shells); honored after the DAY_ vars | — |
| `DAY_WINDOWS_KIT` | A bin directory containing `signtool.exe`/`makeappx.exe` directly (`day pack` tool lookup) | PATH, then `bin\<ver>\<arch>` under the kits roots |
| `DAY_MAKENSIS` | The `makensis` executable for NSIS installers | PATH, then `%ProgramFiles(x86)%`/`%ProgramFiles%` + `NSIS`, then chocolatey (`%ChocolateyInstall%\bin` shim, else `…\lib\nsis\tools\<ver>`) |

## [Android](https://daybrite.dev/docs/reference/platforms/android-material "toolkit:android-material") / JDK

| Variable | Meaning | Fallback when unset |
|---|---|---|
| `ANDROID_HOME` / `ANDROID_SDK_ROOT` | [Android](https://daybrite.dev/docs/reference/platforms/android-material "toolkit:android-material") SDK root (standard) | `~/Library/Android/sdk` ([macOS](https://daybrite.dev/docs/reference/platforms/macos-appkit "toolkit:macos-appkit")), `%LOCALAPPDATA%\Android\Sdk` ([Windows](https://daybrite.dev/docs/reference/platforms/windows-winui "toolkit:windows-winui")), `~/Android/Sdk` ([Linux](https://daybrite.dev/docs/reference/platforms "toolkit:linux-gtk,linux-qt")); if absent, the SDK path [Android](https://daybrite.dev/docs/reference/platforms/android-material "toolkit:android-material") Studio's settings record (`options/android.sdk.path.xml`) |
| `ANDROID_NDK_HOME` | NDK root | newest NDK under `<sdk>/ndk` |
| `ANDROID_STUDIO_HOME` | An [Android](https://daybrite.dev/docs/reference/platforms/android-material "toolkit:android-material") Studio install outside the standard locations (for its bundled JDK) | the [macOS](https://daybrite.dev/docs/reference/platforms/macos-appkit "toolkit:macos-appkit") app bundle, the [Windows](https://daybrite.dev/docs/reference/platforms/windows-winui "toolkit:windows-winui") installer dir, or on [Linux](https://daybrite.dev/docs/reference/platforms "toolkit:linux-gtk,linux-qt") the Snap, `/opt/android-studio`, `/usr/local/android-studio`, `~/android-studio`, JetBrains Toolbox, Flathub |
| `JAVA_HOME` | JDK for Gradle (AGP 9 needs 17+; Gradle 9.7 runs on 17…26) | [Android](https://daybrite.dev/docs/reference/platforms/android-material "toolkit:android-material") Studio's bundled JDK (`jbr/`, any host); then [macOS](https://daybrite.dev/docs/reference/platforms/macos-appkit "toolkit:macos-appkit"): `/usr/libexec/java_home -v 17+`, then a Homebrew `openjdk` keg (either prefix) |
| `DAY_ANDROID_ABI` | Force the cargo-ndk ABI list for the build (comma/space-separated); **takes precedence over any connected device** (CI walkthrough: `x86_64`; dual-ABI pack: `arm64-v8a,x86_64`; each ABI needs its rustup target) | connected devices' ABIs, else `arm64-v8a` |
| `DAY_EMULATOR_GPU` | The `-gpu` mode `day devices boot --headless` starts an emulator with, one of the emulator's own values (`swangle_indirect`). day's conformance CI leg sets `swangle_indirect`, because the legacy GLES translator that `swiftshader_indirect` selects on Linux made that leg's emulator exit; on macOS both values render through swangle | `swiftshader_indirect` |

## [OpenHarmony](https://daybrite.dev/docs/reference/platforms/harmony-arkui "toolkit:harmony-arkui")

| Variable | Meaning |
|---|---|
| `OHOS_SDK_NATIVE` | The SDK's `native` dir (the NDK). Read by cargo-ohos, which drives the cross-compile and also accepts `OHOS_NDK_HOME`, `OHOS_SDK_HOME`, `DEVECO_SDK_HOME`, DevEco Studio's install on [macOS](https://daybrite.dev/docs/reference/platforms/macos-appkit "toolkit:macos-appkit"), and its own `cargo ohos init sdk` download, in that order. CI hands it setup-ohos-sdk's `native` output |
| `OHOS_NDK_HOME` | Read by napi-ohos's build script and the C++ shims of pieces; `day build` sets it to the dir cargo-ohos resolved |
| `OHOS_BASE_SDK_HOME` / `OHOS_SDK_HOME` | SDK root(s) hvigor packages against; also probed for `hap-sign-tool.jar` |
| `DAY_OHOS_ARCH` | Force the build arch (`device` / `arm64` / `x86_64`). Takes precedence over any connected device, so a `day pack` produces the same hap whether or not an emulator is running; leave it unset to build for each attached target |

## Rust toolchain

| Variable | Meaning | Fallback when unset |
|---|---|---|
| `RUSTUP_HOME` | rustup root for cross-std toolchains (mobile targets need rustup's per-target std; a Homebrew/system rustc has none) | `~/.rustup`; among installed toolchains a `stable-*` one is preferred |

## [Linux](https://daybrite.dev/docs/reference/platforms "toolkit:linux-gtk,linux-qt") packaging

| Variable | Meaning |
|---|---|
| `DAY_GNOME_RUNTIME` / `DAY_KDE_RUNTIME` | Pin the flatpak runtime branch `day pack` targets ([GTK](https://daybrite.dev/docs/reference/platforms/linux-gtk "toolkit:linux-gtk") ⇒ org.gnome.Platform, [Qt](https://daybrite.dev/docs/reference/platforms/linux-qt "toolkit:linux-qt") ⇒ org.kde.Platform) |
| `DAY_LINUXDEPLOY` | The `linuxdeploy` executable that builds the `.appimage`. Checked before PATH, because linuxdeploy ships as a downloaded AppImage rather than a package |
| `DAY_LINUXDEPLOY_PLUGIN_GTK` / `DAY_LINUXDEPLOY_PLUGIN_QT` | Same, for the toolkit plugin. Absent, `day pack` still builds an AppImage and warns that it carries no [GTK](https://daybrite.dev/docs/reference/platforms/linux-gtk "toolkit:linux-gtk")/[Qt](https://daybrite.dev/docs/reference/platforms/linux-qt "toolkit:linux-qt") modules |

## Variables day removes

On Linux, an editor installed as a snap (VS Code from the Snap Store is the usual one) points
the dynamic loader and GTK/Qt module paths into its own runtime under `/snap/`. Every process
started from that editor inherits them, and an app built by `day` then loads the snap's older
libraries instead of the system's. A Qt app fails at launch with
`symbol lookup error: /snap/core20/.../libpthread.so.0: undefined symbol: __libc_pthread_init`.

So `day` cleans its own environment before it runs anything:

1. A variable saved as `<NAME>_VSCODE_SNAP_ORIG` by VS Code's snap launcher gets its saved value
   back as `<NAME>`. An empty saved value means the variable was unset before, so `day` unsets it.
2. Entries under `/snap/` are removed from `LD_LIBRARY_PATH`, `LD_PRELOAD`, `LOCPATH`,
   `GTK_PATH`, `GTK_EXE_PREFIX`, `GTK_IM_MODULE_FILE`, `GIO_MODULE_DIR`,
   `GDK_PIXBUF_MODULE_FILE`, `GDK_PIXBUF_MODULEDIR`, `GSETTINGS_SCHEMA_DIR`, `QT_PLUGIN_PATH`,
   `QT_QPA_PLATFORM_PLUGIN_PATH`, `LIBGL_DRIVERS_PATH`, `__EGL_VENDOR_LIBRARY_DIRS`,
   `XDG_DATA_DIRS` and `XDG_CONFIG_DIRS`. Other entries stay in order, and a variable left with
   no entries is unset.

Without snap traces the environment passes through unchanged. `--verbose` names the variables
that changed. The VS Code extension applies the same cleanup to the debug sessions it starts,
which run the app without `day` in between.

## Scaffolding & signing

| Variable | Meaning |
|---|---|
| `DAY_LOCAL` | Make `day new` scaffolds depend on a local day checkout instead of the git remote (CI) |
| `DAY_THEME` | `light` \| `dark` — forces the app's theme on every toolkit ([AppKit](https://daybrite.dev/docs/reference/platforms/macos-appkit "toolkit:macos-appkit") appearance, libadwaita color scheme, [Qt](https://daybrite.dev/docs/reference/platforms/linux-qt "toolkit:linux-qt") 6.8+ color scheme, [UIKit](https://daybrite.dev/docs/reference/platforms/ios-uikit "toolkit:ios-uikit") interface style, [Android](https://daybrite.dev/docs/reference/platforms/android-material "toolkit:android-material") night mode, [WinUI](https://daybrite.dev/docs/reference/platforms/windows-winui "toolkit:windows-winui") element theme, OHOS color mode); unset = follow the system. CI's themed screenshot cycles pass it via `day launch --env`. An app that applies its own persisted appearance at startup must honor the env-wins rule ([docs/prefs](prefs.md)): skip the boot application when `DAY_THEME` is set, or the app clears the forced theme right back; `day-piece-settings::apply_startup` does this for you, and Day Showcase's hand-rolled menu plumbing shows the guard (`src/commands.rs`) |
| `DAY_WINDOW` | `<width>x<height>` (e.g. `700x850`) — overrides the app's initial window size for responsive-layout testing on desktop toolkits; mobile/web size to the screen and ignore it |
| `DAY_CAPTURE_SIZE` | `<width>x<height>[@<scale>]` in pixels, or `window` — read by `day launch --script`: what the run captures desktop-class targets at, over Day.toml `[screenshots]` and under `--capture-size` (website docs "dayscript", "Capture size") |
| `DAY_CAPTURE_SCALE` | the scale a window snapshot is rendered at (`2`) — set by `day launch --script` from the capture size; honored by the toolkits that render their own snapshot ([GTK](https://daybrite.dev/docs/reference/platforms/linux-gtk "toolkit:linux-gtk"), [Qt](https://daybrite.dev/docs/reference/platforms/linux-qt "toolkit:linux-qt")), and on GTK and [WinUI](https://daybrite.dev/docs/reference/platforms/windows-winui "toolkit:windows-winui") it also marks the window size as the size of the CAPTURE rather than of the window around it |
| `DAY_CAPTURE_DISPLAY` | `native` or `virtual` — read by `day launch --script` on [macOS](https://daybrite.dev/docs/reference/platforms/macos-appkit "toolkit:macos-appkit"): never, or always, create the HiDPI virtual display a [macos-appkit](https://daybrite.dev/docs/reference/platforms/macos-appkit "toolkit:macos-appkit") capture uses when no attached display has the capture's scale. Unset decides by the displays attached |
| `DAY_WINDOW_SCREEN` | a [`CGDirectDisplayID`](https://developer.apple.com/documentation/coregraphics/cgdirectdisplayid) — [macos-appkit](https://daybrite.dev/docs/reference/platforms/macos-appkit "toolkit:macos-appkit") opens its window on that display; set by `day launch --script` to the capture display it created |
| `DAY_SCREENSHOT_RAW` | any value — read by `day launch --script`: keep each capture as the capture tool wrote it. Unset, the runner rewrites every capture as a normalized PNG (8-bit RGB or RGBA, tagged sRGB, pixels unchanged; [docs/screenshot-archive](screenshot-archive.md#normalized-captures)) |
| `DAY_WEB_DRIVER_VIEWPORT` | `<width>x<height>[@<scale>]` in points — the bundled web driver's viewport and device scale factor; set by `day launch --script` from the capture size, default `1280x800@2` |
| `DAY_APP_VERSION`, `DAY_SCRIPT` | The app's version and the driving script's file name, set by `day launch` on every run. A debug build appends them to every window title as `(version/toolkit[/script])` — [docs/windows](windows.md). Release builds ignore both |
| `ANDROID_SERIAL` | adb's standard device nav host; when set, `day build/launch` and dayscript sessions target only that device instead of every connected one |
| `DAY_LOG_ACTIONS` | `1` narrates every user action to stdout in the dayscript vocabulary (`dayscript ▸ tap inc  "Add"`) without recording anything, the same lines a recording echoes. An app can also call [`day::record::log_actions(true)`](https://docs.rs/day-app/latest/day/record/fn.log_actions.html); Day-Showcase does, and reads `DAY_LOG_ACTIONS=0` as the way to silence it |
| `DAY_VERBOSE` | `1` \| `true` — the global `--verbose` flag, from the environment: every `day` command forwards its sub-commands' raw output (cargo, gradle, xcodebuild, hvigor, adb, codesign, …) instead of capturing it. One `env:` line turns a whole CI job verbose, including invocations no flag can reach (the launches a generated dayscript runner performs). An explicit `--verbose` on the command line also turns it on; any other value (or unset) leaves the default quiet output |
| `DAY_PROGRESS` | `1` \| `true` draws the live progress panel during slow build steps even into a pipe or a CI log; `0` \| `false` never draws it. The global `--progress` and `--no-progress` flags, from the environment, and a flag on the command line wins over it. Unset (or any other value), the panel is drawn only when stderr is an interactive terminal outside CI (`CI`, `GITHUB_ACTIONS`, `TF_BUILD`, `JENKINS_URL` or `TEAMCITY_VERSION` set), and never under `--verbose` |
| `DAY_SCRIPT_MAIN_TIMEOUT_SECS` | How long one dayscript step waits for the app's main thread before failing (default 30). This is not the step's implicit-wait budget; it covers a main thread that has not answered at all, which is a property of the machine (a shared CI vCPU compositing its first frame) rather than of the script. Raise it on a slow runner |
| `DAY_SIGN_STORE_PASS`, `DAY_SIGN_KEY_PASS` | The keystore and key passwords `day sign apply --keystore` signs with. They live here rather than in the argument list, which every other process on the machine can read, and they are what lets a distributor sign a package without the project that built it ([docs/packaging](/docs/how-to/packaging/#signing-an-existing-package)) |
| `DAY_FLAVOR` | The build flavor to apply, the global `--flavor` flag from the environment: `day build`, every scripted launch and `day pack` read `Day-<name>.toml` as a layer over `Day.toml` ([docs/flavors](flavors.md)). One `env:` line builds a whole CI matrix leg as the flavor, and the value crosses into the xcodebuild and gradle callbacks so the identity they write is the flavor's |
| `DAY_RESOURCE_ROOT` | The resource tree `day-build` reads in the app's `build.rs`, in place of `<project>/resource`. Set by `day build --flavor` to the merge of the app's tree and the flavor's overlay, under `build/day/flavors/<name>/resource`; unset for a plain build |
| `DAY_SELF_COMMAND` | How `day mcp-server` re-invokes the CLI for each tool call, as a JSON array of argv[0] plus any leading arguments (`["cargo","run","--manifest-path","…/Cargo.toml","-q","-p","day-cli","--"]`). Unset, a tool call runs the server's own executable. The VS Code extension sets it when `day.cliSource` points at a day checkout, so an edit to day-cli reaches the agent's tools the same way it already reaches the editor's Build and Run — see [docs/agent](agent.md). An unusable value falls back to the default rather than failing every tool |
| `DAY_SIGN_*`, `DAY_NOTARY_*`, `DAY_ASC_*`, `DAY_KS_PASS`, … | Release-signing secrets referenced from `Day.toml`'s `[signing]` tables via `${VAR}`; resolved at pack time, degrade to the dev signing tier when unset |

Signing variables are listed exhaustively by `day sign check`, which reports each platform's
readiness without printing a secret value.

## Network

Day makes exactly two kinds of outbound call, both disableable:

| Variable | Meaning |
|---|---|
| `DAY_NO_UPDATE_CHECK` | Set to any non-empty value to disable the background "a newer day-cli is on crates.io?" check, the only outbound call day makes unasked. `day upgrade` checks for a newer version because you asked it to, so it ignores this variable. |
