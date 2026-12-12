// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

//! day-reactive: the reactive core (DESIGN.md §3.3, §4).
//!
//! Build-once / bind-forever: signals, memos, effects, `bind`, and `watch` over a thread-local
//! generational arena. All handles are `Copy` and `!Send`; the only cross-thread door is
//! [`Setter`]. Writes batch; the drain runs to fixpoint in (priority, scope-depth, creation-seq)
//! order; layout/turn-end callbacks run once after the fixpoint (§3.3's turn state machine).
//!
//! `Signal` is `!Send`:
//! ```compile_fail
//! fn assert_send<T: Send>(_: T) {}
//! let s = day_reactive::Signal::new(1);
//! assert_send(s); // must not compile
//! ```

// ---------------------------------------------------------------------------------------------
// `tls_group!`: one pthread key for a module's whole set of thread-locals.
//
// On Android, Rust's `thread_local!` has no native-TLS path (`rustc --print cfg
// --target aarch64-linux-android` emits no `target_thread_local`), so every `thread_local!`
// static takes one of bionic's 128 `pthread_key_create` slots, allocated on first touch and
// never released. day plus its dependencies declares far more than that, so a long-running app
// exhausts the table as more of its code runs first, and the next library to ask for a key
// fails. Android's WebView is the usual casualty: its browser startup takes several keys, gets
// none, and traps with no message at all.
//
// This macro takes `thread_local!`'s syntax and gives back the same names with the same `.with`,
// but backs all of them with one key: the slots become fields of a single per-module struct and
// each name becomes a zero-sized handle that borrows its field. Call sites do not change.
// Cell/RefCell conveniences (`set`/`get`/`replace`) are absent: go through `.with`, which is
// what the field itself offers.
#[macro_export]
macro_rules! tls_group {
    ($( $(#[$attr:meta])* $vis:vis static $name:ident : $ty:ty = $init:expr ; )+) => {
        #[allow(non_snake_case)]
        struct TlsGroupSlots { $( $name: $ty, )+ }
        ::std::thread_local! {
            static TLS_GROUP: TlsGroupSlots = TlsGroupSlots { $( $name: $init, )+ };
        }
        $(
            $(#[$attr])*
            #[allow(non_camel_case_types, dead_code)]
            #[derive(Clone, Copy)]
            $vis struct $name;
            impl $name {
                #[inline]
                #[allow(dead_code)]
                $vis fn with<R>(self, f: impl ::core::ops::FnOnce(&$ty) -> R) -> R {
                    TLS_GROUP.with(|g| f(&g.$name))
                }
                #[inline]
                #[allow(dead_code)]
                $vis fn try_with<R>(
                    self,
                    f: impl ::core::ops::FnOnce(&$ty) -> R,
                ) -> ::core::result::Result<R, ::std::thread::AccessError> {
                    TLS_GROUP.try_with(|g| f(&g.$name))
                }
            }
        )+
    };
}

// ---------------------------------------------------------------------------------------------
// `tls_root!` / `tls_slots!`: one pthread key for a whole crate.
//
// `tls_group!` above already collapses a module's statics to one key. These two go the last step:
// each module declares its slots as a plain struct (`tls_slots!`) and the crate root gathers them
// into a single thread-local (`tls_root!`). A crate then costs one key no matter how many modules
// keep state, and the root is also the natural place to hang teardown.
//
// Call sites are unchanged: the names still answer `.with`. The cost is one line per module
// naming its field in the root, and `tls_root!` listing the modules. `crate::tls_root` resolves
// in the expanding crate, so each crate keeps its own root.
#[macro_export]
macro_rules! tls_root {
    ($( $(#[$attr:meta])* $field:ident : $ty:ty ),+ $(,)?) => {
        #[allow(non_snake_case)]
        pub(crate) struct TlsRoot { $( $(#[$attr])* pub(crate) $field: $ty, )+ }
        ::std::thread_local! {
            static TLS_ROOT: TlsRoot =
                TlsRoot { $( $(#[$attr])* $field: ::core::default::Default::default(), )+ };
        }
        /// Borrow the crate's single thread-local root. Reentrant: the root itself holds no
        /// lock, so a slot's closure may reach another slot.
        #[inline]
        pub(crate) fn tls_root<R>(f: impl ::core::ops::FnOnce(&TlsRoot) -> R) -> R {
            TLS_ROOT.with(f)
        }
        /// Best-effort access for destructor paths after the crate's TLS has gone away.
        #[inline]
        #[allow(dead_code)]
        pub(crate) fn try_tls_root<R>(
            f: impl ::core::ops::FnOnce(&TlsRoot) -> R,
        ) -> ::core::result::Result<R, ::std::thread::AccessError> {
            TLS_ROOT.try_with(f)
        }
    };
}

/// One module's slots, stored as `$field` of the crate's [`tls_root!`].
// `crate::tls_root` is correct here, and `$crate` would be wrong: the root belongs to the crate
// expanding this macro, not to day-reactive. That resolution is what gives each crate a root of
// its own, so the lint is describing the intent rather than a mistake.
#[allow(clippy::crate_in_macro_def)]
#[macro_export]
macro_rules! tls_slots {
    ($field:ident; $( $(#[$attr:meta])* $vis:vis static $name:ident : $ty:ty = $init:expr ; )+) => {
        #[allow(non_snake_case)]
        pub(crate) struct TlsGroupSlots { $( $name: $ty, )+ }
        impl ::core::default::Default for TlsGroupSlots {
            fn default() -> Self { Self { $( $name: $init, )+ } }
        }
        $(
            $(#[$attr])*
            #[allow(non_camel_case_types, dead_code)]
            #[derive(Clone, Copy)]
            $vis struct $name;
            impl $name {
                #[inline]
                #[allow(dead_code)]
                $vis fn with<R>(self, f: impl ::core::ops::FnOnce(&$ty) -> R) -> R {
                    crate::tls_root(|r| f(&r.$field.$name))
                }
                #[inline]
                #[allow(dead_code)]
                $vis fn try_with<R>(
                    self,
                    f: impl ::core::ops::FnOnce(&$ty) -> R,
                ) -> ::core::result::Result<R, ::std::thread::AccessError> {
                    crate::try_tls_root(|r| f(&r.$field.$name))
                }
            }
        )+
    };
}

use std::any::{Any, TypeId};
#[cfg(test)]
use std::cell::Cell;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::marker::PhantomData;
use std::panic::Location;
use std::pin::Pin;
use std::rc::Rc;

use slotmap::{Key, SlotMap, new_key_type};

new_key_type! {
    pub struct NodeKey;
    pub struct ScopeKey;
}

// ---------------------------------------------------------------------------
// Runtime
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum NodeState {
    Clean,
    Check,
    Dirty,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum NodeKind {
    Signal,
    Memo,
    /// Effects, binds, watches: anything with a re-runnable reaction closure.
    Reaction,
}

/// Type-erased memo comparator (a monomorphized `PartialEq::eq`).
type MemoEq = fn(&dyn Any, &dyn Any) -> bool;

/// A node's stored value, shared so a reader can hold it while the runtime borrow is released.
///
/// `with`/`try_with` must run the caller's closure without holding the thread-local runtime
/// borrow (the closure routinely reads other signals, which re-enters `with_rt`). This used to be
/// done by taking the value out of the node and putting it back afterwards, which had two costs: a
/// re-entrant read of the same signal found the hole and reported "disposed", and a panic inside
/// the closure lost the value permanently. Sharing the cell instead lets a reader clone it out
/// cheaply, so concurrent reads work and the value is never in limbo.
type NodeValue = Rc<RefCell<Box<dyn Any>>>;

struct Node {
    kind: NodeKind,
    state: NodeState,
    value: Option<NodeValue>,
    /// Memo recompute (returns boxed new value), compared with `eq`.
    memo_compute: Option<Rc<dyn Fn() -> Box<dyn Any>>>,
    memo_eq: Option<MemoEq>,
    /// Reaction closure (effect/bind/watch body).
    reaction: Option<Rc<dyn Fn()>>,
    sources: Vec<NodeKey>,
    /// Callbacks an external dependency registry (day-model's trigger claims) hangs on this
    /// computation's current run, drained when the run's sources clear (re-track or disposal),
    /// mirroring the per-run lifetime of `sources` itself. Run outside the runtime borrow.
    run_cleanups: Vec<Box<dyn FnOnce()>>,
    observers: Vec<NodeKey>,
    // Computations restore this owner when they run, including lazy memo reads.
    scope: ScopeKey,
    /// Ordering: (priority, scope depth, creation seq). Priority 0 = structural binding.
    priority: u8,
    depth: u32,
    seq: u64,
    last_changed: u64,
    last_run: u64,
    queued: bool,
    created_at: &'static Location<'static>,
}

struct ScopeData {
    parent: ScopeKey,
    children: Vec<ScopeKey>,
    nodes: Vec<NodeKey>,
    cleanups: Vec<Box<dyn FnOnce()>>,
    context: HashMap<TypeId, Box<dyn Any>>,
    depth: u32,
}

struct Runtime {
    nodes: SlotMap<NodeKey, Node>,
    scopes: SlotMap<ScopeKey, ScopeData>,
    root_scope: ScopeKey,
    current_scope: ScopeKey,
    /// Observer stack; `None` = untracked frame.
    observers: Vec<Option<NodeKey>>,
    pending: Vec<NodeKey>,
    batch_depth: u32,
    draining: bool,
    tick: u64,
    next_seq: u64,
    scheduler: Option<Rc<dyn Fn()>>,
    schedule_posted: bool,
    /// The async-spawn door ([`install_spawner`]): runs a boxed future on the app's main-loop
    /// executor, returning an abort closure.
    spawner: Option<Spawner>,
    turn_end: Vec<Rc<dyn Fn()>>,
    /// One-shot callbacks for the end of the current turn ([`at_turn_end`]).
    turn_end_once: Vec<Box<dyn FnOnce()>>,
    warned_writes: HashSet<*const Location<'static>>,
}

impl Runtime {
    fn new() -> Self {
        let mut scopes = SlotMap::with_key();
        let root_scope = scopes.insert(ScopeData {
            parent: ScopeKey::null(),
            children: Vec::new(),
            nodes: Vec::new(),
            cleanups: Vec::new(),
            context: HashMap::new(),
            depth: 0,
        });
        Runtime {
            nodes: SlotMap::with_key(),
            scopes,
            root_scope,
            current_scope: root_scope,
            observers: Vec::new(),
            pending: Vec::new(),
            batch_depth: 0,
            draining: false,
            tick: 1,
            next_seq: 0,
            scheduler: None,
            schedule_posted: false,
            turn_end_once: Vec::new(),
            spawner: None,
            turn_end: Vec::new(),
            warned_writes: HashSet::new(),
        }
    }
}

crate::tls_group! {
    static RT: RefCell<Runtime> = RefCell::new(Runtime::new());
    static VIRTUAL_TIMERS: std::cell::Cell<bool> = std::cell::Cell::new(false);
}

/// Per-drain re-run cap (§4.2): panic in debug, warn-and-defer in release.
const RERUN_CAP: u32 = 100;

/// Per-turn cap on drain→turn-end rounds ([`flush_sync`]): same panic/warn split as
/// [`RERUN_CAP`]. Two rounds settle the normal case (a turn-end hook scheduling reactive
/// work, such as day-persistence's deferred requeries); reaching the cap means hooks are feeding
/// each other every round.
const TURN_ROUND_CAP: u32 = 8;

fn with_rt<R>(f: impl FnOnce(&mut Runtime) -> R) -> R {
    RT.with(|rt| f(&mut rt.borrow_mut()))
}

// ---------------------------------------------------------------------------
// Graph internals
// ---------------------------------------------------------------------------

#[track_caller]
fn create_node(rt: &mut Runtime, kind: NodeKind, scope: ScopeKey) -> NodeKey {
    let depth = rt.scopes.get(scope).map_or(0, |s| s.depth);
    let seq = rt.next_seq;
    rt.next_seq += 1;
    let key = rt.nodes.insert(Node {
        kind,
        state: NodeState::Clean,
        value: None,
        memo_compute: None,
        memo_eq: None,
        reaction: None,
        sources: Vec::new(),
        run_cleanups: Vec::new(),
        observers: Vec::new(),
        scope,
        priority: 1,
        depth,
        seq,
        last_changed: 0,
        last_run: 0,
        queued: false,
        created_at: Location::caller(),
    });
    if let Some(s) = rt.scopes.get_mut(scope) {
        s.nodes.push(key);
    }
    key
}

/// Register a tracked read: current observer gains `source` as a dependency.
fn track_read(rt: &mut Runtime, source: NodeKey) {
    if let Some(Some(obs)) = rt.observers.last().copied() {
        if obs == source {
            return;
        }
        let already = rt.nodes[obs].sources.contains(&source);
        if !already {
            rt.nodes[obs].sources.push(source);
            rt.nodes[source].observers.push(obs);
        }
    }
}

/// Unsubscribe `key` from its sources and hand back its run cleanups. The caller must run the
/// returned closures after releasing the runtime borrow: they call into consumers (day-model
/// claim release disposes trigger scopes) that re-enter the runtime.
#[must_use]
fn clear_sources(rt: &mut Runtime, key: NodeKey) -> Vec<Box<dyn FnOnce()>> {
    let sources = std::mem::take(&mut rt.nodes[key].sources);
    for s in sources {
        if let Some(n) = rt.nodes.get_mut(s)
            && let Some(pos) = n.observers.iter().position(|&o| o == key)
        {
            n.observers.swap_remove(pos);
        }
    }
    std::mem::take(&mut rt.nodes[key].run_cleanups)
}

/// Mark downstream after a source changed. Direct observers get `Dirty`; transitive
/// (through memos) get `Check`. Reactions are enqueued.
fn mark_observers(rt: &mut Runtime, source: NodeKey, level: NodeState) {
    // Small explicit stack to avoid recursion borrow issues.
    let mut stack: Vec<(NodeKey, NodeState)> = rt.nodes[source]
        .observers
        .iter()
        .map(|&o| (o, level))
        .collect();
    while let Some((key, level)) = stack.pop() {
        let Some(node) = rt.nodes.get_mut(key) else {
            continue;
        };
        if node.state >= level {
            continue; // already at least this dirty
        }
        node.state = level;
        match node.kind {
            NodeKind::Reaction => {
                if !node.queued {
                    node.queued = true;
                    rt.pending.push(key);
                }
            }
            NodeKind::Memo => {
                for &o in &rt.nodes[key].observers {
                    stack.push((o, NodeState::Check));
                }
            }
            NodeKind::Signal => {}
        }
    }
}

/// Enter a computation's owner and tracking frame together. A memo can be pulled by a
/// different window's reaction, and a queued effect can run after its caller has left scope.
/// Neither should inherit that caller's context or allocate state into its scope.
fn compute_in_owner<T>(key: NodeKey, f: impl FnOnce() -> T) -> Option<T> {
    let owner = with_rt(|rt| {
        let owner = rt.nodes.get(key)?.scope;
        rt.scopes.contains_key(owner).then_some(owner)
    })?;
    let scope = Scope {
        key: owner,
        _not_send: PhantomData,
    };
    Some(scope.enter(|| {
        with_rt(|rt| rt.observers.push(Some(key)));
        let _guard = rt_guard(|rt: &mut Runtime| {
            rt.observers.pop();
        });
        f()
    }))
}

/// Pull-refresh a memo: recompute if (transitively) dirty; bump `last_changed` only on real change.
fn refresh_memo(key: NodeKey) {
    let Some((state, kind)) = with_rt(|rt| rt.nodes.get(key).map(|n| (n.state, n.kind))) else {
        return;
    };
    if kind != NodeKind::Memo || state == NodeState::Clean {
        return;
    }
    if state == NodeState::Check {
        // Refresh sources; only recompute if one actually changed since our last run.
        let (sources, last_run) =
            with_rt(|rt| (rt.nodes[key].sources.clone(), rt.nodes[key].last_run));
        let mut any_changed = false;
        for s in sources {
            refresh_memo(s);
            if with_rt(|rt| rt.nodes.get(s).is_some_and(|n| n.last_changed > last_run)) {
                any_changed = true;
            }
        }
        if !any_changed {
            with_rt(|rt| {
                if let Some(n) = rt.nodes.get_mut(key) {
                    n.state = NodeState::Clean;
                }
            });
            return;
        }
    }
    // Recompute.
    let compute = with_rt(|rt| rt.nodes[key].memo_compute.clone());
    let Some(compute) = compute else { return };
    let cleanups = with_rt(|rt| clear_sources(rt, key));
    for f in cleanups {
        f();
    }
    let Some(new_value) = compute_in_owner(key, || compute()) else {
        return;
    };
    with_rt(|rt| {
        let tick = rt.tick;
        let Some(node) = rt.nodes.get_mut(key) else {
            return;
        };
        let changed = match (node.value.as_ref(), node.memo_eq) {
            (Some(old), Some(eq)) => {
                // A reader may be holding this cell; compare against it without disturbing them.
                let old = old.borrow();
                !eq(old.as_ref(), new_value.as_ref())
            }
            _ => true,
        };
        node.last_run = tick;
        node.state = NodeState::Clean;
        if changed {
            // Install a new cell rather than writing through the old one: a read in flight keeps
            // reading the value it borrowed, for the duration of its closure, instead of panicking.
            node.value = Some(Rc::new(RefCell::new(new_value)));
            node.last_changed = tick;
            rt.tick += 1;
        }
        // Downstream was already marked Check when we were invalidated; observers that pull us
        // will see last_changed. Nothing further to do here.
    });
}

/// Run one reaction if it is actually stale.
fn run_reaction(key: NodeKey) {
    let info = with_rt(|rt| {
        rt.nodes.get_mut(key).map(|n| {
            n.queued = false;
            (n.state, n.sources.clone(), n.last_run)
        })
    });
    let Some((state, sources, last_run)) = info else {
        return;
    };
    if state == NodeState::Clean {
        return;
    }
    if state == NodeState::Check {
        let mut any_changed = false;
        for s in &sources {
            refresh_memo(*s);
            if with_rt(|rt| rt.nodes.get(*s).is_some_and(|n| n.last_changed > last_run)) {
                any_changed = true;
                break;
            }
        }
        if !any_changed {
            with_rt(|rt| {
                if let Some(n) = rt.nodes.get_mut(key) {
                    n.state = NodeState::Clean;
                }
            });
            return;
        }
    }
    let reaction = with_rt(|rt| rt.nodes.get(key).and_then(|n| n.reaction.clone()));
    let Some(reaction) = reaction else { return };
    let cleanups = with_rt(|rt| {
        let cleanups = clear_sources(rt, key);
        if let Some(n) = rt.nodes.get_mut(key) {
            n.state = NodeState::Clean;
        }
        cleanups
    });
    // Released claims must drop before the fresh run tracks, and outside the borrow.
    for f in cleanups {
        f();
    }
    compute_in_owner(key, || reaction());
    with_rt(|rt| {
        let tick = rt.tick;
        rt.tick += 1;
        if let Some(n) = rt.nodes.get_mut(key) {
            n.last_run = tick;
        }
    });
}

/// Drain the pending queue to fixpoint, then run turn-end callbacks (§3.3 steps 2–3),
/// repeating both until the turn is quiescent. A turn-end callback may schedule new
/// reactive work (day-persistence's autosave flush re-derives live queries and diffs the
/// answers into signals); that work belongs to this turn: §3.3 step 2's "writes made
/// during the drain extend the current drain", extended across the turn-end boundary.
/// Left pending instead, every cross-row readout (a query-fed list, a derived bound)
/// would render one turn stale. Round two drains the deltas and re-runs the hooks, and
/// autosave then finds nothing dirty, so a settled app exits after two rounds;
/// The turn-round cap stops turn-end hooks that feed each other forever.
///
/// # Panics
///
/// In debug builds, panics when one effect re-runs past the per-drain cap (a reactive cycle)
/// or when turn-end callbacks keep scheduling work past the round cap. Release builds log a
/// warning and recover.
pub fn flush_sync() {
    let already = with_rt(|rt| {
        if rt.draining {
            return true;
        }
        rt.draining = true;
        false
    });
    if already {
        return; // re-entrant flush folds into the current drain
    }
    let mut round = 0u32;
    loop {
        round += 1;
        // Fresh per round: the re-run cap is per drain (§4.2), and each round is one drain.
        let mut run_counts: HashMap<NodeKey, u32> = HashMap::new();
        loop {
            let mut batch = with_rt(|rt| std::mem::take(&mut rt.pending));
            if batch.is_empty() {
                break;
            }
            // (priority, scope-depth, creation-seq): owners before descendants.
            with_rt(|rt| {
                batch.sort_by_key(|&k| {
                    rt.nodes.get(k).map_or((u8::MAX, u32::MAX, u64::MAX), |n| {
                        (n.priority, n.depth, n.seq)
                    })
                });
            });
            for key in batch {
                let count = run_counts.entry(key).or_insert(0);
                *count += 1;
                if *count > RERUN_CAP {
                    if *count == RERUN_CAP + 1 {
                        let loc = with_rt(|rt| rt.nodes.get(key).map(|n| n.created_at));
                        if let Some(loc) = loc {
                            debug_assert!(
                                false,
                                "day-reactive: effect created at {loc} re-ran more than {RERUN_CAP} times in one drain (reactive cycle?)"
                            );
                            log::warn!(
                                "day-reactive: effect created at {loc} exceeded the re-run cap; skipping it for the rest of this drain (the next source write re-arms it)"
                            );
                        }
                    }
                    // Break the cycle but leave the node runnable. This key was drained out of
                    // `pending` above with `queued` still true; without the reset here,
                    // `mark_observers` would never enqueue it again and the binding would be
                    // silently dead for the rest of the process. Clean + unqueued means the next
                    // source write re-marks and re-enqueues it with a fresh per-drain budget.
                    with_rt(|rt| {
                        if let Some(n) = rt.nodes.get_mut(key) {
                            n.queued = false;
                            n.state = NodeState::Clean;
                        }
                    });
                    continue;
                }
                run_reaction(key);
            }
        }
        let (once, turn_end) = with_rt(|rt| {
            rt.draining = false;
            rt.schedule_posted = false;
            (std::mem::take(&mut rt.turn_end_once), rt.turn_end.clone())
        });
        // One-shot work first: it settles what this turn changed (a toolbar composed once from
        // everything the turn contributed), which the standing hooks (layout) then see.
        for cb in once {
            cb();
        }
        for cb in turn_end {
            cb();
        }
        // Quiescent, or a nested flush inside a callback already settled everything.
        let more = with_rt(|rt| {
            if rt.pending.is_empty() {
                return false;
            }
            rt.draining = true;
            true
        });
        if !more {
            return;
        }
        if round >= TURN_ROUND_CAP {
            // The callbacks' first write posted a scheduled drain (draining was false
            // then), so the deferred work still runs next turn, the same recovery shape as
            // the re-run cap.
            with_rt(|rt| rt.draining = false);
            debug_assert!(
                false,
                "day-reactive: turn-end callbacks scheduled new reactive work for {TURN_ROUND_CAP} straight rounds in one turn (hooks feeding each other?)"
            );
            log::warn!(
                "day-reactive: turn-end callbacks still scheduling work after {TURN_ROUND_CAP} rounds; deferring the rest to the next turn"
            );
            return;
        }
    }
}

/// Reset the runtime to a clean idle state after a panic unwound through a drain or batch,
/// e.g. a reactive-cycle assertion (the rerun cap) that tripped inside a native event callback
/// which the backend *contained* (rather than letting it abort the process across the C ABI; a
/// GTK/Qt signal trampoline can't unwind). The in-flight `pending` work and the observer stack
/// are dropped (the next interaction re-derives them); persistent registrations (effects, memos,
/// turn-end hooks) are kept.
pub fn recover_from_panic() {
    with_rt(|rt| {
        rt.draining = false;
        rt.schedule_posted = false;
        rt.batch_depth = 0;
        rt.turn_end_once.clear();
        rt.pending.clear();
        rt.observers.clear();
        // The scope stack is unwound by `Scope::enter`'s guard, but a panic raised between
        // scopes (or from a callsite that set `current_scope` directly) can still leave it on a
        // disposed scope, where every later `Signal::new` would be born dead. Re-root it.
        rt.current_scope = rt.root_scope;
    });
}

/// After a write: schedule work. Inside a batch or drain, the fixpoint picks it up; outside,
/// post a coalesced drain through the installed scheduler (§3.3 step 3).
fn schedule_after_write(rt: &mut Runtime) -> Option<Rc<dyn Fn()>> {
    if rt.batch_depth > 0 || rt.draining {
        return None;
    }
    if rt.schedule_posted {
        return None;
    }
    rt.schedule_posted = true;
    rt.scheduler.clone()
}

fn signal_write_boxed(key: NodeKey, apply: impl FnOnce(&mut Box<dyn Any>) -> bool) {
    // Clone the shared cell out so `apply` (an `update` closure) runs with the runtime borrow
    // released, as a read's closure does: it may read other signals.
    let Some(cell) = with_rt(|rt| rt.nodes.get(key).and_then(|node| node.value.clone())) else {
        return;
    };
    // A write to a signal from inside its own `with`/`try_with` closure. Before the value
    // was shared this silently did nothing (the read's restore clobbered the write), so
    // say it plainly instead of losing the update.
    let Ok(mut value) = cell.try_borrow_mut() else {
        panic!(
            "day-reactive: wrote to a Signal while a with()/try_with() read of it is still \
             in flight — the write would be lost. Finish the read closure first (copy the \
             value out with get()) and write after it returns."
        )
    };
    let changed = apply(&mut value);
    drop(value);
    let poster = with_rt(|rt| {
        let node = rt.nodes.get_mut(key)?;
        if !changed {
            return None;
        }
        node.last_changed = rt.tick;
        rt.tick += 1;
        mark_observers(rt, key, NodeState::Dirty);
        schedule_after_write(rt)
    });
    if let Some(post) = poster {
        post();
    }
}

// ---------------------------------------------------------------------------
// Public: batching / scheduling / turn end
// ---------------------------------------------------------------------------

/// Run `f` in a batch: writes coalesce; the synchronous fixpoint drain runs at batch close.
/// Restores a piece of runtime state when it goes out of scope, on the normal path and on an
/// unwind. day-core contains panics at its trampoline boundaries (`pump_events`, posted tasks,
/// lifecycle) so a panicking app callback degrades the UI instead of aborting the process; that
/// guarantee is only worth anything if the reactive runtime is still coherent afterwards.
/// Restoring after `f()` returns is not enough, because that line is skipped on unwind.
fn rt_guard(f: impl FnOnce(&mut Runtime)) -> impl Drop {
    std::mem::DropGuard::new((), |()| with_rt(f))
}

pub fn batch<R>(f: impl FnOnce() -> R) -> R {
    with_rt(|rt| rt.batch_depth += 1);
    let r = {
        // Runs on unwind too, so a contained panic can't strand `batch_depth` above zero, which
        // would stop every later write from scheduling a drain (a silently frozen UI). Saturating:
        // if `recover_from_panic` already zeroed the depth mid-unwind, a plain `-= 1` here would
        // underflow: a panic inside this Drop, which is a process abort.
        let _g = rt_guard(|rt: &mut Runtime| rt.batch_depth = rt.batch_depth.saturating_sub(1));
        f()
    };
    let should_drain = with_rt(|rt| {
        rt.batch_depth == 0
            && !rt.draining
            && (!rt.pending.is_empty() || !rt.turn_end_once.is_empty())
    });
    if should_drain {
        flush_sync();
    }
    r
}

/// Force a synchronous fixpoint drain **now**, even inside an open [`batch`]. Event dispatch wraps
/// handlers in a batch (day-core), so a handler that needs its writes to drain immediately
/// (namely `with_animation`, whose ambient animation must be live *while* the resulting patches
/// apply) cannot rely on the batch's close (that runs later, after the scope ends). This
/// temporarily drops the batch depth so [`flush_sync`] runs, then restores it. No-op if a drain
/// is already in progress (the writes fold into it); harmless if nothing is pending.
pub fn flush_now() {
    let saved = with_rt(|rt| std::mem::replace(&mut rt.batch_depth, 0));
    // Restored on unwind too: the debug rerun-cap panic can cross here under an event-dispatch
    // batch, and skipping the restore would hand the enclosing batch guard a zero depth.
    let _g = rt_guard(move |rt: &mut Runtime| rt.batch_depth = saved);
    flush_sync();
}

/// Run `f` without tracking reads.
pub fn untrack<R>(f: impl FnOnce() -> R) -> R {
    with_rt(|rt| rt.observers.push(None));
    // Popped on unwind too: a stranded `None` observer would silently disable dependency
    // tracking for every read that followed, so nothing would ever update again.
    let _g = rt_guard(|rt: &mut Runtime| {
        rt.observers.pop();
    });
    f()
}

/// The identity of one reactive computation (a reaction or a memo) across its lifetime.
/// Opaque; `Copy + Eq + Hash`, so an external dependency registry can key per-computation
/// bookkeeping on it. Slotmap-generational underneath: a recycled slot is a new `RunId`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct RunId(NodeKey);

/// The computation currently tracking reads: `None` at top level and under [`untrack`].
pub fn active_run() -> Option<RunId> {
    with_rt(|rt| rt.observers.last().copied().flatten()).map(RunId)
}

/// Hang `f` on the active computation's current run: it fires when that computation next
/// re-tracks (a re-run clears its sources first) or is disposed. This is the hook that lets an
/// external dependency registry (day-model's trigger claims) mirror this graph's per-run
/// source bookkeeping. Returns `false`, registering nothing, when no computation is tracking.
pub fn on_run_retrack(f: impl FnOnce() + 'static) -> bool {
    with_rt(|rt| {
        let Some(Some(key)) = rt.observers.last().copied() else {
            return false;
        };
        match rt.nodes.get_mut(key) {
            Some(n) => {
                n.run_cleanups.push(Box::new(f));
                true
            }
            None => false,
        }
    })
}

/// Install "post a drain on the main loop". Backends call this once at startup.
pub fn install_scheduler(post: impl Fn() + 'static) {
    with_rt(|rt| rt.scheduler = Some(Rc::new(post)));
}

/// A boxed, `!Send` future for the [`install_spawner`] executor door.
pub type LocalBoxFuture = Pin<Box<dyn Future<Output = ()> + 'static>>;

/// The installed spawner: runs a future on the main-loop executor, returns its abort closure.
type Spawner = Rc<dyn Fn(LocalBoxFuture) -> Box<dyn FnOnce()>>;

/// Install the async-spawn door: `spawn` runs a future on the app's main-loop executor and
/// returns an abort closure (remove + drop the future). The abort must be a no-op once the
/// task has completed: [`AsyncData`] stores it after an eager first poll, so a synchronously
/// ready future has already finished by then. day-core's `launch_with` wires this to
/// `day::task` / `TaskHandle::abort`; call it once at startup (docs/async.md).
pub fn install_spawner(spawn: impl Fn(LocalBoxFuture) -> Box<dyn FnOnce()> + 'static) {
    with_rt(|rt| rt.spawner = Some(Rc::new(spawn)));
}

/// Spawn through the installed door ([`install_spawner`]); the [`on_main`] panic model.
fn spawn_local(fut: LocalBoxFuture) -> Box<dyn FnOnce()> {
    let spawner = with_rt(|rt| rt.spawner.clone());
    match spawner {
        Some(s) => s(fut),
        None => panic!("day-reactive: no spawner installed (backend not started)"),
    }
}

/// Register a callback run once after every fixpoint drain (day-core's layout turn).
pub fn on_turn_end(cb: impl Fn() + 'static) {
    with_rt(|rt| rt.turn_end.push(Rc::new(cb)));
}

/// Run `cb` once, when the current turn settles: after the drain inside a drain or a batch
/// (even a batch that leaves no reactive work behind), or right away when no turn is open.
///
/// This is how a consumer coalesces a burst of changes into one pass. Swapping a page
/// withdraws the old page's toolbar items and contributes the new page's within one turn, and
/// only the settled result is worth handing to the toolkit.
pub fn at_turn_end(cb: impl FnOnce() + 'static) {
    let now = with_rt(|rt| {
        if rt.draining || rt.batch_depth > 0 {
            rt.turn_end_once.push(Box::new(cb));
            None
        } else {
            Some(cb)
        }
    });
    if let Some(cb) = now {
        cb();
    }
}

// ---------------------------------------------------------------------------
// Cross-thread: the main poster + Setter
// ---------------------------------------------------------------------------

type MainPoster = Box<dyn Fn(Box<dyn FnOnce() + Send>) + Send + Sync>;
static MAIN_POSTER: std::sync::OnceLock<MainPoster> = std::sync::OnceLock::new();

/// Install the cross-thread → main-thread door. Backends call this once at startup.
pub fn install_main_poster(post: impl Fn(Box<dyn FnOnce() + Send>) + Send + Sync + 'static) {
    let _ = MAIN_POSTER.set(Box::new(post));
}

/// Whether a backend has installed the main poster yet, i.e. whether [`on_main`] would work
/// rather than panic. Platform glue that can be called before launch (a notification tap that
/// cold-starts the process) probes this and buffers instead of posting. The poster is set once
/// and never cleared, so a `false` can only become `true`: a caller that buffers on a false
/// negative is still correct, provided something drains the buffer at launch.
pub fn has_main_poster() -> bool {
    MAIN_POSTER.get().is_some()
}

/// Schedule `f` on the UI thread (usable from any thread once a backend installed the poster).
///
/// # Panics
///
/// Panics when no backend has installed the main poster yet (see [`has_main_poster`]).
pub fn on_main(f: impl FnOnce() + Send + 'static) {
    match MAIN_POSTER.get() {
        Some(post) => post(Box::new(f)),
        None => panic!("day-reactive: no main poster installed (backend not started)"),
    }
}

type DelayedPoster = Box<dyn Fn(u32, Box<dyn FnOnce() + Send>) + Send + Sync>;
static DELAYED_POSTER: std::sync::OnceLock<DelayedPoster> = std::sync::OnceLock::new();

/// Mock backend SPI. A virtual timer queue on this UI thread delivers in deadline order
/// itself. Comparing its deadlines against the process's real clock would wake sleeps early.
#[doc(hidden)]
#[cfg(feature = "mock-clock")]
pub fn set_virtual_timers(enabled: bool) {
    VIRTUAL_TIMERS.with(|mode| mode.set(enabled));
}

/// Install the timer door (`Platform::post_delayed`). Backends call this once at startup.
pub fn install_delayed_poster(
    post: impl Fn(u32, Box<dyn FnOnce() + Send>) + Send + Sync + 'static,
) {
    let _ = DELAYED_POSTER.set(Box::new(post));
}

/// Schedule `f` on the UI thread after (at least) `ms` milliseconds, the rail behind
/// `day::sleep` (docs/async.md).
///
/// # Panics
///
/// Panics when no backend has installed the delayed poster yet.
pub fn on_main_delayed(ms: u32, f: impl FnOnce() + Send + 'static) {
    let Some(post) = DELAYED_POSTER.get() else {
        panic!("day-reactive: no delayed poster installed (backend not started)")
    };
    #[cfg(all(feature = "mock-clock", not(target_arch = "wasm32")))]
    if VIRTUAL_TIMERS.with(std::cell::Cell::get) {
        return post(ms, Box::new(f));
    }
    #[cfg(not(target_arch = "wasm32"))]
    post(ms, delayed::arm(ms, Box::new(f)));
    // The browser's setTimeout provides its own ordering.
    #[cfg(target_arch = "wasm32")]
    post(ms, Box::new(f));
}

/// Deadline order for [`on_main_delayed`], whatever the native timer does when it runs late.
///
/// A native timer promises "not before", and several toolkits dispatch timers that are overdue
/// together in the order they were armed, not the order they were due: after a stalled main loop,
/// `GLib` runs a 200 ms timeout armed first before a 100 ms one armed after it. Sleeps would then
/// resolve out of order exactly when the app is busiest.
///
/// So the closures wait here, and each native timer runs every closure due by the time it
/// fires, earliest first. A closure is run by its own timer at the latest, and by an
/// earlier-armed, later-due timer when that one happens to be dispatched first.
///
/// A timer runs ahead of time only closures armed on the thread it fires on. That is every
/// sleep of an app, whose timers are armed and fired on the UI thread. It keeps a closure armed
/// elsewhere for its own timer, and it keeps the threads of a test binary, each a UI thread of
/// its own over the mock toolkit, from running one another's sleeps.
#[cfg(not(target_arch = "wasm32"))]
mod delayed {
    use std::sync::{Mutex, PoisonError};
    use std::thread::ThreadId;
    use std::time::{Duration, Instant};

    type Job = Box<dyn FnOnce() + Send>;

    struct Entry {
        due: Instant,
        /// Arming order, so two closures due at the same instant run first-armed first.
        seq: u64,
        /// The thread that armed it.
        thread: ThreadId,
        job: Job,
    }

    struct Queue {
        waiting: Vec<Entry>,
        next_seq: u64,
    }

    static QUEUE: Mutex<Queue> = Mutex::new(Queue {
        waiting: Vec::new(),
        next_seq: 0,
    });

    /// Queue `job` to be due `ms` from now; the returned closure is what the native timer runs.
    pub(super) fn arm(ms: u32, job: Job) -> Job {
        let due = Instant::now() + Duration::from_millis(u64::from(ms));
        let seq = {
            let mut queue = QUEUE.lock().unwrap_or_else(PoisonError::into_inner);
            let seq = queue.next_seq;
            queue.next_seq += 1;
            queue.waiting.push(Entry {
                due,
                seq,
                thread: std::thread::current().id(),
                job,
            });
            seq
        };
        Box::new(move || run_due(seq, due))
    }

    /// Run the closure armed as `own_seq` and every closure of this thread due by now (and in
    /// any case by `own`), earliest first: a timer that fires a hair early by this clock still
    /// runs the closure it was armed for.
    fn run_due(own_seq: u64, own: Instant) {
        let until = own.max(Instant::now());
        let here = std::thread::current().id();
        loop {
            // The lock is released before the closure runs: it may arm another timer.
            let job = {
                let mut queue = QUEUE.lock().unwrap_or_else(PoisonError::into_inner);
                queue
                    .waiting
                    .iter()
                    .enumerate()
                    .filter(|(_, e)| e.seq == own_seq || (e.thread == here && e.due <= until))
                    .min_by_key(|(_, e)| (e.due, e.seq))
                    .map(|(at, _)| at)
                    .map(|at| queue.waiting.swap_remove(at).job)
            };
            let Some(job) = job else { break };
            job();
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::sync::Arc;

        /// Timers dispatched late and in arming order still run their closures in deadline
        /// order: the case a stalled `GLib` main loop produces.
        #[test]
        fn overdue_timers_run_in_deadline_order_whatever_order_they_fire_in() {
            let ran = Arc::new(Mutex::new(Vec::new()));
            let mut timers = Vec::new();
            for ms in [200u32, 10, 100, 50] {
                let ran = ran.clone();
                timers.push(arm(ms, Box::new(move || ran.lock().unwrap().push(ms))));
            }
            // Everything is overdue by the time the loop gets round to it.
            std::thread::sleep(Duration::from_millis(230));
            for timer in timers {
                timer();
            }
            assert_eq!(*ran.lock().unwrap(), [10, 50, 100, 200]);
        }

        /// A timer runs its own closure even when nothing else is due, and leaves later ones.
        #[test]
        fn a_timer_runs_its_own_closure_and_nothing_due_later() {
            let ran = Arc::new(Mutex::new(Vec::new()));
            let note = |tag: &'static str| {
                let ran = ran.clone();
                Box::new(move || ran.lock().unwrap().push(tag)) as Job
            };
            let soon = arm(0, note("soon"));
            let later = arm(60_000, note("later"));
            soon();
            assert_eq!(*ran.lock().unwrap(), ["soon"]);
            // Fired a minute early by this clock: it still runs the closure it was armed for.
            later();
            assert_eq!(*ran.lock().unwrap(), ["soon", "later"]);
        }

        /// A timer firing on one thread leaves the closures armed on another for their own
        /// timers, however overdue they are.
        #[test]
        fn a_timer_leaves_another_threads_closures_alone() {
            let ran = Arc::new(Mutex::new(Vec::new()));
            let theirs = {
                let ran = ran.clone();
                std::thread::spawn(move || {
                    arm(0, Box::new(move || ran.lock().unwrap().push("theirs")))
                })
                .join()
                .unwrap()
            };
            let mine = {
                let ran = ran.clone();
                arm(60_000, Box::new(move || ran.lock().unwrap().push("mine")))
            };
            mine();
            assert_eq!(*ran.lock().unwrap(), ["mine"]);
            // Its own timer runs it, on whatever thread that fires.
            theirs();
            assert_eq!(*ran.lock().unwrap(), ["mine", "theirs"]);
        }
    }
}

// ---------------------------------------------------------------------------
// Scope
// ---------------------------------------------------------------------------

/// Ownership scope for signals/effects (§4.3). `Copy` handle; not `Send`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Scope {
    key: ScopeKey,
    _not_send: PhantomData<*const ()>,
}

impl Scope {
    pub fn current() -> Scope {
        Scope {
            key: with_rt(|rt| rt.current_scope),
            _not_send: PhantomData,
        }
    }

    pub fn root() -> Scope {
        Scope {
            key: with_rt(|rt| rt.root_scope),
            _not_send: PhantomData,
        }
    }

    /// Create a child of the current scope.
    pub fn child() -> Scope {
        Scope::current().create_child()
    }

    #[must_use]
    pub fn create_child(self) -> Scope {
        let key = with_rt(|rt| {
            let depth = rt.scopes.get(self.key).map_or(1, |s| s.depth + 1);
            let child = rt.scopes.insert(ScopeData {
                parent: self.key,
                children: Vec::new(),
                nodes: Vec::new(),
                cleanups: Vec::new(),
                context: HashMap::new(),
                depth,
            });
            if let Some(p) = rt.scopes.get_mut(self.key) {
                p.children.push(child);
            }
            child
        });
        Scope {
            key,
            _not_send: PhantomData,
        }
    }

    /// A scope owned by nobody; dispose it manually.
    pub fn detached() -> Scope {
        let key = with_rt(|rt| {
            rt.scopes.insert(ScopeData {
                parent: ScopeKey::null(),
                children: Vec::new(),
                nodes: Vec::new(),
                cleanups: Vec::new(),
                context: HashMap::new(),
                depth: 0,
            })
        });
        Scope {
            key,
            _not_send: PhantomData,
        }
    }

    /// Run `f` with `self` as the current scope.
    pub fn enter<R>(self, f: impl FnOnce() -> R) -> R {
        let prev = with_rt(|rt| std::mem::replace(&mut rt.current_scope, self.key));
        // Restored on unwind too. Otherwise a contained panic leaves the runtime parented to
        // this (usually transient, soon-disposed) scope, so every later `Signal::new` is created
        // dead and its first read panics with a misleading "read of disposed Signal".
        let _g = rt_guard(move |rt: &mut Runtime| rt.current_scope = prev);
        f()
    }

    pub fn on_cleanup(self, f: impl FnOnce() + 'static) {
        with_rt(|rt| {
            if let Some(s) = rt.scopes.get_mut(self.key) {
                s.cleanups.push(Box::new(f));
            }
        });
    }

    #[must_use]
    pub fn is_alive(self) -> bool {
        with_rt(|rt| rt.scopes.contains_key(self.key))
    }

    /// Dispose this scope: children first, then own nodes (unsubscribed + dropped) and cleanups.
    pub fn dispose(self) {
        let Some(children) = with_rt(|rt| rt.scopes.get(self.key).map(|s| s.children.clone()))
        else {
            return;
        };
        for c in children {
            (Scope {
                key: c,
                _not_send: PhantomData,
            })
            .dispose();
        }
        let Some((nodes, cleanups, parent)) = with_rt(|rt| {
            rt.scopes
                .remove(self.key)
                .map(|s| (s.nodes, s.cleanups, s.parent))
        }) else {
            return;
        };
        let mut run_cleanups: Vec<Box<dyn FnOnce()>> = Vec::new();
        with_rt(|rt| {
            if let Some(p) = rt.scopes.get_mut(parent)
                && let Some(pos) = p.children.iter().position(|&c| c == self.key)
            {
                p.children.swap_remove(pos);
            }
            for key in nodes {
                run_cleanups.extend(clear_sources(rt, key));
                // Detach us from downstream observers too.
                if let Some(node) = rt.nodes.get_mut(key) {
                    let observers = std::mem::take(&mut node.observers);
                    for o in observers {
                        if let Some(on) = rt.nodes.get_mut(o)
                            && let Some(pos) = on.sources.iter().position(|&s| s == key)
                        {
                            on.sources.swap_remove(pos);
                        }
                    }
                }
                rt.nodes.remove(key);
                // Pending entries for removed nodes are skipped at pop (generational key check).
            }
        });
        // A dying computation's per-run claims drop like a re-track would drop them: outside
        // the borrow, before the scope's own cleanups (which may release scope-level claims).
        for f in run_cleanups {
            f();
        }
        for c in cleanups {
            c();
        }
    }

    /// Provide a context value visible to this scope and its descendants.
    pub fn provide<T: 'static>(self, value: T) {
        with_rt(|rt| {
            if let Some(s) = rt.scopes.get_mut(self.key) {
                s.context.insert(TypeId::of::<T>(), Box::new(value));
            }
        });
    }

    /// Look up a context value here or in any ancestor (requires `T: Clone`).
    #[must_use]
    pub fn use_context<T: Clone + 'static>(self) -> Option<T> {
        with_rt(|rt| {
            let mut cur = self.key;
            while let Some(s) = rt.scopes.get(cur) {
                if let Some(v) = s.context.get(&TypeId::of::<T>()) {
                    return v.downcast_ref::<T>().cloned();
                }
                cur = s.parent;
            }
            None
        })
    }
}

// ---------------------------------------------------------------------------
// Signal
// ---------------------------------------------------------------------------

/// A `Copy`, `!Send` reactive value handle (§4.2).
pub struct Signal<T: 'static> {
    key: NodeKey,
    created_at: &'static Location<'static>,
    _m: PhantomData<*const T>,
}

impl<T: 'static> Clone for Signal<T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T: 'static> Copy for Signal<T> {}

impl<T: 'static> std::fmt::Debug for Signal<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Signal({:?})", self.key)
    }
}

impl<T: 'static> Signal<T> {
    #[track_caller]
    pub fn new(value: T) -> Self {
        Self::new_in(Scope::current(), value)
    }

    /// A process-global signal: allocated in the root scope regardless of where the call
    /// runs, so it never dies with a transient caller. **Every lazily-initialized global
    /// registry must use this, not [`Signal::new`]**, because a lazy global first touched inside a
    /// presented cover / pushed page / `when` arm otherwise inherits that scope and is
    /// disposed with it, and every later read panics (the day-localization locale signal was the
    /// observed case).
    #[track_caller]
    pub fn global(value: T) -> Self {
        Self::new_in(Scope::root(), value)
    }

    #[track_caller]
    pub fn new_in(scope: Scope, value: T) -> Self {
        let created_at = Location::caller();
        let key = with_rt(|rt| {
            let k = create_node(rt, NodeKind::Signal, scope.key);
            rt.nodes[k].value = Some(Rc::new(RefCell::new(Box::new(value) as Box<dyn Any>)));
            rt.nodes[k].created_at = created_at;
            k
        });
        Signal {
            key,
            created_at,
            _m: PhantomData,
        }
    }

    /// Tracked read by reference.
    ///
    /// # Panics
    ///
    /// Panics when the signal's scope was disposed. Use [`Signal::try_with`] in closures that
    /// can outlive their scope.
    #[track_caller]
    pub fn with<R>(self, f: impl FnOnce(&T) -> R) -> R {
        match self.try_with(f) {
            Some(r) => r,
            None => panic!(
                "day-reactive: read of disposed Signal created at {} (use try_with in closures that can outlive their scope)",
                self.created_at
            ),
        }
    }

    pub fn try_with<R>(self, f: impl FnOnce(&T) -> R) -> Option<R> {
        // Clone the shared cell out so `f` runs with the runtime borrow released (it routinely
        // reads other signals). The value stays in the node throughout, so a re-entrant read of
        // This signal inside `f` succeeds instead of reporting a disposed node, and a panic in
        // `f` cannot strand it.
        let cell = with_rt(|rt| {
            track_read(rt, self.key);
            rt.nodes.get(self.key).and_then(|n| n.value.clone())
        })?;
        let value = cell.borrow();
        value.downcast_ref::<T>().map(f)
    }

    pub fn with_untracked<R>(self, f: impl FnOnce(&T) -> R) -> R {
        untrack(|| self.with(f))
    }

    #[track_caller]
    #[must_use]
    pub fn get(self) -> T
    where
        T: Clone,
    {
        self.with(std::clone::Clone::clone)
    }

    #[must_use]
    pub fn try_get(self) -> Option<T>
    where
        T: Clone,
    {
        self.try_with(std::clone::Clone::clone)
    }

    #[must_use]
    pub fn get_untracked(self) -> T
    where
        T: Clone,
    {
        untrack(|| self.get())
    }

    /// Mark-only tracked read (subscribe without reading).
    pub fn track(self) {
        with_rt(|rt| track_read(rt, self.key));
    }

    #[track_caller]
    pub fn set(self, value: T) {
        self.write_check(move |slot| {
            *slot = value;
            true
        });
    }

    #[track_caller]
    pub fn set_if_changed(self, value: T)
    where
        T: PartialEq,
    {
        self.write_check(move |slot| {
            if *slot == value {
                false
            } else {
                *slot = value;
                true
            }
        });
    }

    #[track_caller]
    pub fn update(self, f: impl FnOnce(&mut T)) {
        self.write_check(move |slot| {
            f(slot);
            true
        });
    }

    #[track_caller]
    fn write_check(self, apply: impl FnOnce(&mut T) -> bool) {
        let alive = with_rt(|rt| rt.nodes.contains_key(self.key));
        if !alive {
            // Writes to disposed handles are defined no-ops (§4.3), warned once per callsite.
            let loc = Location::caller();
            let first = with_rt(|rt| rt.warned_writes.insert(std::ptr::from_ref(loc)));
            if first && cfg!(debug_assertions) {
                log::warn!(
                    "day-reactive: write at {loc} to a disposed signal (created at {}) ignored",
                    self.created_at
                );
            }
            return;
        }
        signal_write_boxed(self.key, |boxed| match boxed.downcast_mut::<T>() {
            Some(slot) => apply(slot),
            None => false,
        });
    }

    /// A `Send` write-only handle (§3.3).
    #[must_use]
    pub fn setter(self) -> Setter<T>
    where
        T: Send,
    {
        Setter {
            key: self.key,
            _m: PhantomData,
        }
    }
}

/// `Send` write-only handle to a signal; delivery hops to the UI thread via the main poster.
/// Writes after disposal are silent no-ops (§4.3).
pub struct Setter<T: Send + 'static> {
    key: NodeKey,
    _m: PhantomData<fn(T)>,
}

impl<T: Send + 'static> Clone for Setter<T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T: Send + 'static> Copy for Setter<T> {}

impl<T: Send + 'static> Setter<T> {
    pub fn set(self, value: T) {
        let key = self.key;
        on_main(move || {
            let poster = with_rt(|rt| {
                let cell = rt.nodes.get(key)?.value.clone()?;
                {
                    let mut boxed = cell.try_borrow_mut().ok()?;
                    let slot = boxed.downcast_mut::<T>()?;
                    *slot = value;
                }
                let node = rt.nodes.get_mut(key)?;
                node.last_changed = rt.tick;
                rt.tick += 1;
                mark_observers(rt, key, NodeState::Dirty);
                schedule_after_write(rt)
            });
            if let Some(post) = poster {
                post();
            }
        });
    }
}

// ---------------------------------------------------------------------------
// Memo
// ---------------------------------------------------------------------------

/// Cached, equality-diffed derived value (§4.2).
pub struct Memo<T: 'static> {
    key: NodeKey,
    created_at: &'static Location<'static>,
    _m: PhantomData<*const T>,
}

impl<T: 'static> Clone for Memo<T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T: 'static> Copy for Memo<T> {}

impl<T: 'static> Memo<T> {
    #[track_caller]
    pub fn new(f: impl Fn() -> T + 'static) -> Self
    where
        T: PartialEq,
    {
        Self::new_with_eq(f, |a, b| a == b)
    }

    #[track_caller]
    pub fn new_with_eq(f: impl Fn() -> T + 'static, eq: fn(&T, &T) -> bool) -> Self {
        let created_at = Location::caller();
        // The value is stored as EqBox<T> (value + comparator together), so diffing needs no
        // specialization and the arena-level eq is a plain fn pointer (eqbox_eq::<T>).
        let key = with_rt(|rt| {
            let scope = rt.current_scope;
            create_node(rt, NodeKind::Memo, scope)
        });
        let compute: Rc<dyn Fn() -> Box<dyn Any>> =
            Rc::new(move || Box::new(EqBox { value: f(), eq }) as Box<dyn Any>);
        with_rt(|rt| {
            let node = &mut rt.nodes[key];
            node.memo_compute = Some(compute);
            node.memo_eq = Some(eqbox_eq::<T>);
            node.state = NodeState::Dirty; // lazy: computed on first read
            node.created_at = created_at;
        });
        Memo {
            key,
            created_at,
            _m: PhantomData,
        }
    }

    /// Tracked read by reference, recomputing first when a source changed.
    ///
    /// # Panics
    ///
    /// Panics when the memo's scope was disposed.
    #[track_caller]
    pub fn with<R>(self, f: impl FnOnce(&T) -> R) -> R {
        refresh_memo(self.key);
        let value = with_rt(|rt| {
            track_read(rt, self.key);
            rt.nodes.get(self.key).and_then(|n| n.value.clone())
        });
        match value {
            // Shared, like `Signal::try_with`: the memo stays readable while `f` runs.
            Some(cell) => {
                let boxed = cell.borrow();
                boxed.downcast_ref::<EqBox<T>>().map_or_else(
                    || panic!("day-reactive: memo type mismatch"),
                    |e| f(&e.value),
                )
            }
            None => panic!(
                "day-reactive: read of disposed Memo created at {}",
                self.created_at
            ),
        }
    }

    #[track_caller]
    #[must_use]
    pub fn get(self) -> T
    where
        T: Clone,
    {
        self.with(std::clone::Clone::clone)
    }
}

/// Value + comparator stored together so memo diffing needs no specialization.
struct EqBox<T> {
    value: T,
    eq: fn(&T, &T) -> bool,
}

fn eqbox_eq<T: 'static>(a: &dyn Any, b: &dyn Any) -> bool {
    match (a.downcast_ref::<EqBox<T>>(), b.downcast_ref::<EqBox<T>>()) {
        (Some(a), Some(b)) => (a.eq)(&a.value, &b.value),
        _ => false,
    }
}

// ---------------------------------------------------------------------------
// Effect / bind / watch / Trigger
// ---------------------------------------------------------------------------

/// A reaction that re-runs when its tracked reads change. Runs once at creation.
/// Every run enters the scope that created it. Ambient context and any new state or
/// cleanup registrations belong to that owner, including when another scope triggers it.
pub struct Effect;

impl Effect {
    // Constructor-style registration: the reaction is owned by the current Scope (disposed
    // with it), so there is no handle value to return.
    #[allow(clippy::new_ret_no_self)]
    #[track_caller]
    pub fn new(f: impl Fn() + 'static) {
        create_reaction(Rc::new(f), 1);
    }
}

#[track_caller]
fn create_reaction(f: Rc<dyn Fn()>, priority: u8) -> NodeKey {
    let created_at = Location::caller();
    let key = with_rt(|rt| {
        let scope = rt.current_scope;
        let k = create_node(rt, NodeKind::Reaction, scope);
        rt.nodes[k].reaction = Some(f);
        rt.nodes[k].priority = priority;
        rt.nodes[k].created_at = created_at;
        k
    });
    let reaction = with_rt(|rt| rt.nodes[key].reaction.clone());
    if let Some(reaction) = reaction {
        compute_in_owner(key, || reaction());
    }
    with_rt(|rt| {
        let tick = rt.tick;
        rt.tick += 1;
        if let Some(n) = rt.nodes.get_mut(key) {
            n.last_run = tick;
        }
    });
    key
}

/// The binding primitive (§4.2): compute (tracked) + apply (untracked), equality-gated.
/// Structural priority: bindings drain before plain effects. `apply` receives the new value
/// by reference so `V` needs only `PartialEq` (no `Clone`).
#[track_caller]
pub fn bind<V: PartialEq + 'static>(
    compute: impl Fn() -> V + 'static,
    apply: impl Fn(&V) + 'static,
) {
    let last: RefCell<Option<V>> = RefCell::new(None);
    create_reaction(
        Rc::new(move || {
            let v = compute();
            if last.borrow().as_ref() != Some(&v) {
                untrack(|| apply(&v));
                *last.borrow_mut() = Some(v);
            }
        }),
        0,
    );
}

/// `bind` pre-seeded with the value already applied at build time: the initial run does not
/// re-apply (pieces pass initial values through realize props; §5.2's no-duplicate-op rule).
#[track_caller]
pub fn bind_seeded<V: PartialEq + 'static>(
    seed: V,
    compute: impl Fn() -> V + 'static,
    apply: impl Fn(&V) + 'static,
) {
    let last: RefCell<Option<V>> = RefCell::new(Some(seed));
    create_reaction(
        Rc::new(move || {
            let v = compute();
            if last.borrow().as_ref() != Some(&v) {
                untrack(|| apply(&v));
                *last.borrow_mut() = Some(v);
            }
        }),
        0,
    );
}

/// `bind` for payloads without `PartialEq`, applying on every recompute.
#[track_caller]
pub fn bind_always<V: 'static>(compute: impl Fn() -> V + 'static, apply: impl Fn(V) + 'static) {
    create_reaction(
        Rc::new(move || {
            let v = compute();
            untrack(|| apply(v));
        }),
        0,
    );
}

/// Derive-state without effect-write loops (§4.2): `source` is tracked; `cb` runs untracked
/// with (new, old). Does not fire for the initial value: a "load whatever is selected"
/// reaction has to run once by hand first, or use [`bind`], which applies the initial value
/// and then every change.
#[track_caller]
pub fn watch<S: Clone + 'static>(
    source: impl Fn() -> S + 'static,
    cb: impl Fn(&S, Option<&S>) + 'static,
) {
    let prev: RefCell<Option<S>> = RefCell::new(None);
    create_reaction(
        Rc::new(move || {
            let new = source();
            let old = prev.borrow_mut().replace(new.clone());
            if old.is_some() {
                untrack(|| cb(&new, old.as_ref()));
            }
        }),
        1,
    );
}

