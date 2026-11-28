---
title: "Localization"
description: "Catalog generation, private namespaces, locale selection, fallback, formatting, and translation checks."
---

<!--
Copyright © The Daybrite Project
SPDX-License-Identifier: CC-BY-SA-4.0
-->

# Localization

Localization adapts an app's text and presentation to the languages and regional conventions of its
audience. It lets people use familiar words and formats while preserving the meaning of the
interface.

Day embeds Fluent catalogs and generates Rust accessors for their messages. The runtime
resolves each message using a shared locale signal and the catalog attached to the accessor.
The [localization guide](/docs/how-to/localization) covers setup and translation
workflows. This reference defines the generation, lookup, and tooling contracts.

## Reference example messages

The UI examples use generated `res::str` accessors for sample messages. These messages belong
to the example app; Day does not provide them as built-in strings.

[Download the example messages](/examples/reference-messages.ftl) and copy the entries you need
into `resource/locales/en-US/app.ftl` (or your app's default locale). Keep your existing messages,
rename sample keys to suit your screens, and define matching keys and arguments in each locale
you ship. When a guide includes its own Fluent block, use that block's definitions.

Follow the [localization guide](/docs/how-to/localization) to generate the accessors and load the
catalog at startup. In a child Rust module, import `crate::res` to use the generated accessors.
File paths, route keys, protocol strings, and user-authored content do not need translation.

## Catalog generators

| Entry point in `build.rs` | Output in `OUT_DIR` | Include macro | Lookup |
| --- | --- | --- | --- |
| [`day_build::prebuild_project()`](https://docs.rs/day-build/latest/day_build/fn.prebuild_project.html) | `day_resources.rs` | `day::resources!()` | Global app/core catalogs |
| [`day_build::generate_locales()`](https://docs.rs/day-build/latest/day_build/fn.generate_locales.html) | `day_locales.rs` | `day_localization_ui::locales!()` | Private crate/file catalog |

Both generators normally read `resource/locales/` relative to the crate and emit embedded
Fluent sources. The app resource generator can read a merged flavor tree through
`DAY_RESOURCE_ROOT`. Cargo tracks the resource inputs, so changes regenerate the code on the
next build.
The generated files belong in Cargo's output directory and are not edited by hand.

[`prebuild_project()`](https://docs.rs/day-build/latest/day_build/fn.prebuild_project.html) also emits image, vector, asset, and font names. Its localization API
is unchanged: files within a locale concatenate into one source, and `res::str` accessors use
the global [`tr`](https://docs.rs/day-localization-ui/latest/day_localization_ui/fn.tr.html) lookup. The app supplies `res::locales::CATALOG` through
[`WindowOptions::locales`](https://docs.rs/day-spec/latest/day_spec/struct.WindowOptions.html#method.locales). See [resources](resources.md) for the other generated modules.

[`generate_locales()`](https://docs.rs/day-build/latest/day_build/fn.generate_locales.html) requires `day-localization-ui` at runtime. It reads the crate's resource directory
even when an app build sets `DAY_RESOURCE_ROOT`. An app's flavor overlay therefore does not
replace its dependencies' catalogs. Private catalog generation does not currently apply
flavor overlays.

## Private catalogs for reusable crates and source modules

The private generator accepts `resource/locales/<locale>/<file>.ftl`. A filename can correspond
to a Rust source module, but there is no source-file discovery step.

| Source | Accessor | Catalog descriptor | Script key |
| --- | --- | --- | --- |
| `app.ftl`, message `game_title` | `res::str::game_title()` | `res::locales::SCOPE` | `blockblast::game_title` |
| `board.ftl`, message `moves` | `res::board::str::moves(count)` | `res::board::locales::SCOPE` | `blockblast::board::moves` |

These examples assume the Cargo package is named `blockblast`. Script namespaces use the
package name with hyphens replaced by underscores, even if a dependent crate uses a Cargo
alias for that package.

Each named file imports the same locale's `app.ftl` messages and terms. The generated module
also exposes accessors for imported messages. A missing `app.ftl` is allowed. Duplicate
entries within a file, or collisions between a named file and its imports, fail generation.
Sibling files can reuse message names and use different argument lists.

File stems must be Rust identifiers. `app` selects the crate-wide catalog. `str`, `locales`,
`self`, `Self`, `super`, and `crate` are reserved. Nested directories beneath a locale are
rejected. Fluent syntax errors in private catalogs fail the build.

Each generated `locales` module contains:

| Item | Meaning |
| --- | --- |
| `DEFAULT` | `en` when present; otherwise the first locale in sorted order |
| `CATALOG` | Embedded `(tag, source)` pairs for this namespace |
| `ALL` | `(tag, display name)` pairs; names come from a literal `language_name` message, falling back to the tag |
| `SCOPE` | A static `day_localization_ui::Catalog` containing the namespace, default, and sources |
| `register()` | Makes this catalog available to qualified script lookups without changing the app locale |

The global resource generator emits `DEFAULT`, `CATALOG`, and `ALL`, plus [`install()`](https://docs.rs/day-localization-ui/latest/day_localization_ui/fn.install.html) instead
of `SCOPE` and `register()`. Normal app startup uses [`WindowOptions::locales`](https://docs.rs/day-spec/latest/day_spec/struct.WindowOptions.html#method.locales); the explicit
install function remains available for code that manages installation itself.

### Combining resource and private catalog generation

Both include macros declare `pub mod res`. A crate using both generators must place the
outputs in separate modules. For example:

```rust
// build.rs
fn main() {
    day_build::prebuild_project().expect("day-build: prebuild");
    day_build::generate_locales().expect("localization codegen");
}
```

```rust
// src/lib.rs
day::resources!();

pub mod messages {
    include!(concat!(env!("OUT_DIR"), "/day_locales.rs"));
}
```

This exposes global resources under `res` and private translations under `messages`.
The resource generator still scans the same Fluent files as one global catalog. Files with
colliding names or different parameter lists that are valid in separate private namespaces
cannot also pass that global scan. Apps with reusable components can keep the global root
catalog and use private generation in the component crates.

## Generated message functions

Generated functions return `LocalizedText`. A message with one `$variable` takes it as the
function's one parameter. A message with two or more takes one named-field struct, generated
beside the function and named after it in PascalCase, so two same-typed arguments can never be
swapped silently and a translation that adds a variable cannot change the meaning of an
existing call:

```rust
res::str::greeting(name)                                           // greeting = Hello, { $name }
res::str::items_moved(res::str::ItemsMoved { count, folder })      // items_moved = { $count } moved to { $folder }
```

Variable names must agree across translations. Arguments accept strings, numbers, or supported
signals through `IntoFArg`. A variable used numerically in any translation requires
`IntoNumberFArg`, which accepts `i64`, `f64`, `Signal<i64>`, and `Signal<f64>`.

The generated module also carries `res::window_options()`: the `WindowOptions` every window of
the app starts from, with the locale catalog installed, the title taken from the `app_title`
message (or the manifest's title when the catalog has none) and the version from Cargo.toml.
An app chains the rest onto it ([`res::window_options().size(960.0, 640.0)`](https://docs.rs/day-spec/latest/day_spec/struct.WindowOptions.html#method.size)) and hands the result
to `day_start!`/[`day::launch`](https://docs.rs/day-app/latest/day/fn.launch.html) and [`open_window`](https://docs.rs/day-core/latest/day_core/windows/fn.open_window.html) ([docs/windows](windows.md)).

Plural selectors and `NUMBER()` arguments are numeric. String selectors, such as a selection
on `$gender`, remain string-capable. The generator unions message keys across locales;
translation completeness is a separate lint check. Generated documentation prefers the
English message when available.

A Fluent attribute such as `menu_group.key` generates `menu_group_key()`. Generation fails if
another key produces the same Rust name. A locale may omit an attribute and inherit the
catalog default's value; coverage lint requires message keys, not every attribute.

`LocalizedText` implements the text conversion used by pieces. A text binding tracks both
the locale signal and signal arguments. Calling [`.format()`](https://docs.rs/day-localization-ui/latest/day_localization_ui/struct.LocalizedText.html#method.format) resolves a `String` immediately;
it remains reactive only when the call runs inside a reactive computation.

## Runtime implementation

[`day-build`](https://github.com/daybrite/day/tree/main/crates/day-build) parses Fluent sources
and generates the accessors. [`day-localization`](https://github.com/daybrite/day/tree/main/crates/day-localization)
manages Fluent bundles, locale selection, formatting, and the core catalog.
[`day-localization-ui`](https://github.com/daybrite/day/tree/main/crates/day-localization-ui) adds `LocalizedText`
and the [`tr_in`](https://docs.rs/day-localization-ui/latest/day_localization_ui/fn.tr_in.html) constructor used by private accessors.

A private accessor calls [`tr_in(&SCOPE, key)`](https://docs.rs/day-localization-ui/latest/day_localization_ui/fn.tr_in.html). Registration parses its catalog on first use
and caches the bundles in thread-local runtime state. The static descriptor's address
identifies the catalog; its diagnostic name does not determine typed lookup. Two versions of
a crate can therefore keep separate translations even when their script namespace is the same.
Reinstalling the global app catalog preserves private caches and the shared locale signal.

The registration path uses ordinary Rust calls on native targets and WebAssembly. It does not
require platform initializers or an app-maintained dependency registration list. Catalog
sources are embedded in the binary; registration does not read translation files from disk.

## Lookup and fallback

For a requested locale, bundle selection tries the exact tag, the tag without a `-u-…`
extension, and then its language subtag. Once it selects a bundle, a missing message or
attribute follows the relevant default-catalog fallback below.

| Lookup | Resolution order |
| --- | --- |
| Private accessor | Selected private bundle → that private catalog's default bundle |
| Global [`tr(key)`](https://docs.rs/day-localization-ui/latest/day_localization_ui/fn.tr.html) | Selected app bundle → app default → selected core bundle → English core |

Private lookup never searches the app, core, or another private catalog for a matching key.
An unresolved global key renders as `⟨key⟩`; a private key renders as
`⟨package::key⟩` or `⟨package::file::key⟩`. Fallback permits partial translations to render,
but a project that requires complete translations must also enforce coverage checks.

Message lookup recognizes these Chinese aliases when the earlier candidates are absent:

| Requested tag | Catalog tag |
| --- | --- |
| `zh-Hans`, `zh-Hans-CN`, `zh-SG` | `zh-CN` |
| `zh-Hant`, `zh-Hant-TW` | `zh-TW` |

Launch negotiation checks the app's registered tags separately. An app shipping `zh-CN` may
need a compatible root-catalog alias, such as `zh`, to accept the platform's script-based
preference before message lookup runs. The alias reads the same file, so one translation file
and one store listing per language stay enough.

## Which language an app opens in

[`day::launch`](https://docs.rs/day-app/latest/day/fn.launch.html) collects toolkit locale hints, installs [`WindowOptions::locales`](https://docs.rs/day-spec/latest/day_spec/struct.WindowOptions.html#method.locales), computes
the localized title `res::window_options()` carries, and then builds the UI. The app catalog declares supported launch languages;
private catalogs do not add languages to that declaration.

If `DAY_LOCALE` is set, it supplies the launch candidate. Otherwise Day considers the ordered
host preferences, including an explicit web `?locale=` value before browser preferences.
It selects the first candidate the app catalog can serve, or the configured default if none
matches. Launch matching accepts exact tags, tags without Unicode extensions, language
subtags, and pseudolocales. Core catalogs determine availability only when the app registers
no catalog entries.

[`set_locale`](https://docs.rs/day-localization-ui/latest/day_localization_ui/fn.set_locale.html) from `day::prelude` changes the shared signal at runtime. It does not persist a
preference. An app that saves a selection must restore it through its startup flow. Locale
strings passed to [`set_locale`](https://docs.rs/day-localization-ui/latest/day_localization_ui/fn.set_locale.html) normalize underscores to hyphens.

## Core strings the framework provides

The core catalog supplies standard dialog buttons, menu roles, window commands, and settings
labels. It ships `en`, `fr`, `es`, `de`, `ja`, `zh`, and `ar`. Examples include `day_ok`,
`day_cancel`, `day_copy`, and `day_about_app`; the last accepts the app name as `$app`.
Framework code resolves these through the global lookup, so an installed app catalog can
override them. Private catalog messages do not override core strings.

Code names a core string the way it names an app string, through a generated accessor:
[`res::str::day_about_website()`](https://docs.rs/day-localization-ui/latest/day_localization_ui/res/str/fn.day_about_website.html) in an app or a piece with a private catalog, whose `res::str`
re-exports the core accessors beside the crate's messages, and [`day::res::str::day_cancel()`](https://docs.rs/day-app/latest/day/res/str/fn.day_cancel.html) (or
`day_localization_ui::res::str`) anywhere else. Framework crates below day-localization-ui pass the generated key
constant to the one-shot lookup, [`day_localization::t(day_localization::key::day_cancel)`](https://docs.rs/day-localization/latest/day_localization/fn.t.html). day-localization's build
script generates all three from `catalog/en.ftl`, so every core key is a Rust identifier, and a
message an app defines under a core key's name replaces that accessor as it replaces the text.

Name a localized string by its accessor, never by its key in a string literal: `res::str::x()`
fails to compile when `x` is renamed or removed, where [`tr("x")`](https://docs.rs/day-localization-ui/latest/day_localization_ui/fn.tr.html) shows `⟨x⟩` at run time.
`day lint` reports each [`tr("…")`](https://docs.rs/day-localization-ui/latest/day_localization_ui/fn.tr.html) in an app's sources as `string-key`.

Native dialogs and permission UI may also contain text supplied by the operating system.
Those strings follow the system's language rules and may not follow an in-app locale switch.

## Formatted values: NUMBER() and DATETIME()

Every Day Fluent bundle registers ICU4X-backed `NUMBER()` and `DATETIME()` functions. Plain
numeric interpolations also use locale-aware decimal formatting.

```ftl
amount = { NUMBER($value, minimumFractionDigits: 2) }
percentage = { NUMBER($value, style: "percent") }
saved = Saved { DATETIME($when, dateStyle: "long", timeStyle: "short") }
```

| Function | Supported behavior |
| --- | --- |
| `NUMBER` | Grouping, minimum integer digits, minimum/maximum fraction digits, minimum/maximum significant digits, and decimal or percent style |
| `DATETIME` | ISO date, time, or date/time strings; numeric Unix seconds as UTC; `dateStyle` and `timeStyle` values `full`, `long`, `medium`, `short`, or `none` |

Decimal formatting defaults to at most three fraction digits unless options request more.
Percent formatting multiplies by 100 and adds a localized percent sign. Currency style is
not implemented; it renders as decimal and produces a lint finding.

Date/time formatting uses the Gregorian calendar. Civil strings carry no time zone. Numeric
timestamps use seconds, not milliseconds. Defaults depend on the input: medium date style
and short time style where those parts exist. An unparseable input remains visible as text.

`day lint` checks function names and options in each catalog. Findings distinguish unknown
functions, invalid option names or values, and options that Day does not support.

## Numbers outside a message

[`day::format_decimal(value, fraction_digits)`](https://docs.rs/day-app/latest/day/fn.format_decimal.html) formats a number using the selected locale.
[`day::format_decimal_in(locale, value, fraction_digits)`](https://docs.rs/day-app/latest/day/fn.format_decimal_in.html) takes an explicit locale. The first
tracks the locale signal, so it can update a readout inside a reactive closure:

```rust
label(move || day::format_decimal(total.get(), 2))
```

Grouping, decimal separators, and digits come from locale data. Non-finite values or missing
data fall back to Rust formatting.

[`day::format_percent(fraction, fraction_digits)`](https://docs.rs/day-app/latest/day/fn.format_percent.html) renders a fraction as a percentage: `0.5` is
`50%` in English, `50 %` in French (a narrow no-break space) and `%50` in Turkish. The number
comes from the same formatter; where the sign goes and what separates it follows the locale's CLDR
percent pattern. `NUMBER($n, style: "percent")` in a message places it the same way.
[`format_percent_in`](https://docs.rs/day-localization-ui/latest/day_localization_ui/fn.format_percent_in.html) takes an explicit locale.

## Dates outside a message

[`day::format_date(epoch_seconds, fields)`](https://docs.rs/day-app/latest/day/fn.format_date.html) writes an instant (seconds since the Unix epoch, read
as UTC civil time like `DATETIME()`'s numeric input) in the selected locale. `fields` is a
`day::DateFields` naming which parts to show; the locale decides their words, order and hour
cycle:

| `DateFields`       | en            | fr            | de           |
|--------------------|---------------|---------------|--------------|
| `Year`             | `2026`        | `2026`        | `2026`       |
| `YearMonth`        | `Mar 2026`    | `mars 2026`   | `03/2026`    |
| `Month`            | `Mar`         | `mars`        | `Mär`        |
| `MonthDay`         | `Mar 5`       | `5 mars`      | `05.03.`     |
| `YearMonthDay`     | `Mar 5, 2026` | `5 mars 2026` | `05.03.2026` |
| `HourMinute`       | `3:30 PM`     | `15:30`       | `15:30`      |
| `HourMinuteSecond` | `3:30:15 PM`  | `15:30:15`    | `15:30:15`   |

Dates use the locale's medium form: an abbreviated month name where the locale writes one, and
its own numeric form where it does not. Like [`format_decimal`](https://docs.rs/day-localization-ui/latest/day_localization_ui/fn.format_decimal.html), [`format_date`](https://docs.rs/day-localization-ui/latest/day_localization_ui/fn.format_date.html) tracks the locale
signal and [`format_date_in(locale, ..)`](https://docs.rs/day-localization-ui/latest/day_localization_ui/fn.format_date_in.html) takes an explicit one. A chart's time axis is the typical
caller: day-piece-charts labels its ticks this way at the precision the axis spans.

## Sorting: locale-aware collation

[`day::compare`](https://docs.rs/day-app/latest/day/fn.compare.html), [`day::compare_in`](https://docs.rs/day-app/latest/day/fn.compare_in.html), and [`day::sort_localized`](https://docs.rs/day-app/latest/day/fn.sort_localized.html) use ICU4X collation. The first and
last track the selected locale. [`compare_in`](https://docs.rs/day-localization-ui/latest/day_localization_ui/fn.compare_in.html) accepts locale extensions, such as
`zh-u-co-stroke`, for an alternate collation. Sort translated display strings; keep stable
IDs unchanged when the display order changes.

## Searching: localized match

[`day::matches_search(text, query)`](https://docs.rs/day-app/latest/day/fn.matches_search.html) performs a case-insensitive prefix match at word starts.
[`matches_search_in`](https://docs.rs/day-localization-ui/latest/day_localization_ui/fn.matches_search_in.html) takes an explicit locale. An empty query matches everything, and the
start of the text is always a candidate. Multi-word prefixes are supported.

ICU4X segmentation supplies word boundaries for scripts that do not separate words with
spaces. Unicode case folding handles cases such as `Straße` and `STRASSE`; Turkish and
Azerbaijani use Turkic folding. Matching does not remove accents: `é` and `e` remain distinct.

For a list filtered on every keystroke, build a
[`SearchIndex`](https://docs.rs/day-localization/latest/day_localization/struct.SearchIndex.html)
from the active locale and pairs of items and formatted labels. Keep it in a memo that reads
the locale and label sources. Read the query outside that memo.
[`matching`](https://docs.rs/day-localization/latest/day_localization/struct.SearchIndex.html#method.matching)
folds the query once and returns matching items in their original order.
For completions that must start at the beginning of a label, use
[`matching_label_prefix`](https://docs.rs/day-localization/latest/day_localization/struct.SearchIndex.html#method.matching_label_prefix).

## Locale data

The runtime accepts ICU4X 2.1 and newer compatible 2.x releases.

ICU4X components use compiled locale data independently of the app's Fluent locale list.
Changing that list changes the app's translations, not the embedded ICU data selection.
Unused components can be removed by the linker. Builds that supply custom baked data can
use `ICU4X_DATA_DIR`; the Day CLI does not run ICU data generation as part of app builds.

## Keyboard shortcuts

Fluent attributes can provide localized shortcut characters:

```ftl
menu_group = Group
    .key = g
```

This generates `res::str::menu_group()` and `res::str::menu_group_key()`. A missing translated
attribute falls back to the default locale. Modifiers remain command behavior in Rust, and
standard menu roles retain platform shortcuts. See [menus](menus.md).

## Permission reasons and store metadata

Platform metadata tools read the app root's catalogs. Keep permission reasons there using
`permission_<name>` keys, including raw platform keys where required. These messages are
consumed during platform generation and are exempt from the app's unused-key lint.
See [permissions](permissions.md) for the key mapping and generated platform files.

Store copy lives in `store/storefront.toml`, as `[storefront.metadata]` with a table per locale, separate
from UI messages. `day store stage` maps project locale tags to each store's spelling and
generates fastlane metadata. Website locale
configuration lives in `website/site.toml`; the app site uses store text and localized
screenshot metadata. See [store listings](store.md) and [DayScript](/docs/how-to/dayscript).

## Adding and removing locales

`day localize list` surveys the app root's Fluent directories, the store listing's locale tables, Xcode
persistent `project.xcproj` localizations, and website locale list.
Disposable Xcode projects derive their locales from the Fluent directories when prepared;
localization commands do not edit build output.
The JSON5 format requires Xcode 27 or newer. The development language is included in
the survey even when omitted from `supported`; locale edits preserve project comments. `day localize add <tags>` copies the default Fluent
files and updates the other surfaces when present. It translates recognized scaffold
messages where a starter translation exists; the remaining messages need translation.
Store text is copied verbatim. Existing translations are preserved.

`day localize remove <tags>` removes the corresponding root surfaces. It refuses to remove
the default locale. By default these commands edit the app surfaces. They do not edit the CI
locale matrix. Those changes belong in the app's translation workflow.

Project tags use a lowercase language, optional titlecase script, and optional uppercase or
numeric region, such as `fr`, `zh-Hans`, or `es-419`. Store support is checked separately.
Metadata mappings such as `zh-CN` to Apple's `zh-Hans` do not rename the source directory.

## Lint coverage and stale translations

`day lint --strict` fails when findings remain; `day localize list` is informational.
The compiler and generator check typed call sites and parameter consistency. The linter
adds coverage and metadata checks:

| Finding | Scope |
| --- | --- |
| `unknown-key`, `unused-key` | Heuristic source-reference checks for the global app catalog |
| `string-key` | A [`tr("…")`](https://docs.rs/day-localization-ui/latest/day_localization_ui/fn.tr.html) naming a string by its key instead of its `res::str` accessor |
| `missing-translation` | Default-locale message keys absent from another existing locale |
| `invalid-catalog` | Private catalog generation errors, including invalid syntax and collisions |
| `unknown-function`, `bad-format-option`, `unsupported-format-option` | Fluent formatting calls |

Private catalog lint recognizes workspace source roots whose `build.rs` calls
[`generate_locales()`](https://docs.rs/day-build/latest/day_build/fn.generate_locales.html). It checks files separately and does not report unused public accessors.
It does not audit arbitrary downloaded dependencies or require every crate to ship the app's
full locale set. Project checks can enforce exact locale, filename, key, and argument parity.

Coverage checks detect missing messages, not outdated wording. Day does not store a source
revision or review state for each translation. An unchanged key with changed English text
can pass every structural check. Copied text can pass too. Review reference-catalog diffs,
resolve translation TODOs, and check the rendered screens. Remove obsolete keys from all
locales; extra translated keys are not a reliable signal of a current catalog.

### Maintain translations across a workspace

Run these commands from the Day app that declares the supported languages:

```sh
day localize list --workspace
day localize add fr --workspace
day localize check --workspace
day localize remove fr --workspace
```

Cargo identifies the workspace members, including glob matches and implicit path members.
Day includes other members with a `resource/locales/` directory, including siblings of the app crate.
Each member supplies its own default Fluent files. Adding a language copies missing files,
including named catalogs such as `board.ftl`, and preserves files a translator has already
edited. Review the copies before shipping. Removal also updates the app's store, website
and platform locale declarations where present. A member's default language is protected.

Use `check --workspace` in CI when every member should ship the app's languages. It reports
locale drift across the app surfaces and checks each member's languages, filenames,
message and attribute IDs, and private catalog generation. Run `day lint` for app string
usage and formatting diagnostics. Packages outside the Cargo workspace keep their own release schedules.

## Right-to-left locales

Day chooses layout direction at launch. Its layout engine mirrors horizontal placement,
while toolkits configure widget text and internal behavior for the selected direction.
Leading and trailing layout values follow that direction. Canvas drawings and other leaf
content are not automatically mirrored.

Runtime locale changes update strings, a navigation surface's bars included (a [`nav_stack`](https://docs.rs/day-pieces/latest/day_pieces/fn.nav_stack.html)'s
root title and a [`nav`](https://docs.rs/day-pieces/latest/day_pieces/fn.nav.html) item's title re-resolve, so a native bar retitles with its rows), but do
not recompute the launch-time layout direction. A direction change requires relaunching. Real right-to-left locales, such as Arabic, are used
for layout verification; Day does not provide an `ar-XB` pseudolocale.

### Direction of a subtree

[`.layout_direction(direction)`](https://docs.rs/day-pieces/latest/day_pieces/trait.Decorate.html#method.layout_direction) gives one piece and everything inside it a reading direction
of its own, whatever the app's is:

```rust
// A phone number and a media transport read left to right in every locale.
label(phone).layout_direction(LayoutDirection::Ltr)
row((rewind(), play(), forward())).layout_direction(LayoutDirection::Ltr)

// A preview of right-to-left content inside a left-to-right app.
message_bubble(text).layout_direction(LayoutDirection::Rtl)

// Follow the content's language, per row.
row_content(slot).layout_direction(move || slot.field(|m| m.direction))
```

Inside the subtree, leading means that direction's start edge: rows run the other way, leading
and trailing insets swap sides, and alignments flip. The piece keeps its place in its parent,
which follows the parent's direction. A nested [`.layout_direction`](https://docs.rs/day-pieces/latest/day_pieces/trait.Decorate.html#method.layout_direction) overrides an outer one, and
a signal or closure re-lays the subtree out when it changes.

Day's layout engine does the mirroring, the same x-flip it applies for a right-to-left locale,
decided per node. Each native widget in the subtree is also told its direction through
[`Toolkit::set_layout_direction`](https://docs.rs/day-spec/latest/day_spec/trait.Toolkit.html#method.set_layout_direction), so a label takes that base writing direction and
`TextAlign::Leading` means that start edge, and a control draws its insides to match (the side
a slider fills from, which way a disclosure arrow points). Widgets added to the subtree later
are told on their first layout, and rows of a `list` or `tree` inside it follow the list.

A canvas draws in its own coordinates and is not mirrored. [`day::is_rtl()`](https://docs.rs/day-core/latest/day_core/fn.is_rtl.html) answers for the
app, so a drawing that should follow a subtree takes the direction as an argument.

| Toolkit | What `set_layout_direction` sets |
|---|---|

Rows are added per toolkit as each implements the duty. Until a toolkit has a row, placement in
the subtree is mirrored and its widgets keep the app's direction internally: a label's
natural alignment and base writing direction follow the app's locale.

## Pseudolocale

The `-XA` suffix accents and expands messages from the locale beneath it. `en-XA` exercises
the English catalog, and `fr-XA` exercises French. The transformation applies to formatted
output, including interpolated values, in global and private catalogs. It is a layout test,
not a translation-completeness check.

## DayScript catalog keys

A private assertion uses `package::key` or `package::file::key`. The catalog must already be
registered by an accessor call or by the generated `register()` function. Bare keys continue
to resolve globally. Two registered descriptors with the same script namespace make the
qualified lookup ambiguous; it returns an unresolved marker. Typed accessor calls remain
isolated by descriptor identity.

Use the same element IDs across locales and pass message arguments through the assertion's
`args` field. `day launch --locales 'en fr ar' --script dayscript/walkthrough.yaml` runs the
script per locale. A reusable `dayapp.yml` job takes the locale list in its `locales` input, or
`all`, which is every locale the app ships — `day localize add` then reaches CI too, since both
lists are read from `resource/locales/`.

## Editable numbers

[`NumberFormat`](https://docs.rs/day-localization/latest/day_localization/struct.NumberFormat.html)
pairs locale-aware display with input parsing. It is available from `day::prelude::*` and is
shared by [steppers](/docs/reference/stepper#formatted-values) and
[numeric text fields](/docs/reference/textfield#numeric-input).

- [`NumberFormat::decimal()`](https://docs.rs/day-localization/latest/day_localization/struct.NumberFormat.html#method.decimal) displays two fraction digits.
- [`NumberFormat::percent()`](https://docs.rs/day-localization/latest/day_localization/struct.NumberFormat.html#method.percent) displays a fraction as a percentage with no fraction digits.
- [`.fraction_digits(n)`](https://docs.rs/day-localization/latest/day_localization/struct.NumberFormat.html#method.fraction_digits) sets display precision, capped at 20. Parsing keeps entered precision.
- [`.format(value)`](https://docs.rs/day-localization/latest/day_localization/struct.NumberFormat.html#method.format) and [`.parse(text)`](https://docs.rs/day-localization/latest/day_localization/struct.NumberFormat.html#method.parse) use the current locale; the formatter tracks locale changes.
- [`.format_in(locale, value)`](https://docs.rs/day-localization/latest/day_localization/struct.NumberFormat.html#method.format_in) and [`.parse_in(locale, text)`](https://docs.rs/day-localization/latest/day_localization/struct.NumberFormat.html#method.parse_in) use an explicit locale.

Parsing accepts the locale's digits and ASCII digits, its decimal separator, optional grouping,
and a leading sign. Grouping must match the locale: `1.234,5` is valid German input, but `1.5`
is rejected rather than interpreted as either `1.5` or `15`. Whitespace grouping accepts ordinary
spaces as well as the locale's nonbreaking space. Percent input accepts an optional ASCII or
Arabic percent sign at either end; `40` still means `0.4` with a percentage format.

Empty input, unfinished numbers, scientific notation, currency, units, and non-finite values
return `None`. Fluent remains the place for application-owned messages and units; `NumberFormat`
handles numeric notation without requiring a message for each editable value.
