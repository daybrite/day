// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

use super::{CollectionLayout, grid_layout, section_layout};
use day_spec::Key;
use std::sync::Arc;

/// Index in the model for an item, or section number for supplementary views.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SectionEntry {
    Header(usize),
    Item(usize),
    Footer(usize),
}

/// Immutable map between model and display positions. Stores only section
/// boundaries, including for collections with millions of items.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SectionIndex {
    starts: Arc<[usize]>,
    count: usize,
    footers: bool,
}
impl SectionEntry {
    /// Model index for items or group index for a supplementary slot.
    #[must_use]
    pub const fn index(self) -> usize {
        match self {
            Self::Header(i) | Self::Item(i) | Self::Footer(i) => i,
        }
    }
}

impl SectionIndex {
    /// Pass an empty vector for a flat collection.
    /// # Panics
    /// Nonempty sections must start at zero and have strictly increasing,
    /// in-bounds first item indices.
    #[must_use]
    pub fn new(count: usize, starts: Vec<usize>) -> Self {
        assert!(
            starts.is_empty()
                || (starts[0] == 0
                    && starts.last().is_some_and(|i| *i < count)
                    && starts.windows(2).all(|w| w[0] < w[1]))
        );
        Self {
            count,
            starts: starts.into(),
            footers: false,
        }
    }
    #[must_use]
    pub const fn with_footers(mut self) -> Self {
        self.footers = true;
        self
    }
    fn stride(&self) -> usize {
        1 + usize::from(self.footers)
    }
    #[must_use]
    pub fn display_count(&self) -> usize {
        self.count + self.starts.len() * self.stride()
    }
    /// Display position of a model item.
    #[must_use]
    pub fn position(&self, item: usize) -> usize {
        let n = self.starts.partition_point(|i| *i <= item);
        item + n + n.saturating_sub(1) * usize::from(self.footers)
    }
    #[must_use]
    pub fn entry(&self, pos: usize) -> Option<SectionEntry> {
        if pos >= self.display_count() {
            return None;
        }
        if self.starts.is_empty() {
            return Some(SectionEntry::Item(pos));
        }
        let stride = self.stride();
        let mut lo = 0;
        let mut hi = self.starts.len();
        while lo < hi {
            let mid = usize::midpoint(lo, hi);
            let header = self.starts[mid] + mid * stride;
            if header == pos {
                return Some(SectionEntry::Header(mid));
            }
            if header < pos {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        let end = self.starts.get(lo).copied().unwrap_or(self.count) + lo * stride;
        if self.footers && pos + 1 == end {
            return Some(SectionEntry::Footer(lo - 1));
        }
        Some(SectionEntry::Item(pos - 1 - (lo - 1) * stride))
    }
    #[must_use]
    pub fn item(&self, pos: usize) -> Option<usize> {
        if let Some(SectionEntry::Item(i)) = self.entry(pos) {
            Some(i)
        } else {
            None
        }
    }
    /// Each section may choose its own body layout. Header and footer
    /// heights are independent. Supplementary cells never become selections.
    #[must_use]
    pub fn layout<L: CollectionLayout>(
        &self,
        body: impl Fn(usize) -> L,
        header: f64,
        pinned: bool,
        footer: f64,
    ) -> Box<dyn CollectionLayout> {
        if self.starts.is_empty() {
            return Box::new(body(0));
        }
        let heading = grid_layout().item_length(header);
        let mut sections = section_layout(heading);
        for (group, &start) in self.starts.iter().enumerate() {
            let pos = self.position(start);
            if group > 0 {
                sections = sections.starting_at(pos - 1, heading);
            }
            sections = if pinned {
                sections.pin_header()
            } else {
                sections.supplementary()
            };
            sections = sections.starting_at(pos, body(group));
            if self.footers {
                let stop = self.starts.get(group + 1).copied().unwrap_or(self.count);
                sections = sections
                    .starting_at(pos + (stop - start), grid_layout().item_length(footer))
                    .supplementary();
            }
        }
        Box::new(sections)
    }
}

/// Resolve a keyboard move from actual layout geometry without realizing
/// intermediate cells. Horizontal moves wrap in reading order at row ends.
#[must_use]
pub fn collection_neighbor(
    layout: &dyn CollectionLayout,
    from: usize,
    key: Key,
    count: usize,
    width: f64,
    height: f64,
) -> Option<usize> {
    let eligible = |i: &usize| !layout.is_header(*i);
    if from >= count {
        return None;
    }
    match key {
        Key::Home => return (0..count).find(eligible),
        Key::End => return (0..count).rev().find(eligible),
        Key::ArrowLeft => return (0..from).rev().find(eligible),
        Key::ArrowRight => return (from + 1..count).find(eligible),
        Key::ArrowDown | Key::ArrowUp | Key::PageDown | Key::PageUp => {}
        _ => return None,
    }
    let down = matches!(key, Key::ArrowDown | Key::PageDown);
    let page = matches!(key, Key::PageUp | Key::PageDown);
    let here = layout.frame(from, width);
    let x = here.origin.x + here.size.width / 2.;
    let y = here.origin.y + here.size.height / 2.;
    let reach = height.max(here.size.height);
    let goal = if page {
        y + if down { reach } else { -reach }
    } else {
        y
    };
    let extent = layout.extent(count, width);
    let range = if down {
        y..(y + reach * 2.).min(extent)
    } else {
        (y - reach * 2.).max(0.)..y
    };
    layout
        .indices(range, count, width)
        .into_iter()
        .filter(eligible)
        .filter_map(|i| {
            let r = layout.frame(i, width);
            let cy = r.origin.y + r.size.height / 2.;
            if (down && cy <= y + 0.01) || (!down && cy >= y - 0.01) {
                return None;
            }
            let dx = (r.origin.x + r.size.width / 2. - x).abs();
            Some((i, (cy - goal).abs() + dx * 0.5))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collection::Columns;
    #[test]
    fn sections_roundtrip_and_skip_supplementary_views() {
        for map in [
            SectionIndex::new(10, vec![0, 1, 6]),
            SectionIndex::new(10, vec![0, 1, 6]).with_footers(),
        ] {
            let mut layout =
                map.layout(|_| grid_layout().columns(Columns::fixed(3)), 32., true, 12.);
            layout.prepare(map.display_count(), 300.);
            for pos in 0..map.display_count() {
                if let Some(item) = map.item(pos) {
                    assert_eq!(map.position(item), pos);
                } else {
                    assert!(layout.is_header(pos));
                }
            }
            let step = |i, k| {
                collection_neighbor(
                    &*layout,
                    map.position(i),
                    k,
                    map.display_count(),
                    300.,
                    210.,
                )
                .and_then(|p| map.item(p))
            };
            assert_eq!(step(0, Key::ArrowDown), Some(1));
            assert_eq!(step(1, Key::ArrowLeft), Some(0));
            assert_eq!(step(5, Key::ArrowRight), Some(6));
            assert_eq!(step(9, Key::Home), Some(0));
            assert_eq!(step(3, Key::End), Some(9));
            assert!(step(2, Key::PageDown).unwrap() > 2);
        }
    }
}
