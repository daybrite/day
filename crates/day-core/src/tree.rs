// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

//! The realized tree: nodes own native handles (or are layout-only), a reactive scope, and
//! layout state. One `Tree<B>` per process, installed thread-local; bindings and event
//! handlers reach it through [`with_tree`], and tree methods never run user code, so the
//! single-borrow discipline holds (§3.3, §8.3).

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;

use day_reactive::Scope;
use day_spec::*;
use slotmap::{Key, KeyData, SlotMap, new_key_type};

use crate::layout::{Alignment, CrossAlign, Layout, PassThrough};

new_key_type! {
    /// Realized-node key. `NodeId` (the spec-boundary id) is its FFI encoding.
    pub struct RNode;
}

#[must_use]
pub fn rnode_to_id(n: RNode) -> NodeId {
    NodeId(n.data().as_ffi())
}
#[must_use]
pub fn id_to_rnode(id: NodeId) -> RNode {
    RNode::from(KeyData::from_ffi(id.0))
}

/// Read-only layout facts a parent may consult about a child (§7.2 `ChildRef`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Flex {
    /// Wants to fill the horizontal / vertical axis when offered space.
    pub grow_w: bool,
    pub grow_h: bool,
    /// Sized after its rigid siblings in a column, against the height they leave (a
    /// `.max_height` cap): it gives way to them on a short screen, but unlike `grow_h` it never
    /// makes the column fill what it is offered.
    pub yields_h: bool,
    /// This node's share of the space its growing siblings divide, relative to theirs
    /// ([`crate::Grow`]). `0.0`, the default, counts as `1.0`: read it through
    /// [`Flex::weight`].
    pub grow_weight: f64,
    /// Takes all remaining main-axis space in a stack.
    pub is_spacer: bool,
    /// Layout-transparent group (`when`/`each` anchors): stacks lay out its children inline.
    pub is_group: bool,
    /// Grid facts (docs/grid.md): consulted only by `GridLayout`; inert everywhere else.
    pub grid: GridFacts,
    /// The node is the platform's whole list row (a native `kinds::LIST_ITEM`): it sizes the
    /// row's height itself, so a list cell gives it only the side margins (docs/list.md "Row
    /// metrics").
    pub whole_row: bool,
    /// A grouped section hosts a separate separator anchor for each visible row.
    pub form_section: bool,
}

impl Flex {
    /// The node's share of the space growing siblings divide: [`Flex::grow_weight`], with the
    /// unset `0.0` (and anything negative) read as `1.0`.
    #[must_use]
    pub fn weight(&self) -> f64 {
        if self.grow_weight > 0.0 {
            self.grow_weight
        } else {
            1.0
        }
    }
}

/// Per-node grid facts (docs/grid.md), carried on [`Flex`]: the shipped form of the §7.2
/// `ChildRef` facts surface. Set at build time by `grid_row` and the `.grid_span`/`.grid_align`
/// modifiers; only `GridLayout` reads them.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GridFacts {
    /// The node is a `grid_row` carrier: its children are that row's cells.
    pub is_row: bool,
    /// Row-only: vertical alignment override for the row's cells.
    pub row_valign: Option<CrossAlign>,
    /// Cell-only: columns spanned (0 = unset = 1).
    pub col_span: u16,
    /// Cell-only: alignment override within the cell rect.
    pub align: Option<Alignment>,
    /// The anchor of an absent optional child (`None`, [`crate::Piece`] for `Option`). Inside
    /// a grid row it keeps its column as an empty cell, so the cells after it stay in their
    /// columns; everywhere else it is an ordinary empty group.
    pub holds_cell: bool,
}

/// Cached last-applied props for the dayscript element index (§14.2).
#[derive(Clone, Debug, Default)]
pub struct NodeProbe {
    pub text: String,
    /// A label's effective font, also used by text reservation measurement.
    pub font: Option<day_spec::FontSpec>,
    /// The current contextual help on this native piece.
    pub tooltip: Option<String>,
    pub value: f64,
    pub flag: bool,
    pub selected: i64,
    /// A picker's option labels, so `text` can follow the selection through either patch:
    /// the label is what the control shows, and the index alone cannot reconstruct it.
    pub options: Vec<String>,
    pub enabled: bool,
    /// Native keyboard focus, mirrored from `Event::FocusChanged` (docs/focus.md).
    pub focused: bool,
}

pub struct NodeData<H> {
    pub kind: PieceKind,
    pub handle: Option<H>,
    pub parent: RNode,
    pub children: Vec<RNode>,
    pub layout: Rc<dyn Layout>,
    pub flex: Flex,
    pub scope: Scope,
    pub id: Option<String>,
    /// The id a recycled cell's node carried before subtree recycling parked it
    /// (docs/list.md). A pooled row must stop answering lookups while it is hidden, but its
    /// next bind may show the same row content again (a slot write of an unchanged value,
    /// which fires no reactive `id_of` and re-runs no static `.id()`), so the parked id is what
    /// `restore_subtree_ids` hands back on rebind.
    pub parked_id: Option<String>,
    /// A second name lookups answer to (`TreeOps::set_id_alias`).
    pub id_alias: Option<String>,
    /// Accumulated accessibility annotations (§13): merged from the piece default, `.a11y()`,
    /// and `.id()`. Stored so each `set_a11y` re-applies the full picture and `a11y_audit`
    /// (§14.2) can diff the native tree against Day's own expectation.
    pub a11y: day_spec::A11yProps,
    // --- layout state (§7.4) ---
    pub cache: Vec<((u64, u64), Size)>,
    /// The last `(size, first baseline)` this node answered (docs/baseline.md). One slot, not a
    /// list: a baseline is asked for at the size the row already settled on, so the query
    /// repeats at one size per pass. Invalidated with `needs_measure`, alongside `cache`.
    pub baseline_cache: Option<((u64, u64), Option<f64>)>,
    /// A native label's spacing depends on the font, independent of the width proposal.
    pub(crate) spacing_cache: std::cell::OnceCell<Option<day_spec::LabelSpacing>>,
    pub probe: NodeProbe,
    /// The modifier also owns an explicitly cleared hint, so a native button refresh
    /// cannot restore its implicit icon title after the app has cleared it.
    has_explicit_tooltip: bool,
    pub needs_measure: bool,
    /// Placement dirt reaches the root even through measure boundaries. Recycled cell
    /// subtrees are detached from the window tree, so their sweep must see this bit.
    pub needs_layout: bool,
    pub last_native_frame: Option<Rect>,
    pub is_boundary: bool,
    /// Scroll-content size reported by `ScrollLayout` (§7.6); scroll nodes only. Cached so
    /// `scroll_to_target` can compose edge targets (bottom = content minus viewport).
    pub scroll_content: Option<Size>,
    /// Node-scoped implicit animation (`.animation(anim)`, §8.4): when set, this node's property
    /// patches and frame changes animate even outside a `with_animation`. The ambient animation
    /// (`with_animation`) takes precedence when both are present.
    pub implicit_anim: Option<day_spec::AnimSpec>,
    /// A `.tweak` closure (or a per-toolkit ext modifier, which routes through it) ran against
    /// this node's handle (docs/tweaks.md). Read by `set_node_selectable`: a backing swap would
    /// discard that work, which warrants a loud warning rather than silent loss.
    pub tweaked: bool,
}

impl<H> NodeData<H> {
    fn invalidate_measurement(&mut self) {
        self.needs_measure = true;
        self.cache.clear();
        self.baseline_cache = None;
        self.spacing_cache.take();
    }

    fn explicit_tooltip(&self) -> Option<&str> {
        self.has_explicit_tooltip
            .then(|| self.probe.tooltip.as_deref().unwrap_or_default())
    }
}

/// An event handler registered on a realized node.
pub type EventHandler = Rc<dyn Fn(&Event)>;

/// The recording/telemetry observer installed via [`set_event_observer`] (§14.6): called with
/// every dispatched `(NodeId, Event)`, in queue order, before the app receives it.
pub type EventObserver = dyn Fn(NodeId, &Event);

/// `TreeOps::open_window_root`'s answer: the tree-level face of
/// [`day_spec::WindowOpenReply`], carrying the adopted (or parked) root node.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WindowRootReply {
    /// The native window exists; `root` is its adopted boundary root, laid out already.
    Open(RNode),
    /// Native creation is in flight; `root` is parked, with no handle and no layout, until
    /// `TreeOps::adopt_window_root` completes it.
    Pending(RNode),
    /// The toolkit cannot open windows; fall back to the cover tier.
    Unsupported,
}

/// One realized window: an adopted boundary root plus the content size it lays out at.
///
/// `windows[0]` starts as the app's first window (the `ready` root container) and later entries
/// are opened through `open_window_root` (docs/windows.md), but the first slot is not
/// privileged: it can close like any other, after which `windows[0]` is the oldest
/// window still open, which is what `root()` then answers. The list is never emptied; see
/// `remove_window_root`.
struct WindowEntry {
    root: RNode,
    popover_anchor: Option<RNode>,
    size: Size,
}

/// A node's context menu as the app gave it: fixed items, or a provider asked per summon.
#[derive(Clone)]
enum ContextMenuModel {
    Items(Vec<day_spec::MenuItem>),
    Provider(day_spec::ContextMenuFn),
}

pub struct Tree<B: Toolkit> {
    popovers: HashMap<RNode, RNode>,
    mounted_id_families: std::collections::BTreeSet<String>,
    pub toolkit: B,
    nodes: SlotMap<RNode, NodeData<B::Handle>>,
    windows: Vec<WindowEntry>,
    layout_dirty: bool,
    handlers: HashMap<RNode, Vec<EventHandler>>,
    /// The gesture kinds each node asked the toolkit for (`enable_gesture`): where a gesture
    /// addressed to a descendant is redirected (see `dispatch_to_node`).
    gestures: HashMap<RNode, Vec<day_spec::GestureKind>>,
    /// The roots of the subtrees `.enabled(false)` disabled (docs/forms.md).
    disabled: std::collections::HashSet<RNode>,
    /// Each node's `.hit_slop(..)`, kept for probes.
    hit_slops: HashMap<RNode, day_spec::Insets>,
    /// Each node's `.drop_target(..)`, kept so a scripted drag can reach it.
    drop_targets: HashMap<RNode, day_spec::transfer::Target>,
    /// A decorated piece's own node, mapped to the outermost node its modifiers wrapped it in
    /// (`set_element_outer`): how far a gesture addressed to that node may climb.
    element_outer: HashMap<RNode, RNode>,
    /// A composed control's interactive node, used by identity modifiers.
    element_targets: HashMap<RNode, RNode>,
    pub(crate) separator_targets: HashMap<RNode, RNode>,
    // (kind, handle): the kind rides along so the drain can offer a satellite piece its
    // `release` hook before the backend frees the handle (§15.2).
    release_queue: Vec<(day_spec::PieceKind, B::Handle)>,
    /// Recycling-list state keyed by list node (docs/list.md, §10).
    lists: HashMap<RNode, crate::list::ListState>,
    trees: HashMap<RNode, crate::tree_driver::TreeState>,
    /// Each node's context menu as the app gave it, keyed by the node the modifier named (and
    /// the native root it landed on, where that differs): what the dayscript `context_menu`
    /// step reads, since the toolkit keeps its own copy in native form.
    context_menus: HashMap<RNode, ContextMenuModel>,
    /// Each menu button's provider (`set_button_menu`), keyed by its button node: the menu its
    /// primary press opens, which the dayscript `context_menu` step chooses from too.
    button_menus: HashMap<RNode, day_spec::ContextMenuFn>,
    /// Count of nodes carrying an implicit `.animation` (§8.4). Gates the `resolve_anim` ancestor
    /// walk: zero ⇒ non-`with_animation` patches skip it entirely (the common, O(1) path).
    implicit_anim_count: usize,
    /// Reading-direction overrides (`.layout_direction()`), by the node that carries one. A
    /// node with no entry takes its parent's direction, and the root takes the app's.
    directions: HashMap<RNode, day_spec::LayoutDirection>,
    /// The direction each node's widget was last given through
    /// `Toolkit::set_layout_direction`, kept only for nodes told something other than the
    /// app's direction.
    native_directions: HashMap<RNode, day_spec::LayoutDirection>,
}

impl<B: Toolkit> Tree<B> {
    fn list_cell_metrics(
        &mut self,
        node: RNode,
        kind: crate::list::CellKind,
    ) -> day_spec::RowMetrics {
        let mut metrics = match self.nodes.get(node).and_then(|n| n.handle.clone()) {
            Some(list) => self.toolkit.list_row_metrics(&list),
            None => day_spec::RowMetrics::default(),
        };
        // A section header lines up with the rows (the side insets) but is no row: its own
        // padding sets its height, and the platform's least row height is a touch target's,
        // which a header is not.
        match kind {
            crate::list::CellKind::Item
            | crate::list::CellKind::Extra(
                crate::list::Supplement::Leading | crate::list::Supplement::Trailing,
            ) => {}
            crate::list::CellKind::Header => {
                metrics.insets.top = 0.0;
                metrics.insets.bottom = 0.0;
                metrics.min_height = 0.0;
            }
            // A supplementary row is the app's own content, edge to edge.
            crate::list::CellKind::Extra(_) => metrics = day_spec::RowMetrics::default(),
        }
        // The list's content padding insets every row from the sides (docs/list.md "Header,
        // footer and empty state"); its top and bottom are rows of their own.
        if let Some(list) = self.lists.get(&node) {
            let supplements = &list.driver.supplements;
            if matches!(kind, crate::list::CellKind::Item)
                && let Some(insets) = supplements.row_insets
            {
                metrics.insets = insets;
            }
            let padding = supplements.padding;
            metrics.insets.leading += padding.leading;
            metrics.insets.trailing += padding.trailing;
        }
        metrics
    }

    /// Drop the element ids of `anchor`'s whole subtree: the recycle write shared by tree
    /// and list cells (a pooled cell keeps its nodes; only the dayscript identity must go).
    /// Park every id under `anchor` so the (pooled, hidden) cell stops answering lookups. The
    /// ids are kept, not dropped: `restore_subtree_ids` brings them back on the next bind.
    fn clear_subtree_ids(&mut self, anchor: RNode) {
        let mut stack = vec![anchor];
        while let Some(n) = stack.pop() {
            if let Some(d) = self.nodes.get_mut(n) {
                if let Some(id) = d.id.take() {
                    d.parked_id = Some(id);
                }
                stack.extend(d.children.iter().copied());
            }
        }
    }

    /// The inverse of `clear_subtree_ids`, run when a pooled cell is bound again: every node
    /// that still has no id takes its parked one back. A node whose reactive `id_of` already
    /// re-fired keeps the fresh id, and the parked copy is dropped either way.
    fn restore_subtree_ids(&mut self, anchor: RNode) {
        let mut stack = vec![anchor];
        while let Some(n) = stack.pop() {
            if let Some(d) = self.nodes.get_mut(n) {
                if let Some(id) = d.parked_id.take()
                    && d.id.is_none()
                {
                    d.id = Some(id);
                }
                stack.extend(d.children.iter().copied());
            }
        }
    }

    pub fn new(toolkit: B, root_handle: B::Handle, window_size: Size) -> Self {
        let mut nodes = SlotMap::with_key();
        let root = nodes.insert(NodeData {
            kind: kinds::CONTAINER,
            handle: Some(root_handle),
            parent: RNode::null(),
            children: Vec::new(),
            layout: Rc::new(PassThrough),
            flex: Flex::default(),
            scope: Scope::root(),
            id: None,
            parked_id: None,
            id_alias: None,
            a11y: A11yProps::default(),
            cache: Vec::new(),
            baseline_cache: None,
            spacing_cache: std::cell::OnceCell::new(),
            probe: NodeProbe::default(),
            has_explicit_tooltip: false,
            needs_measure: true,
            needs_layout: true,
            last_native_frame: None,
            scroll_content: None,
            implicit_anim: None,
            tweaked: false,
            is_boundary: true,
        });
        Tree {
            popovers: HashMap::new(),
            mounted_id_families: std::collections::BTreeSet::default(),
            toolkit,
            nodes,
            windows: vec![WindowEntry {
                root,
                size: window_size,
                popover_anchor: None,
            }],
            layout_dirty: true,
            handlers: HashMap::new(),
            gestures: HashMap::new(),
            disabled: std::collections::HashSet::new(),
            hit_slops: HashMap::new(),
            drop_targets: HashMap::new(),
            element_outer: HashMap::new(),
            element_targets: HashMap::new(),
            separator_targets: HashMap::new(),
            release_queue: Vec::new(),
            lists: HashMap::new(),
            trees: HashMap::new(),
            context_menus: HashMap::new(),
            button_menus: HashMap::new(),
            implicit_anim_count: 0,
            directions: HashMap::new(),
            native_directions: HashMap::new(),
        }
    }

    /// The reading direction in force at `node`: the nearest `.layout_direction()` override
    /// at or above it, else the app's. A list or tree cell continues at its host.
    pub(crate) fn direction_of(&self, node: RNode) -> day_spec::LayoutDirection {
        if self.directions.is_empty() {
            return crate::layout_direction();
        }
        let mut at = node;
        loop {
            if let Some(dir) = self.directions.get(&at) {
                return *dir;
            }
            let Some(n) = self.nodes.get(at) else { break };
            at = if n.parent.is_null() {
                match self.cell_host(at) {
                    Some(host) => host,
                    None => break,
                }
            } else {
                n.parent
            };
        }
        crate::layout_direction()
    }

    /// Scroll the list at `node` to display row `row` (a header and a supplementary row
    /// count), or to the end of its content for `None`, through the toolkit's `list_scroll`
    /// duty, else the plain patch, which reveals the row where the platform puts it.
    fn list_scroll_display(
        &mut self,
        node: RNode,
        row: Option<usize>,
        align: day_spec::RowAlign,
        animated: bool,
    ) {
        let Some(handle) = self.nodes.get(node).and_then(|n| n.handle.clone()) else {
            return;
        };
        let to = day_spec::ListScroll {
            row,
            align,
            animated: animated && !crate::reduce_motion_now(),
        };
        if self.toolkit.list_scroll(&handle, to) {
            return;
        }
        let patch = match row {
            Some(row) => day_spec::props::ListPatch::ScrollToRow(row),
            None => day_spec::props::ListPatch::ScrollToEnd,
        };
        self.toolkit
            .update(&handle, kinds::LIST, &patch as &dyn Any, None);
    }

    /// Bring the empty state into view when the last item has just left a list that has one
    /// (docs/list.md "Header, footer and empty state"). The host keeps its scroll position, or
    /// goes back to the top on a reload, and binds only the rows it shows: where the header
    /// above is as tall as the viewport, or the list was scrolled past where the empty state
    /// now sits, the empty state was never bound and the list showed no sign of it. The least
    /// movement that shows it: nothing when it is in view already. Called after every reload
    /// and splice the host is sent, so the scroll lands among the new rows.
    fn list_reveal_empty(&mut self, node: RNode) {
        use crate::list::Supplement;
        let Some(state) = self.lists.get_mut(&node) else {
            return;
        };
        let empty = state.driver.supplements.empty.is_some() && (state.driver.len)() == 0;
        if std::mem::replace(&mut state.showed_empty, empty) || !empty {
            return;
        }
        let Some(row) = state
            .sections
            .as_ref()
            .and_then(|map| map.supplement_row(Supplement::Empty))
        else {
            return;
        };
        self.list_scroll_display(node, Some(row), day_spec::RowAlign::Nearest, false);
    }

    /// Reveal the row whose cell `anchor` is, when it is a cell of a recycling list: the
    /// list scrolls it into view with the least movement. `false` for any other node.
    fn reveal_list_row(&mut self, anchor: RNode, animated: bool) -> bool {
        use crate::list::{CellKind, DisplayRow};
        let found = self.lists.iter().find_map(|(host, state)| {
            state.cells.values().find(|c| c.anchor == anchor).map(|c| {
                (
                    *host,
                    c.kind,
                    c.token,
                    state.driver.clone(),
                    state.sections.clone(),
                )
            })
        });
        let Some((list, kind, token, driver, sections)) = found else {
            return false;
        };
        let item = || (0..(driver.len)()).find(|i| (driver.token_at)(*i) == token);
        let display = match (kind, sections) {
            (CellKind::Item, None) => item(),
            (CellKind::Item, Some(map)) => item().and_then(|i| map.display_of(i)),
            (CellKind::Header, Some(map)) => {
                (0..map.len()).find(|d| map.header_token_at(*d) == Some(token))
            }
            (CellKind::Extra(sup), Some(map)) => {
                (0..map.len()).find(|d| map.row(*d) == Some(DisplayRow::Extra(sup)))
            }
            (CellKind::Header | CellKind::Extra(_), None) => None,
        };
        let Some(display) = display else {
            return false;
        };
        self.list_scroll_display(list, Some(display), day_spec::RowAlign::Nearest, animated);
        true
    }

    /// The list or tree whose cell `anchor` is, if it is one.
    fn cell_host(&self, anchor: RNode) -> Option<RNode> {
        let in_list = self
            .lists
            .iter()
            .find(|(_, s)| s.cells.values().any(|c| c.anchor == anchor))
            .map(|(host, _)| *host);
        in_list.or_else(|| {
            self.trees
                .iter()
                .find(|(_, s)| s.cells.values().any(|c| c.anchor == anchor))
                .map(|(host, _)| *host)
        })
    }

    /// Resolve `node`'s reading direction and tell its widget when that differs from what it
    /// last heard. Called from the place pass, so a node added to an overridden subtree later
    /// (a `when` arm, an `each` row, a recycled cell) is told on its first layout.
    pub(crate) fn sync_direction(&mut self, node: RNode) -> day_spec::LayoutDirection {
        if self.directions.is_empty() && self.native_directions.is_empty() {
            return crate::layout_direction();
        }
        let direction = self.direction_of(node);
        self.tell_direction(node, direction);
        direction
    }

    fn tell_direction(&mut self, node: RNode, direction: day_spec::LayoutDirection) {
        let app = crate::layout_direction();
        let last = self.native_directions.get(&node).copied().unwrap_or(app);
        if last == direction {
            return;
        }
        if direction == app {
            self.native_directions.remove(&node);
        } else {
            self.native_directions.insert(node, direction);
        }
        let Some(n) = self.nodes.get(node) else {
            return;
        };
        let kind = n.kind;
        if let Some(h) = n.handle.clone() {
            self.toolkit.set_layout_direction(&h, kind, direction);
        }
    }

    /// Send every control at or under `node` its effective enabled state: its own
    /// (`probe.enabled`, what the piece asked for) and no disabled group around it. The part
    /// of `.enabled(false)` on a group that day-core can do for every backend, since each of
    /// these controls already takes an `Enabled` patch (docs/forms.md "Disabling a group").
    fn sync_enabled_controls(&mut self, node: RNode) {
        let mut stack = vec![node];
        while let Some(cur) = stack.pop() {
            let Some(n) = self.nodes.get(cur) else {
                continue;
            };
            stack.extend(n.children.iter().copied());
            let (kind, own) = (n.kind, n.probe.enabled);
            let Some(h) = n.handle.clone() else { continue };
            let effective = own && !self.subtree_disabled(cur);
            if let Some(patch) = enabled_patch(kind, effective) {
                self.toolkit.update(&h, kind, patch.as_ref(), None);
            }
        }
    }

    /// The nearest native view at or under `node`, through single-child layout-only wrappers:
    /// where a modifier that needs a view (a recognizer, a hit slop) lands when it was written
    /// on a `.frame()` or `.padding()` wrapper. `None` when the chain forks or ends first.
    fn native_under(&self, node: RNode) -> Option<(B::Handle, RNode)> {
        let mut cur = node;
        for _ in 0..16 {
            let n = self.nodes.get(cur)?;
            if let Some(h) = n.handle.clone() {
                return Some((h, cur));
            }
            match n.children.as_slice() {
                [only] => cur = *only,
                _ => return None,
            }
        }
        None
    }

    /// Create a node whose native handle is a foreign cell adopted from a recycling list host:
    /// the same "wrap an externally-owned handle" trick the window root uses (docs/list.md).
    pub(crate) fn create_cell_anchor(
        &mut self,
        handle: B::Handle,
        scope: Scope,
        layout: Rc<dyn Layout>,
    ) -> RNode {
        self.nodes.insert(NodeData {
            kind: kinds::LIST_CELL,
            handle: Some(handle),
            parent: RNode::null(),
            children: Vec::new(),
            layout,
            flex: Flex::default(),
            scope,
            id: None,
            parked_id: None,
            id_alias: None,
            a11y: A11yProps::default(),
            cache: Vec::new(),
            baseline_cache: None,
            spacing_cache: std::cell::OnceCell::new(),
            probe: NodeProbe::default(),
            has_explicit_tooltip: false,
            needs_measure: true,
            needs_layout: true,
            last_native_frame: None,
            scroll_content: None,
            implicit_anim: None,
            tweaked: false,
            is_boundary: true,
        })
    }

    pub fn root(&self) -> RNode {
        self.windows[0].root
    }

    pub(crate) fn node(&self, n: RNode) -> Option<&NodeData<B::Handle>> {
        self.nodes.get(n)
    }
    pub(crate) fn node_mut(&mut self, n: RNode) -> Option<&mut NodeData<B::Handle>> {
        self.nodes.get_mut(n)
    }

    /// The animation intent for a change to `node` (§8.4): the ambient `with_animation` if one is
    /// in scope, else the nearest `.animation` on `node` or an ancestor (SwiftUI-style
    /// propagation). `None` ⇒ the change applies instantly. The ancestor walk is skipped entirely
    /// when no implicit animations exist anywhere (`implicit_anim_count == 0`).
    pub(crate) fn resolve_anim(&self, node: RNode) -> Option<day_spec::AnimSpec> {
        // Reduced motion (the user's setting, or a scripted run's fast mode): every property
        // and frame animation lands at its destination (docs/accessibility.md).
        if crate::reduce_motion_now() {
            return None;
        }
        if let Some(a) = crate::anim::current_anim() {
            return Some(a);
        }
        if self.implicit_anim_count == 0 {
            return None;
        }
        let mut cur = node;
        loop {
            let n = self.nodes.get(cur)?;
            if n.implicit_anim.is_some() {
                return n.implicit_anim;
            }
            if n.parent == cur {
                return None;
            }
            cur = n.parent;
        }
    }

