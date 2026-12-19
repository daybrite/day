// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

//! Ambient state: values a piece reads without being handed them.
//!
//! Two families live here. The first is what a backend reports about a window
//! (docs/size-classes.md): its [`SizeClass`] and its safe-area insets. The second is what an
//! app provides for its own subtree (docs/state.md): [`with_environment`] / [`environment`],
//! and the [`Ambient`] trait over them that carries per-window and app-wide state.
//!
//! They sit together because they answer the same question from opposite ends, and because the
//! app half belongs below day-pieces: an app's `*-core` crate holds its view-model and has to be
//! able to `impl Ambient` for it, which the orphan rule forbids when the trait lives one crate
//! further up.
//!
//! Both are reactive, so a piece that reads one re-runs when the backend reports a new value, and
//! both are keyed by window root for the same reason [`crate::toolbar`] is: one process can show
//! two windows at different sizes at once (a narrow window beside a wide one, iPadOS Stage
//! Manager, Android split-screen), and a single global would lay the second window out for the
//! first one's size.
//!
//! Signals are created in the root reactive scope. Backends report from native callbacks that can
//! fire while some transient scope is current, and a signal owned by a scope that later disposes
//! would take the window's state with it.

use std::cell::RefCell;

use day_reactive::{Scope, Signal};
use day_spec::SizeClass;

use crate::build::Piece;
use crate::{AnyPiece, piece_fn};

use crate::tree::{RNode, with_tree};

/// The reactive values one window carries.
#[derive(Clone, Copy)]
struct WindowAmbient {
    /// `None` until the backend reports one. The distinction matters: a backend that does not
    /// participate in size classes yet must not be read as "this window is compact", or every
    /// host on it would resolve to a stack. Callers treat `None` as "ask the toolkit instead".
    size_class: Signal<Option<SizeClass>>,
    /// The last class the BACKEND reported, kept beside the live one so a script that forces a
    /// class has something true to go back to (`size_class: { width: auto }`).
    reported_class: Signal<Option<SizeClass>>,
    /// Whether a script forced [`Self::size_class`]. Reports land in `reported_class` alone
    /// until the script lets go: a piece that rebuilds on the forced class can change the
    /// window's content, and the backend's report of that would otherwise undo the force.
    overridden: Signal<bool>,
    safe_area: Signal<day_geometry::Insets>,
    /// The fold crossing the window, `None` when none does (docs/size-classes.md "Folds").
    fold: Signal<Option<day_spec::Fold>>,
}

day_reactive::tls_slots! {
    ambient;
    static AMBIENT: RefCell<Vec<(RNode, WindowAmbient)>> = const { RefCell::new(Vec::new()) };
    static SEED: std::cell::Cell<Option<day_geometry::Insets>> = const { std::cell::Cell::new(None) };
    /// Per window (`None` = the primary): the content size a backend shrank the root to for the
    /// soft keyboard, and how many points the keyboard took ([`note_keyboard_overlap`]).
    static KEYBOARD: RefCell<Vec<(Option<RNode>, day_geometry::Size, f64)>> = const { RefCell::new(Vec::new()) };
}

/// One window's signals, created on first touch.
///
/// Returns them by value and drops the registry borrow before the caller touches either. Writing
/// a signal runs its bindings synchronously, and those bindings read ambient state (a nav host
/// re-presenting on a class change reads the class right back), so holding the borrow across a
/// write is a reentrant panic waiting to happen.
fn ambient_of(root: RNode) -> WindowAmbient {
    AMBIENT.with(|m| {
        let mut m = m.borrow_mut();
        if let Some((_, a)) = m.iter().find(|(r, _)| *r == root) {
            return *a;
        }
        let ambient = day_reactive::Scope::root().enter(|| WindowAmbient {
            size_class: Signal::global(None),
            reported_class: Signal::global(None),
            overridden: Signal::global(false),
            safe_area: Signal::global(initial_safe_area()),
            fold: Signal::global(None),
        });
        m.push((root, ambient));
        ambient
    })
}

