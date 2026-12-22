// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

//! Geometry and reuse for collections. Coordinates are logical points along the
//! scrolling axis and across it. A layout never needs a mounted cell to seek.
mod sections;
use day_spec::Rect;
pub use sections::{SectionEntry, SectionIndex, collection_neighbor};
use std::ops::Range;

/// Equal-width tracks shared by eager grids and virtual collections.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Columns {
    /// A fixed number of tracks.
    Fixed(usize),
    /// As many tracks as fit at this minimum width.
    Adaptive(f64),
}

impl Columns {
    #[must_use]
    pub const fn adaptive(width: f64) -> Self {
        Self::Adaptive(width)
    }
    #[must_use]
    pub const fn fixed(count: usize) -> Self {
        Self::Fixed(count)
    }

    /// Count and track breadth after accounting for gutters.
    #[must_use]
    pub fn resolve(self, available: f64, gap: f64) -> (usize, f64) {
        let gap = gap.max(0.);
        let count = match self {
            Self::Fixed(n) => n,
            Self::Adaptive(w) => ((available + gap) / (w.max(1.) + gap)).floor() as usize,
        }
        .max(1);
        (
            count,
            ((available - gap * (count - 1) as f64) / count as f64).max(0.),
        )
    }
}

/// A scrollable collection's geometry. Layouts use vertical coordinates even
/// in a horizontal collection, where the host transposes both axes. Return
/// stable, unique indices in paint order, including partially visible items.
pub trait CollectionLayout: 'static {
    /// Recompute cached geometry after a source revision or width change.
    fn prepare(&mut self, _count: usize, _breadth: f64) {}
    /// Total content length in points.
    fn extent(&self, count: usize, breadth: f64) -> f64;
    /// Placement of an item, including one well outside the viewport.
    fn frame(&self, index: usize, breadth: f64) -> Rect;
    /// Indices intersecting the requested interval, in display order.
    fn indices(&self, range: Range<f64>, count: usize, breadth: f64) -> Vec<usize>;
    /// The pinned header at this content offset, including its display frame.
    /// The host keeps this index mounted even outside the overscan interval.
    fn pinned_header(&self, _start: f64, _breadth: f64) -> Option<(usize, Rect)> {
        None
    }
    /// Identify supplementary cells. Selection and reordering skip them.
    fn is_header(&self, _index: usize) -> bool {
        false
    }
    /// Space reserved above a scroll target by its pinned heading.
    fn header_inset(&self, _index: usize, _breadth: f64) -> f64 {
        0.
    }
    /// Items in a line for keyboard navigation.
    fn lanes(&self, _breadth: f64) -> usize {
        1
    }
}

/// A grid with equal tracks and a fixed or aspect-relative item length.
#[derive(Clone, Copy, Debug)]
#[must_use]
pub struct CollectionGrid {
    columns: Columns,
    cross_gap: f64,
    main_gap: f64,
    ratio: f64,
    length: Option<f64>,
}

/// A single column of square cells by default.
pub const fn grid_layout() -> CollectionGrid {
    CollectionGrid {
        columns: Columns::Fixed(1),
        cross_gap: 0.,
        main_gap: 0.,
        ratio: 1.,
        length: None,
    }
}

impl CollectionGrid {
    pub const fn columns(mut self, columns: Columns) -> Self {
        self.columns = columns;
        self
    }
    pub fn spacing(self, gap: impl Into<f64>) -> Self {
        let gap = gap.into();
        self.row_spacing(gap).column_spacing(gap)
    }
    pub fn row_spacing(mut self, gap: impl Into<f64>) -> Self {
        self.main_gap = gap.into().max(0.);
        self
    }
    pub fn column_spacing(mut self, gap: impl Into<f64>) -> Self {
        self.cross_gap = gap.into().max(0.);
        self
    }
    /// Cell width divided by height in a vertical grid.
    pub fn aspect_ratio(mut self, ratio: f64) -> Self {
        self.ratio = ratio.max(0.001);
        self.length = None;
        self
    }
    /// Fixed extent along the scrolling axis.
    pub fn item_length(mut self, length: f64) -> Self {
        self.length = Some(length.max(1.));
        self
    }
    fn metrics(self, breadth: f64) -> (usize, f64, f64) {
        let (n, w) = self.columns.resolve(breadth, self.cross_gap);
        (n, w, self.length.unwrap_or(w / self.ratio).max(1.))
    }
}

