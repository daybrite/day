// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

//! Data-driven structure pieces: `when` (conditional), `each` (keyed children from a fixed
//! sequence), `list` (a reactive, diffed collection), and the scoped `environment` context
//! (`with_environment` / `environment`).

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::hash::Hash;
use std::rc::Rc;

use day_core::*;
use day_reactive::{AnyBinding, Binding, Scope, Signal, watch};
use day_spec::props::*;

use crate::{Decorate, Decorated, IntoReactive, IntoText, MenuEntry, Reactive, TextSource};
use day_spec::{Event, Proposal, Rect, Size, kinds};

// ---------------------------------------------------------------------------
// Structure: when / each (§5.3–§5.4)
// ---------------------------------------------------------------------------

/// The tree's disclosure glyphs, drawn rather than typed: a text triangle takes whatever the
/// platform font has for it (an emoji-like block on one system, nothing at all on another).
/// Material Symbols' `chevron_right` and `expand_more` outlines, 24-unit grid, Apache-2.0.
const TREE_CHEVRON_CLOSED: &str = "M9.4 18 8 16.6 12.6 12 8 7.4 9.4 6l6 6z";
const TREE_CHEVRON_OPEN: &str = "M12 15.4 6 9.4 7.4 8l4.6 4.6L16.6 8 18 9.4z";

fn tree_chevron(path: &str) -> impl Piece + use<> {
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="{path}"/></svg>"#
    );
    crate::image(svg.into_bytes())
        .template()
        .decorative()
        .frame(20.0, 20.0)
}

/// Reactive conditional subtree. The anchor is a layout-transparent group; the active arm
/// lives in its own child scope, disposed on switch (§4.3).
///
/// A bare `when` builds nothing while the condition is false. Chain
/// [`otherwise`](When::otherwise) for the either/or case:
///
/// ```ignore
/// when(move || ok.get(), || label("Saved")).otherwise(|| label("Failed"))
/// ```
///
/// Prefer a binding to a flip when both arms are the same widget with different content:
/// `label(move || if ok.get() { "Saved" } else { "Failed" })` keeps one native label alive and
/// costs one setter call, where a `when` swap destroys and recreates native widgets.
pub fn when<P: Piece>(
    cond: impl Fn() -> bool + 'static,
    build_arm: impl Fn() -> P + 'static,
) -> When {
    When {
        cond: Rc::new(cond),
        then: Rc::new(move || AnyPiece::new(build_arm())),
        otherwise: None,
    }
}

/// A conditional subtree, optionally with an else arm. Built by [`when`].
#[must_use]
pub struct When {
    cond: Rc<dyn Fn() -> bool>,
    then: Rc<dyn Fn() -> AnyPiece>,
    otherwise: Option<Rc<dyn Fn() -> AnyPiece>>,
}

#[day_macros::builder(WhenBuilder)]
impl When {
    /// The arm built while the condition is false. Without it, false means "no subtree".
    ///
    /// The two arms need not return the same `Piece` type; each is erased to [`AnyPiece`] here.
    /// Exactly one arm is mounted at a time, in its own child scope, so flipping disposes the
    /// outgoing arm's signals, bindings, and handlers before the incoming arm builds (§4.3).
    pub fn otherwise<P: Piece>(mut self, build_arm: impl Fn() -> P + 'static) -> Self {
        self.otherwise = Some(Rc::new(move || AnyPiece::new(build_arm())));
        self
    }
}

impl Piece for When {
    fn build(self, cx: &mut BuildCx) -> RNode {
        let anchor = cx.layout_only(
            Rc::new(PassThrough),
            Flex {
                is_group: true,
                ..Default::default()
            },
            Boundary::No,
        );
        let state: Rc<RefCell<Option<Scope>>> = Rc::new(RefCell::new(None));
        // The scope this `when` is built in, captured here because `mount` below runs from a
        // reaction, and a reaction re-runs with no scope of its own, so `Scope::child()` there
        // would parent the incoming arm to the root scope. That misplaces the arm in two ways:
        // it is no longer owned by the subtree it visually belongs to, and an ambient value an
        // ancestor provided is no longer above it, so `environment`/`Ambient::ambient` inside a
        // re-mounted arm cannot see it (docs/state.md).
        let owner = Scope::current();
        let When {
            cond,
            then,
            otherwise,
        } = self;

        let mount = {
            let state = state.clone();
            move |on: bool| {
                // Same lifetime hazard as `each`'s sync, and the same answer; see the note there.
                if !with_tree(|t| t.node_exists(anchor)) {
                    return;
                }
                // Unmount whatever is up before building the incoming arm: with two arms, every
                // flip is a swap, and the outgoing scope must be disposed before its replacement
                // builds so a rebuilt arm never observes the old arm's still-live bindings.
                if let Some(scope) = state.borrow_mut().take() {
                    scope.dispose();
                    // Remove everything under the anchor.
                    while with_tree(|t| t.child_count(anchor)) > 0 {
                        let child = with_tree(|t| t.first_child(anchor));
                        match child {
                            Some(c) => with_tree(|t| t.remove_subtree(c)),
                            None => break,
                        }
                    }
                }
                let arm = if on { Some(&then) } else { otherwise.as_ref() };
                if let Some(arm) = arm {
                    let scope = owner.enter(Scope::child);
                    scope.enter(|| {
                        let mut cx = BuildCx::new(anchor);
                        let _ = arm().build(&mut cx);
                    });
                    *state.borrow_mut() = Some(scope);
                }
            }
        };

        let initial = {
            let cond = cond.clone();
            day_reactive::untrack(move || cond())
        };
        mount(initial);
        watch(
            move || cond(),
            move |now, old| {
                if Some(now) != old {
                    mount(*now);
                }
            },
        );
        anchor
    }
}

/// Build a row's pieces in a scope of their own, inside the scope that owns the row's slot.
///
/// Disposal runs children first, and a scope frees its signals before it runs its cleanups. A
/// row's teardown reaches back through the slot (a text field seals the edit in progress with
/// `Binding::write_teardown`, and a model slot resolves its row through its key signal), so
/// the slot has to outlive every cleanup the row registered. With the row one scope down, its
/// cleanups run while the slot's signals still stand.
pub(crate) fn in_row_scope<R>(build: impl FnOnce() -> R) -> R {
    Scope::child().enter(build)
}

/// A `Copy` handle to one keyed item's state: the unified `each`/`list` contract (§5.4).
pub struct ItemSlot<T: 'static, K: 'static> {
    sig: Signal<T>,
    key: Signal<K>,
}

impl<T: 'static, K: 'static> Clone for ItemSlot<T, K> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T: 'static, K: 'static> Copy for ItemSlot<T, K> {}

impl<T: Clone + 'static, K: Clone + 'static> ItemSlot<T, K> {
    /// Tracked whole-item read. **Read it inside a reactive closure**, e.g.
    /// `label(move || slot.get())`, not eagerly. A recycling [`list()`] rebinds one physical row to
    /// many items, and only bindings that read the slot reactively update on rebind; an eager
    /// `let name = slot.get()` freezes the row at its first item.
    #[must_use]
    pub fn get(self) -> T {
        self.sig.get()
    }
    /// Tracked read via a projection. Read it inside a reactive closure (see [`get`](Self::get)).
    pub fn with<R>(self, f: impl FnOnce(&T) -> R) -> R {
        self.sig.with(f)
    }
    /// Tracked field projection (equality-gating happens in the binding layer). Read it inside a
    /// reactive closure (see [`get`](Self::get)) so recycled rows update on rebind.
    pub fn field<V: Clone>(self, f: impl FnOnce(&T) -> V) -> V {
        self.sig.with(f)
    }
    /// Tracked identity read, so reactive ids and row actions follow cell recycling.
    /// Read inside a closure, just like [`get`](Self::get).
    #[must_use]
    pub fn key(self) -> K {
        self.key.get()
    }
}

// ---------------------------------------------------------------------------
// keyed / switch / load / adaptive: the structure idioms every app re-derived (§5.3)
// ---------------------------------------------------------------------------

/// A subtree keyed by a value: rebuilt when the key changes, left alone while it does not
/// (so focus and local state survive), nothing while it is `None`.
///
/// ```ignore
/// keyed(move || scene.selected.get(), |id| editor(id))
/// ```
///
/// `key` is one tracked read, compared with `PartialEq` on every change. The outgoing subtree's
/// scope is disposed before the incoming one builds, which aborts its pending tasks and
/// subscriptions, exactly as [`when`] does. This is what `each` over a one-item list stood in
/// for; for an either/or on a `bool`, [`when`] reads better.
pub fn keyed<K, P>(
    key: impl Fn() -> Option<K> + 'static,
    build: impl Fn(&K) -> P + 'static,
) -> Keyed<K>
where
    K: PartialEq + Clone + 'static,
    P: Piece,
{
    Keyed {
        key: Rc::new(key),
        build: Rc::new(move |k| AnyPiece::new(build(k))),
    }
}

/// One tracked read, one arm (docs/state.md): a subtree per value of `selector`, rebuilt when
/// the value changes. The arm closure usually matches, so its arms erase with `.any()`:
///
/// ```ignore
/// switch(move || tab.get(), |t| match t {
///     Tab::Body => body_pane().any(),
///     Tab::Headers => headers_pane().any(),
/// })
/// ```
///
/// Revisiting a value builds its arm afresh; inactive arms are not kept alive. State that must
/// survive a switch belongs in the model, not the subtree. Replaces runs of sibling
/// `when(move || tab.get() == …, …)`.
pub fn switch<K, P>(selector: impl Fn() -> K + 'static, arm: impl Fn(&K) -> P + 'static) -> Keyed<K>
where
    K: PartialEq + Clone + 'static,
    P: Piece,
{
    keyed(move || Some(selector()), arm)
}

/// The piece [`keyed`] and [`switch`] build: an anchor whose single child subtree follows a key.
pub struct Keyed<K: 'static> {
    key: Rc<dyn Fn() -> Option<K>>,
    build: Rc<dyn Fn(&K) -> AnyPiece>,
}

impl<K: PartialEq + Clone + 'static> Piece for Keyed<K> {
    fn build(self, cx: &mut BuildCx) -> RNode {
        let anchor = cx.layout_only(
            Rc::new(PassThrough),
            Flex {
                is_group: true,
                ..Default::default()
            },
            Boundary::No,
        );
        // Captured for the same reason `When::build` captures it: the watch below runs with no
        // scope of its own, and the incoming subtree must be owned by this piece's subtree and
        // see its ambient values (docs/state.md).
        let owner = Scope::current();
        let Keyed { key, build } = self;
        let live: Rc<RefCell<Option<Scope>>> = Rc::new(RefCell::new(None));
        let mount = {
            let live = live.clone();
            move |k: &Option<K>| {
                if !with_tree(|t| t.node_exists(anchor)) {
                    return;
                }
                // The outgoing subtree first, so a rebuilt arm never observes the old arm's
                // still-live bindings.
                if let Some(scope) = live.borrow_mut().take() {
                    scope.dispose();
                    while with_tree(|t| t.child_count(anchor)) > 0 {
                        match with_tree(|t| t.first_child(anchor)) {
                            Some(c) => with_tree(|t| t.remove_subtree(c)),
                            None => break,
                        }
                    }
                }
                if let Some(k) = k {
                    let scope = owner.enter(Scope::child);
                    scope.enter(|| {
                        let mut cx = BuildCx::new(anchor);
                        let _ = build(k).build(&mut cx);
                    });
                    *live.borrow_mut() = Some(scope);
                }
            }
        };
        let initial = {
            let key = key.clone();
            day_reactive::untrack(move || key())
        };
        mount(&initial);
        // `watch` compares with `PartialEq`: an unchanged key never reaches `mount`.
        watch(
            move || key(),
            move |now, old| {
                if Some(now) != old {
                    mount(now);
                }
            },
        );
        anchor
    }
}

/// Where [`load`] reads state: [`AsyncData`](day_reactive::AsyncData), a
/// `Signal<LoadState<T, E>>`, or a closure. The marker disambiguates implementations.
pub trait LoadSource<T: 'static, E: 'static, M>: 'static {
    fn into_load_reader(self) -> Rc<dyn Fn() -> day_reactive::LoadState<T, E>>;
}

/// Marker for [`AsyncData`](day_reactive::AsyncData).
pub struct AsyncDataMark;

impl<T: 'static, E: 'static> LoadSource<T, E, AsyncDataMark> for day_reactive::AsyncData<T, E> {
    fn into_load_reader(self) -> Rc<dyn Fn() -> day_reactive::LoadState<T, E>> {
        Rc::new(move || self.state())
    }
}
impl<T: 'static, E: 'static> LoadSource<T, E, crate::SignalMark>
    for Signal<day_reactive::LoadState<T, E>>
{
    fn into_load_reader(self) -> Rc<dyn Fn() -> day_reactive::LoadState<T, E>> {
        Rc::new(move || self.get())
    }
}
impl<T: 'static, E: 'static, F: Fn() -> day_reactive::LoadState<T, E> + 'static>
    LoadSource<T, E, crate::FnMark> for F
{
    fn into_load_reader(self) -> Rc<dyn Fn() -> day_reactive::LoadState<T, E>> {
        Rc::new(self)
    }
}

/// A ready arm's data. Reads follow new values without rebuilding the arm and retain the
/// last value while it unmounts. Clone this handle into bindings; it is not `Copy`.
pub struct Loaded<T: 'static> {
    source: Rc<dyn Fn() -> Option<Rc<T>>>,
    last: Rc<RefCell<Rc<T>>>,
}
impl<T: 'static> Clone for Loaded<T> {
    fn clone(&self) -> Self {
        Self {
            source: self.source.clone(),
            last: self.last.clone(),
        }
    }
}
impl<T: 'static> Loaded<T> {
    /// Clone the current value (tracked).
    pub fn get(&self) -> T
    where
        T: Clone,
    {
        self.with(Clone::clone)
    }
    /// Borrow the current value (tracked), without copying the value or holding a mutable
    /// borrow during the callback.
    pub fn with<R>(&self, read: impl FnOnce(&T) -> R) -> R {
        if let Some(value) = (self.source)() {
            *self.last.borrow_mut() = value;
        }
        let value = self.last.borrow().clone();
        read(&value)
    }
}

/// Show asynchronously loaded data. The content stays mounted during refresh and refresh
/// failure; its bindings receive subsequent values. Loading and failed placeholders apply
/// only when no value exists. Read the async data's `refreshing()` and `with_error()` in
/// adjacent pieces to present refresh progress and failures. Use
/// [`LoadPiece::replace_on_refresh`] for a screen that deliberately replaces its content.
pub fn load<T: 'static, E: 'static, P: Piece, M>(
    source: impl LoadSource<T, E, M>,
    ready: impl Fn(Loaded<T>) -> P + 'static,
) -> LoadPiece<T, E> {
    LoadPiece {
        source: source.into_load_reader(),
        ready: Rc::new(move |v| AnyPiece::new(ready(v))),
        loading: None,
        failed: None,
        replace: false,
    }
}

/// The piece [`load`] builds.
#[must_use]
pub struct LoadPiece<T: 'static, E: 'static> {
    source: Rc<dyn Fn() -> day_reactive::LoadState<T, E>>,
    ready: Rc<dyn Fn(Loaded<T>) -> AnyPiece>,
    loading: Option<Rc<dyn Fn() -> AnyPiece>>,
    failed: Option<FailedArm<E>>,
    replace: bool,
}
type FailedArm<E> = Rc<dyn Fn(&E) -> AnyPiece>;
impl<T: 'static, E: 'static> LoadPiece<T, E> {
    /// The placeholder while loading without data. Idle shows no subtree.
    pub fn loading<P: Piece>(mut self, build: impl Fn() -> P + 'static) -> Self {
        self.loading = Some(Rc::new(move || AnyPiece::new(build())));
        self
    }
    /// The placeholder after an initial failure, given its typed error.
    pub fn failed<P: Piece>(mut self, build: impl Fn(&E) -> P + 'static) -> Self {
        self.failed = Some(Rc::new(move |e| AnyPiece::new(build(e))));
        self
    }
    /// Replace content with the loading/error placeholders even when previous data exists.
    pub fn replace_on_refresh(mut self) -> Self {
        self.replace = true;
        self
    }
}

enum LoadArm<E> {
    Idle,
    Loading,
    Ready,
    Failed(Rc<E>),
}
impl<E> Clone for LoadArm<E> {
    fn clone(&self) -> Self {
        match self {
            Self::Idle => Self::Idle,
            Self::Loading => Self::Loading,
            Self::Ready => Self::Ready,
            Self::Failed(e) => Self::Failed(e.clone()),
        }
    }
}
impl<E> PartialEq for LoadArm<E> {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Idle, Self::Idle)
            | (Self::Loading, Self::Loading)
            | (Self::Ready, Self::Ready) => true,
            (Self::Failed(a), Self::Failed(b)) => Rc::ptr_eq(a, b),
            _ => false,
        }
    }
}
impl<T: 'static, E: 'static> Piece for LoadPiece<T, E> {
    fn build(self, cx: &mut BuildCx) -> RNode {
        let Self {
            source,
            ready,
            loading,
            failed,
            replace,
        } = self;
        let arm_source = source.clone();
        keyed(
            move || {
                let state = arm_source();
                Some(if !replace && state.value().is_some() {
                    LoadArm::Ready
                } else {
                    match state {
                        day_reactive::LoadState::Idle => LoadArm::Idle,
                        day_reactive::LoadState::Loading
                        | day_reactive::LoadState::Refreshing(_) => LoadArm::Loading,
                        day_reactive::LoadState::Ready(_) => LoadArm::Ready,
                        day_reactive::LoadState::Failed { error, .. } => LoadArm::Failed(error),
                    }
                })
            },
            move |arm| match arm {
                LoadArm::Idle => None,
                LoadArm::Loading => loading.as_ref().map(|f| f()),
                LoadArm::Failed(error) => failed.as_ref().map(|f| f(error)),
                LoadArm::Ready => day_reactive::untrack(|| source())
                    .shared_value()
                    .map(|value| {
                        let source = source.clone();
                        ready(Loaded {
                            source: Rc::new(move || source().shared_value().cloned()),
                            last: Rc::new(RefCell::new(value.clone())),
                        })
                    }),
            },
        )
        .build(cx)
    }
}

/// A stack that is a row on a regular width and a column on a compact one, re-laid out (never
/// rebuilt) as the window crosses the breakpoint, so its children keep their state. The
/// shape a label-plus-control-plus-result line wants, where wrapping members independently
/// would tear apart what reads as one sentence.
///
/// ```ignore
/// adaptive((label(t), slider(v), label(move || v.get().to_string()))).spacing(Space::S)
/// ```
///
/// Stacked, the children align leading: they read as a control and the line it produced, and
/// a centered member floats away from what it belongs to. `at` (default
/// [`WidthClass::Compact`](day_spec::WidthClass::Compact)) is the widest class that stacks.
pub fn adaptive<C: PieceSeq>(children: C) -> Adaptive<C> {
    Adaptive {
        children,
        spacing: None,
        at: day_spec::WidthClass::Compact,
        align: CrossAlign::Center,
    }
}

/// The piece [`adaptive`] builds.
#[must_use]
pub struct Adaptive<C: PieceSeq> {
    children: C,
    spacing: Option<f64>,
    at: day_spec::WidthClass,
    align: CrossAlign,
}

#[day_macros::builder(AdaptiveBuilder)]
impl<C: PieceSeq> Adaptive<C> {
    /// The gap between children, in either arrangement: a [`Space`](crate::Space) step or points.
    pub fn spacing(mut self, s: impl Into<f64>) -> Self {
        self.spacing = Some(s.into());
        self
    }
    /// The widest [`WidthClass`](day_spec::WidthClass) at which the children stack.
    pub fn stack_at(mut self, at: day_spec::WidthClass) -> Self {
        self.at = at;
        self
    }
    /// The cross-axis alignment while the children sit in a row (default centered, as a
    /// [`row`](crate::row)); stacked, they always align leading.
    pub fn align(mut self, a: crate::VAlign) -> Self {
        self.align = match a {
            crate::VAlign::Top => CrossAlign::Leading,
            crate::VAlign::Center => CrossAlign::Center,
            crate::VAlign::Bottom => CrossAlign::Trailing,
            crate::VAlign::FirstBaseline => CrossAlign::FirstBaseline,
        };
        self
    }
}

/// The adaptive stack's layout: a [`StackLayout`] whose axis is a cell the size-class watch
/// flips, so a crossing is a relayout of the same nodes.
struct AdaptiveLayout {
    axis: std::cell::Cell<Axis>,
    spacing: Option<f64>,
    row_align: CrossAlign,
}

impl AdaptiveLayout {
    fn stack(&self) -> StackLayout {
        let axis = self.axis.get();
        StackLayout {
            axis,
            spacing: self.spacing,
            align: match axis {
                Axis::Vertical => CrossAlign::Leading,
                Axis::Horizontal => self.row_align,
            },
        }
    }
}

impl Layout for AdaptiveLayout {
    fn measure(&self, cx: &mut dyn LayoutOps, children: &[RNode], p: Proposal) -> Size {
        self.stack().measure(cx, children, p)
    }
    fn place(&self, cx: &mut dyn LayoutOps, children: &[RNode], bounds: Rect) {
        self.stack().place(cx, children, bounds);
    }
    fn baseline(&self, cx: &mut dyn LayoutOps, children: &[RNode], size: Size) -> Option<f64> {
        self.stack().baseline(cx, children, size)
    }
}

impl<C: PieceSeq> Piece for Adaptive<C> {
    fn build(self, cx: &mut BuildCx) -> RNode {
        let at = self.at;
        let stacked = move || size_class().is_some_and(|c| c.width <= at);
        let layout = Rc::new(AdaptiveLayout {
            axis: std::cell::Cell::new(if day_reactive::untrack(stacked) {
                Axis::Vertical
            } else {
                Axis::Horizontal
            }),
            spacing: self.spacing,
            row_align: self.align,
        });
        let node = cx.native(
            kinds::CONTAINER,
            &ContainerProps::default(),
            layout.clone(),
            Flex::default(),
            Boundary::No,
        );
        cx.under(node, |cx| self.children.build_each(cx));
        // Crossing the breakpoint flips the axis and re-lays the same children out.
        watch(stacked, move |now: &bool, _| {
            layout.axis.set(if *now {
                Axis::Vertical
            } else {
                Axis::Horizontal
            });
            day_core::invalidate_size(node);
        });
        node
    }
}

// ---------------------------------------------------------------------------
// Row sources: where `each` and `list` get their rows (§5.4, docs/list.md)
// ---------------------------------------------------------------------------

/// Where a collection's rows come from. [`each`]`(source, row)` and [`list()`]`(source, row)`
/// accept anything implementing this: plain data via [`items`]`(closure, key_of)`, or (with
/// the `model` feature) a day-model store directly (collection order) or
/// `store.rows(projection)` (a tracked display projection of key ids).
pub trait RowSource {
    /// What a row builder receives.
    type Slot: Copy + 'static;
    /// What selection callbacks hand the app.
    type Ref: 'static;
    type Conn: RowConn<Slot = Self::Slot, Ref = Self::Ref>;
    fn connect(self) -> Self::Conn;
}

/// One collection's live connection to its data, held for the life of the `each`/`list` that
/// [`RowSource::connect`]ed it.
pub trait RowConn: 'static {
    type Slot: Copy + 'static;
    type Ref: 'static;

    /// Refresh the snapshot and return the display rows as identity tokens. A tracked read: the
    /// enclosing watch re-runs exactly when something this read depends on changes; for a
    /// store source that is the collection's shape (or the projection's own reads), never the
    /// fields a row merely displays.
    fn refresh(&self) -> Vec<u64>;
    /// Track a collection revision without requiring a snapshot of every key.
    fn refresh_count(&self) -> usize {
        self.refresh().len()
    }
    /// Row count of the current snapshot (no tracking).
    fn len(&self) -> usize;
    fn is_empty(&self) -> bool {
        self.len() == 0
    }
    /// Identity token of row `index` in the current snapshot.
    fn token_at(&self, index: usize) -> u64;
    /// Resolve a viewport anchor across snapshot changes. A random-access
    /// source can decline this lookup to avoid materializing every key.
    fn index_of_token(&self, token: u64) -> Option<usize> {
        (0..self.len()).find(|&i| self.token_at(i) == token)
    }
    /// The current tokens, no refresh and no tracking; the reorder/delete echo compares these.
    fn tokens_now(&self) -> Vec<u64>;
    /// A fresh slot for row `index` (`None` on a stale mid-animation pull). Call inside the
    /// row's scope: plain-data slots allocate their signals here.
    fn slot_at(&self, index: usize) -> Option<Self::Slot>;
    /// Point an existing slot at row `index`: the recycle write.
    fn rebind(&self, slot: &Self::Slot, index: usize);
    /// The selection currency for row `index`.
    fn select_ref(&self, index: usize) -> Option<Self::Ref>;
    /// Whether row values reach existing rows only through reload→rebind. Plain-data rows say
    /// true (their slots hold copies); store rows say false (values flow through the store's
    /// per-field notifications), which lets `list` skip the native reload entirely when the
    /// row set is unchanged.
    fn values_flow_by_reload(&self) -> bool;
    /// What changed since the last refresh, if the source can say precisely: sequential
    /// row deltas a host can animate. `None` means unknown: the list reloads, which is
    /// always correct. Only sources that maintain their set incrementally (a live query)
    /// answer `Some`.
    fn take_row_events(&self) -> Option<Vec<day_spec::props::RowDelta>> {
        None
    }
    /// Rotate the snapshot for a committed native move (display indices).
    fn commit_move(&self, from: usize, to: usize);
    /// Drop a row from the snapshot for a committed native delete.
    fn commit_delete(&self, index: usize);
}

/// A random-access source. The count closure also tracks the revision of
/// the underlying data. Lookups must be cheap, synchronous and consistent
/// until that revision changes. Collections request only nearby items.
pub fn indexed_items<T: Clone + 'static, K: Clone + Hash + 'static>(
    count: impl Fn() -> usize + 'static,
    at: impl Fn(usize) -> T + 'static,
    key: impl Fn(&T) -> K + 'static,
) -> impl RowSource<Slot = ItemSlot<T, K>, Ref = K> {
    Indexed {
        count: Box::new(count),
        at: Box::new(at),
        key: Box::new(key),
        len: Cell::new(0),
    }
}

struct Indexed<T, K> {
    count: Box<dyn Fn() -> usize>,
    at: Box<dyn Fn(usize) -> T>,
    key: Box<dyn Fn(&T) -> K>,
    len: Cell<usize>,
}
impl<T: Clone + 'static, K: Clone + Hash + 'static> RowSource for Indexed<T, K> {
    type Slot = ItemSlot<T, K>;
    type Ref = K;
    type Conn = Self;
    fn connect(self) -> Self {
        self
    }
}
impl<T: Clone + 'static, K: Clone + Hash + 'static> RowConn for Indexed<T, K> {
    type Slot = ItemSlot<T, K>;
    type Ref = K;
    fn refresh(&self) -> Vec<u64> {
        self.refresh_count();
        self.tokens_now()
    }
    fn refresh_count(&self) -> usize {
        self.len.set((self.count)());
        self.len.get()
    }
    fn len(&self) -> usize {
        self.len.get()
    }
    fn token_at(&self, i: usize) -> u64 {
        key_token(&(self.key)(&(self.at)(i)))
    }
    fn index_of_token(&self, _: u64) -> Option<usize> {
        None
    }
    fn tokens_now(&self) -> Vec<u64> {
        (0..self.len()).map(|i| self.token_at(i)).collect()
    }
    fn slot_at(&self, i: usize) -> Option<Self::Slot> {
        if i >= self.len() {
            return None;
        }
        let v = (self.at)(i);
        Some(ItemSlot {
            key: Signal::new((self.key)(&v)),
            sig: Signal::new(v),
        })
    }
    fn rebind(&self, slot: &Self::Slot, i: usize) {
        let v = (self.at)(i);
        slot.key.set((self.key)(&v));
        slot.sig.set(v);
    }
    fn select_ref(&self, i: usize) -> Option<K> {
        (i < self.len()).then(|| (self.key)(&(self.at)(i)))
    }
    fn values_flow_by_reload(&self) -> bool {
        true
    }
    fn commit_move(&self, _: usize, _: usize) {}
    fn commit_delete(&self, _: usize) {}
}