    /// Nearest ancestor (or self) with a native handle.
    fn native_ancestor(&self, mut n: RNode) -> RNode {
        loop {
            let Some(node) = self.nodes.get(n) else {
                // Stale node: fall back to the primary window's root (harmless, since the
                // caller is about to no-op against it).
                return self.windows[0].root;
            };
            if node.handle.is_some() {
                return n;
            }
            n = node.parent;
        }
    }

    /// In-order native descendants of `container` (its native children, not descending into them).
    fn native_descendants(&self, container: RNode, out: &mut Vec<RNode>) {
        let Some(node) = self.nodes.get(container) else {
            return;
        };
        for &c in &node.children {
            match self.nodes.get(c) {
                Some(cd) if cd.handle.is_some() => out.push(c),
                Some(_) => self.native_descendants(c, out),
                None => {}
            }
        }
    }

    /// Index that `child`'s first native node occupies (or will occupy) among `ancestor`'s
    /// native children: an in-order walk counting native roots before reaching `child`'s subtree.
    fn native_index_for(&self, ancestor: RNode, target: RNode) -> usize {
        fn walk<B: Toolkit>(tree: &Tree<B>, n: RNode, target: RNode, count: &mut usize) -> bool {
            if n == target {
                return true;
            }
            let Some(node) = tree.nodes.get(n) else {
                return false;
            };
            if node.handle.is_some() && n != target {
                // A native node counts as one slot; do not descend (its children are inside it).
                *count += 1;
                return false;
            }
            for &c in &node.children {
                if walk(tree, c, target, count) {
                    return true;
                }
            }
            false
        }
        let mut count = 0;
        let Some(anc) = self.nodes.get(ancestor) else {
            return 0;
        };
        for &c in &anc.children {
            if c == target || self.subtree_contains(c, target) {
                // Count native roots in this subtree before target.
                let mut cnt = count;
                walk(self, c, target, &mut cnt);
                return cnt;
            }
            let mut roots = Vec::new();
            match self.nodes.get(c) {
                Some(cd) if cd.handle.is_some() => count += 1,
                Some(_) => {
                    self.native_descendants(c, &mut roots);
                    count += roots.len();
                }
                None => {}
            }
        }
        count
    }

    fn subtree_contains(&self, root: RNode, target: RNode) -> bool {
        if root == target {
            return true;
        }
        let Some(node) = self.nodes.get(root) else {
            return false;
        };
        node.children
            .iter()
            .any(|&c| self.subtree_contains(c, target))
    }

    /// Attach `child` under `parent` at child-list `index`, wiring native insertion.
    fn attach_impl(&mut self, parent: RNode, child: RNode, index: usize) {
        {
            let p = self
                .nodes
                .get_mut(parent)
                .expect("attach to missing parent");
            let idx = index.min(p.children.len());
            p.children.insert(idx, child);
        }
        self.nodes
            .get_mut(child)
            .expect("attach missing child")
            .parent = parent;
        // A subtree built into a disabled group starts out disabled too.
        if !self.disabled.is_empty() && self.subtree_disabled(child) {
            self.sync_enabled_controls(child);
        }
        // Native wiring: every native root inside `child`'s subtree inserts under the nearest
        // native ancestor at its in-order position.
        let ancestor = self.native_ancestor(parent);
        let anc_handle = self.nodes[ancestor]
            .handle
            .clone()
            .expect("native ancestor");
        let mut roots = Vec::new();
        match self.nodes.get(child) {
            Some(cd) if cd.handle.is_some() => roots.push(child),
            Some(_) => self.native_descendants(child, &mut roots),
            None => {}
        }
        for r in roots {
            let idx = self.native_index_for(ancestor, r);
            let h = self.nodes[r].handle.clone().unwrap();
            self.toolkit.insert(&anc_handle, &h, idx);
        }
        self.mark_needs_measure_impl(parent);
    }

    fn remove_subtree_impl(&mut self, node: RNode) {
        // Detach native roots from their native ancestor, queue every handle for release,
        // drop handler entries, then remove the node records.
        let parent = self.nodes.get(node).map_or(RNode::null(), |n| n.parent);
        if let Some(p) = self.nodes.get_mut(parent) {
            p.children.retain(|&c| c != node);
        }
        // A realized node may be owned outside a window (for example an audio session).
        // It has no native parent until inserted. native_ancestor(null) falls back to the
        // primary root, which must not receive a remove for a widget it never contained.
        let anc_handle = if parent.is_null() {
            None
        } else {
            let ancestor = self.native_ancestor(parent);
            self.nodes.get(ancestor).and_then(|n| n.handle.clone())
        };
        let mut roots = Vec::new();
        match self.nodes.get(node) {
            Some(nd) if nd.handle.is_some() => roots.push(node),
            Some(_) => self.native_descendants(node, &mut roots),
            None => {}
        }
        if let Some(anc_handle) = anc_handle {
            for r in &roots {
                let h = self.nodes[*r].handle.clone().unwrap();
                self.toolkit.remove(&anc_handle, &h);
            }
        }
        self.collect_and_release(node);
        if parent.is_null() {
            self.layout_dirty = true;
        } else {
            self.mark_needs_measure_impl(parent);
        }
    }

    /// Remove `start` and its whole day subtree from the node table: dispose list-cell
    /// scopes, drop handler entries, queue every handle for release, decrement the
    /// implicit-animation count. Shared by [`Self::remove_subtree_impl`] and
    /// `remove_window_root` so the bookkeeping cannot drift between them.
    fn collect_and_release(&mut self, start: RNode) {
        let mut stack = vec![start];
        while let Some(n) = stack.pop() {
            // A list node's per-cell row subtrees live in scopes owned by the list machinery
            // (not the node tree): dispose them with the node, or their bindings (e.g. a
            // localized row label) outlive the list and patch freed native cells on the
            // next locale/theme change (a use-after-free on raw-pointer backends like Qt).
            if let Some(panel) = self.popovers.remove(&n) {
                self.drop_extra_layout_root(panel);
                if let Some(h) = self.nodes.get(panel).and_then(|p| p.handle.clone()) {
                    self.toolkit.close_popover(&h);
                }
                stack.push(panel);
            }
            self.context_menus.remove(&n);
            self.button_menus.remove(&n);
            if let Some(list) = self.lists.remove(&n) {
                for (_, cell) in list.cells {
                    cell.scope.dispose();
                    // The cell's day subtree lives outside the node tree (anchored to a
                    // native cell, not a list child): remove it with the list, or its nodes
                    // linger as zombies: stale element ids that hijack `find_by_id`, and
                    // handlers whose captured signals are disposed so every press no-ops.
                    stack.push(cell.anchor);
                }
            }
            // Tree cells follow the identical rule (docs/tree.md).
            if let Some(tree) = self.trees.remove(&n) {
                for (_, cell) in tree.cells {
                    cell.scope.dispose();
                    stack.push(cell.anchor);
                }
            }
            let Some(data) = self.nodes.remove(n) else {
                continue;
            };
            self.handlers.remove(&n);
            self.gestures.remove(&n);
            self.disabled.remove(&n);
            self.hit_slops.remove(&n);
            self.drop_targets.remove(&n);
            crate::gesture::forget(rnode_to_id(n));
            self.element_outer.remove(&n);
            self.element_targets.remove(&n);
            self.separator_targets.remove(&n);
            self.directions.remove(&n);
            self.native_directions.remove(&n);
            day_spec::keys::forget(rnode_to_id(n));
            if data.implicit_anim.is_some() {
                self.implicit_anim_count = self.implicit_anim_count.saturating_sub(1);
            }
            if let Some(h) = data.handle {
                // …but a cell anchor's handle is not day's to free: it is the native list host's
                // cell, borrowed through `adopt` (§15.3), and the host frees its cell pool
                // when the host is released. Queuing it here deletes it a second time: heap
                // corruption on the raw-pointer backends (xaml/qt). Dropping the handle still
                // balances whatever `adopt` retained (AppKit/UIKit/GTK/Android refcounts).
                if data.kind != kinds::LIST_CELL {
                    self.release_queue.push((data.kind, h));
                }
            }
            stack.extend(data.children);
        }
    }

    fn mark_needs_measure_impl(&mut self, node: RNode) {
        let mut cur = node;
        let mut measure = true;
        while let Some(n) = self.nodes.get_mut(cur) {
            n.needs_layout = true;
            if measure {
                // A fixed box can still move a baseline its parent used to size a row.
                // Even a cached absence matters if the new content gains a baseline.
                measure = !n.is_boundary || n.baseline_cache.is_some();
                n.invalidate_measurement();
            }
            if n.parent.is_null() {
                break;
            }
            cur = n.parent;
        }
        self.layout_dirty = true;
    }

    /// Forget every cached measurement under `node`, `node` included. The opposite walk from
    /// [`Self::mark_needs_measure_impl`]: a cell re-laid at a new width (`list_layout_cell_width`,
    /// `tree_layout_cell_width`) has to measure its whole row afresh, or a `grow` child keeps the
    /// size it was given at the old width, is placed at that width again, and its own children
    /// stay put; a trailing control then sits past the row's new edge.
    fn invalidate_subtree(&mut self, node: RNode) {
        let mut stack = vec![node];
        while let Some(cur) = stack.pop() {
            if let Some(n) = self.nodes.get_mut(cur) {
                n.invalidate_measurement();
                stack.extend(n.children.iter().copied());
            }
        }
    }

    /// Lay the list cell `key`'s row out at `width` × its `RowHeight`: the one place a list row
    /// is placed, shared by the first-approximation pass (`list_layout_cell`) and the backend's
    /// correction (`list_layout_cell_width`).
    fn layout_list_cell_at(&mut self, node: RNode, key: usize, width: f64) {
        use crate::list::{CellKind, Supplement};
        let Some(state) = self.lists.get(&node) else {
            return;
        };
        let (anchor, stale, kind) = match state.cells.get(&key) {
            Some(b) if b.active => (b.anchor, b.laid_width != Some(width), b.kind),
            _ => return,
        };
        let padding = state.driver.supplements.padding;
        // A section header and a supplementary row size to their content in every list: a
        // `Uniform` pitch is the items' (docs/list.md "Sections"). A padding row is its inset.
        let row_height = match kind {
            CellKind::Item => state.driver.row_height,
            CellKind::Extra(Supplement::PadTop) => day_spec::props::RowHeight::Uniform(padding.top),
            CellKind::Extra(Supplement::PadBottom) => {
                day_spec::props::RowHeight::Uniform(padding.bottom)
            }
            CellKind::Header | CellKind::Extra(_) => day_spec::props::RowHeight::Automatic,
        };
        // The empty state fills what the list's other supplementary rows leave of the
        // viewport, so its content can center there. A header or footer that has not been
        // laid yet has no height to leave room for: until it has, the empty state keeps its
        // own height. Filling early pushed the footer out of a viewport that binds only the
        // rows it shows (UIKit sizes each row as it binds it), so the footer was never laid.
        // Laying the header or footer re-lays the empty state (below).
        let fill = (kind == CellKind::Extra(Supplement::Empty))
            .then(|| {
                let supplements = &state.driver.supplements;
                let laid = |which: Supplement| -> Option<f64> {
                    state
                        .cells
                        .values()
                        .filter(|b| b.active && b.kind == CellKind::Extra(which))
                        .find_map(|b| b.laid_height)
                };
                let mut occupied = padding.top + padding.bottom;
                for (which, present) in [
                    (Supplement::Header, supplements.header.is_some()),
                    (Supplement::Leading, supplements.leading.is_some()),
                    (Supplement::Trailing, supplements.trailing.is_some()),
                    (Supplement::Footer, supplements.footer.is_some()),
                ] {
                    if present {
                        occupied += laid(which)?;
                    }
                }
                let viewport = self
                    .nodes
                    .get(node)
                    .and_then(|n| n.last_native_frame)
                    .map_or(0.0, |f| f.size.height);
                Some((viewport - occupied).max(0.0))
            })
            .flatten();
        // A new width: nothing measured at the old one may survive, or a `grow` child keeps it.
        // The same width again (the dirty-cell sweep re-lays every bound cell on every pass)
        // keeps the row's measurement cache; re-measuring every row's text each pass is what
        // made a 500-row list's binds take whole seconds (the sweep runs once per bind).
        if stale {
            self.invalidate_subtree(anchor);
            if let Some(b) = self
                .lists
                .get_mut(&node)
                .and_then(|s| s.cells.get_mut(&key))
            {
                b.laid_width = Some(width);
            }
        }
        let height = match row_height {
            day_spec::props::RowHeight::Uniform(h) => h,
            day_spec::props::RowHeight::Automatic => {
                crate::layout::measure_node(self, anchor, Proposal::new(Some(width), None)).height
            }
        };
        let height = fill.map_or(height, |fill| height.max(fill));
        let previous = self
            .lists
            .get_mut(&node)
            .and_then(|s| s.cells.get_mut(&key))
            .and_then(|b| b.laid_height.replace(height));
        // A self-sizing row the host already sized has a new height: say so, or the native row
        // keeps the old one and its content clips or leaves a gap. The first layout needs no
        // patch: the host reads `cell_height` right after `bind_row` returns.
        if previous.is_some_and(|p| (p - height).abs() > 0.25)
            && let Some(handle) = self.nodes.get(node).and_then(|n| n.handle.clone())
        {
            self.toolkit.update(
                &handle,
                kinds::LIST,
                &day_spec::props::ListPatch::RowSizeInvalidated { cell: key, height } as &dyn Any,
                None,
            );
        }
        crate::layout::place_node(
            self,
            anchor,
            Rect::new(0.0, 0.0, width, height),
            Point::ZERO,
            true,
        );
        if let Some(&target) = self.separator_targets.get(&anchor)
            && let Some(cell) = &self.nodes[anchor].handle
        {
            let view = self.nodes.get(target).and_then(|n| n.handle.as_ref());
            self.toolkit.align_list_separator(cell, view);
            if view.is_none() {
                self.separator_targets.remove(&anchor);
            }
        }
        // Placed: the dirty-cell sweep need not lay this row again until something in it
        // changes; placement dirt reaches this anchor even through a nested measure boundary.
        // Left set, the sweep re-laid every bound cell of every list on every layout pass.
        self.nodes[anchor].needs_measure = false;
        // A header or footer laid for the first time or at a new height changes what the
        // empty state fills: re-lay it, which reports its new height to the host.
        if matches!(
            kind,
            CellKind::Extra(
                Supplement::Header
                    | Supplement::Leading
                    | Supplement::Trailing
                    | Supplement::Footer
            )
        ) && previous.is_none_or(|p| (p - height).abs() > 0.25)
        {
            let empty = self.lists.get(&node).and_then(|s| {
                s.cells
                    .iter()
                    .find(|(_, b)| b.active && b.kind == CellKind::Extra(Supplement::Empty))
                    .map(|(key, b)| (*key, b.laid_width.unwrap_or(width)))
            });
            if let Some((key, at)) = empty {
                self.layout_list_cell_at(node, key, at);
            }
        }
    }

    /// The tree twin of [`Self::layout_list_cell_at`]: lay tree cell `key`'s row out at `width`
    /// × its `RowHeight`, keeping the row's measurement cache unless the width changed.
    fn layout_tree_cell_at(&mut self, node: RNode, key: usize, width: f64) {
        let Some(state) = self.trees.get(&node) else {
            return;
        };
        let (anchor, stale) = match state.cells.get(&key) {
            Some(b) => (b.anchor, b.laid_width != Some(width)),
            None => return,
        };
        let row_height = state.driver.row_height;
        let native_height = state.cells.get(&key).and_then(|b| b.native_height);
        if stale {
            self.invalidate_subtree(anchor);
            if let Some(b) = self
                .trees
                .get_mut(&node)
                .and_then(|s| s.cells.get_mut(&key))
            {
                b.laid_width = Some(width);
            }
        }
        let height = native_height.unwrap_or_else(|| match row_height {
            day_spec::props::RowHeight::Uniform(h) => h,
            day_spec::props::RowHeight::Automatic => {
                crate::layout::measure_node(self, anchor, Proposal::new(Some(width), None)).height
            }
        });
        if let Some(b) = self
            .trees
            .get_mut(&node)
            .and_then(|s| s.cells.get_mut(&key))
        {
            b.laid_height = Some(height);
        }
        crate::layout::place_node(
            self,
            anchor,
            Rect::new(0.0, 0.0, width, height),
            Point::ZERO,
            true,
        );
        self.nodes[anchor].needs_measure = false;
    }

    fn measure_popover(&mut self, anchor: RNode, content: RNode) -> Size {
        let mut owner = anchor;
        let area = loop {
            if let Some(w) = self.windows.iter().find(|w| w.root == owner) {
                if let Some(trigger) = w.popover_anchor {
                    owner = trigger;
                    continue;
                }
                break w.size;
            }
            let Some(parent) = self.parent_of(owner).or_else(|| self.cell_host(owner)) else {
                break self.windows[0].size;
            };
            owner = parent;
        };
        let width = (area.width - 24.0).clamp(1.0, 320.0);
        let fit = crate::layout::measure_node(self, content, Proposal::new(Some(width), None));
        Size::new(
            fit.width.clamp(1.0, width),
            fit.height.clamp(1.0, (area.height - 24.0).max(1.0)),
        )
    }

    fn layout_now(&mut self) {
        // Every window lays out independently at its own size; the release queue drains
        // once, after all of them (a released handle may be referenced by no window).
        for i in 0..self.windows.len() {
            let root = self.windows[i].root;
            if let Some(anchor) = self.windows[i].popover_anchor {
                let fit = self.measure_popover(anchor, root);
                if fit != self.windows[i].size {
                    self.windows[i].size = fit;
                    if let Some(host) = &self.nodes[root].handle {
                        self.toolkit.resize_popover(host, fit);
                    }
                }
            }
            let size = self.windows[i].size;
            let p = Proposal::exact(size);
            let _ = crate::layout::measure_node(self, root, p);
            crate::layout::place_node(self, root, Rect::from_size(size), Point::ZERO, true);
        }
        // Bound list cells live outside the window trees: their anchors are parentless
        // boundaries, laid out at bind time, so the window pass above never reaches them.
        // Placement dirt reaches a cell's anchor even when measurement invalidation stops at
        // a nested fixed frame. Sweep the marked cells so newly inserted descendants receive
        // frames and a row label that grew mid-edit does not keep its stale frame.
        let dirty_cells: Vec<(RNode, usize)> = self
            .lists
            .iter()
            .flat_map(|(list, state)| {
                state.cells.iter().filter_map(|(key, cell)| {
                    if !cell.active {
                        return None;
                    }
                    self.nodes
                        .get(cell.anchor)
                        .filter(|n| n.needs_layout)
                        .map(|_| (*list, *key))
                })
            })
            .collect();
        let dirty_tree_cells: Vec<(RNode, usize)> = self
            .trees
            .iter()
            .flat_map(|(tree, state)| {
                state.cells.iter().filter_map(|(key, cell)| {
                    self.nodes
                        .get(cell.anchor)
                        .filter(|n| n.needs_layout)
                        .map(|_| (*tree, *key))
                })
            })
            .collect();
        for (tree, key) in dirty_tree_cells {
            self.tree_layout_cell(tree, key);
        }
        for (list, key) in dirty_cells {
            self.list_layout_cell(list, key);
        }
        let queue = std::mem::take(&mut self.release_queue);
        for (kind, h) in queue {
            // The piece's own teardown runs first, while the handle is still valid: it may read
            // the native view to unregister an observer. `release` then frees it (§15.2).
            self.toolkit.release_piece(kind, &h);
            self.toolkit.release(h);
        }
    }
}

// ---------------------------------------------------------------------------
// Object-safe tree surface for pieces / bindings / handlers
// ---------------------------------------------------------------------------

/// A programmatic scroll destination (§7.6, docs/scroll.md). Edges are axis extremes
/// (`Top`/`Bottom` vertical, `Leading`/`Trailing` horizontal, i.e. start/end in layout direction);
/// `Offset` pins the viewport origin to a content-space point (clamped by the platform);
/// `Id` reveals the element with that dayscript id inside its nearest enclosing scroll.
#[derive(Clone, Debug, PartialEq)]
pub enum ScrollTarget {
    Top,
    Bottom,
    Leading,
    Trailing,
    Offset(Point),
    Id(String),
}

pub trait TreeOps {
    // The parameter list mirrors NodeData's fields one-to-one; grouping them into a
    // params struct would just move the same list behind a constructor.
    #[allow(clippy::too_many_arguments)]
    fn create_node(
        &mut self,
        kind: PieceKind,
        props: &dyn Any,
        layout: Rc<dyn Layout>,
        flex: Flex,
        native: bool,
        is_boundary: bool,
        scope: Scope,
    ) -> RNode;
    fn attach(&mut self, parent: RNode, child: RNode);
    /// Move an existing subtree without disposing its scope or native handles.
    fn reparent(&mut self, child: RNode, parent: RNode) -> bool;
    fn native_window_tabs(&self) -> bool;
    fn native_document_tabs(&self) -> bool;
    fn group_windows(&mut self, roots: &[RNode]);
    fn window_tab_order(&self, root: RNode) -> Vec<day_spec::NodeId>;

