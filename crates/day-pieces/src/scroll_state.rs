// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

//! Window-local scroll memory. One writer per state, owned above a remounting branch.
use day_core::*;
use day_reactive::{Scope, Signal};
use day_spec::{Point, Proposal, Rect, Size};
use std::{cell::Cell, rc::Rc};

#[derive(Clone, Copy, Default)]
struct Location {
    point: Option<Point>,
    row: Option<(u64, usize)>,
}

/// Scroll memory shared across successive presentations of one document.
/// Own one per independently scrolling viewport, above any adaptive switch.
#[derive(Clone, Copy)]
pub struct ScrollState {
    location: Signal<Location>,
    anchors: Signal<Vec<(String, f64)>>,
    start: Signal<bool>,
    end: Signal<bool>,
    backward: Signal<bool>,
}

impl Default for ScrollState {
    fn default() -> Self {
        Self {
            location: Signal::new(Location::default()),
            anchors: Signal::new(Vec::new()),
            start: Signal::new(true),
            end: Signal::new(false),
            backward: Signal::new(false),
        }
    }
}

impl ScrollState {
    /// Create memory at the logical start. Own it outside the view that may remount.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// At the logical start, including overscroll. Lists report at row granularity.
    #[must_use]
    pub fn at_start(self) -> bool {
        self.start.get()
    }
    /// No further content is available in the forward direction.
    #[must_use]
    pub fn at_end(self) -> bool {
        self.end.get()
    }
    /// Last reported movement was toward the start. Stays set at rest.
    #[must_use]
    pub fn backward(self) -> bool {
        self.backward.get()
    }
    /// Content offset, in points. A recycling list exposes its row instead.
    #[must_use]
    pub fn offset(self) -> Point {
        self.location.get().point.unwrap_or_default()
    }
    /// Index of the first visible item for a recycling list.
    #[must_use]
    pub fn first_row(self) -> Option<usize> {
        self.location.get().row.map(|p| p.1)
    }

    fn restore_row(self) -> Option<(u64, usize)> {
        self.location.get_untracked().row
    }
    fn rows(self, key: u64, first: usize, end: Option<f64>, direction: bool) {
        let prev = self.restore_row();
        if direction
            && let Some((old, at)) = prev
            && old != key
            && at != first
        {
            self.backward.set_if_changed(first < at);
        }
        if prev != Some((key, first)) {
            self.location.set(Location {
                row: Some((key, first)),
                ..Location::default()
            });
        }
        self.start.set_if_changed(first == 0);
        if let Some(d) = end {
            self.end.set_if_changed(d <= 0.5);
        }
    }

    // Only traverse the content on layout. A fling never walks the tree or copies IDs.
    fn reanchor(self, node: RNode, mut point: Point) -> Point {
        let next = with_tree(|tree| tree.scroll_anchors(node));
        let previous = self.anchors.get_untracked();
        if point.y > 0.
            && let Some((key, top)) = previous
                .iter()
                .filter(|(_, y)| *y <= point.y)
                .max_by(|a, b| a.1.total_cmp(&b.1))
            && let Some((_, new_top)) = next.iter().find(|(id, _)| id == key)
        {
            point.y += new_top - top;
        }
        self.anchors.set(next);
        point
    }

    fn moved(self, point: Point, bounds: Bounds, direction: bool) {
        let old = self.location.get_untracked().point;
        let point = bounds.clamp(point);
        let now = bounds.progress(point);
        if direction
            && let Some(before) = old.map(|p| bounds.progress(p))
            && (now - before).abs() > f64::EPSILON
        {
            self.backward.set_if_changed(now < before);
        }
        self.start.set_if_changed(now <= 0.5);
        self.end.set_if_changed(now >= bounds.limit - 0.5);
        if Some(point) != old {
            self.location.set(Location {
                point: Some(point),
                row: None,
            });
        }
    }
}

/// A replacement list may report the top before layout or queue that report
/// until after the seek. Neither report describes a new gesture.
#[derive(Clone, Copy)]
enum RowRestore {
    Waiting(Option<(usize, Option<f64>)>),
    Seeking(usize),
    Live,
}

pub(crate) struct RememberRows {
    state: ScrollState,
    phase: Cell<RowRestore>,
}

impl RememberRows {
    pub(crate) fn mount(
        state: ScrollState,
        node: RNode,
        rows: Rc<impl crate::RowConn>,
    ) -> Rc<Self> {
        let memory = Rc::new(Self {
            state,
            phase: Cell::new(RowRestore::Live),
        });
        if let Some((token, index)) = state.restore_row() {
            memory.phase.set(RowRestore::Waiting(None));
            let pending = memory.clone();
            let scope = Scope::current();
            day_core::task(async move {
                day_core::sleep(0).await;
                let RowRestore::Waiting(initial) = pending.phase.get() else {
                    return;
                };
                if !scope.is_alive() || rows.is_empty() {
                    pending.interrupt();
                    return;
                }
                let target = rows
                    .tokens_now()
                    .iter()
                    .position(|t| *t == token)
                    .unwrap_or(index.min(rows.len() - 1));
                pending.phase.set(RowRestore::Seeking(target));
                // A no-op or clamped seek may have no second report.
                if let Some((first, end)) = initial
                    && first < rows.len()
                    && (first == target || (first < target && end.is_some_and(|d| d <= 0.5)))
                {
                    pending.report(rows.token_at(first), first, end);
                }
                list_scroll_to_row(node, target, day_spec::RowAlign::Start, false);
            });
        }
        memory
    }