/// Plain-data rows: an items closure plus a key function, as in
/// `list(items(model::ordered, |i: &Item| i.id), row_view)`.
pub fn items<T, K>(
    f: impl Fn() -> Vec<T> + 'static,
    key_of: impl Fn(&T) -> K + 'static,
) -> Items<T, K>
where
    T: Clone + 'static,
    K: Clone + Hash + 'static,
{
    Items {
        f: Rc::new(f),
        key_of: Rc::new(key_of),
    }
}

/// The plain-data [`RowSource`] built by [`items`].
pub struct Items<T: 'static, K: 'static> {
    f: Rc<dyn Fn() -> Vec<T>>,
    key_of: Rc<dyn Fn(&T) -> K>,
}

impl<T: Clone + 'static, K: Clone + Hash + 'static> RowSource for Items<T, K> {
    type Slot = ItemSlot<T, K>;
    type Ref = K;
    type Conn = ItemsConn<T, K>;
    fn connect(self) -> ItemsConn<T, K> {
        ItemsConn {
            f: self.f,
            key_of: self.key_of,
            snapshot: RefCell::new(Vec::new()),
            tokens: RefCell::new(Vec::new()),
        }
    }
}

/// [`Items`]' connection: the current data snapshot the slots read from.
pub struct ItemsConn<T: 'static, K: 'static> {
    f: Rc<dyn Fn() -> Vec<T>>,
    key_of: Rc<dyn Fn(&T) -> K>,
    snapshot: RefCell<Vec<T>>,
    tokens: RefCell<Vec<u64>>,
}

impl<T: Clone + 'static, K: Clone + Hash + 'static> RowConn for ItemsConn<T, K> {
    type Slot = ItemSlot<T, K>;
    type Ref = K;

    fn refresh(&self) -> Vec<u64> {
        let its = (self.f)();
        let toks: Vec<u64> = its.iter().map(|t| key_token(&(self.key_of)(t))).collect();
        *self.snapshot.borrow_mut() = its;
        (*self.tokens.borrow_mut()).clone_from(&toks);
        toks
    }
    fn len(&self) -> usize {
        self.snapshot.borrow().len()
    }
    fn token_at(&self, index: usize) -> u64 {
        self.tokens.borrow().get(index).copied().unwrap_or(0)
    }
    fn tokens_now(&self) -> Vec<u64> {
        self.tokens.borrow().clone()
    }
    fn slot_at(&self, index: usize) -> Option<ItemSlot<T, K>> {
        let item = self.snapshot.borrow().get(index).cloned()?;
        let key = (self.key_of)(&item);
        Some(ItemSlot {
            sig: Signal::new(item),
            key: Signal::new(key),
        })
    }
    fn rebind(&self, slot: &ItemSlot<T, K>, index: usize) {
        let Some(item) = self.snapshot.borrow().get(index).cloned() else {
            return; // stale recycle index: skip, the next bind corrects it
        };
        slot.key.set((self.key_of)(&item));
        slot.sig.set(item);
    }
    fn select_ref(&self, index: usize) -> Option<K> {
        self.snapshot.borrow().get(index).map(|t| (self.key_of)(t))
    }
    fn values_flow_by_reload(&self) -> bool {
        true
    }
    fn commit_move(&self, from: usize, to: usize) {
        let mut snap = self.snapshot.borrow_mut();
        let mut toks = self.tokens.borrow_mut();
        if from >= snap.len() || to >= snap.len() {
            return;
        }
        let item = snap.remove(from);
        snap.insert(to, item);
        let tok = toks.remove(from);
        toks.insert(to, tok);
    }
    fn commit_delete(&self, index: usize) {
        let mut snap = self.snapshot.borrow_mut();
        let mut toks = self.tokens.borrow_mut();
        if index >= snap.len() {
            return;
        }
        snap.remove(index);
        toks.remove(index);
    }
}

struct EachRow<S: 'static> {
    token: u64,
    slot: S,
    scope: Scope,
    root: RNode,
}

/// Reactive keyed collection (§5.4): keyed diff, per-key child scopes, slot rebinds for
/// surviving rows, debug key-uniqueness assertion. Takes any [`RowSource`].
///
/// # Panics
///
/// In debug builds, panics when two rows of one update share a key.
pub fn each<S, P>(source: S, build_row: impl Fn(S::Slot) -> P + 'static) -> impl Piece
where
    S: RowSource + 'static,
    P: Piece,
{
    piece_fn(move |cx| {
        let anchor = cx.layout_only(
            Rc::new(PassThrough),
            Flex {
                is_group: true,
                ..Default::default()
            },
            Boundary::No,
        );
        // The scope this `each` is built in. `sync` below runs from a reaction, where
        // `Scope::child()` would parent a new row to the root scope instead of to this piece;
        // see the same capture in `When::build` for why that matters (docs/state.md).
        let owner = Scope::current();
        let conn = Rc::new(source.connect());
        let rows: Rc<RefCell<Vec<EachRow<S::Slot>>>> = Rc::new(RefCell::new(Vec::new()));
        let build_row = Rc::new(build_row);

        let sync = {
            let rows = rows.clone();
            let conn = conn.clone();
            let build_row = build_row.clone();
            move |tokens: &Vec<u64>| {
                // The reaction driving this closure can outlive the subtree it builds into: a
                // page swapped out of a nav, a `when` arm closed above us, and the anchor is gone
                // while the reaction is still subscribed. Building into a removed parent panics in
                // `Tree::attach`, and that panic is contained at the native event boundary, which
                // abandons the rest of the drain, so every reaction queued behind it is skipped
                // and the UI stops updating until something rebuilds it. An anchor that is no
                // longer in the tree has nothing to sync, so leave quietly.
                if !with_tree(|t| t.node_exists(anchor)) {
                    return;
                }
                if cfg!(debug_assertions) {
                    let mut seen = HashSet::new();
                    for k in tokens {
                        assert!(seen.insert(*k), "day: duplicate key in `each` diff");
                    }
                }
                let mut old = std::mem::take(&mut *rows.borrow_mut());
                let mut next: Vec<EachRow<S::Slot>> = Vec::with_capacity(tokens.len());
                for (index, tok) in tokens.iter().enumerate() {
                    if let Some(pos) = old.iter().position(|r| r.token == *tok) {
                        let row = old.remove(pos);
                        // Surviving row: one rebind (plain data refreshes the slot's copy;
                        // a store slot is a no-op when the key is unchanged).
                        conn.rebind(&row.slot, index);
                        next.push(row);
                    } else {
                        let scope = owner.enter(Scope::child);
                        let built = scope.enter(|| {
                            let slot = conn.slot_at(index)?;
                            let mut cx = BuildCx::new(anchor);
                            Some((slot, in_row_scope(|| build_row(slot).build(&mut cx))))
                        });
                        match built {
                            Some((slot, root)) => next.push(EachRow {
                                token: *tok,
                                slot,
                                scope,
                                root,
                            }),
                            None => scope.dispose(),
                        }
                    }
                }
                // Removals.
                for row in old {
                    row.scope.dispose();
                    with_tree(|t| t.remove_subtree(row.root));
                }
                // Order: reattach in the new sequence.
                let order: Vec<RNode> = next.iter().map(|r| r.root).collect();
                with_tree(|t| t.reorder_children(anchor, order));
                *rows.borrow_mut() = next;
            }
        };

        let initial = {
            let conn = conn.clone();
            day_reactive::untrack(move || conn.refresh())
        };
        sync(&initial);
        let conn2 = conn.clone();
        watch(move || conn2.refresh(), move |new, _| sync(new));
        anchor
    })
}

// ---------------------------------------------------------------------------
// `list`: native recycling list (docs/list.md, §10)
// ---------------------------------------------------------------------------

/// Stable u64 identity token for a key, for the native list's diffing.
fn key_token<K: Hash>(k: &K) -> u64 {
    use std::hash::Hasher;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    k.hash(&mut h);
    h.finish()
}

/// A native recycling list: the platform widget owns scrolling + cell reuse; Day builds each
/// visible row once and *rebinds* it as cells recycle. Takes any [`RowSource`]; shares the row
/// contract with [`each`], so migrating a collection between them is a one-word change.
#[must_use]
pub struct List<S: RowSource> {
    source: Option<S>,
    build_row: Rc<dyn Fn(S::Slot) -> AnyPiece>,
    row_height: RowHeight,
    on_select: Option<Rc<dyn Fn(S::Ref)>>,
    on_activate: Option<Rc<dyn Fn(S::Ref)>>,
    navigate: bool,
    row_background: Option<Rc<dyn Fn(S::Slot) -> day_spec::Ink>>,
    on_selection: Option<SelectionFn<S::Ref>>,
    multi_select: bool,
    selected_rows: Option<Rc<dyn Fn() -> Vec<usize>>>,
    selection: Option<ListSelection<S::Ref>>,
    scroll_to_end: Option<day_reactive::Trigger>,
    scroll_to_row: Option<RowCommand>,
    scroll_state: Option<crate::ScrollState>,
    visible_rows: Option<AnyBinding<std::ops::Range<usize>>>,
    follow_end: Option<f64>,
    end_reached: Option<(f64, Rc<dyn Fn()>)>,
    header: Option<SlotBuild>,
    leading: Option<SlotBuild>,
    trailing: Option<SlotBuild>,
    footer: Option<SlotBuild>,
    empty: Option<SlotBuild>,
    content_padding: day_spec::Insets,
    row_insets: Option<day_spec::Insets>,
    reorder: Option<Reorder>,
    delete: Option<Delete>,
    swipe_leading: Option<SwipeProvider>,
    swipe_trailing: Option<SwipeProvider>,
    separators: Option<bool>,
    inset_grouped: bool,
    editing: crate::Reactive<bool>,
    sections: Option<ListSections<S::Slot>>,
}

/// [`List::sections`]: each item's section key (by index, hashed to a token) and the header
/// builder, which receives the slot of its section's first item.
struct ListSections<Slot> {
    key: Rc<dyn Fn(usize) -> u64>,
    header: Rc<dyn Fn(Slot) -> AnyPiece>,
}

/// The full-set selection callback, aliased for the field above.
type SelectionFn<R> = Rc<dyn Fn(Vec<R>)>;

/// [`List::scroll_to_row`]'s binding, erased over what it holds (a bare index or a
/// [`RowTarget`]): a tracked read of the pending command, and the write that consumes it.
struct RowCommand {
    pending: Rc<dyn Fn() -> Option<RowTarget>>,
    consume: Rc<dyn Fn()>,
}

/// A list's header, footer or empty-state builder: called once per cell the host gives it.
type SlotBuild = Rc<dyn Fn() -> AnyPiece>;

/// One programmatic scroll of a [`list()`], written to its
/// [`scroll_to_row`](ListBuilder::scroll_to_row) binding: the row, where it lands, and whether
/// the list animates there (docs/list.md "Programmatic scrolling").
///
/// ```ignore
/// jump.set(Some(RowTarget::new(250)));                               // reveal, animated
/// jump.set(Some(RowTarget::new(0).align(RowAlign::Start).instant())); // snap to the top
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RowTarget {
    row: usize,
    align: day_spec::RowAlign,
    animated: bool,
}

impl RowTarget {
    /// Scroll to `row` (an item index, clamped to the list) with the least movement that
    /// shows it, animated.
    #[must_use]
    pub fn new(row: usize) -> Self {
        RowTarget {
            row,
            align: day_spec::RowAlign::Nearest,
            animated: true,
        }
    }
    /// Where the row lands in the viewport (probe `Cap::ListScrollAlign`; where it is
    /// unsupported the row is revealed where the platform puts it).
    #[must_use]
    pub fn align(mut self, align: day_spec::RowAlign) -> Self {
        self.align = align;
        self
    }
    /// Jump there without the scroll animation.
    #[must_use]
    pub fn instant(mut self) -> Self {
        self.animated = false;
        self
    }
}

impl From<usize> for RowTarget {
    fn from(row: usize) -> Self {
        RowTarget::new(row)
    }
}

/// A row reference that names its row by a key: what [`List::selection`] binds. A day-model
/// store's rows (an `Elem`) answer their key, which is also the row's identity token.
pub trait SelectionKey {
    fn selection_key(&self) -> u64;
}

/// [`List::selection`]'s two directions: the key to select (a tracked read) and the write that
/// reports the user's choice.
struct ListSelection<R> {
    key: Rc<dyn Fn() -> Option<u64>>,
    write: Rc<dyn Fn(Option<u64>)>,
    key_of: Rc<dyn Fn(&R) -> u64>,
}

// ---------------------------------------------------------------------------
// List items (docs/list.md "List items")
// ---------------------------------------------------------------------------

/// A list item's leading glyph: an app vector, which may follow a signal, or an app-defined symbol.
#[derive(Clone)]
enum ItemIcon {
    Vector(Reactive<day_spec::VectorName>),
    Symbol(day_spec::ImageName),
}

impl ItemIcon {
    /// The glyph as the spec names it; `tracked` subscribes a reactive vector.
    fn spec(&self, tracked: bool) -> day_spec::Icon {
        match self {
            ItemIcon::Vector(r) => {
                let name = if tracked { r.get() } else { r.get_untracked() };
                day_spec::Icon(name.as_str().to_owned())
            }
            ItemIcon::Symbol(s) => s.clone().into(),
        }
    }
}

/// A list row's standard content, built by [`list_item`] (docs/list.md "List items").
#[must_use]
pub struct ListItem {
    title: TextSource,
    subtitle: Option<TextSource>,
    detail: Option<TextSource>,
    icon: Option<ItemIcon>,
    icon_tint: Option<Reactive<day_spec::Ink>>,
    checked: Option<Reactive<bool>>,
}

/// A list row's standard content: a leading icon, a title, an optional subtitle and trailing
/// detail, and a check mark, drawn the way the platform draws its own list rows (docs/list.md
/// "List items"). UIKit shows it with the cell's default content configuration, Android as a
/// Material list item, AppKit as a table cell's image and text, GTK as a row box; elsewhere
/// the piece composes the same parts. Each part may follow a signal, and changes in place, so
/// a recycled row tracks its item.
///
/// ```ignore
/// list(scene.items.rows(keys), move |slot| {
///     list_item(move || slot.name().read())
///         .icon(move || slot.kind().read().icon())
///         .icon_tint(move || slot.tint().read().color())
///         .checked(move || slot.done().read())
/// })
/// ```
pub fn list_item<M>(title: impl IntoText<M>) -> ListItem {
    ListItem {
        title: title.into_text(),
        subtitle: None,
        detail: None,
        icon: None,
        icon_tint: None,
        checked: None,
    }
}

#[day_macros::builder(ListItemBuilder)]
impl ListItem {
    /// A second line under the title, in the platform's secondary style.
    pub fn subtitle<M>(mut self, text: impl IntoText<M>) -> Self {
        self.subtitle = Some(text.into_text());
        self
    }
    /// Trailing text, such as a count or a value, in the platform's secondary style.
    pub fn detail<M>(mut self, text: impl IntoText<M>) -> Self {
        self.detail = Some(text.into_text());
        self
    }
    /// The leading glyph: an app vector (`res::vectors::…`), drawn as a template in the
    /// foreground color unless [`Self::icon_tint`] names one. A signal or closure swaps it in
    /// place.
    pub fn icon<M>(mut self, name: impl IntoReactive<day_spec::VectorName, M>) -> Self {
        self.icon = Some(ItemIcon::Vector(name.into_reactive()));
        self
    }
    /// The leading glyph as an app-defined symbol.
    pub fn symbol(mut self, symbol: day_spec::ImageName) -> Self {
        self.icon = Some(ItemIcon::Symbol(symbol));
        self
    }
    /// The leading glyph's color.
    pub fn icon_tint<M>(mut self, color: impl IntoReactive<day_spec::Ink, M>) -> Self {
        self.icon_tint = Some(color.into_reactive());
        self
    }
    /// A trailing check mark while `on` holds: the platform's mark for a chosen or completed
    /// row, announced as selected.
    pub fn checked<M>(mut self, on: impl IntoReactive<bool, M>) -> Self {
        self.checked = Some(on.into_reactive());
        self
    }
}

impl Piece for ListItem {
    fn build(self, cx: &mut BuildCx) -> RNode {
        if day_core::capability(day_spec::Cap::ListItem) == day_spec::Support::Native {
            self.build_native(cx)
        } else {
            self.compose().build(cx)
        }
    }
}

impl ListItem {
    /// The platform's own row content (`kinds::LIST_ITEM`), each part patched in place.
    fn build_native(self, cx: &mut BuildCx) -> RNode {
        let text = |t: &Option<TextSource>| t.as_ref().map_or_default(TextSource::initial);
        let props = ListItemProps {
            title: self.title.initial(),
            subtitle: text(&self.subtitle),
            detail: text(&self.detail),
            icon: self.icon.as_ref().map(|i| i.spec(false)),
            icon_tint: self.icon_tint.as_ref().map(Reactive::get_untracked),
            checked: self.checked.as_ref().is_some_and(Reactive::get_untracked),
        };
        // The platform's whole row: it sizes its own height (docs/list.md "Row metrics").
        let node = cx.leaf(
            kinds::LIST_ITEM,
            &props,
            Flex {
                grow_w: true,
                whole_row: true,
                ..Default::default()
            },
        );
        let patch = move |p: ListItemPatch, size: bool| {
            with_tree(|t| t.patch(node, Box::new(p), size));
        };
        let bind_text =
            |src: Option<TextSource>, seed: String, make: fn(String) -> ListItemPatch| {
                if let Some(src @ TextSource::Dyn(_)) = src {
                    day_reactive::bind_seeded(
                        seed,
                        move || src.resolve(),
                        move |t: &String| patch(make(t.clone()), true),
                    );
                }
            };
        bind_text(Some(self.title), props.title, ListItemPatch::Title);
        bind_text(self.subtitle, props.subtitle, ListItemPatch::Subtitle);
        bind_text(self.detail, props.detail, ListItemPatch::Detail);
        if let Some(icon @ ItemIcon::Vector(Reactive::Dyn(_))) = self.icon {
            day_reactive::bind_seeded(
                props.icon,
                move || Some(icon.spec(true)),
                move |i| patch(ListItemPatch::Icon(i.clone()), false),
            );
        }
        if let Some(tint @ Reactive::Dyn(_)) = self.icon_tint {
            day_reactive::bind_seeded(
                props.icon_tint,
                move || Some(tint.get()),
                move |c| patch(ListItemPatch::IconTint(*c), false),
            );
        }
        if let Some(on @ Reactive::Dyn(_)) = self.checked {
            day_reactive::bind_seeded(
                props.checked,
                move || on.get(),
                move |b: &bool| patch(ListItemPatch::Checked(*b), true),
            );
        }
        node
    }

    /// The same parts from plain pieces, where the toolkit has no row content of its own.
    fn compose(self) -> impl Piece {
        use crate::{column, image, label, row, vector, when};
        let tint = self.icon_tint;
        let leading = self.icon.map(move |icon| match icon {
            ItemIcon::Vector(src) => {
                let glyph = vector(move || src.get()).template();
                match tint {
                    Some(t) => glyph
                        .tint(move || t.get())
                        .decorative()
                        .frame(20.0, 20.0)
                        .any(),
                    None => glyph.decorative().frame(20.0, 20.0).any(),
                }
            }
            ItemIcon::Symbol(sym) => image(sym)
                .template()
                .reactive_tint(tint)
                .decorative()
                .frame(20.0, 20.0)
                .any(),
        });
        let titles = column((
            label(self.title),
            self.subtitle
                .map(|t| label(t).font(day_spec::Font::Footnote).secondary()),
        ))
        .spacing(2.0)
        .align(crate::HAlign::Leading)
        .grow(Dimension::Width);
        let detail = self.detail.map(|t| label(t).secondary());
        let checked = self.checked.clone();
        let mark = checked.map(|on| {
            when(
                move || on.get(),
                || {
                    image(day_spec::controls::vectors::checkmark.symbol())
                        .template()
                        .decorative()
                        .frame(16.0, 16.0)
                },
            )
        });
        let selected = self.checked;
        row((leading, titles, detail, mark))
            .spacing(crate::Space::M)
            .align(crate::VAlign::Center)
            .grow(Dimension::Width)
            .a11y(move |a| match selected {
                Some(on) => a.selected(move || on.get()),
                None => a,
            })
    }
}

/// A row's swipe-action offer, aliased for the fields above: called with the row index at
/// gesture time, so the actions reflect the row's current state (docs/list.md).
type SwipeProvider = Rc<dyn Fn(usize) -> Vec<SwipeAction>>;

/// One button in a row's swipe-action offer (docs/list.md): what the platform reveals as the
/// user drags a row aside, built by [`swipe_action`]. Holds the label, the styling hints the
/// backend maps onto its own affordance, and the handler the activation runs.
#[must_use]
pub struct SwipeAction {
    label: TextSource,
    destructive: bool,
    tint: Option<day_spec::Ink>,
    symbol: Option<day_spec::ImageName>,
    handler: Rc<dyn Fn()>,
}

/// Build a swipe action with `label` (a literal, a `res::str::…` text, a signal or a closure;
/// resolved in the current locale each time the offer is pulled). Chain
/// [`destructive`](SwipeAction::destructive) or [`tint`](SwipeAction::tint) for styling and
/// [`action`](SwipeAction::action) for the work; an action without a handler still reveals and
/// dismisses, but does nothing.
pub fn swipe_action<M>(label: impl IntoText<M>) -> SwipeAction {
    SwipeAction {
        label: label.into_text(),
        destructive: false,
        tint: None,
        symbol: None,
        handler: Rc::new(|| {}),
    }
}

impl SwipeAction {
    /// Mark the action destructive: the platform styles it as such (red, on the Apple
    /// toolkits) and may animate the row away on activation.
    pub fn destructive(mut self) -> Self {
        self.destructive = true;
        self
    }
    /// The button's background color, where the platform honors one. Left unset, the platform
    /// picks its own default (gray, with red for destructive actions, on the Apple toolkits).
    pub fn tint(mut self, color: impl Into<day_spec::Ink>) -> Self {
        self.tint = Some(color.into());
        self
    }
    /// A glyph for the button where the platform draws one: above the label on macOS, in
    /// place of it on iOS (docs/list.md). The label still matters: it is the accessibility
    /// name, and the platforms without a glyph slot show it alone.
    pub fn symbol(mut self, symbol: day_spec::ImageName) -> Self {
        self.symbol = Some(symbol);
        self
    }
    /// The work an activation runs. Called on the main thread at the next event drain, never
    /// inside the native gesture callback; the row index is the one the offer was pulled for,
    /// so capture what the action needs when building it.
    pub fn action(mut self, f: impl Fn() + 'static) -> Self {
        self.handler = Rc::new(f);
        self
    }
}

/// Drag-to-reorder for a [`list()`] (docs/list.md): the handler that applies a committed move,
/// an optional guard consulted while the drag is live, and whether the gesture is offered
/// right now. A list is reorderable exactly when it carries one of these
/// (`list(..).reorderable(Reorder::new(f))`).
///
/// The platform's own mechanism does the dragging (the macOS drop gap, the iOS long-press
/// lift, Android's `ItemTouchHelper`) where the backend supports it (probe `Cap::ListReorder`;
/// docs/list.md has the matrix).
#[derive(Clone)]
#[must_use]
pub struct Reorder {
    moved: Rc<dyn Fn(usize, usize)>,
    guard: Option<Rc<dyn Fn(usize, usize) -> ReorderVerdict>>,
    enabled: Reactive<bool>,
}

impl Reorder {
    /// `moved(from, to)` runs after a committed move: row `from` now sits at row `to`. Apply the
    /// same rotation to the backing data (`let it = v.remove(from); v.insert(to, it);`), and
    /// persist it if the order should survive a relaunch. Runs on the main thread at the next
    /// event drain, never inside the native drop callback.
    pub fn new(moved: impl Fn(usize, usize) + 'static) -> Reorder {
        Reorder {
            moved: Rc::new(moved),
            guard: None,
            enabled: Reactive::Const(true),
        }
    }
    /// Veto or override drops while the drag is live: called synchronously from the native
    /// validate hook with `(from, proposed_to)`. Return [`ReorderVerdict::Deny`] to refuse,
    /// [`ReorderVerdict::Retarget`] to accept at a different index (a "pinned rows" pattern), or
    /// [`ReorderVerdict::Allow`] to accept as proposed (the default without a guard). Keep it
    /// pure (read state, decide, return); it runs inside the platform's drag callback.
    pub fn guard(mut self, g: impl Fn(usize, usize) -> ReorderVerdict + 'static) -> Reorder {
        self.guard = Some(Rc::new(g));
        self
    }
    /// Whether the gesture is offered right now (default `true`): a constant or a reactive
    /// `bool`, read when the platform asks whether a drag may begin, so an edit mode or a
    /// loading state can withhold it without rebuilding the list.
    pub fn enabled<M>(mut self, on: impl IntoReactive<bool, M>) -> Reorder {
        self.enabled = on.into_reactive();
        self
    }
}

/// Swipe-to-delete for a [`list()`] (docs/list.md): the handler that applies a committed delete,
/// the label the platform puts on its affordance, an optional per-row guard, and whether the
/// gesture is offered right now. A list is deletable exactly when it carries one of these
/// (`list(..).deletable(Delete::new(f))`).
///
/// The platform's delete gesture does the work (the iOS trailing swipe action, Android's
/// `ItemTouchHelper` swipe, ArkUI's `ListItem` swipe action) where the backend supports it
/// (probe `Cap::ListDelete`). The desktop toolkits answer `Unsupported`, so a list that must be
/// editable everywhere pairs this with an explicit control (a menu item or a button).
#[derive(Clone)]
#[must_use]
pub struct Delete {
    deleted: Rc<dyn Fn(usize)>,
    label: Option<TextSource>,
    guard: Option<Rc<dyn Fn(usize) -> bool>>,
    enabled: Reactive<bool>,
}

impl Delete {
    /// `deleted(index)` runs after a committed delete: row `index` is gone. Apply the same
    /// removal to the backing data (`v.remove(index)`), and persist it if the change should
    /// survive a relaunch. Runs on the main thread at the next event drain, never inside the
    /// native swipe callback.
    pub fn new(deleted: impl Fn(usize) + 'static) -> Delete {
        Delete {
            deleted: Rc::new(deleted),
            label: None,
            guard: None,
            enabled: Reactive::Const(true),
        }
    }
    /// The word the platform puts on its delete affordance (`res::str::delete()`). Resolved in
    /// the locale current when the list builds. Left unset, each backend falls back to a trash
    /// glyph rather than shipping an English word into every locale.
    pub fn label<M>(mut self, text: impl IntoText<M>) -> Delete {
        self.label = Some(text.into_text());
        self
    }
    /// Protect individual rows: called synchronously before the affordance is offered, so a row
    /// that answers `false` shows no delete action rather than one that fails on use. Keep it
    /// pure; it runs inside the platform's swipe callback.
    pub fn guard(mut self, g: impl Fn(usize) -> bool + 'static) -> Delete {
        self.guard = Some(Rc::new(g));
        self
    }
    /// Whether the gesture is offered right now (default `true`): a constant or a reactive
    /// `bool`, read when the platform asks whether a row may be deleted.
    pub fn enabled<M>(mut self, on: impl IntoReactive<bool, M>) -> Delete {
        self.enabled = on.into_reactive();
        self
    }
}

/// A reorder guard's verdict on a proposed row move (docs/list.md): consulted synchronously from
/// the native drag's validate hook, so the affordance (gap, insertion mark, forbidden cursor)
/// reflects the answer while the user is still dragging.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReorderVerdict {
    /// Accept the drop where proposed.
    Allow,
    /// Refuse the drop (the row springs back; most backends show a forbidden cursor live).
    Deny,
    /// Accept the drop, but at this row index instead of the proposed one.
    Retarget(usize),
}