    fn attach_at(&mut self, parent: RNode, child: RNode, index: usize);
    fn reorder_children(&mut self, parent: RNode, order: Vec<RNode>);
    fn remove_subtree(&mut self, node: RNode);
    /// Whether `node` still exists (diagnostics: stale-id probes).
    fn node_exists(&self, node: RNode) -> bool;
    /// Whether the platform renders in dark appearance (see `Toolkit::dark_mode`).
    fn dark_mode(&mut self) -> bool;
    fn system_color(&mut self, role: day_spec::SystemColor) -> day_spec::Color;
    /// Whether the user asked for less motion (see `Toolkit::reduce_motion`).
    fn reduce_motion(&mut self) -> bool;
    /// Apply an app-level appearance override (see `Toolkit::set_appearance`).
    fn set_appearance(&mut self, dark: Option<bool>);
    /// Put a badge on the app icon (see `Toolkit::set_app_badge`, docs/badge.md).
    fn set_app_badge(&mut self, badge: &day_spec::AppBadge);
    fn on_event(&mut self, node: RNode, h: EventHandler);
    fn handlers_for(&self, node: RNode) -> Vec<EventHandler>;
    /// The node itself if it has a native view, else the one a chain of single-child
    /// layout-only wrappers leads down to: the descent `enable_gesture` and `set_focusable`
    /// make, for a modifier that has to reach the view (`Decorate::on_key`'s key mark).
    fn native_view_of(&self, node: RNode) -> Option<RNode>;
    /// Offer a retained collection cell to the host compositor.
    fn animate_reflow(&mut self, node: RNode, from: Rect, to: Rect, ms: u32) -> bool;
    /// The layout-only wrappers directly above `node` (single child, no native view), nearest
    /// first: the same element as `node`, where an id or a modifier often sits.
    fn wrappers_above(&self, node: RNode) -> Vec<RNode>;
    /// The node a `kind` gesture addressed to `node` is delivered to: `node` itself when it
    /// enabled that gesture, else the nearest node above it, within the same element, that did
    /// (where a `.padding(..).on_tap(..)` registered its handler), else `None`. The element's
    /// nodes are those its modifiers wrapped it in (`set_element_outer`), native containers
    /// such as `.background(..)` included, plus any layout-only wrappers directly above. What
    /// makes a dayscript step by id reach the handler the way a native gesture on the inner
    /// view reaches the recognizer on its superview.
    fn gesture_target(&self, node: RNode, kind: day_spec::GestureKind) -> Option<RNode>;
    /// Record that a decorated piece's own node `inner` sits inside wrappers up to `outer`: the
    /// span one element's modifiers built, which `gesture_target` climbs. A no-op when the two
    /// are the same node.
    fn set_element_outer(&mut self, inner: RNode, outer: RNode);
    /// Identify a composed control by its interactive child rather than its layout container.
    fn set_element_target(&mut self, outer: RNode, target: RNode);
    fn element_target(&self, node: RNode) -> RNode;
    /// Register the leading edge a native separator should follow.
    fn separator_anchor(&mut self, target: RNode);
    /// Apply a navigation accessory and background to an item cell.
    fn style_list_cell(&mut self, anchor: RNode, navigate: bool, color: Option<day_spec::Ink>);
    fn set_id(&mut self, node: RNode, id: String);
    /// Give `node` a second name that `find_by_id` answers to, beside its `.id()`. For a node
    /// that stands for two things a script may ask for: a sidebar that drags its own rows is
    /// the nav menu and the reorderable list at once (docs/navigation.md). The node's own id
    /// stays what `node_id` and the accessibility identifier report.
    fn set_id_alias(&mut self, node: RNode, alias: String);
    /// Families attached at least once, including subsequently disposed/recycled nodes.
    fn mounted_id_families(&self) -> Vec<String>;
    /// Merge non-default grid cell facts onto a node's [`Flex`]: what the `.grid_span`/
    /// `.grid_align` modifiers call (docs/grid.md). Called at build time, before the first layout.
    fn set_grid_facts(&mut self, node: RNode, facts: GridFacts);
    /// Give a wrapper that takes its size from `inner` (an overlay host) the inner node's
    /// [`Flex::whole_row`], so a decorated platform row still reads as one to its list cell.
    fn forward_whole_row(&mut self, wrapper: RNode, inner: RNode);
    /// This layout accounts for the enclosing row's vertical geometry itself.
    fn set_whole_row(&mut self, node: RNode);
    fn set_tooltip(&mut self, node: RNode, text: &str);
    fn needs_touch_tooltip(&self) -> bool;
    fn open_popover(&mut self, anchor: RNode, content: RNode) -> bool;
    fn close_popover(&mut self, anchor: RNode, content: RNode);
    fn show_toast(&mut self, root: RNode, text: &str);
    fn set_a11y(&mut self, node: RNode, a11y: A11yProps);
    /// Speak `text` through the screen reader (`Toolkit::announce`, docs/accessibility.md).
    fn announce(&mut self, text: &str, urgent: bool);
    /// Attach a native gesture recognizer to `node` (docs/shapes.md): the backend then emits
    /// `Event::Tap/LongPress/Drag` for it. The node must have a native handle.
    fn enable_gesture(&mut self, node: RNode, kind: day_spec::GestureKind);
    /// Move native keyboard focus to (or away from) `node` (docs/focus.md).
    fn focus_node(&mut self, node: RNode, focused: bool);
    /// Opt a container into the platform's focus system (docs/focus.md); what
    /// `Decorate::focusable` calls. The node must have a native view somewhere under it.
    fn set_focusable(&mut self, node: RNode, focusable: bool);
    /// Mirror a `FocusChanged` event into the node's dayscript probe (pump-only).
    fn set_probe_focused(&mut self, node: RNode, focused: bool);
    /// Record which row of a nav host is current, on the `kinds::NAV` host that `.id()` tags
    /// (docs/navigation.md). The host's `NavPatch::Select` carries a resident-page index
    /// (visit order, which only coincides with row order when every page is built up front), so
    /// the nav host reports the row index here instead. `None` = nothing selected (`-1`).
    fn set_probe_selected(&mut self, node: RNode, selected: Option<usize>);
    /// Record an external piece's current value in the node's dayscript probe, both the
    /// numeric form (`assert_value`) and its display text (`assert_text`). The core patch
    /// inspection only knows the builtin patch types, so a satellite piece (a stepper, a
    /// rating) reports its own state through this instead (docs/extending.md).
    fn set_probe_value(&mut self, node: RNode, value: f64, text: String);
    fn set_app_menu(&mut self, items: Vec<day_spec::MenuItem>);
    fn set_context_menu(&mut self, node: RNode, items: Vec<day_spec::MenuItem>);
    /// Edit `root`'s window toolbar (docs/toolbars.md). `root` is a window root: the primary
    /// root or one returned by `open_window_root`.
    /// `false` when the toolkit did not apply it (the root has no native handle yet, or the
    /// toolkit has no bar for it).
    fn edit_window_toolbar(&mut self, root: RNode, ops: Vec<day_spec::ToolbarOp>) -> bool;
    /// Apply a targeted change to one item of `root`'s toolbar; `false` as above.
    fn patch_window_toolbar(&mut self, root: RNode, patch: day_spec::ToolbarPatch) -> bool;
    /// Last laid-out viewport and content sizes of a scroll node.
    fn scroll_extents(&self, node: RNode) -> Option<(Size, Size)>;
    /// Outer named items in vertical content coordinates, excluding nested viewports.
    fn scroll_anchors(&self, node: RNode) -> Vec<(String, f64)>;
    /// Programmatic scroll (§7.6, docs/scroll.md): resolve `target` against a scroll node's
    /// content/viewport and drive `Toolkit::scroll_to`. Returns false when `node` isn't a
    /// realized scroll, or a supported native navigation menu with a top/bottom target
    /// (the caller reports the miss; dayscript retries).
    fn scroll_to_target(&mut self, node: RNode, target: &ScrollTarget, animated: bool) -> bool;
    /// Scroll the nearest enclosing scroll ancestor so `node`'s frame is visible (minimal
    /// scroll, `scrollRectToVisible` semantics). False when no scroll ancestor exists.
    fn scroll_reveal(&mut self, node: RNode, animated: bool) -> bool;
    fn patch(&mut self, node: RNode, patch: Box<dyn Any>, affects_size: bool);
    fn replay(&mut self, node: RNode, ops: &Rc<Vec<DrawOp>>);
    fn request_frame(&mut self, root: RNode, cb: day_spec::FrameCallback) -> day_spec::CancelFrame;
    /// Set (or clear) a node's implicit `.animation` (§8.4): subsequent property patches and frame
    /// changes on this node (or its descendants) animate with `anim` even outside a
    /// `with_animation`.
    fn set_implicit_anim(&mut self, node: RNode, anim: Option<day_spec::AnimSpec>);
    /// Apply an animatable opacity (0..1) to `node`'s native handle (§8.4), animating if an
    /// animation is in scope. No-op if the node has no handle.
    fn set_node_opacity(&mut self, node: RNode, opacity: f64);
    /// Apply an animatable [`Transform`] to `node`'s native handle (§8.4): the cheap movement/
    /// scaling channel that never relayouts. No-op if the node has no handle.
    fn set_node_transform(&mut self, node: RNode, t: day_spec::Transform);
    /// Make `node`'s text user-selectable (the `.selectable()` modifier). One-shot and unmanaged;
    /// No-op if the node has no handle.
    fn set_node_selectable(&mut self, node: RNode, selectable: bool);
    /// Give `node`'s subtree a reading direction of its own (the `.layout_direction()`
    /// modifier), or lift the override with `None`. The subtree's placement mirrors on the
    /// next layout pass, and every widget in it is told through
    /// `Toolkit::set_layout_direction`.
    fn set_node_direction(&mut self, node: RNode, direction: Option<day_spec::LayoutDirection>);
    /// The reading direction in force at `node` (see [`TreeOps::set_node_direction`]).
    fn node_direction(&self, node: RNode) -> day_spec::LayoutDirection;
    /// The factor the system's text-size setting applies to `style` (see
    /// `Toolkit::text_scale`).
    fn text_scale(&mut self, style: day_spec::Font) -> f64;
    /// Apply a text field's [`InputTraits`](day_spec::InputTraits) (docs/textfield.md).
    /// Idempotent; called again with the whole set when a reactive member changes. No-op if
    /// the node has no handle.
    fn set_node_input_traits(&mut self, node: RNode, traits: &day_spec::InputTraits);
    /// Shape the pointer over `node` (the `.cursor()` modifier, docs/cursor.md). Idempotent;
    /// called again when a reactive cursor changes. No-op if the node has no handle.
    fn set_node_cursor(&mut self, node: RNode, cursor: day_spec::Cursor);
    /// Make `node` move its window when dragged, like a title bar (`.window_drag_region()`,
    /// docs/window-chrome.md).
    fn set_node_drag_region(&mut self, node: RNode, drag: bool);
    /// Record that a `.tweak` closure ran against `node`'s current handle (docs/tweaks.md), so
    /// a later backing swap (`set_node_selectable` on a toolkit that rebuilds the widget) can
    /// warn about the discarded work instead of losing it silently.
    fn note_node_tweaked(&mut self, node: RNode) {
        let _ = node;
    }
    fn mark_needs_measure(&mut self, node: RNode);
    fn mark_layout_dirty(&mut self);
    /// Forget every measurement Day holds and re-lay every bound list and tree row: the system
    /// text size changed ([`crate::note_text_size_changed`]), so every text measurement is
    /// stale, and a cached one would keep each label at its old size.
    fn invalidate_all_measurements(&mut self);
    fn layout_if_needed(&mut self);
    fn set_window_size(&mut self, s: Size);
    /// Report the app's current route to the backend (`Toolkit::set_route`); web-dom mirrors
    /// it into the URL hash (docs/navigation.md). Called by the turn-end route sync when the
    /// route actually changed.
    fn set_route(&mut self, route: &str);
    fn child_count(&self, node: RNode) -> usize;
    fn first_child(&self, node: RNode) -> Option<RNode>;
    /// `node`'s parent, `None` at a root: the window root, or a list cell's anchor, whose
    /// parent is the native cell rather than a Day node.
    fn parent_of(&self, node: RNode) -> Option<RNode>;
    fn node_kind(&self, node: RNode) -> Option<PieceKind>;
    /// The app-authored `.id()` string on `node` (`find_by_id`'s inverse), or `None` for an id-less
    /// or disposed node. Backs the free [`id_of`], the recorder's `NodeId` → id lookup (§14.6).
    fn node_id(&self, node: RNode) -> Option<String>;
    /// A clone of the node's native handle boxed as `Any` (None for layout-only or disposed
    /// nodes). `TreeOps` is object-safe, so the generic `Toolkit::Handle` can't appear here;
    /// toolkit ext modules downcast to their concrete Handle type. This is the tweaks door
    /// (docs/tweaks.md): cloning is cheap on every backend (a retain / gobject ref / `GlobalRef`
    /// clone / Copy pointer) and the clone never outlives the native widget's own refcounting.
    fn node_handle_any(&self, node: RNode) -> Option<Box<dyn Any>>;
    fn node_frame(&self, node: RNode) -> Option<Rect>;
    fn node_probe(&self, node: RNode) -> Option<NodeProbe>;
    /// The node's accumulated accessibility annotations (§13): `a11y_audit`'s expectation.
    fn node_a11y(&self, node: RNode) -> Option<A11yProps>;
    /// The node's actual native state (`a11y_audit` diffs it against `node_a11y`, and
    /// `assert_native` against the probe).
    fn read_native(&self, node: RNode) -> Option<day_spec::NativeSnapshot>;
    /// What `node` shows right now, an animation's in-between state included
    /// (`Toolkit::read_displayed`), for the `assert_displayed` step. A modifier's layer sits
    /// above the piece it wraps, so the answer composes the node with its ancestors: the
    /// opacities multiply, the translations add, the frame is the node's own, and the
    /// background is the nearest one.
    fn read_displayed(&self, node: RNode) -> Option<day_spec::Displayed>;
    /// For every node with an `.id()` and a native handle: `(id, kind, expected, actual)`, the
    /// raw material for the `a11y_audit` step (§14.2). Comparison/policy lives in day-script.
    fn a11y_nodes(&self) -> Vec<(String, PieceKind, A11yProps, day_spec::NativeSnapshot)>;
    fn find_by_id(&self, id: &str) -> Option<RNode>;
    /// Show/hide the sidebar pane of the navigation host `host`: what the sidebar affordance
    /// a `nav(Sidebar)` contributes for itself drives. `false` when the toolkit has no
    /// pane to toggle there (or no sidebar concept at all). Per host, so a second window's
    /// button collapses its own sidebar (docs/toolbars.md, docs/navigation.md).
    fn toggle_sidebar(&mut self, _host: RNode) -> bool {
        false
    }
    /// Press the platform's back affordance (`Toolkit::native_back`): the native path a
    /// real tap takes, which `nav_back()` (Day's rail) never runs. `false` when nothing is
    /// popped by it.
    fn native_back(&mut self) -> bool {
        false
    }
    /// Arm or release the platform's system back for the app's handlers
    /// (`Toolkit::set_system_back`, docs/navigation.md "Handling the system Back").
    fn set_system_back(&mut self, _armed: bool) {}
    /// Establish a screenshot checkpoint for the window rooted at `root`, or the primary
    /// window for `None` (see `Toolkit::prepare_snapshot`).
    ///
    /// # Errors
    ///
    /// Returns a message when that window is gone or the toolkit cannot set the checkpoint.
    fn prepare_snapshot(
        &mut self,
        root: Option<RNode>,
        revision: u32,
    ) -> Result<day_spec::capture::Readiness, String>;
    /// Capture the primary window's content (see `Toolkit::snapshot_window`).
    ///
    /// # Errors
    ///
    /// Returns the toolkit's message when it cannot capture the window.
    fn snapshot(&mut self) -> Result<Vec<u8>, String>;
    /// Where the primary window's root sits in [`Self::snapshot`]'s image, in points (see
    /// `Toolkit::snapshot_origin`); `None` when the toolkit does not say.
    fn snapshot_origin(&mut self) -> Option<Point>;
    /// The same capture with the window's own chrome (see `Toolkit::snapshot_window_chrome`).
    ///
    /// # Errors
    ///
    /// Returns the toolkit's message when it cannot capture the window.
    fn snapshot_chrome(&mut self) -> Result<Vec<u8>, String>;

    // --- raster images (docs/images.md) -------------------------------------------------
    // Request-shaped, like `present`: the answer arrives as `Event::ImageDecoded` /
    // `Event::ImageEncoded` and resolves the waiter in `crate::image`.

    /// Decode encoded bytes into a native image under `id` (see `Toolkit::decode_image`).
    fn decode_image(&mut self, req: u64, id: day_spec::BitmapId, bytes: &[u8]);
    /// What a decoded image is (see `Toolkit::image_info`).
    fn image_info(&mut self, id: day_spec::BitmapId) -> Option<day_spec::BitmapInfo>;
    /// An image's metadata beyond its pixels (see `Toolkit::image_properties`).
    fn image_properties(&mut self, id: day_spec::BitmapId) -> Option<day_spec::ImageProperties>;
    /// Encode a decoded image back to bytes (see `Toolkit::encode_image`).
    fn encode_image(&mut self, req: u64, id: day_spec::BitmapId, spec: &day_spec::EncodeSpec);
    /// Which formats this toolkit encodes (see `Toolkit::encode_formats`).
    fn image_encode_formats(&mut self) -> Vec<day_spec::ImageFormat>;
    /// Release a decoded image (see `Toolkit::release_image`).
    fn release_image(&mut self, id: day_spec::BitmapId);
    /// Render a canvas drawing into a bitmap under `id` (see `Toolkit::render_bitmap`); the
    /// answer arrives as `Event::BitmapRendered`.
    fn render_bitmap(
        &mut self,
        req: u64,
        id: day_spec::BitmapId,
        ops: &[day_spec::DrawOp],
        size: Size,
        scale: f64,
    );
    /// Render canvas drawings into a PDF (see `Toolkit::render_pdf`); the answer arrives as
    /// `Event::PdfRendered`.
    fn render_pdf(&mut self, req: u64, pages: &[day_spec::PdfPage], info: &day_spec::PdfInfo);
    /// Whether the toolkit can rasterize its own window at all (`Cap::Snapshot`).
    fn window_image_support(&mut self) -> day_spec::Support;
    /// The platform's font families (see `Toolkit::font_families`); cached by day-core.
    fn font_families(&mut self) -> Vec<day_spec::FontFamilyInfo>;
    /// Measure one line of canvas text (see `Toolkit::measure_text`).
    fn measure_text(
        &mut self,
        text: &str,
        size: f64,
        font: &day_spec::CanvasFont,
    ) -> Option<day_spec::TextMetrics>;
    /// Whether native transitions have settled (see `Toolkit::ui_idle`).
    fn ui_idle(&mut self) -> bool;
    fn root_node(&self) -> RNode;

    // --- secondary windows (docs/windows.md) -------------------------------------------

    /// Open a native window and adopt its content container as an additional boundary
    /// root. Inserts the root record, asks `Toolkit::open_window`, and answers per the
    /// toolkit's reply: `Open(root)` = live now (handle installed, window entry pushed),
    /// `Pending(root)` = native creation is in flight (the record is parked without a
    /// handle until [`Self::adopt_window_root`]), `Unsupported` = the placeholder was
    /// removed again; present the content as a cover instead.
    fn open_window_root(&mut self, options: &WindowOptions, kind: WindowKind) -> WindowRootReply;
    /// Complete a `Pending` open: adopt `raw` as the window's content container, install
    /// it on the parked root, and start laying out at `size`. `false` = the root is gone
    /// (closed before completion); the caller should drop the native window again.
    fn adopt_window_root(&mut self, root: RNode, raw: day_spec::RawHandle, size: Size) -> bool;
    /// Remove an (already childless) window root: bookkeeping + handle release + window
    /// entry removal. Never the primary. Idempotent; also valid for a parked Pending root.
    fn remove_window_root(&mut self, root: RNode);
    /// A secondary window's content size changed (its `WindowResized` handler).
    fn set_root_size(&mut self, root: RNode, s: Size);

    /// Ask the toolkit to size the window whose content root is `root` to `size`
    /// (`WindowOptions::size_to_fit`). Also updates Day's own layout size for that root, so the
    /// content is re-laid at the size the window actually became.
    fn fit_window(&mut self, root: RNode, size: Size);
    /// Register an extra layout root: a node that stays attached in the tree (native
    /// re-homing needs the parent link) but lays out independently at its own reported
    /// size: the cover-fallback surface (docs/windows.md). The primary root's `PassThrough`
    /// layout only descends into its first child, so a second top-level surface must drive
    /// its own layout entry. `set_root_size` resizes it; drop it before subtree removal.
    fn add_extra_layout_root(&mut self, node: RNode, size: Size);
    /// Unregister an extra layout root (the entry only; the node itself is removed by the
    /// ordinary `remove_subtree`).
    fn drop_extra_layout_root(&mut self, node: RNode);
    /// Ask the platform to close the window whose root is `root` (async; the platform
    /// confirms with `Event::WindowClosed`).
    fn close_native_window(&mut self, root: RNode);
    /// End the app: the last primary window has closed (docs/windows.md close policy).
    fn quit_app(&mut self);
    /// Bring the window whose root is `root` to front and make it key.
    fn focus_native_window(&mut self, root: RNode);
    /// Retitle the window whose root is `root`.
    fn set_native_window_title(&mut self, root: RNode, title: &str);
    /// Apply a property change to the window whose root is `root` (docs/windows.md "Window
    /// properties"). Ignored for a root with no native handle yet.
    fn apply_window(&mut self, root: RNode, change: &day_spec::WindowChange);
    /// Install the app's Dock menu (docs/menus.md).
    fn set_dock_menu(&mut self, items: &[day_spec::MenuItem]);
    /// Show the app's status items (docs/status-item.md).
    fn set_status_items(&mut self, items: &[day_spec::StatusItemSpec]);
    /// Show progress on the app's Dock or taskbar icon.
    fn set_app_progress(&mut self, progress: day_spec::AppProgress);
    /// Show or hide the macOS Dock icon.
    fn set_dock_visible(&mut self, visible: bool);
    /// Keep the process running when its last window closes (day-core decides when to quit).
    fn set_keep_running(&mut self, keep: bool);
    /// The outer frame of the window whose root is `root` (docs/windows.md).
    fn native_window_frame(&self, root: RNode) -> Option<day_spec::Rect>;
    /// The attached displays.
    fn monitors(&self) -> Vec<day_spec::Monitor>;
    /// Replace the app's run-time launcher shortcuts.
    fn set_launcher_shortcuts(&mut self, shortcuts: &[day_spec::LauncherShortcut]);
    /// Snapshot the window whose root is `root` (the primary answers `snapshot`).
    ///
    /// # Errors
    ///
    /// Returns a message when that window is gone or the toolkit cannot capture it.
    fn snapshot_of(&mut self, root: RNode) -> Result<Vec<u8>, String>;
    /// Stable layout defaults of the installed toolkit.
    fn metrics(&self) -> &'static day_spec::ToolkitMetrics;
    /// Toolkit capability probe (pieces pick presentation with it, e.g. `Cap::NavSplit`).
    fn capability(&self, cap: Cap) -> Support;
    /// Attach pull recognition to a mounted scroll view.
    fn attach_refresh(&mut self, node: RNode, host: NodeId);
    fn set_presented(&mut self, node: RNode, visible: bool);
    /// Does the running backend deliver this lifecycle phase (docs/lifecycle.md)?
    fn supports_lifecycle(&self, phase: day_spec::Lifecycle) -> bool;
    /// Present a native modal for request `req` (docs/dialogs.md).
    fn present(&mut self, req: u64, spec: &present::PresentSpec);
    /// Dismiss the modal for `req` (programmatic resolve while it is still up).
    fn dismiss(&mut self, req: u64);
    /// Open `url` in the platform's default handler (what the `link` piece calls).
    fn open_url(&mut self, url: &str);
    fn share_support(&self) -> Support;
    fn share(&mut self, spec: &day_spec::share::ShareSpec, anchor: Option<RNode>) -> bool;
    /// Read the system's current associations for `query` (see
    /// `Toolkit::application_handlers`).
    ///
    /// # Errors
    ///
    /// Returns `ApplicationError::Unsupported` where the backend has no association query, or
    /// the platform's own failure.
    fn application_handlers(
        &mut self,
        query: &day_spec::applications::HandlerQuery,
    ) -> Result<day_spec::applications::ApplicationHandlers, day_spec::applications::ApplicationError>;
    fn open_url_with_application(
        &mut self,
        url: &str,
        application: &str,
        completion: day_spec::applications::OpenApplicationCompletion,
    );

    /// Re-send the union of every mounted `defers_system_gestures` request (docs/cover.md).
    fn defer_system_gestures(&mut self, edges: day_spec::Edges);
    /// Re-send whether any mounted `status_bar_hidden` request asks to hide the status bar
    /// (docs/cover.md).
    fn set_status_bar_hidden(&mut self, hidden: bool);

    // Recycling list methods (docs/list.md, §10). Called by day-core's `ListSource` closures
    // (via `with_tree`) when the native list pulls rows; never nested inside another borrow.
    // (`len`/`token_at` read the piece's snapshot directly and don't need the tree.)
    fn install_list(&mut self, node: RNode, driver: crate::list::ListDriver);
    /// Decide whether row `key`'s cell must be built (returns a fresh anchor) or rebound.
    /// `header`: the row about to bind is a section header (docs/list.md "Sections"); a cell
    /// that held the other kind is rebuilt.
    fn list_prepare_cell(
        &mut self,
        node: RNode,
        key: usize,
        cell: RawHandle,
        kind: crate::list::CellKind,
        token: u64,
    ) -> crate::list::CellStep;
    /// Record a freshly built row (or section header) for a cell.
    fn list_store_cell(
        &mut self,
        node: RNode,
        key: usize,
        anchor: RNode,
        built: crate::list::BuiltRow,
        kind: crate::list::CellKind,
        token: u64,
    );
    /// Lay the row out inside its cell bounds (row content width × the `RowHeight`).
    fn list_layout_cell(&mut self, node: RNode, key: usize);
    /// Re-lay the row at the cell's actual width (the list's width is only the first
    /// approximation: a native row's chrome, `GtkListView`'s themed `row` node, makes the cell
    /// narrower, and a row laid at the list's width holds the whole list wider than its frame).
    fn list_layout_cell_width(&mut self, node: RNode, key: usize, width: f64);
    /// The height the cell's row was last laid at (`ListSource::cell_height`); 0 before its
    /// first layout.
    fn list_cell_height(&self, node: RNode, key: usize) -> f64;
    /// The physical-cell keys of every bound cell of the list at `node` (for a bulk re-layout
    /// after the list's own width changed).
    /// Active cells eligible for width-change layout; excludes cells parked by `recycle`.
    fn list_cell_keys(&self, node: RNode) -> Vec<usize>;
    /// A pooled cell left the visible row set (an emulated backend hides rows past a shrunk
    /// source instead of destroying them): clear the cell subtree's element ids so stale rows
    /// stop answering dayscript lookups. The cell itself stays pooled; the next bind re-ids it.
    fn list_recycle_cell(&mut self, node: RNode, key: usize);
    /// The host discarded cell `key` of list `node` for good: dispose the row built in it.
    fn list_release_cell(&mut self, node: RNode, key: usize);
    /// Cell `key` is the host's pinned header copy (`ListSource::bind_pinned`): park its ids, now
    /// and on every rebind, so lookups find the header row in the list.
    fn list_pin_cell(&mut self, node: RNode, key: usize);
    /// Apply a data change: the native host re-queries the source.
    fn list_reload(&mut self, node: RNode);
    fn list_splice(&mut self, node: RNode, deltas: Vec<day_spec::props::RowDelta>);
    /// Row deltas in the host's own rows (headers and supplementary rows counted), as
    /// [`crate::list_sync`] computes them.
    fn list_splice_rows(&mut self, node: RNode, deltas: Vec<day_spec::props::RowDelta>);
    /// The list's bound, displayed cells, for [`crate::list_refresh_rows`].
    fn list_live_cells(&self, node: RNode) -> Vec<crate::list::LiveCell>;
    fn set_undo_state(&mut self, state: &day_spec::UndoState);
    fn set_edit_state(&mut self, state: &day_spec::EditState);
    fn modifiers(&mut self) -> day_spec::Modifiers;
    /// How the toolkit delivers a gesture (`Toolkit::gesture_support`), before day-core's own
    /// derivation is counted; `crate::gesture::gesture_support` is the app-facing answer.
    fn gesture_support(&self, kind: day_spec::GestureKind) -> Support;
    /// The toolkit's opening answer for the input kind (`Toolkit::primary_pointer`).
    fn primary_pointer(&self) -> day_spec::PointerKind;
    /// Grow the area `node` takes pointer input in (`Decorate::hit_slop`, docs/shapes.md).
    fn set_hit_slop(&mut self, node: RNode, slop: day_spec::Insets);
    /// The hit slop last set on `node`, for probes and tests.
    fn hit_slop(&self, node: RNode) -> day_spec::Insets;
    /// Keep `node`'s drag to one axis (`Decorate::on_drag_along`, docs/shapes.md).
    fn set_drag_axis(&mut self, node: RNode, axis: Option<day_spec::DragAxis>);
    /// Enable or disable everything under `node` (`Decorate::enabled`, docs/forms.md).
    fn set_subtree_enabled(&mut self, node: RNode, enabled: bool);
    /// Whether `node` or an ancestor was disabled with [`TreeOps::set_subtree_enabled`].
    fn subtree_disabled(&self, node: RNode) -> bool;
    /// The drop target attached to `node`, for a scripted drag (`Decorate::drop_target`).
    fn drop_target(&self, node: RNode) -> Option<day_spec::transfer::Target>;
    /// The nearest node above `node` that enabled `kind`, or a gesture day-core recognizes from
    /// it (a double tap, press or long press from taps; a press, long press or touches from
    /// drags): where a tap or a drag goes on when the node that received it only watched it to
    /// derive a press.
    fn gesture_ancestor(&self, node: RNode, kind: day_spec::GestureKind) -> Option<RNode>;
    /// Where `node`'s origin sits in `ancestor`'s coordinates, from the last layout: the
    /// offset that moves a point from the one to the other when an event is passed on. `None`
    /// before both have been laid out, or when `ancestor` is not above `node`. A scroll between
    /// the two contributes its content position, not where it is scrolled to.
    fn offset_in(&self, node: RNode, ancestor: RNode) -> Option<Point>;
    /// Imperatively scroll the native list to item `row` (clamped), or to the end of its
    /// content for `None`; a no-op while the list is empty. `animated` yields to the
    /// reduce-motion setting.
    fn list_scroll(
        &mut self,
        node: RNode,
        row: Option<usize>,
        align: day_spec::RowAlign,
        animated: bool,
    );
    /// Programmatically sync the list's selected rows (empty = clear). The toolkit applies
    /// without re-emitting a selection event.
    fn list_set_selected(&mut self, node: RNode, rows: Vec<usize>);
    /// Enter or leave the list's native editing mode (`ListPatch::Editing`); a toolkit
    /// without one ignores it.
    fn list_set_editing(&mut self, node: RNode, on: bool);
    /// The list's driver, for the guard → commit path `list_try_reorder` runs outside the
    /// borrow (`None` when `node` hosts no list).
    fn list_driver(&mut self, node: RNode) -> Option<std::rc::Rc<crate::list::ListDriver>>;

