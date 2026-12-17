# <img width="36" alt="" src="website/public/favicon.svg" /> Day

**Day is a Rust framework for building desktop and mobile apps with the platform-native toolkits.**

Day is a complete solution for creating cross-platform apps from a single Rust codebase. It features a declarative and reactive API for building UI components that are rendered using the underlying first-party platform-native toolkit: AppKit on macOS, UIKit on iOS, Material on Android, WinUI on Windows, and GTK4 or Qt for Linux. Applications created with Day are indistinguishable from apps created by the platform vendor.

Day is a "batteries-included" framework and includes tools for localization, testing, continuous integration, release packaging, screenshot and landing page generation, and app store deployment.

<p align="center">
  <a href="#run-it-locally">Quick start</a> ·
  <a href="https://daybrite.dev/docs/">Docs</a> ·
  <a href="https://daybrite.dev/gallery/">App gallery</a> ·
  <a href="https://docs.rs/day-app">Rust API</a>
</p>

<a href="https://daybrite.dev/showcase/"><img src="https://media.daybrite.cloud/reels/candidate-07-full-4k/poster.jpg" width="864" alt="Watch Day Showcase running on iPhone, Android, HarmonyOS, macOS, Linux, and Windows" /></a>

<p align="center">
  <a href="https://daybrite.dev/showcase/"><strong>▶ Watch Day Showcase (5:26)</strong></a> ·
  <a href="https://showcase.daybrite.dev/webapp/">Run Day Showcase in the browser</a>
</p>

<p align="center">
  <a href="https://apps.apple.com/app/id6802801331"><img src="website/public/badges/apple-app-store.svg" alt="Download Day Showcase on the App Store" height="40" align="middle" /></a>
  <a href="https://play.google.com/store/apps/details?id=dev.daybrite.showcase"><img src="website/public/badges/google-play-store.svg" alt="Get Day Showcase on Google Play" height="60" align="middle" /></a>
</p>

## Run it locally

<a href="https://crates.io/crates/day-cli"><img alt="Crates.io" src="https://img.shields.io/crates/v/day-cli.svg" /></a>
<a href="https://github.com/daybrite/day/actions/workflows/ci.yml"><img alt="Build status" src="https://github.com/daybrite/day/actions/workflows/ci.yml/badge.svg" /></a>
<a href="https://rustup.rs/"><img alt="Rust version" src="https://img.shields.io/badge/rust-1.100%2B-blue.svg" /></a>