/// Build a recycling list from a [`RowSource`] and a row builder:
/// `list(items(rows_fn, key_of), row_view)` for plain data, `list(store, row_view)` (or
/// `list(store.rows(projection), …)`) for a day-model store.
pub fn list<S, P>(source: S, build_row: impl Fn(S::Slot) -> P + 'static) -> List<S>
where
    S: RowSource + 'static,
    P: Piece,
{
    List {
        source: Some(source),
        build_row: Rc::new(move |slot| AnyPiece::new(build_row(slot))),
        row_height: RowHeight::Automatic,
        on_select: None,
        on_activate: None,
        navigate: false,
        row_background: None,
        on_selection: None,
        multi_select: false,
        selected_rows: None,
        selection: None,
        scroll_to_end: None,
        scroll_to_row: None,
        scroll_state: None,
        visible_rows: None,
        follow_end: None,
        end_reached: None,
        header: None,
        leading: None,
        trailing: None,
        footer: None,
        empty: None,
        content_padding: day_spec::Insets::ZERO,
        row_insets: None,
        reorder: None,
        delete: None,
        swipe_leading: None,
        swipe_trailing: None,
        separators: None,
        inset_grouped: false,
        editing: crate::Reactive::Const(false),
        sections: None,
    }
}

#[day_macros::builder(ListBuilder<S>)]
impl<S: RowSource + 'static> List<S> {
    /// Row sizing: `Uniform(h)` (fastest) or `Automatic` (self-sizing).
    pub fn row_height(mut self, h: RowHeight) -> Self {
        self.row_height = h;
        self
    }
    /// Open, play, or otherwise activate a row. Desktop lists use double-click or Enter;
    /// touch lists use a tap. Selection callbacks remain independent.
    pub fn on_activate(mut self, f: impl Fn(S::Ref) + 'static) -> Self {
        self.navigate = false;
        self.on_activate = Some(Rc::new(f));
        self
    }

    /// Activate a destination from a passive custom row. UIKit also supplies its
    /// disclosure indicator. For a persistent adjacent detail pane use `on_select`.
    pub fn on_navigate(mut self, f: impl Fn(S::Ref) + 'static) -> Self {
        self.navigate = true;
        self.on_activate = Some(Rc::new(f));
        self
    }

    /// A reactive fill for the entire native item cell on UIKit and Material.
    /// Read the slot inside the closure so recycled cells follow their new item.
    pub fn row_background<C: Into<day_spec::Ink>>(
        mut self,
        color: impl Fn(S::Slot) -> C + 'static,
    ) -> Self {
        self.row_background = Some(Rc::new(move |slot| color(slot).into()));
        self
    }

    /// Called with the selected row when the native list reports a selection: the key for a
    /// plain-data source, the row's `Elem` handle for a store source.
    pub fn on_select(mut self, f: impl Fn(S::Ref) + 'static) -> Self {
        self.on_select = Some(Rc::new(f));
        self
    }
    /// Allow selecting several rows at once, where the toolkit supports it (docs/list.md has
    /// the matrix; single-selection backends fall back to one row at a time). Every selection
    /// change calls [`Self::on_selection`] with the full set of selected rows.
    pub fn multi_select(mut self) -> Self {
        self.multi_select = true;
        self
    }
    /// Called with the full set of selected rows (row order, empty = cleared) whenever the
    /// selection changes: the multi-select analogue of [`Self::on_select`]. Also fired by
    /// single-selection backends with a one-element (or empty) set.
    pub fn on_selection(mut self, f: impl Fn(Vec<S::Ref>) + 'static) -> Self {
        self.on_selection = Some(Rc::new(f));
        self
    }
    /// Reactively sync the native selection to `rows` (row indices; empty clears). Re-runs
    /// whenever the closure's tracked reads change; the toolkit applies the sync without
    /// re-emitting a selection event. Drive it from app state to build "Clear selection".
    pub fn selected_rows(mut self, rows: impl Fn() -> Vec<usize> + 'static) -> Self {
        self.selected_rows = Some(Rc::new(rows));
        self
    }
    /// Two-way single selection by key, for a list of day-model store rows: `selected` holds
    /// the selected row's key (`None` for no selection). A row the user picks writes its key,
    /// clearing the selection writes `None`, and a key the app writes selects that row and
    /// scrolls it into view, following the row through inserts and moves.
    ///
    /// ```ignore
    /// list(scene.items, row_view).selection(scene.selected)
    /// ```
    pub fn selection(mut self, selected: impl Binding<Option<u64>>) -> Self
    where
        S::Ref: SelectionKey,
    {
        let selected = AnyBinding::new(selected);
        self.selection = Some(ListSelection {
            key: Rc::new(move || selected.get()),
            write: Rc::new(move |key| selected.set_if_changed(key)),
            key_of: Rc::new(|row: &S::Ref| row.selection_key()),
        });
        self
    }
    /// Scroll the list to its end whenever `trigger` fires, e.g. a "jump to latest" button on a
    /// chat timeline. Fire it with [`day_reactive::Trigger::notify`]. No-op while the list is
    /// empty. The scroll targets the native list
    /// (`NSTableView`/`UITableView`/`GtkListView`/`QListView`/`RecyclerView`), so it respects the
    /// platform's own scroll physics. To keep following new rows by itself, see
    /// [`Self::follow_end`].
    pub fn scroll_to_end(mut self, trigger: day_reactive::Trigger) -> Self {
        self.scroll_to_end = Some(trigger);
        self
    }

    /// Follow the end of the list (docs/list.md "Following the end"): when the rows change
    /// while the list's end is within `threshold` points of the bottom of the viewport, the
    /// list scrolls to its new end, so a chat timeline or a log keeps its newest row in view.
    /// A reader who has scrolled further up than `threshold` is left where they are; they
    /// rejoin by scrolling back down, or through [`Self::scroll_to_end`].
    ///
    /// The distance comes from the native list (`Cap::ListViewport`). A toolkit that does
    /// not report it follows every change.
    ///
    /// ```ignore
    /// list(items(move || messages.get(), |m| m.id), message_row).follow_end(40.0)
    /// ```
    pub fn follow_end(mut self, threshold: f64) -> Self {
        self.follow_end = Some(threshold.max(0.0));
        self
    }

    /// Call `f` when the user comes within `threshold` points of the end of the list: the
    /// moment to load the next page (docs/list.md "Reaching the end"). It fires once on the
    /// way in, and again only after the end has left that distance and returned, or after
    /// the number of rows changed, so a handler that appends rows is called again when the
    /// reader reaches the new end. A page that leaves the end within `threshold` fires it
    /// again once its rows are laid out, with no scroll; a call that adds no rows re-arms
    /// nothing, so it is never called in a loop. An empty list does not fire it.
    /// Needs `Cap::ListViewport`.
    ///
    /// ```ignore
    /// list(rows, row_view).on_end_reached(400.0, move || feed.load_more())
    /// ```
    pub fn on_end_reached(mut self, threshold: f64, f: impl Fn() + 'static) -> Self {
        self.end_reached = Some((threshold.max(0.0), Rc::new(f)));
        self
    }

    /// Remember the first visible row by identity across remounts. Falls back to
    /// the prior index when the key disappears. Requires list viewport reports.
    pub fn scroll_state(mut self, state: crate::ScrollState) -> Self {
        self.scroll_state = Some(state);
        self
    }

    /// Programmatic scroll-to-row (docs/list.md "Programmatic scrolling"): each
    /// `Some(target)` written to the binding scrolls there, realizing the row if it was
    /// virtualized away, and the binding then resets to `None`, so the same row can be sent
    /// twice in a row. The same contract as `scroll(..).scroll_target(..)`. A [`RowTarget`]
    /// names the row, where it lands and whether the scroll animates; a binding of plain
    /// indices works too, each one a `RowTarget::new(row)`.
    ///
    /// ```ignore
    /// let jump = Signal::new(None);
    /// list(rows, row_view).scroll_to_row(jump);
    /// button(res::str::newest()).action(move || jump.set(Some(0)));
    /// // With options:
    /// jump.set(Some(RowTarget::new(250).align(RowAlign::Center).instant()));
    /// ```
    pub fn scroll_to_row<T>(mut self, target: impl Binding<Option<T>>) -> Self
    where
        T: Into<RowTarget> + Clone + 'static,
    {
        let target = AnyBinding::new(target);
        let consume = target;
        self.scroll_to_row = Some(RowCommand {
            pending: Rc::new(move || target.get().map(Into::into)),
            consume: Rc::new(move || consume.set(None)),
        });
        self
    }

    /// The rows in view (docs/list.md "Visible rows"), written to `rows` as the list scrolls:
    /// a half-open range of row indices, `rows.start` the first row with any part showing and
    /// `rows.end` one past the last, empty while no row is in view. Section headers and the
    /// list's own header and footer are not rows. Use `rows.start` with a heading overlay for
    /// a floating group header. No periodic timer is used. Where `Cap::ListViewport` is
    /// unsupported the range holds the first visible row only.
    pub fn visible_rows(mut self, rows: impl Binding<std::ops::Range<usize>>) -> Self {
        self.visible_rows = Some(AnyBinding::new(rows));
        self
    }

    /// Content above the first row that scrolls with the rows (docs/list.md "Header, footer
    /// and empty state"): a search summary, a hero, a banner. `build` runs when the list
    /// first shows it. It is not a row: nothing selects, swipes or counts it.
    pub fn header<P: Piece>(mut self, build: impl Fn() -> P + 'static) -> Self {
        self.header = Some(Rc::new(move || AnyPiece::new(build())));
        self
    }

    /// Insert a static row after the header, before the items or empty state.
    /// It has the list's row margins and may contain controls. Selection, navigation,
    /// swipe actions and item indices still apply only to the data source.
    pub fn leading_row<P: Piece>(mut self, build: impl Fn() -> P + 'static) -> Self {
        self.leading = Some(Rc::new(move || AnyPiece::new(build())));
        self
    }

    /// Insert a static row after the items or empty state, before the footer.
    /// It has the same sizing and interaction rules as [`Self::leading_row`].
    pub fn trailing_row<P: Piece>(mut self, build: impl Fn() -> P + 'static) -> Self {
        self.trailing = Some(Rc::new(move || AnyPiece::new(build())));
        self
    }

    /// Content below the last row that scrolls with the rows: a "loading more" spinner, a
    /// count, a sign-off. The same contract as [`Self::header`].
    pub fn footer<P: Piece>(mut self, build: impl Fn() -> P + 'static) -> Self {
        self.footer = Some(Rc::new(move || AnyPiece::new(build())));
        self
    }

    /// What the list shows in place of its rows while it has none (docs/list.md "Header,
    /// footer and empty state"), centered in the viewport, between the header and the footer
    /// if the list has them. It goes when the first row arrives and returns when the last
    /// one leaves.
    ///
    /// ```ignore
    /// list(rows, row_view).empty(|| label(res::str::no_messages()).secondary())
    /// ```
    pub fn empty<P: Piece>(mut self, build: impl Fn() -> P + 'static) -> Self {
        self.empty = Some(Rc::new(move || {
            AnyPiece::new(build().aligned(Alignment::Center).grow(Dimension::Both))
        }));
        self
    }

    /// Replace the toolkit's row margins for ordinary items. Use `Insets::ZERO`
    /// for full-width artwork. The minimum row height, supplementary views and
    /// [`Self::content_padding`] are independent.
    pub fn row_insets(mut self, insets: impl Into<day_spec::Insets>) -> Self {
        self.row_insets = Some(insets.into());
        self
    }

    /// Space around the list's content, inside the scrolling area: the top and bottom
    /// scroll with the rows (the last row clears a floating composer or tab bar), the sides
    /// inset every row. Takes a number for all four sides or an `Insets`.
    pub fn content_padding(mut self, insets: impl Into<day_spec::Insets>) -> Self {
        self.content_padding = insets.into();
        self
    }

    /// Let the user drag rows into a new order (docs/list.md): the list is reorderable exactly
    /// when it carries a [`Reorder`], whose handler applies the move to the app's data.
    ///
    /// ```ignore
    /// list(rows, row_view)
    ///     .reorderable(Reorder::new(move |from, to| scene.move_item(from, to)).guard(keep_pinned))
    /// ```
    pub fn reorderable(mut self, reorder: Reorder) -> Self {
        self.reorder = Some(reorder);
        self
    }

    /// Let the user delete rows with the platform's delete gesture (docs/list.md): the list is
    /// deletable exactly when it carries a [`Delete`], whose handler applies the removal to the
    /// app's data.
    ///
    /// ```ignore
    /// list(rows, row_view)
    ///     .deletable(Delete::new(move |i| scene.remove_at(i)).label(res::str::delete()))
    /// ```
    pub fn deletable(mut self, delete: Delete) -> Self {
        self.delete = Some(delete);
        self
    }

    /// Offer swipe actions on the row's leading edge, the reading-direction start, where the
    /// platform reveals them as the user drags the row aside (probe `Cap::ListSwipeActions`;
    /// docs/list.md has the matrix; a backend without the affordance shows nothing, so pair
    /// each action with an explicit control for the rest). `provider` runs at gesture time
    /// with the row index, so the offer can reflect the row's current state ("Mark as Read"
    /// vs "Mark as Unread"). Keep it pure and fast; it runs inside the platform's swipe
    /// callback; the actions' handlers run later, at the event drain. A full swipe across
    /// activates the edge's first action.
    pub fn swipe_leading(mut self, provider: impl Fn(usize) -> Vec<SwipeAction> + 'static) -> Self {
        self.swipe_leading = Some(Rc::new(provider));
        self
    }

    /// Offer swipe actions on the row's trailing edge, the reading-direction end. Same
    /// contract as [`swipe_leading`](Self::swipe_leading).
    pub fn swipe_trailing(
        mut self,
        provider: impl Fn(usize) -> Vec<SwipeAction> + 'static,
    ) -> Self {
        self.swipe_trailing = Some(Rc::new(provider));
        self
    }

    /// Draw a separator under each row. It is the host's separator, drawn at the row boundary
    /// and never by row content (docs/list.md): it aligns with the native selection and stays
    /// put while a macOS/iOS swipe slides the row past it, exactly as Mail's separators do.
    /// Unset, each platform keeps its default (iOS draws them, the desktops don't); see
    /// [`Self::no_separators`] for the other override. A backend without a separator mechanism
    /// ignores this (the docs matrix says which); don't re-create the old hand-drawn hairline
    /// there. Rows separate by their pitch.
    pub fn separators(mut self) -> Self {
        self.separators = Some(true);
        self
    }

    /// Draw the list as the platform's inset grouped list: rounded groups of rows set in from
    /// the edges, one per section, as iOS Settings and Safari's History do (docs/list.md
    /// "Appearance"). iOS and macOS draw it; the other platforms draw their plain list.
    pub fn inset_grouped(mut self) -> Self {
        self.inset_grouped = true;
        self
    }

    /// Draw no separator between rows, on a platform whose default draws one (iOS).
    pub fn no_separators(mut self) -> Self {
        self.separators = Some(false);
        self
    }

    /// Group the rows into sections, each opened by a header row (docs/list.md "Sections").
    /// `key` runs with each row index when the rows change and names the row's section: a new
    /// section, and a header, starts wherever the key differs from the row before, so sort the
    /// rows by section first. `header` builds a section's header from the slot of its first
    /// row, the same slot a row builder gets, and rebinds it as its cell recycles.
    ///
    /// Headers are the platform's own: macOS group rows and UIKit section headers, which pin
    /// to the top of the list while their section scrolls under them; the other toolkits pin
    /// a copy of the current header the same way (`Cap::ListSections`). A header is never
    /// selected, activated or swiped, and row indices everywhere (selection, swipe offers,
    /// `selected_rows`, `scroll_to_row`, `visible_rows`) still count rows only. A header
    /// sizes to its content even when the rows are `Uniform`.
    ///
    /// A row drags only within its own section, the platforms' rule for grouped tables: a
    /// drop past either end of the section lands at that end, and the `reorderable` guard
    /// sees row indices. A sectioned list offers no native swipe-to-delete, since deleting a
    /// section's last row would take its header with it.
    ///
    /// ```ignore
    /// list(items(move || articles.get(), |a| a.id), article_row)
    ///     .sections(
    ///         move |i| articles.with(|a| a[i].feed_id),
    ///         |slot| label(move || slot.field(|a| a.feed_title.clone())),
    ///     )
    /// ```
    pub fn sections<K: Hash, P: Piece>(
        mut self,
        key: impl Fn(usize) -> K + 'static,
        header: impl Fn(S::Slot) -> P + 'static,
    ) -> Self {
        self.sections = Some(ListSections {
            key: Rc::new(move |i| key_token(&key(i))),
            header: Rc::new(move |slot| AnyPiece::new(header(slot))),
        });
        self
    }

    /// Put the list in the platform's editing mode (docs/list.md): on iOS, the rows show
    /// their delete controls (where a [`Delete`] offers one) and reorder grips (where a
    /// [`Reorder`] moves them), and a tap still activates
    /// the row. Reactive, so an Edit/Done button can toggle it, and the change animates.
    ///
    /// Probe `Cap::ListEditing`. The other toolkits have no separate editing mode: their
    /// rows drag, swipe and open menus as they are, so the list renders as if this were off.
    pub fn editing<M>(mut self, on: impl crate::IntoReactive<bool, M>) -> Self {
        self.editing = on.into_reactive();
        self
    }
}

fn slot_builder_row(build: SlotBuild) -> day_core::SupplementBuild {
    slot_builder_plain(Rc::new(move || {
        let piece = build();
        AnyPiece::new(day_core::with_environment(
            crate::forms::InListRows::List,
            move || piece,
        ))
    }))
}

/// The driver's build closure for a supplementary row (the list's header, footer or empty
/// state): build the piece in a scope of its own, with no item to bind.
fn slot_builder_plain(build: SlotBuild) -> day_core::SupplementBuild {
    Box::new(move |anchor| {
        let scope = Scope::child();
        let build = build.clone();
        scope.enter(move || {
            let mut cx = BuildCx::new(anchor);
            build().build(&mut cx);
        });
        BuiltRow {
            scope,
            rebind: Rc::new(|_: usize| {}),
        }
    })
}

/// The driver's build closure for a row or a section header: build `builder`'s piece from a
/// slot for item `index` in its own scope, and rebind that slot as the cell recycles.
fn slot_builder<C: RowConn>(
    conn: Rc<C>,
    builder: Rc<dyn Fn(C::Slot) -> AnyPiece>,
    navigate: bool,
    background: Option<Rc<dyn Fn(C::Slot) -> day_spec::Ink>>,
) -> Box<dyn Fn(usize, RNode) -> BuiltRow> {
    Box::new(move |index, anchor| {
        let scope = Scope::child();
        let conn = conn.clone();
        let builder = builder.clone();
        let background = background.clone();
        let rebind = scope.enter(move || {
            // Native callbacks can deliver a stale index mid-animation; an out-of-range pull
            // yields an empty row instead of panicking.
            let Some(slot) = conn.slot_at(index) else {
                return Rc::new(|_: usize| {}) as Rc<dyn Fn(usize)>;
            };
            if let Some(background) = background {
                let initial = background(slot);
                with_tree(|tree| tree.style_list_cell(anchor, navigate, Some(initial)));
                day_reactive::bind_seeded(
                    initial,
                    move || background(slot),
                    move |color| {
                        with_tree(|tree| tree.style_list_cell(anchor, navigate, Some(*color)));
                    },
                );
            } else if navigate {
                with_tree(|tree| tree.style_list_cell(anchor, true, None));
            }
            let mut rowcx = BuildCx::new(anchor);
            in_row_scope(|| {
                let row = builder(slot);
                day_core::with_environment(crate::forms::InListRows::List, move || row)
                    .build(&mut rowcx)
            });
            // Rebind on recycle: point the slot at the cell's new row.
            Rc::new(move |i: usize| conn.rebind(&slot, i)) as Rc<dyn Fn(usize)>
        });
        BuiltRow { scope, rebind }
    })
}