    // Hierarchical tree methods (docs/tree.md): the list methods' shape, token-addressed. Called
    // by day-core's `TreeSource` closures (via `with_tree`) when the native tree pulls
    // rows; never nested inside another borrow.
    fn install_tree(&mut self, node: RNode, driver: crate::tree_driver::TreeDriver);
    /// Decide whether the cell for `key` must be built (fresh anchor) or rebound.
    fn tree_prepare_cell(
        &mut self,
        node: RNode,
        key: usize,
        cell: RawHandle,
    ) -> crate::tree_driver::TreeCellStep;
    /// Record a freshly built row for a cell.
    fn tree_store_cell(
        &mut self,
        node: RNode,
        key: usize,
        anchor: RNode,
        built: crate::tree_driver::TreeBuiltRow,
    );
    /// Lay the row out inside its cell bounds (row content width × the `RowHeight`).
    fn tree_layout_cell(&mut self, node: RNode, key: usize);
    /// Re-lay the row at the cell's actual width (indentation makes tree cells per-row wide).
    fn tree_layout_cell_width(&mut self, node: RNode, key: usize, width: f64);
    fn tree_layout_cell_size(&mut self, node: RNode, key: usize, size: Size);
    /// The height the cell's row was last laid at (`TreeSource::cell_height`); 0 before its
    /// first layout.
    fn tree_cell_height(&self, node: RNode, key: usize) -> f64;
    /// The cell went back to the host's reuse pool: clear the row subtree's element ids, so
    /// a collapsed-away row stops answering `find_by_id` (dayscript `assert_missing`) and a
    /// stale id can never hijack a lookup. The next bind re-sets the live row's id.
    fn tree_recycle_cell(&mut self, node: RNode, key: usize);
    /// Apply a data change: the native host re-queries the source (expansion and selection
    /// survive by token).
    fn tree_reload(&mut self, node: RNode);
    /// Programmatically disclose/collapse one row (no `TreeExpanded` echo).
    fn tree_set_expanded(&mut self, node: RNode, token: u64, expanded: bool);
    /// Programmatically sync the tree's selected rows (no selection-event echo).
    fn tree_set_selected(&mut self, node: RNode, tokens: Vec<u64>);
    /// Scroll this row into view, realizing it if needed (ancestors already expanded).
    fn tree_reveal(&mut self, node: RNode, token: u64);
    /// The tree's driver, for the guard → commit path `tree_try_move` runs outside the
    /// borrow (`None` when `node` hosts no tree).
    fn tree_driver(&mut self, node: RNode) -> Option<std::rc::Rc<crate::tree_driver::TreeDriver>>;
    /// Install native transfer behavior on a realized host.
    fn set_drag_source(&mut self, node: RNode, source: day_spec::transfer::Source);
    fn set_drop_target(&mut self, node: RNode, target: day_spec::transfer::Target);
    /// Install a summon-time context-menu provider on `node` (docs/menus.md).
    fn set_context_menu_fn(&mut self, node: RNode, f: day_spec::ContextMenuFn);
    /// Make the button `node` a pull-down menu button whose primary press opens the menu `f`
    /// builds (docs/menus.md "Menu buttons").
    fn set_button_menu(&mut self, node: RNode, f: day_spec::ContextMenuFn);
    /// The context menu the app gave `node` (or its nearest ancestor that has one), as a
    /// provider; what the dayscript `context_menu` step chooses from. Returned rather than
    /// called, because a provider is app code: it may select what it summons over and flush,
    /// which re-enters the tree, so the caller asks it once the tree borrow has ended.
    fn context_menu_of(&mut self, node: RNode) -> Option<day_spec::ContextMenuFn>;
}

impl<B: Toolkit> TreeOps for Tree<B> {
    fn set_presented(&mut self, node: RNode, visible: bool) {
        // Every native view directly under the node: a layout-only wrapper (a `.grow()` around
        // a composed pager's page) has none of its own, and its children may be several.
        let mut stack = vec![node];
        while let Some(cur) = stack.pop() {
            let Some(n) = self.nodes.get(cur) else {
                continue;
            };
            if let Some(handle) = n.handle.clone() {
                self.toolkit.set_presented(&handle, visible);
            } else {
                stack.extend(n.children.iter().copied());
            }
        }
    }

    fn attach_refresh(&mut self, node: RNode, host: NodeId) {
        if let Some(handle) = self.nodes.get(node).and_then(|n| n.handle.clone()) {
            self.toolkit.attach_refresh(&handle, host);
        }
    }

