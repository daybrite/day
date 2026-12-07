---
title: "Battery"
description: "Battery level and charging state as reactive signals, via the day-part-device headless capability crate."
---

<!--
Copyright © The Daybrite Project
SPDX-License-Identifier: CC-BY-SA-4.0
-->

# Battery

Battery information describes the device's remaining charge and whether it is charging. An app can
use it to display power status or postpone work that would consume substantial energy.

`day-part-device` returns a snapshot through the platform battery API, without requiring a UI.

## Add to your app

Add [`day-part-device`](https://github.com/daybrite/day/tree/main/crates/day-part-device) to your app:

```sh
cargo add 'day-part-device@0.*'
```

The implementation is selected by the compilation target; no toolkit feature flags
or dependency entry in `Day.toml` are needed.

| Platforms / toolkits | Availability |
| --- | --- |
| [macOS](https://daybrite.dev/docs/reference/platforms/macos-appkit "toolkit:macos-appkit"), [iOS](https://daybrite.dev/docs/reference/platforms/ios-uikit "toolkit:ios-uikit"), [Android](https://daybrite.dev/docs/reference/platforms/android-material "toolkit:android-material"), [Windows](https://daybrite.dev/docs/reference/platforms/windows-winui "toolkit:windows-winui"), [Linux](https://daybrite.dev/docs/reference/platforms "toolkit:linux-gtk,linux-qt") ([GTK](https://daybrite.dev/docs/reference/platforms/linux-gtk "toolkit:linux-gtk") / [Qt](https://daybrite.dev/docs/reference/platforms/linux-qt "toolkit:linux-qt")), [HarmonyOS](https://daybrite.dev/docs/reference/platforms/harmony-arkui "toolkit:harmony-arkui") | Battery information where hardware and OS reporting are available. |
| [Web](https://daybrite.dev/docs/reference/platforms/web-dom "toolkit:web-dom") | Unavailable; [`status()`](https://docs.rs/day-part-device/latest/day_part_device/battery/fn.status.html) returns `None`. |

## Authoring

```rust
if let Some(b) = day_part_device::battery::status() {
    println!("{:?} · {}%", b.state, b.percent().unwrap_or(0));
}
```

[`status() -> Option<BatteryStatus>`](https://docs.rs/day-part-device/latest/day_part_device/battery/fn.status.html) returns `None` where there's no battery API (or no battery).
[`BatteryStatus { level: Option<f32>, state: BatteryState }`](https://docs.rs/day-part-device/latest/day_part_device/battery/struct.BatteryStatus.html); `level` is `0.0..=1.0` ([`percent()`](https://docs.rs/day-part-device/latest/day_part_device/battery/struct.BatteryStatus.html#method.percent) gives
`0..=100`); [`BatteryState`](https://docs.rs/day-part-device/latest/day_part_device/battery/enum.BatteryState.html) is `Charging | Discharging | Full | NotCharging | Unknown`.

There are no cargo features; platform selection is purely `#[cfg(target_os)]`, because a battery is
an OS concern rather than a toolkit one. `crates/day-part-device/examples/battery.rs` is a plain
`main` that uses it with no Day framework at all.

## Platform implementations

| OS | API | dependency |
|---|---|---|
| [macOS](https://daybrite.dev/docs/reference/platforms/macos-appkit "toolkit:macos-appkit") | IOKit [`IOPowerSources`](https://developer.apple.com/documentation/iokit/iopowersources_h) (CoreFoundation) | raw FFI (IOKit and CoreFoundation frameworks) |
| [iOS](https://daybrite.dev/docs/reference/platforms/ios-uikit "toolkit:ios-uikit") | [`UIDevice.batteryLevel`](https://developer.apple.com/documentation/uikit/uidevice) / `batteryState` | `objc2-ui-kit` |
| [Windows](https://daybrite.dev/docs/reference/platforms/windows-winui "toolkit:windows-winui") | [`GetSystemPowerStatus`](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-getsystempowerstatus) | raw FFI (kernel32) |
| [Linux](https://daybrite.dev/docs/reference/platforms "toolkit:linux-gtk,linux-qt") | [`/sys/class/power_supply`](https://docs.kernel.org/power/power_supply_class.html) | std only |
| [HarmonyOS](https://daybrite.dev/docs/reference/platforms/harmony-arkui "toolkit:harmony-arkui") | native [`OH_BatteryInfo_GetCapacity`](https://github.com/openharmony/docs/blob/master/en/application-dev/reference/apis-basic-services-kit/capi-oh-batteryinfo.md) / [`GetPluggedType`](https://github.com/openharmony/docs/blob/master/en/application-dev/reference/apis-basic-services-kit/capi-oh-batteryinfo.md) (`libohbattery_info.so`) | raw FFI (BasicServicesKit) |
| [Android](https://daybrite.dev/docs/reference/platforms/android-material "toolkit:android-material") | [`BatteryManager`](https://developer.android.com/reference/android/os/BatteryManager) via the inline Java arm in `src/android.rs` | `day-toolkit-material` + [`day-bridge`](https://github.com/daybrite/day/blob/main/docs/bridge.md) ([bridge](bridge.md)) |

[iOS](https://daybrite.dev/docs/reference/platforms/ios-uikit "toolkit:ios-uikit") reads on the main thread ([`UIDevice`](https://developer.apple.com/documentation/uikit/uidevice) is `MainThreadOnly`); off it, [`status()`](https://docs.rs/day-part-device/latest/day_part_device/battery/fn.status.html) returns `None`. The
simulator has no battery, so you get `level: None, state: Unknown` (the API path still runs).

[HarmonyOS](https://daybrite.dev/docs/reference/platforms/harmony-arkui "toolkit:harmony-arkui") is `target_os = "linux"` but sandboxes `/sys` away, so it's gated on `target_env = "ohos"`
and uses the native BasicServicesKit C API instead. That's pure FFI: it needs neither a permission
nor the Day runtime (unlike [Android](https://daybrite.dev/docs/reference/platforms/android-material "toolkit:android-material")). The native API exposes capacity + plugged type but no explicit
charge state, so the state is inferred from whether external power is connected. The showcase's
Device & sensors page shows a live readout ([docs/harmonyos](harmonyos.md)).

## Extension integration

This is the first headless external crate: it has no UI Piece and registers nothing into any
toolkit's `RENDERERS` slice. It demonstrates that the standalone-piece toolkit-contribution
mechanism (see [extending](extending.md)) already accommodates headless capability crates:
[`day-part-device`](https://docs.rs/day-part-device/latest/day_part_device/battery/index.html) contributes an Android implementation exactly like the UI pieces, but registers
no renderer; the staging is independent of rendering. On Android the crate rides on the Day runtime
(it uses day-toolkit-material's cached JVM + `DayBridge.ctx`); on every other platform it is fully
day-independent.

The Android half is a **daybridge** arm ([bridge](bridge.md)): the Java that reads
[`BatteryManager`](https://developer.android.com/reference/android/os/BatteryManager) lives inline in `crates/day-part-device/src/android.rs`, beside the declaration it
implements, and `day build` stages it into the app's Gradle build. It replaced a checked-in
`DayBattery.java`, a `[package.metadata.day.android] java = [...]` table, and a packed-`i64` wire
format that was written twice and kept in agreement by comment. [day-part-speech](https://github.com/daybrite/day-part-speech) is the
fuller demonstration, with six languages in one file, in a separate repository.
