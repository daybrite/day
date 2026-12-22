// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

//! A native scroll viewport with Day-owned cell layout and reuse.
use crate::{Decorate, RowConn, RowSource, structure::in_row_scope};
pub use day_core::collection::{
    CollectionGrid, CollectionLayout, CollectionSections, Columns, grid_layout, section_layout,
};
use day_core::{
    collection::{CollectionCell, reuse_cells},
    *,
};
use day_reactive::{Scope, Signal, bind_always};
use day_spec::{Event, Point, Proposal, Rect, Size, kinds, props::ScrollProps};
use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
    rc::Rc,
};

/// A seek by position in the current result set. Consumed once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CollectionTarget {
    pub index: usize,
    pub align: day_spec::RowAlign,
}
impl CollectionTarget {
    #[must_use]
    pub const fn new(index: usize) -> Self {
        Self {
            index,
            align: day_spec::RowAlign::Nearest,
        }
    }
    #[must_use]
    pub const fn align(mut self, align: day_spec::RowAlign) -> Self {
        self.align = align;
        self
    }
}

/// Indices in display order. The realized set includes the prefetch margin.
#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub struct CollectionViewport {
    pub visible: Vec<usize>,
    pub realized: Vec<usize>,
    pub lanes: usize,
}

type Locator<K> = Rc<dyn Fn(&K) -> Option<usize>>;

/// A keyed, virtualized viewport. Each cell builder receives a live slot
/// exactly as in a list. Read the slot inside bindings and event handlers.
#[must_use]
pub struct Collection<S: RowSource> {
    source: S,
    build: Rc<dyn Fn(S::Slot) -> AnyPiece>,
    layout: Box<dyn CollectionLayout>,
    layout_source: Option<Box<dyn Fn() -> Box<dyn CollectionLayout>>>,
    locate: Option<Locator<S::Ref>>,
    horizontal: bool,
    margin: f64,
    report: Option<Signal<CollectionViewport>>,
    seek: Option<Signal<Option<CollectionTarget>>>,
    activate: Option<Rc<dyn Fn(S::Ref)>>,
    select: Option<Rc<dyn Fn(S::Ref)>>,
    template: Rc<dyn Fn(usize) -> u64>,
}

/// Show a keyed source in a native scroll view. Supply a layout or use
/// the default adaptive grid. The viewport needs a finite size.
pub fn collection<S: RowSource, P: Piece>(
    source: S,
    build: impl Fn(S::Slot) -> P + 'static,
) -> Collection<S> {
    Collection {
        source,
        build: Rc::new(move |slot| AnyPiece::new(build(slot))),
        layout: Box::new(grid_layout().columns(Columns::adaptive(144.))),
        layout_source: None,
        locate: None,
        horizontal: false,
        margin: 0.5,
        report: None,
        seek: None,
        activate: None,
        select: None,
        template: Rc::new(|_| 0),
    }
}

impl<S: RowSource> Collection<S> {
    pub fn layout(mut self, layout: impl CollectionLayout) -> Self {
        self.layout_source = None;
        self.layout = Box::new(layout);
        self
    }
    /// Switch layouts in place. Reactive reads in the factory invalidate
    /// geometry while preserving the top item, selection and live pool.
    pub fn layout_by(mut self, factory: impl Fn() -> Box<dyn CollectionLayout> + 'static) -> Self {
        self.layout_source = Some(Box::new(factory));
        self
    }
    /// Map an old key to its new position on a source revision. Supply an
    /// indexed lookup for large random-access sources that can reorder.
    pub fn locate(mut self, lookup: impl Fn(&S::Ref) -> Option<usize> + 'static) -> Self {
        self.locate = Some(Rc::new(lookup));
        self
    }
    pub const fn horizontal(mut self) -> Self {
        self.horizontal = true;
        self
    }
    /// Extra screens of cells to keep on each side, between zero and four.
    pub fn overscan(mut self, screens: f64) -> Self {
        self.margin = screens.clamp(0., 4.);
        self
    }
    /// Report the visible and preloaded indices whenever either set changes.
    pub const fn viewport(mut self, output: Signal<CollectionViewport>) -> Self {
        self.report = Some(output);
        self
    }
    pub const fn scroll_to_item(mut self, target: Signal<Option<CollectionTarget>>) -> Self {
        self.seek = Some(target);
        self
    }
    /// Separate reuse pools for different cell hierarchies.
    pub fn template(mut self, kind: impl Fn(usize) -> u64 + 'static) -> Self {
        self.template = Rc::new(kind);
        self
    }
    pub fn on_activate(mut self, f: impl Fn(S::Ref) + 'static) -> Self {
        self.activate = Some(Rc::new(f));
        self
    }
    /// Write the tapped item's identity. Bind cell styling to this same signal.
    pub fn selection(mut self, selected: Signal<Option<S::Ref>>) -> Self {
        self.select = Some(Rc::new(move |key| selected.set(Some(key))));
        self
    }
    /// Toggle membership when tapping an item.
    pub fn multi_selection(mut self, selected: Signal<Vec<S::Ref>>) -> Self
    where
        S::Ref: PartialEq,
    {
        self.select = Some(Rc::new(move |key| {
            selected.update(|keys| {
                if let Some(i) = keys.iter().position(|k| *k == key) {
                    keys.remove(i);
                } else {
                    keys.push(key);
                }
            });
        }));
        self
    }
}