/// Seeded from the launch environment so a page built during startup, before the backend's first
/// live report lands, already sees the right top inset (the same lazy-env pattern as
/// `layout_direction`/`DAY_LOCALE`). Points, not px.
fn initial_safe_area() -> day_geometry::Insets {
    if let Some(seed) = SEED.with(std::cell::Cell::take) {
        return seed;
    }
    std::env::var("DAY_SAFE_AREA_TOP")
        .ok()
        .and_then(|v| v.parse::<f64>().ok())
        .map_or_default(|top| day_geometry::Insets {
            top,
            ..Default::default()
        })
}

/// Backend-facing: the first window's safe-area insets, known before its content builds and
/// before the tree that owns them exists (an overlay title bar's height, docs/window-chrome.md).
/// The first window's content reads them at build time; later changes go through
/// [`set_safe_area`].
pub fn seed_safe_area(insets: day_geometry::Insets) {
    SEED.with(|s| s.set(Some(insets)));
}

/// The window a read or report targets: the one being built, else the primary root. Shared with
/// [`crate::toolbar`], which scopes the same way for the same reason: an app's one `toolbar(…)`
/// or `size_class()` call inside a shared `build_shell` must mean "this window".
fn target_window() -> RNode {
    crate::toolbar::window_being_built()
}

/// The current window's size class, or `None` on a backend that does not report one yet.
/// Tracked: a piece that lays out from this rebuilds when the window crosses a breakpoint.
///
/// Outside a window's content build this reads the primary window, so a long-lived effect that
/// wants a secondary window's class must capture its root at build time and use
/// [`window_size_class`], the same discipline `toolbar_reactive` follows.
#[must_use]
pub fn size_class() -> Option<SizeClass> {
    // Headless (no tree on this thread, as in an app's model unit test): no window, so no class,
    // rather than a panic from asking which window is being built.
    if !crate::tree::has_tree() {
        return None;
    }
    window_size_class(target_window())
}

/// [`size_class`] against an explicit window root.
#[must_use]
pub fn window_size_class(root: RNode) -> Option<SizeClass> {
    ambient_of(root).size_class.get()
}

/// [`size_class`] without subscribing, for code that reacts to the change itself.
#[must_use]
pub fn window_size_class_untracked(root: RNode) -> Option<SizeClass> {
    ambient_of(root).size_class.get_untracked()
}

/// A native callback can arrive during measurement, placement or a snapshot. Defer
/// the whole report, including the root lookup and signal write. Bindings can enter the
/// tree synchronously. A report for a closed window must not recreate its ambient state.
fn report_window_change(root: Option<RNode>, change: WindowReport) {
    let Some(live) = crate::tree::with_tree_if_free(|tree| {
        let root = root.unwrap_or_else(|| tree.root_node());
        tree.node_exists(root).then_some(root)
    }) else {
        if !crate::tree::tree_absent() {
            crate::tree::run_posted_or_defer(Box::new(move || report_window_change(root, change)));
        }
        return;
    };
    let Some(root) = live else { return };
    let window = ambient_of(root);
    let changed = match change {
        WindowReport::Class(class) => {
            if window.reported_class.get_untracked() != Some(class) {
                window.reported_class.set(Some(class));
            }
            !window.overridden.get_untracked() && update(window.size_class, Some(class))
        }
        WindowReport::SafeArea(insets) => update(window.safe_area, insets),
        WindowReport::Fold(fold) => update(window.fold, fold),
    };
    if changed {
        // Geometry-dependent bindings mark their own nodes dirty. A new inset or
        // hinge can arrive without a subsequent resize to flush that work.
        with_tree(|tree| tree.layout_if_needed());
    }
}

enum WindowReport {
    Class(SizeClass),
    SafeArea(day_geometry::Insets),
    Fold(Option<day_spec::Fold>),
}