impl CollectionLayout for CollectionGrid {
    fn lanes(&self, breadth: f64) -> usize {
        self.metrics(breadth).0
    }
    fn extent(&self, count: usize, breadth: f64) -> f64 {
        let (n, _, h) = self.metrics(breadth);
        ((h + self.main_gap) * count.div_ceil(n) as f64 - self.main_gap).max(0.)
    }
    fn frame(&self, i: usize, breadth: f64) -> Rect {
        let (n, w, h) = self.metrics(breadth);
        Rect::new(
            (i % n) as f64 * (w + self.cross_gap),
            (i / n) as f64 * (h + self.main_gap),
            w,
            h,
        )
    }
    fn indices(&self, range: Range<f64>, count: usize, breadth: f64) -> Vec<usize> {
        if range.is_empty() {
            return Vec::new();
        }
        let (n, _, h) = self.metrics(breadth);
        let first = ((range.start + self.main_gap) / (h + self.main_gap)).floor() as usize;
        let end = (range.end / (h + self.main_gap)).ceil() as usize;
        (first.saturating_mul(n)..end.saturating_mul(n).min(count)).collect()
    }
}

/// Stack independent layouts in one scroll view. The flat data source
/// supplies stable keys for every position, including headings and footers.
/// Section boundaries are zero-based positions in that source.
#[must_use]
pub struct CollectionSections {
    sections: Vec<Section>,
    headers: Vec<usize>,
    supplements: Vec<usize>,
    gap: f64,
    length: f64,
}

struct Section {
    start: usize,
    count: usize,
    offset: f64,
    end: f64,
    layout: Box<dyn CollectionLayout>,
}

impl Section {
    fn new(start: usize, layout: impl CollectionLayout) -> Self {
        Self {
            start,
            count: 0,
            offset: 0.,
            end: 0.,
            layout: Box::new(layout),
        }
    }
}

/// Begin a composite layout at index zero. Preparation caches one extent
/// per section. Finding a distant section uses binary search.
pub fn section_layout(first: impl CollectionLayout) -> CollectionSections {
    CollectionSections {
        sections: vec![Section::new(0, first)],
        headers: Vec::new(),
        supplements: Vec::new(),
        gap: 0.,
        length: 0.,
    }
}

impl CollectionSections {
    /// Begin another section. Supply strictly increasing positions. Sections
    /// beyond the current item count stay empty as the source changes.
    ///
    /// # Panics
    /// Panics if the new start is at or before the previous section's start.
    pub fn starting_at(mut self, index: usize, layout: impl CollectionLayout) -> Self {
        assert!(
            self.sections
                .last()
                .is_some_and(|section| section.start < index),
            "section boundaries must increase"
        );
        self.sections.push(Section::new(index, layout));
        self
    }

    /// Pin the first item of the most recently added section. Use a
    /// single-column layout for that item and begin the body at the next
    /// index. The next pinned heading pushes this one off the leading edge.
    pub fn pin_header(mut self) -> Self {
        let section = self.sections.len() - 1;
        if self.headers.last() != Some(&section) {
            self.headers.push(section);
        }
        self.supplementary()
    }
    /// Exclude the first item of this section from selection and editing.
    pub fn supplementary(mut self) -> Self {
        let start = self.sections[self.sections.len() - 1].start;
        if self.supplements.last() != Some(&start) {
            self.supplements.push(start);
        }
        self
    }

    /// Extra space between consecutive nonempty sections.
    pub fn spacing(mut self, gap: impl Into<f64>) -> Self {
        self.gap = gap.into().max(0.);
        self
    }
}

impl CollectionLayout for CollectionSections {
    fn lanes(&self, breadth: f64) -> usize {
        self.sections
            .iter()
            .find(|s| s.count > 0 && !self.is_header(s.start))
            .map_or(1, |s| s.layout.lanes(breadth))
    }

    fn prepare(&mut self, count: usize, breadth: f64) {
        self.length = 0.;
        for i in 0..self.sections.len() {
            let stop = self
                .sections
                .get(i + 1)
                .map_or(count, |s| s.start.min(count));
            let s = &mut self.sections[i];
            s.count = stop.saturating_sub(s.start);
            if i != 0 && s.count > 0 {
                self.length += self.gap;
            }
            s.offset = self.length;
            if s.count > 0 {
                s.layout.prepare(s.count, breadth);
                self.length += s.layout.extent(s.count, breadth);
            }
            s.end = self.length;
        }
    }

    fn extent(&self, _: usize, _: f64) -> f64 {
        self.length
    }