impl<S: RowSource + 'static> Piece for List<S> {
    fn build(mut self, cx: &mut BuildCx) -> RNode {
        let props = ListProps {
            activatable: self.on_activate.is_some(),
            row_height: self.row_height,
            selectable: self.on_select.is_some()
                || self.on_selection.is_some()
                || self.selection.is_some()
                || self.on_activate.is_some(),
            multi_select: self.multi_select,
            // A sectioned list reorders within a section but offers no native delete (see
            // `sections`); the scripted path still reaches the driver.
            reorderable: self.reorder.is_some(),
            deletable: self.delete.is_some() && self.sections.is_none(),
            delete_label: self
                .delete
                .as_ref()
                .and_then(|d| d.label.as_ref())
                .map_or_default(TextSource::initial),
            swipe_actions: self.swipe_leading.is_some() || self.swipe_trailing.is_some(),
            separators: self.separators,
            editing: self.editing.get_untracked(),
            sections: self.sections.is_some(),
            inset_grouped: self.inset_grouped,
        };
        let node = cx.leaf(
            kinds::LIST,
            &props,
            Flex {
                grow_w: true,
                grow_h: true,
                ..Default::default()
            },
        );

        // The source's live connection: the data-source's view of the world, refreshed by the
        // watch below. The native host queries it synchronously; the driver's build/rebind
        // closures read the same snapshot.
        let conn = Rc::new(self.source.take().expect("List built once").connect());
        // A sectioned list's keys, one per row of the snapshot: computed with it, and rotated
        // with it by a committed move, so day-core's header rows always match the rows.
        let section_keys: Rc<RefCell<Vec<u64>>> = Rc::new(RefCell::new(Vec::new()));
        let key_of_row = self.sections.as_ref().map(|s| s.key.clone());
        let refresh = {
            let (conn, keys, key_of_row) = (conn.clone(), section_keys.clone(), key_of_row.clone());
            Rc::new(move || {
                let tokens = conn.refresh();
                if let Some(key) = &key_of_row {
                    *keys.borrow_mut() = (0..conn.len()).map(|i| key(i)).collect();
                }
                (tokens, keys.borrow().clone())
            })
        };
        // After a committed native move/delete, the token order the app's own data update is
        // expected to echo back. When the refresh below sees exactly this order, the native rows
        // already sit in it (the gesture animated them there): take the data, skip the reload.
        let pending_echo: Rc<RefCell<Option<Vec<u64>>>> = Rc::new(RefCell::new(None));

        if let Some(activate) = self.on_activate.clone() {
            let conn = conn.clone();
            cx.on(node, move |event| {
                if let Event::ListActivated(row) = event
                    && let Some(reference) = conn.select_ref(*row)
                {
                    activate(reference);
                }
            });
        }

        // Selection → refs (translate the native row indices through the snapshot). A
        // single-selection report also feeds `on_selection` as a one-element set, so an app
        // tracking the full selection works unchanged on single-selection backends.
        if self.on_select.is_some() || self.on_selection.is_some() {
            let (on_select, on_selection) = (self.on_select.clone(), self.on_selection.clone());
            let conn = conn.clone();
            cx.on(node, move |ev| match ev {
                Event::SelectionChanged(i) => {
                    if let Some(f) = &on_select
                        && let Some(r) = conn.select_ref(*i as usize)
                    {
                        f(r);
                    }
                    if let Some(f) = &on_selection {
                        f(conn.select_ref(*i as usize).into_iter().collect());
                    }
                }
                Event::SelectionSet(rows) => {
                    if let Some(f) = &on_selection {
                        f(rows
                            .iter()
                            .filter_map(|i| conn.select_ref(*i as usize))
                            .collect());
                    }
                }
                _ => {}
            });
        }

        // A `.selection` binding: the user's choice writes the key back. `user_pick` remembers
        // it, so the apply below neither re-selects nor scrolls the row the user just chose.
        // `apply` selects the bound key's row in the current snapshot (the rows the native list
        // shows), and scrolls to it once after the app writes a key; a key whose row has not
        // reached the snapshot yet stays pending until the reload that brings it.
        let user_pick: Rc<Cell<Option<Option<u64>>>> = Rc::new(Cell::new(None));
        let reveal = Rc::new(Cell::new(false));
        let apply_selection: Option<Rc<dyn Fn()>> = self.selection.as_ref().map(|sel| {
            let (key, conn, reveal) = (sel.key.clone(), conn.clone(), reveal.clone());
            Rc::new(move || {
                let wanted = day_reactive::untrack(|| key());
                let row = wanted.and_then(|k| conn.tokens_now().iter().position(|t| *t == k));
                let scroll = row.filter(|_| reveal.replace(false));
                // Posted, like `selected_rows`: a toolkit may still be applying the reload
                // that brought the row.
                day_reactive::on_main(move || {
                    day_core::list_set_selected(node, row.into_iter().collect());
                    if let Some(row) = scroll {
                        list_scroll_to_row(node, row, day_spec::RowAlign::Nearest, true);
                    }
                });
            }) as Rc<dyn Fn()>
        });
        if let Some(sel) = &self.selection {
            let (write, key_of) = (sel.write.clone(), sel.key_of.clone());
            let (conn, pick) = (conn.clone(), user_pick.clone());
            cx.on(node, move |ev| {
                let row = match ev {
                    Event::SelectionChanged(i) => conn.select_ref(*i as usize),
                    Event::SelectionSet(rows) => {
                        rows.first().and_then(|i| conn.select_ref(*i as usize))
                    }
                    _ => return,
                };
                let key = row.as_ref().map(|r| key_of(r));
                pick.set(Some(key));
                write(key);
            });
        }

        // A committed native move, deferred to the event drain (never run inside the platform's
        // drop callback): hand the app the same (from, to) the native side animated.
        if let Some(on_reorder) = self.reorder.as_ref().map(|r| r.moved.clone()) {
            cx.on(node, move |ev| {
                if let Event::ListReorder { from, to } = ev {
                    on_reorder(*from, *to);
                }
            });
        }

        // A committed native delete, deferred to the event drain (never run inside the
        // platform's swipe callback): hand the app the row the native side animated away.
        if let Some(on_delete) = self.delete.as_ref().map(|d| d.deleted.clone()) {
            cx.on(node, move |ev| {
                if let Event::ListDelete(index) = ev {
                    on_delete(*index);
                }
            });
        }

        // An activated swipe action, deferred to the event drain. The handlers live in
        // `SwipeAction`s the provider builds fresh per gesture, so re-pull the offer here to
        // find the one the user pressed. The provider is the single source of both the offer
        // and its handlers, and a state change between reveal and activation resolves to the
        // action the row now offers at that position.
        if self.swipe_leading.is_some() || self.swipe_trailing.is_some() {
            let (leading, trailing) = (self.swipe_leading.clone(), self.swipe_trailing.clone());
            cx.on(node, move |ev| {
                if let Event::ListSwipe {
                    index,
                    edge,
                    action,
                } = ev
                {
                    let provider = match edge {
                        day_spec::SwipeEdge::Leading => leading.as_ref(),
                        day_spec::SwipeEdge::Trailing => trailing.as_ref(),
                    };
                    if let Some(p) = provider
                        && let Some(a) = p(*index).get(*action)
                    {
                        (a.handler)();
                    }
                }
            });
        }

        // The viewport, as the native list reports it (docs/list.md "Visible rows"): the
        // visible range for the app, the distance to the end for `follow_end`, and the
        // end-reached edge.
        let track_viewport = self.scroll_state.is_some()
            || self.visible_rows.is_some()
            || self.follow_end.is_some()
            || self.end_reached.is_some();
        // The last distance from the viewport's end to the content's end; `None` until a host
        // says, which a host without `Cap::ListViewport` never does.
        let end_distance: Rc<Cell<Option<f64>>> = Rc::new(Cell::new(None));
        // `follow_end` scrolled to the end and the list has not reported arriving yet: the
        // distances it reports on the way there must not read as the reader leaving.
        let following = Rc::new(Cell::new(false));
        // `on_end_reached` fires on the way in, then waits for the end to leave or the rows
        // to change.
        let end_armed = Rc::new(Cell::new(true));
        let memory = self
            .scroll_state
            .map(|state| crate::scroll_state::RememberRows::mount(state, node, conn.clone()));
        let track_restore = memory.as_ref().is_some_and(|m| m.restoring());
        if track_viewport {
            let visible = self.visible_rows.take();
            let follow = self.follow_end;
            let reached = self.end_reached.take();
            let (distance, following, armed) =
                (end_distance.clone(), following.clone(), end_armed.clone());
            let conn = conn.clone();
            cx.on(node, move |event| {
                let (rows, end_distance) = match event {
                    Event::ListViewport { rows, end_distance } => (rows, end_distance),
                    // The reader took the list (docs/list.md "Following the end"): a followed
                    // scroll they interrupted is over, and until the list says where they
                    // stopped they count as away from the end.
                    Event::ListReaderScrolled => {
                        if let Some(memory) = &memory {
                            memory.interrupt();
                        }
                        following.set(false);
                        distance.set(Some(f64::INFINITY));
                        return;
                    }
                    _ => return,
                };
                if let Some(memory) = &memory
                    && !rows.is_empty()
                    && rows.start < conn.len()
                {
                    memory.report(conn.token_at(rows.start), rows.start, *end_distance);
                }
                if let Some(visible) = &visible {
                    visible.set_if_changed(rows.clone());
                }
                let Some(now) = *end_distance else {
                    return;
                };
                let near = follow.is_some_and(|threshold| now <= threshold);
                if near {
                    following.set(false);
                }
                if near || !following.get() {
                    distance.set(Some(now));
                }
                if let Some((threshold, reached)) = &reached {
                    if now > *threshold {
                        armed.set(true);
                    } else if !conn.is_empty() && armed.replace(false) {
                        reached();
                    }
                }
            });
        }
        let has_empty = self.empty.is_some();
        let driver = ListDriver {
            track_viewport,
            track_reader: self.follow_end.is_some() || track_restore,
            supplements: day_core::ListSupplements {
                header: self.header.take().map(slot_builder_plain),
                leading: self.leading.take().map(slot_builder_row),
                trailing: self.trailing.take().map(slot_builder_row),
                footer: self.footer.take().map(slot_builder_plain),
                empty: self.empty.take().map(slot_builder_plain),
                padding: self.content_padding,
                row_insets: self.row_insets,
            },
            row_height: self.row_height,
            len: {
                let conn = conn.clone();
                Box::new(move || conn.len())
            },
            token_at: {
                let conn = conn.clone();
                Box::new(move |i| conn.token_at(i))
            },
            build: slot_builder(
                conn.clone(),
                self.build_row.clone(),
                self.navigate,
                self.row_background,
            ),
            sections: self.sections.as_ref().map(|sections| ListSectionsDriver {
                key_at: {
                    let keys = section_keys.clone();
                    Box::new(move |i| keys.borrow().get(i).copied().unwrap_or_default())
                },
                build: slot_builder(conn.clone(), sections.header.clone(), false, None),
            }),
            delete: self.delete.as_ref().map(|delete| ListDeleteDriver {
                // Availability first (`Delete::enabled`), then the row's own guard.
                can_delete: {
                    let (guard, enabled) = (delete.guard.clone(), delete.enabled.clone());
                    Box::new(move |i| {
                        enabled.get_untracked() && guard.as_ref().is_none_or(|g| g(i))
                    })
                },
                // Commit: drop the row from the snapshot now (subsequent len/token_at/bind_row
                // serve the shorter list while the native removal animates), arm the echo skip,
                // and defer the app's callback.
                deleted: {
                    let (conn, echo, keys) =
                        (conn.clone(), pending_echo.clone(), section_keys.clone());
                    Box::new(move |index| {
                        if index >= conn.len() {
                            return;
                        }
                        conn.commit_delete(index);
                        if index < keys.borrow().len() {
                            keys.borrow_mut().remove(index);
                        }
                        *echo.borrow_mut() = Some(conn.tokens_now());
                        enqueue_event(rnode_to_id(node), Event::ListDelete(index));
                    })
                },
            }),
            reorder: self.reorder.as_ref().map(|reorder| ListReorderDriver {
                // The guard's verdict, encoded for the synchronous `can_move` callback:
                // accepted index or -1. Availability (`Reorder::enabled`) is asked first.
                can_move: {
                    let (guard, enabled) = (reorder.guard.clone(), reorder.enabled.clone());
                    Box::new(move |from, to| {
                        if !enabled.get_untracked() {
                            return -1;
                        }
                        match guard.as_ref().map(|g| g(from, to)) {
                            None | Some(ReorderVerdict::Allow) => to as i64,
                            Some(ReorderVerdict::Deny) => -1,
                            Some(ReorderVerdict::Retarget(i)) => i as i64,
                        }
                    })
                },
                // Commit: rotate the snapshot now (subsequent len/token_at/bind_row serve the
                // new order while the native move animates), arm the echo skip, and defer the
                // app's callback through the event queue.
                moved: {
                    let (conn, echo, keys) =
                        (conn.clone(), pending_echo.clone(), section_keys.clone());
                    Box::new(move |from, to| {
                        if from >= conn.len() || to >= conn.len() {
                            return;
                        }
                        conn.commit_move(from, to);
                        {
                            let mut keys = keys.borrow_mut();
                            if from < keys.len() && to < keys.len() {
                                let k = keys.remove(from);
                                keys.insert(to, k);
                            }
                        }
                        *echo.borrow_mut() = Some(conn.tokens_now());
                        enqueue_event(rnode_to_id(node), Event::ListReorder { from, to });
                    })
                },
            }),
            swipe: (self.swipe_leading.is_some() || self.swipe_trailing.is_some()).then(|| {
                ListSwipeDriver {
                    // The offer, stripped to data: labels + styling go to the toolkit; the
                    // handlers stay here, found again by index when the activation drains.
                    actions_at: {
                        let (leading, trailing) =
                            (self.swipe_leading.clone(), self.swipe_trailing.clone());
                        Box::new(move |i, edge| {
                            let provider = match edge {
                                day_spec::SwipeEdge::Leading => leading.as_ref(),
                                day_spec::SwipeEdge::Trailing => trailing.as_ref(),
                            };
                            provider.map_or_else(Vec::new, |p| {
                                p(i).iter()
                                    .map(|a| day_spec::ListSwipeAction {
                                        label: a.label.resolve(),
                                        destructive: a.destructive,
                                        tint: a.tint,
                                        symbol: a.symbol.clone(),
                                    })
                                    .collect()
                            })
                        })
                    },
                    // Commit: defer the app's handler through the event queue (never run it
                    // inside the native gesture callback).
                    performed: {
                        let conn = conn.clone();
                        Box::new(move |index, edge, action| {
                            if index >= conn.len() {
                                return;
                            }
                            enqueue_event(
                                rnode_to_id(node),
                                Event::ListSwipe {
                                    index,
                                    edge,
                                    action,
                                },
                            );
                        })
                    },
                }
            }),
        };
        install_list(node, driver);

        // With `follow_end`, the explicit jump to the end below is a followed scroll too.
        let jump_follows = (self.follow_end.is_some(), following.clone());
        // Keep the snapshot current and tell the native host to re-query on changes. The compute
        // is the tracked refresh; for a store source whose values flow through per-field
        // notifications, an unchanged row set skips the native reload entirely: a field edit
        // costs the one control it patched, not a visible-rows rebind.
        {
            let conn = conn.clone();
            let follow = self.follow_end;
            let sectioned = self.sections.is_some();
            let reselect = apply_selection.clone();
            let initial = {
                let refresh = refresh.clone();
                day_reactive::untrack(move || refresh())
            };
            // The native host attached against an empty snapshot (install_list ran before this
            // prime), so tell it the real row set now: reload, without the scroll a later
            // followed change gets. Skipping this rendered every list blank until its first data
            // change, while the synthetic rail kept passing: the walkthrough drove the driver
            // directly and never noticed.
            list_reload(node);
            // The rows the native host shows: what the next change is diffed against.
            let last: RefCell<(Vec<u64>, Vec<u64>)> = RefCell::new(initial);
            watch(
                move || refresh(),
                move |rows: &(Vec<u64>, Vec<u64>), _| {
                    let toks = &rows.0;
                    let pending = pending_echo.borrow_mut().take();
                    // A native delete that emptied a list with an empty state is no echo: the
                    // host has to be told about the row that takes the items' place.
                    let is_echo = pending.as_ref().is_some_and(|e| e == toks)
                        && !(has_empty && toks.is_empty());
                    let old = last.replace(rows.clone());
                    // A row moving to another section changes its header rows, not its tokens.
                    let unchanged = !conn.values_flow_by_reload() && old == *rows;
                    if old.0.len() != toks.len() {
                        end_armed.set(true);
                    }
                    // Where the reader was before this change (`follow_end`): a list that
                    // never reported is taken to be at its end.
                    let at_end = follow.is_some_and(|threshold| {
                        following.get() || end_distance.get().is_none_or(|d| d <= threshold)
                    });
                    if !is_echo && pending.is_some() {
                        // The native rows took a move or delete the app answered with some
                        // other order. The source's deltas describe the change from its order
                        // before the gesture, not from the rows on screen: reload instead.
                        let _ = conn.take_row_events();
                        list_reload(node);
                        if let Some(apply) = &reselect {
                            apply();
                        }
                    } else if !is_echo && !unchanged {
                        // A source that maintains its set incrementally says what changed;
                        // for any other, the old and new tokens are diffed into the same
                        // deltas (docs/list.md "Keyed updates").
                        let sync = match conn.take_row_events() {
                            Some(deltas) if !deltas.is_empty() => {
                                let count = deltas.len();
                                list_splice(node, deltas);
                                day_core::ListSync::Spliced(count)
                            }
                            Some(_) => day_core::ListSync::Unchanged,
                            None => day_core::list_sync(
                                node,
                                day_core::ListRows {
                                    tokens: &old.0,
                                    sections: sectioned.then_some(&old.1),
                                },
                                day_core::ListRows {
                                    tokens: toks,
                                    sections: sectioned.then_some(&rows.1),
                                },
                            ),
                        };
                        if at_end {
                            // New rows scroll into view; a row that only grew (a streamed
                            // reply) is kept in view without an animation per update.
                            following.set(true);
                            list_scroll_to_end(node, sync != day_core::ListSync::Unchanged);
                        }
                        // A reload drops the native selection, and a splice may have moved
                        // the bound row; put it back.
                        if let Some(apply) = &reselect {
                            apply();
                        }
                    } else {
                        // Consume events the host must not see twice (its own echo, or a
                        // change whose set landed identical).
                        let _ = conn.take_row_events();
                    }
                },
            );
        }

        // Imperative scroll-to-end: each `trigger.notify()` re-runs this watch (the trigger's
        // signal is the only tracked dep), whose callback scrolls the native list to its last row.
        // `watch` never fires for the initial run, so building the list does not force a scroll.
        if let Some(trigger) = self.scroll_to_end {
            let (follows, following) = jump_follows;
            watch(
                move || trigger.track(),
                move |(): &(), _| {
                    // A row that arrives while the jump is on its way is followed, as it is
                    // during a followed scroll: the reader asked for the end.
                    if follows {
                        following.set(true);
                    }
                    list_scroll_to_end(node, true);
                },
            );
        }

        // Programmatic scroll-to-row: every `Some(target)` write scrolls there and is then
        // consumed, the `scroll_target` contract (the initial build never scrolls).
        if let Some(command) = self.scroll_to_row {
            let RowCommand { pending, consume } = command;
            watch(
                move || pending(),
                move |target: &Option<RowTarget>, _| {
                    if let Some(to) = *target {
                        // Deferred one main-loop turn, as `scroll_target` is: a row appended
                        // in the same batch reaches the host before the scroll does.
                        day_reactive::on_main(move || {
                            list_scroll_to_row(node, to.row, to.align, to.animated);
                        });
                        consume(); // ready for the next command
                    }
                },
            );
        }

        // A reactive editing mode patches on change; the props carried the initial state.
        if let editing @ crate::Reactive::Dyn(_) =
            std::mem::replace(&mut self.editing, crate::Reactive::Const(false))
        {
            watch(
                move || editing.get(),
                move |on: &bool, old| {
                    if old.is_some() {
                        list_set_editing(node, *on);
                    }
                },
            );
        }

        // `.selection`: every key the app writes selects its row and scrolls it into view (once
        // the row is in the snapshot; see `apply`). The initial key and the user's own pick
        // select without scrolling.
        if let (Some(sel), Some(apply)) = (self.selection.take(), apply_selection) {
            let first = Cell::new(true);
            day_reactive::bind(
                move || (sel.key)(),
                move |key: &Option<u64>| {
                    let initial = first.replace(false);
                    // The user's own pick is applied too, unscrolled: a list with no selection of
                    // its own (Android's RecyclerView) paints only what Day records, and a native
                    // list re-selecting the row it shows is a no-op.
                    let picked = user_pick.take() == Some(*key);
                    reveal.set(!initial && !picked && key.is_some());
                    apply();
                },
            );
        }

        // An explicit selection binding owns the initial selection too. Reader layouts may
        // remount a list with an already-selected model item; skipping the initial apply
        // leaves the native table unselected until a later model change.
        if let Some(rows) = self.selected_rows {
            day_reactive::bind(
                move || rows(),
                move |rows: &Vec<usize>| {
                    // Selection and the row source may depend on the same model signal.
                    // Let the source publish/reload its snapshot before selecting its indexes.
                    let rows = rows.clone();
                    day_reactive::on_main(move || day_core::list_set_selected(node, rows));
                },
            );
        }
        node
    }
}

// ---------------------------------------------------------------------------
// Model-driven rows (feature "model", docs/model.md): a day-model store as a RowSource
// ---------------------------------------------------------------------------

#[cfg(feature = "model")]
mod model_rows {
    use super::*;
    use day_model::{Elem, Identified, Keyed, Source, Store};

    /// One recycled row's connection to its store: the slot a model list's row builder
    /// receives. `Copy`, and a day-model [`Source`], so `#[derive(Observable)]` accessors hang
    /// off it. `text_field(slot.name())` binds two-way and follows the slot to its next row
    /// when the cell recycles, because the slot resolves its row on every operation.
    pub struct ModelSlot<T: 'static> {
        store: Store<Keyed<T>>,
        cur: Signal<u64>,
    }

    impl<T> Clone for ModelSlot<T> {
        fn clone(&self) -> Self {
            *self
        }
    }
    impl<T> Copy for ModelSlot<T> {}

    impl<T: Identified + Clone + 'static> ModelSlot<T> {
        /// A slot pointed at `key`, for row sources implemented outside this crate (a live
        /// query). Application code receives slots from `list`/`each` instead.
        pub fn for_key(store: Store<Keyed<T>>, key: u64) -> ModelSlot<T> {
            ModelSlot {
                store,
                cur: Signal::new(key),
            }
        }
        /// The recycle write, for external row sources: point this slot at another key.
        pub fn rebind_key(&self, key: u64) {
            self.cur.set_if_changed(key);
        }
    }

    impl<T: Identified + 'static> ModelSlot<T> {
        /// The row's key right now, tracked, so a closure reading it follows recycling
        /// (a context-menu action captures the slot and acts on whichever row the cell shows
        /// when it runs).
        pub fn key(self) -> u64 {
            self.cur.get()
        }
        /// The current row as a plain element handle, for `exists()` guards or handing to
        /// code outside the row. Tracked via the slot, so it follows recycling too.
        pub fn item(self) -> Elem<T> {
            self.store.elem(self.cur.get())
        }
        fn elem_now(self) -> Elem<T> {
            self.store.elem(self.cur.get_untracked())
        }
    }

    impl<T: Identified + 'static> Source<T> for ModelSlot<T> {
        // The slot's location is wherever the cell currently sits, hence `DYNAMIC`.
        const DYNAMIC: bool = true;
        fn track_extra(self) {
            self.cur.track();
        }
        fn path(self) -> day_model::Path {
            self.elem_now().path()
        }
        fn node(self) -> day_model::NodeId {
            self.elem_now().node()
        }
        fn components(self, out: &mut Vec<u64>) {
            self.elem_now().components(out);
        }
        fn with_value_untracked<R>(self, f: impl FnOnce(Option<&T>) -> R) -> R {
            self.elem_now().with_value_untracked(f)
        }
        fn update_value(self, f: impl FnOnce(&mut T)) -> bool {
            self.elem_now().update_value(f)
        }
        fn bump_version(self) {
            self.elem_now().bump_version();
        }
    }

    /// A store row names itself by its key, so a store list binds [`List::selection`].
    impl<T: Identified + 'static> SelectionKey for Elem<T> {
        fn selection_key(&self) -> u64 {
            self.key()
        }
    }

    /// A store IS a row source: collection order, rows keyed by the store's own keys.
    impl<T: Identified + Clone + 'static> RowSource for Store<Keyed<T>> {
        type Slot = ModelSlot<T>;
        type Ref = Elem<T>;
        type Conn = StoreConn<T>;
        fn connect(self) -> StoreConn<T> {
            StoreConn {
                store: self,
                rows: None,
                keys: RefCell::new(Vec::new()),
            }
        }
    }

    /// A display projection over a store: `store.rows(move || ordered_keys())`. The projection
    /// is a tracked read of key ids: read only the fields the order depends on, and a write to
    /// any other field cannot re-run it.
    pub struct Rows<T: 'static> {
        store: Store<Keyed<T>>,
        f: Rc<dyn Fn() -> Vec<u64>>,
    }

    impl<T: Identified + Clone + 'static> RowSource for Rows<T> {
        type Slot = ModelSlot<T>;
        type Ref = Elem<T>;
        type Conn = StoreConn<T>;
        fn connect(self) -> StoreConn<T> {
            StoreConn {
                store: self.store,
                rows: Some(self.f),
                keys: RefCell::new(Vec::new()),
            }
        }
    }

    /// `store.rows(projection)`: the display-ordered row source for [`list()`]/[`each`].
    pub trait StoreRows<T: 'static> {
        fn rows(self, f: impl Fn() -> Vec<u64> + 'static) -> Rows<T>;
    }

    impl<T: Identified + Clone + 'static> StoreRows<T> for Store<Keyed<T>> {
        fn rows(self, f: impl Fn() -> Vec<u64> + 'static) -> Rows<T> {
            Rows {
                store: self,
                f: Rc::new(f),
            }
        }
    }

    /// The store connection: its snapshot is the display keys; no item is ever cloned.
    pub struct StoreConn<T: 'static> {
        store: Store<Keyed<T>>,
        rows: Option<Rc<dyn Fn() -> Vec<u64>>>,
        keys: RefCell<Vec<u64>>,
    }

    impl<T: Identified + Clone + 'static> RowConn for StoreConn<T> {
        type Slot = ModelSlot<T>;
        type Ref = Elem<T>;

        fn refresh(&self) -> Vec<u64> {
            let keys = match &self.rows {
                Some(f) => f(),
                None => self.store.keys(),
            };
            self.keys.borrow_mut().clone_from(&keys);
            keys
        }
        fn len(&self) -> usize {
            self.keys.borrow().len()
        }
        fn token_at(&self, index: usize) -> u64 {
            self.keys.borrow().get(index).copied().unwrap_or(0)
        }
        fn tokens_now(&self) -> Vec<u64> {
            self.keys.borrow().clone()
        }
        fn slot_at(&self, index: usize) -> Option<ModelSlot<T>> {
            let key = self.keys.borrow().get(index).copied()?;
            Some(ModelSlot {
                store: self.store,
                cur: Signal::new(key),
            })
        }
        fn rebind(&self, slot: &ModelSlot<T>, index: usize) {
            if let Some(key) = self.keys.borrow().get(index).copied() {
                // Values flow through the store's own notifications; the rebind is only the
                // key, and an unchanged key is a no-op.
                slot.cur.set_if_changed(key);
            }
        }
        fn select_ref(&self, index: usize) -> Option<Elem<T>> {
            let key = self.keys.borrow().get(index).copied()?;
            Some(self.store.elem(key))
        }
        fn values_flow_by_reload(&self) -> bool {
            false
        }
        fn commit_move(&self, from: usize, to: usize) {
            let mut keys = self.keys.borrow_mut();
            if from >= keys.len() || to >= keys.len() {
                return;
            }
            let k = keys.remove(from);
            keys.insert(to, k);
        }
        fn commit_delete(&self, index: usize) {
            let mut keys = self.keys.borrow_mut();
            if index >= keys.len() {
                return;
            }
            keys.remove(index);
        }
    }

    /// A hierarchy over a store: `store.tree(children_of)` (docs/tree.md). The projection
    /// maps a parent key (`None` = the root) to its ordered child keys, a tracked read, so
    /// re-parenting or re-ordering writes re-run it; tokens are the store's keys.
    pub struct StoreTree<T: 'static> {
        store: Store<Keyed<T>>,
        children: Rc<dyn Fn(Option<u64>) -> Vec<u64>>,
    }

    /// `store.tree(children_of)`: the hierarchical source for [`super::tree`].
    pub trait StoreTrees<T: 'static> {
        fn tree(self, children: impl Fn(Option<u64>) -> Vec<u64> + 'static) -> StoreTree<T>;
    }

    impl<T: Identified + Clone + 'static> StoreTrees<T> for Store<Keyed<T>> {
        fn tree(self, children: impl Fn(Option<u64>) -> Vec<u64> + 'static) -> StoreTree<T> {
            StoreTree {
                store: self,
                children: Rc::new(children),
            }
        }
    }

    impl<T: Identified + Clone + 'static> super::NodeSource for StoreTree<T> {
        type Slot = ModelSlot<T>;
        type Key = u64;
        type Conn = StoreTreeConn<T>;
        fn connect(self) -> StoreTreeConn<T> {
            StoreTreeConn {
                store: self.store,
                children: self.children,
                shape: RefCell::new(super::TreeShape::default()),
            }
        }
    }

    /// [`StoreTree`]'s connection: the derived shape; values flow through the store's own
    /// per-field notifications, so an unchanged shape skips the native reload entirely.
    pub struct StoreTreeConn<T: 'static> {
        store: Store<Keyed<T>>,
        children: Rc<dyn Fn(Option<u64>) -> Vec<u64>>,
        shape: RefCell<super::TreeShape>,
    }

    impl<T: Identified + Clone + 'static> super::TreeConn for StoreTreeConn<T> {
        type Slot = ModelSlot<T>;
        type Key = u64;

        fn refresh(&self) -> Vec<(u64, Option<u64>)> {
            let mut shape = super::TreeShape::default();
            let mut seen = HashSet::new();
            // Depth-first from the root, children pushed in reverse so walk order is
            // display order. `seen` guards a malformed parent graph from looping.
            let mut stack: Vec<(Option<u64>, u64)> = (self.children)(None)
                .into_iter()
                .rev()
                .map(|k| (None, k))
                .collect();
            while let Some((parent, key)) = stack.pop() {
                if !seen.insert(key) {
                    debug_assert!(false, "day: cycle or duplicate key in store tree");
                    continue;
                }
                shape.tokens.push(key);
                shape.parents.insert(key, parent);
                shape.children.entry(parent).or_default().push(key);
                for child in (self.children)(Some(key)).into_iter().rev() {
                    stack.push((Some(key), child));
                }
            }
            let fp = shape.fingerprint();
            *self.shape.borrow_mut() = shape;
            fp
        }
        fn tokens_now(&self) -> Vec<u64> {
            self.shape.borrow().tokens.clone()
        }
        fn children_len(&self, parent: Option<u64>) -> usize {
            self.shape
                .borrow()
                .children
                .get(&parent)
                .map_or(0, Vec::len)
        }
        fn child_token(&self, parent: Option<u64>, index: usize) -> u64 {
            self.shape
                .borrow()
                .children
                .get(&parent)
                .and_then(|v| v.get(index).copied())
                .unwrap_or(0)
        }
        fn parent_of(&self, token: u64) -> Option<Option<u64>> {
            self.shape.borrow().parents.get(&token).copied()
        }
        fn key_of(&self, token: u64) -> Option<u64> {
            self.shape
                .borrow()
                .parents
                .contains_key(&token)
                .then_some(token)
        }
        fn token_of(&self, key: &u64) -> u64 {
            *key
        }
        fn slot_for(&self, token: u64) -> Option<ModelSlot<T>> {
            self.shape
                .borrow()
                .parents
                .contains_key(&token)
                .then(|| ModelSlot::for_key(self.store, token))
        }
        fn rebind(&self, slot: &ModelSlot<T>, token: u64) {
            slot.rebind_key(token);
        }
        fn values_flow_by_reload(&self) -> bool {
            false
        }
    }
}

#[cfg(feature = "model")]
pub use model_rows::{ModelSlot, Rows, StoreRows, StoreTree, StoreTreeConn, StoreTrees};

// --- Typed builders, forwarded through `Decorated` (docs/api-style.md) ---

// ---------------------------------------------------------------------------
// `tree`: native hierarchical tree (docs/tree.md)
// ---------------------------------------------------------------------------

pub use day_spec::MoveVerdict;

/// A hierarchical row source for [`tree`]: the [`RowSource`] idea grown a parent per row.
/// Two implementations: [`branches`] (plain data) and a day-model store's
/// `store.tree(children_of)` (feature `model`).
pub trait NodeSource {
    /// What a row builder receives.
    type Slot: Copy + 'static;
    /// The app's identity currency: what selection, moves and expansion speak.
    type Key: Clone + Hash + Eq + 'static;
    type Conn: TreeConn<Slot = Self::Slot, Key = Self::Key>;
    fn connect(self) -> Self::Conn;
}