struct Panel {
    horizontal: bool,
    viewport: Signal<Size>,
    extent: Cell<f64>,
    frames: RefCell<Vec<(RNode, Rect)>>,
}
impl Layout for Panel {
    fn measure(&self, _: &mut dyn LayoutOps, _: &[RNode], p: Proposal) -> Size {
        Size::new(p.width.unwrap_or(0.), p.height.unwrap_or(0.))
    }
    fn place(&self, cx: &mut dyn LayoutOps, _: &[RNode], bounds: Rect) {
        let size = bounds.size;
        let mut view = if self.horizontal {
            Size::new(size.height, size.width)
        } else {
            size
        };
        let length = self.extent.get().max(view.height);
        if length > view.height {
            view.width = (view.width - cx.scroll_bar_inset(!self.horizontal)).max(0.);
        }
        // A signal write queues binding work. Never mount a cell during layout.
        self.viewport.set_if_changed(view);
        cx.set_scroll_content(if self.horizontal {
            Size::new(length, view.width)
        } else {
            Size::new(view.width, length)
        });
        for &(root, rect) in self.frames.borrow().iter() {
            let r = if self.horizontal {
                Rect::new(
                    rect.origin.y,
                    rect.origin.x,
                    rect.size.height,
                    rect.size.width,
                )
            } else {
                rect
            };
            cx.measure_child(root, Proposal::new(Some(r.size.width), Some(r.size.height)));
            cx.place_child(root, r);
        }
    }
}

struct Mounted<T> {
    slot: T,
    root: RNode,
    scope: Scope,
    index: Rc<Cell<usize>>,
    token: u64,
}

struct Pool<S: RowSource> {
    conn: Rc<S::Conn>,
    node: RNode,
    owner: Scope,
    build: Rc<dyn Fn(S::Slot) -> AnyPiece>,
    tap: Option<Rc<dyn Fn(usize)>>,
    cells: Vec<CollectionCell<Mounted<S::Slot>>>,
}