    fn metrics(&self) -> &'static day_spec::ToolkitMetrics {
        self.toolkit.metrics()
    }

    fn capability(&self, cap: Cap) -> Support {
        self.toolkit.capability(cap)
    }

    fn supports_lifecycle(&self, phase: day_spec::Lifecycle) -> bool {
        self.toolkit.supports_lifecycle(phase)
    }

    fn present(&mut self, req: u64, spec: &present::PresentSpec) {
        self.toolkit.present(req, spec);
    }

    fn dismiss(&mut self, req: u64) {
        self.toolkit.dismiss(req);
    }

    fn open_url(&mut self, url: &str) {
        self.toolkit.open_url(url);
    }
    fn share_support(&self) -> Support {
        self.toolkit.share_support()
    }
    fn share(&mut self, spec: &day_spec::share::ShareSpec, anchor: Option<RNode>) -> bool {
        let handle = anchor
            .and_then(|n| self.nodes.get(n))
            .and_then(|n| n.handle.clone());
        self.toolkit.share(spec, handle.as_ref())
    }

    fn application_handlers(
        &mut self,
        query: &day_spec::applications::HandlerQuery,
    ) -> Result<day_spec::applications::ApplicationHandlers, day_spec::applications::ApplicationError>
    {
        self.toolkit.application_handlers(query)
    }

    fn open_url_with_application(
        &mut self,
        url: &str,
        application: &str,
        completion: day_spec::applications::OpenApplicationCompletion,
    ) {
        self.toolkit
            .open_url_with_application(url, application, completion);
    }

    fn set_appearance(&mut self, dark: Option<bool>) {
        self.toolkit.set_appearance(dark);
    }

    fn set_app_badge(&mut self, badge: &day_spec::AppBadge) {
        self.toolkit.set_app_badge(badge);
    }

    fn defer_system_gestures(&mut self, edges: day_spec::Edges) {
        self.toolkit.defer_system_gestures(edges);
    }

    fn set_status_bar_hidden(&mut self, hidden: bool) {
        self.toolkit.set_status_bar_hidden(hidden);
    }

    fn create_node(
        &mut self,
        kind: PieceKind,
        props: &dyn Any,
        layout: Rc<dyn Layout>,
        flex: Flex,
        native: bool,
        is_boundary: bool,
        scope: Scope,
    ) -> RNode {
        let mut probe = NodeProbe {
            enabled: true,
            ..Default::default()
        };
        {
            use day_spec::props::*;
            if let Some(p) = props.downcast_ref::<LabelProps>() {
                probe.text.clone_from(&p.text);
                probe.font = Some(p.font);
            } else if let Some(p) = props.downcast_ref::<NavMenuProps>() {
                probe.selected = p.selected.map_or(-1, |i| i as i64);
                probe.value = probe.selected as f64;
            } else if let Some(p) = props.downcast_ref::<ButtonProps>() {
                probe.text.clone_from(&p.title);
                probe.enabled = p.enabled;
                // The selected state reads like a toggle's (`assert_on`).
                probe.flag = p.selected;
            } else if let Some(p) = props.downcast_ref::<ToggleProps>() {
                probe.flag = p.on;
                probe.enabled = p.enabled;
            } else if let Some(p) = props.downcast_ref::<SliderProps>() {
                probe.value = p.value;
                probe.enabled = p.enabled;
            } else if let Some(p) = props.downcast_ref::<TextFieldProps>() {
                probe.text.clone_from(&p.text);
                probe.enabled = p.enabled;
            } else if let Some(p) = props.downcast_ref::<ProgressProps>() {
                // `flag` marks indeterminate; `value` holds the determinate fraction.
                probe.flag = p.value.is_none();
                probe.value = p.value.unwrap_or(0.0);
            } else if let Some(p) = props.downcast_ref::<PickerProps>() {
                probe.selected = p.selected as i64;
                probe.value = p.selected as f64;
                // A picker's text is the option it shows: what `assert_text` should see
                // (the index is `assert_value`'s answer). Kept current by both patches below.
                probe.text = p.options.get(p.selected).cloned().unwrap_or_default();
                probe.options.clone_from(&p.options);
                probe.enabled = p.enabled;
            } else if let Some(p) = props.downcast_ref::<TextAreaProps>() {
                probe.text.clone_from(&p.text);
            }
        }
        let node = self.nodes.insert(NodeData {
            kind,
            handle: None,
            parent: RNode::null(),
            children: Vec::new(),
            layout,
            flex,
            scope,
            id: None,
            parked_id: None,
            id_alias: None,
            a11y: A11yProps::default(),
            cache: Vec::new(),
            baseline_cache: None,
            spacing_cache: std::cell::OnceCell::new(),
            probe,
            has_explicit_tooltip: false,
            needs_measure: true,
            needs_layout: true,
            last_native_frame: None,
            scroll_content: None,
            implicit_anim: None,
            tweaked: false,
            is_boundary,
        });
        if native {
            let h = self.toolkit.realize(kind, props, rnode_to_id(node));
            self.nodes[node].handle = Some(h);
        }
        node
    }

    fn attach(&mut self, parent: RNode, child: RNode) {
        let index = self.nodes.get(parent).map_or(0, |p| p.children.len());
        self.attach_impl(parent, child, index);
    }

    fn native_window_tabs(&self) -> bool {
        self.toolkit.native_window_tabs()
    }
    fn native_document_tabs(&self) -> bool {
        self.toolkit.native_document_tabs()
    }
    fn group_windows(&mut self, roots: &[RNode]) {
        let hosts = roots
            .iter()
            .filter_map(|r| self.nodes.get(*r)?.handle.clone())
            .collect::<Vec<_>>();
        self.toolkit.group_windows(&hosts);
    }
    fn window_tab_order(&self, root: RNode) -> Vec<day_spec::NodeId> {
        self.nodes
            .get(root)
            .and_then(|n| n.handle.as_ref())
            .map_or_default(|h| self.toolkit.window_tab_order(h))
    }
    fn reparent(&mut self, child: RNode, parent: RNode) -> bool {
        if !self.nodes.contains_key(child) || !self.nodes.contains_key(parent) {
            return false;
        }
        let old = self.nodes[child].parent;
        if old == parent {
            return true;
        }
        // Reject cycles and window roots: only content may migrate.
        if self.windows.iter().any(|w| w.root == child) {
            return false;
        }
        let mut up = parent;
        while let Some(n) = self.nodes.get(up) {
            if up == child {
                return false;
            }
            up = n.parent;
        }
        let ancestor = self.native_ancestor(old);
        let handle = self.nodes.get(ancestor).and_then(|n| n.handle.clone());
        let mut roots = Vec::new();
        if self.nodes[child].handle.is_some() {
            roots.push(child);
        } else {
            self.native_descendants(child, &mut roots);
        }
        if let Some(h) = handle {
            for r in roots {
                // roots contains only nodes with handles, collected above without mutation.
                self.toolkit
                    .remove(&h, self.nodes[r].handle.as_ref().unwrap());
            }
        }
        if let Some(p) = self.nodes.get_mut(old) {
            p.children.retain(|n| *n != child);
        }
        self.mark_needs_measure_impl(old);
        self.attach(parent, child);
        self.layout_dirty = true;
        true
    }

    fn attach_at(&mut self, parent: RNode, child: RNode, index: usize) {
        self.attach_impl(parent, child, index);
    }

    fn reorder_children(&mut self, parent: RNode, order: Vec<RNode>) {
        // Nothing moved, and the resync below is not free. `each` re-runs its diff whenever the
        // source closure's tracked reads wake it, which is far more often than the order changes:
        // a projection that reads its store coarsely re-runs for every keystroke in a field that
        // store also feeds. Re-inserting every native descendant on each of those is churn on the
        // backends that can re-parent cheaply, and on the ones whose `move_child` detaches first
        // (android, arkui) it also drops the keyboard focus of a text field inside the subtree
        // (docs/focus.md): the field a user was typing into loses focus per character.
        if self.nodes.get(parent).is_some_and(|p| p.children == order) {
            return;
        }
        if let Some(p) = self.nodes.get_mut(parent) {
            p.children = order;
        }
        // Full native resync of the nearest native ancestor: rebuild in-order positions.
        let ancestor = self.native_ancestor(parent);
        let anc_handle = self.nodes[ancestor]
            .handle
            .clone()
            .expect("native ancestor");
        let mut desired = Vec::new();
        self.native_descendants(ancestor, &mut desired);
        for (i, r) in desired.iter().enumerate() {
            let h = self.nodes[*r].handle.clone().unwrap();
            self.toolkit.move_child(&anc_handle, &h, i);
        }
        self.mark_needs_measure_impl(parent);
    }

    fn remove_subtree(&mut self, node: RNode) {
        // Window roots have no native parent to detach from; they go through
        // `remove_window_root` (docs/windows.md), never here.
        debug_assert!(
            !self.windows.iter().any(|w| w.root == node),
            "remove_subtree called with a window root"
        );
        self.remove_subtree_impl(node);
    }

    fn on_event(&mut self, node: RNode, h: EventHandler) {
        self.handlers.entry(node).or_default().push(h);
    }

    fn handlers_for(&self, node: RNode) -> Vec<EventHandler> {
        self.handlers.get(&node).cloned().unwrap_or_default()
    }
    fn animate_reflow(&mut self, node: RNode, from: Rect, to: Rect, ms: u32) -> bool {
        if let Some(handle) = self.nodes.get(node).and_then(|n| n.handle.as_ref()) {
            return self.toolkit.animate_reflow(handle, from, to, ms);
        }
        // Only a single native subtree can move as one composited unit.
        let mut roots = Vec::new();
        self.native_descendants(node, &mut roots);
        if let [root] = roots.as_slice()
            && let Some(handle) = self.nodes[*root].handle.as_ref()
        {
            return self.toolkit.animate_reflow(handle, from, to, ms);
        }
        false
    }
    fn native_view_of(&self, node: RNode) -> Option<RNode> {
        let mut cur = node;
        for _ in 0..16 {
            let n = self.nodes.get(cur)?;
            if n.handle.is_some() {
                return Some(cur);
            }
            match n.children.as_slice() {
                [only] => cur = *only,
                _ => return None,
            }
        }
        None
    }
    fn gesture_target(&self, node: RNode, kind: day_spec::GestureKind) -> Option<RNode> {
        let has = |n: RNode| self.gestures.get(&n).is_some_and(|k| k.contains(&kind));
        if has(node) {
            return Some(node);
        }
        // Climb the element's own wrappers, native ones included. An element nested in another
        // (`.any()` and more modifiers) extends the span to the enclosing element's outer node.
        let mut cur = node;
        let mut bound = self.element_outer.get(&node).copied();
        while let Some(outer) = bound {
            if cur == outer {
                bound = self.element_outer.get(&outer).copied();
                continue;
            }
            let Some(parent) = self.nodes.get(cur).map(|n| n.parent) else {
                break;
            };
            if parent == cur || !self.nodes.contains_key(parent) {
                break;
            }
            cur = parent;
            if has(cur) {
                return Some(cur);
            }
        }
        self.wrappers_above(cur).into_iter().find(|w| has(*w))
    }

    fn set_element_target(&mut self, outer: RNode, target: RNode) {
        if outer != target {
            self.element_targets.insert(outer, target);
            self.set_element_outer(target, outer);
        }
    }

    fn separator_anchor(&mut self, target: RNode) {
        let mut ancestor = target;
        let mut row = target;
        while let Some(node) = self.nodes.get(ancestor) {
            if node.kind == kinds::LIST_CELL {
                self.separator_targets.insert(ancestor, target);
                break;
            }
            if node.flex.form_section {
                self.separator_targets.insert(row, target);
                break;
            }
            // A form places the children of each/when directly as rows.
            if !node.flex.is_group {
                row = ancestor;
            }
            ancestor = node.parent;
        }
    }

    fn style_list_cell(&mut self, anchor: RNode, navigate: bool, color: Option<day_spec::Ink>) {
        if let Some(h) = self.nodes.get(anchor).and_then(|n| n.handle.as_ref()) {
            self.toolkit.style_list_cell(h, navigate, color);
        }
    }

    fn element_target(&self, node: RNode) -> RNode {
        self.element_targets
            .get(&node)
            .copied()
            .filter(|n| self.nodes.contains_key(*n))
            .unwrap_or(node)
    }

    fn set_element_outer(&mut self, inner: RNode, outer: RNode) {
        if inner != outer {
            self.element_outer.insert(inner, outer);
        }
    }

    fn wrappers_above(&self, node: RNode) -> Vec<RNode> {
        let mut out = Vec::new();
        let mut cur = node;
        for _ in 0..16 {
            let Some(parent) = self.nodes.get(cur).map(|n| n.parent) else {
                break;
            };
            match self.nodes.get(parent) {
                Some(p) if p.handle.is_none() && p.children.len() == 1 && parent != cur => {
                    out.push(parent);
                    cur = parent;
                }
                _ => break,
            }
        }
        out
    }
    fn node_exists(&self, node: RNode) -> bool {
        self.nodes.contains_key(node)
    }
    fn system_color(&mut self, role: day_spec::SystemColor) -> day_spec::Color {
        self.toolkit.system_color(role)
    }

    fn dark_mode(&mut self) -> bool {
        self.toolkit.dark_mode()
    }
    fn reduce_motion(&mut self) -> bool {
        self.toolkit.reduce_motion()
    }

    fn mounted_id_families(&self) -> Vec<String> {
        self.mounted_id_families.iter().cloned().collect()
    }
    fn set_id_alias(&mut self, node: RNode, alias: String) {
        if let Some(n) = self.nodes.get_mut(node) {
            self.mounted_id_families
                .insert(crate::element_id::family_of(&alias).to_owned());
            n.id_alias = Some(alias);
        }
    }
    fn set_id(&mut self, node: RNode, id: String) {
        if self.nodes.contains_key(node) {
            self.mounted_id_families
                .insert(crate::element_id::family_of(&id).to_owned());
        }
        if let Some(n) = self.nodes.get_mut(node) {
            n.id = Some(id.clone());
            n.a11y.merge(&A11yProps {
                identifier: Some(id),
                ..Default::default()
            });
            if let Some(h) = n.handle.clone() {
                self.toolkit.set_a11y(&h, &n.a11y);
                if let Some(help) = n.explicit_tooltip() {
                    self.toolkit.set_tooltip(&h, help);
                }
            }
        }
    }

    fn set_whole_row(&mut self, node: RNode) {
        self.nodes[node].flex.whole_row = true;
    }

    fn forward_whole_row(&mut self, wrapper: RNode, inner: RNode) {
        let whole = self.nodes.get(inner).is_some_and(|n| n.flex.whole_row);
        if let Some(n) = self.nodes.get_mut(wrapper) {
            n.flex.whole_row = whole;
        }
    }

    fn set_grid_facts(&mut self, node: RNode, facts: GridFacts) {
        if let Some(n) = self.nodes.get_mut(node) {
            let g = &mut n.flex.grid;
            if facts.is_row {
                g.is_row = true;
            }
            if facts.row_valign.is_some() {
                g.row_valign = facts.row_valign;
            }
            if facts.col_span != 0 {
                g.col_span = facts.col_span;
            }
            if facts.align.is_some() {
                g.align = facts.align;
            }
        }
    }

    fn announce(&mut self, text: &str, urgent: bool) {
        self.toolkit.announce(text, urgent);
    }

    fn set_tooltip(&mut self, node: RNode, text: &str) {
        if let Some((h, n)) = self.native_under(node) {
            self.toolkit.set_tooltip(&h, text);
            self.nodes[n].has_explicit_tooltip = true;
            self.nodes[n].probe.tooltip = (!text.is_empty()).then(|| text.to_owned());
        }
    }

    fn needs_touch_tooltip(&self) -> bool {
        self.toolkit.needs_touch_tooltip()
    }

    fn open_popover(&mut self, anchor: RNode, content: RNode) -> bool {
        let Some((a, _)) = self.native_under(anchor) else {
            return false;
        };
        let Some(panel) = self.nodes.get(content).and_then(|n| n.handle.clone()) else {
            return false;
        };
        if self.popovers.contains_key(&anchor) {
            return false;
        }
        let size = self.measure_popover(anchor, content);
        if !self
            .toolkit
            .open_popover(&a, &panel, size, rnode_to_id(content))
        {
            return false;
        }
        self.popovers.insert(anchor, content);
        self.windows.push(WindowEntry {
            root: content,
            size,
            popover_anchor: Some(anchor),
        });
        self.layout_dirty = true;
        crate::layout::place_node(self, content, Rect::from_size(size), Point::ZERO, true);
        true
    }

    fn close_popover(&mut self, anchor: RNode, content: RNode) {
        if self.popovers.get(&anchor) == Some(&content) {
            self.popovers.remove(&anchor);
            self.drop_extra_layout_root(content);
            if let Some(h) = self.nodes.get(content).and_then(|n| n.handle.clone()) {
                self.toolkit.close_popover(&h);
            }
        }
        if self.nodes.contains_key(content) {
            self.remove_subtree_impl(content);
        }
    }

    fn show_toast(&mut self, root: RNode, text: &str) {
        if let Some((host, _)) = self.native_under(root) {
            self.toolkit.show_toast(&host, text);
        }
    }

    fn set_a11y(&mut self, node: RNode, a11y: A11yProps) {
        // An `.a11y()` written after `.frame()`/`.padding()`/`.grow()` arrives on the
        // layout-only wrapper those build, which has no view to carry it: the annotation
        // belongs to the view the single-child wrappers lead down to (§13).
        let node = if let Some(view) = self.native_view_of(node) {
            view
        } else {
            if self
                .nodes
                .get(node)
                .is_some_and(|n| n.a11y == A11yProps::default())
            {
                log::warn!(
                    "an accessibility annotation landed on a layout-only node with no single \
                     native view below it (a grid row, an overlay, an empty slot), so no \
                     screen reader sees it; annotate the piece itself (docs/accessibility.md)"
                );
            }
            node
        };
        if let Some(n) = self.nodes.get_mut(node) {
            // Merge onto whatever's already recorded (piece default role, an earlier `.a11y`/`.id`)
            // and re-apply the full picture; backends set each present field idempotently (§13).
            n.a11y.merge(&a11y);
            // A canvas has no text of its own: what it tells a screen reader (its value, else
            // its label) is its text, so `assert_text` reads a drawn readout the way it reads
            // a label.
            if n.kind == kinds::CANVAS
                && let Some(text) = n.a11y.value.clone().or_else(|| n.a11y.label.clone())
            {
                n.probe.text = text;
            }
            if let Some(h) = n.handle.clone() {
                self.toolkit.set_a11y(&h, &n.a11y);
            }
        }
    }

    fn enable_gesture(&mut self, node: RNode, kind: day_spec::GestureKind) {
        use day_spec::GestureKind as K;
        let kinds = self.gestures.entry(node).or_default();
        if !kinds.contains(&kind) {
            kinds.push(kind);
        }
        // A gesture the backend has no recognizer for is derived from the tap and drag events
        // (crate::gesture): attach those instead, and never ask for the missing one.
        let native = |t: &B, k: K| t.gesture_support(k) != Support::Unsupported;
        let derived = !native(&self.toolkit, kind);
        crate::gesture::note_enabled(rnode_to_id(node), kind, derived);
        let attach: &[K] = match kind {
            _ if !derived => &[kind],
            K::DoubleTap => &[K::Tap],
            K::LongPress if native(&self.toolkit, K::Press) => &[K::Press],
            K::Press | K::LongPress => &[K::Drag, K::Tap],
            K::Touches => &[K::Drag],
            _ => &[],
        };
        // `.on_tap`/`.on_drag` often land on a layout-only wrapper (`.frame()`, `.padding()`,
        // `.grow(Dimension::Both)` produce one) that has no native view to carry a recognizer. Descend
        // through single-child layout-only nodes to the nearest native descendant and attach
        // there, but deliver events against the original node, where the modifier registered
        // its handler.
        let Some((h, view)) = self.native_under(node) else {
            log::warn!(
                "enable_gesture({kind:?}) found no native view under the target node — \
                 the gesture will not fire natively (attach it to a piece with a native handle)"
            );
            return;
        };
        if kind == K::Tap
            && let Some(n) = self.nodes.get(view)
            && n.kind == kinds::BUTTON
        {
            log::warn!(
                "tap gesture attached to native button {:?} (id: {:?}): \
                 use .action(...) instead of .on_tap(...) or .on_tap_at(...). \
                 A separate gesture recognizer can delay pressed feedback and \
                 bypass native keyboard, accessibility, and disabled behavior",
                rnode_to_id(view),
                n.id,
            );
        }
        for k in attach {
            self.toolkit.enable_gesture(&h, rnode_to_id(node), *k);
        }
    }

    fn focus_node(&mut self, node: RNode, focused: bool) {
        // The wrapper-descent `set_focusable` makes: an id (and so a `focus:` step) often lands
        // on a layout-only wrapper (`.frame`, `.padding`), and focusing it did nothing at all.
        let mut cur = node;
        for _ in 0..16 {
            let Some(n) = self.nodes.get(cur) else { return };
            if let Some(h) = n.handle.clone() {
                self.toolkit.focus(&h, rnode_to_id(node), focused);
                return;
            }
            match n.children.as_slice() {
                [only] => cur = *only,
                _ => return,
            }
        }
    }

    fn set_focusable(&mut self, node: RNode, focusable: bool) {
        // Same wrapper-descent as `enable_gesture`: `.focusable()` often lands on a
        // layout-only wrapper; the duty needs the nearest native view, events keep the
        // original node.
        let mut cur = node;
        for _ in 0..16 {
            let Some(n) = self.nodes.get(cur) else { return };
            if let Some(h) = n.handle.clone() {
                self.toolkit.set_focusable(&h, rnode_to_id(node), focusable);
                return;
            }
            match n.children.as_slice() {
                [only] => cur = *only,
                _ => break,
            }
        }
        log::warn!(
            "set_focusable found no native view under the target node — \
             the piece will not join the focus order"
        );
    }

    fn set_probe_focused(&mut self, node: RNode, focused: bool) {
        if let Some(n) = self.nodes.get_mut(node) {
            n.probe.focused = focused;
        }
        // The layout-only wrappers directly above a native view are the same element: an id
        // (`.frame(..).id(..)`) and a modifier often sit on one, while the toolkit reports
        // focus on the view itself. Mirror the state up through them, the inverse of the
        // descent `set_focusable` and `focus_node` make.
        for w in self.wrappers_above(node) {
            if let Some(p) = self.nodes.get_mut(w) {
                p.probe.focused = focused;
            }
        }
        // And down through the single-child layout-only chain to the native view: the
        // toolkit reports focus against the node that enabled it (a `.focusable()` or
        // `.focused(..)` wrapper), while `.id` names the piece's own node below it
        // (docs/api-style.md "Modifier classes"), which is what a dayscript `assert_focused`
        // resolves. Both are the same element.
        let mut cur = node;
        for _ in 0..16 {
            let Some(n) = self.nodes.get(cur) else { break };
            if n.handle.is_some() && cur != node {
                if let Some(p) = self.nodes.get_mut(cur) {
                    p.probe.focused = focused;
                }
                break;
            }
            let next = match n.children.as_slice() {
                [only] => *only,
                _ => break,
            };
            if let Some(p) = self.nodes.get_mut(next) {
                p.probe.focused = focused;
            }
            cur = next;
        }
        // Remember which node has it, beyond the per-node flag: keys follow focus
        // (docs/menus.md), so dayscript's `key:` step needs the same answer the platform gives.
        // A loss only clears the record if this node is still the one holding it; gains land
        // before losses in the pump, so a hand-off has already named the new owner.
        FOCUSED.with(|f| match focused {
            true => f.set(Some(node)),
            false if f.get() == Some(node) => f.set(None),
            false => {}
        });
    }

    fn set_probe_selected(&mut self, node: RNode, selected: Option<usize>) {
        if let Some(n) = self.nodes.get_mut(node) {
            // Both fields, as a picker does: `assert_value` reads `value` for a number and
            // `assert_selected` reads `selected`, and a nav host answers either.
            n.probe.selected = selected.map_or(-1, |i| i as i64);
            n.probe.value = n.probe.selected as f64;
        }
    }

    fn set_probe_value(&mut self, node: RNode, value: f64, text: String) {
        if let Some(n) = self.nodes.get_mut(node) {
            n.probe.value = value;
            n.probe.text = text;
        }
    }

    fn set_app_menu(&mut self, items: Vec<day_spec::MenuItem>) {
        collect_menu_families(&items, &mut self.mounted_id_families);
        self.toolkit.set_app_menu(&items);
    }

    fn edit_window_toolbar(&mut self, root: RNode, ops: Vec<day_spec::ToolbarOp>) -> bool {
        let Some(h) = self.nodes.get(root).and_then(|n| n.handle.clone()) else {
            return false;
        };
        for op in &ops {
            if let day_spec::ToolbarOp::Insert { item, .. } = op {
                self.mounted_id_families
                    .insert(crate::element_id::family_of(&item.id).to_owned());
            }
        }
        self.toolkit.edit_toolbar(&h, &ops)
    }

    fn patch_window_toolbar(&mut self, root: RNode, patch: day_spec::ToolbarPatch) -> bool {
        let Some(h) = self.nodes.get(root).and_then(|n| n.handle.clone()) else {
            return false;
        };
        self.toolkit.update_toolbar(&h, &patch);
        true
    }

    fn set_context_menu(&mut self, node: RNode, items: Vec<day_spec::MenuItem>) {
        // The modifier often sits on a handle-less layout wrapper (`.padding`/`.frame` build
        // those): the native affordance needs a real view, so fall through to the first
        // native root under the node. Silently dropping the menu here is what made
        // `label(..).padding(..).context_menu(..)` dead on every backend.
        let target = if self.nodes.get(node).is_some_and(|n| n.handle.is_some()) {
            Some(node)
        } else {
            let mut roots = Vec::new();
            self.native_descendants(node, &mut roots);
            roots.first().copied()
        };
        let Some(t) = target else {
            log::warn!("context_menu on a subtree with no native view — menu dropped");
            return;
        };
        collect_menu_families(&items, &mut self.mounted_id_families);
        let model = ContextMenuModel::Items(items.clone());
        self.context_menus.insert(node, model.clone());
        self.context_menus.insert(t, model);
        if let Some(h) = self.nodes.get(t).and_then(|n| n.handle.clone()) {
            self.toolkit.set_context_menu(&h, rnode_to_id(t), &items);
        }
    }

    fn scroll_anchors(&self, node: RNode) -> Vec<(String, f64)> {
        // A frame is relative to the nearest native ancestor. Layout-only wrappers
        // already include their ancestors' translation (as in scroll_reveal).
        fn visit<B: Toolkit>(
            tree: &Tree<B>,
            node: RNode,
            origin: f64,
            out: &mut Vec<(String, f64)>,
        ) {
            let Some(parent) = tree.nodes.get(node) else {
                return;
            };
            for &child in &parent.children {
                let Some(n) = tree.nodes.get(child) else {
                    continue;
                };
                let Some(frame) = n.last_native_frame else {
                    continue;
                };
                let y = origin + frame.origin.y;
                if let Some(id) = &n.id {
                    out.push((id.clone(), y));
                } else if n.kind != kinds::SCROLL && n.kind != kinds::LIST {
                    visit(
                        tree,
                        child,
                        if n.handle.is_some() { y } else { origin },
                        out,
                    );
                }
            }
        }
        let mut out = Vec::new();
        visit(self, node, 0., &mut out);
        out
    }

    fn scroll_extents(&self, node: RNode) -> Option<(Size, Size)> {
        let n = self.nodes.get(node)?;
        Some((n.last_native_frame?.size, n.scroll_content?))
    }

    fn scroll_to_target(&mut self, node: RNode, target: &ScrollTarget, animated: bool) -> bool {
        // `Id` routes through reveal: the element names the scroll implicitly.
        if let ScrollTarget::Id(id) = target {
            let Some(el) = self.find_by_id(id) else {
                return false;
            };
            return self.scroll_reveal(el, animated);
        }
        let Some(n) = self.nodes.get(node) else {
            return false;
        };
        if n.kind == kinds::NAV_MENU {
            return match (n.handle.clone(), target) {
                (Some(h), ScrollTarget::Top | ScrollTarget::Bottom) => self
                    .toolkit
                    .nav_scroll_to_edge(&h, matches!(target, ScrollTarget::Bottom)),
                _ => false,
            };
        }
        // A native list scrolls by rows, through its own duty (docs/list.md "Programmatic
        // scrolling"): the first display row (a header above the items included) for the top,
        // the end of the content for the bottom. It has no horizontal extremes or offsets.
        if n.kind == kinds::LIST
            && let Some(state) = self.lists.get(&node)
        {
            let rows = match state.sections.as_ref() {
                Some(map) => map.len(),
                None => (state.driver.len)(),
            };
            if rows == 0 {
                // Nothing to scroll: the list is already at both ends.
                return matches!(target, ScrollTarget::Top | ScrollTarget::Bottom);
            }
            return match target {
                ScrollTarget::Top => {
                    self.list_scroll_display(node, Some(0), day_spec::RowAlign::Start, animated);
                    true
                }
                ScrollTarget::Bottom => {
                    self.list_scroll_display(node, None, day_spec::RowAlign::Nearest, animated);
                    true
                }
                _ => false,
            };
        }
        if n.kind != kinds::SCROLL {
            return false;
        }
        let Some(h) = n.handle.clone() else {
            return false;
        };
        let viewport = n.last_native_frame.map_or(Size::ZERO, |f| f.size);
        let content = n.scroll_content.unwrap_or(viewport);
        // Compose a content-space rect whose minimal reveal lands on the target
        // (`Toolkit::scroll_to` is scrollRectToVisible semantics on every backend).
        // Content space is physical: an RTL layout mirrors the content, so its leading edge
        // is the right one.
        let rtl = self.direction_of(node) == day_spec::LayoutDirection::Rtl;
        let left = Rect::new(0.0, 0.0, 1.0, 1.0);
        let right = Rect::new((content.width - 1.0).max(0.0), 0.0, 1.0, 1.0);
        let rect = match target {
            ScrollTarget::Top => left,
            ScrollTarget::Leading => {
                if rtl {
                    right
                } else {
                    left
                }
            }
            ScrollTarget::Trailing => {
                if rtl {
                    left
                } else {
                    right
                }
            }
            ScrollTarget::Bottom => Rect::new(0.0, (content.height - 1.0).max(0.0), 1.0, 1.0),
            // A viewport-sized rect: minimal reveal pins the viewport origin to the point
            // (exactly, when the point is within the scrollable range).
            ScrollTarget::Offset(p) => Rect::new(p.x, p.y, viewport.width, viewport.height),
            ScrollTarget::Id(_) => unreachable!("routed to scroll_reveal above"),
        };
        self.toolkit
            .scroll_to(&h, rect, animated && !crate::reduce_motion_now());
        true
    }

    fn scroll_reveal(&mut self, node: RNode, animated: bool) -> bool {
        // The element's frame is relative to its nearest REALIZED native ancestor (§7);
        // accumulate native origins up to (not including) the enclosing scroll, which puts
        // the rect in the scroll's content space, which is what Toolkit::scroll_to expects.
        let Some(mut rect) = self.nodes.get(node).and_then(|n| n.last_native_frame) else {
            return false;
        };
        let mut anc = match self.nodes.get(node) {
            Some(n) => n.parent,
            None => return false,
        };
        let mut below = node;
        loop {
            let Some(a) = self.nodes.get(anc) else {
                // Walked off the top of a subtree. A recycling list's row is one: its cell
                // anchor has no parent, and the list scrolls it into view by its row.
                return self.reveal_list_row(below, animated);
            };
            if a.kind == kinds::SCROLL {
                let Some(h) = a.handle.clone() else {
                    return false;
                };
                self.toolkit
                    .scroll_to(&h, rect, animated && !crate::reduce_motion_now());
                return true;
            }
            if a.handle.is_some()
                && let Some(f) = a.last_native_frame
            {
                rect.origin.x += f.origin.x;
                rect.origin.y += f.origin.y;
            }
            below = anc;
            anc = a.parent;
        }
    }

    fn patch(&mut self, node: RNode, patch: Box<dyn Any>, affects_size: bool) {
        {
            use day_spec::props::*;
            if let Some(n) = self.nodes.get_mut(node) {
                if let Some(p) = patch.downcast_ref::<LabelPatch>() {
                    // Both text-carrying variants: a `.markdown()` label re-parses through
                    // `Runs`, and a probe that only tracked `Text` would report the string the
                    // label was born with forever (docs/text-runs.md).
                    match p {
                        LabelPatch::Text(t) | LabelPatch::Runs(t, _) => {
                            n.probe.text.clone_from(t);
                        }
                        LabelPatch::Font(font) => n.probe.font = Some(*font),
                        LabelPatch::Color(_) | LabelPatch::Paragraph(_) => {}
                    }
                } else if let Some(p) = patch.downcast_ref::<ButtonPatch>() {
                    match p {
                        ButtonPatch::Title(t) => n.probe.text.clone_from(t),
                        ButtonPatch::Content(c) => n.probe.text.clone_from(&c.title),
                        ButtonPatch::Enabled(e) => n.probe.enabled = *e,
                        ButtonPatch::Selected(on) => n.probe.flag = *on,
                        // The style is a look, not something a probe asserts on.
                        ButtonPatch::Style(_) => {}
                    }
                } else if let Some(p) = patch.downcast_ref::<TogglePatch>() {
                    match p {
                        TogglePatch::On(v) => n.probe.flag = *v,
                        TogglePatch::Enabled(e) => n.probe.enabled = *e,
                    }
                } else if let Some(p) = patch.downcast_ref::<SliderPatch>() {
                    match p {
                        SliderPatch::Value(v) => n.probe.value = *v,
                        SliderPatch::Enabled(e) => n.probe.enabled = *e,
                    }
                } else if let Some(p) = patch.downcast_ref::<PickerPatch>() {
                    match p {
                        PickerPatch::Selected(i) => {
                            n.probe.selected = *i as i64;
                            n.probe.value = *i as f64;
                        }
                        PickerPatch::Options(opts) => n.probe.options.clone_from(opts),
                        PickerPatch::Enabled(e) => n.probe.enabled = *e,
                    }
                    let i = n.probe.selected.max(0) as usize;
                    n.probe.text = n.probe.options.get(i).cloned().unwrap_or_default();
                } else if let Some(TextAreaPatch::SetText(t)) =
                    patch.downcast_ref::<TextAreaPatch>()
                {
                    n.probe.text.clone_from(t);
                } else if let Some(ProgressPatch::Value(v)) = patch.downcast_ref::<ProgressPatch>()
                {
                    n.probe.flag = v.is_none();
                    n.probe.value = v.unwrap_or(0.0);
                } else if let Some(p) = patch.downcast_ref::<TextFieldPatch>() {
                    match p {
                        TextFieldPatch::Text { text, .. } => n.probe.text.clone_from(text),
                        TextFieldPatch::Enabled(e) => n.probe.enabled = *e,
                        _ => {}
                    }
                } else if let Some(NavMenuPatch::Selected(sel)) =
                    patch.downcast_ref::<NavMenuPatch>()
                {
                    n.probe.selected = sel.map_or(-1, |i| i as i64);
                    n.probe.value = n.probe.selected as f64;
                }
            }
        }
        let Some(n) = self.nodes.get(node) else {
            return;
        };
        let kind = n.kind;
        if let Some(h) = n.handle.clone() {
            let anim = self.resolve_anim(node);
            // A control enabling itself inside a disabled group stays disabled until the
            // group is enabled; its own wish is kept in the probe for that moment.
            let patch = if is_enable_patch(patch.as_ref()) && self.subtree_disabled(node) {
                enabled_patch(kind, false).unwrap_or(patch)
            } else {
                patch
            };
            self.toolkit.update(&h, kind, patch.as_ref(), anim.as_ref());
            // Native buttons refresh their implicit icon-only hint when their content changes.
            // An explicit Day tooltip takes precedence; other widget updates leave it alone.
            if kind == kinds::BUTTON
                && let Some(help) = self.nodes[node].explicit_tooltip()
            {
                self.toolkit.set_tooltip(&h, help);
            }
        }
        if affects_size {
            self.mark_needs_measure_impl(node);
        }
    }

    fn set_implicit_anim(&mut self, node: RNode, anim: Option<day_spec::AnimSpec>) {
        let had = self
            .nodes
            .get(node)
            .is_some_and(|n| n.implicit_anim.is_some());
        if let Some(n) = self.nodes.get_mut(node) {
            n.implicit_anim = anim;
        } else {
            return;
        }
        match (had, anim.is_some()) {
            (false, true) => self.implicit_anim_count += 1,
            (true, false) => self.implicit_anim_count = self.implicit_anim_count.saturating_sub(1),
            _ => {}
        }
    }

    fn set_node_opacity(&mut self, node: RNode, opacity: f64) {
        let Some(h) = self.nodes.get(node).and_then(|n| n.handle.clone()) else {
            return;
        };
        let anim = self.resolve_anim(node);
        self.toolkit.set_opacity(&h, opacity, anim.as_ref());
    }

    fn set_node_transform(&mut self, node: RNode, t: day_spec::Transform) {
        let Some(n) = self.nodes.get(node) else {
            return;
        };
        let Some(h) = n.handle.clone() else {
            return;
        };
        // The node's laid-out size, passed so backends resolve the transform's anchor to a pixel
        // pivot without querying the (possibly not-yet-allocated) native widget (§8.4).
        let size = n.last_native_frame.map_or(Size::ZERO, |f| f.size);
        let anim = self.resolve_anim(node);
        self.toolkit.set_transform(&h, t, size, anim.as_ref());
    }

    fn set_node_selectable(&mut self, node: RNode, selectable: bool) {
        let Some(h) = self.nodes.get(node).and_then(|n| n.handle.clone()) else {
            return;
        };
        // A toolkit may have to rebuild the widget as a selection-capable class (UIKit's
        // label → read-only text view); adopt the replacement so patches and layout follow it.
        if let Some(new) = self.toolkit.set_selectable(&h, selectable)
            && let Some(n) = self.nodes.get_mut(node)
        {
            if n.tweaked {
                log::warn!(
                    "`.selectable()` rebuilt this widget as a different native class, \
                     discarding an earlier tweak's changes — apply `.selectable()` BEFORE the \
                     tweak so it runs against the widget that ships (docs/tweaks.md)."
                );
            }
            if let Some(help) = n.explicit_tooltip() {
                self.toolkit.set_tooltip(&new, help);
            }
            n.handle = Some(new);
        }
    }

    fn set_node_direction(&mut self, node: RNode, direction: Option<day_spec::LayoutDirection>) {
        if !self.nodes.contains_key(node) {
            return;
        }
        let changed = match direction {
            Some(dir) => self.directions.insert(node, dir) != Some(dir),
            None => self.directions.remove(&node).is_some(),
        };
        if !changed {
            return;
        }
        // Tell the widgets that exist now; the place pass tells the ones built later.
        let mut stack = vec![node];
        while let Some(n) = stack.pop() {
            let dir = self.direction_of(n);
            self.tell_direction(n, dir);
            if let Some(data) = self.nodes.get(n) {
                stack.extend(data.children.iter().copied());
            }
            if let Some(list) = self.lists.get(&n) {
                stack.extend(list.cells.values().map(|c| c.anchor));
            }
            if let Some(tree) = self.trees.get(&n) {
                stack.extend(tree.cells.values().map(|c| c.anchor));
            }
        }
        self.mark_needs_measure_impl(node);
        self.layout_dirty = true;
    }

    fn node_direction(&self, node: RNode) -> day_spec::LayoutDirection {
        self.direction_of(node)
    }

    fn text_scale(&mut self, style: day_spec::Font) -> f64 {
        let scale = self.toolkit.text_scale(style);
        if scale.is_finite() && scale > 0.0 {
            scale
        } else {
            1.0
        }
    }

    fn set_node_input_traits(&mut self, node: RNode, traits: &day_spec::InputTraits) {
        let Some(h) = self.nodes.get(node).and_then(|n| n.handle.clone()) else {
            return;
        };
        // A toolkit whose secure field is its own class rebuilds the widget (AppKit, WinUI);
        // adopt the replacement so patches, layout and focus follow it.
        if let Some(new) = self.toolkit.set_input_traits(&h, traits)
            && let Some(n) = self.nodes.get_mut(node)
        {
            if n.tweaked {
                log::warn!(
                    "a text field's `.secure()` rebuilt this widget as a different native \
                     class, discarding an earlier tweak's changes (docs/tweaks.md)."
                );
            }
            if let Some(help) = n.explicit_tooltip() {
                self.toolkit.set_tooltip(&new, help);
            }
            n.handle = Some(new);
            n.last_native_frame = None;
            self.mark_needs_measure_impl(node);
        }
    }

    fn set_node_cursor(&mut self, node: RNode, cursor: day_spec::Cursor) {
        // The wrapper descent `enable_gesture` makes: `.padding(…).cursor(…)` lands on a
        // layout-only wrapper with no view of its own, and the cursor belongs on the view it
        // wraps.
        let Some(h) = self
            .native_view_of(node)
            .and_then(|n| self.nodes.get(n))
            .and_then(|n| n.handle.clone())
        else {
            return;
        };
        self.toolkit.set_cursor(&h, cursor);
    }

    fn set_node_drag_region(&mut self, node: RNode, drag: bool) {
        // Same descent: `row(…).padding(8.0).window_drag_region()` marks the row.
        let Some(h) = self
            .native_view_of(node)
            .and_then(|n| self.nodes.get(n))
            .and_then(|n| n.handle.clone())
        else {
            log::warn!(
                "window_drag_region found no native view under the target node; give the \
                 region a piece with a native view (a background, a row)"
            );
            return;
        };
        self.toolkit.set_drag_region(&h, drag);
    }

    fn note_node_tweaked(&mut self, node: RNode) {
        if let Some(n) = self.nodes.get_mut(node) {
            n.tweaked = true;
        }
    }

    fn request_frame(&mut self, root: RNode, cb: day_spec::FrameCallback) -> day_spec::CancelFrame {
        if let Some(h) = self.nodes.get(root).and_then(|n| n.handle.clone()) {
            self.toolkit.request_frame(&h, cb)
        } else {
            Box::new(|| {})
        }
    }

    fn replay(&mut self, node: RNode, ops: &Rc<Vec<DrawOp>>) {
        let Some(n) = self.nodes.get(node) else {
            return;
        };
        let size = n.last_native_frame.map_or(Size::ZERO, |f| f.size);
        if let Some(h) = n.handle.clone() {
            self.toolkit.replay_shared(&h, ops, size);
        }
    }

    fn mark_needs_measure(&mut self, node: RNode) {
        self.mark_needs_measure_impl(node);
    }

    fn mark_layout_dirty(&mut self) {
        self.layout_dirty = true;
    }

    fn invalidate_all_measurements(&mut self) {
        for (_, n) in &mut self.nodes {
            n.invalidate_measurement();
            n.needs_layout = true;
        }
        // Cells keep a row's measurements while its width holds; forgetting the width makes the
        // dirty-cell sweep measure each bound row afresh, and a self-sizing row whose height
        // changes reports it (`ListPatch::RowSizeInvalidated`).
        // Refresh adopted rows too, including cells currently in the reuse pool.
        // A font change invalidates the stock cell minimum as well as the label.
        let rows: Vec<_> = self
            .lists
            .iter_mut()
            .flat_map(|(&node, state)| {
                state.cells.values_mut().map(move |cell| {
                    cell.laid_width = None;
                    (node, cell.anchor, cell.kind)
                })
            })
            .collect();
        for (node, anchor, kind) in rows {
            let metrics = self.list_cell_metrics(node, kind);
            if let Some(cell) = self.nodes.get_mut(anchor) {
                cell.layout = Rc::new(crate::layout::CellMetrics(metrics));
            }
        }
        for state in self.trees.values_mut() {
            for cell in state.cells.values_mut() {
                cell.laid_width = None;
            }
        }
        self.layout_dirty = true;
    }

    fn layout_if_needed(&mut self) {
        if !self.layout_dirty {
            return;
        }
        self.layout_dirty = false;
        self.layout_now();
    }

    fn set_route(&mut self, route: &str) {
        self.toolkit.set_route(route);
    }

    fn set_window_size(&mut self, s: Size) {
        // The primary window (`WINDOW_NODE` routing); secondary windows resize through
        // `set_root_size` with their own root.
        if s != self.windows[0].size {
            self.windows[0].size = s;
            let root = self.windows[0].root;
            self.mark_needs_measure_impl(root);
        }
    }

    fn child_count(&self, node: RNode) -> usize {
        self.nodes.get(node).map_or(0, |n| n.children.len())
    }

    fn first_child(&self, node: RNode) -> Option<RNode> {
        self.nodes
            .get(node)
            .and_then(|n| n.children.first().copied())
    }

    fn parent_of(&self, node: RNode) -> Option<RNode> {
        self.nodes
            .get(node)
            .map(|n| n.parent)
            .filter(|p| !p.is_null() && *p != node)
    }

    fn node_kind(&self, node: RNode) -> Option<PieceKind> {
        self.nodes.get(node).map(|n| n.kind)
    }

    fn node_id(&self, node: RNode) -> Option<String> {
        self.nodes.get(node).and_then(|n| n.id.clone())
    }

    fn node_handle_any(&self, node: RNode) -> Option<Box<dyn Any>> {
        self.nodes
            .get(node)
            .and_then(|n| n.handle.clone())
            .map(|h| Box::new(h) as Box<dyn Any>)
    }

    fn node_frame(&self, node: RNode) -> Option<Rect> {
        self.nodes.get(node).and_then(|n| n.last_native_frame)
    }

    fn node_probe(&self, node: RNode) -> Option<NodeProbe> {
        let disabled = self.subtree_disabled(node);
        self.nodes.get(node).map(|n| {
            let mut probe = n.probe.clone();
            probe.enabled &= !disabled;
            probe
        })
    }

    fn node_a11y(&self, node: RNode) -> Option<A11yProps> {
        self.nodes.get(node).map(|n| n.a11y.clone())
    }

    fn read_native(&self, node: RNode) -> Option<day_spec::NativeSnapshot> {
        let n = self.nodes.get(node)?;
        let h = n.handle.as_ref()?;
        Some(self.toolkit.read_native(h))
    }

    fn read_displayed(&self, node: RNode) -> Option<day_spec::Displayed> {
        self.nodes.get(node)?;
        let mut shown = day_spec::Displayed::default();
        let mut cur = node;
        while let Some(n) = self.nodes.get(cur) {
            if let Some(h) = n.handle.as_ref() {
                let d = self.toolkit.read_displayed(h);
                if cur == node {
                    shown.frame = d.frame;
                }
                if let Some(o) = d.opacity {
                    shown.opacity = Some(shown.opacity.unwrap_or(1.0) * o);
                }
                if let Some(t) = d.translation {
                    let sum = shown.translation.unwrap_or(day_spec::Point::ZERO);
                    shown.translation = Some(day_spec::Point::new(sum.x + t.x, sum.y + t.y));
                }
                shown.background = shown.background.or(d.background);
            }
            if n.parent == cur {
                break;
            }
            cur = n.parent;
        }
        Some(shown)
    }

    fn a11y_nodes(&self) -> Vec<(String, PieceKind, A11yProps, day_spec::NativeSnapshot)> {
        self.nodes
            .values()
            .filter_map(|n| {
                let id = n.id.clone()?;
                let h = n.handle.as_ref()?;
                Some((id, n.kind, n.a11y.clone(), self.toolkit.read_native(h)))
            })
            .collect()
    }

    fn find_by_id(&self, id: &str) -> Option<RNode> {
        // A settings page can exist both in the app sidebar and in its focused window/cover.
        // Slot order can otherwise mix fields from one form with the Save button of another.
        let focused = crate::windows::focused_window().map_or_else(
            || self.root(),
            |w| id_to_rnode(crate::windows::window_node_id(&w)),
        );
        let mut fallback = None;
        for (key, node) in &self.nodes {
            if node.id.as_deref() != Some(id) && node.id_alias.as_deref() != Some(id) {
                continue;
            }
            fallback.get_or_insert(key);
            let mut ancestor = key;
            while let Some(node) = self.nodes.get(ancestor) {
                // Covers are children of the primary root but own a separate layout root.
                // Stop at the nearest root so a closing cover cannot masquerade as primary.
                if self.windows.iter().any(|w| w.root == ancestor) {
                    if ancestor == focused {
                        return Some(key);
                    }
                    break;
                }
                ancestor = if node.kind == kinds::LIST_CELL && node.parent.is_null() {
                    // Recycling-list/tree cells are independent layout anchors, not children
                    // in the owner's layout. Follow their logical owner for window lookup.
                    self.lists
                        .iter()
                        .find_map(|(&owner, state)| {
                            state
                                .cells
                                .values()
                                .any(|c| c.anchor == ancestor)
                                .then_some(owner)
                        })
                        .or_else(|| {
                            self.trees.iter().find_map(|(&owner, state)| {
                                state
                                    .cells
                                    .values()
                                    .any(|c| c.anchor == ancestor)
                                    .then_some(owner)
                            })
                        })
                        .unwrap_or(node.parent)
                } else {
                    node.parent
                };
            }
        }
        fallback
    }

    fn toggle_sidebar(&mut self, host: RNode) -> bool {
        let Some(h) = self.nodes.get(host).and_then(|n| n.handle.as_ref()) else {
            return false;
        };
        self.toolkit.toggle_sidebar(h)
    }

    fn native_back(&mut self) -> bool {
        self.toolkit.native_back()
    }

    fn set_system_back(&mut self, armed: bool) {
        self.toolkit.set_system_back(armed);
    }

    fn prepare_snapshot(
        &mut self,
        root: Option<RNode>,
        revision: u32,
    ) -> Result<day_spec::capture::Readiness, String> {
        let host = match root {
            Some(root) if self.windows[0].root != root => Some(
                self.nodes
                    .get(root)
                    .and_then(|n| n.handle.clone())
                    .ok_or("window is gone")?,
            ),
            _ => None,
        };
        self.toolkit.prepare_snapshot(host.as_ref(), revision)
    }

    fn snapshot(&mut self) -> Result<Vec<u8>, String> {
        self.toolkit.snapshot_window()
    }

    fn snapshot_origin(&mut self) -> Option<Point> {
        let root = self.windows[0].root;
        let h = self.nodes.get(root).and_then(|n| n.handle.clone())?;
        self.toolkit.snapshot_origin(&h)
    }

    fn snapshot_chrome(&mut self) -> Result<Vec<u8>, String> {
        self.toolkit.snapshot_window_chrome()
    }

    fn decode_image(&mut self, req: u64, id: day_spec::BitmapId, bytes: &[u8]) {
        self.toolkit.decode_image(req, id, bytes);
    }

    fn image_info(&mut self, id: day_spec::BitmapId) -> Option<day_spec::BitmapInfo> {
        self.toolkit.image_info(id)
    }

    fn image_properties(&mut self, id: day_spec::BitmapId) -> Option<day_spec::ImageProperties> {
        self.toolkit.image_properties(id)
    }

    fn encode_image(&mut self, req: u64, id: day_spec::BitmapId, spec: &day_spec::EncodeSpec) {
        self.toolkit.encode_image(req, id, spec);
    }

    fn image_encode_formats(&mut self) -> Vec<day_spec::ImageFormat> {
        self.toolkit.encode_formats()
    }

    fn release_image(&mut self, id: day_spec::BitmapId) {
        self.toolkit.release_image(id);
    }

    fn render_bitmap(
        &mut self,
        req: u64,
        id: day_spec::BitmapId,
        ops: &[day_spec::DrawOp],
        size: Size,
        scale: f64,
    ) {
        self.toolkit.render_bitmap(req, id, ops, size, scale);
    }

    fn render_pdf(&mut self, req: u64, pages: &[day_spec::PdfPage], info: &day_spec::PdfInfo) {
        self.toolkit.render_pdf(req, pages, info);
    }

    fn window_image_support(&mut self) -> day_spec::Support {
        self.toolkit.capability(day_spec::Cap::Snapshot)
    }

    fn font_families(&mut self) -> Vec<day_spec::FontFamilyInfo> {
        self.toolkit.font_families()
    }

    fn measure_text(
        &mut self,
        text: &str,
        size: f64,
        font: &day_spec::CanvasFont,
    ) -> Option<day_spec::TextMetrics> {
        self.toolkit.measure_text(text, size, font)
    }

    fn ui_idle(&mut self) -> bool {
        self.toolkit.ui_idle()
    }

    fn root_node(&self) -> RNode {
        self.windows[0].root
    }

    fn open_window_root(&mut self, options: &WindowOptions, kind: WindowKind) -> WindowRootReply {
        // The same "wrap an externally-owned handle" record as the primary root and the
        // list cell anchors; the handle arrives now (desktop) or at adoption (mobile).
        let root = self.nodes.insert(NodeData {
            kind: kinds::CONTAINER,
            handle: None,
            parent: RNode::null(),
            children: Vec::new(),
            layout: Rc::new(PassThrough),
            flex: Flex::default(),
            scope: Scope::root(),
            id: None,
            parked_id: None,
            id_alias: None,
            a11y: A11yProps::default(),
            cache: Vec::new(),
            baseline_cache: None,
            spacing_cache: std::cell::OnceCell::new(),
            probe: NodeProbe::default(),
            has_explicit_tooltip: false,
            needs_measure: true,
            needs_layout: true,
            last_native_frame: None,
            scroll_content: None,
            implicit_anim: None,
            tweaked: false,
            is_boundary: true,
        });
        match self.toolkit.open_window(rnode_to_id(root), options, kind) {
            day_spec::WindowOpenReply::Open(h) => {
                self.nodes[root].handle = Some(h);
                self.windows.push(WindowEntry {
                    root,
                    size: options.size,
                    popover_anchor: None,
                });
                self.layout_dirty = true;
                WindowRootReply::Open(root)
            }
            day_spec::WindowOpenReply::Pending => WindowRootReply::Pending(root),
            day_spec::WindowOpenReply::Unsupported => {
                self.nodes.remove(root);
                WindowRootReply::Unsupported
            }
        }
    }

    fn adopt_window_root(&mut self, root: RNode, raw: day_spec::RawHandle, size: Size) -> bool {
        let Some(node) = self.nodes.get_mut(root) else {
            return false; // closed before the native side finished; the caller drops the window
        };
        let handle = self.toolkit.adopt(raw);
        node.handle = Some(handle);
        node.invalidate_measurement();
        self.windows.push(WindowEntry {
            root,
            size,
            popover_anchor: None,
        });
        self.layout_dirty = true;
        true
    }

    fn remove_window_root(&mut self, root: RNode) {
        // Any window may go, including the first one opened (docs/windows.md close policy);
        // the app's life is the life of its primary windows, not of `windows[0]` specifically.
        //
        // The last entry is kept, because `root()` has to answer for the whole tree and callers
        // are in no position to handle "no windows". Reaching that point means the last window
        // has closed, which is the app exiting: its content is already gone (teardown removes
        // the children first) and the empty shell outlives nothing.
        if self.windows.len() <= 1 {
            self.collect_and_release(root);
            self.layout_dirty = true;
            return;
        }
        self.windows.retain(|w| w.root != root);
        // No native detach: a window root has no native parent; the platform window is
        // already closed (or the backend releases it with the content handle).
        self.collect_and_release(root);
        self.layout_dirty = true;
    }

    fn set_root_size(&mut self, root: RNode, s: Size) {
        if let Some(w) = self.windows.iter_mut().find(|w| w.root == root)
            && w.size != s
        {
            w.size = s;
            self.mark_needs_measure_impl(root);
        }
    }

    fn fit_window(&mut self, root: RNode, size: Size) {
        if let Some(h) = self.nodes.get(root).and_then(|n| n.handle.clone()) {
            self.toolkit.fit_window(&h, size);
        }
        self.set_root_size(root, size);
    }

    fn add_extra_layout_root(&mut self, node: RNode, size: Size) {
        if !self.windows.iter().any(|w| w.root == node) {
            self.windows.push(WindowEntry {
                root: node,
                size,
                popover_anchor: None,
            });
            self.layout_dirty = true;
        }
    }

    fn drop_extra_layout_root(&mut self, node: RNode) {
        debug_assert!(
            self.windows.first().map(|w| w.root) != Some(node),
            "drop_extra_layout_root called with the primary root"
        );
        self.windows.retain(|w| w.root != node);
    }

    fn close_native_window(&mut self, root: RNode) {
        if let Some(h) = self.nodes.get(root).and_then(|n| n.handle.clone()) {
            self.toolkit.close_window(&h);
        }
    }

    fn quit_app(&mut self) {
        self.toolkit.quit_app();
    }

    fn focus_native_window(&mut self, root: RNode) {
        if let Some(h) = self.nodes.get(root).and_then(|n| n.handle.clone()) {
            self.toolkit.focus_window(&h);
        }
    }

    fn set_native_window_title(&mut self, root: RNode, title: &str) {
        if let Some(h) = self.nodes.get(root).and_then(|n| n.handle.clone()) {
            self.toolkit.set_window_title(&h, title);
        }
    }

    fn apply_window(&mut self, root: RNode, change: &day_spec::WindowChange) {
        if let Some(h) = self.nodes.get(root).and_then(|n| n.handle.clone()) {
            self.toolkit.apply_window(&h, change);
        }
    }

    fn set_dock_menu(&mut self, items: &[day_spec::MenuItem]) {
        self.toolkit.set_dock_menu(items);
    }

    fn set_status_items(&mut self, items: &[day_spec::StatusItemSpec]) {
        self.toolkit.set_status_items(items);
    }

    fn set_app_progress(&mut self, progress: day_spec::AppProgress) {
        self.toolkit.set_app_progress(progress);
    }

    fn set_dock_visible(&mut self, visible: bool) {
        self.toolkit.set_dock_visible(visible);
    }

    fn set_keep_running(&mut self, keep: bool) {
        self.toolkit.set_keep_running(keep);
    }

    fn native_window_frame(&self, root: RNode) -> Option<day_spec::Rect> {
        let h = self.nodes.get(root).and_then(|n| n.handle.clone())?;
        self.toolkit.window_frame(&h)
    }

    fn monitors(&self) -> Vec<day_spec::Monitor> {
        self.toolkit.monitors()
    }

    fn set_launcher_shortcuts(&mut self, shortcuts: &[day_spec::LauncherShortcut]) {
        self.toolkit.set_launcher_shortcuts(shortcuts);
    }

    fn snapshot_of(&mut self, root: RNode) -> Result<Vec<u8>, String> {
        if self.windows[0].root == root {
            return self.toolkit.snapshot_window();
        }
        match self.nodes.get(root).and_then(|n| n.handle.clone()) {
            Some(h) => self.toolkit.snapshot_window_of(&h),
            None => Err("window is gone".into()),
        }
    }

    fn install_list(&mut self, node: RNode, driver: crate::list::ListDriver) {
        let driver = Rc::new(driver);
        let sections = (driver.sections.is_some() || driver.supplements.any())
            .then(|| crate::list::register_sections(node, driver.clone()));
        self.lists.insert(
            node,
            crate::list::ListState {
                driver: driver.clone(),
                cells: HashMap::new(),
                sections: sections.clone(),
                showed_empty: true,
            },
        );
        let source = crate::list::make_source(node, &driver, sections.as_ref());
        if let Some(handle) = self.nodes.get(node).and_then(|n| n.handle.clone()) {
            self.toolkit.attach_list(&handle, source);
        }
    }

    fn list_prepare_cell(
        &mut self,
        node: RNode,
        key: usize,
        cell: RawHandle,
        kind: crate::list::CellKind,
        token: u64,
    ) -> crate::list::CellStep {
        // A cell that held another kind (a header's cell reused for an item, or the reverse)
        // cannot be rebound: its subtree is the wrong piece. Dispose it as a release would and
        // build afresh in the same native cell.
        if let Some(state) = self.lists.get_mut(&node)
            && state.cells.get(&key).is_some_and(|b| b.kind != kind)
            && let Some(old) = state.cells.remove(&key)
        {
            old.scope.dispose();
            self.remove_subtree_impl(old.anchor);
        }
        if let Some(state) = self.lists.get_mut(&node)
            && let Some(bound) = state.cells.get_mut(&key)
        {
            bound.active = true;
            bound.token = token;
            let (rebind, anchor, pinned) = (bound.rebind.clone(), bound.anchor, bound.pinned);
            // A pooled cell coming back: its ids were parked when it was recycled, and a
            // rebind to unchanged content would never re-set them (see `parked_id`). A pinned
            // header copy keeps its ids parked.
            if !pinned {
                self.restore_subtree_ids(anchor);
            }
            return crate::list::CellStep::Rebind { rebind, anchor };
        }
        // First use of this cell: adopt the native cell and anchor a fresh subtree under it,
        // inside the platform's row margins (docs/list.md "Row metrics").
        let metrics = self.list_cell_metrics(node, kind);
        let handle = self.toolkit.adopt(cell);
        let anchor = self.create_cell_anchor(
            handle,
            Scope::child(),
            Rc::new(crate::layout::CellMetrics(metrics)),
        );
        crate::list::CellStep::Build { anchor }
    }

    fn list_store_cell(
        &mut self,
        node: RNode,
        key: usize,
        anchor: RNode,
        built: crate::list::BuiltRow,
        kind: crate::list::CellKind,
        token: u64,
    ) {
        if let Some(state) = self.lists.get_mut(&node) {
            state.cells.insert(
                key,
                crate::list::BoundCell {
                    anchor,
                    active: true,
                    scope: built.scope,
                    rebind: built.rebind,
                    native_width: None,
                    laid_width: None,
                    laid_height: None,
                    kind,
                    token,
                    pinned: false,
                },
            );
        }
    }

    fn list_layout_cell(&mut self, node: RNode, key: usize) {
        // The width the backend last granted this cell, once it has said so (GtkListView's themed
        // `row` node pads the cell, so it is narrower than the list); until then the list's own
        // content width, which is right wherever the cell IS the row. Every path that re-lays a
        // row (a rebind, the dirty-cell sweep, a data change) comes through here, so a width
        // the backend corrected once stays corrected.
        let native = self
            .lists
            .get(&node)
            .and_then(|s| s.cells.get(&key))
            .and_then(|c| c.native_width);
        let width = native.unwrap_or_else(|| {
            self.nodes
                .get(node)
                .and_then(|n| n.last_native_frame)
                .map_or(self.windows[0].size.width, |f| f.size.width)
        });
        self.layout_list_cell_at(node, key, width);
    }

    fn list_layout_cell_width(&mut self, node: RNode, key: usize, width: f64) {
        // The backend's word on the cell's width (`ListSource::layout_cell`), remembered so the
        // next first-approximation pass does not undo it.
        if let Some(cell) = self
            .lists
            .get_mut(&node)
            .and_then(|s| s.cells.get_mut(&key))
        {
            cell.native_width = Some(width);
        }
        self.layout_list_cell_at(node, key, width);
    }

    fn list_cell_height(&self, node: RNode, key: usize) -> f64 {
        self.lists
            .get(&node)
            .and_then(|s| s.cells.get(&key))
            .filter(|b| b.active)
            .and_then(|b| b.laid_height)
            .unwrap_or(0.0)
    }

    fn list_cell_keys(&self, node: RNode) -> Vec<usize> {
        self.lists.get(&node).map_or_default(|s| {
            s.cells
                .iter()
                .filter_map(|(key, cell)| cell.active.then_some(*key))
                .collect()
        })
    }

    fn list_reload(&mut self, node: RNode) {
        if let Some(map) = self.lists.get(&node).and_then(|s| s.sections.as_ref()) {
            map.invalidate();
        }
        if let Some(handle) = self.nodes.get(node).and_then(|n| n.handle.clone()) {
            self.toolkit.update(
                &handle,
                kinds::LIST,
                &day_spec::props::ListPatch::Reload as &dyn Any,
                None,
            );
        }
        self.list_reveal_empty(node);
    }

    fn list_splice(&mut self, node: RNode, deltas: Vec<day_spec::props::RowDelta>) {
        use day_spec::props::RowDelta;
        let Some(state) = self.lists.get(&node) else {
            return;
        };
        let deltas = match &state.sections {
            None => deltas,
            // A sectioned list's deltas name items, and the headers around them move too;
            // an empty state comes and goes with the first and last item. The host
            // re-queries instead (docs/list.md "Sections").
            Some(_)
                if state.driver.sections.is_some() || state.driver.supplements.empty.is_some() =>
            {
                self.list_reload(node);
                return;
            }
            // Rows above the items only shift every index.
            Some(map) => {
                let lead = map.lead();
                deltas
                    .into_iter()
                    .map(|delta| match delta {
                        RowDelta::Insert(at) => RowDelta::Insert(at + lead),
                        RowDelta::Remove(at) => RowDelta::Remove(at + lead),
                        RowDelta::Move(from, to) => RowDelta::Move(from + lead, to + lead),
                    })
                    .collect()
            }
        };
        self.list_splice_rows(node, deltas);
    }

    fn list_splice_rows(&mut self, node: RNode, deltas: Vec<day_spec::props::RowDelta>) {
        if let Some(map) = self.lists.get(&node).and_then(|s| s.sections.as_ref()) {
            map.invalidate();
        }
        if let Some(handle) = self.nodes.get(node).and_then(|n| n.handle.clone()) {
            self.toolkit.update(
                &handle,
                kinds::LIST,
                &day_spec::props::ListPatch::Splice(deltas) as &dyn Any,
                None,
            );
        }
        self.list_reveal_empty(node);
    }

    fn list_live_cells(&self, node: RNode) -> Vec<crate::list::LiveCell> {
        self.lists.get(&node).map_or_default(|s| {
            s.cells
                .iter()
                .filter(|(_, cell)| cell.active)
                .map(|(key, cell)| crate::list::LiveCell {
                    key: *key,
                    token: cell.token,
                    kind: cell.kind,
                    rebind: cell.rebind.clone(),
                })
                .collect()
        })
    }

    fn set_undo_state(&mut self, state: &day_spec::UndoState) {
        self.toolkit.set_undo_state(state);
    }

    fn set_edit_state(&mut self, state: &day_spec::EditState) {
        self.toolkit.set_edit_state(state);
    }

    fn modifiers(&mut self) -> day_spec::Modifiers {
        self.toolkit.modifiers()
    }

    fn gesture_support(&self, kind: day_spec::GestureKind) -> Support {
        self.toolkit.gesture_support(kind)
    }

    fn primary_pointer(&self) -> day_spec::PointerKind {
        self.toolkit.primary_pointer()
    }

    fn set_hit_slop(&mut self, node: RNode, slop: day_spec::Insets) {
        self.hit_slops.insert(node, slop);
        if let Some((h, _)) = self.native_under(node) {
            self.toolkit.set_hit_slop(&h, rnode_to_id(node), slop);
        } else {
            log::warn!(
                "hit_slop found no native view under the target node — \
                 the piece keeps its own bounds as its input area"
            );
        }
    }

    fn hit_slop(&self, node: RNode) -> day_spec::Insets {
        self.hit_slops.get(&node).copied().unwrap_or_default()
    }

    fn set_drag_axis(&mut self, node: RNode, axis: Option<day_spec::DragAxis>) {
        crate::gesture::set_axis(rnode_to_id(node), axis);
        if let Some((h, _)) = self.native_under(node) {
            self.toolkit.set_drag_axis(&h, rnode_to_id(node), axis);
        }
    }

    fn set_subtree_enabled(&mut self, node: RNode, enabled: bool) {
        let changed = if enabled {
            self.disabled.remove(&node)
        } else {
            self.disabled.insert(node)
        };
        if !changed {
            return;
        }
        // Every native view directly under the node: a layout-only wrapper has none of its
        // own, and its children may be several.
        let mut stack = vec![node];
        while let Some(cur) = stack.pop() {
            let Some(n) = self.nodes.get(cur) else {
                continue;
            };
            if let Some(h) = n.handle.clone() {
                self.toolkit
                    .set_subtree_enabled(&h, rnode_to_id(node), enabled);
            } else {
                stack.extend(n.children.iter().copied());
            }
        }
        self.sync_enabled_controls(node);
    }

    fn subtree_disabled(&self, node: RNode) -> bool {
        if self.disabled.is_empty() {
            return false;
        }
        let mut cur = Some(node);
        while let Some(n) = cur {
            if self.disabled.contains(&n) {
                return true;
            }
            cur = self.nodes.get(n).map(|d| d.parent).filter(|p| !p.is_null());
        }
        false
    }

    fn drop_target(&self, node: RNode) -> Option<day_spec::transfer::Target> {
        self.drop_targets.get(&node).cloned()
    }

    fn offset_in(&self, node: RNode, ancestor: RNode) -> Option<Point> {
        // A frame is relative to the nearest realized native ancestor (§7), so a node's place
        // in the shared space is its own origin plus every realized ancestor's. Both ends are
        // measured that way and subtracted, which also covers a layout-only `ancestor`.
        let place = |from: RNode| -> Option<(Point, Vec<RNode>)> {
            let n = self.nodes.get(from)?;
            let mut at = n.last_native_frame?.origin;
            let mut chain = Vec::new();
            let mut cur = n.parent;
            while let Some(a) = self.nodes.get(cur) {
                chain.push(cur);
                if a.handle.is_some()
                    && let Some(f) = a.last_native_frame
                {
                    at = Point::new(at.x + f.origin.x, at.y + f.origin.y);
                }
                cur = a.parent;
            }
            Some((at, chain))
        };
        let (below, chain) = place(node)?;
        if !chain.contains(&ancestor) {
            return None;
        }
        let (above, _) = place(ancestor)?;
        Some(Point::new(below.x - above.x, below.y - above.y))
    }

    fn gesture_ancestor(&self, node: RNode, kind: day_spec::GestureKind) -> Option<RNode> {
        use day_spec::GestureKind as K;
        // A piece whose recognizer is derived from taps or drags takes them too: an outer
        // double tap, press or long press is recognized from the taps and drags passed to it.
        let covers = |k: &K| {
            *k == kind
                || match kind {
                    K::Tap => matches!(k, K::DoubleTap | K::Press | K::LongPress),
                    K::Drag => matches!(k, K::Press | K::LongPress | K::Touches),
                    _ => false,
                }
        };
        let mut cur = self.nodes.get(node).map(|n| n.parent)?;
        while !cur.is_null() {
            if self
                .gestures
                .get(&cur)
                .is_some_and(|k| k.iter().any(covers))
            {
                return Some(cur);
            }
            cur = self.nodes.get(cur).map(|n| n.parent)?;
        }
        None
    }

    fn list_scroll(
        &mut self,
        node: RNode,
        row: Option<usize>,
        align: day_spec::RowAlign,
        animated: bool,
    ) {
        // Empty list: nothing to scroll to (the row count is read straight from the piece's
        // snapshot, with no tree access, so this guard is cheap and backend-independent).
        let len = self.lists.get(&node).map_or(0, |s| (s.driver.len)());
        if len == 0 {
            return;
        }
        let row = row.map(|row| {
            let row = row.min(len - 1);
            match self.lists.get(&node).and_then(|s| s.sections.as_ref()) {
                Some(map) => map.display_of(row).unwrap_or(row),
                None => row,
            }
        });
        self.list_scroll_display(node, row, align, animated);
    }

    fn list_set_editing(&mut self, node: RNode, on: bool) {
        if let Some(handle) = self.nodes.get(node).and_then(|n| n.handle.clone()) {
            self.toolkit.update(
                &handle,
                kinds::LIST,
                &day_spec::props::ListPatch::Editing(on) as &dyn Any,
                None,
            );
        }
    }

    fn list_set_selected(&mut self, node: RNode, rows: Vec<usize>) {
        let rows = match self.lists.get(&node).and_then(|s| s.sections.as_ref()) {
            Some(map) => rows.iter().filter_map(|i| map.display_of(*i)).collect(),
            None => rows,
        };
        if let Some(handle) = self.nodes.get(node).and_then(|n| n.handle.clone()) {
            self.toolkit.update(
                &handle,
                kinds::LIST,
                &day_spec::props::ListPatch::Selected(rows) as &dyn Any,
                None,
            );
        }
    }

    fn list_driver(&mut self, node: RNode) -> Option<std::rc::Rc<crate::list::ListDriver>> {
        self.lists.get(&node).map(|s| s.driver.clone())
    }

    fn install_tree(&mut self, node: RNode, driver: crate::tree_driver::TreeDriver) {
        let driver = Rc::new(driver);
        self.trees.insert(
            node,
            crate::tree_driver::TreeState {
                driver: driver.clone(),
                cells: HashMap::new(),
            },
        );
        let source = crate::tree_driver::make_tree_source(node, driver);
        if let Some(handle) = self.nodes.get(node).and_then(|n| n.handle.clone()) {
            self.toolkit.attach_tree(&handle, source);
        }
    }

    fn tree_prepare_cell(
        &mut self,
        node: RNode,
        key: usize,
        cell: RawHandle,
    ) -> crate::tree_driver::TreeCellStep {
        if let Some(state) = self.trees.get(&node)
            && let Some(bound) = state.cells.get(&key)
        {
            let (rebind, anchor) = (bound.rebind.clone(), bound.anchor);
            // Same rule as `list_prepare_cell`: give a pooled cell its parked ids back.
            self.restore_subtree_ids(anchor);
            return crate::tree_driver::TreeCellStep::Rebind { rebind, anchor };
        }
        // First use of this cell: adopt the native cell and anchor a fresh subtree under it.
        // The centering anchor layout, not the list's PassThrough: tree rows have a fixed
        // Uniform height and content that hugs, so the content centers in the cell.
        let handle = self.toolkit.adopt(cell);
        let anchor =
            self.create_cell_anchor(handle, Scope::child(), Rc::new(crate::layout::CellCenter));
        crate::tree_driver::TreeCellStep::Build { anchor }
    }

    fn tree_store_cell(
        &mut self,
        node: RNode,
        key: usize,
        anchor: RNode,
        built: crate::tree_driver::TreeBuiltRow,
    ) {
        if let Some(state) = self.trees.get_mut(&node) {
            state.cells.insert(
                key,
                crate::tree_driver::TreeBoundCell {
                    anchor,
                    scope: built.scope,
                    rebind: built.rebind,
                    native_width: None,
                    native_height: None,
                    laid_width: None,
                    laid_height: None,
                },
            );
        }
    }

    fn tree_layout_cell(&mut self, node: RNode, key: usize) {
        // The width the backend last granted this cell, once it has said so (indentation makes
        // every tree cell's width its own); until then the tree's own content width. Every path
        // that re-lays a row comes through here, so a width the backend corrected stays corrected.
        let native = self
            .trees
            .get(&node)
            .and_then(|s| s.cells.get(&key))
            .and_then(|c| c.native_width);
        let width = native.unwrap_or_else(|| {
            self.nodes
                .get(node)
                .and_then(|n| n.last_native_frame)
                .map_or(self.windows[0].size.width, |f| f.size.width)
        });
        self.layout_tree_cell_at(node, key, width);
    }

    fn tree_layout_cell_width(&mut self, node: RNode, key: usize, width: f64) {
        // The backend's word on the cell's width (`TreeSource::layout_cell`), remembered so the
        // next first-approximation pass does not undo it.
        if let Some(cell) = self
            .trees
            .get_mut(&node)
            .and_then(|s| s.cells.get_mut(&key))
        {
            cell.native_width = Some(width);
        }
        self.layout_tree_cell_at(node, key, width);
    }

    fn tree_cell_height(&self, node: RNode, key: usize) -> f64 {
        self.trees
            .get(&node)
            .and_then(|s| s.cells.get(&key))
            .and_then(|b| b.laid_height)
            .unwrap_or(0.0)
    }

    fn tree_layout_cell_size(&mut self, node: RNode, key: usize, size: Size) {
        let changed = self
            .trees
            .get_mut(&node)
            .and_then(|s| s.cells.get_mut(&key))
            .and_then(|cell| {
                let changed = cell.native_height != Some(size.height);
                cell.native_height = Some(size.height);
                changed.then_some(cell.anchor)
            });
        if let Some(anchor) = changed {
            self.invalidate_subtree(anchor);
        }
        self.tree_layout_cell_width(node, key, size.width);
    }

    fn tree_recycle_cell(&mut self, node: RNode, key: usize) {
        let Some(anchor) = self
            .trees
            .get(&node)
            .and_then(|s| s.cells.get(&key))
            .map(|b| b.anchor)
        else {
            return;
        };
        self.clear_subtree_ids(anchor);
    }

    fn list_recycle_cell(&mut self, node: RNode, key: usize) {
        let Some(anchor) = self
            .lists
            .get_mut(&node)
            .and_then(|s| s.cells.get_mut(&key))
            .map(|b| {
                b.active = false;
                // The next row this cell shows is laid afresh by its `bind_row`, and the host
                // reads `cell_height` right after; a height left over from the previous row
                // would make that first layout look like a change and raise a spurious
                // `RowSizeInvalidated`.
                b.laid_height = None;
                b.anchor
            })
        else {
            return;
        };
        self.clear_subtree_ids(anchor);
    }

    fn list_release_cell(&mut self, node: RNode, key: usize) {
        // Unknown cell (never bound, or released twice): nothing to do.
        let Some(cell) = self.lists.get_mut(&node).and_then(|s| s.cells.remove(&key)) else {
            return;
        };
        // The same teardown `collect_and_release` gives every cell when the list goes
        // (docs/list.md): the row's reactive graph, then its nodes. The anchor's own handle
        // is the host's cell and is only dropped, never queued for release (`LIST_CELL`);
        // the handles under it are Day's and go through the release queue as usual.
        cell.scope.dispose();
        self.remove_subtree_impl(cell.anchor);
    }

    fn list_pin_cell(&mut self, node: RNode, key: usize) {
        let Some(anchor) = self
            .lists
            .get_mut(&node)
            .and_then(|s| s.cells.get_mut(&key))
            .map(|b| {
                b.pinned = true;
                b.anchor
            })
        else {
            return;
        };
        self.clear_subtree_ids(anchor);
    }

    fn tree_reload(&mut self, node: RNode) {
        if let Some(handle) = self.nodes.get(node).and_then(|n| n.handle.clone()) {
            self.toolkit.update(
                &handle,
                kinds::TREE,
                &day_spec::props::TreePatch::Reload as &dyn Any,
                None,
            );
        }
    }

    fn tree_set_expanded(&mut self, node: RNode, token: u64, expanded: bool) {
        if let Some(handle) = self.nodes.get(node).and_then(|n| n.handle.clone()) {
            self.toolkit.update(
                &handle,
                kinds::TREE,
                &day_spec::props::TreePatch::Expand(token, expanded) as &dyn Any,
                None,
            );
        }
    }

    fn tree_set_selected(&mut self, node: RNode, tokens: Vec<u64>) {
        if let Some(handle) = self.nodes.get(node).and_then(|n| n.handle.clone()) {
            self.toolkit.update(
                &handle,
                kinds::TREE,
                &day_spec::props::TreePatch::Selected(tokens) as &dyn Any,
                None,
            );
        }
    }

    fn tree_reveal(&mut self, node: RNode, token: u64) {
        if let Some(handle) = self.nodes.get(node).and_then(|n| n.handle.clone()) {
            self.toolkit.update(
                &handle,
                kinds::TREE,
                &day_spec::props::TreePatch::Reveal(token) as &dyn Any,
                None,
            );
        }
    }

    fn tree_driver(&mut self, node: RNode) -> Option<std::rc::Rc<crate::tree_driver::TreeDriver>> {
        self.trees.get(&node).map(|s| s.driver.clone())
    }

    fn set_drag_source(&mut self, node: RNode, source: day_spec::transfer::Source) {
        if let Some(handle) = self.nodes.get(node).and_then(|n| n.handle.clone()) {
            self.toolkit.set_drag_source(&handle, source);
        }
    }
    fn set_drop_target(&mut self, node: RNode, target: day_spec::transfer::Target) {
        self.drop_targets.insert(node, target.clone());
        if let Some(handle) = self.nodes.get(node).and_then(|n| n.handle.clone()) {
            self.toolkit.set_drop_target(&handle, target);
        }
    }
    fn set_context_menu_fn(&mut self, node: RNode, f: day_spec::ContextMenuFn) {
        // Match static menus: padding/frame decorators are layout-only, but the provider
        // must be installed on the native root beneath them, not silently discarded.
        let target = if self.nodes.get(node).is_some_and(|n| n.handle.is_some()) {
            Some(node)
        } else {
            let mut roots = Vec::new();
            self.native_descendants(node, &mut roots);
            roots.first().copied()
        };
        let Some(target) = target else {
            log::warn!("context_menu_fn on a subtree with no native view — menu dropped");
            return;
        };
        let model = ContextMenuModel::Provider(f.clone());
        self.context_menus.insert(node, model.clone());
        self.context_menus.insert(target, model);
        if let Some(handle) = self.nodes.get(target).and_then(|n| n.handle.clone()) {
            self.toolkit
                .set_context_menu_fn(&handle, rnode_to_id(target), f);
        }
    }

    fn set_button_menu(&mut self, node: RNode, f: day_spec::ContextMenuFn) {
        self.button_menus.insert(node, f.clone());
        if let Some(handle) = self.nodes.get(node).and_then(|n| n.handle.clone()) {
            self.toolkit.set_button_menu(&handle, rnode_to_id(node), f);
        }
    }

    fn context_menu_of(&mut self, node: RNode) -> Option<day_spec::ContextMenuFn> {
        // The element a script names may sit above or below the node the menu landed on (an id
        // on a wrapper, a menu on the label inside it): the node itself, then its ancestors. A
        // menu button's own menu is the one its press opens, so it answers before any context
        // menu at the same node.
        let mut cur = node;
        loop {
            if let Some(f) = self.button_menus.get(&cur) {
                return Some(f.clone());
            }
            if let Some(model) = self.context_menus.get(&cur) {
                return Some(match model {
                    ContextMenuModel::Items(items) => {
                        let items = items.clone();
                        Rc::new(move |_| items.clone())
                    }
                    ContextMenuModel::Provider(f) => f.clone(),
                });
            }
            // The root (and a list cell's anchor) is its own parent, or has a null one,
            // which the lookup misses.
            let parent = self.nodes.get(cur)?.parent;
            if parent == cur {
                return None;
            }
            cur = parent;
        }
    }
}

