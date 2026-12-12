---
navTitle: "Toggle"
title: "Toggle"
description: "An on/off control bound to a bool, drawn as the platform's switch or as a check box."
---

<!--
Copyright © The Daybrite Project
SPDX-License-Identifier: MPL-2.0
-->

# Toggle

A toggle turns one setting on or off. It binds a `Signal<bool>` (or any `Binding<bool>`) both
ways: a tap writes the signal, and setting the signal moves the control.

## Add to your app

This control is included in [`day-pieces`](https://github.com/daybrite/day/tree/main/crates/day-pieces)
and re-exported through `day::prelude::*`. No additional crate or control feature is required.

## Authoring

```rust
use day::prelude::*;

let wifi = Signal::new(true);
let photos = Signal::new(false);

form((
    labeled(res::str::wifi(), toggle(wifi)),
    labeled(
        res::str::include_photos(),
        toggle(photos).style(ToggleStyle::Checkbox),
    ),
))
```

[`toggle(value)`](https://docs.rs/day-pieces/latest/day_pieces/fn.toggle.html) takes the binding. [`.enabled(_)`](https://docs.rs/day-pieces/latest/day_pieces/trait.ToggleBuilder.html#tymethod.enabled), a constant or a reactive `bool`,
turns input off. A toggle has no label of its own: put it in a
[`labeled`](https://docs.rs/day-pieces/latest/day_pieces/fn.labeled.html) row, which names it for screen readers too.

## Styles

[`.style(_)`](https://docs.rs/day-pieces/latest/day_pieces/trait.ToggleBuilder.html#tymethod.style) chooses how the toggle draws, with a [`ToggleStyle`](https://docs.rs/day-spec/latest/day_spec/props/enum.ToggleStyle.html):

- `Switch`, the default, is for a setting that takes effect at once, as in a settings screen.
- `Checkbox` is for picking items, such as the files to include in an export, or for an option
  that takes effect later, when a form is submitted. Material's guidance draws that distinction,
  and desktop platforms follow it.

The style is fixed when the toggle is built. The binding, [`.enabled(_)`](https://docs.rs/day-pieces/latest/day_pieces/struct.Toggle.html#method.enabled), the reported changes
and dayscript's `toggle` step work the same in both styles.

| Toolkit | `Switch` | `Checkbox` |
| --- | --- | --- |
| [AppKit](https://daybrite.dev/docs/reference/platforms/macos-appkit "toolkit:macos-appkit") | `NSSwitch` | `NSButton` check box with no title |
| [UIKit](https://daybrite.dev/docs/reference/platforms/ios-uikit "toolkit:ios-uikit") | `UISwitch` | `UISwitch`: iOS has no check box |
| [Android](https://daybrite.dev/docs/reference/platforms/android-material "toolkit:android-material") | `MaterialSwitch` | `MaterialCheckBox` |
| [GTK](https://daybrite.dev/docs/reference/platforms/linux-gtk "toolkit:linux-gtk") | `GtkSwitch` | `GtkCheckButton` with no label |
| [Qt](https://daybrite.dev/docs/reference/platforms/linux-qt "toolkit:linux-qt") | `QCheckBox`: Qt has no switch | `QCheckBox` |
| [WinUI](https://daybrite.dev/docs/reference/platforms/windows-winui "toolkit:windows-winui") | `ToggleSwitch` | `CheckBox` with no content |
| [ArkUI](https://daybrite.dev/docs/reference/platforms/harmony-arkui "toolkit:harmony-arkui") | `Toggle` node | `Checkbox` node |
| Web | A checkbox input drawn as a switch | The browser's checkbox input, in the accent color |