/// Data-less invalidation source.
#[derive(Clone, Copy)]
pub struct Trigger {
    signal: Signal<u64>,
}

impl Trigger {
    #[track_caller]
    #[must_use]
    pub fn new() -> Self {
        Trigger {
            signal: Signal::new(0),
        }
    }
    pub fn track(self) {
        self.signal.track();
    }
    pub fn notify(self) {
        self.signal.update(|v| *v = v.wrapping_add(1));
    }
}

impl Default for Trigger {
    fn default() -> Self {
        Self::new()
    }
}

// ---------------------------------------------------------------------------
// Two-way binding surface (§5.3)
// ---------------------------------------------------------------------------

/// A readable-writable value a control can bind to two-way: a `Signal`, or any projection that
/// knows how to read and write its own slot (day-model's `Field` is the other implementor).
///
/// The trait lives here rather than in day-pieces so a store crate can implement it without
/// depending on the piece vocabulary; day-pieces re-exports it, so piece code sees no move.
pub trait Binding<T: 'static>: Clone + 'static {
    /// Tracked read: the current value, subscribing the running computation to changes.
    fn read(&self) -> T;
    /// Untracked read: the current value, subscribing nothing (the reactive world's "peek").
    fn peek(&self) -> T;
    /// Write the value, waking whatever tracks it.
    fn write(&self, v: T);
    /// A live write mid-gesture (`Event::ValueChanged`): readers must follow, but nothing
    /// durable should key off it. Defaults to [`Binding::write`]: a plain signal has no
    /// notion of "durable", and a degraded backend that never commits stays correct.
    fn write_preview(&self, v: T) {
        self.write(v);
    }
    /// The settled value that ends a gesture (`Event::ValueCommitted`). Defaults to
    /// [`Binding::write`]; a day-model field seals its preview session here: one change
    /// record, one undo unit, one UPDATE for the whole drag.
    fn write_commit(&self, v: T) {
        self.write(v);
    }
    /// Seal the last preview when its control is disposed. Persistent bindings default to
    /// committing; scope-owned signals have already received the preview and may be gone.
    fn write_teardown(&self, v: T) {
        self.write_commit(v);
    }
    /// Close an open preview session without recording it: the app wrote a value of its own over
    /// what the gesture previewed (a text field's text replaced while being typed in), and that
    /// write recorded its own change. The next preview starts a fresh session whose prior is
    /// the app's value. Defaults to nothing: a plain signal keeps no session.
    fn end_preview(&self) {}
}