// ---------------------------------------------------------------------------
// Thread-local tree + event pump
// ---------------------------------------------------------------------------

day_reactive::tls_slots! {
    tree;
    /// The installed tree. `ManuallyDrop` so the thread-local destructor never drops it: the
    /// tree owns the toolkit's native widgets, and dropping those at thread exit runs the
    /// toolkit's callbacks (a `GtkListBox` being emptied calls its header func) against
    /// thread-locals that may already be gone — Rust destroys them in an order nobody controls,
    /// and a panic inside a C trampoline cannot unwind, so the process aborted on the way out
    /// of a clean exit. At process exit the OS reclaims the widgets; nothing in their drop
    /// matters. [`uninstall_tree`] (tests, Android's remount) still drops the tree explicitly,
    /// while every thread-local is alive.
    static TREE: std::mem::ManuallyDrop<RefCell<Option<Box<dyn TreeOps>>>> =
        const { std::mem::ManuallyDrop::new(RefCell::new(None)) };
    static EVENTS: RefCell<VecDeque<(NodeId, Event)>> = const { RefCell::new(VecDeque::new()) };
    static PUMP_PENDING: Cell<bool> = const { Cell::new(false) };
    static PUMP_ACTIVE: Cell<bool> = const { Cell::new(false) };
    /// Posted main-thread closures that arrived while the tree was borrowed and so could
    /// not run (see [`run_posted_or_defer`]). Drained at the next safe point, in order.
    static DEFERRED: RefCell<Vec<Box<dyn FnOnce() + Send>>> = const { RefCell::new(Vec::new()) };
    /// The event observer installed by [`set_event_observer`] and consulted by [`enqueue_events`].
    /// `Rc`, not `Box`, so the handle can be cloned out and invoked with no borrow held (the
    /// observer may safely re-enter Day to read the tree or stop recording).
    static EVENT_OBSERVER: RefCell<Option<Rc<EventObserver>>> = const { RefCell::new(None) };
    /// Monotonic pump counter, bumped once per [`pump_events_inner`]. The recorder ages its
    /// coalescing candidate by it: a tap folds into a navigation caused in the same or the next
    /// pump (a signal-bound sidebar remount settles one pump late), but never a later, unrelated
    /// navigation.
    static PUMP_GEN: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };

    /// The node that last reported gaining focus, cleared when it reports losing it.
    static FOCUSED: std::cell::Cell<Option<RNode>> = const { std::cell::Cell::new(None) };
    /// The dispatch ids of the last share chooser's app actions, dropped when the next one
    /// opens: a chooser is modal, so at most one can still report a choice.
    static SHARE_ACTION_IDS: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) };
}