/// One tree's live connection to its data, held for the life of the [`tree`] that connected
/// it. All hierarchy queries are TOKEN-addressed (docs/tree.md): `None` = the root level.
pub trait TreeConn: 'static {
    type Slot: Copy + 'static;
    type Key: Clone + Hash + Eq + 'static;

    /// Refresh the snapshot and return the tree's shape: `(token, parent)` pairs in walk
    /// order. A tracked read: the enclosing watch re-runs exactly when something this read
    /// depends on changes.
    fn refresh(&self) -> Vec<(u64, Option<u64>)>;
    /// Every token in the current snapshot, walk order, no refresh and no tracking.
    fn tokens_now(&self) -> Vec<u64>;
    fn children_len(&self, parent: Option<u64>) -> usize;
    fn child_token(&self, parent: Option<u64>, index: usize) -> u64;
    /// `Some(parent)` for a known token (`Some(None)` = a root row), `None` for an unknown one.
    fn parent_of(&self, token: u64) -> Option<Option<u64>>;
    fn key_of(&self, token: u64) -> Option<Self::Key>;
    /// The token a key maps to (pure: no snapshot lookup).
    fn token_of(&self, key: &Self::Key) -> u64;
    /// A fresh slot for `token` (`None` on a stale mid-animation pull). Call inside the
    /// row's scope: plain-data slots allocate their signals here.
    fn slot_for(&self, token: u64) -> Option<Self::Slot>;
    /// Point an existing slot at `token`: the recycle write.
    fn rebind(&self, slot: &Self::Slot, token: u64);
    /// Whether row VALUES reach existing rows only through reload→rebind (see
    /// [`RowConn::values_flow_by_reload`]).
    fn values_flow_by_reload(&self) -> bool;
}

/// Plain-data tree rows: a flat items closure, a key per item, and a parent key per item
/// (`None` = a root row), as in `tree(branches(model::all, |n| n.id, |n| n.parent), row_view)`.
/// Children keep the items' own relative order; an item whose parent key is absent from the
/// set is treated as a root row rather than dropped.
pub fn branches<T, K>(
    f: impl Fn() -> Vec<T> + 'static,
    key_of: impl Fn(&T) -> K + 'static,
    parent_of: impl Fn(&T) -> Option<K> + 'static,
) -> Branches<T, K>
where
    T: Clone + 'static,
    K: Clone + Hash + Eq + 'static,
{
    Branches {
        f: Rc::new(f),
        key_of: Rc::new(key_of),
        parent_of: Rc::new(parent_of),
    }
}

/// A parent-key extractor (aliased for the fields below; clippy's type-complexity bound).
type ParentOf<T, K> = Rc<dyn Fn(&T) -> Option<K>>;

/// The plain-data [`NodeSource`] built by [`branches`].
pub struct Branches<T: 'static, K: 'static> {
    f: Rc<dyn Fn() -> Vec<T>>,
    key_of: Rc<dyn Fn(&T) -> K>,
    parent_of: ParentOf<T, K>,
}

impl<T: Clone + 'static, K: Clone + Hash + Eq + 'static> NodeSource for Branches<T, K> {
    type Slot = ItemSlot<T, K>;
    type Key = K;
    type Conn = BranchesConn<T, K>;
    fn connect(self) -> BranchesConn<T, K> {
        BranchesConn {
            f: self.f,
            key_of: self.key_of,
            parent_of: self.parent_of,
            snapshot: RefCell::new(Vec::new()),
            shape: RefCell::new(TreeShape::default()),
        }
    }
}

/// The derived children/parent indexes both connections maintain per refresh.
#[derive(Default)]
struct TreeShape {
    /// Walk-order tokens (parents before their children for a well-formed set).
    tokens: Vec<u64>,
    children: std::collections::HashMap<Option<u64>, Vec<u64>>,
    parents: std::collections::HashMap<u64, Option<u64>>,
    /// token → index into the flat snapshot (plain-data sources only).
    index_of: std::collections::HashMap<u64, usize>,
}

impl TreeShape {
    fn fingerprint(&self) -> Vec<(u64, Option<u64>)> {
        self.tokens
            .iter()
            .map(|t| (*t, self.parents.get(t).copied().flatten()))
            .collect()
    }
}

/// [`Branches`]' connection: the current data snapshot plus its derived shape.
pub struct BranchesConn<T: 'static, K: 'static> {
    f: Rc<dyn Fn() -> Vec<T>>,
    key_of: Rc<dyn Fn(&T) -> K>,
    parent_of: ParentOf<T, K>,
    snapshot: RefCell<Vec<T>>,
    shape: RefCell<TreeShape>,
}

impl<T: Clone + 'static, K: Clone + Hash + Eq + 'static> TreeConn for BranchesConn<T, K> {
    type Slot = ItemSlot<T, K>;
    type Key = K;

    fn refresh(&self) -> Vec<(u64, Option<u64>)> {
        let its = (self.f)();
        let mut shape = TreeShape::default();
        let toks: Vec<u64> = its.iter().map(|t| key_token(&(self.key_of)(t))).collect();
        let present: HashSet<u64> = toks.iter().copied().collect();
        for (i, item) in its.iter().enumerate() {
            let tok = toks[i];
            // A parent key outside the set roots the row rather than dropping it.
            let parent = (self.parent_of)(item)
                .map(|k| key_token(&k))
                .filter(|p| present.contains(p));
            shape.tokens.push(tok);
            shape.parents.insert(tok, parent);
            shape.children.entry(parent).or_default().push(tok);
            shape.index_of.insert(tok, i);
        }
        *self.snapshot.borrow_mut() = its;
        let fp = shape.fingerprint();
        *self.shape.borrow_mut() = shape;
        fp
    }
    fn tokens_now(&self) -> Vec<u64> {
        self.shape.borrow().tokens.clone()
    }
    fn children_len(&self, parent: Option<u64>) -> usize {
        self.shape
            .borrow()
            .children
            .get(&parent)
            .map_or(0, std::vec::Vec::len)
    }
    fn child_token(&self, parent: Option<u64>, index: usize) -> u64 {
        self.shape
            .borrow()
            .children
            .get(&parent)
            .and_then(|v| v.get(index).copied())
            .unwrap_or(0)
    }
    fn parent_of(&self, token: u64) -> Option<Option<u64>> {
        self.shape.borrow().parents.get(&token).copied()
    }
    fn key_of(&self, token: u64) -> Option<K> {
        let idx = self.shape.borrow().index_of.get(&token).copied()?;
        self.snapshot.borrow().get(idx).map(|t| (self.key_of)(t))
    }
    fn token_of(&self, key: &K) -> u64 {
        key_token(key)
    }
    fn slot_for(&self, token: u64) -> Option<ItemSlot<T, K>> {
        let idx = self.shape.borrow().index_of.get(&token).copied()?;
        let item = self.snapshot.borrow().get(idx).cloned()?;
        let key = (self.key_of)(&item);
        Some(ItemSlot {
            sig: Signal::new(item),
            key: Signal::new(key),
        })
    }
    fn rebind(&self, slot: &ItemSlot<T, K>, token: u64) {
        let Some(idx) = self.shape.borrow().index_of.get(&token).copied() else {
            return; // stale recycle token: skip, the next bind corrects it
        };
        let Some(item) = self.snapshot.borrow().get(idx).cloned() else {
            return;
        };
        slot.key.set((self.key_of)(&item));
        slot.sig.set(item);
    }
    fn values_flow_by_reload(&self) -> bool {
        true
    }
}

/// A native hierarchical tree (docs/tree.md): rows nest, disclose, and drag to a new parent.
/// The platform widget owns scrolling, disclosure and cell reuse; Day builds each visible row
/// once and *rebinds* it as cells recycle ([`list()`]'s contract, token-addressed). Gate its UI
/// on `Cap::Tree`: a backend without tree support renders nothing.
/// Drag-to-move for a [`tree`] (docs/tree.md): the handler that applies a committed
/// re-parent, an optional guard consulted while the drag is live, and whether the gesture is
/// offered right now. A tree is movable exactly when it carries one of these
/// (`tree(..).movable(Move::new(f))`). The [`list()`] counterpart is [`Reorder`].
#[must_use]
pub struct Move<K: 'static> {
    moved: TreeMoveFn<K>,
    guard: Option<TreeGuardFn<K>>,
    enabled: Reactive<bool>,
}

impl<K: 'static> Move<K> {
    /// `moved(key, parent, index)` runs after a committed move: `key` now sits under `parent`
    /// (`None` = the root) at `index` (`None` = dropped onto the parent: append). Apply the
    /// same re-parent to the backing data; its refresh reloads the tree. Runs at the next event
    /// drain, never inside the native drop callback.
    pub fn new(moved: impl Fn(K, Option<K>, Option<usize>) + 'static) -> Move<K> {
        Move {
            moved: Rc::new(moved),
            guard: None,
            enabled: Reactive::Const(true),
        }
    }
    /// Veto drops while the drag is live. The structural refusals (a row into itself, into
    /// its own descendant, into a leaf) are built in; this guard adds the app's own. Keep it
    /// pure: it runs inside the platform's drag callback.
    pub fn guard(
        mut self,
        g: impl Fn(&K, Option<&K>, Option<usize>) -> MoveVerdict + 'static,
    ) -> Move<K> {
        self.guard = Some(Rc::new(g));
        self
    }
    /// Whether the gesture is offered right now (default `true`): a constant or a reactive
    /// `bool`, read when the platform asks whether a drag may begin.
    pub fn enabled<M>(mut self, on: impl IntoReactive<bool, M>) -> Move<K> {
        self.enabled = on.into_reactive();
        self
    }
}

#[must_use]
pub struct TreePiece<S: NodeSource> {
    source: Option<S>,
    build_row: Rc<dyn Fn(S::Slot) -> AnyPiece>,
    row_height: RowHeight,
    indent: Option<f64>,
    section_headers: bool,
    on_expansion: Option<ExpansionFn<S::Key>>,
    expanded: Option<AnyBinding<HashSet<S::Key>>>,
    expandable: Option<KeyPredicate<S::Key>>,
    selected: Option<Rc<dyn Fn() -> Vec<S::Key>>>,
    on_selection: Option<SelectionKeysFn<S::Key>>,
    multi_select: bool,
    movable: bool,
    on_move: Option<TreeMoveFn<S::Key>>,
    move_guard: Option<TreeGuardFn<S::Key>>,
    type_ahead: Option<KeyTextFn<S::Key>>,
    reveal: Option<AnyBinding<Option<S::Key>>>,
    row_id: Option<KeyIdFn<S::Key>>,
    row_menu: Option<RowMenuEntriesFn<S::Key>>,
}

/// The committed-move callback, aliased for the field above.
type ExpansionFn<K> = Rc<dyn Fn(K, bool)>;
type TreeMoveFn<K> = Rc<dyn Fn(K, Option<K>, Option<usize>)>;
/// The live move guard, aliased for the field above.
type TreeGuardFn<K> = Rc<dyn Fn(&K, Option<&K>, Option<usize>) -> MoveVerdict>;
/// A per-key yes/no rule (`.expandable`), aliased for the field above.
type KeyPredicate<K> = Rc<dyn Fn(&K) -> bool>;
/// The full-selection callback (`.on_selection`), aliased for the field above.
type SelectionKeysFn<K> = Rc<dyn Fn(Vec<K>)>;
/// A per-key string (`.type_ahead`), aliased for the field above.
type KeyTextFn<K> = Rc<dyn Fn(&K) -> String>;
/// A registered identity per tree row, reevaluated on recycle.
type KeyIdFn<K> = Rc<dyn Fn(&K) -> day_core::ElementId>;
/// A row's summon-time context-menu builder (`.row_context_menu`), aliased for the field above.
type RowMenuEntriesFn<K> = Rc<dyn Fn(&K) -> Vec<MenuEntry>>;

/// Build a hierarchical tree from a [`NodeSource`] and a row builder:
/// `tree(branches(items_fn, key_of, parent_of), row_view)` for plain data,
/// `tree(store.tree(children_of), row_view)` for a day-model store.
pub fn tree<S, P>(source: S, build_row: impl Fn(S::Slot) -> P + 'static) -> TreePiece<S>
where
    S: NodeSource + 'static,
    P: Piece,
{
    TreePiece {
        source: Some(source),
        build_row: Rc::new(move |slot| AnyPiece::new(build_row(slot))),
        row_height: RowHeight::Automatic,
        indent: None,
        section_headers: false,
        on_expansion: None,
        expanded: None,
        expandable: None,
        selected: None,
        on_selection: None,
        multi_select: false,
        movable: false,
        on_move: None,
        move_guard: None,
        type_ahead: None,
        reveal: None,
        row_id: None,
        row_menu: None,
    }
}

#[day_macros::builder(TreeBuilder<S>)]
impl<S: NodeSource + 'static> TreePiece<S> {
    /// Row sizing: `Uniform(h)` (fastest) or `Automatic` (self-sizing).
    pub fn row_height(mut self, h: RowHeight) -> Self {
        self.row_height = h;
        self
    }
    /// Indentation per depth level, in points (unset = the platform's default step).
    pub fn indent(mut self, pts: f64) -> Self {
        self.indent = Some(pts);
        self
    }
    /// Render a two-level source as sections. Root branches are headings and cannot be
    /// selected; root leaves remain ordinary rows. Children must be leaves. This enables
    /// native `ExpandableListView` on Android, where arbitrary-depth trees are composed.
    pub fn section_headers(mut self) -> Self {
        self.section_headers = true;
        self
    }
    /// Reports an actual user/scripting disclosure change with the stable application key.
    /// Programmatic writes to `expanded` do not echo this callback.
    pub fn on_expansion(mut self, f: impl Fn(S::Key, bool) + 'static) -> Self {
        self.on_expansion = Some(Rc::new(f));
        self
    }
    /// The app-owned expansion set (docs/tree.md): the user's disclosure clicks update it,
    /// and the app writing it discloses/collapses the native rows. Persist it (or don't);
    /// it is plain state.
    pub fn expanded(mut self, set: impl Binding<HashSet<S::Key>>) -> Self {
        self.expanded = Some(AnyBinding::new(set));
        self
    }
    /// Which rows can hold children at all: what draws (or omits) the disclosure, and which
    /// rows a drop may land on. Defaults to "has children right now", which draws no
    /// disclosure on an empty group; a source with real branch/leaf kinds should say so.
    pub fn expandable(mut self, f: impl Fn(&S::Key) -> bool + 'static) -> Self {
        self.expandable = Some(Rc::new(f));
        self
    }
    /// Reactively sync the native selection to these keys (empty clears). Point it and
    /// [`Self::on_selection`] at one signal and selection is two-way, shared with anything
    /// else reading the same state.
    pub fn selected(mut self, f: impl Fn() -> Vec<S::Key> + 'static) -> Self {
        self.selected = Some(Rc::new(f));
        self
    }
    /// Called with the full selected key set (empty = cleared) whenever the user changes the
    /// selection.
    pub fn on_selection(mut self, f: impl Fn(Vec<S::Key>) + 'static) -> Self {
        self.on_selection = Some(Rc::new(f));
        self
    }
    /// Allow selecting several rows at once, where the toolkit supports it.
    pub fn multi_select(mut self) -> Self {
        self.multi_select = true;
        self
    }
    /// Let the user drag rows to a new parent/position with the platform's native mechanism,
    /// where the backend supports it (probe `Cap::TreeMove`): the tree is movable exactly when
    /// it carries a [`Move`], whose handler re-parents the app's data.
    ///
    /// ```ignore
    /// tree(nodes, row_view).movable(Move::new(move |key, parent, index| store.reparent(key, parent, index)))
    /// ```
    pub fn movable(mut self, mv: Move<S::Key>) -> Self {
        self.movable = true;
        self.on_move = Some(mv.moved);
        // Availability first (`Move::enabled`), then the app's guard, then the structural
        // refusals the driver adds.
        let enabled = mv.enabled;
        let guard = mv.guard;
        self.move_guard = Some(Rc::new(move |k: &S::Key, p: Option<&S::Key>, i| {
            if !enabled.get_untracked() {
                return MoveVerdict::Deny;
            }
            match &guard {
                Some(g) => g(k, p, i),
                None => MoveVerdict::Allow,
            }
        }));
        self
    }
    /// The row's type-ahead string (docs/tree.md): what native type-select matches against.
    /// Unset rows don't participate.
    pub fn type_ahead(mut self, f: impl Fn(&S::Key) -> String + 'static) -> Self {
        self.type_ahead = Some(Rc::new(f));
        self
    }
    /// Programmatic reveal: set the signal to `Some(key)` and the row scrolls into view with
    /// every ancestor expanded (through [`Self::expanded`], so the app sees the change).
    pub fn reveal(mut self, target: impl Binding<Option<S::Key>>) -> Self {
        self.reveal = Some(AnyBinding::new(target));
        self
    }
    /// A dayscript element id per row, from its key (docs/tree.md): re-applied on every
    /// recycle, so `tap`/`assert_text` address the row wherever its cell currently sits. It
    /// is also what the `expand:`/`tree_move:` steps resolve rows by.
    pub fn row_id(mut self, f: impl Fn(&S::Key) -> day_core::ElementId + 'static) -> Self {
        self.row_id = Some(Rc::new(f));
        self
    }
    /// A per-row context menu, built when the menu is summoned (docs/menus.md "Dynamic context
    /// menus"): right-click on desktop, long-press on touch. The closure receives the
    /// row's key and returns the menu to show; it may adjust the app's selection first (the
    /// convention: a summon outside the current selection selects that row). An empty
    /// result shows nothing for that row.
    pub fn row_context_menu(mut self, f: impl Fn(&S::Key) -> Vec<MenuEntry> + 'static) -> Self {
        self.row_menu = Some(Rc::new(f));
        self
    }

    /// The composed tree (docs/tree.md M2): on a backend without a native tree widget, the
    /// same piece flattens its visible rows onto [`list()`]; indentation and the disclosure
    /// chevron are day pieces inside each row, and selection rides the list's own machinery.
    /// The [`TreeDriver`] still installs on the returned node, so the dayscript
    /// `expand:`/`tree_move:` steps drive the composed tree exactly as they drive a native
    /// one (`attach_tree` is the no-op default off the native path; nothing pulls cells).
    fn build_composed(mut self, cx: &mut BuildCx) -> RNode {
        // The visible rows, in display order: a refresh (the tracked shape read) plus a DFS
        // that descends only into expanded rows. This is the list's row set.
        fn visible<C: TreeConn + ?Sized>(
            conn: &C,
            is_open: &dyn Fn(u64) -> bool,
            parent: Option<u64>,
            depth: u16,
            out: &mut Vec<(u64, u16)>,
        ) {
            for i in 0..conn.children_len(parent) {
                let t = conn.child_token(parent, i);
                out.push((t, depth));
                if is_open(t) {
                    visible(conn, is_open, Some(t), depth + 1, out);
                }
            }
        }
        /// Disclosure column width, and the default per-depth indent where the platform
        /// offers no native step to inherit.
        const CHEVRON_W: f64 = 24.0;
        const DEFAULT_INDENT: f64 = 14.0;

        let conn = Rc::new(self.source.take().expect("TreePiece built once").connect());
        // Expansion state: the app's key set when it owns one, else this token set. Both are
        // signals, so the flattener below re-runs on every disclosure however it arrives:
        // a chevron tap, the app writing its set, or a synthetic `expand:` step.
        let open_sig: Signal<HashSet<u64>> = Signal::new(HashSet::new());
        let expanded_sig = self.expanded;

        // Tracked when read inside a reactive closure.
        let is_open: Rc<dyn Fn(u64) -> bool> = {
            let conn = conn.clone();
            match expanded_sig {
                Some(sig) => Rc::new(move |t| match conn.key_of(t) {
                    Some(k) => sig.with(|s| s.contains(&k)),
                    None => false,
                }),
                None => Rc::new(move |t| open_sig.with(|s| s.contains(&t))),
            }
        };
        let set_open: Rc<dyn Fn(u64, bool)> = {
            let (conn, is_open, changed) =
                (conn.clone(), is_open.clone(), self.on_expansion.clone());
            Rc::new(move |t, on| {
                if day_reactive::untrack(|| is_open(t)) == on {
                    return;
                }
                let Some(key) = conn.key_of(t) else {
                    return;
                };
                if let Some(sig) = expanded_sig {
                    sig.update(|s| {
                        if on {
                            s.insert(key.clone());
                        } else {
                            s.remove(&key);
                        }
                    });
                } else {
                    open_sig.update(|s| {
                        if on {
                            s.insert(t);
                        } else {
                            s.remove(&t);
                        }
                    });
                }
                if let Some(f) = &changed {
                    f(key, on);
                }
            })
        };

        // "Can hold children": the app's branch/leaf rule, or "has children right now".
        let expandable_of: Rc<dyn Fn(u64) -> bool> = {
            let (conn, f) = (conn.clone(), self.expandable.clone());
            Rc::new(move |tok| match &f {
                Some(f) => conn.key_of(tok).is_some_and(|k| f(&k)),
                None => conn.children_len(Some(tok)) > 0,
            })
        };

        let flatten: Rc<dyn Fn() -> Vec<(u64, u16)>> = {
            let (conn, is_open) = (conn.clone(), is_open.clone());
            Rc::new(move || {
                let _shape = conn.refresh();
                let mut rows = Vec::new();
                visible(&*conn, &*is_open, None, 0, &mut rows);
                rows
            })
        };

        // Each physical row: indent shell → chevron + the user's row content. The rebind
        // watch re-points the user's slot, the depth cell, and the dayscript id whenever
        // the list recycles this cell onto another row.
        let step = self.indent.unwrap_or(DEFAULT_INDENT);
        let build_row = {
            let (conn, user_row, row_id) =
                (conn.clone(), self.build_row.clone(), self.row_id.clone());
            let (is_open, expandable_of, set_open) =
                (is_open.clone(), expandable_of.clone(), set_open.clone());
            let row_menu = self.row_menu.clone();
            move |slot: ItemSlot<(u64, u16), u64>| -> AnyPiece {
                let (token0, depth0) = day_reactive::untrack(|| slot.get());
                let Some(user_slot) = conn.slot_for(token0) else {
                    // A stale mid-reload pull: an empty row instead of a panic.
                    return AnyPiece::new(crate::spacer());
                };
                let depth = Rc::new(std::cell::Cell::new(f64::from(depth0)));
                let chevron = {
                    let (is_open, expandable_of) = (is_open.clone(), expandable_of.clone());
                    let (set_open, is_open_tap) = (set_open.clone(), is_open.clone());
                    let expandable_tap = expandable_of.clone();
                    // 0: a leaf, no glyph; 1: closed; 2: open.
                    let state = Rc::new(move || {
                        let t = slot.get().0;
                        u8::from(expandable_of(t)) * if is_open(t) { 2 } else { 1 }
                    });
                    let (closed, open) = (state.clone(), state);
                    crate::zstack((
                        when(move || closed() == 1, || tree_chevron(TREE_CHEVRON_CLOSED)),
                        when(move || open() == 2, || tree_chevron(TREE_CHEVRON_OPEN)),
                    ))
                    .width(CHEVRON_W)
                    .on_tap(move || {
                        let t = day_reactive::untrack(|| slot.get().0);
                        if expandable_tap(t) {
                            set_open(t, !day_reactive::untrack(|| is_open_tap(t)));
                        }
                    })
                };
                let content = crate::row((chevron, user_row(user_slot)));
                let shell = TreeRowShell {
                    depth: depth.clone(),
                    step,
                    content: AnyPiece::new(content),
                }
                .tweak({
                    let (conn, row_id) = (conn.clone(), row_id.clone());
                    move |n| {
                        let id_conn = conn.clone();
                        let set_ids = move |tok: u64| {
                            if let Some(rid) = &row_id
                                && let Some(k) = id_conn.key_of(tok)
                            {
                                with_tree(|t| t.set_id(n, rid(&k).as_str().to_owned()));
                            }
                        };
                        set_ids(token0);
                        watch(
                            move || slot.get(),
                            move |(tok, d), _| {
                                conn.rebind(&user_slot, *tok);
                                depth.set(f64::from(*d));
                                set_ids(*tok);
                            },
                        );
                    }
                });
                match &row_menu {
                    // The ordinary decorator: the dom backend arms its listener, and the
                    // composed presenter answers the summon. The key is read when the menu is
                    // summoned, so a recycled cell asks about the row it currently shows.
                    Some(f) => {
                        let (conn, f) = (conn.clone(), f.clone());
                        AnyPiece::new(shell.context_menu(move |_p: day_spec::Point| {
                            match conn.key_of(day_reactive::untrack(|| slot.get().0)) {
                                Some(k) => f(&k),
                                None => Vec::new(),
                            }
                        }))
                    }
                    None => AnyPiece::new(shell),
                }
            }
        };

        let section_header: Rc<dyn Fn(u64) -> bool> = {
            let (conn, expandable, sections) =
                (conn.clone(), expandable_of.clone(), self.section_headers);
            Rc::new(move |t| sections && conn.parent_of(t) == Some(None) && expandable(t))
        };
        let scroll_sig: Signal<Option<usize>> = Signal::new(None);
        let mut lst = list(
            items(
                {
                    let flatten = flatten.clone();
                    move || flatten()
                },
                |r: &(u64, u16)| r.0,
            ),
            build_row,
        )
        .row_height(self.row_height)
        .apply_if(self.multi_select, ListBuilder::multi_select)
        .scroll_to_row(scroll_sig);
        // A composed list may report a heading click. Reapply the last destination
        // selection even when the app's signal did not change, so headers never stay lit.
        let selected_tokens = Signal::new(Vec::<u64>::new());
        let selection_revision = Signal::new(0u64);
        if self.on_selection.is_some() || (self.section_headers && self.selected.is_some()) {
            let conn = conn.clone();
            let header = section_header.clone();
            let callback = self.on_selection.clone();
            lst = lst.on_selection(move |toks: Vec<u64>| {
                if toks.iter().any(|t| header(*t)) {
                    selection_revision.update(|r| *r += 1);
                    return;
                }
                selected_tokens.set(toks.clone());
                if let Some(f) = &callback {
                    f(toks.iter().filter_map(|t| conn.key_of(*t)).collect());
                }
            });
        }
        let mut repair_selection: Option<Rc<dyn Fn() -> Vec<usize>>> = None;
        if self.selected.is_some() || (self.section_headers && self.on_selection.is_some()) {
            let (conn, flatten, selected) = (conn.clone(), flatten.clone(), self.selected.clone());
            let section_header = section_header.clone();
            let rows: Rc<dyn Fn() -> Vec<usize>> = Rc::new(move || {
                let rows = flatten();
                let want: HashSet<u64> = match &selected {
                    Some(sel) => sel().iter().map(|k| conn.token_of(k)).collect(),
                    None => selected_tokens.get().into_iter().collect(),
                };
                rows.iter()
                    .enumerate()
                    .filter(|(_, r)| want.contains(&r.0) && !section_header(r.0))
                    .map(|(i, _)| i)
                    .collect()
            });
            repair_selection = Some(rows.clone());
            lst = lst.selected_rows(move || rows());
        }
        let node = lst.build(cx);
        if let Some(rows) = repair_selection {
            day_reactive::bind(
                move || selection_revision.get(),
                move |revision| {
                    if *revision != 0 {
                        let rows = day_reactive::untrack(|| rows());
                        day_reactive::on_main(move || day_core::list_set_selected(node, rows));
                    }
                },
            );
        }

        // Synthetic events (the dayscript `expand:` step, `tree_try_move`'s commit) land on
        // this node exactly as native ones land on a native tree.
        {
            let (on_move, conn_ev, set_open) =
                (self.on_move.clone(), conn.clone(), set_open.clone());
            cx.on(node, move |ev| match ev {
                Event::TreeExpanded { token, expanded } => set_open(*token, *expanded),
                Event::TreeMove {
                    token,
                    parent,
                    index,
                } => {
                    if let Some(f) = &on_move
                        && let Some(key) = conn_ev.key_of(*token)
                    {
                        f(key, parent.and_then(|p| conn_ev.key_of(p)), *index);
                    }
                }
                _ => {}
            });
        }

        // The driver: what `expand:`/`tree_move:` resolve rows and route moves through.
        let driver = TreeDriver {
            section_header: {
                let f = section_header.clone();
                Box::new(move |t| f(t))
            },
            row_height: self.row_height,
            children_len: {
                let conn = conn.clone();
                Box::new(move |p| conn.children_len(p))
            },
            child_token: {
                let conn = conn.clone();
                Box::new(move |p, i| conn.child_token(p, i))
            },
            expandable: {
                let f = expandable_of.clone();
                Box::new(move |t| f(t))
            },
            expanded: {
                let is_open = is_open.clone();
                Box::new(move |t| day_reactive::untrack(|| is_open(t)))
            },
            // Never pulled: no toolkit attaches to the composed tree, so no cell binds
            // arrive. The list's own driver owns the physical rows.
            build: Box::new(|_tok, _anchor| TreeBuiltRow {
                scope: Scope::child(),
                rebind: Rc::new(|_| {}),
            }),
            type_select_text: Box::new(|_| String::new()),
            resolve_row: {
                let (conn, row_id) = (conn.clone(), self.row_id.clone());
                Box::new(move |id| {
                    let rid = row_id.as_ref()?;
                    conn.tokens_now()
                        .into_iter()
                        .find(|t| conn.key_of(*t).is_some_and(|k| rid(&k).as_str() == id))
                })
            },
            row_menu: None,
            moves: self.movable.then(|| {
                let can = {
                    let (conn, expandable_of, guard) =
                        (conn.clone(), expandable_of.clone(), self.move_guard.clone());
                    move |tok: u64, parent: Option<u64>, index: Option<usize>| {
                        let Some(key) = conn.key_of(tok) else {
                            return MoveVerdict::Deny;
                        };
                        let parent_key = match parent {
                            Some(p) => {
                                if p == tok || !expandable_of(p) {
                                    return MoveVerdict::Deny;
                                }
                                let mut cur = Some(p);
                                while let Some(c) = cur {
                                    if c == tok {
                                        return MoveVerdict::Deny;
                                    }
                                    cur = conn.parent_of(c).flatten();
                                }
                                match conn.key_of(p) {
                                    Some(k) => Some(k),
                                    None => return MoveVerdict::Deny,
                                }
                            }
                            None => None,
                        };
                        match &guard {
                            Some(g) => g(&key, parent_key.as_ref(), index),
                            None => MoveVerdict::Allow,
                        }
                    }
                };
                let can_commit = can.clone();
                TreeMovesDriver {
                    can_move: Box::new(can),
                    moved: Box::new(move |t, p, i| {
                        if can_commit(t, p, i) == MoveVerdict::Deny {
                            return;
                        }
                        enqueue_event(
                            rnode_to_id(node),
                            Event::TreeMove {
                                token: t,
                                parent: p,
                                index: i,
                            },
                        );
                    }),
                }
            }),
        };
        install_tree(node, driver);

        // Reveal: expand every ancestor through the app-visible state, then scroll the
        // list to the row's flattened index.
        if let Some(sig) = self.reveal {
            let (conn, set_open, flatten) = (conn.clone(), set_open.clone(), flatten.clone());
            watch(
                move || sig.get(),
                move |key: &Option<S::Key>, _| {
                    let Some(key) = key else { return };
                    let tok = conn.token_of(key);
                    let mut cur = conn.parent_of(tok).flatten();
                    while let Some(p) = cur {
                        set_open(p, true);
                        cur = conn.parent_of(p).flatten();
                    }
                    let row = day_reactive::untrack(|| flatten())
                        .iter()
                        .position(|r| r.0 == tok);
                    if let Some(row) = row {
                        scroll_sig.set(Some(row));
                    }
                },
            );
        }

        node
    }
}