impl<T: Clone + 'static> Binding<T> for Signal<T> {
    fn read(&self) -> T {
        self.get()
    }
    fn peek(&self) -> T {
        self.get_untracked()
    }
    fn write(&self, v: T) {
        self.set(v);
    }
    fn write_teardown(&self, _v: T) {}
}

/// The object-safe half of [`Binding`], behind [`AnyBinding`]. Its methods carry an `erased_`
/// prefix so a call on a `Signal` inside this crate never sees two candidates named `read`.
trait ErasedBinding<T: 'static> {
    fn erased_read(&self) -> T;
    fn erased_peek(&self) -> T;
    fn erased_write(&self, v: T);
    fn erased_write_preview(&self, v: T);
    fn erased_write_commit(&self, v: T);
    fn erased_write_teardown(&self, v: T);
    fn erased_end_preview(&self);
}

impl<T: 'static, B: Binding<T>> ErasedBinding<T> for B {
    fn erased_read(&self) -> T {
        Binding::read(self)
    }
    fn erased_peek(&self) -> T {
        Binding::peek(self)
    }
    fn erased_write(&self, v: T) {
        Binding::write(self, v);
    }
    fn erased_write_preview(&self, v: T) {
        Binding::write_preview(self, v);
    }
    fn erased_write_commit(&self, v: T) {
        Binding::write_commit(self, v);
    }
    fn erased_write_teardown(&self, v: T) {
        Binding::write_teardown(self, v);
    }
    fn erased_end_preview(&self) {
        Binding::end_preview(self);
    }
}