    fn pinned_header(&self, start: f64, breadth: f64) -> Option<(usize, Rect)> {
        let n = self
            .headers
            .partition_point(|&i| self.sections[i].offset <= start);
        let section = &self.sections[*self.headers.get(n.checked_sub(1)?)?];
        if section.count == 0 {
            return None;
        }
        let mut frame = self.frame(section.start, breadth);
        let limit = self
            .headers
            .get(n)
            .map_or(self.length, |&i| self.sections[i].offset);
        frame.origin.y = start.min(limit - frame.size.height).max(frame.origin.y);
        Some((section.start, frame))
    }

    fn is_header(&self, index: usize) -> bool {
        self.supplements.binary_search(&index).is_ok()
    }

    fn header_inset(&self, index: usize, breadth: f64) -> f64 {
        let n = self
            .headers
            .partition_point(|&i| self.sections[i].start <= index);
        if n == 0 {
            return 0.;
        }
        let heading = self.sections[self.headers[n - 1]].start;
        if index == heading {
            0.
        } else {
            self.frame(heading, breadth).size.height
        }
    }

    fn frame(&self, index: usize, breadth: f64) -> Rect {
        let i = self.sections.partition_point(|s| s.start <= index) - 1;
        let s = &self.sections[i];
        let mut frame = s.layout.frame(index - s.start, breadth);
        frame.origin.y += s.offset;
        frame
    }

    fn indices(&self, range: Range<f64>, _: usize, breadth: f64) -> Vec<usize> {
        let first = self.sections.partition_point(|s| s.end <= range.start);
        let mut visible = Vec::new();
        for s in &self.sections[first..] {
            if s.offset >= range.end || s.count == 0 {
                break;
            }
            let local = (range.start.max(s.offset) - s.offset)..(range.end.min(s.end) - s.offset);
            visible.extend(
                s.layout
                    .indices(local, s.count, breadth)
                    .into_iter()
                    .filter(|&i| i < s.count)
                    .map(|i| s.start + i),
            );
        }
        visible
    }
}

/// One element in the bounded set of live cells. Rebinding is by template,
/// retaining surviving identities even if the layout changes their order.
pub struct CollectionCell<T> {
    pub token: u64,
    pub template: u64,
    pub value: T,
}

/// Reserve surviving items before reusing any of the departing cells.
/// The result parallel to `wanted` is bounded by the viewport plus overscan.
#[must_use]
pub fn reuse_cells<T>(
    old: Vec<CollectionCell<T>>,
    wanted: &[(u64, u64)],
) -> (Vec<Option<T>>, Vec<T>) {
    use std::collections::HashMap;
    let mut slots = vec![None; wanted.len()];
    let by_key: HashMap<_, _> = wanted
        .iter()
        .copied()
        .enumerate()
        .map(|(i, key)| (key, i))
        .collect();
    let mut spare: HashMap<u64, Vec<_>> = HashMap::new();
    for (i, cell) in old.iter().enumerate() {
        if let Some(&at) = by_key.get(&(cell.token, cell.template)) {
            slots[at] = Some(i);
        } else {
            spare.entry(cell.template).or_default().push(i);
        }
    }
    let mut cells: Vec<_> = old.into_iter().map(|c| Some(c.value)).collect();
    let next = slots
        .into_iter()
        .zip(wanted)
        .map(|(slot, (_, kind))| {
            let i = slot.or_else(|| spare.get_mut(kind)?.pop())?;
            cells[i].take()
        })
        .collect();
    (next, cells.into_iter().flatten().collect())
}

use crate::Alignment;
use crate::{Layout, LayoutOps, RNode, StackLayout};
use day_spec::{Proposal, Size};