impl<S: RowSource> Pool<S> {
    fn mount(&self, index: usize, token: u64) -> Option<Mounted<S::Slot>> {
        let scope = self.owner.enter(Scope::child);
        let Some(slot) = scope.enter(|| self.conn.slot_at(index)) else {
            scope.dispose();
            return None;
        };
        let index = Rc::new(Cell::new(index));
        let root = scope.enter(|| {
            in_row_scope(|| {
                let piece = (self.build)(slot);
                let mut cx = BuildCx::new(self.node);
                if let Some(tap) = self.tap.clone() {
                    let current = index.clone();
                    piece.on_tap(move || tap(current.get())).build(&mut cx)
                } else {
                    piece.build(&mut cx)
                }
            })
        });
        Some(Mounted {
            slot,
            root,
            scope,
            index,
            token,
        })
    }
    fn sync(&mut self, requested: &[(usize, u64, Rect)], panel: &Panel, changed: bool) {
        let keys: Vec<_> = requested
            .iter()
            .map(|&(i, kind, _)| (self.conn.token_at(i), kind))
            .collect();
        // A focused editor must finish with the old slot still bound.
        // Dispose it instead of transferring focus or edits to a new item.
        if let Some(focus) = focused_node() {
            let root = with_tree(|t| {
                let mut child = focus;
                while let Some(parent) = t.parent_of(child) {
                    if parent == self.node {
                        return Some(child);
                    }
                    child = parent;
                }
                None
            });
            if let Some(at) = self
                .cells
                .iter()
                .position(|c| Some(c.value.root) == root && !keys.contains(&(c.token, c.template)))
            {
                let cell = self.cells.remove(at).value;
                with_tree(|t| t.focus_node(focus, false));
                cell.scope.dispose();
                with_tree(|t| t.remove_subtree(cell.root));
            }
        }
        let (slots, release) = reuse_cells(std::mem::take(&mut self.cells), &keys);
        for cell in release {
            cell.scope.dispose();
            with_tree(|t| t.remove_subtree(cell.root));
        }
        let mut frames = Vec::with_capacity(keys.len());
        for ((slot, (token, template)), &(i, _, rect)) in slots.into_iter().zip(keys).zip(requested)
        {
            let value = if let Some(mut cell) = slot {
                if changed || cell.token != token || cell.index.get() != i {
                    cell.index.set(i);
                    cell.token = token;
                    self.conn.rebind(&cell.slot, i);
                }
                cell
            } else if let Some(cell) = self.mount(i, token) {
                cell
            } else {
                continue;
            };
            frames.push((value.root, rect));
            self.cells.push(CollectionCell {
                token,
                template,
                value,
            });
        }
        if changed || *panel.frames.borrow() != frames {
            panel.frames.replace(frames);
            with_tree(|t| t.mark_needs_measure(self.node));
        }
    }
}