/// A type-erased [`Binding`]: what a piece stores when its builder takes `impl Binding<T>`
/// (docs/api-style.md "Three input spellings"), so the piece itself needs no type parameter
/// per bound value.
///
/// `Copy`, like [`Signal`], so it captures into closures the same way: the erased binding lives
/// in a slot owned by the reactive scope that created it, which is the scope building the
/// piece. Reads and writes forward to the binding it wraps, preview and commit included.
pub struct AnyBinding<T: 'static> {
    slot: Signal<Rc<dyn ErasedBinding<T>>>,
}

impl<T: 'static> Clone for AnyBinding<T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T: 'static> Copy for AnyBinding<T> {}

impl<T: 'static> AnyBinding<T> {
    /// Erase `binding`. Call it where the piece is built: the slot belongs to the current scope.
    pub fn new(binding: impl Binding<T>) -> Self {
        let erased: Rc<dyn ErasedBinding<T>> = Rc::new(binding);
        AnyBinding {
            slot: Signal::new(erased),
        }
    }
    fn inner(self) -> Rc<dyn ErasedBinding<T>> {
        self.slot.get_untracked()
    }
    /// Tracked read.
    #[must_use]
    pub fn get(self) -> T {
        self.inner().erased_read()
    }
    /// Tracked read, or `None` once the scope that created the binding is disposed.
    #[must_use]
    pub fn try_get(self) -> Option<T> {
        self.slot.try_get().map(|b| b.erased_read())
    }
    /// Untracked read.
    #[must_use]
    pub fn get_untracked(self) -> T {
        self.inner().erased_peek()
    }
    /// Tracked read through a projection.
    pub fn with<R>(self, f: impl FnOnce(&T) -> R) -> R {
        let v = self.inner().erased_read();
        f(&v)
    }
    /// Write, waking whatever tracks the binding.
    pub fn set(self, v: T) {
        self.inner().erased_write(v);
    }
    /// Write only when the value differs from the current one.
    pub fn set_if_changed(self, v: T)
    where
        T: PartialEq,
    {
        let b = self.inner();
        if b.erased_peek() != v {
            b.erased_write(v);
        }
    }
    /// Read the current value, let `f` change it, write it back.
    pub fn update(self, f: impl FnOnce(&mut T)) {
        let b = self.inner();
        let mut v = b.erased_peek();
        f(&mut v);
        b.erased_write(v);
    }
}

