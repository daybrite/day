---
title: "Menus"
description: "The app menu model: the macOS menu bar, context menus, shortcuts, and how other platforms present the same tree."
---

<!--
Copyright © The Daybrite Project
SPDX-License-Identifier: CC-BY-SA-4.0
-->

# Menus

Menus group commands so people can find actions without keeping every control visible. A context
menu narrows those choices to actions relevant to the selected content or area.

Day renders menus with each toolkit's native menu machinery: [`NSMenu`](https://developer.apple.com/documentation/appkit/nsmenu), [`GtkPopoverMenu`](https://docs.gtk.org/gtk4/class.PopoverMenu.html) /
[`GtkPopoverMenuBar`](https://docs.gtk.org/gtk4/class.PopoverMenuBar.html), [`QMenu`](https://doc.qt.io/qt-6/qmenu.html) / [`QMenuBar`](https://doc.qt.io/qt-6/qmenubar.html), [`UIMenu`](https://developer.apple.com/documentation/uikit/uimenu) (via [`UIContextMenuInteraction`](https://developer.apple.com/documentation/uikit/uicontextmenuinteraction)), Android
`PopupMenu` / the app-bar overflow, and WinUI [`MenuFlyout`](https://learn.microsoft.com/en-us/windows/windows-app-sdk/api/winrt/microsoft.ui.xaml.controls.menuflyout) / [`MenuBar`](https://learn.microsoft.com/en-us/windows/windows-app-sdk/api/winrt/microsoft.ui.xaml.controls.menubar). There are three surfaces:

- **Context menus**: per-Piece, shown on secondary-click (desktop) or long-press (touch), attached
  with the [`Decorate::context_menu`](https://docs.rs/day-pieces/latest/day_pieces/trait.Decorate.html#method.context_menu) modifier.
- **Menu buttons**: a button whose press opens a menu, built with
  [`menu_button`](#menu-buttons).
- **The app menu**: the global menu bar on desktop (a toolbar menu button on the web), installed
  once with [`app_menu`](https://docs.rs/day-pieces/latest/day_pieces/fn.app_menu.html).

Both are described with the same small, toolkit-neutral tree of [`MenuEntry`] values. Day owns the
model; the toolkit owns the rendering, so a menu looks and behaves like any other native menu on
the host platform without the app making any per-platform assumptions.

For an operation shared across surfaces, use a [reusable `Command`](commands.md) to define its
title, availability, optional check state, icon, shortcut, and handler once.

The UI snippets use generated `res::str` accessors from an app's Fluent catalog; see the
[example messages](/docs/reference/localization#reference-example-messages) and [catalog setup](/docs/how-to/localization).

## Building a menu

```rust
use day_pieces::*;

label(res::str::right_click_me()).context_menu(vec![
    menu_item(res::str::rename()).action(|| rename()),
    menu_item(res::str::duplicate())
        .key("d")
        .action(|| duplicate()), // ⌘D / Ctrl+D
    menu_separator(),
    sub_menu(
        res::str::move_to(),
        vec![
            // nested submenu
            menu_item(res::str::inbox()).action(|| move_to(Inbox)),
            menu_item(res::str::archive()).action(|| move_to(Archive)),
        ],
    ),
    menu_separator(),
    menu_role(MenuRole::Copy), // standard Edit ▸ Copy
    menu_item(res::str::delete())
        .shortcut(Shortcut::plain("Delete"))
        .action(|| delete()),
])
```

The pieces, all in the `day_pieces` prelude:

| Builder | Produces |
|---|---|
| [`menu_item(label)`](https://docs.rs/day-pieces/latest/day_pieces/fn.menu_item.html) | A clickable command. `label` is any text source (a literal, `res::str::x()`, a signal, a closure), live. Chain [`.action(f)`](https://docs.rs/day-pieces/latest/day_pieces/struct.MenuEntry.html#method.action), [`.key("s")`](https://docs.rs/day-pieces/latest/day_pieces/struct.MenuEntry.html#method.key), [`.shortcut(_)`](https://docs.rs/day-pieces/latest/day_pieces/struct.MenuEntry.html#method.shortcut), [`.enabled(on)`](https://docs.rs/day-pieces/latest/day_pieces/struct.MenuEntry.html#method.enabled), [`.id(id!(name))`](https://docs.rs/day-pieces/latest/day_pieces/struct.MenuEntry.html#method.id), [`.checked(on)`](https://docs.rs/day-pieces/latest/day_pieces/struct.MenuEntry.html#method.checked); `on` is a `bool`, a `Signal<bool>` or a closure. |
| [`sub_menu(label, vec![…])`](https://docs.rs/day-pieces/latest/day_pieces/fn.sub_menu.html) | A nested submenu (arbitrarily deep on desktop; see platform notes). |
| [`menu_separator()`](https://docs.rs/day-pieces/latest/day_pieces/fn.menu_separator.html) | A divider between groups. |
| [`menu_role(role)`](https://docs.rs/day-pieces/latest/day_pieces/fn.menu_role.html) | A standard system command; see [Standard roles](#standard-roles). |

## Naming an item: [`.id`](https://docs.rs/day-pieces/latest/day_pieces/struct.MenuEntry.html#method.id)

[`.key("s")`](https://docs.rs/day-pieces/latest/day_pieces/struct.MenuEntry.html#method.key) sets the item's ⌘/Ctrl SHORTCUT. To NAME an item, use [`.id`](https://docs.rs/day-pieces/latest/day_pieces/struct.MenuEntry.html#method.id):

```rust
menu_item(res::str::view_grid())
    .id(id!(view_grid))
    .action(|| grid.set(!grid.get()))
```

An id is what something outside the menu addresses the item by — a dayscript
`menu: { id: "view_grid" }` step (`context_menu: { id: <element>, item_id: "view_grid" }` for an
element's context menu), or a `tap` on the row of the
[composed presentation](#the-composed-presentation-web). A label cannot do that job: it is
localized, so it changes with the run's language, and a [checked](#checked-items) item rewrites its
own label whenever the state moves. Give an id to any item a script drives; leave it off the rest.

Ids are the app's own vocabulary and need only be unique within the menu they are installed in.
They never reach the user.

## Checked items

[`.checked(on)`](https://docs.rs/day-pieces/latest/day_pieces/struct.MenuEntry.html#method.checked) draws the platform's check mark beside the item — for a setting the menu
toggles, or one of several mutually exclusive choices. `on` is a `bool`, a `Signal<bool>` or a
closure; pass the signal and the mark follows the state:

```rust
app_menu([sub_menu(
    res::str::menu_view(),
    vec![
        menu_item(res::str::view_grid())
            .id(id!(view_grid))
            .checked(grid)
            .action(move || grid.set(!grid.get())),
        menu_separator(),
        menu_item(res::str::view_day())
            .id(id!(view_day))
            .key("1")
            .checked(move || mode.get() == 0)
            .action(move || mode.set(0)),
        menu_item(res::str::view_both())
            .id(id!(view_both))
            .key("2")
            .checked(move || mode.get() == 1)
            .action(move || mode.set(1)),
    ],
)]);
```

An item that never calls [`.checked`](https://docs.rs/day-pieces/latest/day_pieces/struct.MenuEntry.html#method.checked) is a plain command and reserves no room for a mark. One that
calls it is *checkable* whichever way it sits, so a run of choices lines up on its titles instead of
stepping in and out by a tick's width as the selection moves.

**The app owns the state.** Choosing a checked item runs its [`.action`](https://docs.rs/day-pieces/latest/day_pieces/struct.MenuEntry.html#method.action) and nothing else — no toolkit
flips the mark by itself, and the ones whose native control would (GTK's stateful action, Qt's
checkable [`QAction`](https://doc.qt.io/qt-6/qaction.html), WinUI's [`ToggleMenuFlyoutItem`](https://learn.microsoft.com/en-us/windows/windows-app-sdk/api/winrt/microsoft.ui.xaml.controls.togglemenuflyoutitem)) have that flip suppressed. The mark moves when
the menu is re-installed carrying the new value, which [`app_menu`](#runtime-language-changes)
does on its own as soon as a [`checked`](https://docs.rs/day-pieces/latest/day_pieces/struct.MenuEntry.html#method.checked) source changes. So what the menu shows can never disagree
with what the app thinks, and an action that declines to change anything leaves the mark where it was.

| Toolkit | Drawn as |
|---|---|
| [appkit](https://daybrite.dev/docs/reference/platforms/macos-appkit "toolkit:macos-appkit") | [`NSMenuItem.state`](https://developer.apple.com/documentation/appkit/nsmenuitem) — the system ✓ |
| [uikit](https://daybrite.dev/docs/reference/platforms/ios-uikit "toolkit:ios-uikit") | [`UIAction.state`](https://developer.apple.com/documentation/uikit/uiaction) — the system ✓ |
| [gtk](https://daybrite.dev/docs/reference/platforms/linux-gtk "toolkit:linux-gtk") | a stateful boolean `GAction`; [GTK](https://daybrite.dev/docs/reference/platforms/linux-gtk "toolkit:linux-gtk") renders the check from the action's state |
| [qt](https://daybrite.dev/docs/reference/platforms/linux-qt "toolkit:linux-qt") | a checkable [`QAction`](https://doc.qt.io/qt-6/qaction.html) |
| [WinUI](https://daybrite.dev/docs/reference/platforms/windows-winui "toolkit:windows-winui") | [`ToggleMenuFlyoutItem`](https://learn.microsoft.com/en-us/windows/windows-app-sdk/api/winrt/microsoft.ui.xaml.controls.togglemenuflyoutitem) |
| [android](https://daybrite.dev/docs/reference/platforms/android-material "toolkit:android-material") | `MenuItem.setCheckable` — Material's check |
| [dom](https://daybrite.dev/docs/reference/platforms/web-dom "toolkit:web-dom") | a ✓ in a fixed check column of the composed row |

## Icons

An item can carry the platform's glyph beside its title:

```rust
menu_item(res::str::rectangle()).icon(Symbol::Rectangle).action(place_rect)
menu_item(res::str::brand()).image(res::images::brand_mark).action(insert_brand)
```

[`.icon(Symbol)`](https://docs.rs/day-pieces/latest/day_pieces/struct.MenuEntry.html#method.icon) takes the same standard vocabulary toolbars take (each toolkit draws its own
glyph: an SF Symbol, a freedesktop icon name, a Segoe Fluent code point), and [`.image(name)`](https://docs.rs/day-pieces/latest/day_pieces/struct.MenuEntry.html#method.image) a
bundled picture from `resource/images` for something only this app has.

An icon is always an addition to a menu that reads correctly without one, because not every
platform's menus carry pictures:

| | icons in menus |
|---|---|
| **[AppKit](https://daybrite.dev/docs/reference/platforms/macos-appkit "toolkit:macos-appkit")**, **[UIKit](https://daybrite.dev/docs/reference/platforms/ios-uikit "toolkit:ios-uikit")** | yes — [`NSMenuItem.image`](https://developer.apple.com/documentation/appkit/nsmenuitem) / [`UIAction`](https://developer.apple.com/documentation/uikit/uiaction) image, from the shared SF Symbol table |
| **[GTK](https://daybrite.dev/docs/reference/platforms/linux-gtk "toolkit:linux-gtk")** | yes — the `GMenuModel` "icon" attribute, drawn by [`GtkPopoverMenu`](https://docs.gtk.org/gtk4/class.PopoverMenu.html) |
| **[Qt](https://daybrite.dev/docs/reference/platforms/linux-qt "toolkit:linux-qt")** | yes — [`QAction::setIcon`](https://doc.qt.io/qt-6/qaction.html), resolved like a toolbar icon (theme name, then Day's outline, then the [QStyle](https://doc.qt.io/qt-6/qstyle.html) standard set) |
| **[WinUI](https://daybrite.dev/docs/reference/platforms/windows-winui "toolkit:windows-winui")** | symbols only — a `FontIcon` from the Segoe Fluent table; a bundled image would need the toolbar's three-field icon channel |
| **[Android](https://daybrite.dev/docs/reference/platforms/android-material "toolkit:android-material")** | ignored: Material's overflow menu is text-only, and an icon belongs on an app-bar action |
| **[Web](https://daybrite.dev/docs/reference/platforms/web-dom "toolkit:web-dom")** | yes — a template glyph beside the row of the app menu's popover (and a toolbar pull-down's), from the same outline table the toolbar draws |
| **[ArkUI](https://daybrite.dev/docs/reference/platforms/harmony-arkui "toolkit:harmony-arkui")** | no menus of this kind to put an icon in |

## Keyboard shortcuts

A [`Shortcut`] is a key plus modifiers. `primary` is the platform's command modifier (⌘ on Apple,
Ctrl elsewhere), so one spec is correct everywhere:

```rust
menu_item(res::str::save()).key('s')                       // ⌘S / Ctrl+S   (primary + key, the common case)
menu_item(res::str::save_as()).shortcut(Shortcut::primary('s').shift())   // ⇧⌘S / Ctrl+Shift+S
menu_item(res::str::delete()).shortcut(Shortcut::plain(Key::Delete))   // no primary modifier
```

A shortcut's key is a `char`, a typed [`Key`](https://docs.rs/day-spec/latest/day_spec/enum.Key.html)
(`Key::Enter`, `Key::ArrowLeft`, `Key::F(5)`), or its name in the menu vocabulary (`"Return"`,
`"Left"`, `"F5"`), which is the form a menu model stores.
[`Shortcut::matches(&key_event)`](https://docs.rs/day-spec/latest/day_spec/struct.Shortcut.html#method.matches)
compares one with a key event, for a piece that handles the same chord through
[`.on_key`](https://docs.rs/day-pieces/latest/day_pieces/trait.Decorate.html#method.on_key) where
there is no menu bar.

[`Shortcut::primary(key)`](https://docs.rs/day-spec/latest/day_spec/struct.Shortcut.html#method.primary) sets `primary`; [`Shortcut::plain(key)`](https://docs.rs/day-spec/latest/day_spec/struct.Shortcut.html#method.plain) sets no modifiers; [`.shift()`](https://docs.rs/day-spec/latest/day_spec/struct.Shortcut.html#method.shift), [`.alt()`](https://docs.rs/day-spec/latest/day_spec/struct.Shortcut.html#method.alt),
[`.control()`](https://docs.rs/day-spec/latest/day_spec/struct.Shortcut.html#method.control) add the others ([`.control()`](https://docs.rs/day-spec/latest/day_spec/struct.Shortcut.html#method.control) is the physical Control key, distinct from `primary` on
macOS). Named keys (`"Return"`, `"Delete"`, `"Space"`, `"F5"`, arrows) are recognized alongside
single characters. The shortcut is drawn in the native accelerator position and is live whenever the
menu (or its window) is in the responder/focus chain. On GTK, `primary` spells the Command key on
macOS (`<Meta>`, since GTK4's `<Primary>` is a plain `<Control>` alias, unlike GTK3's) and `<Primary>`
elsewhere, so the one spec stays right on macos-gtk too.

The standard roles need no spelling at all: [`menu_role(Undo/Redo/Cut/Copy/Paste/SelectAll)`](https://docs.rs/day-pieces/latest/day_pieces/fn.menu_role.html) items
take the platform-neutral defaults (primary+Z/X/C/V/A, shift for redo) unless the app sets its
own. AppKit's native items always carried these; the lowering gives GTK, Qt, and the other
action-routed toolkits the same accelerators.

Shortcuts render on the platforms that have an app menu: the three desktops' menu bars and
Web's [emulated app menu](#the-composed-presentation-web), which is
[`Cap::AppMenu`](duty-matrix.md) native or emulated. On the web the shim matches the model's
accelerators on the document's capture phase, so a key the menu owns reaches it before the
focused widget, the way a menu bar's key equivalents do; a bare key (Delete) stays with a
focused text field, and a combination the browser reserves for itself (⌘N, ⌘T, ⌘W) never
reaches the page at all. The UIKit and Android menu builders take the item and drop its
accelerator, so an app that wants a key to work there routes it through [`.on_key`](https://docs.rs/day-pieces/latest/day_pieces/trait.Decorate.html#method.on_key) on the
focused piece instead; probe `Cap::AppMenu` to decide which, or the key fires twice where both
apply. Day-Sketch's `canvas_key` is the worked example.

## Standard roles

[`menu_role(MenuRole::…)`](https://docs.rs/day-pieces/latest/day_pieces/fn.menu_role.html) emits the platform's built-in command rather than a custom action, so the
familiar items keep their native label, default shortcut, automatic enable/disable, and their
focus targeting: Edit ▸ Copy copies from whatever control has focus, with no wiring:

```rust
app_menu(vec![sub_menu(
    res::str::edit(),
    vec![
        menu_role(MenuRole::Undo),
        menu_role(MenuRole::Redo),
        menu_separator(),
        menu_role(MenuRole::Cut),
        menu_role(MenuRole::Copy),
        menu_role(MenuRole::Paste),
        menu_role(MenuRole::SelectAll),
    ],
)])
```

| Role | [AppKit](https://daybrite.dev/docs/reference/platforms/macos-appkit "toolkit:macos-appkit") | [GTK](https://daybrite.dev/docs/reference/platforms/linux-gtk "toolkit:linux-gtk") | [Qt](https://daybrite.dev/docs/reference/platforms/linux-qt "toolkit:linux-qt") | [UIKit](https://daybrite.dev/docs/reference/platforms/ios-uikit "toolkit:ios-uikit") | [Android](https://daybrite.dev/docs/reference/platforms/android-material "toolkit:android-material") | [WinUI](https://daybrite.dev/docs/reference/platforms/windows-winui "toolkit:windows-winui") | [Web](https://daybrite.dev/docs/reference/platforms/web-dom "toolkit:web-dom") |
|---|---|---|---|---|---|---|---|
| Cut/Copy/Paste | `cut:`/`copy:`/`paste:` nav hosts — a focused text view answers first, then the app's edit bridge⁴ | `clipboard.*` actions | dispatched to the focused [`QLineEdit`](https://doc.qt.io/qt-6/qlineedit.html)/[`QTextEdit`](https://doc.qt.io/qt-6/qtextedit.html) | responder chain, then the edit bridge⁴ | edit bridge⁴ (text keeps its own selection toolbar¹) | accelerator² | popover row → edit bridge⁴; the keys stay the browser's own clipboard events |
| SelectAll | `selectAll:` nav host — a focused text view answers first, then the edit bridge⁴ | `selection.select-all` | focused editor | responder chain, then the edit bridge⁴ | edit bridge⁴ | accelerator² | popover row → edit bridge⁴; ⌘A is the shim's document route |
| Undo/Redo | `undo:`/`redo:` (responder chain — the acting [`NSUndoManager`](https://developer.apple.com/documentation/foundation/undomanager), a focused text field's before the document's) | stock actions (`text.undo`) | focused editor | installed undo bridge³ | installed undo bridge³ | — | installed undo bridge³; ⌘Z/⇧⌘Z are the shim's document route |
| Quit / Close / Minimize / Fullscreen | standard App-menu items | window actions | window / `qApp` | — | — | Quit closes the window | left out of the popover (no meaning in a browser tab; New Window likewise) |

The platform quit shortcut works with no menu declared: GTK registers `app.quit` on
`<Primary>q`, and Qt gives the window a [`QKeySequence::Quit`](https://doc.qt.io/qt-6/qkeysequence.html) action (Ctrl+Q; ⌘Q on macOS,
where Qt's own application menu carries Quit as well). A declared `MenuRole::Quit` item takes
the key over. Neither desktop adds a Quit item on its own: the GNOME guidelines keep Quit out of
menus (the window closes, Ctrl+Q quits), and an app that wants one on Qt declares the role.
| About / Preferences / Check for Updates | moved into the App menu; About shows the stock panel until [`day::register_about`](https://docs.rs/day-app/latest/day/fn.register_about.html) names a Day action ([settings](settings.md)) | Help ▸ About / Check for Updates… dispatch the registered actions | `menuRole` → app menu (mac); Help elsewhere | — | — | Help menu | popover rows dispatching the registered actions; an unregistered About is left out (no stock panel to fall back on) |

You can override a role's label ([`menu_role(r)`](https://docs.rs/day-pieces/latest/day_pieces/fn.menu_role.html) starts empty and the toolkit fills the standard label;
supply your own via [`MenuEntry::role`](https://docs.rs/day-pieces/latest/day_pieces/struct.MenuEntry.html#method.role) on a [`menu_item`](https://docs.rs/day-pieces/latest/day_pieces/fn.menu_item.html) if you want a custom title). Roles with no native
equivalent on a platform render as an inert labeled item; no behavior is imposed.

³ On a toolkit with no native undo responder, `MenuRole::Undo`/`Redo` items lower onto a
standing dispatcher ([`day_core::undo_action_id`](https://docs.rs/day-core/latest/day_core/fn.undo_action_id.html)) that invokes the undo history installed via
[`day::install_undo`](https://docs.rs/day-app/latest/day/fn.install_undo.html) ([docs/model](model.md)), the same stack the platform's route reaches on
macOS/iOS, so one [`menu_role`](https://docs.rs/day-pieces/latest/day_pieces/fn.menu_role.html) pair behaves consistently everywhere the menu renders.

⁴ The edit bridge (`Cap::EditBridge`). An app that can cut/copy/paste its own objects installs
handlers once:

```rust
day::install_edit_commands(
    || !selection().get().is_empty(),   // can_copy — a tracked read
    copy_selection,                     // -> Option<String>: the serialized payload
    cut_selection,                      // -> Option<String>, and removes the objects
    |text| paste_payload(text),         // whatever text the clipboard held
    select_all,                         // Edit ▸ Select All (⌘A/Ctrl+A)
);
```

`copy`/`cut` place their payload on the system clipboard, and Paste asks for it back — but the
answer is not guaranteed. Android grants clipboard READS only to the app holding input focus
([clipboard](clipboard.md)), and its own copy overlay can take that focus for a moment, so a
Paste seconds after a Copy can be handed nothing. Day keeps what the app last placed there and
pastes that when the platform comes back empty, which is what makes an app's own Cut/Copy ▸ Paste
work on every target; a clip from another app is still what the platform answers with, and it
always wins.

Two companions round out the platform's input idioms. [`day::modifiers()`](https://docs.rs/day-app/latest/day/fn.modifiers.html) answers the keyboard
modifiers held right now as a [`Modifiers`](https://docs.rs/day-spec/latest/day_spec/struct.Modifiers.html)
set ([`.shift()`](https://docs.rs/day-spec/latest/day_spec/struct.Modifiers.html#method.shift), [`.primary()`](https://docs.rs/day-spec/latest/day_spec/struct.Modifiers.html#method.primary), which is ⌘ on Apple platforms and Ctrl
elsewhere, and [`.alt()`](https://docs.rs/day-spec/latest/day_spec/struct.Modifiers.html#method.alt)),
for interactions whose meaning they change: shift-click adding to a selection instead
of replacing it. It is a live query, not an event field, so it is right wherever it is asked. A
toolkit that cannot answer reports `Modifiers::NONE`, which is correct for touch platforms and something
to check before relying on it elsewhere ([the `modifiers` row of the duty
matrix](duty-matrix.md)). A dayscript `tap:` or `drag:` step's declared `modifiers:` take
precedence while it dispatches.

### Keys

[`.on_key(f)`](https://docs.rs/day-pieces/latest/day_pieces/trait.Decorate.html#method.on_key) handles the non-text keys. The handler receives a
[`KeyEvent`](https://docs.rs/day-spec/latest/day_spec/struct.KeyEvent.html): a typed
[`Key`](https://docs.rs/day-spec/latest/day_spec/enum.Key.html), the held
[`Modifiers`](https://docs.rs/day-spec/latest/day_spec/struct.Modifiers.html) and the phase of the press.

```rust
use day::{Key, KeyEvent};

canvas(draw).on_key(move |k: &KeyEvent| {
    let step = if k.shift() { 10.0 } else { 1.0 };
    match k.key {
        Key::ArrowLeft => nudge(-step, 0.0),
        Key::ArrowRight => nudge(step, 0.0),
        Key::Character(' ') if !k.is_repeat() => fire(),   // once per press
        Key::Backspace | Key::Delete => remove_selection(),
        _ => {}
    }
})
```

`Key` has a variant for each key that types nothing (the arrows, `Enter`, `Tab`, `Escape`,
`Backspace`, `Delete`, `Home`, `End`, `PageUp`, `PageDown`, `Insert`, `F(1)` through `F(12)`)
and `Character(char)` for a key that types. `Modifiers` answers [`shift()`](https://docs.rs/day-spec/latest/day_spec/struct.Modifiers.html#method.shift),
[`primary()`](https://docs.rs/day-spec/latest/day_spec/struct.Modifiers.html#method.primary), [`alt()`](https://docs.rs/day-spec/latest/day_spec/struct.Modifiers.html#method.alt) and [`control()`](https://docs.rs/day-spec/latest/day_spec/struct.Modifiers.html#method.control), and combines with `|` (`Modifiers::PRIMARY | Modifiers::SHIFT`).
Import `Key` from `day` by name: in the prelude, `Key` is the model's row key.

A key has three phases. [`.on_key`](https://docs.rs/day-pieces/latest/day_pieces/trait.Decorate.html#method.on_key) hears `KeyPhase::Down` and, while the key is held,
`KeyPhase::Repeat` for each repeat the platform sends;
[`k.is_repeat()`](https://docs.rs/day-spec/latest/day_spec/struct.KeyEvent.html#method.is_repeat) tells them apart, so an
action that should fire once per press skips the repeats.
[`.on_key_up(f)`](https://docs.rs/day-pieces/latest/day_pieces/trait.Decorate.html#method.on_key_up)
hears the release, which is what held-key movement waits for:

```rust
canvas(draw)
    .on_key(move |k| if k.key == Key::ArrowRight && !k.is_repeat() { moving.set(true) })
    .on_key_up(move |k| if k.key == Key::ArrowRight { moving.set(false) })
```

[`capability(Cap::KeyPhases)`](https://docs.rs/day-core/latest/day_core/fn.capability.html) reports whether the toolkit sends releases and marks repeats.
Where it answers `Unsupported`, every event is a `Down` and [`.on_key_up`](https://docs.rs/day-pieces/latest/day_pieces/trait.Decorate.html#method.on_key_up) never fires: step per
press there. A piece that loses focus while a key is held does not hear its release, so stop
held-key movement on focus loss too.

The names a toolkit, a menu or a dayscript `key:` step uses stay text at those boundaries, in
the web `KeyboardEvent.key` vocabulary; [`Key::from_name`](https://docs.rs/day-spec/latest/day_spec/enum.Key.html#method.from_name) and
[`Key::name`](https://docs.rs/day-spec/latest/day_spec/enum.Key.html#method.name) convert.

Key phases by toolkit:

| Toolkit | Limitation |
|---|---|
| [UIKit](https://daybrite.dev/docs/reference/platforms/ios-uikit "toolkit:ios-uikit") | A held key that types nothing, such as an arrow, does not repeat: UIKit sends one `pressesBegan:` per press. A held key that types repeats as text. |
| [GTK](https://daybrite.dev/docs/reference/platforms/linux-gtk "toolkit:linux-gtk") | With an input method that commits text outside the key press (IBus), a typed character on the full route reports no `Up`. |
| [ArkUI](https://daybrite.dev/docs/reference/platforms/harmony-arkui "toolkit:harmony-arkui") | The C key event has no repeat flag, so a repeat is a second down of a key Day already holds. |

The four arrows
arrive everywhere, and so do the ten digits, `'0'` through `'9'` from the main row or the
numeric keypad ([`ev.digit()`](https://docs.rs/day-spec/latest/day_spec/struct.KeyEvent.html#method.digit) reads the value). A digit arrives only while neither primary nor
alt is held (nor a Mac's Control), since ⌘1 and Ctrl+1 are accelerators. Most toolkits name
the digit a keypress types, so a layout that needs Shift for digits reports `'1'` with
[`ev.shift()`](https://docs.rs/day-spec/latest/day_spec/struct.Shortcut.html#method.shift) set; WinUI and ArkUI read the physical key instead. `Delete` and `Backspace` arrive
only where [`Cap::AppMenu`](duty-matrix.md) is unsupported, where there is no menu bar and so
no accelerator that could own them.

That split keeps one key to one owner. **A focused piece
that claims a key stops any accelerator from ever seeing it**: the platform offers the key to
the focus chain, and a piece with an [`.on_key`](https://docs.rs/day-pieces/latest/day_pieces/trait.Decorate.html#method.on_key) handler claims every key the route carries, not
just the ones its handler acts on. So a canvas that received `Delete` on a menu-bar platform
would swallow the very `Delete` its own Edit menu was about to act on. Route a key through the
menu or through [`.on_key`](https://docs.rs/day-pieces/latest/day_pieces/trait.Decorate.html#method.on_key), never both, and probe `Cap::AppMenu` to decide which. Day-Sketch's
`canvas_key` is the worked example, and the delete keys are routed to match it.

The two delete keys keep the names the platform gives the physical key, so a handler meaning
"remove this" takes both: a Mac's ⌫ reports `Backspace`, a full-size keyboard's Del reports
`Delete`. **Keys follow focus.** The handler hangs off a piece and fires only while that piece is the focused
one, so it is scoped the way every other input is:

```rust
canvas(draw)
    .on_key(nudge_selection_by)     // only while the canvas has the keyboard
    .focused(canvas_focused)        // …which it takes at mount and on every press
```

That scoping is why there is no window-level key handler to pair it with. A global route cannot
tell a nudge the app wants from the keys a focused widget needs: it has to run ahead of the
platform's dispatch, which means guessing whether the first
responder would have wanted the key, and every guess is wrong for something. Day-Sketch's
arrow-nudge used to be installed that way, and it took the arrow keys away from every list and
sidebar in every app that had one. Hanging the handler on the canvas removes the question:
AppKit's responder chain and the DOM's focus already answer it.

The cost is that a piece must be able to hold focus for its keys to arrive
([docs/focus](focus.md)). A [`canvas`](https://docs.rs/day-pieces/latest/day_pieces/fn.canvas.html) can on every toolkit (each toolkit
makes its drawing surface a tab stop and reports focus both ways), which makes it the piece a
drawing app hangs its keys on. A piece that cannot take focus on a given toolkit never
hears a key there, and a canvas nobody gave a handler to keeps none of them: an unclaimed
arrow keeps walking, so an enclosing scroll view still scrolls and the platform's focus
navigation still moves between controls.

### The full route

A terminal, a code editor or a game that reads letters needs more than the arrows. Declare
[`.keyboard()`](https://docs.rs/day-pieces/latest/day_pieces/trait.Decorate.html#method.keyboard)
on a canvas and every key the platform delivers reaches its
[`.on_key`](https://docs.rs/day-pieces/latest/day_pieces/trait.Decorate.html#method.on_key)
while it is focused:

```rust
canvas(draw)
    .keyboard()                              // the whole keyboard, not the arrows and digits
    .on_key(move |k| match k.typed() {       // Some(text) for a press that typed, None for one that did not
        Some(text) => term.write(text),
        None => term.press(k.key, k.modifiers), // Key::Enter, Key::Tab, Key::F(5), or 'c' under Control …
    })
```

A key press carries two things, and keeps them apart. Its
[`key`](https://docs.rs/day-spec/latest/day_spec/struct.KeyEvent.html#structfield.key) is the
key: a named variant for a key that types nothing (`Key::Enter`, `Key::Tab`, `Key::Escape`,
`Key::Backspace`, `Key::Delete`, `Key::Home`, `Key::End`, `Key::PageUp`, `Key::PageDown`,
`Key::Insert`, the arrows and `Key::F(1)` through `Key::F(12)`), and `Key::Character` with the
unmodified character for a key that types (`'a'`, `'A'` under Shift, `'8'`, `'ü'` on a layout
that has one). Its
[`text`](https://docs.rs/day-spec/latest/day_spec/struct.KeyEvent.html#structfield.text) is what
the press typed, once the platform and the input method are done with it: the character, an
accented one after a dead key, or the whole phrase an input method committed; and
[`KeyEvent::typed`](https://docs.rs/day-spec/latest/day_spec/struct.KeyEvent.html#method.typed)
reads it. The two never blur into each other: an input method that commits the word "Enter"
delivers text with `Key::Unidentified`, and the Enter key delivers a key and no text, so a piece
that acts on `k.key == Key::Enter` is never fooled by typing. A composition in progress types
nothing until it is committed.

A chord names its key and types nothing: Ctrl+C arrives as `Key::Character('c')` with
[`Modifiers::CONTROL`](https://docs.rs/day-spec/latest/day_spec/struct.Modifiers.html#associatedconstant.CONTROL)
set and no text, never as the control code it would type, so the piece decides what the chord
means. The Control bit names the physical Control key everywhere; where Ctrl is also the primary
key (Linux, Windows, Android, Web) a chord sets both bits, and on a Mac ⌃ sets `CONTROL` while
⌘ sets `PRIMARY`. The platform's command chords keep their owners: ⌘ chords stay with the menu
on Apple platforms and with the browser on the Web, so a terminal's ⌘C still copies and ⌘Q still
quits, while a Mac's ⌃C reaches the terminal. Every other chord is the focused piece's before it
is the menu's: a Linux terminal's Ctrl+C interrupts the program, and the Edit menu's Copy is
reached from the menu itself. Alt follows the layout: on a Mac ⌥ types (⌥8 is "{" on a German
keyboard), so the press arrives with its text and the
[`ALT`](https://docs.rs/day-spec/latest/day_spec/struct.Modifiers.html#associatedconstant.ALT) bit
and the piece chooses between the two; on Windows and Linux Alt chords, except where the layout's
AltGr types a character, which arrives as that text. Everything else is claimed, Tab included: a
piece that took the whole keyboard leaves the platform's focus walking, and a press on another
piece or writing
[`.focused(false)`](https://docs.rs/day-pieces/latest/day_pieces/trait.Decorate.html#method.focused)
gives the keyboard back. A declaration with no
[`.on_key`](https://docs.rs/day-pieces/latest/day_pieces/trait.Decorate.html#method.on_key)
behind it claims nothing.

On a phone the declaration also raises the soft keyboard when the piece takes focus, the way a
text field does, and what the keyboard types arrives through the same handler: its delete key
is "Backspace" and its return key "Enter". The keyboard is a raw-text one (no autocorrection, no
capitalization, no smart punctuation) because a piece that takes keys wants what was typed. On
Android the keyboard composes the way it would in a field (a word being suggested, a Pinyin
reading) and the piece hears the committed text once. On iOS the canvas is a `UIKeyInput`
client, which the ASCII-capable keyboards type into a character at a time; a multistage input
method (Chinese, Japanese) needs the full `UITextInput` contract, which a canvas does not offer
yet, so those keyboards are not offered to it.

| Toolkit | Underneath |
| --- | --- |
| [appkit](https://daybrite.dev/docs/reference/platforms/macos-appkit "toolkit:macos-appkit") | `keyDown:` on the canvas. A ⌘ chord goes back to [AppKit](https://daybrite.dev/docs/reference/platforms/macos-appkit "toolkit:macos-appkit") first; a key that types nothing is named; a ⌃ chord names its key; everything else goes to the text input system (`interpretKeyEvents:`), and the canvas is its `NSTextInputClient`: a dead key marks, an input method composes, and `insertText:` delivers what was typed, once |
| [uikit](https://daybrite.dev/docs/reference/platforms/ios-uikit "toolkit:ios-uikit") | the canvas adopts `UIKeyInput` once it took the keyboard (it answers `conformsToProtocol:` itself), so the soft keyboard rises for it and `insertText:`/`deleteBackward` are the route; a hardware key that types nothing, or a ⌃/⌥ chord, is claimed in `pressesBegan:`, the rest of the press set goes to `super`, which delivers a text key once through `insertText:` |
| [android](https://daybrite.dev/docs/reference/platforms/android-material "toolkit:android-material") | `onCreateInputConnection` returns a `BaseInputConnection` with an editable of its own: the input method composes in it and the committed text goes once (`commitText`, `finishComposingText`); its deletes outside a composition are the delete keys, `performEditorAction` is Enter; `onKeyDown` names every hardware key |
| [gtk](https://daybrite.dev/docs/reference/platforms/linux-gtk "toolkit:linux-gtk") | `EventControllerKey` on the canvas, with a `GtkIMMulticontext` ahead of it: the context composes dead keys and the user's input method and commits text; a key it lets through is named, or typed |
| [qt](https://daybrite.dev/docs/reference/platforms/linux-qt "toolkit:linux-qt") | the key filter: `QInputMethodEvent` commits are text, `ShortcutOverride` claims every chord but a Mac's ⌘ ahead of the application's shortcuts, `QKeyEvent::text()` names what a key typed, the key's own letter names a chord |
| [winui](https://daybrite.dev/docs/reference/platforms/windows-winui "toolkit:windows-winui") | `KeyDown` for a key that types nothing or a Ctrl/Alt chord (its key named by the layout, so Ctrl+[ is "["), `CharacterReceived` for the text with a surrogate pair joined into its one character, `ProcessKeyboardAccelerators` handled so a chord is the canvas's before an accelerator's; AltGr types |
| [web-dom](https://daybrite.dev/docs/reference/platforms/web-dom "toolkit:web-dom") | a transparent `<textarea>` over the canvas takes the focus for it: its `keydown` names the keys that type nothing and the chords, its `input` and `compositionend` deliver the text after the browser and the input method composed it, and it raises a phone's keyboard; a `metaKey` chord and the browser's paste stay the browser's |
| [arkui](https://daybrite.dev/docs/reference/platforms/harmony-arkui "toolkit:harmony-arkui") | the node key event, by `OH_ArkUI_KeyEvent_GetUnicode` or the key's own character under a chord; hardware keyboards only, since a canvas is not an input-method client there |

The payload format is the app's own; Day-Sketch uses a standalone SVG document, so shapes
paste into anything that reads SVG and SVG from other editors pastes back. day places the
payload on the system clipboard ([day-part-clipboard](/docs/reference/clipboard)) and reads it back for paste; on Web
the browser's `copy`/`cut`/`paste` events themselves are the route, with the event's
`clipboardData` as transport. Precedence is the platform's own: on macOS/iOS the responder
chain lets a focused text field keep its clipboard behavior, and the app's handlers see only
what falls through, with the same items, shortcuts, and menu validation
(`can_copy` greys Cut/Copy; Paste additionally requires clipboard text). On toolkits whose
role items come back as plain menu actions (Android's app bar, web context menus), the
[`menu_role(Cut/Copy/Paste)`](https://docs.rs/day-pieces/latest/day_pieces/fn.menu_role.html) items dispatch to the same handlers via standing ids.

¹ Android editable views raise the system selection toolbar for Cut/Copy/Paste; a role in a Day menu is
shown for parity and dispatches nothing.
² WinUI carries the standard accelerator; the focused [`TextBox`](https://learn.microsoft.com/en-us/windows/windows-app-sdk/api/winrt/microsoft.ui.xaml.controls.textbox) handles the keystroke itself.

## Menu buttons

A menu button opens its menu when pressed: the ⋯ More button beside a browser's address bar, an
Add ▾ button, a page-actions button in a row of controls the app draws itself. A
[`toolbar_menu`](toolbars.md) does the same job inside a window's native toolbar; a menu button
goes anywhere a [button](buttons.md) goes.

```rust
menu_button(res::str::more(), move || {
    vec![
        menu_item(res::str::reader_view())
            .id(id!(reader))
            .checked(reader)
            .action(move || reader.set(!reader.get())),
        menu_item(res::str::zoom_out())
            .id(id!(zoom_out))
            .enabled(move || zoom.get() > 50)
            .action(move || zoom.update(|z| *z -= 10)),
        menu_separator(),
        sub_menu(res::str::share(), vec![
            menu_item(res::str::copy_link()).id(id!(copy_link)).action(copy_link),
        ]),
    ]
})
.icon(Symbol::More)
.icon_only()
.plain()
.id(id!(more))
```

[`menu_button(label, entries)`](https://docs.rs/day-pieces/latest/day_pieces/fn.menu_button.html) takes a label (any text source) and the entries: a `Vec` or array
of [`MenuEntry`] values, or a closure that builds them. The menu is built each time it opens, so
titles, [`.checked`](#checked-items) marks and
[`.enabled`](https://docs.rs/day-pieces/latest/day_pieces/struct.MenuEntry.html#method.enabled)
states are the current ones either way, and
the closure form lets the list itself follow the app's state. The entries are the ones a context
menu takes: checked and disabled items, separators, submenus and icons behave as they do there,
and choosing an item runs its
[`.action`](https://docs.rs/day-pieces/latest/day_pieces/struct.MenuEntry.html#method.action).

The button keeps the look builders a [button](buttons.md) has: [`.icon`](https://docs.rs/day-pieces/latest/day_pieces/trait.MenuButtonBuilder.html#tymethod.icon), [`.image`](https://docs.rs/day-pieces/latest/day_pieces/trait.MenuButtonBuilder.html#tymethod.image), [`.icon_only`](https://docs.rs/day-pieces/latest/day_pieces/trait.MenuButtonBuilder.html#tymethod.icon_only),
[`.plain`](https://docs.rs/day-pieces/latest/day_pieces/trait.MenuButtonBuilder.html#tymethod.plain), [`.bordered`](https://docs.rs/day-pieces/latest/day_pieces/trait.MenuButtonBuilder.html#tymethod.bordered), [`.compact`](https://docs.rs/day-pieces/latest/day_pieces/trait.MenuButtonBuilder.html#tymethod.compact), [`.prominent`](https://docs.rs/day-pieces/latest/day_pieces/trait.MenuButtonBuilder.html#tymethod.prominent) and [`.enabled`](https://docs.rs/day-pieces/latest/day_pieces/trait.MenuButtonBuilder.html#tymethod.enabled). It has no
[`.action`](https://docs.rs/day-pieces/latest/day_pieces/trait.ButtonBuilder.html#tymethod.action):
its press opens the menu. A disabled menu button opens nothing, and neither does a
menu whose closure removes its own button: the closure is app code, a signal it writes can
rebuild the tree before it returns, and every toolkit checks after it returns that the button
it was pressed on is still there ([`day_spec::resolve_button_menu`](https://docs.rs/day-spec/latest/day_spec/fn.resolve_button_menu.html)).

[`.id`](https://docs.rs/day-pieces/latest/day_pieces/trait.Decorate.html#method.id) names the button, and each item keeps its own [`MenuEntry::id`](#naming-an-item-id). A dayscript chooses an item with
the same step a context menu takes, which runs the item's action without the native menu
opening:

```yaml
- context_menu: { id: more, item_id: reader }
- context_menu: { id: more, item_id: copy_link }   # inside the Share submenu
```

Each toolkit opens its own menu, anchored under the button, from the same lowered model its
context menus use:

| Toolkit | Menu button |
|---|---|
| [AppKit](https://daybrite.dev/docs/reference/platforms/macos-appkit "toolkit:macos-appkit") | The [`NSButton`](https://developer.apple.com/documentation/appkit/nsbutton) pops an [`NSMenu`](https://developer.apple.com/documentation/appkit/nsmenu) from its bottom-leading corner with `popUpMenuPositioningItem:atLocation:inView:`, on the mouse going down as a pull-down does, and stays highlighted while the menu tracks |
| [UIKit](https://daybrite.dev/docs/reference/platforms/ios-uikit "toolkit:ios-uikit") | The [`UIButton`](https://developer.apple.com/documentation/uikit/uibutton)'s `menu` with `showsMenuAsPrimaryAction`; its one element is an uncached [`UIDeferredMenuElement`](https://developer.apple.com/documentation/uikit/uideferredmenuelement), so [UIKit](https://daybrite.dev/docs/reference/platforms/ios-uikit "toolkit:ios-uikit") asks for the entries each time the menu opens |
| [GTK](https://daybrite.dev/docs/reference/platforms/linux-gtk "toolkit:linux-gtk") | A [`GtkPopoverMenu`](https://docs.gtk.org/gtk4/class.PopoverMenu.html) under the button, pointing at its full width, as [`GtkMenuButton`](https://docs.gtk.org/gtk4/class.MenuButton.html) places one; the button reports a popup to accessibility |
| [Qt](https://daybrite.dev/docs/reference/platforms/linux-qt "toolkit:linux-qt") | A [`QMenu`](https://doc.qt.io/qt-6/qmenu.html) popped at the [`QPushButton`](https://doc.qt.io/qt-6/qpushbutton.html)'s bottom-left, with the button held down while it shows |
| [Android](https://daybrite.dev/docs/reference/platforms/android-material "toolkit:android-material") | A [`PopupMenu`](https://developer.android.com/reference/android/widget/PopupMenu) anchored to the [`MaterialButton`](https://developer.android.com/reference/com/google/android/material/button/MaterialButton) |
| [WinUI](https://daybrite.dev/docs/reference/platforms/windows-winui "toolkit:windows-winui") | A [`MenuFlyout`](https://learn.microsoft.com/en-us/windows/windows-app-sdk/api/winrt/microsoft.ui.xaml.controls.menuflyout) shown at the [`Button`](https://learn.microsoft.com/en-us/windows/windows-app-sdk/api/winrt/microsoft.ui.xaml.controls.button) with bottom-edge, left-aligned placement |
| [Web](https://daybrite.dev/docs/reference/platforms/web-dom "toolkit:web-dom") | The [toolbar pull-down](toolbars.md)'s popover: a `role=menu` the arrow keys walk, Escape and a press outside dismiss, and a second press on the button closes; the button carries `aria-haspopup` |
| [ArkUI](https://daybrite.dev/docs/reference/platforms/harmony-arkui "toolkit:harmony-arkui") | The [composed presentation](#the-composed-presentation-web) under the button, since the bound NDK has no menu to bind |

On every toolkit the press opens the menu in place of the button's ordinary press, so a menu
button never reports a tap, and Space or Return (and the accessibility press) open it too. The
dayscript `context_menu` step runs the item's action directly and does not open the native menu;
check the menu's appearance on the toolkit itself.

## The app menu

```rust
app_menu(vec![
    sub_menu(res::str::file(), vec![
        menu_item(res::str::new()).key("n").action(|| …),
        menu_item(res::str::open()).key("o").action(|| …),
        menu_separator(),
        menu_item(res::str::save()).key("s").action(|| …),
        menu_role(MenuRole::CloseWindow),
    ]),
    sub_menu(res::str::edit(), vec![ /* roles, as above */ ]),
])
```

Top-level entries are the menu-bar menus. [`app_menu`](https://docs.rs/day-pieces/latest/day_pieces/fn.app_menu.html) takes a `Vec` or an array of entries, or
a closure that derives them and re-runs whenever its reactive reads change. Call it once, at
startup; a second call replaces the previous app menu.

### Claiming a standard slot

Each desktop fills the standard menu-bar slots it knows (Edit, View, Help) with its own stock menu
for any slot the app did not claim, so an app never restates the platform's furniture. **Tag your own
version with [`.bar_role(...)`](https://docs.rs/day-pieces/latest/day_pieces/struct.MenuEntry.html#method.bar_role) to take a slot:**

```rust
sub_menu(res::str::view(), vec![ /* … */ ]).bar_role(MenuBarRole::View)
```

A tagged menu replaces the stock one *in place*, so it also lands where the platform expects that
menu to sit: `File`, `Edit`, `View` in the bar's leading order rather than adrift after them.

The tag identifies the slot, not the title, because of localization: day's catalog and your
app's may translate the same menu differently (day's `day_view` is *Présentation*; the showcase's is
*Affichage*), so a bar matched on titles would show both under `--locale fr`. An untagged submenu
whose title *does* equal the slot's standard name still takes the slot (that stops the most common
accidental duplicate), but it is a safety net, not the contract. Tag the menu.

Where each toolkit puts the bar:

- **[AppKit](https://daybrite.dev/docs/reference/platforms/macos-appkit "toolkit:macos-appkit")**: the system menu bar. Day prepends the standard **App menu** automatically,
  so your [`sub_menu`](https://docs.rs/day-pieces/latest/day_pieces/fn.sub_menu.html)s start at *File*, not at a second app-name menu. Both the default bar and
  custom/reactive bars include About, Settings… (when provided), a registered system Services
  submenu, Hide App (⌘H), Hide Others (⌥⌘H), Show All, and Quit (⌘Q). Hide commands target
  [`NSApplication`](https://developer.apple.com/documentation/appkit/nsapplication); Close (⌘W) targets the key window. About/Preferences/Quit roles are hoisted
  recursively into the application menu, preserving callbacks and shortcuts; the first role
  declaration wins and duplicate roles, empty submenus, and dangling separators are removed.
  Settings uses the native macOS label. Application-menu chrome uses generated private catalog
  accessors in `day-toolkit-appkit/resource/locales`; app-authored menu labels remain app resources.
- **[GTK](https://daybrite.dev/docs/reference/platforms/linux-gtk "toolkit:linux-gtk")**: a [`GtkPopoverMenuBar`](https://docs.gtk.org/gtk4/class.PopoverMenuBar.html) at the top of the window; accelerators registered on the
  [`GtkApplication`](https://docs.gtk.org/gtk4/class.Application.html). On macOS the model goes to [`gtk_application_set_menubar`](https://docs.gtk.org/gtk4/method.Application.set_menubar.html) instead; GTK's quartz
  toolkit renders it in the system menu bar, and the stock GTK app menu's *Settings…* item enables
  through an `app.preferences` action wired to the Preferences dispatch id.
- **[Qt](https://daybrite.dev/docs/reference/platforms/linux-qt "toolkit:linux-qt")**: a [`QMenuBar`](https://doc.qt.io/qt-6/qmenubar.html) (the native global bar on macOS-qt).
- **[Android](https://daybrite.dev/docs/reference/platforms/android-material "toolkit:android-material")**: the app-bar overflow (⋮), built by `DayActivity.onCreateOptionsMenu`.
- **[WinUI](https://daybrite.dev/docs/reference/platforms/windows-winui "toolkit:windows-winui")**: a [`MenuBar`](https://learn.microsoft.com/en-us/windows/windows-app-sdk/api/winrt/microsoft.ui.xaml.controls.menubar) docked at the top of the window.
- **[iOS](https://daybrite.dev/docs/reference/platforms/ios-uikit "toolkit:ios-uikit")/iPhone**: a no-op, because touch platforms have no persistent global menu bar; the native
  affordances are the per-Piece context menu and the system edit menu. (iPad/Catalyst [`UIMenuBuilder`](https://developer.apple.com/documentation/uikit/uimenubuilder)
  wiring is a future addition.)
- **[Web](https://daybrite.dev/docs/reference/platforms/web-dom "toolkit:web-dom")**: a trailing menu button (the `⋯` overflow glyph, `#day-app-menu`) on the
  [toolbar strip](toolbars.md) the shim docks above the page, there whenever the installed
  model has anything the web can answer; the strip appears for it even when the app declared
  no toolbar items. Pressing it opens the model as a popover under the button
  ([below](#the-composed-presentation-web)); the popover is a real `role=menu`: its rows
  are `menuitem`s the arrow keys (and Home/End) walk, Enter or Space activates, Escape closes,
  and closing puts the focus back on the button, so every command, About included, is
  reachable without a shortcut. `Cap::AppMenu` answers `Emulated`. An app that
  installed no [`app_menu`](https://docs.rs/day-pieces/latest/day_pieces/fn.app_menu.html) still gets the button when it registered Settings…, About or Check for
  Updates…, the items a desktop's default bar carries.

## How it works

The builder lowers to a flat, toolkit-neutral [`day_spec::MenuItem`] tree. Each item's closure is
registered with day-core, which hands back a process-unique **action id**; only the id travels into the
native menu. When the user chooses an item the toolkit emits `Event::MenuAction(id)`; the event pump
routes it to [`dispatch_menu_action`](https://docs.rs/day-core/latest/day_core/menu/fn.dispatch_menu_action.html), which runs the closure inside a reactive batch (so signal writes
made from a menu coalesce into one update, just like a button tap). Standard roles carry no id; they
resolve to the toolkit's command instead. This keeps the crossing minimal (an integer), avoids
holding native handles across the FFI boundary, and lets any toolkit add menu support by implementing
just two `Toolkit` methods: [`set_app_menu`](https://docs.rs/day-spec/latest/day_spec/trait.Toolkit.html#method.set_app_menu) and `set_context_menu`.

## Re-installing the same menu

[`set_app_menu`](https://docs.rs/day-core/latest/day_core/menu/fn.set_app_menu.html) compares the incoming model with the installed one, ignoring the action ids, because an app
declares its menu inside the page build, so every route change re-installs the same commands behind
freshly registered closures. A menu that differs only in those ids rebinds them onto the ids the
platform already holds and makes no toolkit call, which keeps a menu the user has open from closing
under them and stops the menu bar being rebuilt on every navigation. Anything else (a label, a
shortcut, an enablement, a new command) installs as before.

This is the rule the toolbar follows for the same reason ([docs/toolbars](toolbars.md), "Re-installing the same
bar"), where the rebuild also took the keyboard focus out of the search field.

## Nav-row context menus

A nav host's rows can each carry their own context menu ([`item`](https://docs.rs/day-pieces/latest/day_pieces/fn.item.html)`(…)`[`.context_menu`](https://docs.rs/day-pieces/latest/day_pieces/struct.NavItem.html#method.context_menu)`(vec![…])`
inside the [`.items`](https://docs.rs/day-pieces/latest/day_pieces/trait.NavBuilder.html#tymethod.items) mapper, [docs/navigation](navigation.md)) for the sidebar idioms every desktop app
grows: per-feed "Mark all read", per-project "Reveal in Finder", the Showcase's per-page
"Show Source". The entries are the same builders as everywhere else and lower through the
same action registry, so a chosen entry dispatches identically to a piece context menu; the
menus re-lower (re-localizing their labels) whenever the rows re-derive, like the
row titles.

Per toolkit: AppKit serves them through the outline's `menuForEvent:` (NSTableView-family
views consume right-clicks themselves, so a menu attached to a cell's subviews would never
be consulted); UIKit through the table delegate's row-context hook (the standard long-press
row menu); GTK a per-row `PopoverMenu` with secondary-click + long-press gestures; Qt one
[`QMenu`](https://doc.qt.io/qt-6/qmenu.html) per row popped from the list's custom-context request; Android a best-effort
`setNavRowMenus` follow-up after the nav mounts (the same off-critical-path rule as the row
tints, [docs/vectors](vectors.md)). Web and ArkUI drop them for now, same as the piece decorator's
matrix.

## Platform notes

Platform guidance: [Apple: menus](https://developer.apple.com/design/human-interface-guidelines/menus); [Windows: menus and context menus](https://learn.microsoft.com/en-us/windows/apps/design/controls/menus-and-context-menus).

- **Nested submenus** are unlimited on the desktop toolkits and iOS. Android menus support a single
  level of submenu (a platform limit); deeper submenus flatten into the nearest one.
- **Separators** render as dividers everywhere; on Android they become menu-group boundaries (dividers
  on API 28+).
- A [`context_menu(vec![])`](https://docs.rs/day-pieces/latest/day_pieces/trait.Decorate.html#method.context_menu) (empty) or a later reconfigure detaches/replaces the menu on the Piece.
- **Checked items** reach every toolkit that renders a menu at all. Android draws the check inside a
  single level of submenu like any other item; the composed presentation draws its own ✓ column.
  One observed gap: under **[macos-gtk](https://daybrite.dev/docs/reference/platforms "toolkit:macos-gtk")** the item dispatches and its state is correct, but the mark
  does not appear in the global menu bar — GTK derives the check from the action's state, and the
  quartz bridge that mirrors the model into [`NSMenu`](https://developer.apple.com/documentation/appkit/nsmenu) does not carry it across. Linux GTK's
  in-window `PopoverMenuBar` resolves the same action group directly and is unaffected.

## Dock menu

[`dock_menu(entries)`](https://docs.rs/day-pieces/latest/day_pieces/fn.dock_menu.html) installs the items macOS lists when the user right-clicks the app's Dock
icon, above the system's Show, Hide and Quit (`Cap::DockMenu`). The entries are the same
`MenuEntry` tree as [`app_menu`](https://docs.rs/day-pieces/latest/day_pieces/fn.app_menu.html), with ordinary closures, because the Dock menu only exists while
the app runs. It is live like [`app_menu`](https://docs.rs/day-pieces/latest/day_pieces/fn.app_menu.html): a derived closure rebuilds it whenever a signal it
reads changes, for a "Resume <document>" item or a check mark:

```rust
use day::prelude::*;

fn install_dock_menu(timer_running: Signal<bool>) {
    dock_menu(move || {
        vec![
            menu_item(if timer_running.get() {
                res::str::pause_timer()
            } else {
                res::str::start_timer()
            })
            .action(move || timer_running.set(!timer_running.get())),
            menu_item(res::str::new_note()).action(new_note),
        ]
    });
}
```

The app's launcher shortcuts ([docs/deep-links](deep-links.md#launcher-shortcuts)) come first
in the menu, then these entries. Other platforms have no Dock menu; their equivalents are the
shortcuts themselves: Windows jump lists, Linux `.desktop` actions, iOS quick actions, Android
launcher shortcuts.

## Runtime language changes

The app menu is live. Every title, [`enabled`](https://docs.rs/day-pieces/latest/day_pieces/struct.MenuEntry.html#method.enabled) and [`checked`](https://docs.rs/day-pieces/latest/day_pieces/struct.MenuEntry.html#method.checked) source is re-read, and the menu
re-lowered and re-installed, whenever one of them changes: [`menu_role`](https://docs.rs/day-pieces/latest/day_pieces/fn.menu_role.html) labels, `res::str`
titles and [`day::tr`](https://docs.rs/day-app/latest/day/fn.tr.html) all read the locale signal, so a preferences language picker
([docs/windows](windows.md)) retitles the whole bar, and a derived closure
([`app_menu(move || vec![..])`](https://docs.rs/day-pieces/latest/day_pieces/fn.app_menu.html)) re-runs on whatever else it reads. Replacement drops the
previous install's action closures; context menus share the dispatch map and are untouched,
and the durable Preferences/New Window dispatch ids always survive.

On AppKit a menu validates its items each time it opens or checks a key equivalent, and that
answer replaces what `setEnabled` set. Day's menu target answers `validateMenuItem:` from the
items it last built disabled, so a disabled item stays grey in the menu bar, the Dock menu
and a context menu (`tests/native_main_menu.rs`).

## The auto Preferences item + the Window menu

`day::register_preferences*` gives every platform its standard Settings…/Preferences item
(⌘, / Ctrl+comma; on the web the item has no shortcut, because the browser answers that key with
its own settings before the page sees it) without any menu code in the app, and macOS also auto-installs the standard
Window menu. The mechanics (injection into an installed menu, role rewiring, and the
[`register_new_window`](https://docs.rs/day-core/latest/day_core/windows/fn.register_new_window.html) builder) are described in [docs/windows](windows.md).

## Dynamic context menus

[`.context_menu(items)`](https://docs.rs/day-pieces/latest/day_pieces/trait.Decorate.html#method.context_menu) is declarative: one menu, set at build time. Some surfaces cannot
know their menu until the click lands (a canvas whose commands describe the selection under
the pointer, a tree whose rows each mean something different), so two summon-time forms
exist ([docs/tree](tree.md) is the driving case):

- [`.context_menu(|point: Point| … -> Vec<MenuEntry>)`](https://docs.rs/day-pieces/latest/day_pieces/trait.Decorate.html#method.context_menu) on any piece (the same [`context_menu`](https://docs.rs/day-pieces/latest/day_pieces/trait.Decorate.html#method.context_menu)
  that takes a fixed list; a closure taking the point must type its argument): the closure runs
  when the user summons the menu (right-click on desktop, long-press on touch), receives the
  location in the piece's own coordinates, and whatever it returns is shown. A closure with no
  argument ([`.context_menu(|| …)`](https://docs.rs/day-pieces/latest/day_pieces/trait.Decorate.html#method.context_menu)) builds on summon without the point. An empty result shows
  nothing. The closure may adjust app state first (select what is under the pointer, then
  build); it runs on the UI thread, outside any day-core borrow, like every other synchronous
  Toolkit callback.
- [`tree`](https://docs.rs/day-pieces/latest/day_pieces/fn.tree.html)`(…)`[`.row_context_menu`](https://docs.rs/day-pieces/latest/day_pieces/trait.TreeBuilder.html#tymethod.row_context_menu)`(|key| … -> Vec<MenuEntry>)`: the per-row form, handed the row's
  key. By convention, a summon on a row outside the current selection selects that row
  first, so the menu describes what it acts on.

Layout-only decorators such as [`.padding`](https://docs.rs/day-pieces/latest/day_pieces/trait.Decorate.html#method.padding) and [`.frame`](https://docs.rs/day-pieces/latest/day_pieces/trait.Decorate.html#method.frame) forward dynamic menus to the first
native root beneath them, just like static menus.

Action closures are lowered per summon into their own scope, disposed when the next summon
(or the piece's teardown) replaces them, so per-click menus never accumulate registrations.

Toolkits: the duty is [`Toolkit::set_context_menu_fn`](https://docs.rs/day-spec/latest/day_spec/trait.Toolkit.html#method.set_context_menu_fn) (default no-op). AppKit serves it from
`menuForEvent:` on the canvas view and the tree's outline; GTK from a button-3 click (and a
long-press) building a one-summon `PopoverMenu`; UIKit from [`UIContextMenuInteraction`](https://developer.apple.com/documentation/uikit/uicontextmenuinteraction),
whose configuration callback is already summon-time, and the tree's rows from the
collection view's own `contextMenuConfigurationForItemAtIndexPath`. On AppKit the covered
surfaces are canvases, tree rows, and recycling list rows. Lists resolve the provider from
the clicked visible cell (including its layout wrappers), preserve selection, and invoke it
only at summon time. Empty menus suppress presentation; blank list space does not invoke a
row provider. Container and plain-label clicks resolve the nearest dynamic owner through
the live view hierarchy, so recycled descendants never hold copied providers. Selectable
labels keep their native text menu. Other controls keep the static `.menu` path. The native regression is
`crates/day-toolkit-appkit/tests/native_list_menus.rs`. GTK's
form is generic over any widget. Qt connects `customContextMenuRequested` to a callback
that asks the provider and pops a fresh [`QMenu`](https://doc.qt.io/qt-6/qmenu.html) per summon (`day_qt_context_menu_fn`),
generic over any widget like GTK's.

Material calls the provider on long press and builds a fresh Android
[`PopupMenu`](https://developer.android.com/reference/android/widget/PopupMenu).
The callback receives the touch location in local dp; keyboard and accessibility summons
use the origin. Ordinary taps still select list rows, and scrolling keeps native touch
interception. Replacing or removing the menu dismisses its popup. Releasing the view removes
its provider; an empty result or a view removed by its own provider shows no menu.
Native lifecycle tests live in `crates/day-toolkit-material/tests/android/`.

Dynamic context menus are currently missing on WinUI (Windows), its deprecated system
XAML target, and ArkUI (HarmonyOS). The Windows targets support fixed context menus. AppKit, UIKit, GTK, Qt, and Material provide native
dynamic menus; Web uses the composed presentation below. DayScript's `context_menu` step
invokes the model directly, so it does not verify a toolkit's native menu presentation.

### The composed presentation (Web)

A toolkit with no native menu to hand the model to reports the summon instead: Web's
shim listens for the browser's `contextmenu` (default prevented; **primary-button taps and
drags ignore the right button**, or the summon's own pointer-up would come out as a tap and
re-target the selection under the menu it just built) and emits
`Event::ContextMenu { local, window }`, carrying the point in the node's coordinates for the
app's provider and the same point in window coordinates for placement. The `.context_menu*`
decorators mount a lazily-armed, unrouted cover beside the decorated node (inside an
overlay-host wrapper, so single-child layouts still reach it in the place pass); on the
event they run the same provider and present the lowered model as day pieces at the summon
point, pulled inside the window near edges: item rows (`day-menu-item-N` ids, so a browser
test can click them), separators, inlined submenus, role items resolved to their standing
dispatchers, and disabled items dimmed. A tap outside dismisses. Toolkits that serve
menus natively never emit the event, so the fallback costs them nothing, not even a node,
until a first summon that never comes.

The app menu takes the other route: the toolkit keeps the model. [`set_app_menu`](https://docs.rs/day-spec/latest/day_spec/trait.Toolkit.html#method.set_app_menu) reduces it to
what the web can answer (window and process roles out, a role that lowered without a day
action out, empty submenus and stranded separators pruned, an injected role item given its
catalog label) and hands it to the shim as the trailing button's pull-down, so the popover is
the one a [toolbar pull-down](toolbars.md) already gets: item rows (`data-menu-id` carries the
app's [`.id`](https://docs.rs/day-pieces/latest/day_pieces/struct.MenuEntry.html#method.id), for a browser test), separators, inlined submenus, a check column, dimmed
disabled rows, the shortcut hint at each row's trailing edge, dismissed by a press outside or
Escape, pulled back inside the window at the right edge. A chosen row emits
`Event::MenuAction(id)` like every other toolkit's item, so [`dispatch_menu_action`](https://docs.rs/day-core/latest/day_core/menu/fn.dispatch_menu_action.html) runs the
app's closure, and the role items reach the standing dispatchers they lowered to. The model's
accelerators are live ([above](#keyboard-shortcuts)). A dayscript `menu:` step never needs the
popover: it dispatches by action id straight from the installed model.

An app whose context menu commands need the clipboard (Cut/Copy/Paste items) calls
[`day::invoke_edit(EditOp::…)`](https://docs.rs/day-app/latest/day/fn.invoke_edit.html), the same handler (transport included) that the platform's own
Edit route reaches, instead of duplicating the clipboard plumbing.