fn update<T: Copy + PartialEq + 'static>(signal: Signal<T>, value: T) -> bool {
    if signal.get_untracked() == value {
        return false;
    }
    signal.set(value);
    true
}

/// Backend-facing: report a window's size class. Only crossing a breakpoint
/// notifies readers. Reports during a native tree call wait for it to return.
pub fn set_window_size_class(root: RNode, class: SizeClass) {
    report_window_change(Some(root), WindowReport::Class(class));
}

/// [`set_window_size_class`] against the primary window, which is what a single-window backend
/// reports.
pub fn set_size_class(class: SizeClass) {
    report_window_change(None, WindowReport::Class(class));
}

/// Backend-facing: the soft keyboard covers `overlap` points of `window`'s content, and the
/// backend shrank the root to `content` to keep it clear (docs/focus.md). Call it just before
/// emitting the `WindowResized(content)` for that shrink, and again with an `overlap` of 0 when
/// the keyboard goes away. `window` is the id the resize is emitted against: `WINDOW_NODE` for
/// the primary window, a secondary window's root otherwise.
///
/// The size class describes the window, not what the keyboard leaves of it
/// (docs/size-classes.md): a landscape tablet with its keyboard up is still a tablet, as it is
/// to UIKit's trait collection. Bucketing the shrunken height turned it into a landscape phone,
/// so a layout keyed off the class swapped while the user typed, and the swap rebuilt the very
/// field that raised the keyboard. The note is keyed by `content`, so a resize to any other
/// size (a rotation, a split-screen drag) buckets exactly as reported.
pub fn note_keyboard_overlap(window: day_spec::NodeId, content: day_geometry::Size, overlap: f64) {
    // Never through the tree: UIKit posts the keyboard notification synchronously when Day
    // resigns a field from inside a tree call, and a second borrow there panicked, which the
    // backend's guard contained along with the resize report after it.
    let key = keyboard_key(window);
    KEYBOARD.with(|k| {
        let mut k = k.borrow_mut();
        k.retain(|(w, _, _)| *w != key);
        if overlap > 0.0 {
            k.push((key, content, overlap));
        }
    });
}

/// The key a window's keyboard note sits under: `None` for the primary window, which backends
/// address as `WINDOW_NODE`, else the secondary window's own root.
fn keyboard_key(window: day_spec::NodeId) -> Option<RNode> {
    (window != day_spec::WINDOW_NODE).then(|| crate::tree::id_to_rnode(window))
}

/// The class a window resized to `size` belongs in: the size itself, plus the height the soft
/// keyboard took when the backend noted that this exact size is a keyboard shrink. Runs in event
/// dispatch, where the tree is free, so it can tell whether `root` is the primary window.
pub(crate) fn resized_size_class(root: RNode, size: day_geometry::Size) -> SizeClass {
    let primary = crate::tree::try_with_tree(|t| t.root_node()) == Some(root);
    let lift = KEYBOARD.with(|k| {
        k.borrow()
            .iter()
            .find(|(w, content, _)| {
                (*w == Some(root) || (w.is_none() && primary)) && *content == size
            })
            .map_or(0.0, |(_, _, overlap)| *overlap)
    });
    SizeClass::from_size(size.width, size.height + lift)
}

/// Force a class the window is not at: dayscript's `size_class:` step and tests.
///
/// Leaves the reported class alone: this is a claim about the window, not a report from it, so
/// [`restore_reported_size_class`] can still put back what the backend last said. The force
/// holds until then, through any reports the backend makes in the meantime.
pub fn override_size_class(class: SizeClass) {
    let root = primary_root();
    ambient_of(root).overridden.set(true);
    let signal = ambient_of(root).size_class;
    if signal.get_untracked() == Some(class) {
        return;
    }
    signal.set(Some(class));
    with_tree(|t| t.layout_if_needed());
}