impl<T: 'static> Binding<T> for AnyBinding<T> {
    fn read(&self) -> T {
        self.inner().erased_read()
    }
    fn peek(&self) -> T {
        self.inner().erased_peek()
    }
    fn write(&self, v: T) {
        self.inner().erased_write(v);
    }
    fn write_preview(&self, v: T) {
        self.inner().erased_write_preview(v);
    }
    fn write_commit(&self, v: T) {
        self.inner().erased_write_commit(v);
    }
    fn write_teardown(&self, v: T) {
        self.inner().erased_write_teardown(v);
    }
    fn end_preview(&self) {
        self.inner().erased_end_preview();
    }
}

mod async_data;
pub use async_data::{AsyncData, AsyncDataOptions, LoadState};

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell as StdCell;
    use std::rc::Rc;

    fn counter() -> (Rc<StdCell<u32>>, impl Fn()) {
        let c = Rc::new(StdCell::new(0));
        let c2 = c.clone();
        (c, move || c2.set(c2.get() + 1))
    }

    #[test]
    fn signal_get_set() {
        let s = Signal::new(1);
        assert_eq!(s.get(), 1);
        s.set(5);
        assert_eq!(s.get(), 5);
        s.update(|v| *v += 1);
        assert_eq!(s.get(), 6);
    }

    #[test]
    fn signal_teardown_does_not_write_after_scope_disposal() {
        let scope = Scope::child();
        let warned = with_rt(|rt| rt.warned_writes.len());
        scope.enter(|| {
            let signal = Signal::new(String::new());
            signal.write_preview("Fixture final edit".into());
            assert_eq!(signal.peek(), "Fixture final edit");
            Scope::current().on_cleanup(move || {
                signal.write_teardown("Fixture final edit".into());
            });
        });
        scope.dispose();
        assert_eq!(with_rt(|rt| rt.warned_writes.len()), warned);
    }

    #[test]
    fn persistent_binding_teardown_seals_preview() {
        #[derive(Clone)]
        struct FixtureBinding(Rc<RefCell<Vec<String>>>);
        impl Binding<String> for FixtureBinding {
            fn read(&self) -> String {
                String::new()
            }
            fn peek(&self) -> String {
                self.read()
            }
            fn write(&self, value: String) {
                self.0.borrow_mut().push(value);
            }
            fn write_preview(&self, _value: String) {}
        }
        let committed = Rc::new(RefCell::new(Vec::new()));
        let binding = FixtureBinding(committed.clone());
        let scope = Scope::child();
        scope.enter(|| {
            binding.write_preview("Fixture edit".into());
            Scope::current().on_cleanup(move || binding.write_teardown("Fixture edit".into()));
        });
        assert!(committed.borrow().is_empty());
        scope.dispose();
        assert_eq!(*committed.borrow(), ["Fixture edit"]);
    }

    #[test]
    fn effect_reruns_on_change() {
        let s = Signal::new(1);
        let (count, bump) = counter();
        Effect::new(move || {
            s.track();
            bump();
        });
        assert_eq!(count.get(), 1); // initial run
        batch(|| s.set(2));
        assert_eq!(count.get(), 2);
        batch(|| s.set(3));
        assert_eq!(count.get(), 3);
    }

    #[test]
    fn batch_coalesces() {
        let s = Signal::new(0);
        let (count, bump) = counter();
        Effect::new(move || {
            s.track();
            bump();
        });
        batch(|| {
            s.set(1);
            s.set(2);
            s.set(3);
        });
        assert_eq!(count.get(), 2); // initial + one drain
        assert_eq!(s.get(), 3);
    }

    #[test]
    fn set_if_changed_no_op() {
        let s = Signal::new(7);
        let (count, bump) = counter();
        Effect::new(move || {
            s.track();
            bump();
        });
        batch(|| s.set_if_changed(7));
        assert_eq!(count.get(), 1); // no re-run
    }

    #[test]
    fn memo_caches_and_diffs() {
        let s = Signal::new(1);
        let computes = Rc::new(StdCell::new(0));
        let c2 = computes.clone();
        let doubled = Memo::new(move || {
            c2.set(c2.get() + 1);
            s.get() * 2
        });
        assert_eq!(doubled.get(), 2);
        assert_eq!(doubled.get(), 2);
        assert_eq!(computes.get(), 1); // cached
        let (effect_runs, bump) = counter();
        Effect::new(move || {
            let _ = doubled.get();
            bump();
        });
        assert_eq!(effect_runs.get(), 1);
        batch(|| s.set(1)); // same value → memo recomputes? signal changed, memo recomputes, same output
        // memo output unchanged (1*2 == 2)? s was already 1 → set(1) marks dirty (set is not diffed)
        assert_eq!(effect_runs.get(), 1); // memo diffing gates the effect
        batch(|| s.set(5));
        assert_eq!(doubled.get(), 10);
        assert_eq!(effect_runs.get(), 2);
    }

    #[test]
    fn bind_applies_on_change_only() {
        let s = Signal::new(1);
        let applied: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
        let a2 = applied.clone();
        bind(
            move || s.get().to_string(),
            move |v| a2.borrow_mut().push(v.clone()),
        );
        assert_eq!(*applied.borrow(), vec!["1"]);
        batch(|| s.set(2));
        assert_eq!(*applied.borrow(), vec!["1", "2"]);
        batch(|| s.update(|v| *v = 2)); // update always marks; bind's eq gate stops the apply
        assert_eq!(*applied.borrow(), vec!["1", "2"]);
    }

    #[test]
    fn watch_skips_initial_and_passes_old() {
        type Log = Rc<RefCell<Vec<(i32, Option<i32>)>>>;
        let s = Signal::new(10);
        let log: Log = Rc::new(RefCell::new(Vec::new()));
        let l2 = log.clone();
        watch(
            move || s.get(),
            move |new, old| l2.borrow_mut().push((*new, old.copied())),
        );
        assert!(log.borrow().is_empty());
        batch(|| s.set(11));
        assert_eq!(*log.borrow(), vec![(11, Some(10))]);
    }

    #[test]
    fn scope_dispose_stops_effects_and_write_is_noop() {
        let s = Signal::new(0);
        let (count, bump) = counter();
        let scope = Scope::child();
        let inner = scope.enter(|| {
            let inner = Signal::new(1);
            Effect::new(move || {
                s.track();
                bump();
            });
            inner
        });
        assert_eq!(count.get(), 1);
        batch(|| s.set(1));
        assert_eq!(count.get(), 2);
        scope.dispose();
        batch(|| s.set(2));
        assert_eq!(count.get(), 2); // effect gone
        inner.set(9); // silent no-op
        assert_eq!(inner.try_get(), None);
    }

    #[test]
    fn dispose_during_drain_skips_pending() {
        let s = Signal::new(0);
        let scope = Scope::child();
        let (count, bump) = counter();
        // Owner effect (created first in outer scope) disposes the child scope when s becomes 1.
        let scope_cell = Rc::new(StdCell::new(Some(scope)));
        let sc = scope_cell.clone();
        Effect::new(move || {
            if s.get() == 1
                && let Some(scope) = sc.take()
            {
                scope.dispose();
            }
        });
        scope.enter(|| {
            Effect::new(move || {
                s.track();
                bump();
            });
        });
        assert_eq!(count.get(), 1);
        batch(|| s.set(1));
        // Owner ran first (created earlier, same depth? owner depth 0 < child depth 1) and
        // disposed the child → child effect must not run again.
        assert_eq!(count.get(), 1);
    }

    #[test]
    fn fixpoint_extends_drain() {
        let a = Signal::new(0);
        let b = Signal::new(0);
        let (count, bump) = counter();
        Effect::new(move || {
            if a.get() == 1 {
                b.set(1); // write during drain extends the drain
            }
        });
        Effect::new(move || {
            b.track();
            bump();
        });
        assert_eq!(count.get(), 1);
        batch(|| a.set(1));
        assert_eq!(count.get(), 2);
        assert_eq!(b.get(), 1);
    }

    // Debug-only: release warns-and-defers instead of panicking (the release
    // side is pinned by `unwind_safety_tests::rerun_cap_defers_instead_of_killing_the_binding`).
    #[cfg(debug_assertions)]
    #[test]
    #[should_panic(expected = "re-ran more than")]
    fn rerun_cap_panics_in_debug() {
        let s = Signal::new(0);
        Effect::new(move || {
            let v = s.get();
            s.set(v + 1); // classic cycle
        });
        batch(|| s.set(1));
    }

    #[test]
    fn context_provides_down() {
        #[derive(Clone, PartialEq, Debug)]
        struct Theme(u32);
        let scope = Scope::child();
        scope.provide(Theme(7));
        let child = scope.create_child();
        assert_eq!(child.use_context::<Theme>(), Some(Theme(7)));
        scope.dispose();
    }

    #[test]
    fn trigger_notifies() {
        let t = Trigger::new();
        let (count, bump) = counter();
        Effect::new(move || {
            t.track();
            bump();
        });
        batch(|| t.notify());
        assert_eq!(count.get(), 2);
    }

    #[test]
    fn turn_end_runs_after_fixpoint() {
        let s = Signal::new(0);
        let order: Rc<RefCell<Vec<&'static str>>> = Rc::new(RefCell::new(Vec::new()));
        let o1 = order.clone();
        Effect::new(move || {
            s.track();
            o1.borrow_mut().push("effect");
        });
        let o2 = order.clone();
        on_turn_end(move || o2.borrow_mut().push("turn-end"));
        order.borrow_mut().clear();
        batch(|| s.set(1));
        assert_eq!(*order.borrow(), vec!["effect", "turn-end"]);
    }

    #[test]
    fn at_turn_end_waits_for_the_turn_and_runs_once() {
        let s = Signal::new(0);
        let order: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
        // Outside a turn: now.
        let o = order.clone();
        at_turn_end(move || o.borrow_mut().push("now".into()));
        assert_eq!(*order.borrow(), vec!["now".to_string()]);
        order.borrow_mut().clear();
        // Inside a batch: after the drain, and before the standing hooks.
        let o1 = order.clone();
        Effect::new(move || {
            let v = s.get();
            o1.borrow_mut().push(format!("effect {v}"));
        });
        let o2 = order.clone();
        on_turn_end(move || o2.borrow_mut().push("standing".into()));
        order.borrow_mut().clear();
        let o3 = order.clone();
        batch(|| {
            at_turn_end(move || o3.borrow_mut().push("once".into()));
            s.set(1);
        });
        assert_eq!(*order.borrow(), vec!["effect 1", "once", "standing"]);
        // A batch with no reactive work still ends its turn for a deferred callback.
        order.borrow_mut().clear();
        let o4 = order.clone();
        batch(|| at_turn_end(move || o4.borrow_mut().push("quiet".into())));
        assert_eq!(*order.borrow(), vec!["quiet", "standing"]);
    }

    #[test]
    fn bindings_run_before_effects() {
        let s = Signal::new(0);
        let order: Rc<RefCell<Vec<&'static str>>> = Rc::new(RefCell::new(Vec::new()));
        let o1 = order.clone();
        // Plain effect created first (lower seq); priority must still put the bind first.
        Effect::new(move || {
            s.track();
            o1.borrow_mut().push("effect");
        });
        let o2 = order.clone();
        bind(move || s.get(), move |_| o2.borrow_mut().push("bind"));
        order.borrow_mut().clear();
        batch(|| s.set(1));
        assert_eq!(*order.borrow(), vec!["bind", "effect"]);
    }
}

