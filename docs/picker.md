---
navTitle: "Pickers"
title: "Picker"
description: "The built-in picker piece: native segmented controls, dropdowns, and wheels, chosen per platform."
---

<!--
Copyright © The Daybrite Project
SPDX-License-Identifier: CC-BY-SA-4.0
-->

# Picker

A picker lets people select a value from a set of allowed choices. It suits inputs with known
answers, where showing the options is clearer than asking people to type one.

[`picker`](https://docs.rs/day-pieces/latest/day_pieces/fn.picker.html) binds the selected value to
app state and is available through `day::prelude::*`. It can use a segmented control, dropdown, or
wheel.

The UI snippets use generated `res::str` accessors from an app's Fluent catalog; see the
[example messages](/docs/reference/localization#reference-example-messages) and [catalog setup](/docs/how-to/localization).

## Add to your app

This control is included in [`day-pieces`](https://github.com/daybrite/day/tree/main/crates/day-pieces)
and re-exported through `day::prelude::*`. No additional crate or control feature is required.

| Platforms / toolkits | Availability |
| --- | --- |
| [AppKit](https://daybrite.dev/docs/reference/platforms/macos-appkit "toolkit:macos-appkit"), [UIKit](https://daybrite.dev/docs/reference/platforms/ios-uikit "toolkit:ios-uikit"), [GTK](https://daybrite.dev/docs/reference/platforms/linux-gtk "toolkit:linux-gtk"), [Qt](https://daybrite.dev/docs/reference/platforms/linux-qt "toolkit:linux-qt"), [Android](https://daybrite.dev/docs/reference/platforms/android-material "toolkit:android-material"), [WinUI](https://daybrite.dev/docs/reference/platforms/windows-winui "toolkit:windows-winui"), [ArkUI](https://daybrite.dev/docs/reference/platforms/harmony-arkui "toolkit:harmony-arkui"), Web | Built-in control; see [toolkit implementations](#toolkit-implementations) for presentation differences. |

## Authoring

```rust
use day::prelude::*;

#[derive(Clone, Copy, PartialEq)]
enum Size { Small, Medium, Large }

let size = Signal::new(Size::Medium);
picker(size, [(Size::Small, res::str::small()), (Size::Medium, res::str::medium()), (Size::Large, res::str::large())])
    .segmented()
    .id(id!(size))                                                      // horizontal one-of-N
picker(color, colors).menu()                                         // dropdown / pop-up
picker(plan, plans).inline()                                         // vertical radio group
```

[`picker(selected, options)`](https://docs.rs/day-pieces/latest/day_pieces/fn.picker.html) is bound two-way to a value of any `T: Clone + PartialEq` (an enum,
a `String`, a `usize`): `selected` is a `Signal<T>`, a [day-model](/docs/explanation/model) `Field`, or any other
`Binding<T>`, and `options` is an array or `Vec` of `(value, title)` pairs, the titles taking
the same sources as a label. The mapping between values and the native control's indexes lives
in the picker, once; there is no index to keep in step with an enum. Default style is [`.menu()`](https://docs.rs/day-pieces/latest/day_pieces/trait.PickerBuilder.html#tymethod.menu);
[`.segmented()`](https://docs.rs/day-pieces/latest/day_pieces/trait.PickerBuilder.html#tymethod.segmented) / [`.inline()`](https://docs.rs/day-pieces/latest/day_pieces/trait.PickerBuilder.html#tymethod.inline) / [`.style(PickerStyle)`](https://docs.rs/day-pieces/latest/day_pieces/trait.PickerBuilder.html#tymethod.style) switch it. `Picker` implements `Piece`, so
[`.id()`](https://docs.rs/day-pieces/latest/day_pieces/trait.Decorate.html#method.id)/[`.a11y()`](https://docs.rs/day-pieces/latest/day_pieces/trait.Decorate.html#method.a11y)/[`.frame()`](https://docs.rs/day-pieces/latest/day_pieces/trait.Decorate.html#method.frame) chain via `Decorate`.

[`picker_optional(selected, options)`](https://docs.rs/day-pieces/latest/day_pieces/fn.picker_optional.html) binds an `Option<T>`: `None` is "nothing chosen" (no
selection where the toolkit can show none), and a user's choice writes `Some(value)`.

### Selection rules

The picker never writes the binding on its own; only a user's choice does. A bound value that
is not among the options shows no selection where the toolkit can show none, and the first
option otherwise. Empty options disable the control. When the options change, the native index
is re-derived from the value, and a native choice that arrives after the options changed is
mapped against the options the control was last given, so a late event cannot pick the wrong
value.

### Menu groups

[`.separators_before([6])`](https://docs.rs/day-pieces/latest/day_pieces/trait.PickerBuilder.html#tymethod.separators_before) inserts a native menu divider before option 6 on AppKit/UIKit.
The boundary consumes no selection index, and duplicate option labels remain independent
choices (for example, recommended fonts repeated in a complete font catalog). Boundaries
are fixed at build time, survive option patches, and are ignored when out of range or zero.
Other toolkits and non-menu styles present the same options without decorative grouping.

### Options that come from data

The options are fixed by default. When they are not (a list of open documents, a tab that
names its own contents), pass a closure that derives them instead of a list:

```rust
picker(tab, move || docs.get().iter().map(|d| (d.id, d.title.clone())).collect::<Vec<_>>())
    .segmented()
```

The closure runs like any other reactive read, so it re-fires when the signals it touches
change, and the new options patch the native items in place: the pop-up refills, the segmented
control relabels and grows or shrinks its buttons, the radio group does the same. The native
index is re-derived from the bound value against the new options (the selection rules above),
so a shrinking list cannot leave a native control pointing at the wrong value. The app still
owns the value: write a valid one to the binding when its option disappears.

Use it only when the options change. Rebuilding a native menu costs more than
moving a mark, and a picker whose choices are constant should stay constant.

## Toolkit implementations

Platform guidance: [Apple: pickers](https://developer.apple.com/design/human-interface-guidelines/pickers); [Android: spinners](https://developer.android.com/develop/ui/views/components/spinner); [Windows: combo boxes](https://learn.microsoft.com/en-us/windows/apps/design/controls/combo-box).

| style | [AppKit](https://daybrite.dev/docs/reference/platforms/macos-appkit "toolkit:macos-appkit") | [UIKit](https://daybrite.dev/docs/reference/platforms/ios-uikit "toolkit:ios-uikit") | [GTK](https://daybrite.dev/docs/reference/platforms/linux-gtk "toolkit:linux-gtk") | [Qt](https://daybrite.dev/docs/reference/platforms/linux-qt "toolkit:linux-qt") | [Android](https://daybrite.dev/docs/reference/platforms/android-material "toolkit:android-material") | [WinUI](https://daybrite.dev/docs/reference/platforms/windows-winui "toolkit:windows-winui") | [ArkUI](https://daybrite.dev/docs/reference/platforms/harmony-arkui "toolkit:harmony-arkui") |
|---|---|---|---|---|---|---|---|
| **Menu** | [`NSPopUpButton`](https://developer.apple.com/documentation/appkit/nspopupbutton) | [`UIButton`](https://developer.apple.com/documentation/uikit/uibutton)+[`UIMenu`](https://developer.apple.com/documentation/uikit/uimenu) pull-down | [`GtkDropDown`](https://docs.gtk.org/gtk4/class.DropDown.html) | [`QComboBox`](https://doc.qt.io/qt-6/qcombobox.html) | Material exposed dropdown menu: an outlined [`TextInputLayout`](https://developer.android.com/reference/com/google/android/material/textfield/TextInputLayout) over a read-only [`MaterialAutoCompleteTextView`](https://developer.android.com/reference/com/google/android/material/textfield/MaterialAutoCompleteTextView) | [`ComboBox`](https://learn.microsoft.com/en-us/windows/windows-app-sdk/api/winrt/microsoft.ui.xaml.controls.combobox) | ArkTS `Select` (wheel on an older host) |
| **Segmented** | [`NSSegmentedControl`](https://developer.apple.com/documentation/appkit/nssegmentedcontrol) | [`UISegmentedControl`](https://developer.apple.com/documentation/uikit/uisegmentedcontrol) | `.linked` grouped [`GtkToggleButton`](https://docs.gtk.org/gtk4/class.ToggleButton.html)s | checkable [`QPushButton`](https://doc.qt.io/qt-6/qpushbutton.html)s in a [`QButtonGroup`](https://doc.qt.io/qt-6/qbuttongroup.html) | [`MaterialButtonToggleGroup`](https://developer.android.com/reference/com/google/android/material/button/MaterialButtonToggleGroup) of tonal segments, single selection, one always selected | horizontal `RadioButton` [`StackPanel`](https://learn.microsoft.com/en-us/windows/windows-app-sdk/api/winrt/microsoft.ui.xaml.controls.stackpanel) | compact ArkTS button row (wheel on an older host) |
| **Inline** | vertical [`NSStackView`](https://developer.apple.com/documentation/appkit/nsstackview) of radio [`NSButton`](https://developer.apple.com/documentation/appkit/nsbutton)s | checkmark-row [`UIStackView`](https://developer.apple.com/documentation/uikit/uistackview) | grouped [`GtkCheckButton`](https://docs.gtk.org/gtk4/class.CheckButton.html)s (radio) | [`QRadioButton`](https://doc.qt.io/qt-6/qradiobutton.html)s in a [`QButtonGroup`](https://doc.qt.io/qt-6/qbuttongroup.html) | `RadioGroup` of [`MaterialRadioButton`](https://developer.android.com/reference/com/google/android/material/radiobutton/MaterialRadioButton)s, 48dp rows | vertical `RadioButton` [`StackPanel`](https://learn.microsoft.com/en-us/windows/windows-app-sdk/api/winrt/microsoft.ui.xaml.controls.stackpanel) | [`TextPicker`](https://github.com/openharmony/docs/blob/master/en/application-dev/reference/apis-arkui/arkui-ts/ts-basic-components-textpicker.md) wheel |

[ArkUI](https://daybrite.dev/docs/reference/platforms/harmony-arkui "toolkit:harmony-arkui") renders **Menu** as [HarmonyOS](https://daybrite.dev/docs/reference/platforms/harmony-arkui "toolkit:harmony-arkui")'s own dropdown, the ArkTS `Select` component. The C node API
has no select kind, so it is a built-in ArkTS piece the host page registers (`DaySelect.ets` in
day-toolkit-arkui's host, passed to `registerDayPieces`); it is sized once for its widest option, so a choice
never changes its width. **Segmented** uses a compact row of native ArkTS buttons with an
accessible selected state, sized for the widest label. **Inline**, and hosts too old to register
the ArkTS picker, use the native [`ARKUI_NODE_TEXT_PICKER`](https://github.com/openharmony/docs/blob/master/en/application-dev/reference/apis-arkui/capi-native-node-h.md) wheel. The [Qt](https://daybrite.dev/docs/reference/platforms/linux-qt "toolkit:linux-qt") and [WinUI](https://daybrite.dev/docs/reference/platforms/windows-winui "toolkit:windows-winui") renderers each carry a C++ shim in the
matching `-sys` crate (`crates/day-toolkit-qt-sys/src/shim-picker.cpp`,
`crates/day-toolkit-xaml-sys/src/shim-picker.cpp`); the WinUI shim boxes its WinUI element into a Day handle
through the `day_xaml_box`/`day_xaml_unbox` functions. [Android](https://daybrite.dev/docs/reference/platforms/android-material "toolkit:android-material")'s Java factory
(`crates/day-toolkit-material/java/dev/daybrite/day/piece/picker/DayPicker.java`) rides the framework shim.
On [UIKit](https://daybrite.dev/docs/reference/platforms/ios-uikit "toolkit:ios-uikit") the
**Menu** button shows the current value beside up-down chevrons. It uses
[UIKit’s pop-up indicator](https://developer.apple.com/documentation/uikit/uibutton/configuration-swift.struct/indicator-swift.property)
on iOS 16 and later, and a trailing SF Symbol on iOS 15. In a grouped
[`section`](https://docs.rs/day-pieces/latest/day_pieces/fn.section.html) its value takes the
secondary label color, as Settings shows it. On
[Android](https://daybrite.dev/docs/reference/platforms/android-material "toolkit:android-material")
a **Menu** picker in a [`labeled`](https://docs.rs/day-pieces/latest/day_pieces/fn.labeled.html)
row claims the row's label as its own floating label and takes the whole row
([Rows by platform](forms.md#rows-by-platform)); [`PickerProps::label`](https://docs.rs/day-spec/latest/day_spec/props/struct.PickerProps.html#structfield.label) carries it to the toolkit.

All toolkits report selection through `Event::SelectionChanged(i64)`; programmatic selection is
echo-guarded per toolkit so it never loops.


## Enabled state

[`.enabled(value)`](https://docs.rs/day-pieces/latest/day_pieces/trait.PickerBuilder.html#tymethod.enabled)
accepts a constant, signal, or closure and disables interaction in every picker style.
