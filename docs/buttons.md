---
title: "Buttons"
description: "Native buttons with labels, icons, reactive state, and platform styles."
---

<!-- Copyright © The Daybrite Project
     SPDX-License-Identifier: CC-BY-SA-4.0 -->

# Buttons

A button gives people an explicit way to start an action, such as saving a document or sending a
message. Its label or icon identifies the action before they activate it.

A Day button uses the platform's button control, including its keyboard handling, focus ring,
accessibility role, and pressed and disabled states.

## Add to your app

This control is included in [`day-pieces`](https://github.com/daybrite/day/tree/main/crates/day-pieces)
and re-exported through `day::prelude::*`. No additional crate or control feature is required.

## Authoring

```rust
button(res::str::save()).action(save)
button(res::str::save()).icon(res::vectors::square_and_arrow_down.symbol()).prominent().action(save)
button(res::str::play()).icon(res::vectors::play_fill.symbol()).icon_only().action(play)
button(res::str::about()).image(res::vectors::app_mark).action(about)
button(res::str::send()).enabled(move || !busy.get()).action(send)
```

Use [`.action(...)`](https://docs.rs/day-pieces/latest/day_pieces/trait.ButtonBuilder.html#tymethod.action) for button activation, including after decorations such as [`.padding(...)`](https://docs.rs/day-pieces/latest/day_pieces/trait.Decorate.html#method.padding).
The generic [`.on_tap(...)`](https://docs.rs/day-pieces/latest/day_pieces/trait.Decorate.html#method.on_tap) decorator installs a separate gesture recognizer; it is not an alias
for the native button action. On AppKit that recognizer delays primary mouse events and can
delay or suppress the pressed highlight. UIKit also installs a separate tap recognizer.
Keeping activation on [`.action(...)`](https://docs.rs/day-pieces/latest/day_pieces/trait.ButtonBuilder.html#tymethod.action) preserves the control's normal pointer, keyboard,
accessibility, and disabled behavior across toolkits.
Day logs a runtime warning when a tap recognizer is attached to a native button, including
through layout decorators. This also covers [`.on_tap_at(...)`](https://docs.rs/day-pieces/latest/day_pieces/trait.Decorate.html#method.on_tap_at). Existing callbacks continue
to work, so the diagnostic does not silently change gesture semantics.

For an operation shared across surfaces, use a [reusable `Command`](commands.md) to define its
title, availability, optional check state, icon, shortcut, and handler once.

A button that opens a menu instead of running an action, such as the ⋯ More button beside a
browser's address bar, is a [menu button](menus.md#menu-buttons):
[`menu_button`](https://docs.rs/day-pieces/latest/day_pieces/fn.menu_button.html)`(res::str::more(), entries)`[`.icon`](https://docs.rs/day-pieces/latest/day_pieces/trait.MenuButtonBuilder.html#tymethod.icon)[`(res::vectors::ellipsis.symbol())`](https://docs.rs/day-spec/latest/day_spec/resource/struct.VectorName.html#method.symbol)[`.icon_only()`](https://docs.rs/day-pieces/latest/day_pieces/trait.MenuButtonBuilder.html#tymethod.icon_only). It takes the
same look builders as a button.

The UI snippets use generated `res::str` accessors from an app's Fluent catalog; see the
[example messages](/docs/reference/localization#reference-example-messages) and [catalog setup](/docs/how-to/localization).

## Icons and labels

[`.icon(symbol)`](https://docs.rs/day-pieces/latest/day_pieces/trait.ButtonBuilder.html#tymethod.icon) adds an [app-defined symbol](/docs/reference/vectors#app-defined-symbols) beside the title. It accepts a generated resource, signal, or
closure. [`.image(name)`](https://docs.rs/day-pieces/latest/day_pieces/trait.ButtonBuilder.html#tymethod.image) uses a bundled image or vector; pass a generated `res::images` or
`res::vectors` constant. The last [`.icon()`](https://docs.rs/day-pieces/latest/day_pieces/trait.ButtonBuilder.html#tymethod.icon) or [`.image()`](https://docs.rs/day-pieces/latest/day_pieces/trait.ButtonBuilder.html#tymethod.image) call determines the image.
Use a small template glyph with a transparent background, as you would for a toolbar icon.
Resource staging uses the existing [image and vector pipeline](vectors.md).

[`.icon_only()`](https://docs.rs/day-pieces/latest/day_pieces/trait.ButtonBuilder.html#tymethod.icon_only) hides the visible title when an icon is available. Keep a meaningful title:
it remains the accessible name and, on desktop and web, the automatic tooltip. Buttons
with a visible title do not receive an automatic tooltip. With no icon, the title stays
visible. Native loaders that cannot resolve an icon also fall back to the title; web image
loading is asynchronous, so a missing asset can leave the icon blank.

Keep the title and symbol in sync for actions that change:

```rust
button(move || {
    if playing.get() {
        res::str::pause()
    } else {
        res::str::play()
    }
})
.icon(move || {
    if playing.get() {
        res::vectors::pause_fill.symbol()
    } else {
        res::vectors::play_fill.symbol()
    }
})
.icon_only()
.action(move || playing.set(!playing.get()))
```

These updates preserve the button instance. The icon builders also work after decorations,
for example [`button`](https://docs.rs/day-pieces/latest/day_pieces/fn.button.html)`(res::str::play())`[`.padding`](https://docs.rs/day-pieces/latest/day_pieces/trait.Decorate.html#method.padding)`(4.0)`[`.icon`](https://docs.rs/day-pieces/latest/day_pieces/trait.ButtonBuilder.html#tymethod.icon)[`(res::vectors::play_fill.symbol())`](https://docs.rs/day-spec/latest/day_spec/resource/struct.VectorName.html#method.symbol).

### Changing the picture in place

A bookmark can change its drawing, accessible title and selected state on
the same native control. [`.image(...)`](https://docs.rs/day-pieces/latest/day_pieces/struct.Button.html#method.image)
accepts a generated image or vector constant, a signal or a closure.

```rust
button(move || if saved.get() { res::str::remove() } else { res::str::save() })
    .image(move || if saved.get() { res::vectors::saved } else { res::vectors::save })
    .plain()
    .icon_only()
    .icon_tint(move || if saved.get() { SystemColor::Accent } else { SystemColor::Text })
    .selected(saved)
    .action(move || saved.set(!saved.get_untracked()))
```

[`.icon_tint(ink)`](https://docs.rs/day-pieces/latest/day_pieces/struct.Button.html#method.icon_tint) colors the native glyph on UIKit and Material. The other
toolkits keep their theme colors. UIKit keeps the artwork when a selected
button takes on its tinted background. When disabled, the glyph uses the
system disabled color alongside the title. [`.tint(ink)`](https://docs.rs/day-pieces/latest/day_pieces/struct.Button.html#method.tint) still sets the filled button's
background. An icon-only control asks for at least 44 points on iOS and 48 dp
on Android. An explicit frame still sets the final bounds. Custom content
continues to size itself to its artwork. Material exposes an explicitly bound
selection as checkable even when its first value is false.

## Styles

| Modifier | Behavior |
| --- | --- |
| *(none)* | The platform's ordinary button |
| [`.bordered()`](https://docs.rs/day-pieces/latest/day_pieces/trait.ButtonBuilder.html#tymethod.bordered) | A contained button where the stock style is borderless, notably [UIKit](https://daybrite.dev/docs/reference/platforms/ios-uikit "toolkit:ios-uikit") |
| [`.prominent()`](https://docs.rs/day-pieces/latest/day_pieces/trait.ButtonBuilder.html#tymethod.prominent) | The platform's primary or default-action treatment |
| [`.tint(color)`](https://docs.rs/day-pieces/latest/day_pieces/trait.ButtonBuilder.html#tymethod.tint) | A filled button with a contrasting foreground |
| [`.compact()`](https://docs.rs/day-pieces/latest/day_pieces/trait.ButtonBuilder.html#tymethod.compact) | Removes extra minimum width and horizontal padding on [Android](https://daybrite.dev/docs/reference/platforms/android-material "toolkit:android-material") and web |
| [`.enabled(value)`](https://docs.rs/day-pieces/latest/day_pieces/trait.ButtonBuilder.html#tymethod.enabled) | Enables or disables interaction; accepts reactive values |
| [`.selected(value)`](https://docs.rs/day-pieces/latest/day_pieces/trait.ButtonBuilder.html#tymethod.selected) | Marks the button as the current choice among its peers; accepts reactive values |
| [`.destructive()`](https://docs.rs/day-pieces/latest/day_pieces/struct.Button.html#method.destructive) | Marks an action that removes or discards something, drawn in the platform's destructive colors within the button's own style |

[`.tint()`](https://docs.rs/day-pieces/latest/day_pieces/trait.ButtonBuilder.html#tymethod.tint) takes precedence over the other styles and can follow a signal. Day chooses black
or white foreground according to which has the higher WCAG contrast ratio against the fill.
Disabled buttons reject actions even when a dayscript injects a press.

```rust
button(res::str::record())
    .icon(res::vectors::play_fill.symbol())
    .tint(move || if recording.get() { RUST } else { SLATE })
```

### Emphasis on the phones

Each style is one of the platform's own button tiers, so a screen built from them reads the way
the platform's apps do: one prominent action, the rest quieter.

| Style | [UIKit](https://daybrite.dev/docs/reference/platforms/ios-uikit "toolkit:ios-uikit") | [Android](https://daybrite.dev/docs/reference/platforms/android-material "toolkit:android-material") |
| --- | --- | --- |
| *(none)* | `bordered` configuration: the gray button | filled tonal button |
| [`.bordered()`](https://docs.rs/day-pieces/latest/day_pieces/trait.ButtonBuilder.html#tymethod.bordered) | `bordered` configuration | outlined button |
| [`.prominent()`](https://docs.rs/day-pieces/latest/day_pieces/trait.ButtonBuilder.html#tymethod.prominent) | `borderedProminent` configuration | filled button |
| [`.tint(color)`](https://docs.rs/day-pieces/latest/day_pieces/trait.ButtonBuilder.html#tymethod.tint) | `filled` configuration in the color | filled button in the color |
| [`.compact()`](https://docs.rs/day-pieces/latest/day_pieces/trait.ButtonBuilder.html#tymethod.compact) | `bordered` at the small size | tonal, without the minimum width |
| [`.plain()`](https://docs.rs/day-pieces/latest/day_pieces/trait.ButtonBuilder.html#tymethod.plain) | the bare system button: tinted text | text button |

A button that shows only its icon is the icon button of the same tier on Android (standard,
outlined, filled or tonal). The UIKit configurations keep the shape the running iOS gives them:
a capsule from iOS 26, a rounded rectangle before.

### Destructive actions

[`.destructive()`](https://docs.rs/day-pieces/latest/day_pieces/struct.Button.html#method.destructive)
marks Delete, Discard, Sign Out and other actions that remove something. Use it in place of a
red [`.tint()`](https://docs.rs/day-pieces/latest/day_pieces/trait.ButtonBuilder.html#tymethod.tint),
which fills the button on every platform whatever its role.

```rust
button(res::str::delete_account()).destructive().action(delete)
```

UIKit sets `UIButton.role = .destructive` and draws the configuration in the system red: red
text on the gray button, a red fill on the prominent one. Android uses Material's error roles: a
filled button in `colorError` with `colorOnError` content, a tonal one in `colorErrorContainer`
with `colorOnErrorContainer` content, and an outlined or text button with its label in
`colorError`. The other toolkits draw their ordinary button.

## Selected state

[`.selected(value)`](https://docs.rs/day-pieces/latest/day_pieces/trait.ButtonBuilder.html#tymethod.selected) marks a button as the current choice among its peers: a document tab, one
view of a switcher. The platform draws its own checked or selected look and tells assistive
technology the button is selected, while the button stays enabled, focusable and activatable.
A disabled stand-in would do neither. A press never toggles the state natively: the app's
handler decides, and the next value of the closure is what the control shows.

```rust
button(res::str::drafts())
    .selected(move || current.get() == Section::Drafts)
    .action(move || current.set(Section::Drafts))
```

| Toolkit | Selected rendering |
| --- | --- |
| [AppKit](https://daybrite.dev/docs/reference/platforms/macos-appkit "toolkit:macos-appkit") | The [`NSButton`](https://developer.apple.com/documentation/appkit/nsbutton) becomes push-on/push-off on its first selection; the on state is the bezel's highlighted fill |
| [UIKit](https://daybrite.dev/docs/reference/platforms/ios-uikit "toolkit:ios-uikit") | `isSelected`, drawn with the system's tinted configuration; deselecting restores the button's style |
| [Android](https://daybrite.dev/docs/reference/platforms/android-material "toolkit:android-material") | A checkable [`MaterialButton`](https://developer.android.com/reference/com/google/android/material/button/MaterialButton) in its checked state, plus the view's selected state for TalkBack |
| [GTK](https://daybrite.dev/docs/reference/platforms/linux-gtk "toolkit:linux-gtk") | The `:checked` state flag on the plain [`GtkButton`](https://docs.gtk.org/gtk4/class.Button.html), which the theme draws as a toggle's checked look |
| [Qt](https://daybrite.dev/docs/reference/platforms/linux-qt "toolkit:linux-qt") | A checkable [`QPushButton`](https://doc.qt.io/qt-6/qpushbutton.html) in its checked state |
| [WinUI](https://daybrite.dev/docs/reference/platforms/windows-winui "toolkit:windows-winui") | The theme's accent fill on the [`Button`](https://learn.microsoft.com/en-us/windows/windows-app-sdk/api/winrt/microsoft.ui.xaml.controls.button); automation carries no selected state |
| [ArkUI](https://daybrite.dev/docs/reference/platforms/harmony-arkui "toolkit:harmony-arkui") | The prominent fill over the button's own style; the bound NDK has no selected state attribute |
| [Web](https://daybrite.dev/docs/reference/platforms/web-dom "toolkit:web-dom") | `aria-pressed` and the `selected` class, drawn as the accent fill |


## Toolkit implementations

Platform guidance: [Apple: buttons](https://developer.apple.com/design/human-interface-guidelines/buttons); [Android: buttons](https://developer.android.com/develop/ui/views/components/button).

| Toolkit | Button and icon implementation |
| --- | --- |
| [AppKit](https://daybrite.dev/docs/reference/platforms/macos-appkit "toolkit:macos-appkit") | [`NSButton`](https://developer.apple.com/documentation/appkit/nsbutton) image and image-position properties; SF Symbols or bundled template images |
| [UIKit](https://daybrite.dev/docs/reference/platforms/ios-uikit "toolkit:ios-uikit") | [`UIButtonConfiguration`](https://developer.apple.com/documentation/uikit/uibuttonconfiguration) image, title, and spacing; SF Symbols or bundled template images sized to 20 points |
| [Android](https://daybrite.dev/docs/reference/platforms/android-material "toolkit:android-material") | [`MaterialButton`](https://developer.android.com/reference/com/google/android/material/button/MaterialButton) icon, gravity, padding, and content description; packaged drawables |
| [GTK](https://daybrite.dev/docs/reference/platforms/linux-gtk "toolkit:linux-gtk") | [`GtkButton`](https://docs.gtk.org/gtk4/class.Button.html) containing an image and optional label; icon-theme symbols with Day outlines as fallback |
| [Qt](https://daybrite.dev/docs/reference/platforms/linux-qt "toolkit:linux-qt") | [`QPushButton`](https://doc.qt.io/qt-6/qpushbutton.html) with a [`QIcon`](https://doc.qt.io/qt-6/qicon.html); theme icons, standard icons, Day outlines, or bundled files |
| [WinUI](https://daybrite.dev/docs/reference/platforms/windows-winui "toolkit:windows-winui") | [`Button`](https://learn.microsoft.com/en-us/windows/windows-app-sdk/api/winrt/microsoft.ui.xaml.controls.button) content containing an icon and optional text; symbol glyphs, vector paths, or bundled images |
| [ArkUI](https://daybrite.dev/docs/reference/platforms/harmony-arkui "toolkit:harmony-arkui") | A native button containing an image and optional text; Day symbol outlines or packaged SVG/PNG assets |
| [Web](https://daybrite.dev/docs/reference/platforms/web-dom "toolkit:web-dom") | A native `<button>` with a CSS image mask using the current text color |

The button owns interaction in every case; the icon is content, not a separate action.
Symbols may look different between platforms. Bundled template images use the existing
[toolbar icon loaders](toolbars.md), including their platform-specific tint behavior.

[AppKit](https://daybrite.dev/docs/reference/platforms/macos-appkit "toolkit:macos-appkit")'s [`.prominent()`](https://docs.rs/day-pieces/latest/day_pieces/trait.ButtonBuilder.html#tymethod.prominent) establishes the Return-key default action. [GTK](https://daybrite.dev/docs/reference/platforms/linux-gtk "toolkit:linux-gtk") uses
`suggested-action`, [UIKit](https://daybrite.dev/docs/reference/platforms/ios-uikit "toolkit:ios-uikit") uses its bordered-prominent configuration, and [WinUI](https://daybrite.dev/docs/reference/platforms/windows-winui "toolkit:windows-winui") requests
`AccentButtonStyle` where available. [Qt](https://daybrite.dev/docs/reference/platforms/linux-qt "toolkit:linux-qt") asks the current style to draw a default button;
[Android](https://daybrite.dev/docs/reference/platforms/android-material "toolkit:android-material") uses Material's filled button. [ArkUI](https://daybrite.dev/docs/reference/platforms/harmony-arkui "toolkit:harmony-arkui") uses a transparent background for automatic
and compact buttons, an outline for bordered buttons, and a filled background for prominent
and tinted buttons. All remain native buttons with native focus, press, and disabled behavior.

Tinting preserves native controls but can affect their feedback. [Qt](https://daybrite.dev/docs/reference/platforms/linux-qt "toolkit:linux-qt") uses explicit hover,
pressed, and disabled stylesheet rules. [WinUI](https://daybrite.dev/docs/reference/platforms/windows-winui "toolkit:windows-winui")'s local background brush reduces the template's
usual pressed-color change. [AppKit](https://daybrite.dev/docs/reference/platforms/macos-appkit "toolkit:macos-appkit") applies label contrast through an attributed title and
icon contrast through `contentTintColor`; [UIKit](https://daybrite.dev/docs/reference/platforms/ios-uikit "toolkit:ios-uikit") uses configuration foreground and background
colors.

## Custom content

Use [`.content()`](https://docs.rs/day-pieces/latest/day_pieces/struct.Button.html#method.content)
to give a button its own drawing or layout. Supply the localized name even when the control
only displays an icon. The native button provides the hit area, focus and activation.

```rust
button(res::str::favorite())
    .content(vector(res::vectors::star).frame(22., 22.).padding(11.))
    .selected(favorite)
    .action(move || favorite.update(|on| *on = !*on))
```

Size and pad the artwork inside the button to enlarge the hit area. The example makes a
44 by 44 point target. Day dims the artwork while pressed or disabled. Draw a selected
appearance in the content if needed. Selection is announced through accessibility.
The custom content replaces the standard title, icon, tint and button style. Keep interactive
accessories beside it. The artwork is hidden from accessibility as a group.

Apply [`.a11y()`](https://docs.rs/day-pieces/latest/day_pieces/trait.Decorate.html#method.a11y) and
[`.interaction()`](https://docs.rs/day-pieces/latest/day_pieces/trait.Decorate.html#method.interaction)
directly to the button to reach its native control. GTK and WinUI clear the control's hover
and press fills so the artwork supplies the feedback. The web removes padding only from
the transparent button over the artwork.

## Plain buttons

[`.plain()`](https://docs.rs/day-pieces/latest/day_pieces/trait.ButtonBuilder.html#tymethod.plain) requests a borderless native action button for toolbar commands and list
accessories. AppKit removes the [NSButton](https://developer.apple.com/documentation/appkit/nsbutton) bezel; UIKit uses its system button; Android
uses Material's text button;
GTK applies `flat`; WinUI clears the [`Button`](https://learn.microsoft.com/en-us/windows/windows-app-sdk/api/winrt/microsoft.ui.xaml.controls.button)'s
fill and border at rest, keeping the template's pointer-over and pressed fills, and gives a
plain button that shows only its icon a tight, even inset, so its glyph stays whole in a small
frame. Native press, focus, accessibility and disabled behavior remain.
Qt uses a flat button. The web clears the fill and border and keeps the usual title padding. ArkUI's automatic
style is already transparent. [`.plain()`](https://docs.rs/day-pieces/latest/day_pieces/trait.ButtonBuilder.html#tymethod.plain) and [`.compact()`](https://docs.rs/day-pieces/latest/day_pieces/trait.ButtonBuilder.html#tymethod.compact) are mutually exclusive style
requests: the last one wins, except that [`.compact()`](https://docs.rs/day-pieces/latest/day_pieces/trait.ButtonBuilder.html#tymethod.compact) leaves a plain button plain, since a plain
button already hugs its title and Android's compact button is a tonal one. Android's text
button already has compact horizontal sizing. A plain button that shows only its icon is
Material's standard icon button: its glyph takes `colorOnSurfaceVariant` (and `colorOnSurface` at
38% when disabled), not the primary color of a text button.
Switching away from a tinted or plain style restores the original Material foreground
and icon state colors as well as its background.