Install the Day CLI with [Rust 1.100 or newer](https://rustup.rs/). `day doctor` checks for missing [platform tools](https://daybrite.dev/docs/reference/system-requirements/) and tells you how to install them.

```sh
cargo install day-cli --locked
day doctor
```

Run Day Showcase on your desktop. Day prints the path to the checkout so you can open it in your editor.

```sh
day launch --git https://github.com/daybrite/Day-Showcase.git
```

Add `--script dayscript/walkthrough.yaml` to replay the test from the video.

## Super-Quick Start

Create a project from the [starter app](https://github.com/daybrite/Day-Rise).

```sh
day new app hello-day --no-input
cd hello-day
day launch
```

To put the calendar on the welcome page, replace `welcome` in `src/pages.rs`.

```rust
pub(crate) fn welcome() -> impl Piece {
    use day::datetime::{DayDate, date_picker};

    let date = Signal::new(DayDate::today_local());

    column((
        date_picker(date).inline(),
        date_picker(date),
    ))
    .spacing(Space::M)
    .padding(Space::L)
}
```

Run `day launch` again. Use the field below the calendar to pick a date next month. The calendar flips to that month because both pickers read and write the same [`Signal<DayDate>`](https://daybrite.dev/docs/tutorials/state/).

The platform-specific code lives in Day. You can follow `date_picker` down to the [Android dialog](crates/day-toolkit-material/controls/datetime/src/DayDateTime.java), [Mac stepper](crates/day-toolkit-appkit/src/controls/datetime.rs), or [iPhone popover](crates/day-toolkit-uikit/src/controls/datetime.rs).

## Native UI on every platform

Day builds each screen from the platform's own UI toolkit. A Day app uses the same buttons, text fields, lists, and menus as the other apps on the device, so it looks and behaves the way people on that platform expect. Text editing, scrolling, keyboard shortcuts, and dark mode come from the toolkit.

Accessibility comes from the toolkit too. VoiceOver, TalkBack, Narrator, and Orca read the standard controls with no extra code. Your app adds what a control can't work out for itself, such as a label for an icon-only button; the [accessibility guide](https://daybrite.dev/docs/how-to/accessibility/) shows how.

The screenshots below show the item editor from [Day-Rise](https://github.com/daybrite/Day-Rise), the starter app that `day new app` creates. On a phone the editor fills the screen; on a tablet or a desktop it sits beside the list. The [Day-Rise gallery](https://daybrite.dev/gallery/Day-Rise/#editor) has every screen of the app on every platform.

### macOS (AppKit)

Day calls AppKit directly from Rust through [`objc2`](https://github.com/madsmtm/objc2). The app gets the macOS menu bar, a window with a sidebar and toolbar, and standard AppKit controls in the editor.

<a href="https://daybrite.dev/gallery-media/Day-Rise/v0.5.0/1e3ff531fbfa09ee-dedup/4f3a0176ad7547d245106294d51fcb2b7dd943ecff4b4adf280e13b72f5f28a2.webp"><img src="https://daybrite.dev/gallery-media/Day-Rise/v0.5.0/1e3ff531fbfa09ee-dedup/4f3a0176ad7547d245106294d51fcb2b7dd943ecff4b4adf280e13b72f5f28a2.webp" width="720" alt="The Day-Rise item editor on macOS, drawn with AppKit" /></a>

### iOS and iPadOS (UIKit)

Day creates UIKit views: a tab bar and navigation bar on iPhone, and a split view with a sidebar on iPad. Text set in Day's semantic fonts follows the text size the user picks in Settings (Dynamic Type).

<a href="https://daybrite.dev/gallery-media/Day-Rise/v0.5.0/1e3ff531fbfa09ee-dedup/5c88c78c6b323ecd1a5f6bb0ff3c217739d96d20f5e41cb5324d454e8e3d329c.webp"><img src="https://daybrite.dev/gallery-media/Day-Rise/v0.5.0/1e3ff531fbfa09ee-dedup/5c88c78c6b323ecd1a5f6bb0ff3c217739d96d20f5e41cb5324d454e8e3d329c.webp" height="360" alt="The Day-Rise item editor on iPhone, drawn with UIKit" /></a>
<a href="https://daybrite.dev/gallery-media/Day-Rise/v0.5.0/1e3ff531fbfa09ee-dedup/f6186a6a40168e3567408d7113e11fe6d8506befa4d9ae8c6ed211d07ede7778.webp"><img src="https://daybrite.dev/gallery-media/Day-Rise/v0.5.0/1e3ff531fbfa09ee-dedup/f6186a6a40168e3567408d7113e11fe6d8506befa4d9ae8c6ed211d07ede7778.webp" height="360" alt="The Day-Rise item editor on iPad, drawn with UIKit" /></a>

### Android (Material Components)

Day creates [Material Components for Android](https://github.com/material-components/material-components-android) views from Rust over JNI, in a Gradle project it generates. On Android 12 and later, an app that sets no tint color takes the palette Android derives from the user's wallpaper.

<a href="https://daybrite.dev/gallery-media/Day-Rise/v0.5.0/1e3ff531fbfa09ee-dedup/23b910c8a3824a73f3ad81940755c05f88b5025f2cbc03e03100986bc3485de0.webp"><img src="https://daybrite.dev/gallery-media/Day-Rise/v0.5.0/1e3ff531fbfa09ee-dedup/23b910c8a3824a73f3ad81940755c05f88b5025f2cbc03e03100986bc3485de0.webp" height="360" alt="The Day-Rise item editor on an Android phone, drawn with Material Components" /></a>
<a href="https://daybrite.dev/gallery-media/Day-Rise/v0.5.0/1e3ff531fbfa09ee-dedup/b1ba74fbdf5f6eeb001d01c68597354fa79ff0e99b4b784087c8573f389525b4.webp"><img src="https://daybrite.dev/gallery-media/Day-Rise/v0.5.0/1e3ff531fbfa09ee-dedup/b1ba74fbdf5f6eeb001d01c68597354fa79ff0e99b4b784087c8573f389525b4.webp" height="360" alt="The Day-Rise item editor on an Android tablet, drawn with Material Components" /></a>

### Windows (WinUI 3)

Day creates WinUI 3 controls from the Windows App SDK, hosted in a Win32 window, and Narrator reads them through UI Automation. `day pack` puts the Windows App Runtime inside the `.msix` and the installer, so users install nothing extra.

<a href="https://daybrite.dev/gallery-media/Day-Rise/v0.5.0/1e3ff531fbfa09ee-dedup/57f91546f209cea30cd6ed3f87da43b264d055d0d2bcc442b0ece163c23c4bfb.webp"><img src="https://daybrite.dev/gallery-media/Day-Rise/v0.5.0/1e3ff531fbfa09ee-dedup/57f91546f209cea30cd6ed3f87da43b264d055d0d2bcc442b0ece163c23c4bfb.webp" width="720" alt="The Day-Rise item editor on Windows, drawn with WinUI 3" /></a>

### Linux (GTK 4 or Qt 6)

You pick the toolkit with the build target. `linux-gtk` uses GTK 4 and libadwaita through [`gtk4-rs`](https://gtk-rs.org/), which matches GNOME apps. `linux-qt` uses Qt 6 Widgets through a small C++ shim, which matches KDE Plasma apps. Both reach Orca through AT-SPI, and Flatpak packages either one.

<a href="https://daybrite.dev/gallery-media/Day-Rise/v0.5.0/1e3ff531fbfa09ee-dedup/8edb76c76054ca081fb9f740ab96107711798accfd50644b87c415880c547481.webp"><img src="https://daybrite.dev/gallery-media/Day-Rise/v0.5.0/1e3ff531fbfa09ee-dedup/8edb76c76054ca081fb9f740ab96107711798accfd50644b87c415880c547481.webp" width="410" alt="The Day-Rise item editor on Linux, drawn with GTK 4 and libadwaita" /></a>
<a href="https://daybrite.dev/gallery-media/Day-Rise/v0.5.0/1e3ff531fbfa09ee-dedup/df9f4f7beab05a694ad8cc3b572faaab6bee13f66ae443eaa8d3d559cfbf50b6.webp"><img src="https://daybrite.dev/gallery-media/Day-Rise/v0.5.0/1e3ff531fbfa09ee-dedup/df9f4f7beab05a694ad8cc3b572faaab6bee13f66ae443eaa8d3d559cfbf50b6.webp" width="410" alt="The Day-Rise item editor on Linux, drawn with Qt 6 Widgets" /></a>

### HarmonyOS (ArkUI, experimental)

Day drives ArkUI's native components through the NDK C API and packages the app as a `.hap` with hvigor.

<a href="https://daybrite.dev/gallery-media/Day-Rise/v0.5.0/1e3ff531fbfa09ee-dedup/edba72eba47c868270609507dcb700f4c57d4293a545d691c93730ce28eb5b30.webp"><img src="https://daybrite.dev/gallery-media/Day-Rise/v0.5.0/1e3ff531fbfa09ee-dedup/edba72eba47c868270609507dcb700f4c57d4293a545d691c93730ce28eb5b30.webp" width="576" alt="The Day-Rise item editor on a HarmonyOS tablet, drawn with ArkUI" /></a>

### Web (browser DOM, experimental)

The same Rust code, compiled to WebAssembly, creates standard HTML elements such as `<button>`, `<dialog>`, and `<input type="range">`. The browser lays them out, draws them, and exposes them to assistive technology. `day build -t web-dom` writes a static site you can host anywhere.

<a href="https://daybrite.dev/gallery-media/Day-Rise/v0.5.0/1e3ff531fbfa09ee-dedup/3d6f85623aa01b87f8ace7f55001bffdd26ada3451ee8797ddc8702373f89530.webp"><img src="https://daybrite.dev/gallery-media/Day-Rise/v0.5.0/1e3ff531fbfa09ee-dedup/3d6f85623aa01b87f8ace7f55001bffdd26ada3451ee8797ddc8702373f89530.webp" width="720" alt="The Day-Rise item editor in a web browser, drawn with DOM elements" /></a>

## Platform Support

| Platform | UI toolkit | Support |
| --- | --- | --- |
| macOS | AppKit | Tier 1 |
| iOS and iPadOS | UIKit | Tier 1 |
| Android | Material Components | Tier 1 |
| Linux | GTK 4 with libadwaita, or Qt 6 Widgets | Tier 2 |
| Windows | WinUI 3 | Tier 2 |
| HarmonyOS | ArkUI | Experimental |
| Web | Browser DOM | Experimental |

Tier 2 is less thoroughly tested than Tier 1. The [platform notes](https://daybrite.dev/docs/reference/platforms/) cover known limitations and package formats. Day is still at 0.x, so APIs can change between releases.

You can also [reuse a SwiftUI view](https://daybrite.dev/docs/how-to/guide-swiftui/) on macOS and iOS. Day generates a Rust constructor for each view you expose from your Swift package.

## Get involved

If you build something with Day, [show us](https://github.com/daybrite/day/discussions). We’d especially like to hear where you had to call the platform toolkit directly and why.

When you [report a bug](https://github.com/daybrite/day/issues), please include your Day version, the toolkit, and steps to reproduce it. A short [DayScript walkthrough](https://daybrite.dev/docs/how-to/dayscript/) is particularly helpful. [Code contributions](CONTRIBUTING.md) are currently by invitation.

If Day looks useful to you, we’d appreciate a star.

Day is licensed under the [Mozilla Public License 2.0](LICENSE).