#[cfg(test)]
mod async_data_tests {
    use super::*;
    use std::cell::Cell;
    use std::task::{Context, Poll, RawWaker, RawWakerVTable, Waker};

    // ---- test executor: mirrors day::task's shape (eager first poll; abort = remove+drop;
    // pump() re-polls whatever is still pending). `ABORTED` records aborts of still-pending
    // tasks, the probe the latest-wins/disposal tests read. All thread-local: each #[test]
    // thread gets a fresh Runtime and a fresh executor.

    thread_local! {
        static TEST_TASKS: RefCell<Vec<(u64, Option<LocalBoxFuture>)>> =
            const { RefCell::new(Vec::new()) };
        static NEXT_ID: Cell<u64> = const { Cell::new(1) };
        static ABORTED: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) };
        static INSTALLED: Cell<bool> = const { Cell::new(false) };
    }

    fn noop_waker() -> Waker {
        fn raw() -> RawWaker {
            RawWaker::new(std::ptr::null(), &VT)
        }
        static VT: RawWakerVTable = RawWakerVTable::new(|_| raw(), |_| {}, |_| {}, |_| {});
        // SAFETY: every vtable entry ignores the data pointer.
        unsafe { Waker::from_raw(raw()) }
    }

    fn poll_one(fut: &mut LocalBoxFuture) -> bool {
        let waker = noop_waker();
        let mut cx = Context::from_waker(&waker);
        fut.as_mut().poll(&mut cx).is_ready()
    }

    fn install_test_spawner() {
        if INSTALLED.with(|c| c.replace(true)) {
            return;
        }
        install_spawner(|mut fut| {
            let id = NEXT_ID.with(|c| {
                let v = c.get();
                c.set(v + 1);
                v
            });
            if !poll_one(&mut fut) {
                TEST_TASKS.with(|t| t.borrow_mut().push((id, Some(fut))));
            }
            Box::new(move || {
                let removed = TEST_TASKS.with(|t| {
                    let mut t = t.borrow_mut();
                    t.iter()
                        .position(|(i, _)| *i == id)
                        .map(|index| t.remove(index))
                });
                if removed.is_some() {
                    ABORTED.with(|a| a.borrow_mut().push(id));
                }
                // Dropping a future may start another task, just as on the real executor.
                drop(removed);
            })
        });
    }

    fn aborted_count() -> usize {
        ABORTED.with(|a| a.borrow().len())
    }

    /// Re-poll every pending task once (completions drop out).
    fn pump() {
        let ids: Vec<u64> = TEST_TASKS.with(|t| t.borrow().iter().map(|(i, _)| *i).collect());
        for id in ids {
            let fut = TEST_TASKS.with(|t| {
                t.borrow_mut()
                    .iter_mut()
                    .find(|(i, _)| *i == id)
                    .and_then(|(_, s)| s.take())
            });
            let Some(mut fut) = fut else { continue };
            if poll_one(&mut fut) {
                TEST_TASKS.with(|t| t.borrow_mut().retain(|(i, _)| *i != id));
            } else {
                TEST_TASKS.with(|t| {
                    if let Some((_, s)) = t.borrow_mut().iter_mut().find(|(i, _)| *i == id) {
                        *s = Some(fut);
                    }
                });
            }
        }
        // Completions wrote signals; with no scheduler installed a test must drain explicitly
        // (the production main loop drains via the installed scheduler).
        flush_sync();
    }

    type Slot<T> = Rc<RefCell<Option<Result<T, TestErr>>>>;

    /// A future the test resolves by hand (fill the slot, then `pump()`); no waker wiring, since
    /// pump re-polls everything.
    fn manual_future<T: 'static>(slot: Slot<T>) -> impl Future<Output = Result<T, TestErr>> {
        std::future::poll_fn(move |_| match slot.borrow_mut().take() {
            Some(r) => Poll::Ready(r),
            None => Poll::Pending,
        })
    }

    #[derive(Debug)]
    struct TestErr(&'static str);
    impl std::fmt::Display for TestErr {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(f, "{}", self.0)
        }
    }
    impl std::error::Error for TestErr {}

    #[test]
    fn async_data_sync_fetcher_is_ready_immediately() {
        install_test_spawner();
        let r = AsyncData::new(|| (), |()| async { Ok::<_, std::convert::Infallible>(42) });
        assert!(r.has_value());
        assert_eq!(r.with_state(|l| l.value().copied()), Some(42));
    }

    #[test]
    fn async_data_loading_then_ready() {
        install_test_spawner();
        let slot: Slot<i32> = Rc::new(RefCell::new(None));
        let s2 = slot.clone();
        let r = AsyncData::new(move || (), move |()| manual_future(s2.clone()));
        assert!(r.loading());
        *slot.borrow_mut() = Some(Ok(7));
        pump();
        assert_eq!(r.with_state(|l| l.value().copied()), Some(7));
    }

    #[test]
    fn async_data_failed_preserves_error() {
        install_test_spawner();
        let r = AsyncData::new(|| (), |()| async { Err::<i32, _>(TestErr("boom")) });
        assert!(!r.has_value());
        assert_eq!(
            r.with_state(|l| l.error().map(std::string::ToString::to_string)),
            Some("boom".into())
        );
    }

    #[test]
    fn async_data_refetches_on_source_change() {
        install_test_spawner();
        let src = Signal::new(1i32);
        let fetches = Rc::new(Cell::new(0));
        let f = fetches.clone();
        let r = AsyncData::new(
            move || src.get(),
            move |v| {
                f.set(f.get() + 1);
                async move { Ok::<_, TestErr>(v * 10) }
            },
        );
        assert_eq!(fetches.get(), 1);
        assert_eq!(r.with_state(|l| l.value().copied()), Some(10));
        batch(|| src.set(2));
        assert_eq!(fetches.get(), 2);
        assert_eq!(r.with_state(|l| l.value().copied()), Some(20));
    }

    #[test]
    fn async_data_source_equality_gates() {
        install_test_spawner();
        let a = Signal::new(1i32);
        let b = Signal::new(10i32);
        let fetches = Rc::new(Cell::new(0));
        let f = fetches.clone();
        let r = AsyncData::new(
            move || {
                let _ = b.get(); // tracked but not part of the source value
                a.get()
            },
            move |v| {
                f.set(f.get() + 1);
                async move { Ok::<_, TestErr>(v) }
            },
        );
        assert_eq!(fetches.get(), 1);
        batch(|| b.set(20)); // reruns the reaction; the source value is unchanged → no refetch
        assert_eq!(fetches.get(), 1);
        assert_eq!(r.with_state(|l| l.value().copied()), Some(1));
        batch(|| a.set(2)); // the value changed → refetch
        assert_eq!(fetches.get(), 2);
    }

    #[test]
    fn async_data_refetch_forces() {
        install_test_spawner();
        let fetches = Rc::new(Cell::new(0));
        let f = fetches.clone();
        let r = AsyncData::new(
            || (),
            move |()| {
                f.set(f.get() + 1);
                async { Ok::<_, TestErr>(0) }
            },
        );
        assert_eq!(fetches.get(), 1);
        batch(|| r.refetch()); // same source value; the refetch counter forces it past the gate
        assert_eq!(fetches.get(), 2);
    }

    #[test]
    fn async_data_latest_wins() {
        install_test_spawner();
        let src = Signal::new(1i32);
        let slots: Rc<RefCell<Vec<Slot<i32>>>> = Rc::new(RefCell::new(Vec::new()));
        let sl = slots.clone();
        let r = AsyncData::new(
            move || src.get(),
            move |_| {
                let slot: Slot<i32> = Rc::new(RefCell::new(None));
                sl.borrow_mut().push(slot.clone());
                manual_future(slot)
            },
        );
        assert!(r.loading());
        let before = aborted_count();
        batch(|| src.set(2)); // supersede generation 1 while it is in flight
        assert_eq!(aborted_count(), before + 1, "the stale task was aborted");
        // Resolving generation 1 anyway must change nothing (its future is gone).
        *slots.borrow()[0].borrow_mut() = Some(Ok(111));
        pump();
        assert!(r.loading(), "a stale result writes nothing");
        *slots.borrow()[1].borrow_mut() = Some(Ok(222));
        pump();
        assert_eq!(r.with_state(|l| l.value().copied()), Some(222));
    }

    #[test]
    fn async_data_scope_disposal_aborts() {
        install_test_spawner();
        let scope = Scope::child();
        let slot: Slot<i32> = Rc::new(RefCell::new(None));
        let s2 = slot.clone();
        let r = scope.enter(|| AsyncData::new(move || (), move |()| manual_future(s2.clone())));
        assert!(r.loading());
        let before = aborted_count();
        scope.dispose();
        assert_eq!(aborted_count(), before + 1, "disposal aborted the fetch");
        // Resolving afterwards is inert: the future is gone; nothing pends; no panic.
        *slot.borrow_mut() = Some(Ok(1));
        pump();
    }

    #[test]
    fn async_data_ready_is_tracked() {
        install_test_spawner();
        let slot: Slot<i32> = Rc::new(RefCell::new(None));
        let s2 = slot.clone();
        let r = AsyncData::new(move || (), move |()| manual_future(s2.clone()));
        let runs = Rc::new(Cell::new(0));
        let rn = runs.clone();
        Effect::new(move || {
            let _ = r.has_value();
            rn.set(rn.get() + 1);
        });
        assert_eq!(runs.get(), 1);
        *slot.borrow_mut() = Some(Ok(1));
        pump();
        assert!(runs.get() >= 2, "ready() re-ran the effect on completion");
    }

    #[test]
    fn refresh_retains_data_error_and_cancel_restores_the_settled_state() {
        install_test_spawner();
        let slot = Rc::new(RefCell::new(Some(Ok(7))));
        let input = slot.clone();
        let data = AsyncData::new(|| (), move |()| manual_future(input.clone()));
        assert_eq!(data.value(), Some(7));
        batch(|| data.refetch());
        assert!(data.refreshing());
        assert_eq!(data.value(), Some(7));
        assert!(!data.stale());
        *slot.borrow_mut() = Some(Err(TestErr("refresh failed")));
        pump();
        assert!(!data.loading());
        assert_eq!(data.value(), Some(7));
        assert_eq!(data.with_error(|e| e.map(|e| e.0)), Some("refresh failed"));
        batch(|| data.refetch());
        assert!(data.with_error(|e| e.is_none()));
        data.cancel();
        assert_eq!(data.value(), Some(7));
        assert_eq!(data.with_error(|e| e.map(|e| e.0)), Some("refresh failed"));
        *slot.borrow_mut() = Some(Ok(9));
        pump();
        assert_eq!(
            data.value(),
            Some(7),
            "cancelled request cannot replace data"
        );
        batch(|| data.refetch());
        assert_eq!(data.value(), Some(9));
        assert!(data.with_error(|e| e.is_none()));
    }

    #[test]
    fn a_new_identity_clears_data_and_an_absent_source_never_fetches() {
        install_test_spawner();
        let source = Signal::new(None::<u32>);
        let slot = Rc::new(RefCell::new(Some(Ok(7))));
        let input = slot.clone();
        let calls = Rc::new(Cell::new(0));
        let called = calls.clone();
        let data = AsyncData::optional(
            move || source.get(),
            move |_| {
                called.set(called.get() + 1);
                manual_future(input.clone())
            },
        );
        assert!(matches!(data.state(), LoadState::Idle));
        batch(|| data.refetch());
        assert_eq!(calls.get(), 0);
        batch(|| source.set(Some(1)));
        assert_eq!(data.value(), Some(7));
        batch(|| source.set(Some(2)));
        assert_eq!(data.value(), None);
        data.cancel();
        assert!(matches!(data.state(), LoadState::Idle));
        batch(|| data.refetch());
        assert!(data.loading());
        batch(|| source.set(None));
        assert!(matches!(data.state(), LoadState::Idle));
        *slot.borrow_mut() = Some(Ok(8));
        pump();
        assert_eq!(data.value(), None);
    }

    #[test]
    fn retained_values_report_their_actual_source_even_after_switching_back() {
        install_test_spawner();
        let source = Signal::new(Some(1));
        let slot = Rc::new(RefCell::new(Some(Ok(7))));
        let input = slot.clone();
        let data = AsyncData::optional_with_options(
            move || source.get(),
            move |_| manual_future(input.clone()),
            AsyncDataOptions {
                keep_previous: true,
            },
        );
        batch(|| source.set(Some(2)));
        assert_eq!(data.value(), Some(7));
        assert!(data.stale());
        *slot.borrow_mut() = Some(Err(TestErr("different source")));
        pump();
        assert!(data.stale());
        batch(|| source.set(Some(1)));
        assert!(!data.stale());
        assert!(data.refreshing());
        batch(|| source.set(None));
        assert!(!data.stale());
        assert_eq!(data.value(), None);
    }

    #[test]
    fn non_clone_local_values_and_errors_have_read_only_snapshots() {
        struct Value(Rc<Cell<u32>>);
        struct Error(Rc<Cell<u32>>);
        install_test_spawner();
        let data = AsyncData::infallible(|| (), |()| async { Value(Rc::new(Cell::new(3))) });
        assert_eq!(data.with_value(|v| v.unwrap().0.get()), 3);
        let snapshot = data.state();
        batch(|| data.refetch());
        assert_eq!(snapshot.value().unwrap().0.get(), 3);
        let failed = AsyncData::new(
            || (),
            |()| async { Err::<Value, _>(Error(Rc::new(Cell::new(4)))) },
        );
        assert_eq!(failed.with_error(|e| e.unwrap().0.get()), 4);
    }

    #[test]
    fn cancellation_during_eager_poll_does_not_leave_an_abort_handle() {
        install_test_spawner();
        let holder = Rc::new(Cell::new(None::<AsyncData<i32, TestErr>>));
        let handle = holder.clone();
        let data = AsyncData::new(
            || (),
            move |()| {
                let handle = handle.clone();
                async move {
                    if let Some(data) = handle.get() {
                        data.cancel();
                    }
                    std::future::pending::<Result<i32, TestErr>>().await
                }
            },
        );
        holder.set(Some(data));
        batch(|| data.refetch());
        assert!(matches!(data.state(), LoadState::Idle));
        assert!(!data.loading());
        holder.set(None);
        batch(|| data.refetch());
        assert!(data.loading());
        data.cancel();
    }

    #[test]
    fn cancelling_a_future_whose_drop_starts_a_new_request_preserves_the_new_result() {
        struct ChangeSource(Signal<i32>);
        impl Drop for ChangeSource {
            fn drop(&mut self) {
                batch(|| self.0.set(2));
            }
        }
        install_test_spawner();
        let source = Signal::new(1);
        let data = AsyncData::new(
            move || source.get(),
            move |key| async move {
                if key == 1 {
                    let _change = ChangeSource(source);
                    std::future::pending::<()>().await;
                }
                Ok::<_, TestErr>(key * 10)
            },
        );
        data.cancel();
        assert_eq!(data.value(), Some(20));
        assert!(!data.loading());
    }

    #[test]
    fn late_completions_are_ignored_even_when_the_executor_cannot_abort() {
        install_test_spawner();
        // This executor deliberately keeps cancelled futures, as an external operation may.
        install_spawner(|fut| {
            let id = NEXT_ID.with(|n| {
                let id = n.get();
                n.set(id + 1);
                id
            });
            TEST_TASKS.with(|t| t.borrow_mut().push((id, Some(fut))));
            Box::new(|| {})
        });
        let source = Signal::new(1);
        let slots = [Rc::new(RefCell::new(None)), Rc::new(RefCell::new(None))];
        let inputs = slots.clone();
        let data = AsyncData::new(
            move || source.get(),
            move |key| manual_future(inputs[key - 1].clone()),
        );
        batch(|| source.set(2));
        *slots[1].borrow_mut() = Some(Ok(20));
        pump();
        *slots[0].borrow_mut() = Some(Ok(10));
        pump();
        assert_eq!(data.value(), Some(20));
        INSTALLED.with(|v| v.set(false));
        install_test_spawner();
    }

    #[test]
    #[should_panic(expected = "no spawner installed")]
    fn spawner_missing_panics() {
        // No test spawner installed: this test thread's Runtime has none.
        let _r = AsyncData::new(|| (), |()| async { Ok::<_, std::convert::Infallible>(1) });
    }
}