/// The composed tree row's indentation (docs/tree.md M2): offsets its single child by the
/// row's current depth × step. Depth lives in a `Cell` the rebind watch writes before the
/// cell's relayout, so a recycled row re-indents without rebuilding.
struct TreeIndent {
    depth: Rc<std::cell::Cell<f64>>,
    step: f64,
}

impl Layout for TreeIndent {
    fn measure(&self, cx: &mut dyn LayoutOps, children: &[RNode], p: Proposal) -> Size {
        let pad = self.depth.get() * self.step;
        let child_p = Proposal::new(p.width.map(|w| (w - pad).max(0.0)), p.height);
        let s = match children.first() {
            Some(&c) => cx.measure_child(c, child_p),
            None => Size::ZERO,
        };
        Size::new(s.width + pad, s.height)
    }
    fn place(&self, cx: &mut dyn LayoutOps, children: &[RNode], bounds: Rect) {
        if let Some(&c) = children.first() {
            let pad = (self.depth.get() * self.step).min(bounds.size.width);
            let inner = Size::new(bounds.size.width - pad, bounds.size.height);
            let _ = cx.measure_child(c, Proposal::exact(inner));
            cx.place_child(c, Rect::new(pad, 0.0, inner.width, inner.height));
        }
    }
}

/// One composed tree row: the [`TreeIndent`] wrapper around the chevron + user content,
/// grown to the cell's width so selection and taps span the row.
struct TreeRowShell {
    depth: Rc<std::cell::Cell<f64>>,
    step: f64,
    content: AnyPiece,
}

impl Piece for TreeRowShell {
    fn build(self, cx: &mut BuildCx) -> RNode {
        // Native, not layout-only: the row's dayscript id and its `.context_menu_fn` listener
        // both need a realized element to land on (a11y identifier; the dom's `contextmenu`
        // arm). A transparent container, like the decorators' layer nodes.
        let w = cx.native(
            kinds::CONTAINER,
            &ContainerProps {
                corner_radius: 0.0,
                clips: false,
                role: None,
                ..Default::default()
            },
            Rc::new(TreeIndent {
                depth: self.depth,
                step: self.step,
            }),
            Flex {
                grow_w: true,
                ..Default::default()
            },
            Boundary::No,
        );
        cx.under(w, |cx| {
            let _ = self.content.build(cx);
        });
        w
    }
}

impl<S: NodeSource + 'static> Piece for TreePiece<S> {
    fn build(mut self, cx: &mut BuildCx) -> RNode {
        // No native tree widget → the composed tree: the same piece contract flattened onto
        // [`list()`] (docs/tree.md M2). `Emulated` and `Unsupported` both take this path; the
        // composition needs nothing beyond the list machinery every backend carries.
        // Two-level-only native controls (Android) provide single selection. A
        // multi-select section source uses the full-tree path, composed where necessary.
        let cap = if self.section_headers && !self.multi_select {
            day_spec::Cap::TreeSections
        } else {
            day_spec::Cap::Tree
        };
        if day_core::capability(cap) != day_spec::Support::Native {
            return self.build_composed(cx);
        }
        let props = TreeProps {
            section_headers: self.section_headers,
            row_height: self.row_height,
            selectable: self.selected.is_some() || self.on_selection.is_some(),
            multi_select: self.multi_select,
            movable: self.movable,
            indent: self.indent,
        };
        let node = cx.leaf(
            kinds::TREE,
            &props,
            Flex {
                grow_w: true,
                grow_h: true,
                ..Default::default()
            },
        );

        let conn = Rc::new(self.source.take().expect("TreePiece built once").connect());

        // The driver's (and flattener's) view of expansion: token-keyed, updated from native
        // disclosure events and from every programmatic patch this piece issues, so it is
        // right whether or not the app owns an expansion signal.
        let open_tokens: Rc<RefCell<HashSet<u64>>> = Rc::new(RefCell::new(HashSet::new()));

        // "Can hold children": the app's branch/leaf rule, or "has children right now".
        let expandable_of: Rc<dyn Fn(u64) -> bool> = {
            let (conn, f) = (conn.clone(), self.expandable.clone());
            Rc::new(move |tok| match &f {
                Some(f) => conn.key_of(tok).is_some_and(|k| f(&k)),
                None => conn.children_len(Some(tok)) > 0,
            })
        };

        let section_header: Rc<dyn Fn(u64) -> bool> = {
            let (conn, expandable, sections) =
                (conn.clone(), expandable_of.clone(), self.section_headers);
            Rc::new(move |t| sections && conn.parent_of(t) == Some(None) && expandable(t))
        };
        // Native events → app state.
        {
            let (on_selection, expanded_sig) = (self.on_selection.clone(), self.expanded);
            let (on_move, conn_ev, open) =
                (self.on_move.clone(), conn.clone(), open_tokens.clone());
            let changed = self.on_expansion.clone();
            let header = section_header.clone();
            cx.on(node, move |ev| match ev {
                Event::TreeSelection(tokens) => {
                    if let Some(f) = &on_selection {
                        f(tokens
                            .iter()
                            .filter(|t| !header(**t))
                            .filter_map(|t| conn_ev.key_of(*t))
                            .collect());
                    }
                }
                Event::TreeExpanded { token, expanded } => {
                    let Some(key) = conn_ev.key_of(*token) else {
                        return;
                    };
                    let was = expanded_sig.map_or_else(
                        || open.borrow().contains(token),
                        |sig| day_reactive::untrack(|| sig.with(|s| s.contains(&key))),
                    );
                    if was == *expanded {
                        return;
                    }
                    if let Some(sig) = &expanded_sig {
                        // The app's set follows the disclosure, and the expansion watch
                        // derives the patch. The record does not move here: for a native
                        // click the patch is a redundant no-op, and for a synthetic event
                        // (the dayscript `expand:` step) it is the very thing that discloses
                        // the row; pre-moving the record swallowed it.
                        if let Some(key) = conn_ev.key_of(*token) {
                            sig.update(|set| {
                                if *expanded {
                                    set.insert(key.clone());
                                } else {
                                    set.remove(&key);
                                }
                            });
                        }
                    } else {
                        // No app signal: this record IS the expansion state.
                        // The native tree is told too: a no-op after a native click, and for a
                        // synthetic event (the dayscript `expand:` step) the disclosure itself,
                        // which recording alone never showed.
                        if *expanded {
                            open.borrow_mut().insert(*token);
                        } else {
                            open.borrow_mut().remove(token);
                        }
                        day_core::tree_set_expanded(node, *token, *expanded);
                    }
                    if let Some(f) = &changed {
                        f(key, *expanded);
                    }
                }
                Event::TreeMove {
                    token,
                    parent,
                    index,
                } => {
                    if let Some(f) = &on_move
                        && let Some(key) = conn_ev.key_of(*token)
                    {
                        f(key, parent.and_then(|p| conn_ev.key_of(p)), *index);
                    }
                }
                _ => {}
            });
        }

        // The type-erased driver day-core drives on cell pulls (docs/tree.md).
        let driver = TreeDriver {
            section_header: {
                let f = section_header.clone();
                Box::new(move |t| f(t))
            },
            row_height: self.row_height,
            children_len: {
                let conn = conn.clone();
                Box::new(move |p| conn.children_len(p))
            },
            child_token: {
                let conn = conn.clone();
                Box::new(move |p, i| conn.child_token(p, i))
            },
            expandable: {
                let f = expandable_of.clone();
                Box::new(move |t| f(t))
            },
            expanded: {
                let open = open_tokens.clone();
                Box::new(move |t| open.borrow().contains(&t))
            },
            build: {
                let (conn, build_row, row_id) =
                    (conn.clone(), self.build_row.clone(), self.row_id.clone());
                Box::new(move |token, anchor| {
                    let scope = Scope::child();
                    let (conn, build_row, row_id) =
                        (conn.clone(), build_row.clone(), row_id.clone());
                    let rebind = scope.enter(move || {
                        // Native callbacks can deliver a stale token mid-animation; an
                        // unknown pull yields an empty row instead of panicking.
                        let Some(slot) = conn.slot_for(token) else {
                            return Rc::new(|_: u64| {}) as Rc<dyn Fn(u64)>;
                        };
                        let mut rowcx = BuildCx::new(anchor);
                        let root = build_row(slot).build(&mut rowcx);
                        if let Some(rid) = &row_id
                            && let Some(k) = conn.key_of(token)
                        {
                            with_tree(|t| t.set_id(root, rid(&k).as_str().to_owned()));
                        }
                        // Rebind on recycle: point the slot (and the row's element id) at
                        // the cell's new row.
                        Rc::new(move |tok: u64| {
                            conn.rebind(&slot, tok);
                            if let Some(rid) = &row_id
                                && let Some(k) = conn.key_of(tok)
                            {
                                with_tree(|t| t.set_id(root, rid(&k).as_str().to_owned()));
                            }
                        }) as Rc<dyn Fn(u64)>
                    });
                    TreeBuiltRow { scope, rebind }
                })
            },
            type_select_text: {
                let (conn, f) = (conn.clone(), self.type_ahead.clone());
                Box::new(move |tok| match &f {
                    Some(f) => conn.key_of(tok).map_or_default(|k| f(&k)),
                    None => String::new(),
                })
            },
            resolve_row: {
                let (conn, row_id) = (conn.clone(), self.row_id.clone());
                Box::new(move |id| {
                    let rid = row_id.as_ref()?;
                    conn.tokens_now()
                        .into_iter()
                        .find(|t| conn.key_of(*t).is_some_and(|k| rid(&k).as_str() == id))
                })
            },
            row_menu: self.row_menu.clone().map(|f| {
                // Per-summon lowering in its own scope, disposed when the next summon (or
                // the tree's teardown) replaces it: the `context_menu_fn` rule.
                let conn = conn.clone();
                let last: Rc<RefCell<Option<Scope>>> = Rc::default();
                {
                    let last = last.clone();
                    Scope::current().on_cleanup(move || {
                        if let Some(s) = last.borrow_mut().take() {
                            s.dispose();
                        }
                    });
                }
                Box::new(move |tok: u64| {
                    let Some(key) = conn.key_of(tok) else {
                        return Vec::new();
                    };
                    if let Some(s) = last.borrow_mut().take() {
                        s.dispose();
                    }
                    let scope = Scope::child();
                    let items = scope.enter(|| crate::menus::lower_menu_scoped(f(&key)));
                    *last.borrow_mut() = Some(scope);
                    items
                }) as day_core::tree_driver::RowMenuFn
            }),
            moves: self.movable.then(|| {
                // The live verdict: structural refusals first (a row into itself, into its
                // own descendant, into a leaf, or addressing anything unknown), then the
                // app's guard.
                let can = {
                    let (conn, expandable_of, guard) =
                        (conn.clone(), expandable_of.clone(), self.move_guard.clone());
                    move |tok: u64, parent: Option<u64>, index: Option<usize>| {
                        let Some(key) = conn.key_of(tok) else {
                            return MoveVerdict::Deny;
                        };
                        let parent_key = match parent {
                            Some(p) => {
                                if p == tok || !expandable_of(p) {
                                    return MoveVerdict::Deny;
                                }
                                // Walk p's ancestors: dropping into one's own subtree.
                                let mut cur = Some(p);
                                while let Some(c) = cur {
                                    if c == tok {
                                        return MoveVerdict::Deny;
                                    }
                                    cur = conn.parent_of(c).flatten();
                                }
                                match conn.key_of(p) {
                                    Some(k) => Some(k),
                                    None => return MoveVerdict::Deny,
                                }
                            }
                            None => None,
                        };
                        match &guard {
                            Some(g) => g(&key, parent_key.as_ref(), index),
                            None => MoveVerdict::Allow,
                        }
                    }
                };
                let can_commit = can.clone();
                TreeMovesDriver {
                    can_move: Box::new(can),
                    // Commit: defer the app's callback through the event queue; its own data
                    // write drives the reload (docs/tree.md).
                    moved: Box::new(move |t, p, i| {
                        if can_commit(t, p, i) == MoveVerdict::Deny {
                            return;
                        }
                        enqueue_event(
                            rnode_to_id(node),
                            Event::TreeMove {
                                token: t,
                                parent: p,
                                index: i,
                            },
                        );
                    }),
                }
            }),
        };
        install_tree(node, driver);

        // Prime the snapshot, tell the native host, and re-assert expansion + selection by
        // token after every shape change (docs/tree.md: a reload must not silently collapse
        // the tree or drop its selection).
        let apply_expansion = {
            let (conn, open) = (conn.clone(), open_tokens.clone());
            let expanded_sig = self.expanded;
            move || {
                let desired: HashSet<u64> = match &expanded_sig {
                    Some(sig) => {
                        let conn = &conn;
                        sig.get_untracked()
                            .iter()
                            .map(|k| conn.token_of(k))
                            .collect()
                    }
                    None => open.borrow().clone(),
                };
                let present: HashSet<u64> = conn.tokens_now().into_iter().collect();
                // Parents before children: a backend may not record a disclosure for a row
                // whose ancestor is still collapsed.
                let mut ordered: Vec<u64> = desired
                    .iter()
                    .filter(|t| present.contains(t))
                    .copied()
                    .collect();
                let depth_of = |mut t: u64| {
                    let mut d = 0usize;
                    while let Some(Some(p)) = conn.parent_of(t) {
                        d += 1;
                        t = p;
                    }
                    d
                };
                ordered.sort_by_key(|t| depth_of(*t));
                for t in ordered {
                    tree_set_expanded(node, t, true);
                }
                open.borrow_mut().clone_from(&desired);
            }
        };
        let apply_selection = {
            let (conn, selected) = (conn.clone(), self.selected.clone());
            move || {
                if let Some(sel) = &selected {
                    let keys = day_reactive::untrack(|| sel());
                    let toks: Vec<u64> = keys.iter().map(|k| conn.token_of(k)).collect();
                    tree_set_selected(node, toks);
                }
            }
        };
        {
            let conn2 = conn.clone();
            let initial = {
                let conn = conn.clone();
                day_reactive::untrack(move || conn.refresh())
            };
            // The native host attached against an empty snapshot: tell it the real node set
            // now, then disclose the initially-expanded rows (see the list's prime for why
            // skipping this renders blank while the synthetic rail keeps passing).
            tree_reload(node);
            apply_expansion();
            apply_selection();
            let last: RefCell<Vec<(u64, Option<u64>)>> = RefCell::new(initial);
            let (apply_expansion, apply_selection) =
                (apply_expansion.clone(), apply_selection.clone());
            let conn3 = conn.clone();
            watch(
                move || conn2.refresh(),
                move |shape: &Vec<(u64, Option<u64>)>, _| {
                    let unchanged = !conn3.values_flow_by_reload() && *last.borrow() == *shape;
                    (*last.borrow_mut()).clone_from(shape);
                    if unchanged {
                        return;
                    }
                    tree_reload(node);
                    apply_expansion();
                    apply_selection();
                },
            );
        }

        // App expansion signal → native disclosure (delta patches; redundant ones no-op).
        if let Some(sig) = self.expanded {
            let (conn, open) = (conn.clone(), open_tokens.clone());
            watch(
                move || sig.get(),
                move |set: &HashSet<S::Key>, _| {
                    let desired: HashSet<u64> = set.iter().map(|k| conn.token_of(k)).collect();
                    let current = open.borrow().clone();
                    for t in desired.difference(&current) {
                        tree_set_expanded(node, *t, true);
                    }
                    for t in current.difference(&desired) {
                        tree_set_expanded(node, *t, false);
                    }
                    open.borrow_mut().clone_from(&desired);
                },
            );
        }

        // Programmatic selection sync (`watch`, so the initial build doesn't clobber a
        // toolkit-default selection; the prime above already applied it once).
        if let Some(sel) = self.selected.clone() {
            let conn = conn.clone();
            watch(
                move || sel(),
                move |keys: &Vec<S::Key>, _| {
                    let toks: Vec<u64> = keys.iter().map(|k| conn.token_of(k)).collect();
                    tree_set_selected(node, toks);
                },
            );
        }

        // Reveal: expand every ancestor (native + the app's signal), then scroll.
        if let Some(sig) = self.reveal {
            let (conn, open, expanded_sig) = (conn.clone(), open_tokens.clone(), self.expanded);
            watch(
                move || sig.get(),
                move |key: &Option<S::Key>, _| {
                    let Some(key) = key else { return };
                    let tok = conn.token_of(key);
                    let mut ancestors = Vec::new();
                    let mut cur = conn.parent_of(tok).flatten();
                    while let Some(p) = cur {
                        ancestors.push(p);
                        cur = conn.parent_of(p).flatten();
                    }
                    for p in ancestors.iter().rev() {
                        tree_set_expanded(node, *p, true);
                        open.borrow_mut().insert(*p);
                        if let Some(sig) = &expanded_sig
                            && let Some(k) = conn.key_of(*p)
                        {
                            sig.update(|set| {
                                set.insert(k.clone());
                            });
                        }
                    }
                    tree_reveal(node, tok);
                },
            );
        }

        node
    }
}

// ---------------------------------------------------------------------------
// The test host (docs/testing.md)
// ---------------------------------------------------------------------------

/// The root of an app's test build: `content` normally, and while `day test` drives a GUI
/// case, that case's page alone, built fresh for the case and disposed when the next one
/// starts. One page mounted at a time is what keeps one case's ids, signals and resident
/// native views out of the next one's way.
///
/// ```ignore
/// pub fn root() -> impl Piece {
///     day::test_host(|| my_app_root())
/// }
/// ```
///
/// A panic while the case's page is built is caught here and reported as the case's failure;
/// the host shows the message in its place.
pub fn test_host<P: Piece>(content: impl Fn() -> P + 'static) -> impl Piece {
    let content = Rc::new(content);
    piece_fn(move |cx| {
        // Bumped whenever the engine changes the active case: a new key is a new `each` row,
        // so the old page's scope is disposed and the new one builds from scratch.
        let generation = Signal::new(0u64);
        day_core::conformance::set_host(Some(Rc::new(move || generation.update(|g| *g += 1))));
        Scope::current().on_cleanup(|| day_core::conformance::set_host(None));
        each(
            items(move || vec![generation.get()], |g: &u64| *g),
            move |_| match day_core::conformance::active() {
                Some(case) => guarded_page(case),
                None => AnyPiece::new(content()),
            },
        )
        .build(cx)
    })
}

/// A case's page, built with a panic caught and recorded rather than taking the app down.
/// Also what a browsing view of the cases shows (the conformance app's navigation).
pub fn guarded_page(case: day_core::conformance::Case) -> AnyPiece {
    AnyPiece::new(piece_fn(move |cx| {
        let built = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            case.build_page().map(|page| page.build(&mut *cx))
        }));
        match built {
            Ok(Some(root)) => root,
            Ok(None) => crate::label("").build(cx),
            Err(payload) => {
                let message = day_core::conformance::panic_message(payload.as_ref());
                day_core::conformance::note_page_panic(message.clone());
                crate::label(format!("panicked: {message}")).build(cx)
            }
        }
    }))
}

#[cfg(feature = "conformance")]
pub(crate) mod conformance {
    use day_core::conformance::{Case, Drive, Fail, FrameExpect};
    use day_geometry::Insets;
    use day_reactive::Signal;
    use day_spec::props::RowHeight;
    use day_spec::{Cap, Font, kinds};

    use crate::*;

    /// A list of the given names, each row a label with the id `row:<name>`.
    fn names_list(names: Signal<Vec<String>>) -> List<Items<String, String>> {
        list(
            items(move || names.get(), |n: &String| n.clone()),
            |row: ItemSlot<String, String>| {
                // A reactive id, before the padding: a recycled cell rebinds to other rows, and
                // the id must name the label rather than its wrapper.
                label(move || row.get())
                    .id_of(move || day_core::id!(conformance_row, row.get()))
                    .padding(Insets::symmetric(12.0, 6.0))
            },
        )
        .row_height(RowHeight::Uniform(32.0))
    }

    fn names(list: &[&str]) -> Signal<Vec<String>> {
        Signal::new(list.iter().map(std::string::ToString::to_string).collect())
    }

    /// A list item realizes as the platform's own row content (docs/list.md "List items"),
    /// and its check mark follows its source in place.
    #[day_macros::test(day_core)]
    fn list_items_show_their_parts() -> Case {
        Case::new()
            .proves(kinds::LIST_ITEM)
            .proves_cap(Cap::ListItem)
            .requires(Cap::ListItem)
            .page(|| {
                let done = Signal::new(false);
                let rows = names(&["Milk", "Bread"]);
                column((
                    button("Done")
                        .action(move || done.update(|d| *d = !*d))
                        .id(day_core::id!(toggle_done)),
                    list(
                        items(move || rows.get(), |n: &String| n.clone()),
                        move |row: ItemSlot<String, String>| {
                            list_item(move || row.get())
                                .subtitle("aisle 4")
                                .checked(move || done.get())
                                .id_of(move || day_core::id!(conformance_item, row.get()))
                        },
                    )
                    .height(200.0),
                ))
            })
            .drive(|d: Drive| async move {
                d.assert_visible("conformance_item:Milk").await?;
                d.tap("toggle_done").await?;
                d.assert_visible("conformance_item:Bread").await
            })
    }

    /// A list realizes a native cell for each row, showing the row's content.
    #[day_macros::test(day_core)]
    fn list_rows_realize() -> Case {
        Case::new()
            .proves_duty("attach_list")
            .proves_duty("adopt")
            .proves(kinds::LIST)
            .proves(kinds::LIST_CELL)
            .page(|| {
                names_list(names(&["Alpha", "Beta", "Gamma"]))
                    .id(day_core::id!(list))
                    .height(200.0)
            })
            .drive(|d: Drive| async move {
                d.assert_text("conformance_row:Alpha", "Alpha").await?;
                d.assert_text("conformance_row:Gamma", "Gamma").await
            })
    }

    /// A row added to the source appears in the native list; one removed goes away.
    #[day_macros::test(day_core)]
    fn list_follows_source() -> Case {
        Case::new()
            .proves_duty("release")
            .proves(kinds::LIST)
            .page(|| {
                let rows = names(&["Alpha", "Beta"]);
                column((
                    button("Add")
                        .action(move || rows.update(|v| v.push("Delta".into())))
                        .id(day_core::id!(add)),
                    button("Drop")
                        .action(move || rows.update(|v| v.retain(|n| n != "Alpha")))
                        .id(day_core::id!(drop)),
                    names_list(rows).id(day_core::id!(list)).height(200.0),
                ))
            })
            .drive(|d: Drive| async move {
                d.assert_missing("conformance_row:Delta").await?;
                d.tap("add").await?;
                d.assert_text("conformance_row:Delta", "Delta").await?;
                d.tap("drop").await?;
                d.assert_missing("conformance_row:Alpha").await?;
                d.assert_text("conformance_row:Beta", "Beta").await
            })
    }