/// Eager wrapping layout over already constructed pieces.
pub struct WrappingGrid {
    pub columns: Columns,
    pub row_gap: f64,
    pub column_gap: f64,
    pub align: Alignment,
}
impl WrappingGrid {
    fn run(
        &self,
        cx: &mut dyn LayoutOps,
        children: &[RNode],
        width: Option<f64>,
        bounds: Option<Rect>,
    ) -> Size {
        let mut cells = Vec::new();
        StackLayout::flatten(cx, children, &mut cells);
        if cells.is_empty() {
            return Size::ZERO;
        }
        let width = width.unwrap_or_else(|| {
            let widest = cells
                .iter()
                .map(|&c| cx.measure_child(c, Proposal::UNCONSTRAINED).width)
                .fold(0., f64::max);
            let n = match self.columns {
                Columns::Fixed(n) => n.max(1),
                Columns::Adaptive(_) => cells.len(),
            };
            (widest + self.column_gap) * n as f64 - self.column_gap
        });
        let (n, w) = self.columns.resolve(width, self.column_gap);
        let mut y = 0.;
        for row in cells.chunks(n) {
            let p = Proposal::new(Some(w), None);
            let h = row
                .iter()
                .map(|&c| cx.measure_child(c, p).height)
                .fold(0., f64::max);
            if let Some(b) = bounds {
                for (col, &cell) in row.iter().enumerate() {
                    let size = cx.measure_child(cell, p);
                    let flex = cx.flex_of(cell);
                    let cw = if flex.grow_w { w } else { size.width.min(w) };
                    let ch = if flex.grow_h { h } else { size.height };
                    let x = (w + self.column_gap) * col as f64 + (w - cw) * self.align.h_fraction();
                    let dy = (h - ch) * self.align.v_fraction();
                    cx.place_child(cell, Rect::new(b.origin.x + x, b.origin.y + y + dy, cw, ch));
                }
            }
            y += h + self.row_gap;
        }
        Size::new(width, (y - self.row_gap).max(0.))
    }
}
impl Layout for WrappingGrid {
    fn measure(&self, cx: &mut dyn LayoutOps, children: &[RNode], p: Proposal) -> Size {
        self.run(cx, children, p.width, None)
    }
    fn place(&self, cx: &mut dyn LayoutOps, children: &[RNode], b: Rect) {
        self.run(cx, children, Some(b.size.width), Some(b));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn seek_without_scanning() {
        let g = grid_layout().columns(Columns::adaptive(98.)).spacing(2.);
        assert_eq!(g.lanes(498.), 5);
        assert_eq!(g.indices(98.0..100.0, 1_000_000, 498.), Vec::<usize>::new());
        assert_eq!(
            g.indices(499_900.0..500_100.0, 25_000, 498.),
            (24995..25000).collect::<Vec<_>>()
        );
        assert!((g.extent(25_000, 498.) - 499_998.).abs() < 0.001);
        assert_eq!(g.indices(0.0..800.0, 1_000_000, 498.).len(), 40);
    }
    #[test]
    fn sections_translate_offsets_and_handle_shrinking_sources() {
        let mut layout = section_layout(grid_layout().item_length(30.))
            .starting_at(1, grid_layout().columns(Columns::fixed(3)))
            .starting_at(7, grid_layout().item_length(50.))
            .spacing(4.);
        layout.prepare(8, 300.);
        assert_eq!(layout.indices(29.0..35.0, 8, 300.), vec![0, 1, 2, 3]);
        assert_eq!(layout.indices(234.0..238.0, 8, 300.), Vec::<usize>::new());
        assert_eq!(layout.frame(7, 300.), Rect::new(0., 238., 300., 50.));
        assert_eq!(layout.extent(8, 300.), 288.);
        layout.prepare(2, 300.);
        assert_eq!(layout.extent(2, 300.), 134.);
        assert_eq!(layout.indices(30.0..300.0, 2, 300.), vec![1]);
        layout.prepare(0, 300.);
        assert_eq!(layout.extent(0, 300.), 0.);
    }
    #[test]
    fn pin_until_the_next_header_pushes_it_out() {
        let head = grid_layout().item_length(30.);
        let body = grid_layout().item_length(100.);
        let mut layout = section_layout(head)
            .pin_header()
            .starting_at(1, body)
            .starting_at(4, head)
            .pin_header()
            .starting_at(5, body);
        layout.prepare(10, 400.);
        assert_eq!(
            layout.pinned_header(240., 400.),
            Some((0, Rect::new(0., 240., 400., 30.)))
        );
        assert_eq!(
            layout.pinned_header(312., 400.),
            Some((0, Rect::new(0., 300., 400., 30.)))
        );
        assert_eq!(
            layout.pinned_header(330., 400.),
            Some((4, Rect::new(0., 330., 400., 30.)))
        );
        assert_eq!(layout.header_inset(4, 400.), 0.);
        assert_eq!(layout.header_inset(5, 400.), 30.);
        layout.prepare(0, 400.);
        assert_eq!(layout.pinned_header(0., 400.), None);
    }
    #[test]
    fn reserve_before_rebinding() {
        let old = [(1, 0), (2, 0), (3, 1)].map(|(token, template)| CollectionCell {
            token,
            template,
            value: token,
        });
        let (next, dropped) = reuse_cells(Vec::from(old), &[(4, 0), (1, 0), (5, 0)]);
        assert_eq!(next, vec![Some(2), Some(1), None]);
        assert_eq!(dropped, vec![3]);
    }
}
