---
title: iOS on Linux (experimental)
description: "Experimental: build, run, and test a Day iOS app on x86-64 Linux with x86Sim, on a development machine or a CI runner."
order: 32.7
section: How-to guides
---

<!--
Copyright © The Daybrite Project
SPDX-License-Identifier: CC-BY-SA-4.0
-->

> [!WARNING] Experimental
> Building and testing iOS apps on Linux is experimental. It can change or stop working with a new
> release of Day, x86Sim, or Xcode. Build and test every release on a Mac.

Day can build an [`ios-uikit`](/docs/reference/platforms/ios-uikit "toolkit:ios-uikit") app on x86-64 Linux and run it on
an iPhone or iPad simulator. [x86Sim](https://github.com/x86sim/x86sim), a separate project, runs the
simulator and supplies the build tools that come from Xcode on a Mac. The `day` commands are the same
on both systems.

## What works on Linux

| Task | On Linux |
|---|---|
| `day build`, `day launch`, and `day test` | On a simulator |
| [Dayscripts](/docs/how-to/dayscript), screenshots, and screen recordings | On a simulator |
| `day devices list`, `boot`, and `shutdown` | x86Sim's simulators |
| `day pack` | An unsigned `.ipa` for devices |
| `day rebuild` | Packages that were built on Linux |
| Signing, physical devices, store uploads, and `day doctor verify` | Need a Mac |

An app with a checked-in `platform/ios/DayApp.xcodeproj` also needs a Mac. Apps that use the project
Day generates, which is the default, build on both.

Day's Linux support was last tested in December 2026 with x86Sim 0.23.0, Xcode 27.3, and iOS 27.2.

## Set up x86Sim

The x86Sim documentation is the authority on requirements and installation:
[Getting started](https://github.com/x86sim/x86sim/blob/main/docs/GETTING-STARTED.md) and
[Building apps](https://github.com/x86sim/x86sim/blob/main/docs/BUILDING-APPS.md). These steps are a
summary for a machine with a terminal only. Where they differ, follow the x86Sim pages.

1. On Ubuntu, allow the user namespaces that x86Sim runs simulators in. The setting lasts until the
   next restart.

   ```sh
   sudo sysctl -w kernel.apparmor_restrict_unprivileged_userns=0
   ```

2. Download the AppImage from the [latest release](https://github.com/x86sim/x86sim/releases/latest)
   to a folder where it can stay. Run it once, add the `x86sim` command, and check the machine:

   ```sh
   chmod +x x86sim-*-x86_64.AppImage
   ./x86sim-*-x86_64.AppImage version
   mkdir -p ~/.local/bin
   ln -s ~/.local/share/x86sim/x86sim.AppImage ~/.local/bin/x86sim
   x86sim check
   ```

3. Install the build tools, and the iOS SDK from a download of Xcode 27 or newer. Day needs the
   `swiftbuild` step because it builds iOS apps through an Xcode project.

   ```sh
   x86sim dev setup
   x86sim dev setup sdk --xip Xcode.xip
   x86sim dev setup swiftbuild
   rustup target add aarch64-apple-ios-sim aarch64-apple-ios
   ```

   `day pack` also needs the `zip` program from your distribution.

4. Download an iOS runtime and create a simulator. `x86sim runtime list` shows the available builds.
   Allow 45 GB of free disk space for this step.

   ```sh
   x86sim runtime fetch 24B8117   # iOS 27.2
   x86sim device create --model "iPhone 17 Pro" "iPhone 17 Pro"
   ```

5. Check the result. Day lists what is missing and the command that installs it:

   ```sh
   day doctor --toolkit uikit
   ```

## Build and run an app

From the app's directory, boot the simulator and launch the app:

```sh
day devices boot -t ios-uikit --device "iPhone 17 Pro" --wait
day launch -t ios-uikit
```

The first boot takes a few minutes. x86Sim then keeps translating iOS for the machine's processor in
the background, which adds several gigabytes to `~/.cache/x86sim`.

The simulator runs without a window. To see and use it, run `x86sim open "iPhone 17 Pro"`.

## Test an app

Run a dayscript, or the app's [`#[day::test]` cases](/contributing/backend-contracts/testing), as on a Mac:

```sh
day launch -t ios-uikit --script dayscript/walkthrough.yaml
day test -t ios-uikit
```

Without a GPU, x86Sim draws on the processor and frames take longer. Day waits for the simulator to
finish drawing before it takes a screenshot.

x86Sim can draw a 3x iPhone at 2x to save time, and a capture then has two thirds of the device's width
and height. For full-size captures, run `x86sim --phone "iPhone 17 Pro" fidelity high`, then shut the
simulator down and boot it again.

## Test on a CI runner

A self-hosted Linux runner keeps its files between jobs, so prepare it once, as the user that runs the
jobs:

1. [Install Day](/docs/tutorials/first-app) and follow [the x86Sim steps](#set-up-x86sim). Make sure that `~/.local/bin` is on
   the runner's `PATH`.
2. On Ubuntu, keep the namespace setting across restarts:

   ```sh
   echo 'kernel.apparmor_restrict_unprivileged_userns=0' | sudo tee /etc/sysctl.d/60-x86sim.conf
   ```

3. If the runner has no FUSE, as in most containers, unpack the AppImage and put a script named
   `x86sim` on the `PATH` that runs `squashfs-root/AppRun x86sim "$@"`:

   ```sh
   ./x86sim-*-x86_64.AppImage --appimage-extract
   ```

This job then builds an app and runs its walkthrough:

```yaml
jobs:
  ios-on-linux:
    runs-on: [self-hosted, linux, x64]
    timeout-minutes: 60
    steps:
      - uses: actions/checkout@v7
      - run: day doctor --toolkit uikit
      - run: day devices boot -t ios-uikit --device "iPhone 17 Pro" --headless --wait
      - run: day launch -t ios-uikit --script dayscript/walkthrough.yaml
```

A GitHub-hosted runner starts empty, so each job has to install or restore x86Sim, the SDK, and the
runtime. The x86Sim [CI guide](https://github.com/x86sim/x86sim/blob/main/docs/CI.md) covers hosted
runners, caching, and other CI systems. The [shared Day workflow](/docs/how-to/github-actions) runs its
iOS jobs on macOS runners.

## Package an app

`day pack -t ios-uikit` writes an unsigned `.ipa` for devices. The package records that x86Sim built
it, so [`day rebuild`](/docs/explanation/reproducible-builds) reproduces it on Linux and not on a Mac.
Sign and upload a package that a Mac built.

## Fix a problem

- **`day doctor` reports something missing.** Run the command it prints, then `x86sim check`.
- **The simulator does not boot or stops responding.** See
  [x86Sim's troubleshooting table](https://github.com/x86sim/x86sim/blob/main/docs/GETTING-STARTED.md#when-something-doesnt-work).
- **The app looks or behaves differently from a Mac.** Repeat the test on a Mac first. Report a
  difference that only Linux shows to [Day](https://github.com/daybrite/day/issues), with the
  versions that `day --version` and `x86sim version` print.
