---
navTitle: "Grids and collections"
title: "Grids and collections"
description: "Choose an eager grid for aligned controls or a scrolling collection with recycled cells and a custom layout."
---

<!--
Copyright © The Daybrite Project
SPDX-License-Identifier: CC-BY-SA-4.0
-->

# Grids and collections

A grid aligns content across rows and columns so people can scan related values. It is useful for
small tables, labeled details, and controls that need to line up across several rows.

Day’s columns share widths across rows and size to their contents, so changing labels does not
require matching width constants in every row.

## Add to your app

This layout is included in [`day-pieces`](https://github.com/daybrite/day/tree/main/crates/day-pieces)
and re-exported through `day::prelude::*`. No additional crate or layout feature is required.

| Choose | When to use it | Lifetime |
| --- | --- | --- |
| [Grid](#authoring) | Small tables, palettes and controls that share column widths or need spans | Builds every cell and measures content |
| [Collection](#collections) | Many items, adaptive tiles or a custom scrolling layout | Day recycles cells within a native scroller |
| [List](/docs/reference/list) | Rows with platform selection, editing or swipe actions | The platform list recycles rows |

For a small flat group such as a palette, add
[`columns`](https://docs.rs/day-pieces/latest/day_pieces/struct.Grid.html#method.columns)
to the grid and choose fixed or adaptive equal-width tracks. Consecutive children wrap
automatically. Use the explicit rows below for intrinsic column sizing and spans.

## Authoring

This module accepts a name and location supplied by the caller. The surrounding labels come
from the app's Fluent catalog. Add the messages below to an app with generated
[resources](/docs/reference/resources).

<!-- technical-example: grid_recipe -->
```rust
use crate::res;
use day::prelude::*;

pub fn details(name: Signal<String>, location: Signal<String>) -> impl Piece {
    grid((
        label(res::str::grid_details()),
        grid_row((label(res::str::grid_name()), label(name))),
        grid_row((
            label(res::str::grid_location()),
            label(location).grow(Dimension::Width),
        )),
        grid_row((label(res::str::grid_note()).grid_span(2).padding(4.0),)),
    ))
    .column_spacing(16.0)
    .row_spacing(8.0)
    .align(Alignment::TopLeading)
}
```

<!-- technical-catalog: grid_recipe -->
```ftl
grid_details = Details
grid_name = Name
grid_location = Location
grid_note = Details for the selected item.
```

Each row contributes two columns. The location value uses
[`.grow(Dimension::Width)`](https://docs.rs/day-pieces/latest/day_pieces/trait.Decorate.html#method.grow), making the
second column share the available width. The first label is a direct child of the grid, so
it occupies a full-width row. The note spans both columns within a row.

## Spacing and alignment

| Builder | Default and behavior |
| --- | --- |
| [`spacing(value)`](https://docs.rs/day-pieces/latest/day_pieces/trait.GridBuilder.html#tymethod.spacing) | Sets both row and column spacing; both default to zero. Accepts points or a `Space` value. |
| [`row_spacing(value)`](https://docs.rs/day-pieces/latest/day_pieces/trait.GridBuilder.html#tymethod.row_spacing) | Sets the gap between rows. |
| [`column_spacing(value)`](https://docs.rs/day-pieces/latest/day_pieces/trait.GridBuilder.html#tymethod.column_spacing) | Sets the gap between columns. |
| [`Grid::align(value)`](https://docs.rs/day-pieces/latest/day_pieces/trait.GridBuilder.html#tymethod.align) | Aligns cells within their allocated space; defaults to `Alignment::Center`. |
| [`GridRow::align(value)`](https://docs.rs/day-pieces/latest/day_pieces/trait.GridRowBuilder.html#tymethod.align) | Overrides vertical alignment for that row; otherwise inherits the grid's alignment. |
| [`.grid_align(value)`](https://docs.rs/day-pieces/latest/day_pieces/struct.Decorated.html#method.grid_align) | Overrides both alignment axes for one cell. |

A cell's alignment takes precedence over its row's vertical alignment and the grid's default.
Leading and trailing placement follows the app's layout direction; columns mirror in
right-to-left layouts.

## Column widths and row heights

Cells occupy columns in declaration order. The row with the most occupied columns determines
the grid's column count. Without growth modifiers, each column takes the largest ideal width
of its single-column cells; spanning cells can require additional width.

A cell with [`.grow(Dimension::Width)`](https://docs.rs/day-pieces/latest/day_pieces/trait.Decorate.html#method.grow)
makes its column flexible. Under a bounded width, rigid columns retain their ideal widths and
flexible columns split the remaining space after column gaps. When width is unconstrained,
such as inside a horizontal [scroll view](/docs/reference/scroll), flexible columns use their
ideal widths instead.

Row heights account for the cells' heights at their final column widths, including wrapped
text. A [`.grow(Dimension::Height)`](https://docs.rs/day-pieces/latest/day_pieces/trait.Decorate.html#method.grow) cell
lets its row share extra height when the grid receives a bounded height.

Rigid content in a flexible column can clip when little width remains. Allow long text to
wrap or scroll the grid when its contents cannot fit. Test narrow windows and longer translations.

## Spanning and empty cells

[`.grid_span(n)`](https://docs.rs/day-pieces/latest/day_pieces/struct.Decorated.html#method.grid_span)
makes a cell occupy consecutive columns and advances the next cell accordingly. The default
span is one; zero is treated as one. Row spanning is not supported. A direct child that is
not a row occupies a full-width row without needing a span modifier.

A [`spacer()`](https://docs.rs/day-pieces/latest/day_pieces/fn.spacer.html) inside a grid row reserves one
empty column position. It contributes no width and does not push adjacent cells apart.
Use column spacing for gaps between cells.

An `Option` cell that is `None` keeps its column as an empty cell, so the cells after it stay
in their columns. A forecast row whose precipitation is absent on a dry day lines up with the
rows that have one:

```rust
grid_row((day_name, (precip > 0).then(|| label(format!("{precip}%"))), high, low))
```

A false [`when()`](https://docs.rs/day-pieces/latest/day_pieces/fn.when.html) and an empty
[`each()`](https://docs.rs/day-pieces/latest/day_pieces/fn.each.html) contribute no cells; use
an `Option` or a [`spacer()`](https://docs.rs/day-pieces/latest/day_pieces/fn.spacer.html) where a column must stay.

Grid span and alignment apply to the cell's outermost layout node, including padding or frame
wrappers. Within a modifier chain, they do not have to be the last modifiers. For example,
the note above still spans two columns even though padding follows its span modifier.

## Reactive content and lifetime

Signal-backed labels and controls update normally. [`each()`](https://docs.rs/day-pieces/latest/day_pieces/fn.each.html)
and [`when()`](https://docs.rs/day-pieces/latest/day_pieces/fn.when.html) expand into rows at grid level or
into cells within a row. Changes to content or the row set can resize columns across the grid.
Nested grids behave as ordinary cells.

The grid is eager: placing it inside a scroll view does not defer creating off-screen cells.
For large datasets, choose a [collection](#collections) or a [list](/docs/reference/list).

## Grid toolkit implementations

Day computes the shared column widths and cell positions, while each cell uses its selected
toolkit's control. There is no separate platform table control or automatic native row
selection. Font metrics and control sizes can produce different measurements across toolkits.

Grid rows are layout-only carriers, not rendered controls. Apply backgrounds, padding,
gestures, accessibility labels, and element IDs to the cells or the grid, rather than to a
`grid_row`. The row's vertical alignment builder is supported.

Use [accessibility](/docs/reference/accessibility) to describe the controls and values, and
[element IDs](/docs/reference/element-ids) to address individual cells in walkthroughs.

## Collections

Use [`collection`](https://docs.rs/day-pieces/latest/day_pieces/fn.collection.html) for a
photo library, a file browser or a board with a custom arrangement. Give it a finite
viewport. The toolkit owns scrolling, clipping and input. Day computes the content extent
and positions native pieces inside that scroller. Only the visible area and a margin on
either side need live cells. The collection owns its scroll view, so give it the remaining
space directly rather than wrapping it in another vertical scroller.

This example takes a user’s album titles and stable IDs. The label reads its slot on each
binding update so it follows a cell when Day reuses it.

```rust
use day::prelude::*;

pub fn albums(
    rows: Signal<Vec<(u64, String)>>,
    selection: Signal<Option<u64>>,
    jump: Signal<Option<CollectionTarget>>,
    viewport: Signal<CollectionViewport>,
) -> impl Piece {
    collection(items(move || rows.get(), |album| album.0), move |slot| {
        label(move || slot.get().1)
            .padding(8.)
            .background(move || SystemColor::Accent.with_alpha(
                if selection.get() == Some(slot.key()) { 0.3 } else { 0.0 }
            ))
    })
    .layout(grid_layout().columns(Columns::adaptive(144.)).spacing(8.).item_length(64.))
    .selection(selection)
    .scroll_to_item(jump)
    .viewport(viewport)
    .grow(Dimension::Both)
}
```

### Identity and loading

Choose unique keys that survive insertion, filtering and reordering. Keep persistent
state such as edits or selection in the model under those keys. Day reserves surviving
cells by key and template before assigning departing cells to new items of the same
template. It releases excess cells and their scopes. The builder runs once per physical
cell. Read the slot in reactive bindings and event handlers. A one-time read during
construction will keep showing the first occupant.

For different cell hierarchies, use the
[`template`](https://docs.rs/day-pieces/latest/day_pieces/struct.Collection.html#method.template)
builder to map each position to a reuse group. For example, give a section heading and an
album different groups. A custom layout can place a heading across the full width.

For a large index, [`indexed_items`](https://docs.rs/day-pieces/latest/day_pieces/fn.indexed_items.html)
accepts a count, a lookup by position and a key function. The count closure must read a
signal that changes on every revision, including replacements of equal length. Keep
lookups cheap and synchronous. A collection using this source can jump to the last item
without reading every preceding key. If the order changes, supply
[`locate`](https://docs.rs/day-pieces/latest/day_pieces/struct.Collection.html#method.locate)
to find the new position of the top key. Ordinary snapshot sources can search their keys.

Start expensive work such as thumbnail reads separately. Cancel the old request when the
slot changes or the cell leaves the pool. Before applying a result, verify that its key
and request generation still match. The
[`viewport`](https://docs.rs/day-pieces/latest/day_pieces/struct.Collection.html#method.viewport)
report separates visible positions from all realized positions. Use the difference to
prioritize loading. The default margin is half a viewport on each side. Adjust it with
[`overscan`](https://docs.rs/day-pieces/latest/day_pieces/struct.Collection.html#method.overscan).

### Grouped data and supplementary views

For grouped data pass the item count and the first model index of each group to
[`SectionIndex`](https://docs.rs/day-core/latest/day_core/collection/struct.SectionIndex.html).
Start at zero and use strictly increasing boundaries. An empty set of boundaries
gives a flat grid. Use
[`with_footers`](https://docs.rs/day-core/latest/day_core/collection/struct.SectionIndex.html#method.with_footers)
for a trailing view in each group. Build a new index when the grouping changes.

[`sectioned_collection`](https://docs.rs/day-pieces/latest/day_pieces/fn.sectioned_collection.html)
accepts that snapshot, a stable item key function and separate builders for cells
and supplementary views. Read the slot reactively. Its
[`SectionEntry`](https://docs.rs/day-core/latest/day_core/collection/enum.SectionEntry.html)
contains a model index for items and a group number for headers and footers.
The default pins headers. For custom geometry use
[`SectionIndex::layout`](https://docs.rs/day-core/latest/day_core/collection/struct.SectionIndex.html#method.layout)
with a body layout factory, header height, pinning flag and footer height.

Viewport reports, keyboard commands, jumps and reorder destinations use display
positions. Convert model indices with
[`position`](https://docs.rs/day-core/latest/day_core/collection/struct.SectionIndex.html#method.position)
and map back with
[`item`](https://docs.rs/day-core/latest/day_core/collection/struct.SectionIndex.html#method.item).
Supplementary positions have no item.

### Mixed sections

Use [`section_layout`](https://docs.rs/day-core/latest/day_core/collection/fn.section_layout.html)
to group contiguous ranges. Each child layout sees positions starting at zero. The source,
selection and viewport use global positions. For example, reserve the first item for a
full-width heading, the next six for a three-column group and the rest for adaptive tiles.

```rust
let layout = section_layout(grid_layout().item_length(48.))
    .pin_header()
    .starting_at(1, grid_layout().columns(Columns::fixed(3)).spacing(4.))
    .starting_at(7, grid_layout().columns(Columns::adaptive(120.)).spacing(4.))
    .spacing(12.);
```

Section boundaries must increase. Recompute them from the model when the groups change.
The layout caches each section's extent and searches those extents to find the first
section on screen.

### Pinned headings

Call [`pin_header`](https://docs.rs/day-core/latest/day_core/collection/struct.CollectionSections.html#method.pin_header)
immediately after starting a heading section. Give that section a single full-width
item, then start the body at the next position. Repeat for each group. The heading
stays mounted at the leading edge until the next one pushes it away. Give it an opaque
background, a heading accessibility role and its own reuse template. Heading positions
count in the source and viewport. They cannot be selected, activated or reordered
by the collection.

### Drag reordering

Attach [`on_reorder`](https://docs.rs/day-pieces/latest/day_pieces/struct.Collection.html#method.on_reorder)
only for editable sources. The callback receives the source position and the final
destination position in the same collection. Remove the source item, insert it at
the destination and publish the revised order. Keep its stable key. With headings,
translate both positions to model indices before changing the model.

Use [`can_reorder`](https://docs.rs/day-pieces/latest/day_pieces/struct.Collection.html#method.can_reorder)
to guard both endpoints and
[`reorder_hover`](https://docs.rs/day-pieces/latest/day_pieces/struct.Collection.html#method.reorder_hover)
to highlight the current destination. A native drag carries an opaque session
identifier. The receiver rejects external drops and stale drags after the layout
or source changes. Reordering requires native drag and drop support.

### Layout and navigation

The default layout fits square cells with a minimum width of 144 points.
[`grid_layout`](https://docs.rs/day-core/latest/day_core/collection/fn.grid_layout.html)
starts with one column and supports fixed or adaptive tracks, spacing, an aspect ratio
or a fixed length. Horizontal scrolling transposes the two axes.

Implement [`CollectionLayout`](https://docs.rs/day-core/latest/day_core/collection/trait.CollectionLayout.html)
to supply the total extent, a frame for any index and the indices intersecting a requested
interval. Work in logical points with the scrolling axis running down the page. Return
unique positions in display order and include partially visible cells. Cache expensive
geometry during preparation. The lookup must work before any cells exist.
Use [`layout_by`](https://docs.rs/day-pieces/latest/day_pieces/struct.Collection.html#method.layout_by)
to switch layouts from a signal while keeping the same viewport and pool. Day follows
the first visible content key and its offset when possible. Set
[`animate_layout`](https://docs.rs/day-pieces/latest/day_pieces/struct.Collection.html#method.animate_layout)
to a duration in milliseconds for smooth changes to the size and position of retained
cells. Day applies the new scroll origin in the same layout pass. AppKit can scale
retained subtrees with Core Animation. Other hosts interpolate retained frames on
the frame clock. The pool can retain nearby cells until scrolling resumes, so a
reverse zoom can reuse the views. Scrolling stays immediate. Day respects the system reduced-motion preference.

Single selection writes the tapped key. Multiple selection toggles membership.
Activation runs after selection. Supply the selected appearance and accessibility state
in the cell. To reveal an item, write a
[`CollectionTarget`](https://docs.rs/day-pieces/latest/day_pieces/struct.CollectionTarget.html)
to the jump signal in the example. The collection consumes the request once it has items.
The default alignment moves the shortest distance to reveal the item. Use start, center
or end alignment for explicit placement.

Connect [`keyboard_navigation`](https://docs.rs/day-pieces/latest/day_pieces/struct.Collection.html#method.keyboard_navigation)
to a command signal and a selection callback. Forward the current display position
and key only while the collection owns keyboard input. Arrow keys, Home, End, Page Up
and Page Down skip supplementary views. Day reveals the destination and consumes
the command. The app controls focus and activation.

Layout uses predetermined frames. Offscreen
accessibility traversal remains limited to realized cells. Prefer a
[native list](/docs/reference/list) for platform row editing and swipe actions.