impl<S: RowSource + 'static> Piece for Collection<S> {
    fn build(self, cx: &mut BuildCx) -> RNode {
        let horizontal = self.horizontal;
        let viewport = Signal::new(Size::ZERO);
        let offset = Signal::new(0.);
        let panel = Rc::new(Panel {
            horizontal,
            viewport,
            extent: Cell::new(0.),
            frames: RefCell::default(),
        });
        let node = cx.native(
            kinds::SCROLL,
            &ScrollProps {
                horizontal,
                track_offset: true,
                ..ScrollProps::default()
            },
            panel.clone(),
            Flex {
                grow_w: true,
                grow_h: true,
                ..Flex::default()
            },
            Boundary::Yes,
        );
        cx.on(node, move |event| {
            if let Event::ScrollChanged(p) = event {
                offset.set_if_changed(if horizontal { p.x } else { p.y });
            }
        });
        let conn = Rc::new(self.source.connect());
        let revision = Signal::new(0u64);
        let source = conn.clone();
        bind_always(
            move || source.refresh_count(),
            move |_| revision.update(|v| *v += 1),
        );
        let tap = if self.activate.is_some() || self.select.is_some() {
            let source = conn.clone();
            Some(Rc::new(move |i| {
                if let Some(f) = &self.select
                    && let Some(key) = source.select_ref(i)
                {
                    f(key);
                }
                if let Some(f) = &self.activate
                    && let Some(key) = source.select_ref(i)
                {
                    f(key);
                }
            }) as Rc<dyn Fn(usize)>)
        } else {
            None
        };
        let pool = RefCell::new(Pool::<S> {
            conn,
            node,
            owner: Scope::current(),
            build: self.build,
            tap,
            cells: Vec::new(),
        });
        let layout = Rc::new(RefCell::new(self.layout));
        let geometry = Signal::new(0_u64);
        if let Some(factory) = self.layout_source {
            let current = layout.clone();
            bind_always(factory, move |next| {
                current.replace(next);
                geometry.update(|v| *v += 1);
            });
        }
        let last = Cell::new((0, 0, Size::ZERO));
        let active = RefCell::new(Vec::new());
        let anchor = Cell::new(None::<(usize, u64, Option<S::Ref>, f64)>);
        let seek = self.seek;
        bind_always(
            move || {
                (
                    revision.get(),
                    geometry.get(),
                    viewport.get(),
                    offset.get(),
                    seek.and_then(Signal::get),
                )
            },
            move |(rev, geom, size, raw, target)| {
                if size.width <= 0. || size.height <= 0. || !with_tree(|t| t.node_exists(node)) {
                    return;
                }
                let mut pool = pool.borrow_mut();
                let count = pool.conn.len();
                let mut layout = layout.borrow_mut();
                let w = size.width;
                let (old_rev, old_geom, old_size) = last.replace((rev, geom, size));
                let changed = old_rev != rev || old_geom != geom || size != old_size;
                if changed {
                    layout.prepare(count, w);
                    panel.extent.set(layout.extent(count, w));
                }
                let limit = (panel.extent.get() - size.height).max(0.);
                let rtl = horizontal
                    && with_tree(|t| t.node_direction(node)) == day_geometry::LayoutDirection::Rtl;
                let physical = |pos: f64| if rtl { limit - pos } else { pos };
                let mut start = physical(raw).clamp(0., limit);
                if changed
                    && let Some((i, token, key, delta)) = anchor.take()
                    && count > 0
                {
                    let at = if old_rev == rev || (i < count && pool.conn.token_at(i) == token) {
                        Some(i)
                    } else if let (Some(find), Some(key)) = (&self.locate, key.as_ref()) {
                        find(key)
                    } else {
                        pool.conn.index_of_token(token)
                    };
                    if let Some(i) = at.filter(|&i| i < count) {
                        start = (layout.frame(i, w).origin.y + delta).clamp(0., limit);
                    }
                }
                if let Some(cmd) = target
                    && count > 0
                {
                    if let Some(sig) = seek {
                        sig.set(None);
                    }
                    let r = layout.frame(cmd.index.min(count - 1), w);
                    let y = r.origin.y;
                    let end = y + r.size.height - size.height;
                    start = match cmd.align {
                        day_spec::RowAlign::Start => y,
                        day_spec::RowAlign::Center => f64::midpoint(y, end),
                        day_spec::RowAlign::End => end,
                        day_spec::RowAlign::Nearest => start.clamp(end.min(y), y),
                    }
                    .clamp(0., limit);
                }
                if (target.is_some() || changed) && (physical(start) - raw).abs() > 0.01 {
                    let pos = physical(start);
                    offset.set_if_changed(pos);
                    day_core::task(async move {
                        day_core::sleep(0).await;
                        if offset.try_get() == Some(pos) && with_tree(|t| t.node_exists(node)) {
                            let p = if horizontal {
                                Point::new(pos, 0.)
                            } else {
                                Point::new(0., pos)
                            };
                            with_tree(|t| {
                                t.scroll_to_target(node, &ScrollTarget::Offset(p), false)
                            });
                        }
                    });
                }
                let mut visible = layout.indices(start..start + size.height, count, w);
                visible.retain(|&i| i < count);
                anchor.set(visible.first().map(|&i| {
                    let key = self.locate.as_ref().and_then(|_| pool.conn.select_ref(i));
                    (
                        i,
                        pool.conn.token_at(i),
                        key,
                        start - layout.frame(i, w).origin.y,
                    )
                }));
                let extra = size.height * self.margin;
                let mut realized = layout.indices(
                    (start - extra).max(0.)..start + size.height + extra,
                    count,
                    w,
                );
                let mut seen = HashSet::new();
                realized.retain(|&i| i < count && seen.insert(i));
                // Fractional scrolls usually leave the same cells mounted.
                if changed || *active.borrow() != realized {
                    let requested: Vec<_> = realized
                        .iter()
                        .map(|&i| (i, (self.template)(i), layout.frame(i, w)))
                        .collect();
                    pool.sync(&requested, &panel, old_rev != rev);
                    active.borrow_mut().clone_from(&realized);
                    if changed {
                        with_tree(|t| t.mark_needs_measure(node));
                    }
                }
                if let Some(report) = self.report {
                    report.set_if_changed(CollectionViewport {
                        visible,
                        realized,
                        lanes: layout.lanes(w),
                    });
                }
            },
        );
        node
    }
}