    pub(crate) fn restoring(&self) -> bool {
        !matches!(self.phase.get(), RowRestore::Live)
    }

    pub(crate) fn interrupt(&self) {
        self.phase.set(RowRestore::Live);
    }

    pub(crate) fn report(&self, key: u64, first: usize, end: Option<f64>) {
        match self.phase.get() {
            RowRestore::Waiting(_) => self.phase.set(RowRestore::Waiting(Some((first, end)))),
            RowRestore::Seeking(target) => {
                if first != 0 || target == 0 || end.is_some_and(|d| d <= 0.5) {
                    self.phase.set(RowRestore::Live);
                    self.state.rows(key, first, end, false);
                }
            }
            RowRestore::Live => self.state.rows(key, first, end, true),
        }
    }
}

#[derive(Clone, Copy)]
struct Bounds {
    horizontal: bool,
    rtl: bool,
    limit: f64,
}

impl Bounds {
    fn clamp(self, p: Point) -> Point {
        if self.horizontal {
            Point::new(p.x.clamp(0., self.limit), 0.)
        } else {
            Point::new(0., p.y.clamp(0., self.limit))
        }
    }
    fn progress(self, p: Point) -> f64 {
        if !self.horizontal {
            p.y
        } else if self.rtl {
            self.limit - p.x
        } else {
            p.x
        }
    }
}

/// Read geometry after the layout pass, when the native scroll range is valid.
/// Initial zero-offset callbacks from a replacement view must not erase the saved position.
pub(crate) struct RememberScroll {
    layout: ScrollLayout,
    state: ScrollState,
    bounds: Cell<Option<Bounds>>,
    queued: Cell<bool>,
    node: Cell<Option<RNode>>,
    scope: Scope,
    own: std::rc::Weak<Self>,
}

impl RememberScroll {
    pub(crate) fn new(layout: ScrollLayout, state: ScrollState) -> Rc<Self> {
        Rc::new_cyclic(|own| Self {
            layout,
            state,
            bounds: Cell::default(),
            queued: Cell::default(),
            node: Cell::default(),
            scope: Scope::current(),
            own: own.clone(),
        })
    }
    pub(crate) fn install(self: Rc<Self>, node: RNode, cx: &mut BuildCx) {
        self.node.set(Some(node));
        cx.on(node, move |ev| {
            if let day_spec::Event::ScrollChanged(at) = ev
                && let Some(bounds) = self.bounds.get()
            {
                self.state.moved(*at, bounds, true);
            }
        });
    }
    fn restore(&self) {
        self.queued.set(false);
        if !self.scope.is_alive() {
            return;
        }
        let Some(node) = self.node.get() else { return };
        let Some((view, content)) = with_tree(|t| t.scroll_extents(node)) else {
            return;
        };
        let horizontal = self.layout.axis == Axis::Horizontal;
        let (length, viewport) = if horizontal {
            (content.width, view.width)
        } else {
            (content.height, view.height)
        };
        if viewport <= 0. {
            return;
        }
        let bounds = Bounds {
            horizontal,
            rtl: horizontal
                && with_tree(|t| t.node_direction(node)) == day_geometry::LayoutDirection::Rtl,
            limit: (length - viewport).max(0.),
        };
        let before = self.bounds.replace(Some(bounds));
        // ScrollLayout opens at the physical right edge in RTL. Zero is a valid
        // saved offset there, distinct from a document that has never been seen.
        let initial = Point::new(if bounds.rtl { bounds.limit } else { 0. }, 0.);
        let saved = self.state.location.get_untracked().point.unwrap_or(initial);
        let position = bounds.clamp(if horizontal {
            saved
        } else {
            self.state.reanchor(node, saved)
        });
        // Some hosts echo scroll changes synchronously from scroll_to_target.
        self.state.moved(position, bounds, false);
        let current = if before.is_none() { initial } else { saved };
        if position != current {
            with_tree(|t| t.scroll_to_target(node, &ScrollTarget::Offset(position), false));
        }
    }
}

impl Layout for RememberScroll {
    fn measure(&self, cx: &mut dyn LayoutOps, children: &[RNode], p: Proposal) -> Size {
        self.layout.measure(cx, children, p)
    }
    fn place(&self, cx: &mut dyn LayoutOps, children: &[RNode], bounds: Rect) {
        self.layout.place(cx, children, bounds);
        if !self.queued.replace(true) {
            let weak = self.own.clone();
            day_core::task(async move {
                day_core::sleep(0).await;
                if let Some(layout) = weak.upgrade() {
                    layout.restore();
                }
            });
        }
    }
}