pub fn install_tree(tree: Box<dyn TreeOps>) {
    // A fresh mount starts with no route hosts; nav()/tabs() re-register during build.
    crate::nav::clear_controllers();
    TREE.with(|t| *t.borrow_mut() = Some(tree));
    // Seed colors outside layout/draw callbacks, and refresh across activity recreation.
    crate::note_appearance_changed();
    let _ = crate::palette();
    // Read the export answers now, while the tree is free, so a context menu built inside a
    // later borrow finds them (`image::canvas_exports`).
    let _ = crate::image::canvas_exports();
}

/// Tear the current mount down so the app can be built again in the same process
/// (docs/settings.md "Appearance on Android").
///
/// Android is the one platform that needs this: an activity recreation (the mechanism of a
/// light/dark switch, and the side effect of any configuration change the manifest does not
/// claim) destroys the window and calls the app's entry point a second time.
/// Everywhere else launch happens exactly once by construction.
///
/// What this resets is everything an app's `root()` registers, because `root()` is about to run
/// again and register it all a second time: the window registry and its content scopes, the
/// navigation controllers, the per-window ambient signals, the lifecycle handlers, the menu
/// actions. What it leaves alone is state that lives on the root reactive scope
/// (`Signal::global`, `Ambient::app()`), which is exactly the state an app expects to outlive a
/// window, and which is what makes a recreation cheap rather than a cold start (docs/state.md).
///
/// One thing it cannot reset is an app's own `std::sync::Once`: a one-time install guarded that
/// way will not re-run, so a `Once` in `root()` is the pattern to avoid on Android.
pub fn prepare_remount() {
    // Drop in-flight reactive work first. Anything already queued was scheduled by the mount
    // that is about to be disposed, and running it afterwards reads signals that no longer
    // exist ("read of disposed Signal"). This also re-roots the scope stack, which matters more
    // than it looks: left pointing at a disposed scope, every `Signal::new` in the rebuild is
    // born dead and the new tree panics on its own state.
    day_reactive::recover_from_panic();
    uninstall_tree();
    // Tearing the old tree down can schedule cleanup of its own; go back to idle before rebuilding.
    day_reactive::recover_from_panic();
    crate::lifecycle::reset_handlers();
    crate::menu::reset_menus();
}

/// Whether a tree is installed on this thread, i.e. whether the app has already launched.
///
/// The one caller that is not a test is Android's `nativeStart`, which an activity recreation can
/// re-enter after the app is already up (docs/settings.md "Appearance on Android"). Everywhere
/// else launch happens exactly once by construction.
#[must_use]
pub fn is_mounted() -> bool {
    TREE.with(|t| t.borrow().is_some())
}

/// Reset the thread-local tree + queues (tests).
pub fn uninstall_tree() {
    // A decode parked on the tree that is going away would wait forever (docs/images.md).
    crate::image::reset();
    crate::nav::clear_controllers();
    crate::windows::reset_windows();
    crate::status::reset_status();
    // Per-window signals are keyed by root node, and roots repeat across trees on this thread;
    // a stale entry would hand the next tree the previous one's size class.
    crate::reset_ambient();
    TREE.with(|t| *t.borrow_mut() = None);
    EVENTS.with(|e| e.borrow_mut().clear());
    PUMP_PENDING.with(|c| c.set(false));
    // The event observer (§14.6) is thread-local state too; a test that installed one must not
    // leak it into the next tree on this thread.
    EVENT_OBSERVER.with(|o| *o.borrow_mut() = None);
}

/// Access the installed tree. Tree methods never run user code, so nesting cannot occur
/// while a borrow is held; if events were queued during the call, they are pumped after
/// the borrow is released (the "safe point" of §3.3).
///
/// # Panics
///
/// Panics when no tree is installed on the calling thread: before the app has started, or off
/// the UI thread.
pub fn with_tree<R>(f: impl FnOnce(&mut dyn TreeOps) -> R) -> R {
    let r = TREE.with(|t| {
        let mut opt = t.borrow_mut();
        let ops = opt.as_mut().expect("day: no tree installed on this thread");
        f(ops.as_mut())
    });
    if PUMP_PENDING.with(|c| c.replace(false)) {
        pump_events();
    }
    run_deferred();
    r
}

/// Run a posted main-thread closure now, or hold it for the next safe point when the tree is
/// borrowed. Tree methods never run user code, but a backend may pump its native message
/// loop from inside one (XAML's `open_window` waits for the new root to load; a modal native
/// loop can nest anywhere), and a closure that loop dispatches would re-enter [`with_tree`]
/// on the borrowed tree and panic ("`RefCell` already borrowed"). Held closures run at the end
/// of the outermost `with_tree`, in arrival order, each contained like any posted task.
pub(crate) fn run_posted_or_defer(f: Box<dyn FnOnce() + Send>) {
    // A post that arrives while the thread's locals are being torn down (a future cancelled by
    // a dropping tree, at process or test-thread exit) has nothing left to run against.
    let Ok(borrowed) = TREE.try_with(|t| t.try_borrow_mut().is_err()) else {
        return;
    };
    if borrowed {
        DEFERRED.with(|d| d.borrow_mut().push(f));
    } else {
        crate::contain_posted_panic(f);
    }
}

/// The safe-point drain for [`run_posted_or_defer`]: called once the borrow is released. A
/// drained closure may defer more (it can borrow the tree and nest a pump of its own), so
/// this loops until the queue stays empty; each batch is taken out before it runs.
fn run_deferred() {
    loop {
        let batch = DEFERRED.with(|d| std::mem::take(&mut *d.borrow_mut()));
        if batch.is_empty() {
            return;
        }
        for f in batch {
            crate::contain_posted_panic(f);
        }
    }
}

/// Query the active toolkit's support for a capability (docs). Lets app/piece code adapt its
/// content to the backend, e.g. a page can skip a title the native nav already shows in a header
/// (`Cap::NavHeader`), or pick a presentation from `Cap::NavSplit`.
#[must_use]
pub fn capability(cap: day_spec::Cap) -> day_spec::Support {
    with_tree(|t| t.capability(cap))
}

/// Open `url` in the platform's default handler (system browser for `http(s)`, mail client for
/// `mailto:`, …). The function behind the [`link`](/api/day_pieces/fn.link.html) piece; call it
/// directly from a tap handler for a custom affordance. Fire and forget: no result, unopenable
/// URLs are ignored by the backend.
pub fn open_url(url: &str) {
    // While `day test` runs the app's cases, a link is recorded for `assert_opened_url` and
    // nothing opens: a test run must not launch the machine's browser (docs/testing.md).
    if crate::conformance::intercept_open_url(url) {
        return;
    }
    with_tree(|t| t.open_url(url));
}

/// Speak `text` through the screen reader without moving its focus (docs/accessibility.md):
/// the outcome of an action the user cannot otherwise learn about ("Saved", "3 results"). The
/// sentence waits for whatever is being read to finish; [`announce_urgent`] interrupts it.
/// Nothing happens when no screen reader is running, and nothing happens on a toolkit that
/// answers [`Cap::Announce`](day_spec::Cap::Announce) with `Unsupported`.
pub fn announce(text: &str) {
    crate::conformance::note_announcement(text);
    with_tree(|t| t.announce(text, false));
}

/// [`announce`], interrupting what the screen reader is saying: an error, or a change that
/// cannot wait.
pub fn announce_urgent(text: &str) {
    crate::conformance::note_announcement(text);
    with_tree(|t| t.announce(text, true));
}

/// Whether the current toolkit can present a native sharing chooser.
#[must_use]
pub fn share_support() -> Support {
    with_tree(|t| t.share_support())
}
/// One of the app's actions for [`present_share`]: its localized title, glyph and handler.
pub type ShareActionEntry = (String, Option<day_spec::ImageName>, Rc<dyn Fn()>);

/// Present the native share chooser for `url` (docs/sharing.md), with the app's own `actions`
/// (title, glyph, handler) beside the system's targets where the chooser can carry them
/// (`Cap::ShareActions`). `anchor` names the control the chooser points at where it is a
/// popover, by its element id. Call directly from user activation (required on web).
///
/// Returns false if unavailable or presentation failed; cancellation is not an error and no
/// completion is implied. Apps use day-pieces' `Share` builder, which resolves localized titles.
#[must_use]
pub fn present_share(
    url: &str,
    title: &str,
    actions: Vec<ShareActionEntry>,
    anchor: Option<&str>,
) -> bool {
    for id in SHARE_ACTION_IDS.with(|ids| std::mem::take(&mut *ids.borrow_mut())) {
        crate::menu::forget_action(id);
    }
    let actions: Vec<day_spec::share::ShareAction> = actions
        .into_iter()
        .map(|(title, symbol, run)| {
            let id = crate::menu::register_menu_action(run);
            SHARE_ACTION_IDS.with(|ids| ids.borrow_mut().push(id));
            day_spec::share::ShareAction { id, title, symbol }
        })
        .collect();
    let spec = day_spec::share::ShareSpec {
        url: url.to_string(),
        title: title.to_string(),
        actions,
    };
    with_tree(|t| {
        let anchor = anchor.and_then(|id| t.find_by_id(id));
        t.share(&spec, anchor)
    })
}

/// Query current system associations on the UI thread. macOS AppKit implements all query
/// kinds; other backends return `Unsupported`. No application is launched by discovery.
///
/// # Errors
///
/// Returns `ApplicationError::Unsupported` where the backend has no association query, or the
/// platform's own failure.
pub fn application_handlers(
    query: &day_spec::applications::HandlerQuery,
) -> Result<day_spec::applications::ApplicationHandlers, day_spec::applications::ApplicationError> {
    with_tree(|t| t.application_handlers(query))
}

/// The OS-chosen browser for HTTPS links, read afresh rather than cached by Day.
///
/// # Errors
///
/// Returns the errors of [`application_handlers`].
pub fn default_browser()
-> Result<Option<day_spec::applications::Application>, day_spec::applications::ApplicationError> {
    application_handlers(&day_spec::applications::HandlerQuery::Scheme(
        "https".into(),
    ))
    .map(|h| h.default)
}

/// Open a URL or file URL in a chosen application. Await on the UI executor. Success means
/// the OS accepted the open request; tab/window presentation belongs to the receiving app.
///
/// # Errors
///
/// Returns the platform's `ApplicationError`, or `LaunchFailed` when the request was dropped
/// without an answer.
pub async fn open_url_with_application(
    url: &str,
    application: &str,
) -> Result<(), day_spec::applications::ApplicationError> {
    let (send, receive) = day_async::oneshot();
    with_tree(|t| {
        t.open_url_with_application(url, application, Box::new(move |result| send.send(result)));
    });
    receive
        .await
        .unwrap_or(Err(day_spec::applications::ApplicationError::LaunchFailed))
}

/// Tell layout that a node's intrinsic size may have changed. For tweaks (docs/tweaks.md):
/// after a native call that alters a widget's preferred size (fonts, tick marks, bezel styles),
/// the measure cache along the node's path must be invalidated, since Day can't see native
/// mutations it didn't make. Relayout runs at the next turn boundary as usual. No-op on a
/// disposed node.
pub fn invalidate_size(node: RNode) {
    with_tree(|t| {
        t.mark_needs_measure(node);
        t.mark_layout_dirty();
    });
}

/// Like `with_tree`, but returns `None` instead of panicking when the tree can't be entered:
/// already borrowed, or not installed yet. A snapshot (`TreeOps::snapshot`) holds the borrow
/// while the backend draws the window synchronously, and that draw can re-enter Day through a
/// native callback, e.g. a lazy list's `viewForRow`/`connect_bind`/`cellForRow` firing during
/// `cacheDisplayInRect`. And platform style callbacks can fire before `install_tree`, e.g.
/// GTK's `StyleManager` emits a `dark` notify while `startup` applies a forced `DAY_THEME`
/// scheme, before `activate` mounts the tree; a panic there unwinds into a C signal trampoline
/// and aborts the process. Such callbacks use this and skip their work; the next real
/// layout (or the signal's first post-mount read) catches up.
pub fn try_with_tree<R>(f: impl FnOnce(&mut dyn TreeOps) -> R) -> Option<R> {
    let r = TREE.with(|t| {
        let mut opt = t.try_borrow_mut().ok()?;
        let ops = opt.as_mut()?;
        Some(f(ops.as_mut()))
    });
    if r.is_some() {
        if PUMP_PENDING.with(|c| c.replace(false)) {
            pump_events();
        }
        run_deferred();
    }
    r
}

/// [`try_with_tree`] without the pump on the way out, for work that is itself part of a pump,
/// or that raises no events (`release_image`), where a nested pump would be wrong or wasted.
pub(crate) fn with_tree_if_free<R>(f: impl FnOnce(&mut dyn TreeOps) -> R) -> Option<R> {
    TREE.with(|t| {
        let mut opt = t.try_borrow_mut().ok()?;
        let ops = opt.as_mut()?;
        Some(f(ops.as_mut()))
    })
}

/// Whether no tree is installed, as distinct from one that is merely borrowed right now, which
/// this answers `false` for. [`is_mounted`] cannot tell the two apart without panicking.
pub(crate) fn tree_absent() -> bool {
    // Bitmap handles can outlive the entire core TLS root at process/thread exit.
    TREE.try_with(|t| t.try_borrow().is_ok_and(|o| o.is_none()))
        .unwrap_or(true)
}

/// Ask for a pump at the next safe point (the end of the current `with_tree`), for work queued
/// while the tree was borrowed.
pub(crate) fn request_pump() {
    PUMP_PENDING.with(|c| c.set(true));
}

#[must_use]
pub fn has_tree() -> bool {
    // Native resize/layout callbacks can ask while a Toolkit call already borrows the tree.
    // A busy tree is installed, not absent; this presence probe must not borrow it again.
    !tree_absent()
}

/// The enqueue-only event sink installed into every backend (§8.3). May be invoked
/// re-entrantly from inside any Toolkit method; dispatch happens at the next safe point.
pub fn enqueue_event(id: NodeId, ev: Event) {
    enqueue_events([(id, ev)]);
}

/// The toolkit's event sink: [`enqueue_event`], after a sectioned list's row events are
/// translated from the host's display rows to the app's items (docs/list.md "Sections").
/// Everything else (dayscript, probes, day-core's own reports) already speaks items and
/// enqueues directly.
pub(crate) fn enqueue_native_event(id: NodeId, ev: Event) {
    if let Some(ev) = crate::list::translate_native_event(id, ev) {
        enqueue_event(id, ev);
    }
}

/// Enqueue several events into one drain before dispatching. Backends that observe a focus
/// move at a single point (Qt's `focusChanged(old, new)`, an AppKit first-responder change)
/// deliver the loss+gain pair through this so the pump can dispatch the gain first and a
/// shared group signal never passes through `None` (docs/focus.md).
pub fn enqueue_events(evs: impl IntoIterator<Item = (NodeId, Event)>) {
    // Recording/telemetry hook (§14.6): when an observer is installed, let it see every event in
    // the exact order and form the app is about to receive, before it is dispatched,
    // so it observes precisely what the app receives. This is the single point every backend
    // funnels native events through, so the observer needs no per-toolkit code. The handle is
    // cloned out first (a cheap `Rc` bump) so no thread-local borrow is held across the call: the
    // observer may re-enter Day (resolve an id via `id_of`, or even remove itself to stop
    // recording) without a borrow conflict. A `None` observer costs one `Option` check and takes
    // the original zero-copy `extend` path.
    let observer = EVENT_OBSERVER.with(|o| o.borrow().clone());
    match observer {
        Some(obs) => {
            let batch: Vec<(NodeId, Event)> = evs.into_iter().collect();
            for (id, ev) in &batch {
                obs(*id, ev);
            }
            EVENTS.with(|e| e.borrow_mut().extend(batch));
        }
        None => EVENTS.with(|e| e.borrow_mut().extend(evs)),
    }
    let tree_free = TREE.with(|t| t.try_borrow_mut().is_ok());
    if tree_free {
        pump_events();
    } else {
        PUMP_PENDING.with(|c| c.set(true));
    }
}

/// The current pump generation (see `PUMP_GEN`). Read by the recorder's nav coalescing.
#[must_use]
pub fn pump_generation() -> u64 {
    PUMP_GEN.with(std::cell::Cell::get)
}

/// Install (or clear, with `None`) an observer that sees every event day-core dispatches, in queue
/// order, at the one point every backend funnels native events through ([`enqueue_events`],
/// §8.3), before the event reaches the app, so it observes exactly what the app receives. This
/// is the recording/telemetry hook behind [`day::record`](../day_script/record/index.html)
/// (§14.6): a higher layer captures user actions into a replayable dayscript without touching
/// any of the backends. Main-thread only; a `None` observer adds no cost to the event path. The
/// boxed closure is adopted into an `Rc` internally so [`enqueue_events`] can call it with no
/// borrow held.
pub fn set_event_observer(observer: Option<Box<EventObserver>>) {
    EVENT_OBSERVER.with(|o| *o.borrow_mut() = observer.map(Rc::from));
}