    /// Synthetic fixture: appending and scrolling in one event must apply the native insert
    /// before scrolling. UIKit used to scroll against its old count and throw an exception.
    #[day_macros::test(day_core)]
    fn list_append_then_scroll() -> Case {
        Case::new()
            .proves(kinds::LIST)
            .page(|| {
                let rows = names(&[]);
                let scroll = Signal::new(None);
                column((
                    button("Append").id(day_core::id!(append)).action(move || {
                        rows.update(|rows| rows.push(format!("Item {}", rows.len())));
                        scroll.set(Some(rows.with(|rows| rows.len() - 1)));
                    }),
                    names_list(rows)
                        .scroll_to_row(scroll)
                        .id(day_core::id!(list))
                        .height(120.0),
                ))
            })
            .drive(|d: Drive| async move {
                // Start empty, then grow past the viewport to prove the scroll actually runs.
                for index in 0..8 {
                    d.tap("append").await?;
                    d.assert_visible(&format!("conformance_row:Item%20{index}"))
                        .await?;
                }
                Ok(())
            })
    }

    /// The rows of the self-sizing fixture, in order: key, font, text.
    const SIZED: [(&str, Font, &str); 5] = [
        ("small", Font::Caption2, "Small print"),
        ("large", Font::LargeTitle, "Large"),
        ("body", Font::Body, "Body text"),
        (
            "wrap",
            Font::Footnote,
            "A footnote long enough to wrap onto three lines or more in a narrow list, \
             whatever the platform's type scale, so its row is several lines tall",
        ),
        ("end", Font::Body, "End"),
    ];

    /// The text the `body` row grows to: several lines at any platform's type scale.
    const GROWN: &str = "Body text that grew long enough to wrap onto several lines, \
        the way a row does when its content changes after it was first sized";

    /// A self-sizing list of [`SIZED`] rows, each a bare label with the id `sized:<key>`, so
    /// the label's frame is the row's whole height. `grown` swaps the `body` row's text.
    fn sized_list(grown: Signal<bool>) -> List<Items<&'static str, &'static str>> {
        list(
            items(|| SIZED.iter().map(|r| r.0).collect(), |k: &&str| *k),
            move |slot: ItemSlot<&'static str, &'static str>| {
                // A label's font is fixed at build, and cells recycle: one arm per font, only
                // the slot's own one built.
                let arm = |key: &'static str, font: Font, text: &'static str| {
                    when(
                        move || slot.get() == key,
                        move || {
                            label(move || {
                                if key == "body" && grown.get() {
                                    GROWN.to_string()
                                } else {
                                    text.to_string()
                                }
                            })
                            .font(font)
                            .id_of(move || day_core::id!(sized, slot.get()))
                        },
                    )
                };
                let [a, b, c, d, e] = SIZED;
                column((
                    arm(a.0, a.1, a.2),
                    arm(b.0, b.1, b.2),
                    arm(c.0, c.1, c.2),
                    arm(d.0, d.1, d.2),
                    arm(e.0, e.1, e.2),
                ))
                .spacing(0.0)
            },
        )
        .row_height(RowHeight::Automatic)
        .no_separators()
    }

    /// One `sized:` row as laid out: its label's Day height, the height Day gave the row around
    /// it, and the row's native top, in window points.
    struct SizedRow {
        key: &'static str,
        content: f64,
        row: f64,
        top: f64,
    }

    /// Every `sized:` row, in row order.
    ///
    /// The row's height is its cell anchor's Day frame, not the label's: Day lays a row inside
    /// the platform's margins and holds it at the platform's minimum height (docs/list.md "Row
    /// metrics"), so a caption row is taller than its text by more than a large-title row is.
    fn sized_rows() -> Result<Vec<SizedRow>, Fail> {
        day_core::try_with_tree(|t| {
            SIZED
                .iter()
                .map(|(key, ..)| {
                    let id = format!("sized:{key}");
                    let node = t
                        .find_by_id(&id)
                        .ok_or_else(|| Fail(format!("no element {id:?}")))?;
                    let content = t
                        .node_frame(node)
                        .ok_or_else(|| Fail(format!("{id:?} has no Day frame")))?;
                    let mut anchor = node;
                    while t.node_kind(anchor) != Some(kinds::LIST_CELL) {
                        anchor = t
                            .parent_of(anchor)
                            .ok_or_else(|| Fail(format!("{id:?} is not inside a list cell")))?;
                    }
                    let row = t
                        .node_frame(anchor)
                        .ok_or_else(|| Fail(format!("{id:?}'s row has no Day frame")))?;
                    let native = t
                        .read_native(node)
                        .and_then(|n| n.frame)
                        .ok_or_else(|| Fail(format!("{id:?} has no native frame")))?;
                    Ok(SizedRow {
                        key,
                        content: content.size.height,
                        row: row.size.height,
                        top: native.origin.y,
                    })
                })
                .collect()
        })
        .unwrap_or_else(|| Err(Fail("the tree is busy".into())))
    }

    /// Every row is as tall as Day laid it: the next row's content starts one row height below
    /// this one's, give or take a chrome allowance (a GTK row's theme padding) that every row
    /// shares. A row the platform held at a fixed height either clips its content (the next row
    /// starts too soon) or leaves a gap that differs from row to row.
    ///
    /// Measured content top to content top, and Day centers content in a row taller than it,
    /// so each pitch also carries half the difference between the two rows' spare height.
    fn rows_fit() -> Result<Vec<(&'static str, f64)>, Fail> {
        let rows = sized_rows()?;
        let spare = |r: &SizedRow| (r.row - r.content) / 2.0;
        let expected = |a: &SizedRow, b: &SizedRow| a.row - spare(a) + spare(b);
        let chrome = (rows[1].top - rows[0].top) - expected(&rows[0], &rows[1]);
        for pair in rows.windows(2) {
            let (this, next) = (&pair[0], &pair[1]);
            let pitch = next.top - this.top;
            if pitch + 0.5 < this.content {
                return Err(Fail(format!(
                    "row {:?} is {:.1} tall but the next row starts {pitch:.1} below it: the \
                     native row clips its content",
                    this.key, this.content
                )));
            }
            let want = expected(this, next) + chrome;
            if (pitch - want).abs() > 1.5 {
                return Err(Fail(format!(
                    "row {:?} holds {:.1} of content in a {:.1} row, and the next row starts \
                     {pitch:.1} below it where {want:.1} was expected (the first row's chrome \
                     allowance is {chrome:.1}): the native row did not take its content's height",
                    this.key, this.content, this.row
                )));
            }
        }
        Ok(rows.into_iter().map(|r| (r.key, r.content)).collect())
    }

    fn height_of(rows: &[(&str, f64)], key: &str) -> f64 {
        rows.iter().find(|r| r.0 == key).map_or(0.0, |r| r.1)
    }

    /// An `Automatic` list sizes each row to its content: small and large text, a wrapped
    /// paragraph, and a row whose text grows and shrinks after it was first sized.
    #[day_macros::test(day_core)]
    fn list_rows_size_to_content() -> Case {
        Case::new()
            .proves(kinds::LIST)
            .proves(kinds::LIST_CELL)
            .page(|| {
                let grown = Signal::new(false);
                column((
                    button("Grow")
                        .action(move || grown.update(|g| *g = !*g))
                        .id(day_core::id!(grow)),
                    sized_list(grown)
                        .id(day_core::id!(list))
                        .width(240.0)
                        .height(480.0),
                ))
            })
            .drive(|d: Drive| async move {
                d.assert_visible("sized:end").await?;
                d.shot("sized-rows").await?;
                let rows = rows_fit()?;
                // The fixture means what it says: the type sizes differ, and the paragraph
                // wrapped at the list's width.
                let (small, large) = (height_of(&rows, "small"), height_of(&rows, "large"));
                d.check(
                    large > small * 1.5,
                    "a large-title row is taller than a caption row",
                )?;
                let body = height_of(&rows, "body");
                d.check(
                    height_of(&rows, "wrap") > body * 1.5,
                    "the footnote wrapped",
                )?;
                // A row re-laid at a new height after it was first sized.
                d.tap("grow").await?;
                d.wait_idle().await?;
                d.pause(0.3).await?;
                d.shot("sized-rows-grown").await?;
                let grew = rows_fit()?;
                d.check(height_of(&grew, "body") > body * 1.5, "the body row grew")?;
                d.tap("grow").await?;
                d.wait_idle().await?;
                d.pause(0.3).await?;
                let shrank = rows_fit()?;
                d.check(
                    (height_of(&shrank, "body") - body).abs() < 1.0,
                    "the body row shrank back",
                )
            })
    }

    /// Selecting a row reports its key; activating one reports its key too.
    #[day_macros::test(day_core)]
    fn list_select_and_activate() -> Case {
        Case::new()
            .proves(kinds::LIST)
            .page(|| {
                let picked = Signal::new(String::new());
                let opened = Signal::new(String::new());
                column((
                    label(move || format!("picked {}", picked.get())).id(day_core::id!(picked)),
                    label(move || format!("opened {}", opened.get())).id(day_core::id!(opened)),
                    names_list(names(&["Alpha", "Beta", "Gamma"]))
                        .on_select(move |k| picked.set(k))
                        .on_activate(move |k| opened.set(k))
                        .id(day_core::id!(list))
                        .height(200.0),
                ))
            })
            .drive(|d: Drive| async move {
                d.select("list", 1).await?;
                d.assert_text("picked", "picked Beta").await?;
                d.activate("list", 2).await?;
                d.assert_text("opened", "opened Gamma").await
            })
    }

    /// A committed reorder reaches the app, which moves the row in its source.
    #[day_macros::test(day_core)]
    fn list_reorder_moves_row() -> Case {
        Case::new()
            .proves(kinds::LIST)
            .page(|| {
                let rows = names(&["Alpha", "Beta", "Gamma"]);
                column((
                    label(move || rows.get().join(",")).id(day_core::id!(order)),
                    names_list(rows)
                        .reorderable(Reorder::new(move |from, to| {
                            rows.update(|v| {
                                let item = v.remove(from);
                                v.insert(to.min(v.len()), item);
                            });
                        }))
                        .id(day_core::id!(list))
                        .height(200.0),
                ))
            })
            .drive(|d: Drive| async move {
                d.reorder("list", 0, 2).await?;
                d.assert_text("order", "Beta,Gamma,Alpha").await?;
                d.assert_text("conformance_row:Alpha", "Alpha").await
            })
    }

    /// A deleted row reaches the app, and the native list drops it.
    #[day_macros::test(day_core)]
    fn list_delete_row() -> Case {
        Case::new()
            .proves(kinds::LIST)
            .page(|| {
                let rows = names(&["Alpha", "Beta", "Gamma"]);
                column((
                    label(move || rows.get().join(",")).id(day_core::id!(order)),
                    names_list(rows)
                        .deletable(Delete::new(move |at| {
                            rows.update(|v| {
                                v.remove(at);
                            });
                        }))
                        .id(day_core::id!(list))
                        .height(200.0),
                ))
            })
            .drive(|d: Drive| async move {
                d.delete_row("list", 1).await?;
                d.assert_text("order", "Alpha,Gamma").await?;
                d.assert_missing("conformance_row:Beta").await
            })
    }

    /// A row's trailing swipe action runs its work for that row.
    #[day_macros::test(day_core)]
    fn list_swipe_action() -> Case {
        Case::new()
            .proves(kinds::LIST)
            .page(|| {
                let rows = names(&["Alpha", "Beta", "Gamma"]);
                let flagged = Signal::new(String::new());
                column((
                    label(move || format!("flagged {}", flagged.get())).id(day_core::id!(flagged)),
                    names_list(rows)
                        .swipe_trailing(move |at| {
                            let name = rows.get_untracked()[at].clone();
                            vec![swipe_action("Flag").action(move || flagged.set(name.clone()))]
                        })
                        .id(day_core::id!(list))
                        .height(200.0),
                ))
            })
            .drive(|d: Drive| async move {
                d.swipe_row("list", 2, false, 0).await?;
                d.assert_text("flagged", "flagged Gamma").await
            })
    }

    /// The dayscript `scroll_to` step drives a native list through its row scrolling: `bottom`
    /// reaches the last row, `top` the first, and a row's id reveals the row it names.
    #[day_macros::test(day_core)]
    fn list_scroll_to_edges_and_rows_from_dayscript() -> Case {
        Case::new()
            .proves(kinds::LIST)
            .proves_duty("list_scroll")
            .page(|| {
                let rows: Signal<Vec<String>> =
                    Signal::new((0..300).map(|n| format!("Row {n}")).collect());
                names_list(rows).id(day_core::id!(list)).height(200.0)
            })
            .drive(|d: Drive| async move {
                d.assert_missing("conformance_row:Row%20299").await?;
                d.scroll_to("list", "bottom").await?;
                d.assert_text("conformance_row:Row%20299", "Row 299")
                    .await?;
                d.reveal("conformance_row:Row%20297").await?;
                d.scroll_to("list", "top").await?;
                d.assert_text("conformance_row:Row%200", "Row 0").await?;
                d.reveal("conformance_row:Row%202").await?;
                d.assert_text("conformance_row:Row%202", "Row 2").await
            })
    }

    /// Scrolling a long list to a row realizes it, even where rows are recycled.
    #[day_macros::test(day_core)]
    fn list_scroll_to_row() -> Case {
        Case::new()
            .proves(kinds::LIST)
            .page(|| {
                let rows: Signal<Vec<String>> =
                    Signal::new((0..300).map(|n| format!("Row {n}")).collect());
                let jump: Signal<Option<usize>> = Signal::new(None);
                column((
                    button("Jump")
                        .action(move || jump.set(Some(250)))
                        .id(day_core::id!(jump)),
                    names_list(rows)
                        .scroll_to_row(jump)
                        .id(day_core::id!(list))
                        .height(200.0),
                ))
            })
            .drive(|d: Drive| async move {
                d.assert_missing("conformance_row:Row%20250").await?;
                d.tap("jump").await?;
                d.assert_text("conformance_row:Row%20250", "Row 250").await
            })
    }

    /// Counts the rows a list has alive: one per row built, one less per row disposed. A
    /// guard rides in each row's label closure, which the row's scope owns, so a cell the
    /// host merely pooled still counts (its row is intact and rebinds) and a cell the host
    /// discarded stops counting once `ListSource::release` disposed its row.
    struct RowAlive(std::rc::Rc<std::cell::Cell<usize>>);

    impl RowAlive {
        fn new(live: &std::rc::Rc<std::cell::Cell<usize>>) -> Self {
            live.set(live.get() + 1);
            RowAlive(live.clone())
        }
    }

    impl Drop for RowAlive {
        fn drop(&mut self) {
            self.0.set(self.0.get().saturating_sub(1));
        }
    }

    /// The most rows a five-row viewport may have alive once the host has settled: its own
    /// pool and nothing visited earlier. The pools measured: AppKit 5, Qt 21 (the viewport plus
    /// two overscans), the mock 20, Android and UIKit a few dozen, and `GtkListView` 205: it
    /// keeps up to 200 spare items by design (`GTK_LIST_VIEW_MAX_LIST_ITEMS`) and rebinds them.
    /// A leak grows with every row visited instead, and the cases visit many more rows than
    /// this, so the bound stays tight against it.
    const ROWS_ALIVE_BOUND: usize = 256;

    /// Distant jumps keep a bounded number of rows alive and rebind their actions.
    #[day_macros::test(day_core)]
    fn list_recycles_distant_rows() -> Case {
        let built = std::rc::Rc::new(std::cell::Cell::new(0usize));
        let live = std::rc::Rc::new(std::cell::Cell::new(0usize));
        let (count, alive) = (built.clone(), live.clone());
        Case::new()
            .proves(kinds::LIST)
            .proves_cap(Cap::ListRecycling)
            // 180 jumps, each settled by a bounded wait: 5 s on GTK, 19 s on Qt, 57 s on
            // the iOS simulator.
            .timeout(180.0)
            .requires_support("native list recycling", || {
                if day_core::capability(Cap::ListRecycling) == day_spec::Support::Native {
                    day_spec::Support::Native
                } else {
                    day_spec::Support::Unsupported
                }
            })
            .page(move || {
                count.set(0);
                alive.set(0);
                let (count, alive) = (count.clone(), alive.clone());
                let rows = Signal::new((0..4000).collect::<Vec<usize>>());
                let jump = Signal::new(None);
                let next = Signal::new(40usize);
                let pressed = Signal::new(String::new());
                column((
                    button("Far").id(day_core::id!(far)).action(move || {
                        jump.set(Some(next.get_untracked()));
                        next.update(|n| *n += 40);
                    }),
                    button("Back")
                        .id(day_core::id!(back))
                        .action(move || jump.set(Some(0))),
                    label(move || pressed.get()).id(day_core::id!(pressed)),
                    list(items(move || rows.get(), |n: &usize| *n), move |slot| {
                        count.set(count.get() + 1);
                        let guard = RowAlive::new(&alive);
                        button(move || {
                            let _ = &guard;
                            format!("Row {}", slot.get())
                        })
                        .id_of(move || day_core::id!(conformance_row, slot.key()))
                        .action(move || pressed.set(format!("Pressed {}", slot.get())))
                    })
                    .row_height(RowHeight::Uniform(32.0))
                    .scroll_to_row(jump)
                    .height(160.0),
                ))
            })
            .drive(move |d: Drive| {
                let (built, live) = (built.clone(), live.clone());
                async move {
                    d.assert_text("conformance_row:0", "Row 0").await?;
                    // Distinct regions: retaining a cell for every visited index must fail.
                    // Row 1, not row 0, is the one that must go: GtkListView keeps its
                    // focused item's widget realized wherever the view scrolls, and row 0
                    // holds the focus here (the first item at start, then every `back` tap).
                    // Ninety regions out and back: some nine hundred rows visited, so a host
                    // that keeps a row per visited cell overshoots `ROWS_ALIVE_BOUND` several
                    // times over, where every pool measured stays under it.
                    for row in (40..=3600).step_by(40) {
                        d.tap("far").await?;
                        d.assert_text(&format!("conformance_row:{row}"), &format!("Row {row}"))
                            .await?;
                        d.assert_missing("conformance_row:1").await?;
                        d.tap(&format!("conformance_row:{row}")).await?;
                        d.assert_text("pressed", &format!("Pressed {row}")).await?;
                        d.tap("back").await?;
                        d.assert_text("conformance_row:0", "Row 0").await?;
                        d.tap("conformance_row:0").await?;
                        d.assert_text("pressed", "Pressed 0").await?;
                    }
                    // Settled: a host that releases discarded cells on a later turn (a
                    // posted dealloc, a teardown held for a borrow) has had it.
                    d.wait_idle().await?;
                    d.pause(0.3).await?;
                    d.check(
                        live.get() <= ROWS_ALIVE_BOUND,
                        &format!(
                            "{} rows alive after 180 jumps of a five-row viewport ({} built): \
                             discarded cells keep their rows",
                            live.get(),
                            built.get()
                        ),
                    )
                }
            })
    }

    /// Shrinking, regrowing, reordering and jumping discard cells by every path a host has;
    /// the rows built in them go with them, and no row answers for a cell it no longer has.
    #[day_macros::test(day_core)]
    fn list_releases_discarded_rows() -> Case {
        const TOTAL: usize = 3000;
        const STRIDE: usize = 1237;
        let built = std::rc::Rc::new(std::cell::Cell::new(0usize));
        let live = std::rc::Rc::new(std::cell::Cell::new(0usize));
        let (count, alive) = (built.clone(), live.clone());
        Case::new()
            .proves(kinds::LIST)
            .proves_cap(Cap::ListRecycling)
            .timeout(90.0)
            .requires_support("native list recycling", || {
                if day_core::capability(Cap::ListRecycling) == day_spec::Support::Native {
                    day_spec::Support::Native
                } else {
                    day_spec::Support::Unsupported
                }
            })
            .page(move || {
                count.set(0);
                alive.set(0);
                let (count, alive) = (count.clone(), alive.clone());
                let rows = Signal::new((0..TOTAL).collect::<Vec<usize>>());
                let jump = Signal::new(None);
                let at = Signal::new(0usize);
                let pressed = Signal::new(String::new());
                column((
                    // A stride coprime with the count walks the whole list in a scattered
                    // order, so consecutive jumps never share a cell.
                    button("Far").id(day_core::id!(far)).action(move || {
                        let next = (at.get_untracked() + STRIDE) % TOTAL;
                        at.set(next);
                        jump.set(Some(next));
                    }),
                    // Five rows fill the viewport exactly, so after the shrink every row is on
                    // screen wherever the host clamps its scroll offset.
                    button("Shrink")
                        .id(day_core::id!(shrink))
                        .action(move || rows.set((0..5).collect())),
                    button("Regrow")
                        .id(day_core::id!(regrow))
                        .action(move || rows.set((0..TOTAL).collect())),
                    // The same rows in a new order: a reload that keeps every token.
                    button("Rotate")
                        .id(day_core::id!(rotate))
                        .action(move || rows.update(|r| r.rotate_left(7))),
                    label(move || pressed.get()).id(day_core::id!(pressed)),
                    list(items(move || rows.get(), |n: &usize| *n), move |slot| {
                        count.set(count.get() + 1);
                        let guard = RowAlive::new(&alive);
                        button(move || {
                            let _ = &guard;
                            format!("Row {}", slot.get())
                        })
                        .id_of(move || day_core::id!(conformance_row, slot.key()))
                        .action(move || pressed.set(format!("Pressed {}", slot.get())))
                    })
                    .row_height(RowHeight::Uniform(32.0))
                    .scroll_to_row(jump)
                    .height(160.0),
                ))
            })
            .drive(move |d: Drive| {
                let (built, live) = (built.clone(), live.clone());
                async move {
                    d.assert_text("conformance_row:0", "Row 0").await?;
                    let (mut at, mut rotation) = (0usize, 0usize);
                    // The key of the row at index `i` after `rotation` left-rotations.
                    let key_at = |i: usize, rotation: usize| (i + rotation) % TOTAL;
                    for _ in 0..10 {
                        // A jump lands, and the row it lands on works.
                        at = (at + STRIDE) % TOTAL;
                        d.tap("far").await?;
                        let key = key_at(at, rotation);
                        d.assert_text(&format!("conformance_row:{key}"), &format!("Row {key}"))
                            .await?;
                        d.tap(&format!("conformance_row:{key}")).await?;
                        d.assert_text("pressed", &format!("Pressed {key}")).await?;
                        // Two jumps back to back: the second one wins.
                        d.tap("far").await?;
                        d.tap("far").await?;
                        at = (at + 2 * STRIDE) % TOTAL;
                        let key = key_at(at, rotation);
                        d.assert_text(&format!("conformance_row:{key}"), &format!("Row {key}"))
                            .await?;
                        // Shrinking under the viewport discards the rows past the new end;
                        // none of them may still answer.
                        d.tap("shrink").await?;
                        d.assert_text("conformance_row:3", "Row 3").await?;
                        if key >= 5 {
                            d.assert_missing(&format!("conformance_row:{key}")).await?;
                        }
                        d.tap("regrow").await?;
                        // The same set in a new order (regrowing restored the original one),
                        // then a jump into it.
                        d.tap("rotate").await?;
                        rotation = 7;
                        at = (at + STRIDE) % TOTAL;
                        d.tap("far").await?;
                        let key = key_at(at, rotation);
                        d.assert_text(&format!("conformance_row:{key}"), &format!("Row {key}"))
                            .await?;
                    }
                    d.wait_idle().await?;
                    d.pause(0.3).await?;
                    d.check(
                        live.get() <= ROWS_ALIVE_BOUND,
                        &format!(
                            "{} rows alive after the churn ({} built): discarded cells keep \
                             their rows",
                            live.get(),
                            built.get()
                        ),
                    )
                }
            })
    }

    /// Emptying a scrolled list releases old ids; repopulating it can scroll again.
    #[day_macros::test(day_core)]
    fn list_shrink_and_regrow() -> Case {
        Case::new()
            .proves(kinds::LIST)
            .page(|| {
                let rows = Signal::new((0..300).map(|n| format!("Row {n}")).collect());
                let jump = Signal::new(None);
                column((
                    button("Jump")
                        .id(day_core::id!(jump))
                        .action(move || jump.set(Some(250))),
                    button("Clear")
                        .id(day_core::id!(clear))
                        .action(move || rows.set(Vec::new())),
                    button("Restore")
                        .id(day_core::id!(restore))
                        .action(move || {
                            rows.set(vec!["New first".into(), "New last".into()]);
                            jump.set(Some(1));
                        }),
                    names_list(rows).scroll_to_row(jump).height(160.0),
                ))
            })
            .drive(|d: Drive| async move {
                d.tap("jump").await?;
                d.assert_text("conformance_row:Row%20250", "Row 250")
                    .await?;
                d.tap("clear").await?;
                d.assert_missing("conformance_row:Row%20250").await?;
                d.tap("restore").await?;
                d.assert_text("conformance_row:New%20first", "New first")
                    .await?;
                d.assert_text("conformance_row:New%20last", "New last")
                    .await
            })
    }

    /// One row of the keyed cases: a key the list tracks and a text it shows.
    type Keyed = (u32, String);

    /// The swatch a keyed row leads with, by key: how a case reads the order of the rows.
    fn key_color(key: u32) -> day_spec::Color {
        match key {
            1 => day_spec::Color::rgb(1.0, 0.0, 0.0),
            2 => day_spec::Color::rgb(0.0, 1.0, 0.0),
            3 => day_spec::Color::rgb(0.0, 0.0, 1.0),
            _ => day_spec::Color::rgb(1.0, 1.0, 0.0),
        }
    }

    /// A list keyed by number, 240 by 160 points, of rows 32 points tall: a swatch in the
    /// key's color, 60 points wide, then a label with the id `keyed:<key>` showing the text;
    /// the row itself has the id `keyed_row:<key>`.
    fn keyed_list(rows: Signal<Vec<Keyed>>) -> Decorated<List<Items<Keyed, u32>>> {
        list(
            items(move || rows.get(), |r: &Keyed| r.0),
            |slot: ItemSlot<Keyed, u32>| {
                row((
                    rectangle()
                        .fill(move || key_color(slot.field(|r| r.0)))
                        .frame(60.0, 24.0),
                    label(move || slot.field(|r| r.1.clone()))
                        .id_of(move || day_core::id!(keyed, slot.field(|r| r.0))),
                ))
                .spacing(8.0)
                .id_of(move || day_core::id!(keyed_row, slot.field(|r| r.0)))
            },
        )
        // Rows no platform raises: a touch toolkit keeps a row at least its touch target
        // (44 pt on iOS), and four rows show whole.
        .row_height(RowHeight::Uniform(KEYED_ROW))
        .frame(240.0, KEYED_LIST_HEIGHT)
    }

    /// The keyed list's row height and its height: four rows and a little more.
    const KEYED_ROW: f64 = 48.0;
    const KEYED_LIST_HEIGHT: f64 = 200.0;

    fn keyed(rows: &[(u32, &str)]) -> Signal<Vec<Keyed>> {
        Signal::new(rows.iter().map(|(k, t)| (*k, (*t).to_owned())).collect())
    }

    /// Row `index` of the keyed list `id` shows the swatch `color`: sampled 40 points in,
    /// inside the swatch under every platform's row margin, at the row's middle.
    async fn row_shows(d: &Drive, id: &str, index: u32, color: &str) -> Result<(), Fail> {
        let y = (f64::from(index) + 0.5) * KEYED_ROW / KEYED_LIST_HEIGHT;
        d.sample_pixel(id, 40.0 / 240.0, y, color).await
    }

