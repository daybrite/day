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
