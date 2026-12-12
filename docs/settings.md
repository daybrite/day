---
navTitle: "Settings"
title: "Settings and About"
description: "day-piece-settings: typed persisted prefs, a semantic declaration of groups and rows, and the Settings and About surfaces every toolkit presents its own way."
---

<!--
Copyright © The Daybrite Project
SPDX-License-Identifier: CC-BY-SA-4.0
-->

# Settings and About

Settings give people a place to adjust an app's behavior to their needs. Grouping related options
makes those choices easier to find and revisit.

`day-piece-settings` declares app preferences and an About screen together. It organizes settings
into groups and rows, connects them to stored values, and installs the platform’s menu entries where
available:

## Add to your app

Add [`day-piece-settings`](https://github.com/daybrite/day/tree/main/crates/day-piece-settings) to your app:

```sh
cargo add 'day-piece-settings@0.*'
```

`day build -t <target>` enables this direct dependency’s matching toolkit feature
automatically. No dependency entry is needed in `Day.toml`.

| Platforms / toolkits | Availability |
| --- | --- |
| [macOS](https://daybrite.dev/docs/reference/platforms/macos-appkit "toolkit:macos-appkit"), [iOS](https://daybrite.dev/docs/reference/platforms/ios-uikit "toolkit:ios-uikit"), [Android](https://daybrite.dev/docs/reference/platforms/android-material "toolkit:android-material"), [Windows](https://daybrite.dev/docs/reference/platforms/windows-winui "toolkit:windows-winui"), [Linux](https://daybrite.dev/docs/reference/platforms "toolkit:linux-gtk,linux-qt") ([GTK](https://daybrite.dev/docs/reference/platforms/linux-gtk "toolkit:linux-gtk") / [Qt](https://daybrite.dev/docs/reference/platforms/linux-qt "toolkit:linux-qt")), [HarmonyOS](https://daybrite.dev/docs/reference/platforms/harmony-arkui "toolkit:harmony-arkui"), Web | Composed settings UI; presentation follows the target’s window and navigation capabilities. |

```rust
use day_piece_settings::prelude::*;

// root(), after the locale catalog installs and before app_menu:
let prefs = Preferences::new()
    .about(About::from_manifest().website("https://daybrite.dev"))
    .group(general_group(res::locales::ALL)) // Appearance + Language
    .group(
        Group::new("weather", res::str::settings_weather())
            .icon(res::vectors::prefs_weather)
            .row(rows::choice(
                &UNIT,
                res::str::settings_unit(),
                [
                    (Unit::Celsius, res::str::unit_c()),
                    (Unit::Fahrenheit, res::str::unit_f()),
                ],
            ))
            .row(
                rows::text(&HOST, res::str::settings_host())
                    .placeholder(res::str::api_example_org()),
            ),
    )
    .install();
```

[`install()`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.Preferences.html#method.install) registers the Preferences window and its Settings…/Preferences menu item on the
desktops, the About window and its About menu item, the `settings/<group>` string routes, and
collects the groups other crates contribute. On the platforms without a menu bar the app puts
the surface in its navigation:

```rust
nav(section)
    .items((
        item(Section::Welcome, res::str::nav_welcome()).page(welcome_page),
        prefs.nav_item(Section::Settings).map(|i| i.icon(res::vectors::tab_settings)),
    ))
```

[`prefs.nav_item(key)`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.Prefs.html#method.nav_item) is an `Option<NavItem>` carrying the settings page: `Some` exactly when
the platform gives no app menu (the phones, `Cap::AppMenu` unsupported), `None` elsewhere, and
an `Option` is valid nav content, so the same source compiles everywhere and the section appears
only where it should. [`.map(|i| i.icon(..))`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.About.html#method.icon) decorates it like any other item. [`day_piece_settings::open()`](https://docs.rs/day-piece-settings/latest/day_piece_settings/fn.open.html) opens the window on desktop and selects the
section on a phone (a welcome page's "Settings" link).

The UI snippets use generated `res::str` accessors from an app's Fluent catalog; see the
[example messages](/docs/reference/localization#reference-example-messages) and [catalog setup](/docs/how-to/localization).

## Values: `Pref<T>`

A setting is a static, used from anywhere:

```rust
pub static SNAP: Pref<bool> = Pref::new("sketch.snap", || true);
pub static UNIT: Pref<Unit> = Pref::new("skies.unit", || Unit::Celsius);

pref_enum! {
    /// Stored as "c" / "f".
    pub enum Unit { Celsius = "c", Fahrenheit = "f" }
}

let temp = label(move || format_temp(UNIT.get()));   // tracked read
UNIT.set(Unit::Fahrenheit);                          // signal + store
UNIT.watch(|u| reload(*u));                          // later changes, in the current scope
let sig: Signal<Unit> = UNIT.signal();               // for a control or a binding
SNAP.reset();                                        // default again; the key leaves the store
```

| | |
|---|---|
| [`Pref::new(key, default)`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.Pref.html#method.new) | `const fn`; `default` is a function so the static needs no `Sync` value. The signal is created on the UI thread on first use, seeded from the store, and lives for the process. `Pref` is `Copy`. |
| [`.env("DAY_THEME")`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.Pref.html#method.env) | The env-wins rule: while the variable is set the stored value yields to the default for this run, so `day launch --env` runs and CI variant loops stay deterministic. Writes still persist. |
| `PrefValue` | `encode`/`decode` through one string. Implemented for `bool`, `i32`, `i64`, `u32`, `u64`, `f64`, `String`; `pref_enum!` implements it for an enum under short stable tags and gives it `ALL`. |
| [`persistence_failures()`](https://docs.rs/day-piece-settings/latest/day_piece_settings/fn.persistence_failures.html) | A `Signal<Vec<String>>` of the keys whose last store write the store refused (also logged). The in-memory value stays what the user chose for this run and will not survive a relaunch, which is what an app watching the signal can say. A key leaves the list when its own next write lands. [`reset`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.Pref.html#method.reset) removes through the same checked path, so a refused removal is reported even when the value already sat at its default. |
| [`get`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.Pref.html#method.get), [`get_untracked`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.Pref.html#method.get_untracked), [`set`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.Pref.html#method.set), [`reset`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.Pref.html#method.reset), [`is_default`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.Pref.html#method.is_default), [`watch`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.Pref.html#method.watch), [`signal`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.Pref.html#method.signal), [`key`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.Pref.html#method.key) | The runtime API. A pref is a signal, so reading one inside another signal's `update` closure re-enters the reactive runtime and panics ("RefCell already borrowed"): read it before the `update`. Every write to the signal persists, whichever path wrote it ([`set`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.Pref.html#method.set), a control bound to [`signal()`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.Pref.html#method.signal), the app). The store holds only non-default values: a value equal to the default removes the key, so [`reset`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.Pref.html#method.reset) and "set to the default" agree, and a changed default on upgrade reaches every user who never chose otherwise. |

### Where values live

Values go through a `Store`:

```rust
pub trait Store: 'static {
    fn get(&self, key: &str) -> Option<String>;
    fn set(&self, key: &str, value: &str) -> bool;
    fn remove(&self, key: &str) -> bool;
}
```

The default is `NativeStore`, which is [day-part-preferences](prefs.md): [`NSUserDefaults`](https://developer.apple.com/documentation/foundation/nsuserdefaults) on macOS
and iOS, [`SharedPreferences`](https://developer.android.com/reference/android/content/SharedPreferences) on Android, a per-app file under the user's config directory on
Linux, Windows and HarmonyOS, `localStorage` on the web. [`install_store(..)`](https://docs.rs/day-piece-settings/latest/day_piece_settings/fn.install_store.html) before
[`Preferences::install`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.Preferences.html#method.install) replaces it (a `MemoryStore` for tests and deterministic script runs, or
the app's own database). There is no second storage layer and no sync: the platform store
already is the right place, and a value that is one JSON document stays one key.

## The declaration

| | |
|---|---|
| [`Group::new(id, title)`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.Group.html#method.new) | `id` is the route segment and the element id (`prefs_group:<id>`), so it must not equal a key of the app's own navigation (an `account` group beside an `account` section is reached by the section); `title` is any text source. [`.icon(res::vectors::x)`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.Group.html#method.icon) or [`.icon(Symbol::Settings)`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.Group.html#method.icon), [`.subtitle(..)`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.Group.html#method.subtitle) (the mobile root list's second line), [`.image(source)`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.Group.html#method.image) (a picture for the group's row on the mobile root, in place of the icon glyph), [`.section(..)`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.Group.html#method.section), [`.row(..)`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.Group.html#method.row) (appends to a trailing untitled section), [`.sections_with(build)`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.Group.html#method.sections_with) (sections read when the page is built, see [below](#featured-groups-and-live-sections)), [`.custom(build)`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.Group.html#method.custom) (a bespoke piece that is the whole page), [`.featured()`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.Group.html#method.featured) (a separate card at the top of the mobile root), [`.order(n)`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.Group.html#method.order), `.available(|| bool)`, `.requires(Cap)`. |
| [`Section::new()`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.Section.html#method.new) | [`.title(..)`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.Section.html#method.title), [`.footer(..)`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.Section.html#method.footer), [`.row(..)`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.Group.html#method.row), [`.rows(..)`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.Section.html#method.rows). One card. |
| [`rows::toggle(&pref, title)`](https://docs.rs/day-piece-settings/latest/day_piece_settings/rows/fn.toggle.html) | On/off. |
| [`rows::choice(&pref, title, [(value, label), …])`](https://docs.rs/day-piece-settings/latest/day_piece_settings/rows/fn.choice.html) | One of N: a menu, or [`.segmented()`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.Row.html#method.segmented) for a few short labels. Two-way: a write to the pref from elsewhere (a menu command) moves the control. On [Android](https://daybrite.dev/docs/reference/platforms/android-material "toolkit:android-material") every choice row is a list preference instead: the current option is the row's second line, and a tap opens Material's single-choice dialog, titled with the row, with the current option checked. A pick closes the dialog and writes the pref; Cancel changes nothing. |
| [`rows::slider(&pref, title, lo..=hi)`](https://docs.rs/day-piece-settings/latest/day_piece_settings/rows/fn.slider.html) | [`.step(n)`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.Row.html#method.step), [`.value_text(fn)`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.Row.html#method.value_text) (the value label carries `<id>-value`). |
| [`rows::stepper(&pref, title, lo..=hi)`](https://docs.rs/day-piece-settings/latest/day_piece_settings/rows/fn.stepper.html) | A small integer. [`.step(n)`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.Row.html#method.step). The composed control's buttons carry `<id>-decrement` / `<id>-increment` and the value label `<id>`. On [Android](https://daybrite.dev/docs/reference/platforms/android-material "toolkit:android-material") the row shows the value as its second line, and a tap opens a dialog holding the platform's number wheel at the current value. OK writes the pref; Cancel changes nothing. The row carries `<id>` and has no buttons, so a script sets the value with `set_value` on `<id>`, which holds it to the bounds. |
| [`rows::text(&pref, title)`](https://docs.rs/day-piece-settings/latest/day_piece_settings/rows/fn.text.html) | [`.placeholder(..)`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.Row.html#method.placeholder), [`.secure()`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.Row.html#method.secure). Every edit persists. On [Android](https://daybrite.dev/docs/reference/platforms/android-material "toolkit:android-material") the row shows the text as its second line (dots when secure, the row's caption while empty), and a tap opens a dialog holding a Material text field with the text selected and the keyboard up. OK or the keyboard's Done writes the pref; Cancel changes nothing. `input` on the row's id sets the text. |
| [`rows::action(title, on)`](https://docs.rs/day-piece-settings/latest/day_piece_settings/rows/fn.action.html) | A command: the button carries the title, and a [`.caption`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.Row.html#method.caption) stands alone beside it as the explanatory line. [`.destructive()`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.Row.html#method.destructive), [`.confirm(message)`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.Row.html#method.confirm) (an alert first) with [`.confirm_label(..)`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.Row.html#method.confirm_label) for its button, [`.busy(signal)`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.Row.html#method.busy). |
| [`rows::link(title, url)`](https://docs.rs/day-piece-settings/latest/day_piece_settings/rows/fn.link.html) | Opens the URL. |
| [`rows::navigate(title, build)`](https://docs.rs/day-piece-settings/latest/day_piece_settings/rows/fn.navigate.html) | Pushes a sub-page (a chevron row); a sub-window on desktop. |
| [`rows::info(title, value)`](https://docs.rs/day-piece-settings/latest/day_piece_settings/rows/fn.info.html) | Read-only. [`.copyable()`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.Row.html#method.copyable). |
| [`rows::note(text)`](https://docs.rs/day-piece-settings/latest/day_piece_settings/rows/fn.note.html) | A footnote inside the card. |
| [`rows::custom(build)`](https://docs.rs/day-piece-settings/latest/day_piece_settings/rows/fn.custom.html) | Any piece as a row. |

Every row takes [`.caption(..)`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.Row.html#method.caption) (a secondary line), [`.id(day::id!(name))`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.Row.html#method.id) (default `pref:<key>` for a pref
row), [`.enabled(on)`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.Row.html#method.enabled) and [`.busy(on)`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.Row.html#method.busy) (a `bool`, a signal or a closure), and [`.available(|| bool)`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.Row.html#method.available)
/ [`.requires(Cap)`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.Row.html#method.requires).
[`.image(source)`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.Row.html#method.image) puts a picture at the row's leading edge, drawn as a rounded tile: a
bundled image, or encoded bytes (`Arc<Vec<u8>>`, a downloaded thumbnail). It suits a link, navigate,
action or info row that stands for a thing with a face (an app, an account, a device). The
[iOS](https://daybrite.dev/docs/reference/platforms/ios-uikit "toolkit:ios-uikit") table cell and the [Android](https://daybrite.dev/docs/reference/platforms/android-material "toolkit:android-material") list item draw it in their own image slot, and every composed
page draws it beside the row. The GTK and Qt preferences windows and the [HarmonyOS](https://daybrite.dev/docs/reference/platforms/harmony-arkui "toolkit:harmony-arkui") list show the
row with its texts alone.
[`.icon(..)`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.Row.html#method.icon) puts a glyph there instead, drawn in the list's icon color like a group's icon: a
bundled vector or a standard `Symbol`. It suits a row that reads better with a marker than a face,
such as a link to the docs. An image takes its place on a row that has both, and the same three
toolkits show an iconed row with its texts alone.
A long caption wraps inside the title column rather than widening it; prose that belongs to
the whole card goes in [`Section::footer`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.Section.html#method.footer). A color value has no row of its own yet: wrap
[`day-pieces`](/docs/reference/colorpicker) in [`rows::custom`](https://docs.rs/day-piece-settings/latest/day_piece_settings/rows/fn.custom.html) over a hex `Pref<String>`. Rows never name a
toolkit; a different control on one platform is a [`rows::custom`](https://docs.rs/day-piece-settings/latest/day_piece_settings/rows/fn.custom.html) with `PerTarget` inside.

The row constructors live in the `rows` module and are used qualified, because several share a
name with a piece in the prelude ([`toggle`](https://docs.rs/day-pieces/latest/day_pieces/fn.toggle.html), [`slider`](https://docs.rs/day-pieces/latest/day_pieces/fn.slider.html), [`link`](https://docs.rs/day-pieces/latest/day_pieces/fn.link.html), [`navigate`](https://docs.rs/day-pieces/latest/day_pieces/fn.navigate.html)).

### Featured groups and live sections

Two [`Group`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.Group.html) options serve a group that another crate contributes to every app that depends on
it, such as a publisher's page:

```rust
Group::new("publisher", res::str::title())
    .subtitle(res::str::subtitle())
    .image(mark_png())                 // Arc<Vec<u8>>: the crate carries the picture
    .featured()
    .section(Section::new().row(rows::link(res::str::website(), "https://example.org")))
    .sections_with(|| {
        // Tracked: when CATALOG changes while the page is open, the page is rebuilt.
        let apps = CATALOG.get();
        vec![Section::new().title(res::str::more_apps()).rows(apps.iter().map(|app| {
            rows::link(app.name.clone(), app.store_url.clone())
                .caption(app.summary.clone())
                .image(app.icon.clone())
        }))]
    })
```

- [`.featured()`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.Group.html#method.featured) gives the group a separate card at the top of the mobile root, under the
  About header and ahead of the app's groups. A featured group does not count toward the
  one-group rule: an app whose single group shows its rows inline on the root keeps them inline,
  with the featured card above them. The desktop Preferences window lists a featured group as an
  ordinary page, in [`.order(n)`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.Group.html#method.order) position.
- [`.sections_with(build)`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.Group.html#method.sections_with) appends sections that are computed each time the group's page is
  built: a list that arrives from the network, rows that follow a signal. Reads inside `build`
  are tracked, and a change rebuilds the page while it is on screen. `build` runs when the page
  opens and not before, so it is also the place to start the download the page shows. A group
  with live sections is always a separate page: the mobile root lists it as a row even when it is
  the only group. A desktop Preferences window builds every page's declared rows when it opens,
  and reads a page's live sections when that page is first selected. The GTK and Qt windows
  then replace the live rows in place when something `build` read changes.

### The General group

[`general_group(res::locales::ALL)`](https://docs.rs/day-piece-settings/latest/day_piece_settings/fn.general_group.html) is the group every app starts with: Appearance (Light /
Dark / System, id `theme_picker`, present only where the toolkit honors a runtime override,
`Cap::Appearance`) and Language (System plus every bundled locale under its own name, id
`language_picker`). The prefs behind them are `APPEARANCE` (`day.appearance`) and `LANGUAGE`
(`day.locale`); a View menu or a toolbar that also sets the theme writes the same pref, so the
two can never disagree. [`wire_general()`](https://docs.rs/day-piece-settings/latest/day_piece_settings/fn.wire_general.html) applies the stored values at boot and keeps applying
changes; the group calls it, and an app using the rows alone ([`appearance_row()`](https://docs.rs/day-piece-settings/latest/day_piece_settings/fn.appearance_row.html),
[`language_row(..)`](https://docs.rs/day-piece-settings/latest/day_piece_settings/fn.language_row.html)) gets it the same way. `DAY_THEME` and `DAY_LOCALE` win at boot.

### Appearance on [Android](https://daybrite.dev/docs/reference/platforms/android-material "toolkit:android-material")

On [Android](https://daybrite.dev/docs/reference/platforms/android-material "toolkit:android-material") a theme pick, and a language pick, **recreates the activity**. A Material DayNight
theme resolves its light or dark variant when the activity's theme is resolved, at creation,
and a live view never re-resolves the colors it was inflated with; so once
`UiModeManager.setApplicationNightMode` has changed the app's `uiMode`, `DayActivity` recreates
itself from `onConfigurationChanged`, which is also what the platform does for any app that
leaves a system theme switch to it. The manifest keeps `uiMode` and `locale` in
`configChanges` so that the recreation is Day's, taken once the new configuration is in hand.
Two things make the recreation read as a theme change rather than a relaunch:

- **A crossfade, not a flash.** The outgoing activity captures its window ([`PixelCopy`](https://developer.android.com/reference/android/view/PixelCopy), the
  composited frame) before `recreate()`, the next activity lays the capture over its window
  from its first frame, and once the re-mounted tree has built, restored its route and laid
  out, the capture fades over the new content in 250 ms. A user who removed animations
  ([`reduce_motion`](https://docs.rs/day-core/latest/day_core/fn.reduce_motion.html), [accessibility](accessibility.md)) gets the cut instead. One capture
  exists at a time, released when the overlay comes down or the activity finishes; a tree
  that never settles drops it after a few seconds rather than keeping the old frame on
  screen.
- **The same place, not the first tab.** The recreation re-runs the app's `root()`: the tree
  is re-mounted, root-scope state ([`Signal::global`](https://docs.rs/day-reactive/latest/day_reactive/struct.Signal.html#method.global), [`Ambient::app()`](https://docs.rs/day-core/latest/day_core/trait.Ambient.html#method.app), every `Pref`) survives,
  but every signal `root()` creates starts over. A nav surface with [`.restore(key)`](https://docs.rs/day-pieces/latest/day_pieces/trait.NavBuilder.html#tymethod.restore) reads its
  own place back ([navigation](navigation.md)); for everything else day-toolkit-material saves the full
  [`current_route()`](https://docs.rs/day-pieces/latest/day_pieces/fn.current_route.html) into the activity's instance state (`DayBridge.navState`, under the
  reserved key `day.route`) just before the teardown and [`navigate`](https://docs.rs/day-pieces/latest/day_pieces/fn.navigate.html)s to it one turn after the
  first build, so an app comes back on the section and the pushed page it was on (Settings ▸
  Reading, say). A launch deep link still pending wins over the saved route, as it wins over
  [`.restore`](https://docs.rs/day-pieces/latest/day_pieces/trait.NavBuilder.html#tymethod.restore), and the saved route is consumed either way. The route restore and the fade are
  ordered: the overlay comes down after the restored page is laid out.

A scripted run sees the whole switch as one step: `ui_idle` reports busy from the moment the
theme is asked for until the crossfade is done, so `select: { id: theme_picker, index: 1 }`
followed by `wait_idle` and `assert_route` proves both halves. Secondary [windows](https://daybrite.dev/docs/reference/platforms/windows-winui "toolkit:windows-winui") do not survive
the primary's recreation (their activities go down with it), and a `std::sync::Once` in
`root()` runs once per process, not per mount.

## About

```rust
About::from_manifest() // name, version and build from Day.toml via `day build`
    .tagline(res::str::about_tagline())
    .copyright("© The Daybrite Project")
    .icon(res::images::icon)
    .website("https://…")                       // titled "Website" from Day's catalog
    .source("https://github.com/…")             // titled "Source Code"
    .link(res::str::about_forum(), "https://…") // any other link, with the app's own title
    .privacy("https://…")
    .section(                                    // the app's own rows, under the links
        Section::new()
            .title(res::str::about_details())
            .row(rows::info(res::str::about_engine(), day::VERSION))
            .row(rows::link(res::str::about_docs(), "https://…").icon(Symbol::Book)),
    )
    .credits(res::str::about_credits())
    .licenses(|| {
        let file = resource(res::assets::licenses_txt).expect("bundled license text");
        String::from_utf8_lossy(file.as_slice()).into_owned()
    })
    .custom(build) // replaces the composed body
```

[`.section(..)`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.About.html#method.section) adds a section of ordinary settings rows: facts as [`rows::info`](https://docs.rs/day-piece-settings/latest/day_piece_settings/rows/fn.info.html), more
links, pages to push. The phones and the composed page draw it with the native rows a settings
group uses: on Android a category header over Material list items, the way Settings › About phone
reads; on iOS an inset grouped section of value cells, as in Settings › General › About. The GTK
About dialog and the macOS About panel show their own fields only.

Where windows open as covers (`Cap::MultiWindow` unsupported: the web, phones), About is a sheet
on a wide screen and a cover on a narrow one, with its title and a Done button (`about_done`),
like Settings there.

[`from_manifest()`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.About.html#method.from_manifest) reads the identity `day build`/`day launch` export (`DAY_APP_ID`,
`DAY_APP_VERSION`, `DAY_APP_BUILD`, `DAY_APP_TITLE`), falling back to the launch window's app
name and [`WindowOptions::version`](https://docs.rs/day-spec/latest/day_spec/struct.WindowOptions.html#method.version). The core catalog carries the labels (`day_about_version`,
`day_about_website`, `day_about_source`, `day_about_privacy`, `day_about_licenses`,
`day_about_acknowledgements`) in seven languages.

Presentation: a Day window (`WindowKind::About`, singleton key `day.about`, fixed, centered,
out of the macOS Window menu) on macOS, Qt and Windows, a cover on the web; libadwaita's [`AdwAboutDialog`](https://gnome.pages.gitlab.gnome.org/libadwaita/doc/main/class.AboutDialog.html)
on GTK when the About has no [`custom`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.About.html#method.custom) piece (with one, the composed page in an [`AdwDialog`](https://gnome.pages.gitlab.gnome.org/libadwaita/doc/main/class.Dialog.html) over
the app window); on the phones and HarmonyOS, the header card at the top of the settings root
page, which opens the About page. The menu item is `MenuRole::About`:
the macOS App menu's "About <App>", Help ▸ About elsewhere, in both the default bar and an
installed [`app_menu`](https://docs.rs/day-pieces/latest/day_pieces/fn.app_menu.html). [`day::open_about()`](https://docs.rs/day-app/latest/day/fn.open_about.html) opens it from anywhere.

## Presentation

| Platform | Shell | Rows | Entry |
|---|---|---|---|
| [macOS](https://daybrite.dev/docs/reference/platforms/macos-appkit "toolkit:macos-appkit") ([appkit](https://daybrite.dev/docs/reference/platforms/macos-appkit "toolkit:macos-appkit")) | A fixed-width panel with an [`NSToolbar`](https://developer.apple.com/documentation/appkit/nstoolbar) in preference style: one selectable icon+label item per group, the window fitting each page. One group: the page alone. | Composed: title leading, control trailing, in the grouped card (`SurfaceRole::SectionCard`). | App menu Settings… ⌘, |
| GNOME ([gtk](https://daybrite.dev/docs/reference/platforms/linux-gtk "toolkit:linux-gtk")) | libadwaita's [`AdwPreferencesDialog`](https://gnome.pages.gitlab.gnome.org/libadwaita/doc/main/class.PreferencesDialog.html), presented over the app window (a floating sheet in a wide window, a bottom sheet in a narrow one; Escape closes; on [macOS](https://daybrite.dev/docs/reference/platforms/macos-appkit "toolkit:macos-appkit") always a window of its own, see [docs/windows](windows.md)): one [`AdwPreferencesPage`](https://gnome.pages.gitlab.gnome.org/libadwaita/doc/main/class.PreferencesPage.html) per group with its icon and title, the dialog's own view switcher and search once there are two or more; each page a column of [`AdwPreferencesGroup`](https://gnome.pages.gitlab.gnome.org/libadwaita/doc/main/class.PreferencesGroup.html)s (title and description from the section's title and footer) holding `.boxed-list` rows. The dialog fits the tallest page (up to the declared height); a taller page scrolls inside its own page. A navigate row pushes its page into the dialog as an [`AdwNavigationPage`](https://gnome.pages.gitlab.gnome.org/libadwaita/doc/main/class.NavigationPage.html) with a back button. | [`AdwActionRow`](https://gnome.pages.gitlab.gnome.org/libadwaita/doc/main/class.ActionRow.html) with the Day control mounted as its suffix; a custom row an [`AdwPreferencesRow`](https://gnome.pages.gitlab.gnome.org/libadwaita/doc/main/class.PreferencesRow.html) holding the piece at the row's width; a note a caption under the group's list. About is [`AdwAboutDialog`](https://gnome.pages.gitlab.gnome.org/libadwaita/doc/main/class.AboutDialog.html); an About with a [`custom`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.About.html#method.custom) piece is the composed page in an [`AdwDialog`](https://gnome.pages.gitlab.gnome.org/libadwaita/doc/main/class.Dialog.html) over the window. | Preferences Ctrl+, |
| [Windows](https://daybrite.dev/docs/reference/platforms/windows-winui "toolkit:windows-winui") ([winui](https://daybrite.dev/docs/reference/platforms/windows-winui "toolkit:windows-winui")) | The composed sidebar ([`NavigationView`](https://learn.microsoft.com/en-us/windows/windows-app-sdk/api/winrt/microsoft.ui.xaml.controls.navigationview)) + page window. | A settings-card row: card fill and stroke, header and description, the control at the trailing edge. Narrow cards move the control below the text instead of squeezing the header. | File ▸ Settings Ctrl+, |
| KDE ([qt](https://daybrite.dev/docs/reference/platforms/linux-qt "toolkit:linux-qt")) | The preferences dialog KDE's `KConfigDialog`/`KPageDialog` are made of: a fixed-width [`QListWidget`](https://doc.qt.io/qt-6/qlistwidget.html) of icon+label page entries (two or more groups) beside a [`QStackedWidget`](https://doc.qt.io/qt-6/qstackedwidget.html) of pages under a title header; each page a column of [`QGroupBox`](https://doc.qt.io/qt-6/qgroupbox.html)es (one per section, titled with it; an untitled section is a bare form) holding a [`QFormLayout`](https://doc.qt.io/qt-6/qformlayout.html) of right-aligned labels, the footer a dim line under the rows. The window fits the tallest page (up to the declared height); a taller page scrolls inside its own page. One group: the page alone. | A form row with the Day control as the field, in a cell sized by Day; a custom row a cell spanning the form at its width; an action or navigate row a [`QPushButton`](https://doc.qt.io/qt-6/qpushbutton.html) (red for a destructive one, an arrow for a navigate row) with its caption under it; a link row a link label; a note a dim line. | Preferences Ctrl+, |
| [iOS](https://daybrite.dev/docs/reference/platforms/ios-uikit "toolkit:ios-uikit"), [Android](https://daybrite.dev/docs/reference/platforms/android-material "toolkit:android-material"), [HarmonyOS](https://daybrite.dev/docs/reference/platforms/harmony-arkui "toolkit:harmony-arkui") | The navigation presentation: a root page (About header, a card per [featured](#featured-groups-and-live-sections) group, then the groups as chevron rows; one group: its rows inline) in a [`nav_stack`](https://docs.rs/day-pieces/latest/day_pieces/fn.nav_stack.html) that pushes one page per group. On [iOS](https://daybrite.dev/docs/reference/platforms/ios-uikit "toolkit:ios-uikit") the pages are a [`UITableView`](https://developer.apple.com/documentation/uikit/uitableview) in the inset grouped style: configured [`UITableViewCell`](https://developer.apple.com/documentation/uikit/uitableviewcell)s with the system disclosure chevron, header and footer text, selection highlight on touch, and the Day control as the cell's accessory (a slider under its title, a custom row as the whole cell). On [Android](https://daybrite.dev/docs/reference/platforms/android-material "toolkit:android-material") the pages are the Material 3 preference screen: full-bleed rows with category headers and footnotes, a ripple on every tappable row, the About header a large list item. On [HarmonyOS](https://daybrite.dev/docs/reference/platforms/harmony-arkui "toolkit:harmony-arkui") they are a `List` of `ListItemGroup` cards. | Inset-grouped / Material preference / list-item rows with the Day control trailing (a slider under its title on [Android](https://daybrite.dev/docs/reference/platforms/android-material "toolkit:android-material")). | The app's nav item; [`open()`](https://docs.rs/day-piece-settings/latest/day_piece_settings/fn.open.html) presents a cover with a Done button where no item is mounted. |
| [Web](https://daybrite.dev/docs/reference/platforms/web-dom "toolkit:web-dom") | The navigation presentation, presented as a modal sheet over the frosted page (a full-window cover on a narrow window) whose header carries the stack title, the back button once a page is pushed, and the Done button, with Escape closing it too, opened from the toolbar's app-menu button (Web emulates the app menu: `Cap::AppMenu` is `Emulated`, so Settings…, About and every app command live behind the ⋯ button, and [`navigate("settings/<group>")`](https://docs.rs/day-piece-settings/latest/day_piece_settings/rows/fn.navigate.html) routes to the cover). | Composed. | The ⋯ app-menu button, with no shortcut (the browser keeps ⌘, / Ctrl+comma); no nav item ([`in_nav()`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.Prefs.html#method.in_nav) is false). |

HarmonyOS group pages place their native card list inside a Day [`scroll`](https://docs.rs/day-pieces/latest/day_pieces/fn.scroll.html). The inner list
measures its full content and disables its own scrolling, leaving one viewport for gestures
and dayscript [`scroll_to`](https://docs.rs/day-core/latest/day_core/fn.scroll_to.html) to reveal controls in custom groups. [`group_body`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.Prefs.html#method.group_body) remains a
content-sized list for a caller-owned scroll. The settings root keeps its native list viewport.
Day-Skies' `scripts/weather.yaml` exercises revealing and removing a custom city row.

A desktop page measures its content so the window fits it (`size_to_fit`), and does not
scroll: a tall [`Group::custom`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.Group.html#method.custom) needs a [`window_size`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.Preferences.html#method.window_size) ceiling that holds it, and a dayscript
[`scroll_to`](https://docs.rs/day-core/latest/day_core/fn.scroll_to.html) on such a page is gated off the desktop toolkits.

[`Preferences::presentation(Presentation::Navigation)`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.Preferences.html#method.presentation) pins the mobile shape anywhere (an app
that keeps settings as an in-app route on desktop too); `Presentation::Window` the desktop one.
The default follows `Cap::MultiWindow` and `Cap::AppMenu`.

The word is the platform's: "Settings" on macOS, Windows and the phones, "Preferences" on GNOME
and KDE (`day_settings` / `day_preferences`), read from the running toolkit.

## Opening and routes

| | |
|---|---|
| [`prefs.open()`](https://docs.rs/day-piece-settings/latest/day_piece_settings/fn.open.html) / [`day_piece_settings::open()`](https://docs.rs/day-piece-settings/latest/day_piece_settings/fn.open.html) | The window on desktop; the nav item when mounted, else a cover, on mobile. |
| [`prefs.open_at("weather")`](https://docs.rs/day-piece-settings/latest/day_piece_settings/fn.open_at.html) | Opens on a group (`"weather/host"` names a row, reserved for native rows that can reveal one). |
| [`navigate("settings/weather")`](https://docs.rs/day-piece-settings/latest/day_piece_settings/rows/fn.navigate.html) | The string route (a walkthrough with more than one group names the group: on a phone the root page lists groups, so `settings` alone shows no row control): on mobile through the app's nav item and the stack (`settings` is the conventional item key, `NAV_KEY`), or, in an app whose navigation has no `settings` section, by presenting the cover on that group (the cover is a fallback route, consulted only when no mounted surface accepts `settings`, so an app's own section wins even before its page is first built); on desktop a route controller [`install()`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.Preferences.html#method.install) registers opens the window on the group. Deep links and dayscript `navigate:` use it. |
| [`prefs.page()`](https://docs.rs/day-piece-settings/latest/day_piece_settings/fn.page.html) / [`day_piece_settings::page()`](https://docs.rs/day-piece-settings/latest/day_piece_settings/fn.page.html) | The navigation presentation as a piece: the nav item's destination, or any place the app embeds settings. The free function serves code that holds no `Prefs` (an app struct that must stay `Copy`). Either one also tells Settings the app has placed it in its own navigation, so the phone cover stands aside for any route once it is built. |
| [`prefs.group_page("reading")`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.Prefs.html#method.group_page) / [`day_piece_settings::group_page_of("reading")`](https://docs.rs/day-piece-settings/latest/day_piece_settings/fn.group_page_of.html) | One group's page alone (an in-reader sheet); [`prefs.group_body(..)`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.Prefs.html#method.group_body) is the same without the scroll, for a sheet that stacks several groups in one [`scroll`](https://docs.rs/day-pieces/latest/day_pieces/fn.scroll.html) of its own (on the phones the native page sizes itself to its rows). |
| [`prefs.about_page()`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.Prefs.html#method.about_page) | The About page alone, for an app that shows it as one of its own destinations. On the phones it is the root of a stack of its own, so Licenses and Acknowledgements push beside it. |
| [`navigate("about")`](https://docs.rs/day-piece-settings/latest/day_piece_settings/rows/fn.navigate.html) / [`navigate("settings/about")`](https://docs.rs/day-piece-settings/latest/day_piece_settings/rows/fn.navigate.html) | The About window on desktop; on a phone the About page is a stack destination under the settings section, so the route is `settings/about` (or a tap on `settings_about`). |
| [`day::open_about()`](https://docs.rs/day-app/latest/day/fn.open_about.html), [`day::register_about(action)`](https://docs.rs/day-app/latest/day/fn.register_about.html), [`day::register_about_window(options, build)`](https://docs.rs/day-app/latest/day/fn.register_about_window.html) | The day-core layer underneath. |

Element ids: `settings_root`, `settings_stack`, `settings_about` (the header card),
`prefs_group:<id>` (a group's root-list row and its page), `pref:<key>` (a pref row's control),
`theme_picker`, `language_picker`, [`about_page`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.Prefs.html#method.about_page), `about_name`, `about_version`,
`about_tagline`, `about_link:<n>` (links in declaration order), `about_privacy`, `about_copyright`, and
`settings_done`, the cover's Done bar button (a toolbar item: dayscript reaches it with
`toolbar: { item: settings_done }`, not `tap`).

These are declared with `id!` on every toolkit, including native settings shells. Keyed
IDs use the macro's canonical encoding: for example, group `general` is
`prefs_group:general`. A custom row ID stays an `ElementId` through the native shell and
becomes text only when registered with the element tree.

## Providers

A crate the app depends on contributes a group without the app naming it:

```rust
day_piece_settings::provider! {
    static UPDATES: Provider = Provider {
        id: "updates",
        order: 900,
        available: || !managed_installation(),
        group: updates_group,                 // fn() -> Group
        startup: Some(schedule_checks),       // runs inside install()
    };
}
```

`provider!` registers the static in the link-time `PROVIDERS` slice (linkme) on native targets;
on wasm, where linkme has no implementation, and anywhere explicit order matters,
[`register_provider(&UPDATES)`](https://docs.rs/day-piece-settings/latest/day_piece_settings/fn.register_provider.html) or [`Preferences::new`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.Preferences.html#method.new)`()`[`.provider`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.Preferences.html#method.provider)`(&UPDATES)` names it.
[`.providers(Providers::None)`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.Preferences.html#method.providers) and [`.without_provider("updates")`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.Preferences.html#method.without_provider) opt out. A provider's
strings live in its own private catalog ([localization](localization.md)); shared vocabulary
(`day_settings_updates`, `day_check_for_updates`) is in the core catalog.

A provider's `id` is reserved for its group. Group ids are unique, because the route
`settings/<id>` and the group's entry on the settings root both resolve by id.
[`install()`](https://docs.rs/day-piece-settings/latest/day_piece_settings/struct.Preferences.html#method.install) keeps one group per id: a provider's group ahead of an app's group under the same
id, and otherwise the first one declared. It logs each group it leaves out as an error.

A provider's `group` can be [featured](#featured-groups-and-live-sections) and carry live sections:
[day-piece-appfair](https://github.com/appfair/day-piece-appfair), the App Fair group every App Fair app carries, is one. Its `startup` also
registers [lifecycle](lifecycle.md) handlers, so naming the provider is all an app does to give the
crate both its page and its launch and foreground moments. `startup` runs each time the app's
root is built, which is when Day expects lifecycle handlers to be registered.

The self-updater is the first provider: its Updates group (check automatically, frequency,
download automatically, last checked, Check Now) and its Check for Updates… command, which
[`day::register_check_for_updates`](https://docs.rs/day-app/latest/day/fn.register_check_for_updates.html) places under About in the macOS App menu and in Help
elsewhere (`MenuRole::CheckForUpdates`).

## Automating settings

In a script, `screenshot: { name: s, window: day.preferences }` (or `day.about`) captures the panel
instead of the primary window, and `menu: { key: day_about }` / `menu: { key: day_check_for_updates }`
dispatch the injected role items, which carry no id of their own.

## Settings on tablet widths

The standalone navigation Settings surface uses the `WindowKind::Preferences` modal fallback.
It stays fullscreen on compact windows and requests a sheet on regular-width windows by
default; applications need no special configuration. UIKit supplies its native form sheet,
and toolkits without native sheets (including Android and HarmonyOS) center the shared
640-by-620 maximum card over a modal scrim. Done and native Back close
the same keyed surface; closing and reopening resets the Settings path as before. Embedded
settings pages and desktop Preferences windows keep their existing presentation.

## Platform guidance

- [Apple: settings](https://developer.apple.com/design/human-interface-guidelines/settings)
- [Android: saving key-value data](https://developer.android.com/training/data-storage/shared-preferences)