    /// A plain items list applies an insert, a move, a removal and a changed value as row
    /// deltas (docs/list.md "Keyed updates"): every row ends where the data puts it, showing
    /// its own item.
    #[day_macros::test(day_core)]
    fn list_keyed_changes_land_in_order() -> Case {
        Case::new()
            .proves(kinds::LIST)
            // Twelve whole-window pixel samples: 12 to 19 s on a loaded desktop toolkit.
            .timeout(60.0)
            .page(|| {
                let rows = keyed(&[(1, "One"), (2, "Two"), (3, "Three")]);
                column((
                    row((
                        button("Top")
                            .action(move || rows.update(|v| v.insert(0, (9, "Nine".into()))))
                            .id(day_core::id!(top)),
                        button("Move")
                            .action(move || {
                                rows.update(|v| {
                                    if let Some(last) = v.pop() {
                                        v.insert(0, last);
                                    }
                                });
                            })
                            .id(day_core::id!(lift)),
                        button("Edit")
                            .action(move || {
                                rows.update(|v| {
                                    if let Some(two) = v.iter_mut().find(|r| r.0 == 2) {
                                        two.1 = "Deux".into();
                                    }
                                });
                            })
                            .id(day_core::id!(edit)),
                        button("Drop")
                            .action(move || rows.update(|v| v.retain(|r| r.0 != 1)))
                            .id(day_core::id!(drop)),
                    )),
                    keyed_list(rows).id(day_core::id!(list)),
                ))
            })
            .drive(|d: Drive| async move {
                d.assert_text("keyed:1", "One").await?;
                row_shows(&d, "list", 0, "#ff0000").await?;
                row_shows(&d, "list", 2, "#0000ff").await?;
                // An insert at the top pushes every row down one.
                d.tap("top").await?;
                d.assert_text("keyed:9", "Nine").await?;
                row_shows(&d, "list", 0, "#ffff00").await?;
                row_shows(&d, "list", 1, "#ff0000").await?;
                row_shows(&d, "list", 3, "#0000ff").await?;
                // The last row moves to the top; the others keep their order under it.
                d.tap("lift").await?;
                d.wait_idle().await?;
                row_shows(&d, "list", 0, "#0000ff").await?;
                row_shows(&d, "list", 1, "#ffff00").await?;
                row_shows(&d, "list", 3, "#00ff00").await?;
                // A changed value with the same key reaches its row in place.
                d.tap("edit").await?;
                d.assert_text("keyed:2", "Deux").await?;
                row_shows(&d, "list", 3, "#00ff00").await?;
                // A removal from the middle closes the gap.
                d.tap("drop").await?;
                d.assert_missing("keyed:1").await?;
                d.assert_text("keyed:3", "Three").await?;
                row_shows(&d, "list", 0, "#0000ff").await?;
                row_shows(&d, "list", 1, "#ffff00").await?;
                row_shows(&d, "list", 2, "#00ff00").await
            })
    }

    /// `follow_end` leaves a reader at the top where they are and follows a reader at the end
    /// (docs/list.md "Following the end").
    #[day_macros::test(day_core)]
    fn list_follow_end_follows_only_at_the_end() -> Case {
        Case::new()
            .proves(kinds::LIST)
            .proves_cap(Cap::ListViewport)
            .requires(Cap::ListViewport)
            .page(|| {
                let rows: Signal<Vec<String>> =
                    Signal::new((0..300).map(|n| format!("Row {n}")).collect());
                let end = day_reactive::Trigger::new();
                column((
                    row((
                        button("Add")
                            .action(move || {
                                rows.update(|v| v.push(format!("New {}", v.len() - 300)));
                            })
                            .id(day_core::id!(add)),
                        button("End")
                            .action(move || end.notify())
                            .id(day_core::id!(end)),
                    )),
                    names_list(rows)
                        .follow_end(40.0)
                        .scroll_to_end(end)
                        .id(day_core::id!(list))
                        .height(200.0),
                ))
            })
            .drive(|d: Drive| async move {
                d.assert_text("conformance_row:Row%200", "Row 0").await?;
                d.wait_idle().await?;
                // At the top, far from the end: the new row arrives out of view.
                d.tap("add").await?;
                d.wait_idle().await?;
                d.assert_missing("conformance_row:New%200").await?;
                d.assert_text("conformance_row:Row%200", "Row 0").await?;
                // At the end: the next row is followed into view.
                d.tap("end").await?;
                d.assert_text("conformance_row:New%200", "New 0").await?;
                d.wait_idle().await?;
                d.tap("add").await?;
                d.assert_text("conformance_row:New%201", "New 1").await
            })
    }

    /// Rows arriving while a followed scroll is still on its way are followed too: the list's
    /// own scrolls are never taken for the reader's (docs/list.md "Following the end",
    /// `Cap::ListReaderScroll`). The reader's own scrolls need real input, which a case cannot
    /// make; each backend proves them by hand.
    #[day_macros::test(day_core)]
    fn list_follow_end_keeps_up_with_rows_in_flight() -> Case {
        Case::new()
            .proves(kinds::LIST)
            .proves_cap(Cap::ListReaderScroll)
            .requires(Cap::ListViewport)
            .timeout(30.0)
            .page(|| {
                let rows: Signal<Vec<String>> =
                    Signal::new((0..300).map(|n| format!("Row {n}")).collect());
                let end = day_reactive::Trigger::new();
                column((
                    row((
                        button("Burst")
                            .action(move || {
                                day_core::task(async move {
                                    for n in 0..12 {
                                        rows.update(|v| v.push(format!("Burst {n}")));
                                        day_core::sleep(40).await;
                                    }
                                });
                            })
                            .id(day_core::id!(burst)),
                        button("End")
                            .action(move || end.notify())
                            .id(day_core::id!(end)),
                    )),
                    names_list(rows)
                        .follow_end(40.0)
                        .scroll_to_end(end)
                        .id(day_core::id!(list))
                        .height(200.0),
                ))
            })
            .drive(|d: Drive| async move {
                d.assert_text("conformance_row:Row%200", "Row 0").await?;
                d.wait_idle().await?;
                d.tap("end").await?;
                d.assert_text("conformance_row:Row%20299", "Row 299")
                    .await?;
                d.wait_idle().await?;
                // Twelve rows, one every 40 ms: each lands while the scroll to the one before
                // is still animating, and the last is in view at the end.
                d.tap("burst").await?;
                d.assert_text("conformance_row:Burst%2011", "Burst 11")
                    .await?;
                d.wait_idle().await?;
                d.assert_text("conformance_row:Burst%2011", "Burst 11")
                    .await
            })
    }

    /// `on_end_reached` fires when the list comes to its end, once, and again at the new end
    /// after the handler added rows (docs/list.md "Reaching the end").
    #[day_macros::test(day_core)]
    fn list_end_reached_fires_once_per_end() -> Case {
        Case::new()
            .proves(kinds::LIST)
            .proves_cap(Cap::ListViewport)
            .requires(Cap::ListViewport)
            .page(|| {
                let rows: Signal<Vec<String>> =
                    Signal::new((0..60).map(|n| format!("Row {n}")).collect());
                let loads = Signal::new(0_u32);
                let end = day_reactive::Trigger::new();
                column((
                    button("End")
                        .action(move || end.notify())
                        .id(day_core::id!(end)),
                    label(move || format!("loads {}", loads.get())).id(day_core::id!(loads)),
                    names_list(rows)
                        .on_end_reached(100.0, move || {
                            loads.update(|n| *n += 1);
                            rows.update(|v| {
                                let from = v.len();
                                v.extend((from..from + 40).map(|n| format!("Row {n}")));
                            });
                        })
                        .scroll_to_end(end)
                        .id(day_core::id!(list))
                        .height(200.0),
                ))
            })
            .drive(|d: Drive| async move {
                d.assert_text("conformance_row:Row%200", "Row 0").await?;
                d.wait_idle().await?;
                d.assert_text("loads", "loads 0").await?;
                d.tap("end").await?;
                d.assert_text("loads", "loads 1").await?;
                // The handler's rows moved the end away: it does not fire again by itself.
                d.pause(0.3).await?;
                d.assert_text("loads", "loads 1").await?;
                d.tap("end").await?;
                d.assert_text("loads", "loads 2").await
            })
    }

    /// A short first page leaves the end within the threshold: `on_end_reached` fires again
    /// once the rows it added are laid out, with no scroll, and a call that adds no rows ends
    /// the chain (docs/list.md "Reaching the end").
    #[day_macros::test(day_core)]
    fn list_end_reached_fills_a_short_list() -> Case {
        Case::new()
            .proves(kinds::LIST)
            .proves_cap(Cap::ListViewport)
            .requires(Cap::ListViewport)
            .page(|| {
                let rows: Signal<Vec<String>> =
                    Signal::new((0..4).map(|n| format!("Row {n}")).collect());
                let loads = Signal::new(0_u32);
                column((
                    label(move || format!("loads {}", loads.get())).id(day_core::id!(loads)),
                    names_list(rows)
                        .on_end_reached(400.0, move || {
                            loads.update(|n| *n += 1);
                            // A source with 12 rows in all: past them a call adds nothing.
                            rows.update(|v| {
                                let from = v.len();
                                v.extend((from..(from + 4).min(12)).map(|n| format!("Row {n}")));
                            });
                        })
                        .id(day_core::id!(list))
                        .height(300.0),
                ))
            })
            .drive(|d: Drive| async move {
                // Every page leaves the end within 400 pt of a 300 pt viewport, at any row height
                // up to 56 pt, the tallest a platform's touch target makes a 32 pt row (4 rows
                // fit, 8 rows end at most 148 pt past it, 12 rows at most 372 pt), so three calls
                // come with no scroll: the third adds nothing, and nothing re-arms after it.
                d.assert_text("loads", "loads 3").await?;
                // A row the first call added, inside the viewport at any of those heights
                // (the count already says the second call came).
                d.assert_text("conformance_row:Row%204", "Row 4").await?;
                d.pause(0.3).await?;
                d.assert_text("loads", "loads 3").await
            })
    }

    /// A row scroll lands where its alignment says, and the visible range follows the
    /// viewport (docs/list.md "Visible rows", "Programmatic scrolling").
    #[day_macros::test(day_core)]
    fn list_visible_rows_follow_an_aligned_scroll() -> Case {
        Case::new()
            .proves(kinds::LIST)
            .proves_cap(Cap::ListViewport)
            .proves_cap(Cap::ListScrollAlign)
            .proves_duty("list_scroll")
            .requires(Cap::ListViewport)
            .requires(Cap::ListScrollAlign)
            .page(|| {
                let rows: Signal<Vec<String>> =
                    Signal::new((0..300).map(|n| format!("Row {n}")).collect());
                let jump: Signal<Option<RowTarget>> = Signal::new(None);
                let visible = Signal::new(0_usize..0);
                column((
                    row((
                        button("Start")
                            .action(move || {
                                jump.set(Some(
                                    RowTarget::new(100)
                                        .align(day_spec::RowAlign::Start)
                                        .instant(),
                                ));
                            })
                            .id(day_core::id!(to_start)),
                        button("End")
                            .action(move || {
                                jump.set(Some(
                                    RowTarget::new(200).align(day_spec::RowAlign::End).instant(),
                                ));
                            })
                            .id(day_core::id!(to_end)),
                    )),
                    label(move || format!("first {}", visible.get().start))
                        .id(day_core::id!(first)),
                    label(move || format!("last {}", visible.get().end.max(1) - 1))
                        .id(day_core::id!(last)),
                    label(move || {
                        if visible.get().len() > 1 {
                            "several"
                        } else {
                            "one or none"
                        }
                    })
                    .id(day_core::id!(span)),
                    names_list(rows)
                        .scroll_to_row(jump)
                        .visible_rows(visible)
                        .id(day_core::id!(list))
                        .height(160.0),
                ))
            })
            .drive(|d: Drive| async move {
                d.assert_text("first", "first 0").await?;
                d.assert_text("span", "several").await?;
                // Row 100 at the top of the viewport is the first visible row.
                d.tap("to_start").await?;
                d.assert_text("first", "first 100").await?;
                d.assert_text("conformance_row:Row%20100", "Row 100")
                    .await?;
                // Row 200 at the bottom of the viewport is the last.
                d.tap("to_end").await?;
                d.assert_text("last", "last 200").await?;
                d.assert_text("conformance_row:Row%20200", "Row 200").await
            })
    }

    /// The list's header and footer scroll with its rows, and the empty state stands in for
    /// the rows while there are none (docs/list.md "Header, footer and empty state").
    #[day_macros::test(day_core)]
    fn list_header_footer_and_empty_state() -> Case {
        Case::new()
            .proves(kinds::LIST)
            .page(|| {
                let rows = names(&[]);
                column((
                    row((
                        button("Add")
                            .action(move || rows.update(|v| v.push(format!("Item {}", v.len()))))
                            .id(day_core::id!(add)),
                        button("Clear")
                            .action(move || rows.set(Vec::new()))
                            .id(day_core::id!(clear)),
                    )),
                    names_list(rows)
                        .header(|| {
                            label("Inbox")
                                .id(day_core::id!(list_header))
                                .padding(Insets::symmetric(12.0, 6.0))
                        })
                        .footer(|| {
                            label("End of list")
                                .id(day_core::id!(list_footer))
                                .padding(Insets::symmetric(12.0, 6.0))
                        })
                        .empty(|| label("Nothing yet").id(day_core::id!(list_empty)))
                        .id(day_core::id!(list))
                        .height(260.0),
                ))
            })
            .drive(|d: Drive| async move {
                d.assert_text("list_header", "Inbox").await?;
                d.assert_text("list_empty", "Nothing yet").await?;
                d.assert_text("list_footer", "End of list").await?;
                // The first row takes the empty state's place, under the header.
                d.tap("add").await?;
                d.assert_text("conformance_row:Item%200", "Item 0").await?;
                d.assert_missing("list_empty").await?;
                d.assert_text("list_header", "Inbox").await?;
                d.tap("add").await?;
                d.assert_text("conformance_row:Item%201", "Item 1").await?;
                d.assert_text("list_footer", "End of list").await?;
                // And it returns when the last row leaves.
                d.tap("clear").await?;
                d.assert_missing("conformance_row:Item%200").await?;
                d.assert_text("list_empty", "Nothing yet").await
            })
    }

    /// The empty state shows when the last row leaves a list scrolled far down, under a header
    /// taller than the viewport (docs/list.md "Header, footer and empty state"). A host binds
    /// only the rows it shows, and keeps its scroll position or goes back to the top, which
    /// here shows the header alone: the list has to bring the empty state into view. Android
    /// showed only the header (Day-Showcase's French walkthrough, run 44961147680).
    #[day_macros::test(day_core)]
    fn list_empty_state_shows_after_the_last_row_leaves() -> Case {
        Case::new()
            .proves(kinds::LIST)
            .page(|| {
                let rows: Signal<Vec<String>> =
                    Signal::new((0..300).map(|n| format!("Row {n}")).collect());
                let jump: Signal<Option<RowTarget>> = Signal::new(None);
                column((
                    row((
                        button("Down")
                            .action(move || jump.set(Some(RowTarget::new(200).instant())))
                            .id(day_core::id!(down)),
                        button("Clear")
                            .action(move || rows.set(Vec::new()))
                            .id(day_core::id!(clear)),
                    )),
                    names_list(rows)
                        .header(|| {
                            label("A header taller than the list")
                                .id(day_core::id!(list_header))
                                .padding(Insets::symmetric(12.0, 6.0))
                                .height(160.0)
                        })
                        .empty(|| label("Nothing here").id(day_core::id!(list_empty)))
                        .scroll_to_row(jump)
                        .id(day_core::id!(list))
                        .height(120.0),
                ))
            })
            .drive(|d: Drive| async move {
                d.assert_text("list_header", "A header taller than the list")
                    .await?;
                d.tap("down").await?;
                d.wait_idle().await?;
                d.assert_text("conformance_row:Row%20200", "Row 200")
                    .await?;
                d.tap("clear").await?;
                d.wait_idle().await?;
                d.assert_missing("conformance_row:Row%20200").await?;
                d.assert_text("list_empty", "Nothing here").await
            })
    }

    /// Content padding insets every row from the side, beyond the platform's own margins,
    /// and puts its top inset above the first row.
    #[day_macros::test(day_core)]
    fn list_content_padding_insets_rows() -> Case {
        Case::new()
            .proves(kinds::LIST)
            .page(|| {
                let plain = keyed(&[(1, "Plain")]);
                let padded = keyed(&[(2, "Padded")]);
                column((
                    keyed_list(plain),
                    keyed_list(padded)
                        .content_padding(Insets {
                            top: 16.0,
                            leading: 24.0,
                            bottom: 16.0,
                            trailing: 24.0,
                        })
                        .id(day_core::id!(padded_list)),
                ))
                .spacing(0.0)
                .align(HAlign::Leading)
            })
            .drive(|d: Drive| async move {
                d.assert_text("keyed:1", "Plain").await?;
                d.assert_text("keyed:2", "Padded").await?;
                // The same row, 24 points further in than the plain list's.
                d.assert_frame(
                    "keyed_row:2",
                    FrameExpect {
                        x: Some(24.0),
                        relative_to: Some("keyed_row:1".into()),
                        ..Default::default()
                    },
                )
                .await?;
                // And 16 points down: its middle is at 32, its swatch 24 further in.
                d.sample_pixel("padded_list", 64.0 / 240.0, 32.0 / 160.0, "#00ff00")
                    .await
            })
    }

    /// The rows of [`list_sectioned_rows_keep_their_height_after_a_splice`] once loaded:
    /// `(section, key)`, three sections of three.
    const SECTIONED: [(&str, u32); 9] = [
        ("A", 1),
        ("A", 2),
        ("A", 3),
        ("B", 4),
        ("B", 5),
        ("B", 6),
        ("C", 7),
        ("C", 8),
        ("C", 9),
    ];

    /// The native top of each `sectioned:` row's label, in window points, in row order.
    fn sectioned_tops() -> Result<Vec<f64>, Fail> {
        day_core::try_with_tree(|t| {
            SECTIONED
                .iter()
                .map(|(_, key)| {
                    let id = format!("sectioned:{key}");
                    let node = t
                        .find_by_id(&id)
                        .ok_or_else(|| Fail(format!("no element {id:?}")))?;
                    t.read_native(node)
                        .and_then(|n| n.frame)
                        .map(|f| f.origin.y)
                        .ok_or_else(|| Fail(format!("{id:?} has no native frame")))
                })
                .collect()
        })
        .unwrap_or_else(|| Err(Fail("the tree is busy".into())))
    }

    /// A sectioned `Uniform` list that grows by a keyed splice keeps every row at the uniform
    /// height and every header at its own (docs/list.md "Sections", "Keyed updates"). The
    /// splice inserts rows and headers among the ones shown, so a platform that sizes an
    /// inserted row before the splice has finished sizes it as whatever row ends up at that
    /// index: an item row the height of a header clips its content.
    #[day_macros::test(day_core)]
    fn list_sectioned_rows_keep_their_height_after_a_splice() -> Case {
        Case::new()
            .proves(kinds::LIST)
            .page(|| {
                let rows = Signal::new(vec![SECTIONED[0], SECTIONED[3]]);
                column((
                    button("Load")
                        .action(move || rows.set(SECTIONED.to_vec()))
                        .id(day_core::id!(load)),
                    list(
                        items(move || rows.get(), |r: &(&str, u32)| r.1),
                        |slot: ItemSlot<(&'static str, u32), u32>| {
                            label(move || format!("Row {}", slot.field(|r| r.1)))
                                .id_of(move || day_core::id!(sectioned, slot.field(|r| r.1)))
                                .padding(Insets::symmetric(12.0, 6.0))
                        },
                    )
                    .sections(
                        move |i| rows.with(|r| r.get(i).map(|r| r.0)),
                        |slot: ItemSlot<(&'static str, u32), u32>| {
                            label(move || format!("Section {}", slot.field(|r| r.0)))
                                .font(Font::Caption)
                                .padding(Insets::symmetric(12.0, 2.0))
                        },
                    )
                    .row_height(RowHeight::Uniform(32.0))
                    .id(day_core::id!(list))
                    .width(240.0)
                    .height(480.0),
                ))
            })
            .drive(|d: Drive| async move {
                d.assert_text("sectioned:4", "Row 4").await?;
                d.tap("load").await?;
                d.assert_text("sectioned:9", "Row 9").await?;
                d.wait_idle().await?;
                d.pause(0.3).await?;
                d.shot("sectioned-splice").await?;
                let tops = sectioned_tops()?;
                // Rows of one section follow each other at one pitch, at least the row height.
                let pitch = tops[1] - tops[0];
                d.check(
                    pitch >= 31.5,
                    &format!("the first row is {pitch:.1} tall, under its 32-point height"),
                )?;
                let mut step = None;
                for (i, pair) in tops.windows(2).enumerate() {
                    let gap = pair[1] - pair[0];
                    if SECTIONED[i].0 == SECTIONED[i + 1].0 {
                        d.check(
                            (gap - pitch).abs() <= 1.0,
                            &format!(
                                "row {} starts {gap:.1} below row {} where every row of a \
                                 section is {pitch:.1} below the one before",
                                SECTIONED[i + 1].1,
                                SECTIONED[i].1
                            ),
                        )?;
                    } else {
                        // Across a header: the row plus one header, the same at every header.
                        let step = *step.get_or_insert(gap);
                        d.check(
                            gap > pitch && (gap - step).abs() <= 1.0,
                            &format!(
                                "row {} starts {gap:.1} below row {} across a header, where \
                                 the first header's step was {step:.1}",
                                SECTIONED[i + 1].1,
                                SECTIONED[i].1
                            ),
                        )?;
                    }
                }
                Ok(())
            })
    }

    type Node = (String, Option<String>);

    /// A tree over `(name, parent)` rows, each row a label with the id `row:<name>`; the tree's
    /// own row ids are the names, which `expand` and `tree_move` address.
    fn names_tree(rows: Signal<Vec<Node>>) -> TreePiece<Branches<Node, String>> {
        tree(
            branches(
                move || rows.get(),
                |n: &Node| n.0.clone(),
                |n: &Node| n.1.clone(),
            ),
            |row: ItemSlot<Node, String>| {
                label(move || row.get().0)
                    .id_of(move || day_core::id!(conformance_row, row.get().0))
                    .padding(Insets::symmetric(8.0, 4.0))
            },
        )
        .row_height(RowHeight::Uniform(28.0))
        .row_id(|k: &String| day_core::id!(tree_row, k))
    }

    fn fruit() -> Signal<Vec<Node>> {
        let n = |name: &str, parent: Option<&str>| (name.to_string(), parent.map(str::to_owned));
        Signal::new(vec![
            n("Fruit", None),
            n("Apple", Some("Fruit")),
            n("Pear", Some("Fruit")),
            n("Nuts", None),
        ])
    }

    /// A tree shows its root rows, and disclosing a row shows its children.
    #[day_macros::test(day_core)]
    fn tree_rows_disclose() -> Case {
        Case::new()
            .proves_duty("attach_tree")
            .proves_cap(Cap::Tree)
            .proves(kinds::TREE)
            .requires(Cap::Tree)
            .page(|| names_tree(fruit()).id(day_core::id!(tree)).height(240.0))
            .drive(|d: Drive| async move {
                d.assert_text("conformance_row:Fruit", "Fruit").await?;
                d.assert_text("conformance_row:Nuts", "Nuts").await?;
                d.assert_missing("conformance_row:Apple").await?;
                d.expand("tree", "tree_row:Fruit", true).await?;
                d.assert_text("conformance_row:Apple", "Apple").await?;
                d.expand("tree", "tree_row:Fruit", false).await?;
                d.assert_missing("conformance_row:Apple").await
            })
    }

    /// The expanded set is app state: rows it names start disclosed.
    #[day_macros::test(day_core)]
    fn tree_expanded_signal() -> Case {
        Case::new()
            .proves(kinds::TREE)
            .requires(Cap::Tree)
            .page(|| {
                let open = Signal::new(std::collections::HashSet::from(["Fruit".to_string()]));
                names_tree(fruit())
                    .expanded(open)
                    .id(day_core::id!(tree))
                    .height(240.0)
            })
            .drive(|d: Drive| async move { d.assert_text("conformance_row:Pear", "Pear").await })
    }

    /// Synthetic fixture strings. Restoration has no callback echo; filtering preserves
    /// key-based state. This case runs on native and composed section implementations.
    #[day_macros::test(day_core)]
    fn tree_section_expansion_contract() -> Case {
        Case::new()
            .proves_duty("attach_tree")
            .proves_cap(Cap::TreeSections)
            .proves(kinds::TREE)
            .requires(Cap::TreeSections)
            .page(|| {
                let rows = fruit();
                let open = Signal::new(std::collections::HashSet::from(["Fruit".to_owned()]));
                let changes = Signal::new(0usize);
                column((
                    label(move || {
                        format!("{}:{}", open.with(|s| s.contains("Fruit")), changes.get())
                    })
                    .id(day_core::id!(state)),
                    button("restore")
                        .id(day_core::id!(restore))
                        .action(move || {
                            open.set(std::collections::HashSet::from(["Fruit".to_owned()]));
                        }),
                    button("filter")
                        .id(day_core::id!(filter))
                        .action(move || rows.update(|r| r.retain(|n| n.0 != "Apple"))),
                    names_tree(rows)
                        .section_headers()
                        .expanded(open)
                        .on_expansion(move |_, _| changes.update(|n| *n += 1))
                        .id(day_core::id!(tree))
                        .height(240.0),
                ))
            })
            .drive(|d: Drive| async move {
                d.assert_text("state", "true:0").await?;
                d.assert_text("conformance_row:Apple", "Apple").await?;
                d.expand("tree", "tree_row:Fruit", false).await?;
                d.assert_text("state", "false:1").await?;
                d.assert_missing("conformance_row:Apple").await?;
                d.expand("tree", "tree_row:Fruit", false).await?;
                d.assert_text("state", "false:1").await?;
                d.tap("filter").await?;
                d.assert_missing("conformance_row:Pear").await?;
                d.tap("restore").await?;
                d.assert_text("conformance_row:Pear", "Pear").await?;
                d.assert_text("state", "true:1").await
            })
    }

    /// A committed move reaches the app, which re-parents the row in its source.
    #[day_macros::test(day_core)]
    fn tree_move_reparents() -> Case {
        Case::new()
            .proves_cap(Cap::TreeMove)
            .proves(kinds::TREE)
            .requires(Cap::Tree)
            .page(|| {
                let rows = fruit();
                let open = Signal::new(std::collections::HashSet::from([
                    "Fruit".to_string(),
                    "Nuts".to_string(),
                ]));
                column((
                    label(move || {
                        rows.get()
                            .iter()
                            .map(|(n, p)| format!("{n}<{}", p.clone().unwrap_or_default()))
                            .collect::<Vec<_>>()
                            .join(",")
                    })
                    .id(day_core::id!(shape)),
                    // "Nuts" has no children, so it takes a dropped row only as a declared folder.
                    names_tree(rows)
                        .expanded(open)
                        .expandable(|k: &String| k == "Fruit" || k == "Nuts")
                        .movable(Move::new(move |key, parent, _at| {
                            rows.update(|v| {
                                if let Some(n) = v.iter_mut().find(|n| n.0 == key) {
                                    n.1 = parent;
                                }
                            });
                        }))
                        .id(day_core::id!(tree))
                        .height(240.0),
                ))
            })
            .drive(|d: Drive| async move {
                d.tree_move("tree", "tree_row:Pear", Some("tree_row:Nuts"), None)
                    .await?;
                d.assert_text("shape", "Fruit<,Apple<Fruit,Pear<Nuts,Nuts<")
                    .await?;
                d.assert_text("conformance_row:Pear", "Pear").await
            })
    }
}