/// Resolve a dispatched [`NodeId`] back to the app-authored `.id()` string that named its node
/// (`find_by_id`'s inverse, §5.5), or `None` for an id-less node or one no longer in the tree. The
/// recorder ([`day::record`](../day_script/record/index.html), §14.6) calls this from inside its
/// event observer to label a tap/input with the id an app would target in a dayscript step.
/// Borrow-safe: returns `None` rather than panicking if the tree is momentarily borrowed by a
/// re-entrant backend call.
#[must_use]
pub fn id_of(node: NodeId) -> Option<String> {
    try_with_tree(|t| t.node_id(id_to_rnode(node))).flatten()
}

/// A human-readable label for a node, for annotating a recorded script (§14.6): the accessibility
/// label if one is set (`.a11y(label = …)`, the localized string the screen reader speaks),
/// otherwise the control's own visible text. `None` when the node carries neither.
#[must_use]
pub fn label_of(node: NodeId) -> Option<String> {
    try_with_tree(|t| {
        let rnode = id_to_rnode(node);
        let a11y = t
            .node_a11y(rnode)
            .and_then(|a| a.label)
            .filter(|s| !s.is_empty());
        a11y.or_else(|| {
            t.node_probe(rnode)
                .map(|p| p.text)
                .filter(|s| !s.is_empty())
        })
    })
    .flatten()
}

/// Dispatch queued native events from the backend queue, containing any panic. Native event
/// callbacks reach Day through `extern "C"` signal trampolines (GTK's `value_changed_trampoline`,
/// Qt's event filters, …) that abort the process on unwind (`panic_cannot_unwind`). A panic in a
/// Day event handler or its reactive drain (e.g. the reactive-cycle assertion firing during a
/// slider drag) would therefore `SIGABRT` the whole app instead of surfacing. Catch it at this
/// single backend-agnostic boundary, log it (the message carries the offending effect's source
/// location), and reset the runtime so the app keeps running (degraded) rather than crashing.
pub fn pump_events() {
    // Native mutations in a handler can enqueue focus, value, or dismissal
    // events. Finish that handler before dispatching them: nested dispatch can
    // dispose the signals still used by its remaining binding writes.
    if PUMP_ACTIVE.with(|active| active.replace(true)) {
        return;
    }
    let _guard = std::mem::DropGuard::new((), |()| PUMP_ACTIVE.with(|active| active.set(false)));
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        loop {
            pump_events_inner();
            // flush_sync and route notifications may themselves enqueue events.
            // Drain these after their current reactions finish, before returning.
            if EVENTS.with(|events| events.borrow().is_empty()) {
                break;
            }
        }
    }));
    if let Err(payload) = result {
        let msg = payload
            .downcast_ref::<&str>()
            .map(|s| (*s).to_string())
            .or_else(|| payload.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "unknown panic".to_string());
        log::warn!(
            "a native event handler panicked and was contained — the app continues, but \
             reactive/UI state may be inconsistent until the next interaction. Cause: {msg}"
        );
        // Drop the in-flight event batch and reset drain state so the runtime isn't wedged.
        EVENTS.with(|e| e.borrow_mut().clear());
        PUMP_PENDING.with(|c| c.set(false));
        day_reactive::recover_from_panic();
        crate::notify_contained_panic();
    }
}

fn pump_events_inner() {
    // The tree borrow has ended by now: run the image releases that arrived while it was held.
    crate::image::flush_deferred_releases();
    // A new pump: bump the generation, then record any route change that a previous pump left
    // pending (a signal-bound sidebar/stack remount settles into NAV_STACK a tick after the pump
    // that triggered it, so the tail check below reads a stale route; this start check catches it
    // at the next pump boundary, still fresh enough to fold its triggering select/tap). §14.6.
    PUMP_GEN.with(|g| g.set(g.get() + 1));
    crate::nav::maybe_notify_route_change();
    loop {
        let item = EVENTS.with(|e| e.borrow_mut().pop_front());
        let Some((id, ev)) = item else { break };
        // Presentation answers are keyed by request id, not by tree node (docs/dialogs.md).
        if let Event::PresentResult { req, result } = ev {
            crate::present::resolve_presentation(req, result);
            continue;
        }
        // Image decodes/encodes are keyed by request id too (docs/images.md), for the same
        // reason presentation is: the answer belongs to the caller that asked, not to a node.
        if let Event::ImageDecoded { req, result } = ev {
            crate::image::resolve_image_decode(req, result);
            continue;
        }
        if let Event::ImageEncoded { req, result } = ev {
            crate::image::resolve_image_encode(req, result);
            continue;
        }
        // Canvas exports answer the caller too (docs/canvas.md "Exporting").
        if let Event::BitmapRendered { req, result } = ev {
            crate::image::resolve_bitmap_render(req, result);
            continue;
        }
        if let Event::PdfRendered { req, result } = ev {
            crate::image::resolve_pdf_render(req, result);
            continue;
        }
        // Menu actions are keyed by action id, not by tree node (§ menus).
        if let Event::MenuAction(action) = ev {
            crate::menu::dispatch_menu_action(action);
            continue;
        }
        // Toolbar values are keyed by action id too (docs/toolbars.md); borrowed, because the
        // payload owns a String and the arms below still need `ev`.
        if let Event::ToolbarChanged { action, value } = &ev {
            crate::toolbar::dispatch_toolbar_value(*action, value);
            continue;
        }
        // The platform's system back that no native container consumed, taken for the app's
        // own handlers while they arm it (docs/navigation.md "Handling the system Back").
        if id == day_spec::WINDOW_NODE && matches!(ev, Event::NavBack { .. }) {
            crate::nav::system_back();
            continue;
        }
        // Lifecycle phases are app-global, not keyed by tree node (docs/lifecycle.md).
        if let Event::Lifecycle(phase) = ev {
            crate::lifecycle::dispatch_lifecycle(phase);
            continue;
        }
        // Focus loss/gain pairing (docs/focus.md): when focus moves between two Day controls,
        // the loss and gain arrive as separate events. Dispatching the queued gain first lets a
        // shared group signal transition `Some(A)` → `Some(B)` without an observable `None`
        // (the loss handler only clears the signal if it still names its own control).
        if ev == Event::FocusChanged(false) {
            let paired = EVENTS.with(|e| {
                let mut q = e.borrow_mut();
                let gain = q
                    .iter()
                    .position(|(gid, gev)| *gid != id && *gev == Event::FocusChanged(true));
                gain.map(|i| q.remove(i).expect("indexed event"))
            });
            if let Some((gid, gev)) = paired {
                dispatch_focus_probe(gid, &gev);
                dispatch_to_node(gid, &gev);
            }
        }
        if let Event::FocusChanged(_) = ev {
            dispatch_focus_probe(id, &ev);
        }
        // Gestures pass through the shared recognizers (crate::gesture): one event may come
        // back as none (a disabled subtree, a withheld tap), itself, or several.
        for (id, ev) in crate::gesture::route(id, ev) {
            dispatch_to_node(id, &ev);
        }
    }
    day_reactive::flush_sync();
    // The route has settled now that every queued event is dispatched and reactive writes have
    // flushed. A sidebar click, a nav_link, a stack push, and a native back all change the route
    // by calling `navigate`/`pop` from an event handler, none of which pass back through
    // `enqueue_events`, so the event observer never sees them. Notifying here (deduped against
    // the last route) is how the recorder captures navigation regardless of what triggered it
    // (docs/navigation.md, §14.6).
    crate::nav::maybe_notify_route_change();
    // A handler re-arms as its `enabled` and its tabs' selections change; a gate no signal
    // reports (a document tab moved to its own window) is re-checked here, after every batch.
    crate::nav::sync_system_back();
}

/// The node that currently has the keyboard, as the platform last reported it. Keys follow
/// focus (docs/menus.md), so this is where a synthetic key has to land for a scripted run to
/// exercise the same route a real one does. `None` when nothing focusable holds it.
#[must_use]
pub fn focused_node() -> Option<RNode> {
    FOCUSED.with(std::cell::Cell::get)
}

/// Mirror a focus event into the node's dayscript probe (`assert_focused` reads it).
fn dispatch_focus_probe(id: NodeId, ev: &Event) {
    if let Event::FocusChanged(f) = ev {
        let node = id_to_rnode(id);
        with_tree(|t| t.set_probe_focused(node, *f));
    }
}

/// Imperatively scroll a `scroll` piece (docs/scroll.md): `node` is the scroll node for edge
/// and offset targets (`ScrollTarget::Id` ignores it and reveals the named element in its own
/// nearest scroll). Animated on-screen; dayscript uses the unanimated variant for determinism.
/// Call with no tree borrow held.
#[expect(
    clippy::needless_pass_by_value,
    reason = "public signature; callers build the target at the call site"
)]
pub fn scroll_to(node: RNode, target: ScrollTarget) {
    with_tree(|t| {
        t.scroll_to_target(node, &target, true);
    });
}

/// The patch that enables or disables a control of `kind`, for the kinds whose own patch
/// vocabulary has one.
fn enabled_patch(kind: day_spec::PieceKind, enabled: bool) -> Option<Box<dyn Any>> {
    use day_spec::props::{ButtonPatch, PickerPatch, SliderPatch, TextFieldPatch, TogglePatch};
    Some(if kind == kinds::BUTTON {
        Box::new(ButtonPatch::Enabled(enabled))
    } else if kind == kinds::TOGGLE {
        Box::new(TogglePatch::Enabled(enabled))
    } else if kind == kinds::SLIDER {
        Box::new(SliderPatch::Enabled(enabled))
    } else if kind == kinds::PICKER {
        Box::new(PickerPatch::Enabled(enabled))
    } else if kind == kinds::TEXT_FIELD {
        Box::new(TextFieldPatch::Enabled(enabled))
    } else {
        return None;
    })
}

/// Whether `patch` asks one of those controls to enable itself.
fn is_enable_patch(patch: &dyn Any) -> bool {
    use day_spec::props::{ButtonPatch, PickerPatch, SliderPatch, TextFieldPatch, TogglePatch};
    matches!(
        patch.downcast_ref::<ButtonPatch>(),
        Some(ButtonPatch::Enabled(true))
    ) || matches!(
        patch.downcast_ref::<TogglePatch>(),
        Some(TogglePatch::Enabled(true))
    ) || matches!(
        patch.downcast_ref::<SliderPatch>(),
        Some(SliderPatch::Enabled(true))
    ) || matches!(
        patch.downcast_ref::<PickerPatch>(),
        Some(PickerPatch::Enabled(true))
    ) || matches!(
        patch.downcast_ref::<TextFieldPatch>(),
        Some(TextFieldPatch::Enabled(true))
    )
}

/// Deliver an event the shared recognizers produced outside the pump (a timer's long press, a
/// single tap that waited out the double-tap interval), then flush, as the pump does.
pub(crate) fn dispatch_routed(id: NodeId, ev: &Event) {
    dispatch_to_node(id, ev);
    day_reactive::flush_sync();
}

/// Run one already-routed event through its node's handlers (the tail of the pump loop).
fn dispatch_to_node(id: NodeId, ev: &Event) {
    let node = if id == day_spec::WINDOW_NODE {
        with_tree(|t| t.root_node())
    } else {
        id_to_rnode(id)
    };
    // A gesture addressed to a piece's own node (a dayscript step by id, which names that node
    // wherever `.id` sits in the chain; a probe's emit) is delivered to the node that enabled
    // the gesture: the node itself, or the wrapper above it where `.padding(..).on_tap(..)`
    // registered its handler, as a native gesture on the inner view reaches the recognizer on
    // its superview. A natively delivered gesture already names that node, so nothing moves.
    let gesture = match ev {
        Event::Tap(_) => Some(day_spec::GestureKind::Tap),
        Event::LongPress(_) => Some(day_spec::GestureKind::LongPress),
        Event::DoubleTap(_) => Some(day_spec::GestureKind::DoubleTap),
        Event::Press { .. } => Some(day_spec::GestureKind::Press),
        Event::Touches(_) => Some(day_spec::GestureKind::Touches),
        Event::Drag { .. } => Some(day_spec::GestureKind::Drag),
        Event::Pan { .. } => Some(day_spec::GestureKind::Pan),
        Event::Pinch { .. } => Some(day_spec::GestureKind::Pinch),
        Event::Rotate { .. } => Some(day_spec::GestureKind::Rotate),
        Event::Hover { .. } => Some(day_spec::GestureKind::Hover),
        _ => None,
    };
    let node = match gesture.and_then(|k| with_tree(|t| t.gesture_target(node, k))) {
        Some(target) => target,
        None => node,
    };
    let mut handlers = with_tree(|t| t.handlers_for(node));
    // A key or a focus change the toolkit raised on a native view also reaches the layout-only
    // wrappers directly above it (the same element): `.frame(..).on_key(..)` listens on the
    // wrapper, while the platform delivers the key to the view. Only these two: a tap or a drag
    // already reaches the wrapper through `enable_gesture`'s descent, and would arrive twice.
    if matches!(ev, Event::Key(_) | Event::FocusChanged(_)) {
        with_tree(|t| {
            for w in t.wrappers_above(node) {
                handlers.extend(t.handlers_for(w));
            }
        });
    }
    if handlers.is_empty() {
        // A press routed to a node that no longer exists is a staleness bug somewhere
        // upstream (an element index, a native view outliving its node); surface it in
        // debug builds instead of dropping silently; alive-but-handlerless is normal.
        if cfg!(debug_assertions)
            && matches!(ev, Event::Pressed | Event::Tap(_))
            && !with_tree(|t| t.node_exists(node))
        {
            log::warn!("{ev:?} dropped — node {id:?} no longer exists (stale reference)");
        }
        return;
    }
    day_reactive::batch(|| {
        for h in &handlers {
            h(ev);
        }
    });
}

fn collect_menu_families(
    items: &[day_spec::MenuItem],
    families: &mut std::collections::BTreeSet<String>,
) {
    for item in items {
        match item {
            day_spec::MenuItem::Action { id: Some(id), .. } => {
                families.insert(crate::element_id::family_of(id).to_owned());
            }
            day_spec::MenuItem::Submenu { items, .. } => collect_menu_families(items, families),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tree_tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    /// A toolkit that records being dropped: the tree owns it, so it goes when the tree does.
    #[derive(Default)]
    struct Probe {
        dropped: Arc<AtomicBool>,
        label_baseline: Option<f64>,
        reads: usize,
        label_spacing: Option<LabelSpacing>,
        spacing_reads: Cell<usize>,
    }

    impl Drop for Probe {
        fn drop(&mut self) {
            self.dropped.store(true, Ordering::SeqCst);
        }
    }

    impl Toolkit for Probe {
        type Handle = ();
        fn realize(&mut self, _: PieceKind, _: &dyn Any, _: NodeId) -> Self::Handle {}
        fn release(&mut self, (): Self::Handle) {}
        fn insert(&mut self, (): &Self::Handle, (): &Self::Handle, _: usize) {}
        fn remove(&mut self, (): &Self::Handle, (): &Self::Handle) {
            panic!("test probe has no attached children to remove");
        }
        fn move_child(&mut self, (): &Self::Handle, (): &Self::Handle, _: usize) {}
        fn measure(&mut self, (): &Self::Handle, _: PieceKind, _: Proposal) -> Size {
            Size::new(96.0, 20.0)
        }
        fn metrics(&self) -> &'static ToolkitMetrics {
            &ToolkitMetrics {
                stack_spacing: 8.0,
                ..ToolkitMetrics::DEFAULT
            }
        }
        fn label_spacing(&self, (): &Self::Handle) -> Option<LabelSpacing> {
            self.spacing_reads.set(self.spacing_reads.get() + 1);
            self.label_spacing
        }
        fn first_baseline(&mut self, (): &Self::Handle, kind: PieceKind, _: Size) -> Option<f64> {
            self.reads += 1;
            if kind == kinds::LABEL {
                self.label_baseline
            } else {
                Some(12.0)
            }
        }
        fn set_frame(&mut self, (): &Self::Handle, _: Rect, _: Option<&AnimSpec>) {}
        fn set_input_traits(&mut self, (): &Self::Handle, _: &InputTraits) -> Option<Self::Handle> {
            None
        }
        fn set_event_sink(&mut self, _: EventSink) {}
        fn update(
            &mut self,
            (): &Self::Handle,
            _: &'static str,
            _: &dyn Any,
            _: Option<&AnimSpec>,
        ) {
        }
    }

    fn leaf(tree: &mut Tree<Probe>, kind: PieceKind) -> RNode {
        tree.create_node(
            kind,
            &(),
            Rc::new(crate::LeafLayout),
            Flex::default(),
            true,
            false,
            Scope::detached(),
        )
    }

    #[test]
    fn decorated_label_spacing_is_shared_between_passes_and_expires_with_its_font() {
        use crate::layout::{
            Axis, FillThrough, FrameLayout, PaddingLayout, StackLayout, measure_node,
        };
        let mut tree = Tree::new(Probe::default(), (), Size::ZERO);
        let root = tree.root();
        tree.nodes[root].layout = Rc::new(StackLayout {
            axis: Axis::Vertical,
            spacing: None,
            align: CrossAlign::Leading,
        });
        let top = leaf(&mut tree, kinds::LABEL);
        let bottom = leaf(&mut tree, kinds::LABEL);
        tree.attach(root, top);
        let padding = Rc::new(PaddingLayout {
            insets: Cell::new(Insets::symmetric(4., 0.)),
        });
        let wrappers: [Rc<dyn Layout>; 3] = [
            Rc::new(FrameLayout {
                width: Some(96.),
                height: None,
            }),
            padding.clone(),
            Rc::new(FillThrough),
        ];
        let mut parent = root;
        for layout in wrappers {
            let wrapper = tree.create_node(
                kinds::CONTAINER,
                &(),
                layout,
                Flex::default(),
                false,
                false,
                Scope::detached(),
            );
            tree.attach(parent, wrapper);
            parent = wrapper;
        }
        tree.attach(parent, bottom);
        let check = |tree: &mut Tree<Probe>, height, count| {
            for w in [130., 150.] {
                assert_eq!(
                    measure_node(tree, root, Proposal::new(Some(w), None)).height,
                    height
                );
            }
            assert_eq!(tree.toolkit.spacing_reads.get(), count);
        };
        // No native spacing preference is also a cacheable answer.
        check(&mut tree, 48., 2);
        tree.toolkit.label_spacing = Some(LabelSpacing::from_em(16., 2.));
        tree.invalidate_all_measurements();
        check(&mut tree, 42., 4);
        tree.toolkit.label_spacing = Some(LabelSpacing::from_em(16., 3.));
        tree.mark_needs_measure_impl(bottom);
        check(&mut tree, 43., 5);
        // A bottom inset leaves the top edge of the second label exposed.
        padding.insets.set(Insets::new(0., 4., 5., 4.));
        tree.mark_needs_measure_impl(parent);
        check(&mut tree, 48., 5);
        // In the opposite order the same inset masks the adjacent edge.
        padding.insets.set(Insets::new(5., 4., 0., 4.));
        tree.mark_needs_measure_impl(parent);
        check(&mut tree, 55., 5);
        // Vertical padding separates the labels. Only the first label's lower edge remains.
        padding.insets.set(Insets::all(4.));
        tree.mark_needs_measure_impl(parent);
        check(&mut tree, 58., 5);
        padding.insets.set(Insets::ZERO);
        tree.mark_needs_measure_impl(parent);
        check(&mut tree, 43., 5);
    }

    // A font or content change can move a baseline without resizing the label.
    #[test]
    fn same_size_baseline_expires_with_measurements() {
        use crate::layout::{baseline_node, measure_node};
        let mut tree = Tree::new(Probe::default(), (), Size::ZERO);
        let label = leaf(&mut tree, kinds::LABEL);
        let check = |tree: &mut Tree<Probe>, baseline, reads| {
            tree.toolkit.label_baseline = baseline;
            for _ in 0..2 {
                let size = measure_node(tree, label, Proposal::UNCONSTRAINED);
                assert_eq!(baseline_node(tree, label, size), baseline);
            }
            assert_eq!(tree.toolkit.reads, reads);
        };
        check(&mut tree, None, 1);
        tree.mark_needs_measure_impl(label);
        check(&mut tree, Some(12.0), 2);
        tree.invalidate_subtree(label);
        check(&mut tree, Some(15.0), 3);
        tree.invalidate_all_measurements();
        check(&mut tree, None, 4);
    }

    #[test]
    fn baseline_changes_inside_a_fixed_frame_can_resize_the_row() {
        use crate::layout::{Axis, FrameLayout, StackLayout, measure_node};
        let mut tree = Tree::new(Probe::default(), (), Size::ZERO);
        let row = tree.root();
        tree.nodes[row].layout = Rc::new(StackLayout {
            axis: Axis::Horizontal,
            spacing: Some(0.0),
            align: CrossAlign::FirstBaseline,
        });
        let frame = tree.create_node(
            kinds::CONTAINER,
            &(),
            Rc::new(FrameLayout {
                width: Some(96.0),
                height: Some(20.0),
            }),
            Flex::default(),
            false,
            true,
            Scope::detached(),
        );
        let label = leaf(&mut tree, kinds::LABEL);
        let field = leaf(&mut tree, kinds::TEXT_FIELD);
        tree.attach(row, frame);
        tree.attach(frame, label);
        tree.attach(row, field);
        tree.toolkit.label_baseline = Some(12.0);
        assert_eq!(
            measure_node(&mut tree, row, Proposal::UNCONSTRAINED),
            Size::new(192.0, 20.0)
        );
        tree.toolkit.label_baseline = Some(15.0);
        tree.mark_needs_measure_impl(label);
        assert_eq!(
            measure_node(&mut tree, row, Proposal::UNCONSTRAINED),
            Size::new(192.0, 23.0)
        );
        assert_eq!(tree.toolkit.reads, 3, "the unchanged field stays cached");
    }

    #[test]
    fn text_size_change_during_a_native_callback_remeasures_after_the_borrow() {
        use crate::layout::measure_node;
        let mut tree = Tree::new(Probe::default(), (), Size::ZERO);
        let label = leaf(&mut tree, kinds::LABEL);
        tree.attach(tree.root(), label);
        measure_node(&mut tree, label, Proposal::UNCONSTRAINED);
        install_tree(Box::new(tree));
        with_tree(|t| {
            crate::note_text_size_changed();
            assert_eq!(t.node_frame(label), None);
        });
        let placed = with_tree(|t| t.node_frame(label));
        uninstall_tree();
        assert_eq!(placed.map(|rect| rect.size), Some(Size::new(96.0, 20.0)));
    }

    fn install_probe(dropped: &Arc<AtomicBool>) {
        let tree = Tree::new(
            Probe {
                dropped: dropped.clone(),
                spacing_reads: Cell::new(0),
                ..Probe::default()
            },
            (),
            Size::new(0.0, 0.0),
        );
        install_tree(Box::new(tree));
    }

    /// The tree owns the toolkit's native widgets, and dropping those at thread exit runs the
    /// toolkit's callbacks against thread-locals that are already gone (a `GtkListBox` being
    /// emptied calls its header func; a panic there cannot unwind through C and aborts the
    /// process on the way out of a clean exit). So a thread's end must leak the tree.
    #[test]
    fn the_tree_is_not_dropped_when_its_thread_ends() {
        let dropped = Arc::new(AtomicBool::new(false));
        let d = dropped.clone();
        std::thread::spawn(move || install_probe(&d))
            .join()
            .expect("thread");
        assert!(
            !dropped.load(Ordering::SeqCst),
            "the thread-local destructor dropped the tree, and with it the native widgets"
        );
    }

    /// Explicit teardown is a different matter: tests and Android's remount take the tree down
    /// while every thread-local is alive, and that must still drop it.
    #[test]
    fn uninstall_still_drops_the_tree() {
        let dropped = Arc::new(AtomicBool::new(false));
        let d = dropped.clone();
        std::thread::spawn(move || {
            install_probe(&d);
            uninstall_tree();
            assert!(
                d.load(Ordering::SeqCst),
                "uninstall_tree must drop the tree"
            );
        })
        .join()
        .expect("thread");
    }

    #[test]
    fn removing_an_unattached_node_releases_without_native_detach() {
        let dropped = Arc::new(AtomicBool::new(false));
        let mut tree = Tree::new(
            Probe {
                dropped,
                spacing_reads: Cell::new(0),
                ..Probe::default()
            },
            (),
            Size::new(0.0, 0.0),
        );
        let scope = Scope::detached();
        let node = tree.create_node(
            "fixture.detached",
            &(),
            Rc::new(crate::LeafLayout),
            Flex::default(),
            true,
            false,
            scope,
        );
        tree.remove_subtree(node);
        assert!(!tree.node_exists(node));
        assert_eq!(
            tree.release_queue.len(),
            1,
            "the unattached native handle must still be released"
        );
        scope.dispose();
    }

    /// A posted closure that arrives while the tree is borrowed (a backend pumping its native
    /// loop from inside a tree method) must wait for the safe point rather than re-enter
    /// `with_tree` on the borrowed tree: the "`RefCell` already borrowed" the web view demo hit
    /// opening Browser Settings on WinUI while a second tab's poll kept posts in flight.
    #[test]
    fn a_post_during_a_tree_borrow_runs_at_the_safe_point() {
        std::thread::spawn(|| {
            install_probe(&Arc::new(AtomicBool::new(false)));
            let ran = Arc::new(AtomicBool::new(false));
            let r = ran.clone();
            with_tree(|_| {
                run_posted_or_defer(Box::new(move || {
                    // The deferred closure borrows the tree itself, as a reactive flush or an
                    // eval reply does; running it inside the outer borrow would panic here.
                    with_tree(|_| r.store(true, Ordering::SeqCst));
                }));
                assert!(!ran.load(Ordering::SeqCst), "ran inside the borrow");
            });
            assert!(
                ran.load(Ordering::SeqCst),
                "never ran after the borrow was released"
            );
            // With the tree free, the same door runs the closure immediately.
            let now = Arc::new(AtomicBool::new(false));
            let n = now.clone();
            run_posted_or_defer(Box::new(move || n.store(true, Ordering::SeqCst)));
            assert!(
                now.load(Ordering::SeqCst),
                "a post with the tree free must run at once"
            );
            uninstall_tree();
        })
        .join()
        .expect("thread");
    }
}