/// Undo an [`override_size_class`]: back to the class the window itself last reported.
///
/// A no-op where the backend has reported nothing yet: there is nothing to restore, and the
/// forced class is better than none.
pub fn restore_reported_size_class() {
    let root = primary_root();
    ambient_of(root).overridden.set(false);
    let Some(class) = ambient_of(root).reported_class.get_untracked() else {
        return;
    };
    let signal = ambient_of(root).size_class;
    if signal.get_untracked() == Some(class) {
        return;
    }
    signal.set(Some(class));
    with_tree(|t| t.layout_if_needed());
}

/// How far system or window chrome covers the window's content, in points on each edge: the
/// part of Day's root that content should stay out of (docs/window-chrome.md "Safe area").
///
/// Day's root sits inside the platform's safe area wherever the platform puts it there, so
/// what remains is the chrome drawn over the root: an `Overlay` window's title bar on AppKit,
/// GTK, WinUI and an installed web app (the top inset), and the system bars when Android runs
/// edge-to-edge (all four). UIKit and ArkUI lay the root out inside the safe area, so nothing
/// covers it and the answer is zero there.
///
/// The read is tracked. Pad with a closure and the content follows the inset as it changes, a
/// rotation or a toolbar appearing under the title bar included, while the background still
/// runs under the chrome: `.padding(move || day::safe_area())`.
#[must_use]
pub fn safe_area() -> day_geometry::Insets {
    window_safe_area(target_window())
}

/// [`safe_area`] against an explicit window root.
#[must_use]
pub fn window_safe_area(root: RNode) -> day_geometry::Insets {
    ambient_of(root).safe_area.get()
}

/// Backend-facing: report a window's safe-area insets (points). Call from the native inset pass
/// whenever the value changes; apps observe it through [`safe_area`].
pub fn set_window_safe_area(root: RNode, insets: day_geometry::Insets) {
    report_window_change(Some(root), WindowReport::SafeArea(insets));
}

/// [`set_window_safe_area`] against the primary window, which is what a single-window backend
/// reports.
pub fn set_safe_area(insets: day_geometry::Insets) {
    report_window_change(None, WindowReport::SafeArea(insets));
}

/// The fold or hinge crossing the current window (docs/size-classes.md "Folds"): where it lies,
/// which way it runs, and whether the device is half open. `None` on a device without one, and
/// on a foldable whose window the hinge does not cross (the outer screen, a window beside it in
/// split screen). Reactive: a binding that reads it re-runs when the device opens, folds, or
/// moves between postures.
///
/// Inside a window body this is that window's fold, as [`size_class`] is its class.
#[must_use]
pub fn fold() -> Option<day_spec::Fold> {
    window_fold(target_window())
}

/// [`fold`] against an explicit window root.
#[must_use]
pub fn window_fold(root: RNode) -> Option<day_spec::Fold> {
    ambient_of(root).fold.get()
}

/// Backend-facing: the fold crossing `window` now, or `None` once none does. `window` is the id
/// the backend reports resizes against: `WINDOW_NODE` for the primary window, a secondary
/// window's root otherwise. Writes only on a change, so a backend may report every layout pass.
pub fn set_window_fold(window: day_spec::NodeId, fold: Option<day_spec::Fold>) {
    let root = (window != day_spec::WINDOW_NODE).then(|| crate::tree::id_to_rnode(window));
    report_window_change(root, WindowReport::Fold(fold));
}

fn primary_root() -> RNode {
    with_tree(|t| t.root_node())
}

/// Drop a closed window's ambient state (called from the window teardown path).
pub(crate) fn forget_window(root: RNode) {
    AMBIENT.with(|m| m.borrow_mut().retain(|(r, _)| *r != root));
    KEYBOARD.with(|k| k.borrow_mut().retain(|(w, _, _)| *w != Some(root)));
}

