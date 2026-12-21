---
title: "Forms"
description: "form, section, and labeled: the grouped-settings look on every platform, from Mac form sheets to Android preference lists."
---

<!--
Copyright © The Daybrite Project
SPDX-License-Identifier: CC-BY-SA-4.0
-->

# Forms

A form brings related inputs together so people can provide information or change settings. Clear
labels and grouping make it easier to see what each field asks for and how the answers relate.

[`form`](https://docs.rs/day-pieces/latest/day_pieces/fn.form.html),
[`section`](https://docs.rs/day-pieces/latest/day_pieces/fn.section.html), and
[`labeled`](https://docs.rs/day-pieces/latest/day_pieces/fn.labeled.html) provide a shared layout
for preferences, account details, and other forms, while the controls keep their native behavior.

The UI snippets use generated `res::str` accessors from an app's Fluent catalog; see the
[example messages](/docs/reference/localization#reference-example-messages) and [catalog setup](/docs/how-to/localization).

## Add to your app

This control is included in [`day-pieces`](https://github.com/daybrite/day/tree/main/crates/day-pieces)
and re-exported through `day::prelude::*`. No additional crate or control feature is required.

## Authoring

```rust
form((
    section((
        labeled(res::str::volume(), slider(volume).range(0.0..=100.0)),
        labeled(res::str::enabled(), toggle(enabled)),
    ))
    .title(res::str::sound()),
    section((
        labeled(res::str::name(), text_field(name)),
        label(res::str::hint()).font(Font::Footnote), // sections take arbitrary pieces, not just rows
    )),
))
```

- [`form(sections)`](https://docs.rs/day-pieces/latest/day_pieces/fn.form.html) — a vertical run of sections that provides the shared label column to every
  [`labeled`](https://docs.rs/day-pieces/latest/day_pieces/fn.labeled.html) row underneath it, via the scoped environment ([docs/environment](environment.md)).
- [`section`](https://docs.rs/day-pieces/latest/day_pieces/fn.section.html)`(children)`[`.title`](https://docs.rs/day-pieces/latest/day_pieces/trait.FormSectionBuilder.html#tymethod.title)`(t)` — one grouped card: an optional header above a
  rounded card with platform-specific spacing. Children are arbitrary pieces;
  [`labeled`](https://docs.rs/day-pieces/latest/day_pieces/fn.labeled.html) rows are just the ones that participate in alignment. A [`section`](https://docs.rs/day-pieces/latest/day_pieces/fn.section.html) also works
  standalone, outside any [`form`](https://docs.rs/day-pieces/latest/day_pieces/fn.form.html).
- [`labeled(text, control)`](https://docs.rs/day-pieces/latest/day_pieces/fn.labeled.html) — one form row: the label sits right-aligned in the form-wide column,
  on the same text baseline as the control ([docs/baseline](baseline.md); centered instead when either side
  has no baseline, e.g. a toggle, or on a toolkit that reports none); the control starts at the
  column edge + 12. A control marked [`.grow(Dimension::Both)`](https://docs.rs/day-pieces/latest/day_pieces/trait.Decorate.html#method.grow)
  (text fields, sliders, or a [`row(( … ))`](https://docs.rs/day-pieces/latest/day_pieces/fn.row.html) wrapper) stretches to the row's remaining width;
  others hug their natural size. Outside a [`form`](https://docs.rs/day-pieces/latest/day_pieces/fn.form.html), the column is just that row's own label width.
  A control whose natural width does not fit beside the column — a two-button stepper in a
  280-point inspector — goes UNDER the label instead, leading-aligned with the control across
  the whole row (the settings-list idiom), rather than clipping at the row's edge. A
  stretching control shrinks rather than overflows, so give one that needs room a
  [`.min_width(pt)`](https://docs.rs/day-pieces/latest/day_pieces/trait.Decorate.html#method.min_width): a slider beside a color well then stacks instead of vanishing.
  The label also becomes the control's accessible name (a live text follows its source), unless
  the control names itself with [`.a11y`](https://docs.rs/day-pieces/latest/day_pieces/trait.Decorate.html#method.a11y)`(|a| a`[`.label`](https://docs.rs/day-pieces/latest/day_pieces/struct.A11yBuilder.html#method.label)`(..))`, so a form needs no repeated label.

## Rows by platform

A [`labeled`](https://docs.rs/day-pieces/latest/day_pieces/fn.labeled.html) row takes the shape
of a settings row on the platform it runs on. Two capabilities decide it:

| Capability | Toolkits | What the row does |
| --- | --- | --- |
| `Cap::FormTrailing` | [UIKit](https://daybrite.dev/docs/reference/platforms/ios-uikit "toolkit:ios-uikit"), [Android](https://daybrite.dev/docs/reference/platforms/android-material "toolkit:android-material") | The label leads and a control that hugs its content (a switch, a stepper, a menu, a button) ends the row. A control that stretches (a text field, a slider) fills what the label leaves. Each row is at least a touch target tall: 44 points on iOS, 48dp on Android. |
| `Cap::FieldLabel` | [Android](https://daybrite.dev/docs/reference/platforms/android-material "toolkit:android-material") | A field draws the row's label as part of itself, as Material's floating label, and takes the whole row. A stretching control that keeps its label beside it (a slider) goes under the label across the row. |

Everywhere else the row keeps the aligned label column of a desktop form, described above.

Use [`.inset()`](https://docs.rs/day-pieces/latest/day_pieces/struct.Form.html#method.inset)
on a form directly inside a scroll view to apply the platform’s page margins once.
On iOS 18 and earlier, grouped titles use uppercase footnotes. On iOS 26 and
later, they use the headline style and preserve the localized text’s case.
Both follow Dynamic Type. Footers keep the footnote style.

[`symbol_label`](https://docs.rs/day-pieces/latest/day_pieces/fn.symbol_label.html)
aligns the text of rows with different [symbols](/docs/reference/vectors#app-defined-symbols).
The separator starts at the content edge on UIKit.

```rust
scroll(form((
    section((
        symbol_label(res::vectors::clock.symbol(), labeled(res::str::length(), label(duration))),
        symbol_label(res::vectors::person.symbol(), label(name)),
    )).title(res::str::meeting_info()),
)).inset())
```

On iOS a [`section`](https://docs.rs/day-pieces/latest/day_pieces/fn.section.html) is a grouped
list. A control or layout occupies one row. A keyed [`each`](https://docs.rs/day-pieces/latest/day_pieces/fn.each.html)
contributes one row per visible item. UIKit measures the same minimum height as
[lists](/docs/reference/list). Classic grouped rows allow six points above and
below taller content. From iOS 26 the stock cell supplies those margins too. A labeled
[toggle](/docs/reference/toggle) shares those vertical margins with its text.
Before iOS 26 a short switch row fits the standard touch target. On newer
systems the native cell sets the minimum. A longer label wraps and grows
the row as the text size increases. The card
uses a 16-point side inset. The section title and footer align with the row
content and use the secondary text color. A taller control grows the row, and an empty
conditional child takes no space. When Dynamic Type changes, Day remeasures
the rows without rebuilding the editors. A hairline separates neighboring rows
at the content's leading edge, following insertions, moves and removals. A text field in the
card loses its rounded box and reads as the row's own text, and a menu picker shows its value in
the secondary label color. Material sets no row dividers, so an Android section stays a card of
padded rows.

The label reaches a field through [`RowLabel`](https://docs.rs/day-pieces/latest/day_pieces/struct.RowLabel.html).
While a `labeled` row builds its control on a `Cap::FieldLabel` toolkit, the control calls
[`RowLabel::offered()`](https://docs.rs/day-pieces/latest/day_pieces/struct.RowLabel.html#method.offered). A control that shows the label itself (a
[`text_field`](https://docs.rs/day-pieces/latest/day_pieces/fn.text_field.html), a menu
[`picker`](https://docs.rs/day-pieces/latest/day_pieces/fn.picker.html)) calls [`claim()`](https://docs.rs/day-pieces/latest/day_pieces/struct.RowLabel.html#method.claim), and
the row then draws no label beside it. A composite whose field is one part of several wraps that
part in [`RowLabel::withheld`](https://docs.rs/day-pieces/latest/day_pieces/struct.RowLabel.html#method.withheld), so the label stays beside the whole control: a composed stepper's
number sits between its two buttons and does not take the label for itself. A custom piece can
claim the label the same way.

```rust
// On Android the field shows "Name" as its floating label; on iOS the label leads the row and
// the field fills the rest of it.
labeled(res::str::name(), text_field(name))
```

## Disclose optional settings

A [`disclosure_group`](https://docs.rs/day-pieces/latest/day_pieces/fn.disclosure_group.html)
can hold fields, text, or another group. Its title stays visible when the body is collapsed.

```rust
let folder = Signal::new(String::new());
disclosure_group(res::str::advanced_settings(), move || {
    labeled(res::str::folder(), text_field(folder))
})
```

The group starts collapsed. Use [`.expanded(binding)`](https://docs.rs/day-pieces/latest/day_pieces/struct.DisclosureGroup.html#method.expanded) to set its initial state and
observe or change it from elsewhere on the page. Day rebuilds the body each time
the group opens. Use [`.grouped()`](https://docs.rs/day-pieces/latest/day_pieces/struct.DisclosureGroup.html#method.grouped)
for sibling disclosure sections. On macOS each section gets a leading disclosure triangle.
Keep the field's signal outside the closure so edits survive closing it. See [Disclosure groups](/docs/reference/disclosure) for platform behavior and nested groups.

## Disabling a group

[`.enabled(reactive)`](https://docs.rs/day-pieces/latest/day_pieces/trait.Decorate.html#method.enabled)
on any piece enables or disables everything in it. It takes a constant, a signal or a closure:

```rust
form((
    section((labeled(res::str::name(), text_field(name)), labeled(res::str::email(), text_field(email)))),
    button(res::str::send()).action(send),
))
.enabled(move || !sending.get())
```

While the group is disabled:

- every control in it is disabled the platform's way: dimmed, out of the focus order, and
  reported disabled to assistive technology;
- no tap, double tap, long press, press, drag, pan, pinch, rotate, hover or key reaches a
  handler in it, a link in a label or a Markdown view does not open, and a press under way
  ends;
- an [`InteractionState`](gestures.md#state-styling) in it reads `false` for all three states.

A control is enabled when it and every group around it are, so a control's own
[`.enabled(..)`](https://docs.rs/day-pieces/latest/day_pieces/trait.Decorate.html#method.enabled) still applies inside an enabled group, and its wish is kept while the group is disabled.
Composed pieces do not dim on their own: read the same signal in an [`.opacity(..)`](https://docs.rs/day-pieces/latest/day_pieces/trait.Decorate.html#method.opacity) to show the
state on a custom row or card.

Day disables buttons, toggles, sliders, pickers and text fields in a group on every toolkit.
The other native controls, the focus order and the accessibility state of the group are the
toolkit's part.

### Toolkit support

Every toolkit disables the whole group. GTK and Qt use their own cascading enabled state,
ArkUI sets `NODE_ENABLED` on the group, the web makes the group `inert`, WinUI disables each
control and stops hit testing at the group, and AppKit, UIKit and Android walk the group and
disable each control in it, remembering each one's own state for when the group is enabled
again.

## The section-card surface

On iOS the section follows the shape of an inset-grouped list. Its corner radius is
10 pt through iOS 18 and 26 pt on iOS 26 and later. The running system chooses the
shape. Changing the text size remeasures the rows inside the card.

Day creates the container with
`SurfaceRole::SectionCard` (`day-spec` `ContainerProps.role`), and each toolkit maps it to its
own theme-adaptive grouped-content material, so cards follow light/dark mode and platform
theming with no app code:

| Toolkit | [Material](https://daybrite.dev/docs/reference/platforms/android-material "toolkit:android-material") |
|---|---|
| [AppKit](https://daybrite.dev/docs/reference/platforms/macos-appkit "toolkit:macos-appkit") | [`NSColor.quaternarySystemFillColor`](https://developer.apple.com/documentation/appkit/nscolor), resolved per-draw in `drawRect:` (stays live across appearance changes) |
| [UIKit](https://daybrite.dev/docs/reference/platforms/ios-uikit "toolkit:ios-uikit") | `secondarySystemGroupedBackgroundColor` and continuous corners |
| [GTK](https://daybrite.dev/docs/reference/platforms/linux-gtk "toolkit:linux-gtk") | libadwaita's [`.card`](https://docs.rs/day-pieces/latest/day_pieces/trait.Decorate.html#method.card) style class |
| [Qt](https://daybrite.dev/docs/reference/platforms/linux-qt "toolkit:linux-qt") | translucent neutral fill via a scoped stylesheet + `WA_StyledBackground` (no grouped-card palette role exists; a 12% gray adapts to any palette) |
| [Android](https://daybrite.dev/docs/reference/platforms/android-material "toolkit:android-material") | `?attr/colorSurfaceContainer` (Material 3; falls back to `colorSurfaceVariant`) in a rounded `GradientDrawable` |
| [WinUI](https://daybrite.dev/docs/reference/platforms/windows-winui "toolkit:windows-winui") | `CardBackgroundFillColorDefaultBrush` theme resource |
| [ArkUI](https://daybrite.dev/docs/reference/platforms/harmony-arkui "toolkit:harmony-arkui") | translucent neutral fill + corner radius |

## Layout: how alignment works

[`form`](https://docs.rs/day-pieces/latest/day_pieces/fn.form.html) plants a shared `Rc<Cell<f64>>` column width in the environment; each `LabeledLayout`
registers its label's unconstrained width during **measure** and reads back the running max in
**place**. A row that stacks registers nothing: its label sits above its control, not in the
column, so a long label on a narrow screen (a French settings row on a phone) leaves the other
rows' controls where they were instead of pushing them off the row. Within one layout pass the enclosing stacks measure every child before placing any,
so by place time the max is final; alignment is consistent with no invalidation pass needed. Rows
report the *proposed* width as their size (labels align form-wide, controls may stretch), so a
growing column width never changes a row's measured size and can't oscillate the pass.

Vertically the row asks both children for their first text baseline ([docs/baseline](baseline.md)) and shifts
each down to the deeper of the two, so the label meets the control's inset text instead of the
middle of its box. The row is then as tall as that shared baseline plus the deepest descent below
it. When either side reports no baseline the row centers both, as before.

## Platform guidance

- [Windows: forms](https://learn.microsoft.com/en-us/windows/apps/design/controls/forms)
