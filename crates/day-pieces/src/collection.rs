// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

//! A native scroll viewport with Day-owned cell layout and reuse.
use crate::{Decorate, RowConn, RowSource, structure::in_row_scope};
pub use day_core::collection::{
    CollectionGrid, CollectionLayout, CollectionSections, Columns, SectionEntry, SectionIndex,
    collection_neighbor, grid_layout, section_layout,
};
use day_core::{
    collection::{CollectionCell, reuse_cells},
    *,
};
use day_reactive::{Scope, Signal, bind_always};
use day_spec::transfer::{Item, Offer, Operation, Representation, Target};
use day_spec::{Event, Point, Proposal, Rect, Size, kinds, props::ScrollProps};
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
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

/// Stable, disjoint namespaces for model items and supplementary cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SectionKey<K> {
    Header(usize),
    Item(K),
    Footer(usize),
}
/// Live item or supplementary slot. The position read by the view is
/// always local to its namespace.
pub type SectionSlot<K> = crate::ItemSlot<SectionEntry, SectionKey<K>>;

/// Build a sectioned snapshot from model indices. Each kind has its own
/// reuse pool. The item callback never receives supplementary positions.
pub fn sectioned_collection<K: Clone + std::hash::Hash + 'static>(
    sections: SectionIndex,
    key: impl Fn(usize) -> K + 'static,
    cell: impl Fn(SectionSlot<K>) -> AnyPiece + 'static,
    supplementary: impl Fn(SectionSlot<K>) -> AnyPiece + 'static,
) -> Collection<impl RowSource<Slot = SectionSlot<K>, Ref = SectionKey<K>>> {
    let count = sections.display_count();
    let map = sections.clone();
    let layout = sections.layout(|_| grid_layout(), 36., true, 24.);
    let mut view = collection(
        crate::indexed_items(
            move || count,
            move |i| map.entry(i).unwrap_or(SectionEntry::Item(i)),
            move |entry| match *entry {
                SectionEntry::Item(i) => SectionKey::Item(key(i)),
                SectionEntry::Header(i) => SectionKey::Header(i),
                SectionEntry::Footer(i) => SectionKey::Footer(i),
            },
        ),
        move |slot| {
            if matches!(slot.get(), SectionEntry::Item(_)) {
                cell(slot)
            } else {
                supplementary(slot)
            }
        },
    )
    .template(move |i| match sections.entry(i) {
        Some(SectionEntry::Header(_)) => 1,
        Some(SectionEntry::Footer(_)) => 2,
        _ => 0,
    });
    view.layout = layout;
    view
}

type Navigation = (Signal<Option<(usize, day_spec::Key)>>, Rc<dyn Fn(usize)>);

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
    duration: u32,
    margin: f64,
    report: Option<Signal<CollectionViewport>>,
    seek: Option<Signal<Option<CollectionTarget>>>,
    navigation: Option<Navigation>,
    activate: Option<Rc<dyn Fn(S::Ref)>>,
    select: Option<Rc<dyn Fn(S::Ref)>>,
    template: Rc<dyn Fn(usize) -> u64>,
    reorder: Option<Rc<dyn Fn(usize, usize)>>,
    movable: Rc<dyn Fn(usize) -> bool>,
    hover: Option<Signal<Option<usize>>>,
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
        duration: 0,
        margin: 0.5,
        report: None,
        seek: None,
        navigation: None,
        activate: None,
        select: None,
        template: Rc::new(|_| 0),
        reorder: None,
        movable: Rc::new(|_| true),
        hover: None,
    }
}