/// Reset every window's ambient state (tests; pairs with `uninstall_tree`).
pub fn reset_ambient() {
    AMBIENT.with(|m| m.borrow_mut().clear());
    KEYBOARD.with(|k| k.borrow_mut().clear());
}
// ---------------------------------------------------------------------------
// @Environment: ambient values over day-reactive's scope context (§4.3). No backend work.
// ---------------------------------------------------------------------------

/// Provide an ambient value `T` to `content` and its entire descendant subtree (the SwiftUI
/// `@Environment`/`.environment(_)` analog, layered over day-reactive's scope context). `content`,
/// and any piece built within it, reads it back with [`environment`]. A thin, non-reactive
/// wrapper: `T` is a snapshot captured here; for a value that must react, provide a `Signal<T>`
/// (or a `Memo<T>`) and read it reactively inside the subtree.
///
/// ```ignore
/// #[derive(Clone)] struct Theme { accent: Color }
/// with_environment(Theme { accent: BLUE }, || my_screen())
/// // deep inside my_screen():  let accent = environment::<Theme>().unwrap().accent;
/// ```
pub fn with_environment<T: Clone + 'static, P: Piece>(
    value: T,
    content: impl FnOnce() -> P + 'static,
) -> impl Piece {
    piece_fn(move |cx| {
        // A child scope carrying `T`, entered for the whole of `content`'s construction and build,
        // so both `content`'s own body and every descendant piece's build resolve it via
        // `use_context` (which walks scope → ancestors). Owned by the current build scope, so it is
        // disposed with the enclosing subtree (e.g. a `when` arm) exactly like `when`/`each` scopes.
        let scope = Scope::child();
        scope.provide(value);
        scope.enter(|| content().build(cx))
    })
}

/// Read the nearest ambient `T` provided by an enclosing [`with_environment`], or `None` if none is
/// in scope. Call it while constructing or building a piece within that subtree.
#[must_use]
pub fn environment<T: Clone + 'static>() -> Option<T> {
    Scope::current().use_context::<T>()
}

/// The ambient `T` of the window that currently has focus (docs/state.md): SwiftUI's
/// `@FocusedValue`.
///
/// [`environment`] answers "what did my ancestors provide", which is the right question inside a
/// piece and the wrong one inside an app-wide menu action: a desktop menu bar is one bar for the
/// whole app, and its commands act on the front window. This resolves through that window's own
/// scope instead of the calling scope, so `File ▸ New Item` adds to the list the user is
/// looking at. A cover that provides no `T` answers with the primary window's, since the
/// cover renders inside it (following the window scope chain). `None` ⇒ no window is
/// open, or the front one provides no `T`.
#[must_use]
pub fn focused_environment<T: Clone + 'static>() -> Option<T> {
    crate::windows::focused_scope_chain()
        .into_iter()
        .find_map(day_reactive::Scope::use_context::<T>)
}

/// The app-wide `T`: created on the reactive root scope the first time it is asked for, and
/// returned unchanged by every later call (docs/state.md).
///
/// The counterpart to [`with_environment`]'s subtree scope: state that belongs to the app
/// rather than to a window or a page, reachable from every window, every menu action, and every
/// task, and alive for as long as the process. `make` runs at most once.
pub fn app_environment<T: Clone + 'static>(make: impl FnOnce() -> T) -> T {
    let root = Scope::root();
    if let Some(existing) = root.use_context::<T>() {
        return existing;
    }
    // Created IN the root scope, not merely stored there: signals inside `T` must outlive
    // whatever window happened to ask for it first.
    let value = root.enter(make);
    root.provide(value.clone());
    value
}