#[cfg(test)]
mod unwind_safety_tests {
    use super::*;

    /// Run `f`, swallowing a panic, with the panic hook silenced so the test output stays clean.
    fn contained(f: impl FnOnce() + std::panic::UnwindSafe) {
        let prev = std::panic::take_hook();
        std::panic::set_hook(Box::new(|_| {}));
        let r = std::panic::catch_unwind(f);
        std::panic::set_hook(prev);
        assert!(r.is_err(), "expected the closure to panic");
    }

    /// A panic inside `Scope::enter` must not leave the runtime parented to the transient scope.
    /// Before the guard, every later `Signal::new` landed in a disposed scope and its first read
    /// panicked with a misleading "read of disposed Signal".
    #[test]
    fn panic_in_scope_enter_restores_current_scope() {
        let before = with_rt(|rt| rt.current_scope);
        let scope = Scope::detached();
        contained(|| scope.enter(|| panic!("boom in enter")));
        assert_eq!(with_rt(|rt| rt.current_scope), before, "scope not restored");
        // The real symptom: a signal created afterwards must still be alive and readable.
        let s = Signal::new(7u32);
        assert_eq!(s.get(), 7);
    }

    /// A panic inside `untrack` must pop its `None` observer, or dependency tracking stays off
    /// for the rest of the process and nothing ever updates again.
    /// A panic inside an effect's own closure (contained by a backend trampoline) must pop
    /// the effect's observer frame during unwind; a stranded frame would attribute every
    /// later read to the dead run, even through a user's own `catch_unwind`, without any
    /// call to `recover_from_panic`.
    #[test]
    fn panic_in_effect_body_pops_its_observer_frame() {
        let depth = with_rt(|rt| rt.observers.len());
        let boom = Signal::new(false);
        Effect::new(move || {
            assert!(!boom.get(), "effect boom");
        });
        assert_eq!(with_rt(|rt| rt.observers.len()), depth);
        contained(|| batch(|| boom.set(true)));
        assert_eq!(
            with_rt(|rt| rt.observers.len()),
            depth,
            "observer frame stranded by the panicking effect run"
        );
        recover_from_panic(); // clear draining/pending for the tests that follow
    }