impl<S: RowSource> Collection<S> {
    pub fn layout(mut self, layout: impl CollectionLayout) -> Self {
        self.layout_source = None;
        self.layout = Box::new(layout);
        self
    }
    /// Route keyboard movement from a focusable host. Takes the current
    /// display position and key, then reveals and reports the destination.
    pub fn keyboard_navigation(
        mut self,
        commands: Signal<Option<(usize, day_spec::Key)>>,
        moved: impl Fn(usize) + 'static,
    ) -> Self {
        self.navigation = Some((commands, Rc::new(moved)));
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
    /// Animate retained cells when a reactive layout changes. Ordinary
    /// scrolling stays immediate. Reduced motion disables the transition.
    pub const fn animate_layout(mut self, milliseconds: u32) -> Self {
        self.duration = milliseconds;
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
    /// Enable native, same-collection drag reordering. The callback receives
    /// the source and final destination indices. Move the item in the model
    /// and publish a source revision. Pinned headings are never movable.
    pub fn on_reorder(mut self, move_item: impl Fn(usize, usize) + 'static) -> Self {
        self.reorder = Some(Rc::new(move_item));
        self
    }
    /// Restrict both drag origins and destinations. Checked again at drop.
    pub fn can_reorder(mut self, allow: impl Fn(usize) -> bool + 'static) -> Self {
        self.movable = Rc::new(allow);
        self
    }
    /// The current drop destination for styling the receiving cell.
    pub const fn reorder_hover(mut self, target: Signal<Option<usize>>) -> Self {
        self.hover = Some(target);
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

// A native drag carries an opaque session identifier only. Positions stay
// local to this pool. A new model revision invalidates an in-flight drag.
const REORDER_MIME: &str = "application/vnd.day.collection-reorder";

struct Reorder {
    active: Cell<Option<(u64, usize)>>,
    allow: Rc<dyn Fn(usize) -> bool>,
    commit: Rc<dyn Fn(usize, usize)>,
    hover: Option<Signal<Option<usize>>>,
}
impl Reorder {
    fn begin(&self, from: usize) -> Option<Offer> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static SERIAL: AtomicU64 = AtomicU64::new(1);
        if !(self.allow)(from) {
            return None;
        }
        let serial = SERIAL.fetch_add(1, Ordering::Relaxed);
        self.active.set(Some((serial, from)));
        Some(Offer {
            items: vec![Item::new(vec![Representation::new(
                REORDER_MIME,
                serial.to_le_bytes(),
            )])],
        })
    }
    fn accepts(&self, to: usize, local: bool) -> bool {
        local
            && self
                .active
                .get()
                .is_some_and(|(_, from)| from != to && (self.allow)(from) && (self.allow)(to))
    }
    fn target(self: &Rc<Self>, at: Rc<Cell<usize>>) -> Target {
        let policy = self.clone();
        let index = at.clone();
        let hover = self.hover;
        let over = at.clone();
        let leave = at.clone();
        let finish = self.clone();
        Target::new([REORDER_MIME])
            .accept(move |loc| {
                if policy.accepts(index.get(), loc.local) {
                    Operation::Copy
                } else {
                    Operation::None
                }
            })
            .on_enter(move |_| {
                if let Some(h) = hover {
                    h.set(Some(over.get()));
                }
            })
            .on_leave(move || {
                if let Some(h) = hover
                    && h.get_untracked() == Some(leave.get())
                {
                    h.set(None);
                }
            })
            .on_drop(move |drop| {
                let [item] = drop.items.as_slice() else {
                    return false;
                };
                let Some((serial, from)) = finish.active.get() else {
                    return false;
                };
                let to = at.get();
                if !finish.accepts(to, drop.local)
                    || item.get(REORDER_MIME) != Some(&serial.to_le_bytes()[..])
                {
                    return false;
                }
                finish.reset();
                (finish.commit)(from, to);
                true
            })
    }
    fn reset(&self) {
        self.active.take();
        if let Some(h) = self.hover {
            h.set_if_changed(None);
        }
    }
}

struct Panel {
    clock: frame::FrameClock,
    motion: RefCell<Option<frame::FrameHandle>>,
    pinned: Cell<Option<(RNode, Rect)>>,
    origin: Cell<Option<Point>>,
    horizontal: bool,
    viewport: Signal<Size>,
    extent: Cell<f64>,
    frames: RefCell<Vec<(RNode, Rect)>>,
}
/// Move surviving views in viewport coordinates. A change from five columns
/// to six can move the scroll origin by thousands of points in a long feed.
fn tween(from: Rect, to: Rect, progress: f64) -> Rect {
    let t = progress.clamp(0., 1.);
    let t = t * t * (3. - 2. * t);
    let mix = |a: f64, b: f64| a + (b - a) * t;
    Rect::new(
        mix(from.origin.x, to.origin.x),
        mix(from.origin.y, to.origin.y),
        mix(from.size.width, to.size.width),
        mix(from.size.height, to.size.height),
    )
}

impl Panel {
    fn transition(
        self: &Rc<Self>,
        node: RNode,
        before: &HashMap<RNode, Rect>,
        shift: f64,
        duration: u32,
    ) {
        let mut movements = Vec::new();
        for (index, (root, rect)) in self.frames.borrow_mut().iter_mut().enumerate() {
            let Some(start) = before.get(root) else {
                continue;
            };
            let mut from = *start;
            from.origin.y += shift;
            if from != *rect && !with_tree(|t| t.animate_reflow(*root, from, *rect, duration)) {
                movements.push((index, from, *rect));
                *rect = from;
            }
        }
        if movements.is_empty() {
            return;
        }
        let start = frame::now_secs();
        let panel = Rc::downgrade(self);
        self.motion.replace(Some(self.clock.subscribe(move |_| {
            use std::ops::ControlFlow;
            let Some(panel) = panel.upgrade() else {
                return ControlFlow::Break(());
            };
            let progress = (frame::now_secs() - start) * 1000. / f64::from(duration);
            let mut frames = panel.frames.borrow_mut();
            for &(i, from, to) in &movements {
                frames[i].1 = if progress >= 1. {
                    to
                } else {
                    tween(from, to, progress)
                };
            }
            drop(frames);
            with_tree(|t| t.mark_needs_measure(node));
            if progress >= 1. {
                panel.motion.take();
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        })));
    }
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
        if let Some(origin) = self.origin.take() {
            cx.set_scroll_origin(origin);
        }
        for &(root, rect) in self.frames.borrow().iter() {
            let rect = self
                .pinned
                .get()
                .filter(|(n, _)| *n == root)
                .map_or(rect, |(_, r)| r);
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
    reorder: Option<Rc<Reorder>>,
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
                let piece = if let Some(reorder) = &self.reorder {
                    let source = reorder.clone();
                    let current = index.clone();
                    AnyPiece::new(
                        piece
                            .drag_source(move |_| source.begin(current.get()))
                            .drop_target(reorder.target(index.clone())),
                    )
                } else {
                    piece
                };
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
                    if cell.token != token {
                        with_tree(|t| t.animate_reflow(cell.root, rect, rect, 0));
                    }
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
            clock: frame::FrameClock::current(),
            motion: RefCell::new(None),
            pinned: Cell::new(None),
            origin: Cell::new(None),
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
        let layout = Rc::new(RefCell::new(self.layout));
        let reorder = self.reorder.map(|commit| {
            let layout = layout.clone();
            let source = conn.clone();
            Rc::new(Reorder {
                active: Cell::new(None),
                commit,
                hover: self.hover,
                allow: Rc::new(move |i| {
                    i < source.len() && !layout.borrow().is_header(i) && (self.movable)(i)
                }),
            })
        });
        let tap = if self.activate.is_some() || self.select.is_some() {
            let source = conn.clone();
            let layout = layout.clone();
            Some(Rc::new(move |i| {
                if layout.borrow().is_header(i) {
                    return;
                }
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
            reorder,
            cells: Vec::new(),
        });
        let geometry = Signal::new(0_u64);
        if let Some(factory) = self.layout_source {
            let current = layout.clone();
            bind_always(factory, move |next| {
                current.replace(next);
                geometry.update(|v| *v += 1);
            });
        }
        let last = Cell::new((0, 0, Size::ZERO));
        let last_start = Cell::new(0.);
        let active = RefCell::new(Vec::<usize>::new());
        let resizing = Cell::new(false);
        let leading = Cell::new(None::<usize>);
        let at_end = Cell::new(false);
        let anchor = Cell::new(None::<(usize, u64, Option<S::Ref>, f64)>);
        let mut seek = self.seek;
        if let Some((commands, moved)) = self.navigation {
            let layout = layout.clone();
            let source = pool.borrow().conn.clone();
            let request = seek.unwrap_or_else(|| Signal::new(None));
            day_reactive::bind(
                move || commands.get(),
                move |cmd| {
                    if let Some((at, key)) = *cmd {
                        commands.set(None);
                        let size = viewport.get_untracked();
                        let key = if horizontal {
                            match key {
                                day_spec::Key::ArrowRight => day_spec::Key::ArrowDown,
                                day_spec::Key::ArrowLeft => day_spec::Key::ArrowUp,
                                day_spec::Key::ArrowDown => day_spec::Key::ArrowRight,
                                day_spec::Key::ArrowUp => day_spec::Key::ArrowLeft,
                                k => k,
                            }
                        } else {
                            key
                        };
                        let dest = collection_neighbor(
                            &**layout.borrow(),
                            at,
                            key,
                            source.len(),
                            size.width,
                            size.height,
                        );
                        if let Some(i) = dest {
                            moved(i);
                            request.set(Some(CollectionTarget::new(i)));
                        }
                    }
                },
            );
            seek = Some(request);
        }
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
                    if let Some(reorder) = &pool.reorder {
                        reorder.reset();
                    }
                    layout.prepare(count, w);
                    panel.extent.set(layout.extent(count, w));
                }
                let limit = (panel.extent.get() - size.height).max(0.);
                let rtl = horizontal
                    && with_tree(|t| t.node_direction(node)) == day_geometry::LayoutDirection::Rtl;
                let physical = |pos: f64| if rtl { limit - pos } else { pos };
                let mut start = physical(raw).clamp(0., limit);
                if changed {
                    leading.set(None);
                }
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
                        leading.set(Some(i));
                        start = if old_rev == rev && at_end.get() {
                            limit
                        } else {
                            (layout.frame(i, w).origin.y + delta).clamp(0., limit)
                        };
                    }
                }
                if let Some(cmd) = target
                    && count > 0
                {
                    if let Some(sig) = seek {
                        sig.set(None);
                    }
                    let i = cmd.index.min(count - 1);
                    let r = layout.frame(i, w);
                    let y = r.origin.y - layout.header_inset(i, w);
                    let end = r.origin.y + r.size.height - size.height;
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
                    panel.origin.set(Some(if horizontal {
                        Point::new(pos, 0.)
                    } else {
                        Point::new(0., pos)
                    }));
                    with_tree(|t| t.mark_needs_measure(node));
                }
                let pin = layout.pinned_header(start, w).filter(|(i, _)| *i < count);
                let top = pin.map_or(start, |(_, r)| start.max(r.origin.y + r.size.height));
                let mut visible = layout.indices(top..start + size.height, count, w);
                visible.retain(|&i| i < count);
                if let Some((i, _)) = pin
                    && !visible.contains(&i)
                {
                    visible.insert(0, i);
                }
                // Keep the same anchor across repeated zoom commands and
                // the scroller's acknowledgement. Rounding to the new row
                // start on every step would walk backwards through the data.
                at_end.set(limit > 0. && (start - limit).abs() <= 0.5);
                if target.is_some() || (!changed && (start - last_start.get()).abs() > 0.5) {
                    leading.set(None);
                }
                let first = visible
                    .iter()
                    .find(|&&i| Some(i) == leading.get())
                    .or_else(|| visible.iter().find(|&&i| !layout.is_header(i)))
                    .or_else(|| visible.first());
                leading.set(first.copied());
                anchor.set(first.map(|&i| {
                    let key = self.locate.as_ref().and_then(|_| pool.conn.select_ref(i));
                    (
                        i,
                        pool.conn.token_at(i),
                        key,
                        start - layout.frame(i, w).origin.y,
                    )
                }));
                // Do not populate a whole new overscan band or tear down
                // warm cells during a size animation. Keep nearby survivors
                // until the next scroll, even on the origin acknowledgement.
                let shift = start - last_start.replace(start);
                let animate =
                    old_rev == rev && old_geom != geom && self.duration > 0 && !reduce_motion_now();
                if changed || shift.abs() > 0.5 {
                    resizing.set(animate);
                }
                let extra = size.height * self.margin;
                let mut realized = layout.indices(
                    (start - extra).max(0.)..start + size.height + extra,
                    count,
                    w,
                );
                if resizing.get() {
                    let previous = active.borrow();
                    let old: HashSet<_> = previous.iter().copied().collect();
                    let needed: HashSet<_> = visible.iter().copied().collect();
                    let budget = realized.len().max(visible.len().saturating_mul(3));
                    realized.retain(|i| old.contains(i) || needed.contains(i));
                    let mut keep: HashSet<_> = realized.iter().copied().collect();
                    for &i in previous.iter() {
                        if realized.len() >= budget {
                            break;
                        }
                        if !keep.contains(&i) && i < count {
                            let r = layout.frame(i, w);
                            if r.origin.y < start + 3. * size.height
                                && r.origin.y + r.size.height > start - 2. * size.height
                            {
                                realized.push(i);
                                keep.insert(i);
                            }
                        }
                    }
                    realized.sort_unstable();
                }
                if let Some((i, _)) = pin
                    && !realized.contains(&i)
                {
                    realized.insert(0, i);
                }
                let mut seen = HashSet::new();
                realized.retain(|&i| i < count && seen.insert(i));
                let refresh = changed || *active.borrow() != realized;
                if refresh {
                    let requested: Vec<_> = realized
                        .iter()
                        .map(|&i| (i, (self.template)(i), layout.frame(i, w)))
                        .collect();
                    panel.motion.take();
                    // A recycled root can represent an unrelated item after
                    // reflow. Animate only items retained by this revision.
                    let before = animate.then(|| {
                        pool.cells
                            .iter()
                            .zip(panel.frames.borrow().iter())
                            .filter(|(cell, _)| seen.contains(&cell.value.index.get()))
                            .map(|(_, &frame)| frame)
                            .collect()
                    });
                    pool.sync(&requested, &panel, old_rev != rev);
                    if let Some(before) = before {
                        panel.transition(node, &before, shift, self.duration);
                    }
                    active.borrow_mut().clone_from(&realized);
                    if changed {
                        with_tree(|t| t.mark_needs_measure(node));
                    }
                }
                let pinned = pin.and_then(|(i, frame)| {
                    pool.cells
                        .iter()
                        .find(|cell| cell.value.index.get() == i)
                        .map(|c| (c.value.root, frame))
                });
                let old = panel.pinned.replace(pinned);
                if let Some((root, _)) = pinned
                    && (refresh || old.map(|p| p.0) != Some(root))
                {
                    let mut order: Vec<_> = pool
                        .cells
                        .iter()
                        .map(|c| c.value.root)
                        .filter(|n| *n != root)
                        .collect();
                    order.push(root);
                    with_tree(|t| t.reorder_children(node, order));
                }
                if old != pinned {
                    with_tree(|t| t.mark_needs_measure(node));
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

#[cfg(test)]
mod tests {
    use super::*;
    use day_spec::transfer::Location;
    #[test]
    fn reordering_requires_a_current_local_offer_and_editable_endpoints() {
        let moved = Rc::new(Cell::new(None));
        let result = moved.clone();
        let drag = Rc::new(Reorder {
            active: Cell::new(None),
            allow: Rc::new(|i| i > 0 && i < 10),
            commit: Rc::new(move |a, b| result.set(Some((a, b)))),
            hover: None,
        });
        let dest = Rc::new(Cell::new(3));
        let target = drag.target(dest.clone());
        let loc = |local| Location {
            position: Point::ZERO,
            types: vec![REORDER_MIME.into()],
            allowed: vec![Operation::Copy],
            local,
        };
        assert_eq!(drag.begin(0), None);
        let stale = drag.begin(2).unwrap();
        drag.reset();
        let fresh = drag.begin(1).unwrap();
        assert!(!target.deliver(loc(true), stale));
        assert!(!target.deliver(loc(false), fresh.clone()));
        dest.set(0);
        assert!(!target.deliver(loc(true), fresh.clone()));
        dest.set(7);
        assert!(target.deliver(loc(true), fresh.clone()));
        assert_eq!(moved.get(), Some((1, 7)));
        assert!(!target.deliver(loc(true), fresh));
    }
    #[test]
    fn animation_interpolates_position_and_size() {
        let a = Rect::new(10., 120., 40., 40.);
        let b = Rect::new(50., 20., 80., 80.);
        assert_eq!(tween(a, b, 0.), a);
        assert_eq!(tween(a, b, 0.5), Rect::new(30., 70., 60., 60.));
        assert_eq!(tween(a, b, 1.), b);
    }
}