/// State an ancestor provides once and any descendant reads back by type: SwiftUI's
/// `@EnvironmentObject`, and Day's answer to "where does app state live?" (docs/state.md).
///
/// Implement it on a `Copy` struct of handles. `Signal`, `Memo`, `Trigger` and `Store` are all
/// `Copy` and all cheap, so the struct is a bundle of pointers that rides into closures without
/// `Rc` or `clone()` ceremony:
///
/// ```ignore
/// #[derive(Clone, Copy)]
/// struct Scene { selected: Signal<Option<u32>>, items: Store<Keyed<Item>> }
///
/// impl Ambient for Scene {
///     fn create() -> Self { Scene { selected: Signal::new(None), items: Store::new(..) } }
/// }
///
/// // one per window; File ▸ New Window gets its own:
/// Scene::scoped(|scene| my_shell(scene))
/// // anywhere below it:
/// let scene = Scene::ambient();
/// // in an app-wide menu action, which belongs to no window:
/// menu_item("New").action(|| if let Some(s) = Scene::focused() { s.add() })
/// ```
///
/// The alternative, a `thread_local!` holding `Signal::global`, is one instance for the whole
/// process, which is indistinguishable from correct until the app opens a second window
/// (docs/windows.md) and both windows start sharing a selection.
pub trait Ambient: Clone + 'static {
    /// A fresh instance. Called once per providing site: once per window for [`Ambient::scoped`],
    /// once per process for [`Ambient::app`].
    fn create() -> Self;

    /// One instance owned by the scope this piece BUILDS in, provided to `content` and
    /// everything under it. The per-window idiom: call it from a window's shell and each window
    /// gets its own.
    ///
    /// Creation is deferred to build time, which is what makes that true: a piece's
    /// construction runs in the caller's scope, and only its build runs inside the window's
    /// (`day_core::launch_with` for the primary, `open_window` for the rest). Creating the state
    /// eagerly would hand every window the first one's.
    ///
    /// It provides on the current scope rather than a fresh child, and at a window's root that
    /// scope is the window's own. That is what lets [`Ambient::focused`] find it: a context
    /// lookup walks ancestors, so a value tucked into a child of the window scope would be
    /// invisible to anything resolving from the window down, including every app-wide menu
    /// command.
    fn scoped<P: Piece>(content: impl FnOnce(Self) -> P + 'static) -> AnyPiece
    where
        Self: Sized,
    {
        AnyPiece::new(piece_fn(move |cx| {
            let scope = Scope::current();
            let value = Self::create();
            scope.provide(value.clone());
            content(value).build(cx)
        }))
    }

    /// The one app-wide instance, created on first use and alive for the whole process. Visible
    /// from every window, menu action, and task, with no `with_environment` needed.
    fn app() -> Self
    where
        Self: Sized,
    {
        app_environment(Self::create)
    }

    /// The nearest instance an ancestor provided, panicking when there is none. The read a piece
    /// writes when the value is a precondition of it existing at all, like
    /// `@EnvironmentObject`, which likewise traps rather than rendering something wrong.
    ///
    /// Resolves through the current scope. Reactive computations re-enter their creation scope
    /// on every run, so a reactive closure can read the same environment as its enclosing piece.
    /// Ordinary callbacks and async tasks must capture the value or explicitly enter its scope.
    #[must_use]
    fn ambient() -> Self
    where
        Self: Sized,
    {
        Self::try_ambient().unwrap_or_else(|| {
            let t = std::any::type_name::<Self>();
            panic!(
                "day: no ambient `{t}` in scope. Provide one above this piece with \
                 `{t}::scoped(…)` (per window), or use `{t}::app()` for app-wide state. \
                 Outside reactive computations and registered UI handlers, capture the value \
                 or enter the providing scope (docs/state.md)."
            )
        })
    }

    /// [`Ambient::ambient`] without the panic.
    #[must_use]
    fn try_ambient() -> Option<Self>
    where
        Self: Sized,
    {
        environment::<Self>()
    }

    /// The instance belonging to the window that currently has focus, which is what an app-wide
    /// menu command acts on. See [`focused_environment`].
    #[must_use]
    fn focused() -> Option<Self>
    where
        Self: Sized,
    {
        focused_environment::<Self>()
    }
}