    #[test]
    fn panic_in_untrack_restores_tracking() {
        let depth = with_rt(|rt| rt.observers.len());
        contained(|| untrack(|| panic!("boom in untrack")));
        assert_eq!(with_rt(|rt| rt.observers.len()), depth, "observer stranded");

        // Tracking still works: an effect re-runs when its source changes.
        let src = Signal::new(0i32);
        let runs = Rc::new(RefCell::new(0));
        let r2 = runs.clone();
        Effect::new(move || {
            let _ = src.get();
            *r2.borrow_mut() += 1;
        });
        flush_sync();
        let before = *runs.borrow();
        src.set(1);
        flush_sync();
        assert!(
            *runs.borrow() > before,
            "effect did not re-run — tracking is off"
        );
    }

    /// A panic inside `batch` must not strand `batch_depth`, which would stop every later write
    /// from scheduling a drain.
    #[test]
    fn panic_in_batch_restores_depth() {
        let depth = with_rt(|rt| rt.batch_depth);
        contained(|| batch(|| panic!("boom in batch")));
        assert_eq!(with_rt(|rt| rt.batch_depth), depth, "batch depth stranded");
    }

    /// A panic inside a `with` closure must not consume the signal's value. Before the value was
    /// shared it was taken out for the closure's duration, so an unwind lost it permanently and
    /// the signal was dead for the rest of the process.
    #[test]
    fn panic_in_with_leaves_the_value_intact() {
        let s = Signal::new(String::from("intact"));
        contained(|| s.with(|_| panic!("boom in with")));
        assert_eq!(s.with(std::clone::Clone::clone), "intact");
    }

    /// Reading a signal from inside its own `with` closure now works. It used to find the hole
    /// left by the take and panic with "read of disposed Signal".
    #[test]
    fn reentrant_read_inside_with_succeeds() {
        let s = Signal::new(5u32);
        let doubled = s.with(|outer| *outer + s.with(|inner| *inner));
        assert_eq!(doubled, 10);
        assert_eq!(
            s.with(|v| *v),
            5,
            "value still in place after the nested read"
        );
    }

    /// Two different signals read inside one another's closures: the ordinary case, and the
    /// reason the closure must run with the runtime borrow released.
    #[test]
    fn nested_reads_of_distinct_signals_succeed() {
        let a = Signal::new(2u32);
        let b = Signal::new(3u32);
        assert_eq!(a.with(|x| *x * b.with(|y| *y)), 6);
    }

    /// An `update` closure that reads another signal (a form setter reading the time zone
    /// offset, say) runs with the runtime borrow released, the same as a read's closure. It
    /// used to panic with "`RefCell` already borrowed" and the write was lost.
    #[test]
    fn update_reading_another_signal_succeeds() {
        let offset = Signal::new(3600i64);
        let when = Signal::new(None::<i64>);
        let count = std::rc::Rc::new(Cell::new(0u32));
        let runs = count.clone();
        Effect::new(move || {
            when.track();
            runs.set(runs.get() + 1);
        });
        batch(|| when.update(|at| *at = Some(86_400 - offset.get_untracked())));
        assert_eq!(when.get(), Some(82_800));
        assert_eq!(count.get(), 2, "the write still notifies its observers");
    }

    /// Writing a signal while a read of it is in flight is reported instead of silently lost.
    #[test]
    fn write_during_read_panics_with_a_clear_message() {
        let s = Signal::new(1u32);
        let prev = std::panic::take_hook();
        std::panic::set_hook(Box::new(|_| {}));
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            s.with(|_| s.set(2));
        }));
        std::panic::set_hook(prev);
        let payload = r.unwrap_err();
        // A `panic!` with no format arguments carries a `&'static str`, not a `String`.
        let msg = payload
            .downcast_ref::<&str>()
            .map(std::string::ToString::to_string)
            .or_else(|| payload.downcast_ref::<String>().cloned())
            .expect("panic payload should be a string");
        assert!(
            msg.contains("in flight") && msg.contains("Signal"),
            "message should name the cause, got: {msg}"
        );
    }

    /// Release builds must survive a reactive cycle: the capped effect is skipped for the
    /// rest of the drain but re-arms on the next source write; it must not be permanently
    /// disabled. Release-only because the same cycle panics under
    /// `debug_assertions`; run via `cargo test --release -p day-reactive`.
    #[cfg(not(debug_assertions))]
    #[test]
    fn rerun_cap_defers_instead_of_killing_the_binding() {
        let s = Signal::new(0u32);
        let runs = std::rc::Rc::new(std::cell::Cell::new(0u32));
        let r2 = runs.clone();
        Effect::new(move || {
            let v = s.get();
            r2.set(r2.get() + 1);
            if v < 1_000_000 {
                s.set(v + 1); // self-sustaining cycle: trips the cap every drain
            }
        });
        flush_sync();
        let after_cycle = runs.get();
        assert!(
            after_cycle <= RERUN_CAP + 1,
            "cap did not bound the drain: {after_cycle} runs"
        );

        // A fresh external write must re-arm the effect with a new per-drain budget.
        batch(|| s.set(2_000_000)); // past the cycle threshold: the effect runs once, quietly
        assert_eq!(
            runs.get(),
            after_cycle + 1,
            "binding stayed dead after hitting the re-run cap"
        );
    }
}

#[cfg(test)]
mod owner_scope_tests {
    use super::*;

    #[test]
    fn reactions_and_lazy_memos_keep_their_owner_and_restore_the_caller() {
        let outer = Scope::child();
        outer.provide("outer fixture");
        let first = outer.create_child();
        let second = outer.create_child();
        first.provide("first fixture");
        second.provide("second fixture");
        let source = Signal::new(0);
        let seen = Rc::new(RefCell::new(Vec::new()));
        let lazy = first.enter(|| {
            Memo::new(move || {
                (
                    source.get(),
                    Scope::current().use_context::<&str>().unwrap(),
                )
            })
        });
        let nested = second.enter(|| {
            Memo::new(move || (lazy.get(), Scope::current().use_context::<&str>().unwrap()))
        });
        second.enter(|| assert_eq!(lazy.get(), (0, "first fixture")));
        assert_eq!(nested.get(), ((0, "first fixture"), "second fixture"));
        for (scope, name) in [(first, "first fixture"), (second, "second fixture")] {
            let seen = seen.clone();
            scope.enter(|| {
                Effect::new(move || {
                    seen.borrow_mut()
                        .push((source.get(), Scope::current().use_context::<&str>()));
                    assert_eq!(Scope::current().use_context::<&str>(), Some(name));
                });
            });
        }
        second.enter(|| {
            batch(|| source.set(1));
            assert_eq!(
                Scope::current().use_context::<&str>(),
                Some("second fixture")
            );
        });
        assert_eq!(nested.get(), ((1, "first fixture"), "second fixture"));
        assert_eq!(seen.borrow().len(), 4);
        outer.dispose();
        batch(|| source.set(2));
        assert_eq!(seen.borrow().len(), 4, "disposed reactions must not run");
    }

    #[test]
    fn watches_allocate_state_and_cleanup_in_their_owner() {
        let owner = Scope::child();
        let trigger = Signal::new(0);
        let allocated = Rc::new(Cell::new(None::<Signal<i32>>));
        let cleaned = Rc::new(Cell::new(0));
        owner.enter(|| {
            let allocated = allocated.clone();
            let cleaned = cleaned.clone();
            watch(
                move || trigger.get(),
                move |value, _| {
                    allocated.set(Some(Signal::new(*value)));
                    let cleaned = cleaned.clone();
                    Scope::current().on_cleanup(move || cleaned.set(cleaned.get() + 1));
                },
            );
        });
        batch(|| trigger.set(1));
        let state = allocated.get().unwrap();
        assert_eq!(state.get(), 1);
        owner.dispose();
        assert_eq!(cleaned.get(), 1);
        assert!(state.try_get().is_none());
    }

    #[test]
    fn panic_in_owned_computations_restores_scope_and_tracking() {
        let owner = Scope::child();
        owner.provide("owner fixture");
        let caller = Scope::child();
        caller.provide("caller fixture");
        let trigger = Signal::new(false);
        let memo = owner.enter(|| {
            Memo::new(move || {
                assert_eq!(
                    Scope::current().use_context::<&str>(),
                    Some("owner fixture")
                );
                assert!(!trigger.get(), "synthetic memo failure");
                7
            })
        });
        assert_eq!(memo.get(), 7);
        batch(|| trigger.set(true));
        caller.enter(|| {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| memo.get()));
            assert!(result.is_err());
            assert_eq!(
                Scope::current().use_context::<&str>(),
                Some("caller fixture")
            );
            assert!(with_rt(|rt| rt.observers.is_empty()));
        });
        owner.dispose();
        caller.dispose();
    }
}
