// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

//! day-toolkit-arkui: the HarmonyOS Next **ArkUI** backend (target `harmony-arkui`; DESIGN.md §9).
//!
//! HarmonyOS has no AOSP layer; its UI framework is ArkUI. Day drives it through the **ArkUI
//! Native `NodeAPI`**, bound by openharmony-rs's `ohos-sys` (src/node.rs): every Piece becomes a
//! real `ArkUI_NodeHandle` (Text / Button / `TextInput` / Toggle / Slider / Stack), built natively
//! and mounted into an ArkTS `NodeContent` slot. The ArkTS host reaches the native side through
//! the NAPI module ohos-rs's `napi-ohos` registers (`src/host_api.rs`). Architecturally it mirrors
//! `day-toolkit-material`: a managed UI runtime (ArkTS) hosts the window, native code (Rust) builds the
//! tree, and **day owns absolute layout**: containers are `ARKUI_NODE_STACK` and each child gets
//! an explicit position + size (in vp = day points).
//!
//! Off HarmonyOS the crate is empty (`cfg(target_env = "ohos")`), so the workspace still
//! type-checks on the host.

#![allow(clippy::missing_safety_doc)]

#[cfg(target_env = "ohos")]
pub use imp::*;

#[cfg(target_env = "ohos")]
mod controls;

#[cfg(target_env = "ohos")]
mod anim;
#[cfg(target_env = "ohos")]
mod bridge;
#[cfg(target_env = "ohos")]
mod canvas;
#[cfg(target_env = "ohos")]
mod events;
#[cfg(target_env = "ohos")]
pub mod ext;
#[cfg(target_env = "ohos")]
mod fonts;
#[cfg(target_env = "ohos")]
mod gesture;
#[cfg(target_env = "ohos")]
mod hilog;
#[cfg(target_env = "ohos")]
mod host;
#[cfg(target_env = "ohos")]
mod host_api;
#[cfg(target_env = "ohos")]
mod images;
#[cfg(target_env = "ohos")]
mod list;
#[cfg(target_env = "ohos")]
mod main_thread;
/// Schedule a native piece callback after ArkUI has unwound the current event.
#[cfg(target_env = "ohos")]
pub use main_thread::post_local;
/// The ArkUI node API for standalone pieces (docs/extending.md): create a node, set its
/// attributes, register its events, and the raw bindings behind them.
#[cfg(target_env = "ohos")]
pub mod node;
// Pure arithmetic with no NDK in it, so it is also built for the host's unit tests.
#[cfg(any(target_env = "ohos", test))]
mod paint;
#[cfg(target_env = "ohos")]
mod resources;
#[cfg(target_env = "ohos")]
mod transfer;
#[cfg(target_env = "ohos")]
mod vsync;
#[cfg(target_env = "ohos")]
pub use ext::*;
/// The NDK's ArkUI bindings, for a piece that needs an attribute or event `node` does not wrap.
#[cfg(target_env = "ohos")]
pub use ohos_sys::arkui as arkui_sys;

// One pthread key for the whole crate (`day_reactive::tls_root!`): OpenHarmony's musl, like
// Android's bionic, allows a process 128, and Rust spends one per `thread_local!` static on
// these targets. Each module keeps its statics in a `tls_slots!` block named here.
#[cfg(target_env = "ohos")]
day_reactive::tls_root! {
    anim: crate::anim::TlsGroupSlots,
    canvas: crate::canvas::TlsGroupSlots,
    datetime: crate::controls::datetime::TlsGroupSlots,
    events: crate::events::TlsGroupSlots,
    fonts: crate::fonts::TlsGroupSlots,
    gesture: crate::gesture::TlsGroupSlots,
    host_api: crate::host_api::TlsGroupSlots,
    images: crate::images::TlsGroupSlots,
    imp: crate::imp::TlsGroupSlots,
    list: crate::list::TlsGroupSlots,
    main_thread: crate::main_thread::TlsGroupSlots,
    node: crate::node::TlsGroupSlots,
    pager: crate::controls::pager::TlsGroupSlots,
    spinner: crate::controls::spinner::TlsGroupSlots,
    transfer: crate::transfer::TlsGroupSlots,
    vsync: crate::vsync::TlsGroupSlots,
}

#[cfg(target_env = "ohos")]
mod imp {
    use std::cell::{Cell, RefCell};
    use std::collections::HashMap;
    use std::rc::Rc;

    use linkme::distributed_slice;

    use day_spec::props::*;
    use day_spec::{
        A11yProps, AnimSpec, Builtin, Cap, DrawOp, Event, EventSink, Font, FontSpec, GestureKind,
        NodeId, PieceKind, Platform, Point, Proposal, Rect, Registry, Renderer, Size, Support,
        Toolkit, WindowOptions, kinds,
    };

    use crate::node::{self, Handle};

    /// An `ArkUI_NodeHandle`. day owns the tree, so the raw pointer is the identity.
    #[derive(Clone, Copy, PartialEq, Eq, Hash)]
    pub struct AHandle(pub Handle);

    type Sink = Rc<dyn Fn(NodeId, Event)>;

    day_reactive::tls_slots! {
        imp;
        static BUTTON_INK: day_spec::sidetable::SideTable<u32> = day_spec::sidetable::SideTable::new();
        /// Each surface's gradient fill (linear, radial or conic) and the frame size it was last
        /// resolved against (docs/surfaces.md): `set_frame` resolves it again when the size
        /// changes, and an appearance switch when a stop is a dynamic ink.
        static SURFACE_GRADIENTS: day_spec::sidetable::SideTable<(day_spec::Paint, Size)> =
            day_spec::sidetable::SideTable::new();
        /// Surfaces whose fill comes from their realize-time role (a section card, a window
        /// ground): a `ContainerPatch::Surface` leaves that fill alone.
        static SURFACE_ROLE: day_spec::sidetable::SideTable<()> = day_spec::sidetable::SideTable::new();
        static BUTTON_CHILDREN: RefCell<HashMap<usize, Vec<AHandle>>> = RefCell::new(HashMap::new());
        /// Each button's style and selected state (`ButtonProps::selected`), so the selected
        /// look (the prominent fill) can give way to the button's own style again, and
        /// `read_native` can report the state as `checked`.
        static BUTTON_STYLE: RefCell<HashMap<usize, day_spec::props::ButtonStyleSpec>> = RefCell::new(HashMap::new());
        static BUTTON_SELECTED: RefCell<HashMap<usize, bool>> = RefCell::new(HashMap::new());
        /// Navigation state is keyed by host pointer; page keys are globally unique Day NodeIds.
        /// Each host owns its pending children and path. Creating another host must never
        /// clear a sibling tab's state or redirect its Back/search/title callbacks.
        static NAV_HOSTS: RefCell<HashMap<usize, u64>> = RefCell::new(HashMap::new());
        /// The primary window's toolbar (docs/toolbars.md) as Day's edits and patches left it:
        /// what the Navigation's title-bar actions are painted from.
        static WINDOW_BAR: RefCell<day_spec::ToolbarMirror> = RefCell::new(day_spec::ToolbarMirror::default());
        static NAV_ATTACHED: RefCell<HashMap<usize, Vec<(usize, u64)>>> = RefCell::new(HashMap::new());
        static NAV_OWNERS: RefCell<HashMap<u64, usize>> = RefCell::new(HashMap::new());
        static NAV_PUSHED: RefCell<HashMap<usize, u64>> = RefCell::new(HashMap::new());
        /// Keys whose NavDestination already disappeared (`nav_popped`) while the page is
        /// still mounted; its Remove must not touch the torn-down ArkTS content.
        static NAV_POPPED_KEYS: RefCell<std::collections::HashSet<u64>> =
            RefCell::new(std::collections::HashSet::new());
        /// Keys whose next `navPopped` acknowledges a Day-initiated pop (must not sync back
        /// as a native back). Keyed, not counted: a page pushed and popped within one frame
        /// never mounts, so ArkUI fires no disappear for it, and a counter would wait forever
        /// on an acknowledgment that never comes (the CI post-stack blank-screenshot wedge).
        static NAV_EXPECT_POP: RefCell<std::collections::HashSet<u64>> =
            RefCell::new(std::collections::HashSet::new());
        /// Rust's order of pushed page keys: what a `NavPatch::Popped` pops, so the pop
        /// handler knows which key it retired (ArkTS only reports keys on disappear).
        static NAV_STACK: RefCell<HashMap<usize, Vec<u64>>> = RefCell::new(HashMap::new());
        /// NAV_PAGE node ptr → day NodeId (recorded at realize; consumed by insert/push).
        static NAV_PAGE_IDS: RefCell<HashMap<usize, u64>> = RefCell::new(HashMap::new());
        /// The page search field (docs/search.md) as each navigation host last drew it, by the
        /// host's day id: `(page, prompt, text)`, `page` the destination key it rides, -1 for the
        /// host's root page. A host without an entry shows none.
        static PAGE_SEARCH: RefCell<HashMap<u64, (i64, String, String)>> = RefCell::new(HashMap::new());
        static SINK: RefCell<Option<Sink>> = const { RefCell::new(None) };
        /// The window root Stack + content size, set by [`init`] before `run`.
        static ROOT: RefCell<Option<(AHandle, Size)>> = const { RefCell::new(None) };
        /// Dark mode (docs/localization + theming): resolved once at init. DAY_THEME (the CI
        /// forced theme) wins, else DAY_ARKUI_DARK (the system color mode the ArkTS host reports
        /// via setEnv before start()). ArkUI's C-API nodes do not re-theme hardcoded colors, so
        /// every neutral day-toolkit-arkui paint branches on this flag.
        static IS_DARK: Cell<bool> = const { Cell::new(false) };
        /// Slider NodeId → (min, max), so ArkUI's 0..100 maps back to day's range. Keyed by the
        /// id, not the node pointer, because the change event carries only the id: a
        /// pointer-keyed map missed there, and every drag landed in the fallback 0..1.
        static SLIDER_RANGE: RefCell<HashMap<u64, (f64, f64)>> = RefCell::new(HashMap::new());
        /// ArkTS-built piece nodes (docs/extending.md): wrapper Stack ptr → (day NodeId, the
        /// ArkTS FrameNode inside it). Release detaches the FrameNode, sends the ArkTS side its
        /// disposal (ArkTS owns that node), and disposes only the native wrapper.
        static PIECE_NODES: RefCell<HashMap<usize, (u64, usize)>> = RefCell::new(HashMap::new());
        /// ArkTS picker size by wrapper: Some(chrome) is a menu, None is a segmented row.
        /// Both reserve room for every option, so selecting another label never resizes them.
        static MENU_PICKER_SIZE: RefCell<HashMap<usize, (Option<f64>, Size)>> = RefCell::new(HashMap::new());
        /// The size each ArkTS piece was last told it has (see `set_frame`), by wrapper handle.
        static PIECE_FRAME: RefCell<HashMap<usize, Size>> = RefCell::new(HashMap::new());
        /// The paints that follow the color mode (see [`themed`] and [`paint_ink`]), by the
        /// node whose lifetime bounds them: each owner's (node, paint, tone).
        static THEMED: RefCell<HashMap<usize, Vec<(usize, Paint, Tone)>>> =
            RefCell::new(HashMap::new());
        /// The system theme's role colors per color mode (`[light, dark]`), read once through
        /// the ArkTS arm (`host::system_colors`); `None` until first asked.
        static SYSTEM_COLORS: RefCell<[Option<[Option<u32>; day_spec::SystemColor::COUNT]>; 2]> =
            const { RefCell::new([None, None]) };
        /// The palette of the current color mode, built from [`SYSTEM_COLORS`] and Day's
        /// fallbacks: what every ink this backend applies resolves against.
        static PALETTE: Cell<Option<day_spec::Palette>> = const { Cell::new(None) };
        // Text-area (min_lines, max_lines, line height in vp) by handle, for the measure band
        // (docs/textarea.md).
        static TEXTAREA_LINES: RefCell<HashMap<usize, (u32, u32, f64)>> =
            RefCell::new(HashMap::new());
        /// A NAV_MENU row's synthetic click id → (menu node, row index). A tap on a menu row is a
        /// plain NODE_ON_CLICK, so we register it against a fresh synthetic id and translate the
        /// click back into `SelectionChanged(index)` against the menu host (day-toolkit-material does the
        /// same with a per-row listener). See [`on_event`].
        static MENU_ROWS: RefCell<HashMap<u64, (NodeId, i64)>> = RefCell::new(HashMap::new());
        /// NAV_MENU scroll node ptr → its day NodeId, so `NavMenuPatch::Items` (which only gets
        /// the handle) can rebuild the rows against the right menu id, and `release` can purge
        /// the menu's synthetic-row entries from [`MENU_ROWS`].
        static NAV_MENU_IDS: RefCell<HashMap<usize, NodeId>> = RefCell::new(HashMap::new());
        /// Monotonic synthetic-id counter for menu rows (kept out of day's NodeId space by using the
        /// high bit, which day-core never allocates).
        static SYNTH: Cell<u64> = const { Cell::new(1u64 << 63) };
        /// List host node ptr → its day NodeId, so `attach_list` (which only gets the handle) can
        /// key the source by the id the native adapter callbacks report.
        static LIST_NODE: RefCell<HashMap<usize, u64>> = RefCell::new(HashMap::new());
        /// List host NodeId → its injected row-pull source (docs/list.md).
        /// Programmatic selection per list (docs/list.md `ListPatch::Selected`): the list
        /// module paints from this at bind and on a sync (`list::paint_selection`).
        static LIST_SELECTED: RefCell<HashMap<u64, std::collections::BTreeSet<usize>>> =
            RefCell::new(HashMap::new());
        /// Lists with a posted reload not yet run (see the Reload arm): one data change often
        /// fires several watches (shape + expansion + selection), and back-to-back
        /// ReloadAllItems bursts dropped adapter ADDs, so coalesce to one per drain.
        static LIST_RELOAD_PENDING: RefCell<std::collections::HashSet<usize>> =
            RefCell::new(std::collections::HashSet::new());
        /// Control/label handle → day node, for echo cells and rebuilt link spans (a patch
        /// sees only the handle; the event carries only the node).
        static CTRL_NODE: RefCell<HashMap<usize, u64>> = RefCell::new(HashMap::new());
        /// Programmatic-set echo cells (§4.4): ArkUI fires onChange for programmatic sets
        /// too, so a value day just wrote comes straight back as a change event, and a
        /// two-way binding then re-writes the app state (on Day-Sketch, phantom "style"
        /// undo units on every selection change). The cell holds the last programmatic
        /// value; a matching event is the echo and is swallowed, a differing one is the
        /// user and clears the cell.
        static TEXT_ECHO: RefCell<HashMap<u64, String>> = RefCell::new(HashMap::new());
        /// Text inputs and areas, by day node (docs/textfield.md, docs/textarea.md). ArkUI has
        /// no read-only attribute, so the backend refuses edits itself; see [`InputField`].
        static INPUT_FIELDS: RefCell<HashMap<u64, InputField>> = RefCell::new(HashMap::new());
        static SLIDER_ECHO: RefCell<HashMap<u64, f64>> = RefCell::new(HashMap::new());
        /// Toggle gates (§4.4), by day node. A value-match cell is not enough for a switch:
        /// ArkUI can report a programmatic set late, after day has already written the
        /// opposite value, and that stale event flipped the app state back. So a native
        /// change reaches the app only when the user touched or keyed the switch since
        /// day's last write; any other differing event is stale and the switch is repainted.
        static TOGGLE_GATE: RefCell<HashMap<u64, ToggleGate>> = RefCell::new(HashMap::new());
        static LIST_SOURCES: RefCell<HashMap<u64, day_spec::ListSource>> =
            RefCell::new(HashMap::new());
        /// Node ids with a Tap gesture (docs/shapes.md): a NODE_ON_CLICK on these emits `Event::Tap`
        /// (not `Event::Pressed`), which is how a canvas/shape `.on_tap` (e.g. day-piece-rating's
        /// stars) receives taps on ArkUI. See [`Toolkit::enable_gesture`] + [`on_event`].
        static TAP_NODES: RefCell<std::collections::HashSet<u64>> =
            RefCell::new(std::collections::HashSet::new());
        /// Tap-node handle ptr → its node id, so `release` (which only gets the handle) can drop the
        /// matching TAP_NODES entry (else a recycling list would grow the set unbounded).
        static TAP_HANDLES: RefCell<HashMap<usize, u64>> = RefCell::new(HashMap::new());
        /// Each label's paragraph attributes and whether it wraps, kept so a font change can
        /// recompute the spacing and line height it scales (`apply_paragraph`).
        static LABEL_PARA: day_spec::sidetable::SideTable<(day_spec::props::LabelParagraph, bool)> =
            day_spec::sidetable::SideTable::new();
        /// How many disabled subtree roots hold each node disabled (`set_subtree_enabled`).
        static SUBTREE_DISABLED: day_spec::sidetable::SideTable<u32> =
            day_spec::sidetable::SideTable::new();
        /// Menu buttons (`set_button_menu`, docs/menus.md "Menu buttons"): node id → button
        /// handle ptr. The NDK has no menu to bind, so a press reports `Event::ContextMenu` at the
        /// button's bottom-leading corner and day-pieces presents the composed menu there.
        static MENU_BUTTONS: RefCell<HashMap<u64, usize>> = RefCell::new(HashMap::new());
        /// Fullscreen covers (docs/cover.md): handle ptr → day NodeId. A cover's frame is
        /// native-owned (full window while presented), so `set_frame` skips these.
        static COVER_NODES: RefCell<HashMap<usize, u64>> = RefCell::new(HashMap::new());
        /// Covers presented as half sheets (`CoverProps::half`, docs/cover.md): the bottom
        /// half of the cover layer.
        static COVER_HALF: RefCell<std::collections::HashSet<usize>> =
            RefCell::new(std::collections::HashSet::new());
        /// A cover's current native parent (its parked tree slot, or the dedicated cover
        /// layer while presented). Presenting re-homes it, so removals must target this.
        static COVER_PARENTS: RefCell<HashMap<usize, usize>> = RefCell::new(HashMap::new());
        /// Covers currently presented (topped on the cover layer). Separate from
        /// COVER_PARENTS, which records the parked tree slot; on the cover-fallback
        /// tier (docs/windows.md) that slot is the root itself, so parent-comparison cannot
        /// stand in for presented-ness.
        static COVER_PRESENTED: RefCell<std::collections::HashSet<usize>> =
            RefCell::new(std::collections::HashSet::new());
        /// The root-page Stack + its size, kept for the app's lifetime (unlike [`ROOT`],
        /// which `run` consumes).
        static ROOT_KEEP: Cell<Option<(usize, f64, f64)>> = const { Cell::new(None) };
        /// Separate host slot above ArkTS Navigation; the root page is below NavDestinations.
        static COVER_ROOT: Cell<Option<(usize, f64, f64)>> = const { Cell::new(None) };
        /// Whether day-core armed the system back for the app's handlers
        /// ([`Toolkit::set_system_back`]): the entry page's `onBackPress` consumes the back.
        static SYSTEM_BACK: Cell<bool> = const { Cell::new(false) };
        /// Nav transitions in flight, for [`Toolkit::ui_idle`] (dayscript screenshots wait on
        /// it): pushed page keys awaiting their destination's first area report, and popped
        /// page keys awaiting their `navPopped` acknowledgment. Both hold only keys whose
        /// native event is still coming: a pop retires its own pending-push entry (a
        /// never-mounted page reports neither), and only lands in the pending-pop set when
        /// the page had mounted.
        static NAV_PENDING_PUSH: RefCell<std::collections::HashSet<u64>> =
            RefCell::new(std::collections::HashSet::new());
        static NAV_PENDING_POP: RefCell<std::collections::HashSet<u64>> =
            RefCell::new(std::collections::HashSet::new());
        /// Each `scroll()`'s backend-owned content Stack (scroll ptr → stack ptr), sized by
        /// `set_scroll_content`. Day's content nodes are layout-only (no native child of
        /// their own), and an ArkUI Scroll whose children are absolutely-placed leaves
        /// measures a content extent of 0, so offsets clamp to nothing and neither touch nor
        /// programmatic scrolling moves. `insert`/`remove` re-route the scroll's day
        /// children into the container so the Scroll measures the real extent.
        static SCROLL_CONTENT: RefCell<HashMap<usize, usize>> = RefCell::new(HashMap::new());

        /// Each picker wheel's live selection, so a change of options can keep it: the
        /// range attribute is set whole, and the selected index goes with it. A
        /// [`SideTable`], so the backend's release sweep drops a dead picker's entry.
        static PICKER_SELECTED: day_spec::sidetable::SideTable<usize> =
            day_spec::sidetable::SideTable::new();

        /// Every live suite, by host node pointer. Suites nest (a tab whose page holds tabs of
        /// its own), so each host keeps its own pages, bar and layout.
        static NAV_SUITES: RefCell<HashMap<usize, NavSuite>> = RefCell::new(HashMap::new());
        /// The suite whose rows have not arrived yet: its host is realized before its sidebar
        /// page, so the next navigation menu realized is that suite's, and no later one is.
        static SUITE_AWAITING_MENU: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
        /// Each suite's navigation menu (menu node → suite host), for a data-driven rows patch.
        static MENU_SUITE: RefCell<HashMap<u64, usize>> = RefCell::new(HashMap::new());

        /// Secondary window roots (docs/windows.md): (day node, the window's Stack node
        /// pointer): the multiton DayWindowAbility instances' content.
        static SECONDARY: RefCell<Vec<(u64, usize)>> = const { RefCell::new(Vec::new()) };
        /// Each window's display state as the ArkTS host last reported it, keyed by the node its
        /// `WindowStateChanged` goes to (`WINDOW_NODE` for the primary): what a declined
        /// request reports back (docs/windows.md "Window properties").
        static WINDOW_STATES: RefCell<HashMap<u64, day_spec::WindowState>> = RefCell::new(HashMap::new());
        /// `BitmapId` → what the decode reported (docs/images.md). Only the METADATA lives here;
        /// the pixels are the image module's, in a pixelmap registry under the same id.
        static BITMAP_INFO: RefCell<HashMap<u64, day_spec::BitmapInfo>> =
            RefCell::new(HashMap::new());
        /// Whether `ensure_canvas_fonts` has run in this process.
        static CANVAS_FONTS_REGISTERED: Cell<bool> = const { Cell::new(false) };
    }

    /// Height of the composed bottom bar, in vp (HarmonyOS's tab-bar metric).
    const NAV_BAR_H: f64 = 56.0;
    /// The rail's width (Medium): an icon over a short label per destination.
    const NAV_RAIL_W: f64 = 80.0;
    /// The sidebar's width (Expanded): an icon beside a label per destination.
    const NAV_SIDEBAR_W: f64 = 240.0;

    /// Where a suite draws its rows, by the host's width (docs/size-classes.md): the bottom bar
    /// of a phone, a rail on a portrait tablet, a sidebar on a landscape one. The same
    /// resident-page model at every width (the pieces layer lowers `Tabs` and the chrome is
    /// this backend's own), which is what Material's navigation suite and iOS 18's tab sidebar
    /// do natively.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum SuitePlacement {
        Bottom,
        Rail,
        Sidebar,
    }

    fn suite_placement(width: f64) -> SuitePlacement {
        // The width classes' own boundaries (docs/size-classes.md): Compact < 600, Medium < 840.
        if width < 600.0 {
            SuitePlacement::Bottom
        } else if width < 840.0 {
            SuitePlacement::Rail
        } else {
            SuitePlacement::Sidebar
        }
    }

    /// The navigation suite (`NavPresentation::Tabs`): resident pages over a bottom bar.
    ///
    /// ArkUI's native node set has no tab container (`ARKUI_NODE_TABS` is an ArkTS-only
    /// component, and the NDK exposes a swiper at most), so the bar is composed from the same
    /// primitives every other Day piece is built from (docs/navigation.md). One implementation,
    /// the platform's own metrics, and the rows keep their meaning: a bar item reports through
    /// the same synthetic-click table a sidebar row uses, so a tap is one event either way.
    struct NavSuite {
        documents: bool,
        pages: AHandle,
        bar: AHandle,
        /// Destination pages in bar order; index i is the `Select(i)` index.
        items: Vec<(AHandle, NodeId)>,
        /// The bar's item nodes, so a rebuild can take the old ones out first.
        bar_items: Vec<AHandle>,
        bar_inks: Vec<(Handle, Paint, usize)>,
        selected: usize,
        /// The pages area, so a page joining later can be sized without waiting for a resize.
        page_size: Size,
        /// Where the rows are drawn now; a width crossing a class boundary rebuilds the bar.
        placement: SuitePlacement,
        /// The rows the bar was last filled from, so a placement change can refill it.
        menu: Option<NodeId>,
        labels: Vec<String>,
        icons: Vec<Option<String>>,
    }

    fn next_synth() -> u64 {
        SYNTH.with(|c| {
            let v = c.get();
            c.set(v + 1);
            v
        })
    }

    /// The staged image for a name (docs/vectors.md): a vector's SVG (recolorable), else the
    /// raster PNG, as a `resource://RAWFILE` URI.
    fn named_image(name: &str) -> (String, bool) {
        let svg = format!("day/{name}.svg");
        if crate::resources::rawfile_exists(&svg) {
            (format!("resource://RAWFILE/{svg}"), true)
        } else {
            (format!("resource://RAWFILE/day/{name}.png"), false)
        }
    }

    /// An icon node for a nav row or bar item: a vector tinted with `tint` or the themed
    /// secondary color, a raster drawn as authored.
    fn row_icon(owner: usize, name: &str, tint: Option<day_spec::Ink>, size: f64) -> AHandle {
        let icon = new_node(node::IMAGE);
        let (src, is_vector) = named_image(name);
        node::set_image_src(icon.0, &src);
        if is_vector {
            match tint {
                Some(c) => paint_ink(owner, icon.0, Paint::ImageFill, c),
                None => themed(owner, icon.0, Paint::ImageFill, 0x9900_0000, 0x99FF_FFFF),
            }
        }
        node::set_image_fit(icon.0, 0);
        node::set_size(icon.0, size, size);
        icon
    }

    /// Build the bar's items from the host's rows: an icon over a label per destination, each
    /// registering a synthetic click that reports `SelectionChanged(i)` against the menu node.
    fn suite_fill_bar(
        host: usize,
        menu: NodeId,
        items: &[String],
        icons: &[Option<String>],
        selected: usize,
    ) {
        NAV_SUITES.with(|c| {
            let mut c = c.borrow_mut();
            let Some(suite) = c.get_mut(&host) else {
                return;
            };
            suite.menu = Some(menu);
            suite.labels = items.to_vec();
            suite.icons = icons.to_vec();
            if suite.documents {
                return;
            }
            let placement = suite.placement;
            for old in std::mem::take(&mut suite.bar_items) {
                node::remove_child(suite.bar.0, old.0);
                // Removed alone, every refill (a retitled or re-badged row) left the old cells,
                // their icons and their labels allocated.
                node::dispose_tree(old.0);
            }
            suite.bar_inks.clear();
            forget_themed(host);
            // The bar's ground, kept across refills.
            themed(
                host,
                suite.bar.0,
                Paint::Background,
                0xFFF1_F3F5,
                0xFF1C_1C1E,
            );
            for (i, title) in items.iter().enumerate() {
                // A bottom bar's and a rail's cell stacks the icon over the label; a sidebar's
                // row puts them side by side, the way the rows list draws them.
                let cell = new_node(if placement == SuitePlacement::Sidebar {
                    node::ROW
                } else {
                    node::COLUMN
                });
                let synth = next_synth();
                MENU_ROWS.with(|m| m.borrow_mut().insert(synth, (menu, i as i64)));
                // The selected destination takes the accent; the rest the secondary label color,
                // which is how a HarmonyOS bottom bar reads.
                let on = i == selected;
                let (tint_light, tint_dark) = if on {
                    accent_pair()
                } else {
                    (0x9900_0000, 0x99FF_FFFF)
                };
                let mut child = 0;
                if let Some(Some(name)) = icons.get(i) {
                    let icon = new_node(node::IMAGE);
                    let (src, is_vector) = named_image(name);
                    node::set_image_src(icon.0, &src);
                    if is_vector {
                        themed(host, icon.0, Paint::ImageFill, tint_light, tint_dark);
                        suite.bar_inks.push((icon.0, Paint::ImageFill, i));
                    }
                    node::set_image_fit(icon.0, 0);
                    node::set_size(icon.0, 24.0, 24.0);
                    if placement == SuitePlacement::Sidebar {
                        node::set_margin(icon.0, 8.0);
                    }
                    node::insert_child(cell.0, icon.0, child);
                    child += 1;
                }
                let label = new_node(node::TEXT);
                node::set_text(label.0, title);
                node::set_font_size(
                    label.0,
                    if placement == SuitePlacement::Sidebar {
                        15.0
                    } else {
                        10.0
                    },
                );
                themed(host, label.0, Paint::Font, tint_light, tint_dark);
                suite.bar_inks.push((label.0, Paint::Font, i));
                node::insert_child(cell.0, label.0, child);
                match placement {
                    // The bar's cells share its width.
                    SuitePlacement::Bottom => node::set_flex_grow(cell.0, 1.0),
                    SuitePlacement::Rail => node::set_size(cell.0, NAV_RAIL_W, 64.0),
                    SuitePlacement::Sidebar => node::set_size(cell.0, NAV_SIDEBAR_W, 48.0),
                }
                node::register_event(cell.0, node::EV_CLICK, synth);
                node::insert_child(suite.bar.0, cell.0, i as i32);
                suite.bar_items.push(cell);
            }
        });
    }

    /// Lay the suite out inside `size` and tell every page how much room it has.
    ///
    /// The pages area and the bar are sized here rather than by day-core, which sees one host
    /// node and gives it one frame: the same division of labor every other backend's native
    /// nav container performs for itself.
    fn suite_layout(host: usize, size: Size) {
        // The rows' placement follows the width. A change swaps the bar for one of the other
        // orientation (a Row for the bottom bar, a Column for a rail or sidebar) and refills
        // it from the rows it was last given; the pages never notice beyond their new frame.
        let placement = suite_placement(size.width);
        let refill = NAV_SUITES.with(|c| {
            let mut c = c.borrow_mut();
            let suite = c.get_mut(&host)?;
            if suite.documents || suite.placement == placement {
                return None;
            }
            suite.placement = placement;
            for old in std::mem::take(&mut suite.bar_items) {
                node::remove_child(suite.bar.0, old.0);
                node::dispose_tree(old.0);
            }
            suite.bar_inks.clear();
            node::remove_child(host as Handle, suite.bar.0);
            node::dispose(suite.bar.0);
            let bar = new_node(if placement == SuitePlacement::Bottom {
                node::ROW
            } else {
                node::COLUMN
            });
            if placement == SuitePlacement::Sidebar {
                // Rows start at the leading edge, like the list they stand in for.
                node::set_i32(
                    bar.0,
                    ohos_sys::arkui::native_node::ArkUI_NodeAttributeType::NODE_COLUMN_ALIGN_ITEMS,
                    ohos_sys::arkui::native_type::ArkUI_HorizontalAlignment::ARKUI_HORIZONTAL_ALIGNMENT_START.0 as i32,
                );
            }
            node::insert_child(host as Handle, bar.0, 1);
            suite.bar = bar;
            suite
                .menu
                .map(|menu| (menu, suite.labels.clone(), suite.icons.clone(), suite.selected))
        });
        if let Some((menu, labels, icons, selected)) = refill {
            suite_fill_bar(host, menu, &labels, &icons, selected);
            suite_select(host, selected);
        }
        let reports: Vec<(NodeId, Size)> = NAV_SUITES.with(|c| {
            let mut c = c.borrow_mut();
            let Some(suite) = c.get_mut(&host) else {
                return Vec::new();
            };
            let (page_x, page, bar) = if suite.documents {
                (0.0, size, (0.0, 0.0, 0.0, 0.0))
            } else {
                match placement {
                    SuitePlacement::Bottom => {
                        let page = Size::new(size.width, (size.height - NAV_BAR_H).max(0.0));
                        (0.0, page, (0.0, page.height, size.width, NAV_BAR_H))
                    }
                    SuitePlacement::Rail => (
                        NAV_RAIL_W,
                        Size::new((size.width - NAV_RAIL_W).max(0.0), size.height),
                        (0.0, 0.0, NAV_RAIL_W, size.height),
                    ),
                    SuitePlacement::Sidebar => (
                        NAV_SIDEBAR_W,
                        Size::new((size.width - NAV_SIDEBAR_W).max(0.0), size.height),
                        (0.0, 0.0, NAV_SIDEBAR_W, size.height),
                    ),
                }
            };
            suite.page_size = page;
            node::set_frame(suite.pages.0, page_x, 0.0, page.width, page.height);
            node::set_frame(suite.bar.0, bar.0, bar.1, bar.2, bar.3);
            suite
                .items
                .iter()
                .map(|(h, id)| {
                    node::set_size(h.0, page.width, page.height);
                    (*id, page)
                })
                .collect()
        });
        for (id, size) in reports {
            emit(id, Event::FrameChanged(size));
        }
    }

    /// Show destination `i` and hide the rest (the resident-page switch, docs/navigation.md).
    fn suite_select(host: usize, i: usize) {
        NAV_SUITES.with(|c| {
            let mut c = c.borrow_mut();
            let Some(suite) = c.get_mut(&host) else {
                return;
            };
            suite.selected = i;
            forget_themed(host);
            themed(
                host,
                suite.bar.0,
                Paint::Background,
                0xFFF1_F3F5,
                0xFF1C_1C1E,
            );
            for &(node, paint, index) in &suite.bar_inks {
                let (light, dark) = if index == i {
                    accent_pair()
                } else {
                    (0x9900_0000, 0x99FF_FFFF)
                };
                themed(host, node, paint, light, dark);
            }
            for (n, (h, _)) in suite.items.iter().enumerate() {
                node::set_visibility(h.0, n == i);
            }
        });
    }

    /// Build a `NAV_MENU`: a scrollable column of conventional navigation rows (an optional
    /// leading icon, leading-aligned label, trailing chevron, hairline separators, the
    /// HarmonyOS settings-list idiom), not buttons. Each row's tap becomes a synthetic click
    /// that [`on_event`] translates to `SelectionChanged(index)` against `menu`.
    ///
    /// Icons (docs/vectors.md): a vector name resolves to its staged rawfile SVG
    /// (`day/<name>.svg`), which ArkUI renders natively and `NODE_IMAGE_FILL_COLOR` recolors:
    /// the row's tint when given, else a secondary theme foreground. A raster name falls
    /// back to `day/<name>.png`, drawn as authored (fill color has no effect on rasters).
    #[allow(clippy::too_many_arguments)]
    fn build_nav_menu(
        menu: NodeId,
        items: &[String],
        icons: &[Option<String>],
        tints: &[Option<day_spec::Ink>],
        badges: &[Option<String>],
        badge_icons: &[Option<String>],
        badge_tints: &[Option<day_spec::Ink>],
        sections: &[Option<String>],
    ) -> AHandle {
        let scroll = new_node(node::SCROLL);
        let col = build_nav_menu_rows(
            menu,
            items,
            icons,
            tints,
            badges,
            badge_icons,
            badge_tints,
            sections,
        );
        node::insert_child(scroll.0, col.0, 0);
        // The rows column is owned content: registering it here lets `NavMenuPatch::Items`
        // swap it wholesale and `release` dispose it with the scroll.
        SCROLL_CONTENT.with(|m| m.borrow_mut().insert(scroll.0 as usize, col.0 as usize));
        NAV_MENU_IDS.with(|m| m.borrow_mut().insert(scroll.0 as usize, menu));
        scroll
    }

    /// The rows column for a `NAV_MENU` (see [`build_nav_menu`]): registers one synthetic click
    /// id per row in [`MENU_ROWS`]. Rebuilt wholesale on `NavMenuPatch::Items`.
    ///
    /// A section title (docs/navigation.md) is a plain text node ahead of its group's first row.
    /// It registers no click id, so [`MENU_ROWS`] keeps Day's own row indices however many titles
    /// sit above a row, and the hairline a title replaces is left out.
    #[allow(clippy::too_many_arguments)]
    fn build_nav_menu_rows(
        menu: NodeId,
        items: &[String],
        icons: &[Option<String>],
        tints: &[Option<day_spec::Ink>],
        badges: &[Option<String>],
        badge_icons: &[Option<String>],
        badge_tints: &[Option<day_spec::Ink>],
        sections: &[Option<String>],
    ) -> AHandle {
        let col = new_node(node::COLUMN);
        let owner = col.0 as usize;
        let mut pos = 0;
        for (i, title) in items.iter().enumerate() {
            if let Some(Some(section)) = sections.get(i) {
                let heading = new_node(node::TEXT);
                node::set_text(heading.0, section);
                node::set_font_size(heading.0, 14.0);
                themed(owner, heading.0, Paint::Font, 0x9900_0000, 0x99FF_FFFF);
                node::style_nav_heading(heading.0, pos == 0);
                node::insert_child(col.0, heading.0, pos);
                pos += 1;
            }
            // A Row (vertically centered children) carries the whole-row click target.
            let row = new_node(node::ROW);
            let label = new_node(node::TEXT);
            let chevron = new_node(node::TEXT);
            let synth = next_synth();
            MENU_ROWS.with(|m| m.borrow_mut().insert(synth, (menu, i as i64)));
            let mut child = 0;
            if let Some(Some(name)) = icons.get(i) {
                let icon = row_icon(owner, name, tints.get(i).copied().flatten(), 20.0);
                node::set_margin(icon.0, 4.0);
                node::insert_child(row.0, icon.0, child);
                child += 1;
            }
            node::set_text(label.0, title);
            node::set_font_size(label.0, 16.0);
            themed(owner, label.0, Paint::Font, TEXT_LIGHT, TEXT_DARK);
            node::set_flex_grow(label.0, 1.0);
            node::set_text(chevron.0, "\u{203a}");
            node::set_font_size(chevron.0, 20.0);
            themed(owner, chevron.0, Paint::Font, 0x4D00_0000, 0x66FF_FFFF);
            node::insert_child(row.0, label.0, child);
            // The trailing status glyph (docs/navigation.md), between the growing label and the
            // chevron so it sits at the row's end without displacing the disclosure arrow.
            let mut after_label = child + 1;
            if let Some(text) = badges
                .get(i)
                .and_then(|v| v.as_deref())
                .filter(|v| !v.is_empty())
            {
                let count = new_node(node::TEXT);
                node::set_text(count.0, text);
                node::set_font_size(count.0, 14.0);
                themed(owner, count.0, Paint::Font, 0x9900_0000, 0x99FF_FFFF);
                node::set_margin(count.0, 4.0);
                node::insert_child(row.0, count.0, after_label);
                after_label += 1;
            }
            if let Some(Some(name)) = badge_icons.get(i) {
                let badge = row_icon(owner, name, badge_tints.get(i).copied().flatten(), 16.0);
                node::set_margin(badge.0, 4.0);
                node::insert_child(row.0, badge.0, after_label);
                after_label += 1;
            }
            node::insert_child(row.0, chevron.0, after_label);
            node::style_row(row.0, 52.0);
            node::register_event(row.0, node::EV_CLICK, synth);
            node::insert_child(col.0, row.0, pos);
            pos += 1;
            if i + 1 < items.len() && !matches!(sections.get(i + 1), Some(Some(_))) {
                let sep = new_node(node::STACK);
                themed(owner, sep.0, Paint::Separator, 0x1400_0000, 0x24FF_FFFF);
                node::insert_child(col.0, sep.0, pos);
                pos += 1;
            }
        }
        col
    }

    /// Re-encode a decoded bitmap (docs/images.md).
    ///
    /// A free function rather than the duty's body so each refusal reads as an early return
    /// instead of another copy of the same emit.
    fn encode_bitmap(
        id: day_spec::BitmapId,
        spec: &day_spec::EncodeSpec,
    ) -> Result<Vec<u8>, day_spec::ImageError> {
        use day_spec::ImageFormat as F;
        let mime = match spec.format {
            F::Png => "image/png",
            F::Jpeg => "image/jpeg",
            // The image packer writes nothing else here; `encode_formats` says so up front.
            _ => return Err(day_spec::ImageError::Encode),
        };
        if !BITMAP_INFO.with(|m| m.borrow().contains_key(&id.0)) {
            return Err(day_spec::ImageError::Gone);
        }
        // OpenHarmony takes quality as 0..=100; none means the format's own default.
        let quality = spec
            .quality
            .map(|q| (q.clamp(0.0, 1.0) * 100.0).round() as u32);
        crate::images::encode(id.0, mime, quality).ok_or(day_spec::ImageError::Encode)
    }

    /// Point an image node at an [`day_spec::ImageSource`] (docs/images.md): shared by realize
    /// and the `Source` patch, so a swap loads exactly what a fresh realize would have.
    ///
    /// Named is the staged-rawfile path: a vector's SVG first (docs/vectors.md), then the PNG.
    /// Bytes and Decoded need no file at all. `tint` recolors any of them by its own alpha
    /// (docs/images.md "Tinting"); `None` leaves whatever tint the node already has, so a
    /// source swap keeps it.
    /// Whether a named source resolves to a staged SVG: the form a template glyph takes.
    fn arkui_image_is_svg(source: &day_spec::ImageSource) -> bool {
        match source {
            day_spec::ImageSource::Named(named) => {
                crate::resources::rawfile_exists(&format!("day/{named}.svg"))
            }
            _ => false,
        }
    }

    fn arkui_apply_image_source(
        n: Handle,
        source: &day_spec::ImageSource,
        tint: Option<day_spec::Ink>,
    ) {
        match source {
            day_spec::ImageSource::Named(named) => {
                let svg = format!("day/{named}.svg");
                if crate::resources::rawfile_exists(&svg) {
                    node::set_image_src(n, &format!("resource://RAWFILE/{svg}"));
                } else if !named.is_empty() {
                    node::set_image_src(n, &format!("resource://RAWFILE/day/{named}.png"));
                }
            }
            day_spec::ImageSource::Bytes(bytes) => crate::images::node_set_bytes(n, bytes),
            day_spec::ImageSource::Decoded(id) => crate::images::node_set_bitmap(n, id.0),
        }
        if let Some(t) = tint {
            paint_ink(n as usize, n, Paint::ImageTint, t);
        }
    }

    /// Give a surface its gradient fill for a frame of `size` (docs/surfaces.md), each stop's ink
    /// resolved for the current color mode. Before the first frame arrives the unit square
    /// stands in, which is already exact for a vertical or horizontal linear gradient and a
    /// centered radial or conic one.
    ///
    /// Linear: the gradient's unit points resolve against the frame, and ArkUI takes an angle
    /// and stops along its own line, so both depend on the frame's shape. Radial: ArkUI's
    /// circle (`NODE_RADIAL_GRADIENT`), the radius along the frame's shorter side
    /// (`paint::radial_circle`). Conic: ArkUI's sweep gradient (`NODE_SWEEP_GRADIENT`), the
    /// start angle folded into the stops (`paint::sweep_stops`).
    fn apply_surface_gradient(n: Handle, fill: &day_spec::Paint, size: Size) {
        let palette = palette_now();
        let resolve = |stops: &[(f64, day_spec::Ink)]| -> Vec<(f64, u32)> {
            stops
                .iter()
                .map(|(at, c)| (*at, argb(c.resolve(&palette))))
                .collect()
        };
        let narrow = |stops: Vec<(f64, u32)>| -> Vec<(f32, u32)> {
            stops.into_iter().map(|(at, c)| (at as f32, c)).collect()
        };
        let (w, h) = if size.width > 0.0 && size.height > 0.0 {
            (size.width, size.height)
        } else {
            (1.0, 1.0)
        };
        match fill {
            day_spec::Paint::Linear(g) => {
                let (angle, stops) = crate::paint::css_linear_gradient(
                    (g.start.x, g.start.y),
                    (g.end.x, g.end.y),
                    &resolve(&g.stops),
                    w,
                    h,
                );
                node::set_linear_gradient(n, angle, &stops);
            }
            day_spec::Paint::Radial(g) => {
                let (cx, cy, r) =
                    crate::paint::radial_circle((g.center.x, g.center.y), g.radius, w, h);
                let stops = crate::paint::spanning(&narrow(resolve(&g.stops)));
                node::set_radial_gradient(n, cx, cy, r, &stops);
            }
            day_spec::Paint::Conic(g) => {
                let stops =
                    crate::paint::sweep_stops(g.start.degrees() as f32, &narrow(resolve(&g.stops)));
                node::set_sweep_gradient(
                    n,
                    (g.center.x * w) as f32,
                    (g.center.y * h) as f32,
                    &stops,
                );
            }
            day_spec::Paint::Solid(_) => {}
        }
    }

    /// Style a surface from its props (docs/surfaces.md): fill, corners, border, shadow and
    /// clipping. What realize runs on a `fresh` node, and what `ContainerPatch::Surface` runs
    /// again on the same node, where every field is set or cleared, never left as it was. Each
    /// ink is recorded to follow the appearance (see [`paint_ink`]).
    fn apply_surface(n: Handle, p: &ContainerProps, fresh: bool) {
        let owner = n as usize;
        // A role's own fill (a section card, a window ground) is realize-time and stays.
        if !SURFACE_ROLE.with(|m| m.contains(owner)) && (p.fill.is_some() || !fresh) {
            apply_fill(n, p.fill.as_ref(), None);
        }
        if fresh && p.corner_radius <= 0.0 && p.border.is_none() && p.shadow.is_none() && !p.clips {
            return;
        }
        // NODE_BORDER_RADIUS in vp rounds this node's own background, and with it the
        // gradient, the border, the shadow and the clip. A selection of corners is the
        // attribute's four-value form.
        if p.corners == day_spec::Corners::ALL {
            node::set_corner_radius(n, p.corner_radius.max(0.0));
        } else {
            node::set_corner_radii(
                n,
                crate::paint::border_radii(p.corners.bits(), p.corner_radius.max(0.0) as f32),
            );
        }
        if let Some(b) = p.border.filter(|b| b.width > 0.0) {
            // Inside the frame (an ArkUI size includes its border) and painted after the
            // children, so over the content (docs/surfaces.md "Rules"). Day places children by
            // absolute position, so the border's inset of ArkUI's content box moves nothing.
            node::set_border(n, b.width, ink_argb(b.color));
            if b.color.is_dynamic() {
                remember(owner, n, Paint::BorderColor, Tone::Ink(b.color));
            } else {
                forget_paint(owner, n, Paint::BorderColor);
            }
        } else {
            forget_paint(owner, n, Paint::BorderColor);
            node::clear_border(n);
        }
        if let Some(s) = p.shadow {
            // The node's own shadow: any color, blur and offset, in the shape of its
            // rounded rectangle, outside layout and hit testing. ArkUI takes the blur radius
            // in vp and the offsets in px (`NODE_CUSTOM_SHADOW` in native_node.h).
            let paint = move || {
                let color = ink_argb(s.color);
                if color >> 24 == 0 {
                    node::clear_shadow(n);
                    return;
                }
                let density = node::density();
                node::set_shadow(
                    n,
                    crate::paint::shadow_radius_px(s.blur, density) / density as f32,
                    (s.dx * density) as f32,
                    (s.dy * density) as f32,
                    color,
                );
            };
            paint();
            repaint_with(
                owner,
                n,
                Paint::Shadow,
                s.color.is_dynamic(),
                Rc::new(paint),
            );
        } else {
            forget_paint(owner, n, Paint::Shadow);
            node::clear_shadow(n);
        }
        // `.corner_radius` wraps the piece, whose fill is an inner node, so rounding shows only
        // when this node clips it; a patch that stops clipping stops it here.
        node::set_clip(n, p.clips);
    }

    /// A surface's fill (docs/surfaces.md): a solid ink as the background color (under `anim`,
    /// the color animates), a gradient over a clear background (at once), or nothing.
    fn apply_fill(n: Handle, fill: Option<&day_spec::Paint>, anim: Option<&AnimSpec>) {
        let owner = n as usize;
        match fill {
            Some(day_spec::Paint::Solid(ink)) => {
                let ink = *ink;
                if SURFACE_GRADIENTS.with(|m| m.remove(owner)).is_some() {
                    forget_paint(owner, n, Paint::Gradient);
                    node::clear_gradients(n);
                }
                crate::anim::animate(n, crate::anim::Channel::Background, anim, move || {
                    node::set_bg_color(n, ink_argb(ink));
                });
                if ink.is_dynamic() {
                    remember(owner, n, Paint::Background, Tone::Ink(ink));
                } else {
                    forget_paint(owner, n, Paint::Background);
                }
            }
            Some(gradient) => {
                forget_paint(owner, n, Paint::Background);
                crate::anim::animate(n, crate::anim::Channel::Background, None, move || {
                    node::set_bg_color(n, 0);
                });
                node::clear_gradients(n);
                // Kept so `set_frame` can resolve it against each new size; the size it was
                // last resolved at carries over from the fill it replaces.
                let size = SURFACE_GRADIENTS
                    .with(|m| m.get(owner))
                    .map_or_else(Size::default, |(_, size)| size);
                apply_surface_gradient(n, gradient, size);
                SURFACE_GRADIENTS.with(|m| m.insert(owner, (gradient.clone(), size)));
                repaint_with(
                    owner,
                    n,
                    Paint::Gradient,
                    gradient.is_dynamic(),
                    Rc::new(move || {
                        if let Some((g, size)) = SURFACE_GRADIENTS.with(|m| m.get(owner)) {
                            apply_surface_gradient(n, &g, size);
                        }
                    }),
                );
            }
            None => {
                forget_paint(owner, n, Paint::Background);
                if SURFACE_GRADIENTS.with(|m| m.remove(owner)).is_some() {
                    forget_paint(owner, n, Paint::Gradient);
                    node::clear_gradients(n);
                }
                // A fill going away goes at once (docs/tween.md rule 8).
                crate::anim::animate(n, crate::anim::Channel::Background, None, move || {
                    node::set_bg_color(n, 0);
                });
            }
        }
    }

    pub fn emit(id: NodeId, ev: Event) {
        let sink = SINK.with(|s| s.borrow().clone());
        if let Some(sink) = sink {
            sink(id, ev);
        }
    }

    /// Emit `ev` on the next loop turn: for events produced inside a toolkit duty (which runs
    /// under the tree borrow, so a synchronous emit would re-enter it).
    fn post_emit(id: NodeId, ev: Event) {
        crate::main_thread::post_local(Box::new(move || emit(id, ev)));
    }

    /// Pieces whose component exists only in ArkTS (docs/extending.md).
    ///
    /// The ArkUI C node API has no node kind for the declarative `Web` or `Map` components, so a
    /// piece wrapping one ships an `.ets` (staged into the hvigor project by `day build`) that
    /// builds it in a `BuilderNode`; this module mounts that `FrameNode` in a native Stack and hands
    /// the Stack back as an [`AHandle`] Day mounts like any other node.
    ///
    /// The wrapper is what makes Day's layout reach the component. The C API refuses to set
    /// attributes on a BuilderNode-generated node (`ARKUI_ERROR_CODE_NOT_SUPPROTED_FOR_ARKTS_NODE`),
    /// so `set_frame` on the `FrameNode` itself was silently dropped: the component kept ArkUI's
    /// default layout, filling its parent from (0, 0) and covering the siblings Day had laid out
    /// around it (the web view over its URL bar). Day positions and sizes the wrapper, which it
    /// created, and the component fills it. `props`, `cmd`, and `arg` are opaque strings the piece
    /// defines; the bridge stays generic, so a new piece needs no host change.
    pub mod piece {
        use super::{AHandle, PIECE_NODES, node};
        use day_spec::NodeId;

        /// Build the ArkTS component registered for `kind`. A null handle means no ArkTS piece
        /// factory is registered (or it declined `kind`); the caller should fall back to Day's
        /// placeholder leaf, exactly as an unregistered renderer does.
        #[must_use]
        pub fn make(kind: day_spec::PieceKind, id: NodeId, props: &str) -> AHandle {
            try_make(kind, id, props).unwrap_or_else(|| {
                // No ArkTS module claimed the kind (or building it threw). Hand back a real empty
                // node, never a null handle: the tree mounts this like any leaf, and a null would
                // take its whole parent's layout down instead of leaving one blank rectangle.
                // Reported so `assert_no_placeholders` sees it, exactly like a missing renderer.
                day_spec::placeholder::report(kind, "arkui");
                super::new_node(node::STACK)
            })
        }

        /// [`make`], answering `None` where no ArkTS module claims `kind`, for a caller with a
        /// native fallback of its own (the menu-style picker keeps the wheel on a host too old
        /// to register its `Select`).
        #[must_use]
        pub fn try_make(kind: &str, id: NodeId, props: &str) -> Option<AHandle> {
            let h = crate::host_api::piece_make(kind, id.0, props);
            if h.is_null() {
                return None;
            }
            let wrapper = super::new_node(node::STACK);
            node::add_child(wrapper.0, h);
            // Remembered so `release` can send the ArkTS side its disposal, and so it knows
            // NOT to dispose the ArkTS-owned node itself.
            PIECE_NODES.with(|m| {
                m.borrow_mut()
                    .insert(wrapper.0 as usize, (id.0, h as usize))
            });
            Some(wrapper)
        }

        /// Whether `h` is an ArkTS-built piece node.
        pub(crate) fn is_piece(h: &AHandle) -> bool {
            PIECE_NODES.with(|m| m.borrow().contains_key(&(h.0 as usize)))
        }

        /// Send a command to a piece's ArkTS component. Takes the handle rather than the node id
        /// because that is what a `Renderer`'s `update` is handed; the id it was made with is
        /// remembered here. A handle that isn't an ArkTS piece node is a no-op.
        pub fn update(h: &AHandle, cmd: &str, arg: &str) {
            let Some((id, _)) = PIECE_NODES.with(|m| m.borrow().get(&(h.0 as usize)).copied())
            else {
                return;
            };
            crate::host_api::piece_update(id, cmd, arg);
        }
    }

    /// day `Color` (0..1 components) → ArkUI ARGB `u32`.
    fn argb(c: day_spec::Color) -> u32 {
        let f = |x: f64| (x.clamp(0.0, 1.0) * 255.0).round() as u32;
        (f(c.a) << 24) | (f(c.r) << 16) | (f(c.g) << 8) | f(c.b)
    }

    /// Semantic [`Font`] → a vp point size (ArkUI's default length unit is vp ≈ day points).
    /// Public for standalone pieces (docs/extending.md), which resolve the same scale.
    #[must_use]
    pub fn font_vp(f: FontSpec) -> f64 {
        match f.style {
            Font::LargeTitle => 34.0,
            Font::Title => 28.0,
            Font::Title2 => 22.0,
            Font::Title3 => 20.0,
            #[expect(
                clippy::match_same_arms,
                reason = "one row per text style, in the order of the type scale it mirrors"
            )]
            Font::Headline => 17.0,
            Font::Body => 17.0,
            Font::Callout => 16.0,
            Font::Subheadline => 15.0,
            Font::Footnote => 13.0,
            Font::Caption => 12.0,
            Font::Caption2 => 11.0,
            Font::System(pt) | Font::Custom(_, pt) => pt,
        }
    }

    /// A label's font size in fp: its style's size times its own scale
    /// ([`FontSpec::resolved_points`]). ArkUI's fp follows the system text size itself.
    fn label_fp(f: FontSpec) -> f64 {
        f.resolved_points(font_vp(f))
    }

    /// ArkUI's font feature string for `spec` (`"tnum" on, "smcp" on`), empty for none.
    fn feature_string(spec: FontSpec) -> String {
        spec.feature_tags()
            .iter()
            .map(|tag| format!("\"{tag}\" on"))
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// ArkUI's line style for a Day decoration style: every style has a native form.
    fn decoration_style(
        style: day_spec::DecorationStyle,
    ) -> ohos_sys::arkui::native_type::ArkUI_TextDecorationStyle {
        use ohos_sys::arkui::native_type::ArkUI_TextDecorationStyle as S;
        match style {
            day_spec::DecorationStyle::Single => S::ARKUI_TEXT_DECORATION_STYLE_SOLID,
            day_spec::DecorationStyle::Double => S::ARKUI_TEXT_DECORATION_STYLE_DOUBLE,
            day_spec::DecorationStyle::Dotted => S::ARKUI_TEXT_DECORATION_STYLE_DOTTED,
            day_spec::DecorationStyle::Wavy => S::ARKUI_TEXT_DECORATION_STYLE_WAVY,
        }
    }

    /// A label's paragraph (docs/text.md): the line limit (one line when it does not wrap), the
    /// truncation mode, and the letter spacing and line height, both multiples of the label's
    /// font size, which is read back from the node so a font change recomputes them.
    fn apply_paragraph(n: Handle, para: day_spec::props::LabelParagraph, wraps: bool) {
        use ohos_sys::arkui::native_node::ArkUI_NodeAttributeType as Attr;
        let _ = LABEL_PARA.with(|t| t.insert(n as usize, (para, wraps)));
        let size = f64::from(node::get_f32(n, Attr::NODE_FONT_SIZE, 0).unwrap_or(17.0));
        let lines = if wraps { para.max_lines } else { 1 };
        let spacing = (para.letter_spacing.is_finite() && para.letter_spacing != 0.0)
            .then_some((para.letter_spacing * size) as f32);
        let height = (para.line_height.is_finite() && para.line_height > 0.0)
            .then_some((para.line_height * size) as f32);
        node::label_paragraph(n, lines, para.truncation, spacing, height);
    }

    /// Apply a `Font::Custom` family (§18.4): the family was registered by the
    /// platform/harmony scaffold's `EntryAbility` (from rawfile `day/fonts.json`), so `NODE_FONT_FAMILY` resolves it
    /// by name; ArkUI falls back to the default family when it doesn't.
    fn apply_font_attrs(n: Handle, spec: FontSpec) {
        if let Font::Custom(family, _) = spec.style {
            node::set_font_family(n, family);
        }
        // Tabular figures, small capitals, old-style figures. Set unconditionally (an empty
        // string clears it) so a label that stops asking for them goes back on the next patch.
        node::set_font_feature(n, &feature_string(spec));
        // Weight and italic, also unconditional. An explicit weight wins; otherwise the style's
        // own (a headline is semibold, as on Android and Apple).
        let weight = spec.weight.unwrap_or(match spec.style {
            Font::Headline => day_spec::FontWeight::Semibold,
            _ => day_spec::FontWeight::Regular,
        });
        node::set_font_weight_style(n, i32::from(weight.css()), spec.italic);
    }

    /// Rebuild a label's SPAN children from its runs (docs/text-runs.md).
    ///
    /// ArkUI is the one backend where runs are child NODES rather than attributes on one widget: a
    /// styled Text is a small subtree. Day's own layout still treats the label as a leaf, because
    /// ArkUI measures the spans itself and reports the Text's size.
    ///
    /// A span's colors are concrete, so runs with a pair or a role among their inks (a link's
    /// `SystemColor::Link` included) are rebuilt on every appearance switch.
    fn set_label_runs(n: Handle, text: &str, runs: &[day_spec::TextRun]) {
        let id = CTRL_NODE.with(|m| m.borrow().get(&(n as usize)).copied());
        if runs.is_empty() {
            forget_paint(n as usize, n, Paint::Runs);
            // Plain text goes back on the Text itself; `runs_begin` cleared it when runs arrived.
            // Any spans go first: a Text still holding them would keep drawing them.
            node::label_runs_clear(n);
            node::set_text(n, text);
            return;
        }
        let dynamic = runs.iter().any(|r| {
            r.link.is_some()
                || [r.color, r.background]
                    .into_iter()
                    .chain(
                        [&r.underline, &r.strikethrough].map(|d| d.as_ref().and_then(|d| d.color)),
                    )
                    .flatten()
                    .any(day_spec::Ink::is_dynamic)
        });
        let (owned_text, owned_runs) = (text.to_owned(), runs.to_vec());
        repaint_with(
            n as usize,
            n,
            Paint::Runs,
            dynamic,
            Rc::new(move || set_label_runs(n, &owned_text, &owned_runs)),
        );
        node::label_runs_begin(n);
        let add = |slice: &str, run: Option<&day_spec::TextRun>| {
            let mut style = node::RunStyle::default();
            if let Some(r) = run {
                // The span's size is absolute in ArkUI, so a relative scale multiplies against
                // the size this run's own style resolves to: the same `font_vp` ramp the label
                // itself uses.
                let base_fp = font_vp(r.font);
                let scale_permille = (r.font.scale * 1000.0).round() as i32;
                if scale_permille != 1000 && scale_permille > 0 && base_fp > 0.0 {
                    style.size_fp = Some(base_fp * f64::from(scale_permille) / 1000.0);
                }
                style.bold = r
                    .font
                    .weight
                    .is_some_and(|w| w >= day_spec::FontWeight::Semibold);
                style.italic = r.font.italic;
                style.monospace = r.font.monospace;
                let line =
                    |d: &day_spec::Decoration| (decoration_style(d.style), d.color.map(ink_argb));
                style.strikethrough = r.strikethrough.as_ref().map(line);
                style.underline = r.underline.as_ref().map(line);
                let features = feature_string(r.font);
                style.features = (!features.is_empty()).then_some(features);
                style.color = r.color.map(ink_argb);
                style.background = r.background.map(ink_argb);
                if r.link.is_some() {
                    // SPAN click handlers do not supply link styling: the theme's link color,
                    // while preserving an author's explicit run color.
                    style
                        .color
                        .get_or_insert_with(|| ink_argb(day_spec::SystemColor::Link.into()));
                    style
                        .underline
                        .get_or_insert((decoration_style(day_spec::DecorationStyle::Single), None));
                }
            }
            let link = id.zip(run.and_then(|r| r.link.as_deref()));
            node::label_runs_add(n, slice, &style, link);
        };
        let mut at = 0usize;
        for r in runs {
            let Some(styled) = text.get(r.range.clone()) else {
                continue;
            };
            if r.range.start > at
                && let Some(plain) = text.get(at..r.range.start)
            {
                add(plain, None);
            }
            add(styled, Some(r));
            at = r.range.end;
        }
        if let Some(tail) = text.get(at..) {
            add(tail, None);
        }
    }

    fn clear_button_content(n: AHandle) {
        if let Some(children) = BUTTON_CHILDREN.with(|m| m.borrow_mut().remove(&(n.0 as usize))) {
            if let Some(root) = children.first() {
                node::remove_child(n.0, root.0);
                for child in children.iter().skip(1) {
                    node::remove_child(root.0, child.0);
                }
            }
            for child in children.into_iter().rev() {
                node::dispose(child.0);
            }
        }
    }

    /// An icon as an image URI ArkUI loads: a standard symbol staged into the app's sandbox
    /// cache (a file URI, since `NODE_IMAGE_SRC` reads a bare path as the name of a bundled asset:
    /// "`GetAsset` failed"), or a bundled image from the app's rawfiles.
    fn icon_source(icon: &day_spec::Icon) -> Option<String> {
        match icon {
            day_spec::Icon::Symbol(s) => day_spec::resource::stage_symbol_svg(*s)
                .map(|p| format!("file://{}", p.to_string_lossy())),
            day_spec::Icon::Image(name) => {
                let vector = crate::resources::rawfile_exists(&format!("day/{name}.svg"));
                let raster = crate::resources::rawfile_exists(&format!("day/{name}.png"));
                (vector || raster).then(|| {
                    format!(
                        "resource://RAWFILE/day/{name}.{}",
                        if vector { "svg" } else { "png" }
                    )
                })
            }
        }
    }

    fn apply_button_content(
        n: AHandle,
        title: &str,
        icon: Option<&day_spec::Icon>,
        icon_only: bool,
    ) {
        clear_button_content(n);
        let source = icon.and_then(icon_source);
        node::set_a11y_text(n.0, title);
        node::set_button_label(n.0, if source.is_some() { "" } else { title });
        if let Some(source) = source {
            let ink = BUTTON_INK
                .with(|m| m.get(n.0 as usize))
                .unwrap_or(0xFFFF_FFFF);
            let row = new_node(node::ROW);
            let image = new_node(node::IMAGE);
            let mut children = vec![row, image];
            node::set_image_src(image.0, &source);
            node::set_image_fill(image.0, ink);
            node::set_size(image.0, 20.0, 20.0);
            node::insert_child(row.0, image.0, 0);
            if !icon_only {
                let label = new_node(node::TEXT);
                node::set_text(label.0, &format!("  {title}"));
                node::set_font_color(label.0, ink);
                node::insert_child(row.0, label.0, 1);
                children.push(label);
            }
            node::insert_child(n.0, row.0, 0);
            BUTTON_CHILDREN.with(|m| m.borrow_mut().insert(n.0 as usize, children));
        }
    }

    /// `ButtonProps::selected`: ArkUI's Button has no checked state, so the selected look is
    /// the prominent fill and ink over the button's own style, which deselecting restores.
    fn apply_button_selected(n: Handle, on: bool) {
        BUTTON_SELECTED.with(|m| {
            m.borrow_mut().insert(n as usize, on);
        });
        let style = BUTTON_STYLE
            .with(|m| m.borrow().get(&(n as usize)).copied())
            .unwrap_or_default();
        apply_button_style(n, style);
    }

    fn apply_button_style(n: Handle, style: day_spec::props::ButtonStyleSpec) {
        use day_spec::props::ButtonStyleSpec as S;
        BUTTON_STYLE.with(|m| {
            m.borrow_mut().insert(n as usize, style);
        });
        let selected = BUTTON_SELECTED
            .with(|m| m.borrow().get(&(n as usize)).copied())
            .unwrap_or(false);
        let (fill, ink, border) = match style {
            _ if selected => (0xFF33_7DFF, 0xFFFF_FFFF, 0.0),
            S::Automatic | S::Compact | S::Plain => (0, 0xFF33_7DFF, 0.0),
            S::Bordered => (0, 0xFF33_7DFF, 1.0),
            S::Prominent => (0xFF33_7DFF, 0xFFFF_FFFF, 0.0),
            S::Tinted(c) => (
                ink_argb(c),
                argb(S::on_tint(c.resolve(&palette_now()))),
                0.0,
            ),
        };
        // A tint that is a pair or a role restyles the button on an appearance switch; the
        // style is read back from `BUTTON_STYLE` then, so a later style change wins.
        let dynamic = matches!(style, S::Tinted(c) if c.is_dynamic()) && !selected;
        repaint_with(
            n as usize,
            n,
            Paint::Button,
            dynamic,
            Rc::new(move || {
                if let Some(style) = BUTTON_STYLE.with(|m| m.borrow().get(&(n as usize)).copied()) {
                    apply_button_style(n, style);
                }
            }),
        );
        BUTTON_INK.with(|m| {
            m.insert(n as usize, ink);
        });
        BUTTON_CHILDREN.with(|m| {
            if let Some(children) = m.borrow().get(&(n as usize)) {
                if let Some(image) = children.get(1) {
                    node::set_image_fill(image.0, ink);
                }
                if let Some(label) = children.get(2) {
                    node::set_font_color(label.0, ink);
                }
            }
        });
        // Reset all style attributes, including when changing away from a tint or border.
        // Keep the native button so press, focus, accessibility and disabled behavior survive.
        node::set_bg_color(n, fill);
        node::set_font_color(n, ink);
        node::set_button_border(n, border, ink);
    }

    fn new_node(kind: ohos_sys::arkui::native_node::ArkUI_NodeType) -> AHandle {
        AHandle(if kind == node::IMAGE {
            node::create_image()
        } else {
            node::create(kind)
        })
    }

    /// The ArkTS hosts for menu and segmented pickers (DaySelect.ets).
    const MENU_PICKER_KIND: &str = "day.picker.menu";
    const SEGMENTED_PICKER_KIND: &str = "day.picker.segmented";

    /// A menu picker's props and `options` command: the selected index (empty to keep the
    /// current one), then each option, 0x1F-separated (DaySelect.ets parses it). An option can't
    /// contain the separator, a control character no label carries; one that does loses it
    /// rather than splitting.
    fn select_props(selected: Option<usize>, options: &[String]) -> String {
        let mut out = selected.map_or_default(|i| i.to_string());
        for o in options {
            out.push('\u{1F}');
            out.extend(o.chars().filter(|c| *c != '\u{1F}'));
        }
        out
    }

    /// The application's color mode changed (docs/settings.md): repaint every paint that
    /// follows it for the new mode, then let `dark_mode()` readers recolor. The system theme's
    /// colors are read again, in case the theme itself changed, and a change there repaints
    /// even when the mode did not.
    fn appearance_changed(dark: bool) {
        let before = palette_now();
        SYSTEM_COLORS.with(|c| *c.borrow_mut() = [None, None]);
        PALETTE.with(|p| p.set(None));
        let after = palette_for(before.dark);
        repaint_themed(dark, after != before);
        day_core::note_appearance_changed();
    }

    /// The animation scale changed under the app (docs/accessibility.md): day-core re-reads
    /// `reduce_motion()` and re-gates its transitions.
    fn motion_changed() {
        day_core::note_motion_changed();
    }

    /// Move `IS_DARK` to `dark`, repainting every theme-following paint if it changed (or
    /// `force`, when the theme's colors changed under the same mode).
    fn repaint_themed(dark: bool, force: bool) {
        if IS_DARK.with(|d| d.replace(dark)) == dark && !force {
            return;
        }
        PALETTE.with(|p| p.set(None));
        state_tint(dark);
        // A snapshot: a repaint can record its paint again (a label's runs, a tinted button).
        let paints: Vec<(usize, Paint, Tone)> =
            THEMED.with(|t| t.borrow().values().flatten().cloned().collect());
        for (n, paint, tone) in paints {
            tone.apply(n as Handle, paint);
        }
    }

    /// The system theme's color for `role` in one color mode, read once per mode.
    fn system_argb(role: day_spec::SystemColor, dark: bool) -> Option<u32> {
        SYSTEM_COLORS.with(|c| {
            let mut c = c.borrow_mut();
            let slot = &mut c[usize::from(dark)];
            if slot.is_none() {
                *slot = Some(
                    crate::host::system_colors(dark)
                        .unwrap_or([None; day_spec::SystemColor::COUNT]),
                );
            }
            slot.and_then(|colors| colors[usize::from(role.wire())])
        })
    }

    /// Every role in one color mode: the app's tint for the accent where it declares one, the
    /// system theme's color where it has one, and Day's own pair (`SystemColor::fallback`)
    /// where it has none.
    fn palette_for(dark: bool) -> day_spec::Palette {
        day_spec::Palette {
            dark,
            colors: day_spec::SystemColor::ALL.map(|role| match app_tint() {
                Some(tint) if role == day_spec::SystemColor::Accent => tint.of(dark),
                _ => system_argb(role, dark).map_or_else(|| role.fallback(dark), color_of),
            }),
        }
    }

    /// The app's tint (`Day.toml [app] tint`, docs/color.md "The app tint"), read once.
    fn app_tint() -> Option<day_spec::Tint> {
        thread_local! {
            static TINT: std::cell::OnceCell<Option<day_spec::Tint>> =
                const { std::cell::OnceCell::new() };
        }
        TINT.with(|t| *t.get_or_init(day_core::app_tint))
    }

    /// State the tint for one color mode as the theme's brand color, which the native controls
    /// draw with. Nothing where the app declares none.
    fn state_tint(dark: bool) {
        if let Some(tint) = app_tint() {
            crate::host::set_tint(tint.of(dark));
        }
    }

    /// The accent this backend paints by hand (a tab bar's selected destination), for the light
    /// and the dark color mode as `0xAARRGGBB`: the app's tint, else HarmonyOS's own blue.
    fn accent_pair() -> (u32, u32) {
        app_tint().map_or((0xFF00_7DFF, 0xFF3E_9BFF), |tint| {
            (argb(tint.light), argb(tint.dark))
        })
    }

    /// A selected list cell's fill: the accent of the current color mode at 20% alpha.
    pub(crate) fn selection_fill() -> u32 {
        let accent = app_tint().map_or(0xFF0A_59F7, |tint| argb(tint.of(IS_DARK.with(Cell::get))));
        (accent & 0x00FF_FFFF) | 0x3300_0000
    }

    /// The palette of the current color mode (`IS_DARK`), what this backend resolves inks
    /// against. The same answer `system_color` gives day-core, so `day::resolve` agrees.
    fn palette_now() -> day_spec::Palette {
        if let Some(p) = PALETTE.with(Cell::get) {
            return p;
        }
        let p = palette_for(IS_DARK.with(Cell::get));
        PALETTE.with(|c| c.set(Some(p)));
        p
    }

    /// `0xAARRGGBB` as a day `Color`.
    fn color_of(argb: u32) -> day_spec::Color {
        let ch = |shift: u32| f64::from((argb >> shift) & 0xff) / 255.0;
        day_spec::Color::rgba(ch(16), ch(8), ch(0), ch(24))
    }

    /// An ink as the ARGB it shows in the current color mode.
    fn ink_argb(ink: day_spec::Ink) -> u32 {
        argb(ink.resolve(&palette_now()))
    }

    /// Which attribute a theme-following paint sets. The first five take one color; the rest
    /// are repainted by running their apply again ([`Tone::Again`]).
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Paint {
        Background,
        Font,
        ImageFill,
        /// A raster's or vector's `.tint` (the color filter `set_image_tint` sets).
        ImageTint,
        Separator,
        /// A surface's border color; its width stays.
        BorderColor,
        Shadow,
        /// A surface's gradient fill.
        Gradient,
        /// A label's styled runs.
        Runs,
        /// A tinted button's fill and title.
        Button,
    }

    impl Paint {
        fn apply(self, n: Handle, argb: u32) {
            match self {
                Paint::Background => node::set_bg_color(n, argb),
                Paint::Font => node::set_font_color(n, argb),
                Paint::ImageFill => node::set_image_fill(n, argb),
                Paint::ImageTint => node::set_image_tint(n, argb),
                Paint::Separator => node::menu_separator(n, argb),
                Paint::BorderColor => node::set_border_color(n, argb),
                // Several attributes at once: only ever a `Tone::Again`.
                Paint::Shadow | Paint::Gradient | Paint::Runs | Paint::Button => {}
            }
        }
    }

    /// How a theme-following paint picks its color for the current mode.
    #[derive(Clone)]
    enum Tone {
        /// This backend's own neutral pair (light ARGB, dark ARGB).
        Pair(u32, u32),
        /// An app's dynamic ink: a light/dark pair or a system role (docs/color.md).
        Ink(day_spec::Ink),
        /// Run the paint's apply again: it resolves its inks as it goes.
        Again(Rc<dyn Fn()>),
    }

    impl Tone {
        fn apply(&self, n: Handle, paint: Paint) {
            match self {
                Tone::Pair(light, dark) => paint.apply(n, theme_color(*light, *dark)),
                Tone::Ink(ink) => paint.apply(n, ink_argb(*ink)),
                Tone::Again(f) => f(),
            }
        }
    }

    /// Remember `tone` for `n`'s `paint`, replacing what that attribute followed before.
    fn remember(owner: usize, n: Handle, paint: Paint, tone: Tone) {
        THEMED.with(|t| {
            let mut t = t.borrow_mut();
            let paints = t.entry(owner).or_default();
            paints.retain(|(p, k, _)| !(*p == n as usize && *k == paint));
            paints.push((n as usize, paint, tone));
        });
    }

    /// Paint `n` with the color mode's pick of `light`/`dark`, and repaint it whenever the
    /// mode changes (the C nodes don't re-theme an explicit color). `owner` is the node whose
    /// release or rebuild ends the paint ([`forget_themed`]): the node itself for a Day node, the
    /// rows column or suite host for the chrome this backend builds inside one.
    fn themed(owner: usize, n: Handle, paint: Paint, light: u32, dark: u32) {
        paint.apply(n, theme_color(light, dark));
        remember(owner, n, paint, Tone::Pair(light, dark));
    }

    /// Paint `n` with an app's ink (docs/color.md "How a toolkit follows the appearance"): its
    /// color now, and again on every appearance switch when it is a pair or a role. A fixed
    /// ink ends whatever that attribute followed before.
    fn paint_ink(owner: usize, n: Handle, paint: Paint, ink: day_spec::Ink) {
        paint.apply(n, ink_argb(ink));
        if ink.is_dynamic() {
            remember(owner, n, paint, Tone::Ink(ink));
        } else {
            forget_paint(owner, n, paint);
        }
    }

    /// Follow the appearance by running `again` (which resolves its own inks) on every switch
    /// while `dynamic`; otherwise stop following. The caller has already applied it once.
    fn repaint_with(owner: usize, n: Handle, paint: Paint, dynamic: bool, again: Rc<dyn Fn()>) {
        if dynamic {
            remember(owner, n, paint, Tone::Again(again));
        } else {
            forget_paint(owner, n, paint);
        }
    }

    /// Stop repainting what `owner` holds: it is being released or rebuilt.
    fn forget_themed(owner: usize) {
        THEMED.with(|t| t.borrow_mut().remove(&owner));
    }

    /// Stop repainting one attribute of one node (an app color replaced the neutral one).
    fn forget_paint(owner: usize, n: Handle, paint: Paint) {
        THEMED.with(|t| {
            if let Some(paints) = t.borrow_mut().get_mut(&owner) {
                paints.retain(|(p, k, _)| !(*p == n as usize && *k == paint));
            }
        });
    }

    /// The primary text color a label without one of its own takes.
    const TEXT_LIGHT: u32 = 0xE500_0000;
    const TEXT_DARK: u32 = 0xE6FF_FFFF;

    /// The width of `text` in the Select's own face (16 vp, medium weight).
    fn select_label_width(text: &str) -> f64 {
        crate::fonts::measure_text(
            text,
            16.0,
            i32::from(day_spec::FontWeight::Medium.css()),
            false,
            "",
        )[0]
    }

    /// Size a freshly built menu picker for its widest option. The button's chrome (padding and
    /// arrow) is what its first measure reports beyond the label it shows; a Select sized to its
    /// current label would clip a longer choice until something else relaid the row.
    fn size_menu_picker(h: &AHandle, shown: Option<&str>, options: &[String]) {
        let (w, hh) = node::measure(h.0, 0.0, 0.0);
        let chrome = (w - shown.map_or(0.0, select_label_width)).max(40.0);
        let size = Size::new(chrome + widest_label(options), hh.max(40.0));
        MENU_PICKER_SIZE.with(|m| m.borrow_mut().insert(h.0 as usize, (Some(chrome), size)));
        piece::update(h, "width", &size.width.to_string());
    }

    /// Re-size a menu picker for new options.
    fn resize_menu_picker(h: &AHandle, options: &[String]) {
        let Some((chrome, size)) =
            MENU_PICKER_SIZE.with(|m| m.borrow().get(&(h.0 as usize)).copied())
        else {
            return;
        };
        let width = chrome.map_or_else(
            || segmented_width(options),
            |chrome| chrome + widest_label(options),
        );
        if (width - size.width).abs() >= 0.5 {
            let size = Size::new(width, size.height);
            MENU_PICKER_SIZE.with(|m| m.borrow_mut().insert(h.0 as usize, (chrome, size)));
            piece::update(h, "width", &width.to_string());
        }
    }

    fn segmented_width(options: &[String]) -> f64 {
        (widest_label(options) + 24.0).max(48.0) * options.len() as f64 + 8.0
    }

    fn size_segmented_picker(h: &AHandle, options: &[String]) {
        let size = Size::new(segmented_width(options), 40.0);
        MENU_PICKER_SIZE.with(|m| m.borrow_mut().insert(h.0 as usize, (None, size)));
        piece::update(h, "width", &size.width.to_string());
    }

    /// Enable or disable a menu or segmented picker. The C API cannot set attributes on the
    /// ArkTS-built Select or buttons, so DaySelect.ets applies `.enabled()` to each of them; the
    /// wrapper Day created carries `NODE_ENABLED` too, which is what `read_native` reports.
    fn set_picker_piece_enabled(h: &AHandle, enabled: bool) {
        node::set_enabled(h.0, enabled);
        piece::update(h, "enabled", if enabled { "1" } else { "0" });
    }

    fn widest_label(options: &[String]) -> f64 {
        options
            .iter()
            .map(|o| select_label_width(o))
            .fold(0.0, f64::max)
            .ceil()
    }

    /// The theme-adaptive pick: `light` under the light theme, `dark` under dark.
    fn theme_color(light: u32, dark: u32) -> u32 {
        if IS_DARK.with(std::cell::Cell::get) {
            dark
        } else {
            light
        }
    }

    /// Set up the window root and density from the ArkTS host, before `launch_with`. Called by
    /// `day::arkui::start` (via the `day::day_start_arkui!` entry macro) with the `NodeContent`
    /// handle the host's `start` export received.
    #[allow(clippy::not_unsafe_ptr_arg_deref)] // `content` is a trusted NodeContent handle
    pub fn init(content: *mut std::ffi::c_void, w_vp: f64, h_vp: f64, density: f64) {
        // Reached from the ArkTS host's NAPI start call: contained like every FFI entry.
        day_spec::ffi_guard::contain((), || {
            node::set_density(density);
            let dark = match std::env::var("DAY_THEME").ok().as_deref() {
                Some("dark") => true,
                Some("light") => false,
                _ => std::env::var("DAY_ARKUI_DARK").ok().as_deref() == Some("1"),
            };
            IS_DARK.with(|d| d.set(dark));
            state_tint(dark);
            // Follow the color mode live (a system switch, or the app's own override coming
            // back): neutral paints branch on IS_DARK, and `dark_mode()` closures recolor.
            crate::host::watch_appearance(appearance_changed);
            // And the user's animation scale, the reduce-motion setting here; `launch_with`
            // does the first read once the tree stands.
            crate::host::watch_reduce_motion(motion_changed);
            // And the text-size setting: fp sizes follow it natively, Day re-measures.
            crate::host::watch_font_scale(day_core::note_text_size_changed);
            // Serve bundled data resources (§18.3) from the app's rawfile store. Registered once
            // here; the opener is a no-op until the ArkTS host hands us its resourceManager.
            day_spec::resource::set_resource_opener(open_resource);
            // A Stack fills the window; day mounts its tree under it and positions children
            // absolutely.
            let root = new_node(node::STACK);
            node::set_frame(root.0, 0.0, 0.0, w_vp, h_vp);
            node::content_add(content.cast(), root.0);
            ROOT.with(|r| *r.borrow_mut() = Some((root, Size::new(w_vp, h_vp))));
            ROOT_KEEP.with(|r| r.set(Some((root.0 as usize, w_vp, h_vp))));
            // Every touch bubbles here, which is where the device kind behind it is read
            // (docs/gestures.md "Input kind"); observed, never consumed.
            node::register_event(root.0, node::EV_TOUCH, day_spec::WINDOW_NODE.0);
        });
    }

    pub(crate) fn cover_layer_init(content: ohos_sys::arkui::native_type::ArkUI_NodeContentHandle) {
        if content.is_null() || COVER_ROOT.with(|r| r.get().is_some()) {
            return;
        }
        let root = new_node(node::STACK);
        node::content_add(content, root.0);
        COVER_ROOT.with(|r| r.set(Some((root.0 as usize, 0.0, 0.0))));
    }

    pub(crate) fn cover_layer_resized(w: f64, h: f64) {
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        COVER_ROOT.with(|r| {
            if let Some((root, _, _)) = r.get() {
                r.set(Some((root, w, h)));
                node::set_frame(root as Handle, 0.0, 0.0, w, h);
            }
        });
        let covers: Vec<usize> = COVER_PRESENTED.with(|s| s.borrow().iter().copied().collect());
        for cover in covers {
            let (y, h) = cover_frame(cover, h);
            node::set_frame(cover as Handle, 0.0, y, w, h);
            if let Some(id) = COVER_NODES.with(|m| m.borrow().get(&cover).copied()) {
                post_emit(NodeId(id), Event::FrameChanged(Size::new(w, h)));
            }
        }
    }

    /// A presented cover's vertical frame in a layer `layer_h` tall: the whole layer, or the
    /// bottom half for a half sheet (docs/cover.md).
    fn cover_frame(cover: usize, layer_h: f64) -> (f64, f64) {
        if COVER_HALF.with(|s| s.borrow().contains(&cover)) {
            let h = (layer_h * 0.5).floor();
            (layer_h - h, h)
        } else {
            (0.0, layer_h)
        }
    }

    /// The entry page's `onBackPress`, after Navigation popped nothing and no cover took the
    /// back: while an app handler armed the system back, hand the press to it (`NavBack` on
    /// `WINDOW_NODE`) and consume it; otherwise let the system leave the app
    /// (docs/navigation.md "Handling the system Back").
    pub(crate) fn app_back_requested() -> bool {
        if !SYSTEM_BACK.with(std::cell::Cell::get) {
            return false;
        }
        emit(
            day_spec::WINDOW_NODE,
            Event::NavBack {
                already_popped: false,
            },
        );
        true
    }

    /// Native back targets the top cover, leaving the underlying navigation path intact.
    pub(crate) fn cover_back_requested() -> bool {
        let Some((root, _, _)) = COVER_ROOT.with(std::cell::Cell::get) else {
            return false;
        };
        let count = node::child_count(root as Handle);
        if count == 0 {
            return false;
        }
        let top = node::child_at(root as Handle, count as i32 - 1) as usize;
        let Some(id) = COVER_NODES.with(|m| m.borrow().get(&top).copied()) else {
            return false;
        };
        emit(
            NodeId(id),
            Event::NavBack {
                already_popped: false,
            },
        );
        true
    }

    /// A secondary `DayWindowAbility`'s page connected (the host's `windowStart` export): mount a
    /// Stack into its `NodeContent` and complete the pending open (docs/windows.md). False = closed
    /// before connecting; the ability terminates itself.
    pub fn window_start(
        node_id: u64,
        content: ohos_sys::arkui::native_type::ArkUI_NodeContentHandle,
        w_vp: f64,
        h_vp: f64,
    ) -> bool {
        // Every host entry runs contained (day_spec::ffi_guard): a panic unwinding into the
        // runtime's frame is an abort, so a caught panic reports, runs the recovery hook, and
        // returns the arm's safe default instead.
        day_spec::ffi_guard::contain(false, || {
            let root = new_node(node::STACK);
            node::set_frame(root.0, 0.0, 0.0, w_vp, h_vp);
            node::content_add(content, root.0);
            SECONDARY.with(|s| s.borrow_mut().push((node_id, root.0 as usize)));
            let ok = day_core::finish_window_open(
                day_spec::NodeId(node_id),
                root.0 as day_spec::RawHandle,
                Size::new(w_vp, h_vp),
            );
            if !ok {
                SECONDARY.with(|s| s.borrow_mut().retain(|(n, _)| *n != node_id));
                node::dispose(root.0);
            }
            ok
        })
    }

    /// The secondary window's content area changed (freeform resize, rotation), in vp.
    pub fn window_resized(node_id: u64, w_vp: f64, h_vp: f64) {
        day_spec::ffi_guard::contain((), || {
            emit(
                day_spec::NodeId(node_id),
                Event::WindowResized(Size::new(w_vp, h_vp)),
            );
        });
    }

    /// The ability instance is going away (back, recents swipe, terminateSelf): confirm to
    /// day-core, which tears the window's subtree down.
    pub fn window_closed(node_id: u64) {
        day_spec::ffi_guard::contain((), || {
            SECONDARY.with(|s| s.borrow_mut().retain(|(n, _)| *n != node_id));
            WINDOW_STATES.with(|m| m.borrow_mut().remove(&node_id));
            emit(day_spec::NodeId(node_id), Event::WindowClosed);
        });
    }

    /// Foreground/background transitions of a secondary ability instance.
    pub fn window_focused(node_id: u64, active: bool) {
        day_spec::ffi_guard::contain((), || {
            emit(day_spec::NodeId(node_id), Event::WindowFocused(active));
        });
    }

    /// An app lifecycle phase from the entry ability (docs/lifecycle.md), coded in
    /// `day_spec::Lifecycle` order like the Android bridge: 2 `DidBecomeActive`, 3
    /// `WillResignActive`, 4 `WillEnterForeground`, 5 `DidEnterBackground`, 6 `DidReceiveMemoryWarning`,
    /// 7 `WillTerminate`, 8 `DidExit`. The launch phases are day-core's own. Delivered on the primary window
    /// node, where the tree turns it into the app's `on_lifecycle` handlers and pauses the
    /// frame clock across the background.
    pub fn lifecycle(code: i32) {
        use day_spec::Lifecycle::{
            DidBecomeActive, DidEnterBackground, DidExit, DidReceiveMemoryWarning,
            WillEnterForeground, WillResignActive, WillTerminate,
        };
        let phase = match code {
            2 => DidBecomeActive,
            3 => WillResignActive,
            4 => WillEnterForeground,
            5 => DidEnterBackground,
            6 => DidReceiveMemoryWarning,
            7 => WillTerminate,
            8 => DidExit,
            _ => return,
        };
        day_spec::ffi_guard::contain((), || {
            emit(day_spec::WINDOW_NODE, Event::Lifecycle(phase));
        });
    }

    /// The entry ability reports every phase (docs/lifecycle.md). `const` for
    /// `day::require_lifecycle!` compile-time guards.
    #[must_use]
    pub const fn lifecycle_supported(_phase: day_spec::Lifecycle) -> bool {
        true
    }

    /// The hilog sink for Day's logger (docs/logging.md): std's stderr goes nowhere in an
    /// OHOS ability, so the facade installs this at start, one already-formatted line per call.
    pub fn hilog_sink(level: log::Level, line: &str) {
        crate::hilog::print(level, line);
    }

    /// One switch's gate (see `TOGGLE_GATE`).
    struct ToggleGate {
        /// The switch's node handle, to repaint it after a stale event.
        handle: usize,
        /// The value day last wrote, or the user's last accepted change.
        written: bool,
        /// Whether the user touched or keyed the switch since `written` was set.
        armed: bool,
    }

    /// A text field's read-only state (see `INPUT_FIELDS`). ArkUI asks before each insertion
    /// and deletion once a field is `watched`, and the answer is no while `held` is set. A
    /// paste, a cut or an input method's composition can change the text without asking, so
    /// `held` also carries the text to put back when a change slips through.
    #[derive(Default)]
    struct InputField {
        /// The will-insert and will-delete events are registered. They stay for the node's
        /// life: a field that leaves read-only answers yes.
        watched: bool,
        /// The text a read-only field shows; `None` while the field takes edits.
        held: Option<String>,
        /// `Some` for a `TextArea`, carrying its live selection policy; `None` for `TextInput`.
        area_selectable: Option<bool>,
        /// Only `TextAreas` built with `.on_submit` handle the native submit action.
        submit_on_enter: bool,
    }

    /// Whether node `id` is a text field that refuses edits now.
    pub(crate) fn is_read_only(id: u64) -> bool {
        INPUT_FIELDS.with(|m| m.borrow().get(&id).is_some_and(|f| f.held.is_some()))
    }

    /// A change event from text input `n`: when node `id` is read-only, put its text back if
    /// the change got past the will-edit events, and say the event is not the app's to see.
    pub(crate) fn hold_read_only(n: Handle, id: u64, text: &str) -> bool {
        let held = INPUT_FIELDS.with(|m| {
            m.borrow().get(&id).and_then(|f| {
                f.held
                    .clone()
                    .map(|text| (text, f.area_selectable.is_some()))
            })
        });
        match held {
            Some((held, area)) => {
                if held != text {
                    if area {
                        node::set_textarea_text(n, &held);
                    } else {
                        node::set_input_text(n, &held);
                    }
                }
                true
            }
            None => false,
        }
    }

    pub(crate) fn area_unselectable(id: u64) -> bool {
        INPUT_FIELDS.with(|m| {
            m.borrow()
                .get(&id)
                .is_some_and(|f| f.area_selectable == Some(false))
        })
    }

    pub(crate) fn area_can_submit(id: u64) -> bool {
        INPUT_FIELDS.with(|m| {
            m.borrow()
                .get(&id)
                .is_some_and(|f| f.submit_on_enter && f.held.is_none())
        })
    }

    /// API 18 has no Shift+Enter binding. Dispatch Enter through the native editor under
    /// its newline action, preserving selection, IME handling and native undo history.
    #[allow(deprecated)] // API 18 has NODE_UNIQUE_ID, not the newer node-ID accessor.
    pub(crate) fn area_newline(n: Handle, id: u64) {
        use ohos_sys::arkui::native_node::ArkUI_NodeAttributeType as Attr;
        use ohos_sys::arkui::native_type::ArkUI_EnterKeyType as Key;
        if let Some(unique) = node::get_i32(n, Attr::NODE_UNIQUE_ID, 0) {
            node::set_i32(
                n,
                Attr::NODE_TEXT_AREA_ENTER_KEY_TYPE,
                Key::ARKUI_ENTER_KEY_TYPE_NEW_LINE.0 as i32,
            );
            let handled = crate::host_api::textarea_enter(unique);
            // Native editing may call app code that removes the editor. Never touch a
            // released/reused handle on the way back out of the dispatch.
            if CTRL_NODE.with(|m| m.borrow().get(&(n as usize)).copied()) == Some(id) {
                node::set_i32(
                    n,
                    Attr::NODE_TEXT_AREA_ENTER_KEY_TYPE,
                    Key::ARKUI_ENTER_KEY_TYPE_SEND.0 as i32,
                );
            }
            if !handled {
                log::warn!(
                    "day-toolkit-arkui: Shift+Enter requires the staged ArkTS key-dispatch host"
                );
            }
        }
    }

    fn set_area_editable(n: Handle, id: u64, editable: bool) {
        let held = (!editable).then(|| node::textarea_text(n));
        INPUT_FIELDS.with(|m| {
            if let Some(f) = m.borrow_mut().get_mut(&id) {
                f.held = held;
            }
        });
        node::set_textarea_editable(n, editable);
    }

    fn set_area_selectable(n: Handle, id: u64, selectable: bool) {
        INPUT_FIELDS.with(|m| {
            if let Some(f) = m.borrow_mut().get_mut(&id) {
                f.area_selectable = Some(selectable);
            }
        });
        node::set_textarea_selectable(n, selectable);
    }

    /// User input reached node `id`: if it is a switch, its next change is the user's.
    pub(crate) fn arm_toggle(id: u64) {
        TOGGLE_GATE.with(|m| {
            if let Some(gate) = m.borrow_mut().get_mut(&id) {
                gate.armed = true;
            }
        });
    }

    /// Record a programmatic write to switch `id`, which disarms its gate.
    fn toggle_written(id: u64, on: bool) {
        TOGGLE_GATE.with(|m| {
            if let Some(gate) = m.borrow_mut().get_mut(&id) {
                gate.written = on;
                gate.armed = false;
            }
        });
    }

    /// The native event trampoline: `kind` is `day_spec::bridge::BridgeKind`, the same wire
    /// table as the Android bridge; `id` is the day `NodeId` the event was registered against.
    pub fn on_event(id: u64, kind: i32, num: f64, text: &str) {
        day_spec::ffi_guard::contain((), || on_event_inner(id, kind, num, text));
    }

    /// [`on_event`]'s C form, for pieces built against it (day-piece-camera reports its ArkTS
    /// surface through it): `text` is a C string or null.
    #[unsafe(no_mangle)]
    #[allow(clippy::not_unsafe_ptr_arg_deref)] // `text` is a valid C string or null, per the caller
    pub extern "C" fn day_arkui_on_event(
        id: u64,
        kind: std::ffi::c_int,
        num: f64,
        text: *const std::ffi::c_char,
    ) {
        on_event(id, kind, num, &node::text_of(text));
    }

    /// A menu button's bottom-leading corner in the content root's coordinates, in vp: where
    /// the composed menu opens (docs/menus.md "Menu buttons"). The origin when the layout
    /// cannot be read, so the menu still opens.
    fn menu_button_anchor(button: usize) -> Point {
        let root = ROOT_KEEP.with(std::cell::Cell::get).map(|(ptr, _, _)| ptr);
        if let Some(root) = root
            && let Some((x, y, _, h)) = node::layout_frame_px(button as Handle)
            && let Some((rx, ry, _, _)) = node::layout_frame_px(root as Handle)
        {
            let d = node::density();
            return Point::new((x - rx) / d, (y + h - ry) / d);
        }
        Point::ZERO
    }

    fn on_event_inner(id: u64, kind: i32, num: f64, text: &str) {
        use day_spec::bridge::BridgeKind as K;
        if kind == K::Custom as i32 && text == "day-list-first-visible" {
            let source = LIST_SOURCES.with(|map| map.borrow().get(&id).cloned());
            if let Some(source) = source
                && source.viewport.is_none()
                && let Some(report) = &source.first_visible
            {
                report((num.max(0.0) as usize).min((source.len)().saturating_sub(1)));
            }
            return;
        }
        // A NAV_MENU row click arrives with a synthetic id: translate it to a SelectionChanged
        // against the menu host before the normal per-node dispatch.
        if kind == K::Pressed as i32
            && let Some((menu, index)) = MENU_ROWS.with(|m| m.borrow().get(&id).copied())
        {
            emit(menu, Event::SelectionChanged(index));
            return;
        }
        // A menu button's press opens its menu: the composed one, placed under the button.
        if kind == K::Pressed as i32
            && let Some(button) = MENU_BUTTONS.with(|m| m.borrow().get(&id).copied())
        {
            emit(
                NodeId(id),
                Event::ContextMenu {
                    local: Point::ZERO,
                    window: menu_button_anchor(button),
                },
            );
            return;
        }
        // A node with a registered Tap gesture emits `Event::Tap`, not `Event::Pressed`.
        // The click's point (vp, node-local) rides in `text`.
        if kind == K::Pressed as i32 && TAP_NODES.with(|s| s.borrow().contains(&id)) {
            let mut xy = text.split(',').filter_map(|v| v.parse::<f64>().ok());
            let at = match (xy.next(), xy.next()) {
                (Some(x), Some(y)) => Point::new(x, y),
                _ => Point::ZERO,
            };
            emit(NodeId(id), Event::Tap(at));
            return;
        }
        let node_id = NodeId(id);
        let ev = match kind {
            k if k == K::Pressed as i32 => Event::Pressed,
            k if k == K::LinkActivated as i32 => Event::LinkActivated(text.to_owned()),
            // SelectionChanged (swiper tab / menu row), carried as the index in `num`.
            k if k == K::SelectionChanged as i32 => Event::SelectionChanged(num as i64),
            k if k == K::ListActivated as i32 => Event::ListActivated(num as usize),
            k if k == K::TextChanged as i32 => {
                // The programmatic-set echo (see TEXT_ECHO): a change carrying exactly what
                // day just wrote is ArkUI reporting the set back, not the user typing.
                let is_echo =
                    TEXT_ECHO.with(|m| m.borrow().get(&id).is_some_and(|last| *last == text));
                if is_echo {
                    return;
                }
                TEXT_ECHO.with(|m| m.borrow_mut().remove(&id));
                Event::TextChanged(text.to_owned())
            }
            k if k == K::ToggleChanged as i32 => {
                let on = num != 0.0;
                // The gate (see TOGGLE_GATE): `Some(handle)` is a stale event to repaint over.
                let stale = TOGGLE_GATE.with(|m| {
                    let mut m = m.borrow_mut();
                    let Some(gate) = m.get_mut(&id) else {
                        return Some(None);
                    };
                    if gate.written == on {
                        // The echo of day's own write, or no change at all.
                        return None;
                    }
                    if gate.armed {
                        gate.written = on;
                        gate.armed = false;
                        return Some(None);
                    }
                    Some(Some((gate.handle, gate.written)))
                });
                match stale {
                    None => return,
                    Some(Some((handle, written))) => {
                        // Out of the borrow: the set below may report back synchronously.
                        node::set_toggle(handle as node::Handle, written);
                        return;
                    }
                    Some(None) => Event::ToggleChanged(on),
                }
            }
            // Focus pair + text-input submit (docs/focus.md).
            k if k == K::FocusChanged as i32 => Event::FocusChanged(num != 0.0),
            k if k == K::Submitted as i32 => Event::Submitted,
            // A non-text key from a focused node (docs/menus.md): `text` is the day key name,
            // `num` the modifier mask. The receiver already asked whether this node claims keys.
            // The phase rides in bits 8 and 9 of `num` (events.rs): a repeat or a release.
            k if k == K::Key as i32 => Event::Key(
                day_spec::KeyEvent::named(text, (num as u32 & 0xFF) as u8)
                    .with_phase(day_spec::KeyPhase::from_wire(num)),
            ),
            // Text the full route committed (docs/menus.md "The full route"): what the key
            // typed, with the modifier mask in `num` (and the repeat bit while held).
            k if k == K::Text as i32 => Event::Key(
                day_spec::KeyEvent::typed_text(text, (num as u32 & 0xFF) as u8)
                    .with_phase(day_spec::KeyPhase::from_wire(num)),
            ),
            // Gestures (docs/shapes.md, docs/canvas.md "Zoom and pan"): `num` = phase (1/2/3
            // drag began/changed/ended, 4/5/6 pinch, 7/8/9 viewport pan, 13/14/15 rotation),
            // `text` = "x,y,tx,ty" in px, converted to vp like the Android bridge; a pinch's
            // `tx` is its scale, a rotation's its cumulative radians.
            k if k == K::Gesture as i32 => {
                let p: Vec<f64> = text.split(',').filter_map(|s| s.parse().ok()).collect();
                if p.len() < 4 {
                    return;
                }
                let d = node::density();
                let at = Point::new(p[0] / d, p[1] / d);
                let tr = Point::new(p[2] / d, p[3] / d);
                match num as i32 {
                    4..=6 => Event::Pinch {
                        phase: match num as i32 {
                            4 => day_spec::DragPhase::Began,
                            6 => day_spec::DragPhase::Ended,
                            _ => day_spec::DragPhase::Changed,
                        },
                        scale: p[2],
                        location: at,
                    },
                    13..=15 => Event::Rotate {
                        phase: match num as i32 {
                            13 => day_spec::DragPhase::Began,
                            15 => day_spec::DragPhase::Ended,
                            _ => day_spec::DragPhase::Changed,
                        },
                        rotation: p[2],
                        location: at,
                    },
                    7..=9 => Event::Pan {
                        phase: match num as i32 {
                            7 => day_spec::DragPhase::Began,
                            9 => day_spec::DragPhase::Ended,
                            _ => day_spec::DragPhase::Changed,
                        },
                        delta: tr,
                        location: at,
                    },
                    1 => Event::Drag {
                        phase: day_spec::DragPhase::Began,
                        location: at,
                        translation: Point::ZERO,
                    },
                    3 => Event::Drag {
                        phase: day_spec::DragPhase::Ended,
                        location: at,
                        translation: tr,
                    },
                    _ => Event::Drag {
                        phase: day_spec::DragPhase::Changed,
                        location: at,
                        translation: tr,
                    },
                }
            }
            k if k == K::ValueChanged as i32 || k == K::ValueCommitted as i32 => {
                // ArkUI slider reports 0..100; map back to the node's day range. ValueCommitted
                // is the same value once the interaction settled.
                let (min, max) = SLIDER_RANGE
                    .with(|m| m.borrow().get(&id).copied())
                    .unwrap_or((0.0, 1.0));
                let value = min + (num / 100.0) * (max - min);
                // The programmatic-set echo (see SLIDER_ECHO), compared with the slack the
                // percent round-trip costs.
                let eps = ((max - min).abs()).max(1e-9) * 1e-4;
                let is_echo = SLIDER_ECHO
                    .with(|m| m.borrow().get(&id).copied())
                    .is_some_and(|last| (last - value).abs() <= eps);
                if is_echo {
                    return;
                }
                SLIDER_ECHO.with(|m| m.borrow_mut().remove(&id));
                if kind == K::ValueCommitted as i32 {
                    Event::ValueCommitted(value)
                } else {
                    Event::ValueChanged(value)
                }
            }
            // An ArkTS-built piece component reporting back (docs/extending.md), through the
            // host's `pieceEvent`. Like the Android bridge's Custom, the payload IS the event:
            // a cross-boundary Custom carries no tag, and the piece owns the whole channel.
            k if k == K::Custom as i32 => Event::Custom {
                tag: "",
                num,
                text: text.to_owned(),
            },
            // A window's display state after a fullscreen request settled (the host's
            // `windowStateChanged`): `num` is the `WindowState` code, `id` the window's root node
            // or `WINDOW_NODE` for the primary (docs/windows.md "Window properties").
            k if k == K::WindowStateChanged as i32 => {
                let state = day_spec::WindowState::from_code(num as i32);
                WINDOW_STATES.with(|m| m.borrow_mut().insert(id, state));
                log::debug!("arkui: window state now {state:?}");
                Event::WindowStateChanged(state)
            }
            // File-picker answer (docs/files.md): `id` is the request id, `text` the chosen local
            // path (a cache copy for open, a docs URI for save); empty means the user cancelled.
            k if k == K::PresentFile as i32 => {
                let result = day_spec::present::PresentResult::decode(3, 0, text.to_owned());
                emit(node_id, Event::PresentResult { req: id, result });
                return;
            }
            _ => return,
        };
        emit(node_id, ev);
    }

    /// Recycling-list row count, asked by the `NodeAdapter` (docs/list.md).
    pub(crate) fn list_count(host_id: u64) -> u32 {
        day_spec::ffi_guard::contain(0, || {
            LIST_SOURCES.with(|m| m.borrow().get(&host_id).map_or(0, |s| (s.len)() as u32))
        })
    }

    /// Build (or rebind) row `index`'s content into the native cell `cell` (an inner Stack). The
    /// adapter reuses cells, so a repeat `cell` pointer is a rebind (day-core keys its cell cache
    /// by the raw handle). Called on the JS/main thread from the adapter's add callback.
    pub(crate) fn list_bind(host_id: u64, index: u32, cell: Handle) {
        day_spec::ffi_guard::contain((), || {
            let source = LIST_SOURCES.with(|m| m.borrow().get(&host_id).cloned());
            if let Some(source) = source {
                (source.bind_row)(index as usize, cell as day_spec::RawHandle);
            }
        });
    }

    /// [`list_bind`] for the list's pinned header copy (`ListSource::bind_pinned`, docs/list.md
    /// "Sections"): the copy carries no element ids, so lookups find the real header row.
    pub(crate) fn list_bind_pinned(host_id: u64, index: u32, cell: Handle) {
        day_spec::ffi_guard::contain((), || {
            let source = LIST_SOURCES.with(|m| m.borrow().get(&host_id).cloned());
            if let Some(source) = source {
                (source.bind_pinned)(index as usize, cell as day_spec::RawHandle);
            }
        });
    }

    /// The height, in vp, Day laid the row bound to `cell` (an inner Stack) at: what a
    /// content-sized list gives the cell right after `list_bind`. `0.0` before the row's first
    /// layout or inside a day-core borrow.
    pub(crate) fn list_cell_height(host_id: u64, cell: Handle) -> f64 {
        day_spec::ffi_guard::contain(0.0, || {
            let source = LIST_SOURCES.with(|m| m.borrow().get(&host_id).cloned());
            source.map_or(0.0, |source| {
                (source.cell_height)(cell as day_spec::RawHandle)
            })
        })
    }

    /// Whether display row `index` of a sectioned list is a section header (docs/list.md
    /// "Sections"); false on every other list.
    /// Whether row `index` of list `host_id` is a supplementary row (a header, footer, empty
    /// state or padding row, docs/list.md).
    pub(crate) fn list_is_supplement(host_id: u64, index: u32) -> bool {
        day_spec::ffi_guard::contain(false, || {
            let source = LIST_SOURCES.with(|m| m.borrow().get(&host_id).cloned());
            source
                .and_then(|s| s.is_supplement)
                .is_some_and(|is_supplement| is_supplement(index as usize))
        })
    }

    /// Hand list `host_id`'s viewport to the app (`ListSource::viewport`, docs/list.md).
    pub(crate) fn list_viewport(host_id: u64, first: usize, last: usize, end_distance: f64) {
        day_spec::ffi_guard::contain((), || {
            let source = LIST_SOURCES.with(|m| m.borrow().get(&host_id).cloned());
            if let Some(report) = source.and_then(|s| s.viewport) {
                report(day_spec::ListViewport {
                    first,
                    last,
                    end_distance,
                });
            }
        });
    }

    /// Tell list `host_id`'s app the reader moved it (`ListSource::reader_scroll`,
    /// docs/list.md "Following the end").
    pub(crate) fn list_reader_scroll(host_id: u64) {
        day_spec::ffi_guard::contain((), || {
            let source = LIST_SOURCES.with(|m| m.borrow().get(&host_id).cloned());
            if let Some(report) = source.and_then(|s| s.reader_scroll) {
                report();
            }
        });
    }

    pub(crate) fn list_is_header(host_id: u64, index: u32) -> bool {
        day_spec::ffi_guard::contain(false, || {
            let source = LIST_SOURCES.with(|m| m.borrow().get(&host_id).cloned());
            source
                .and_then(|s| s.is_header)
                .is_some_and(|is_header| is_header(index as usize))
        })
    }

    /// Give a section-header cell (a header row's `LIST_ITEM`, or the pinned copy) the header
    /// band's opaque ground, following the color mode for as long as the list `owner` lives:
    /// the rows scrolling under the pin must not show through it (docs/list.md "Sections").
    pub(crate) fn list_header_ground(owner: Handle, cell: Handle) {
        themed(
            owner as usize,
            cell,
            Paint::Background,
            0xFFF1_F3F5,
            0xFF1C_1C1E,
        );
    }

    /// A pooled cell left the adapter's visible set: clear the cell subtree's dayscript ids so
    /// hidden rows stop answering lookups (day-core's `list_recycle_cell`), keyed by the same
    /// inner-Stack pointer `list_bind` binds with.
    pub(crate) fn list_recycle(host_id: u64, cell: Handle) {
        day_spec::ffi_guard::contain((), || {
            let source = LIST_SOURCES.with(|m| m.borrow().get(&host_id).cloned());
            if let Some(source) = source {
                (source.recycle)(cell as day_spec::RawHandle);
            }
        });
    }

    /// Whether row `index` is in the list's programmatic selection: newly bound cells are
    /// painted from this (docs/list.md `ListPatch::Selected`).
    pub(crate) fn list_is_selected(host_id: u64, index: u32) -> bool {
        day_spec::ffi_guard::contain(false, || {
            LIST_SELECTED.with(|m| {
                m.borrow()
                    .get(&host_id)
                    .is_some_and(|set| set.contains(&(index as usize)))
            })
        })
    }

    /// The reorder guard's verdict for a hovered drop (docs/list.md): the accepted target index,
    /// or -1. Called synchronously from the list's drop handler; the source is cloned out before
    /// the app's guard runs, so no thread-local borrow is held.
    pub(crate) fn list_can_move(host_id: u64, from: u32, to: u32) -> i32 {
        day_spec::ffi_guard::contain(-1, || {
            let source = LIST_SOURCES.with(|m| m.borrow().get(&host_id).cloned());
            let Some(source) = source else { return -1 };
            let Some(r) = source.reorder.as_ref() else {
                return -1;
            };
            let len = (source.len)();
            let (from, to) = (from as usize, to as usize);
            if from >= len || to >= len {
                return -1;
            }
            ((r.can_move)(from, to) as i32).min(len.saturating_sub(1) as i32)
        })
    }

    /// Commit an accepted drop through the sync seam (rotates day's snapshot, defers the app
    /// callback); the list reloads the adapter afterwards.
    pub(crate) fn list_move(host_id: u64, from: u32, to: u32) {
        day_spec::ffi_guard::contain((), || {
            let source = LIST_SOURCES.with(|m| m.borrow().get(&host_id).cloned());
            let Some(r) = source.and_then(|s| s.reorder) else {
                return;
            };
            if from != to {
                (r.move_row)(from as usize, to as usize);
            }
        });
    }

    /// May this row be swiped away? A guarded row is refused at delete time (docs/list.md).
    pub(crate) fn list_can_delete(host_id: u64, index: u32) -> bool {
        day_spec::ffi_guard::contain(false, || {
            let source = LIST_SOURCES.with(|m| m.borrow().get(&host_id).cloned());
            let Some(source) = source else { return false };
            let Some(d) = source.delete.as_ref() else {
                return false;
            };
            let index = index as usize;
            index < (source.len)() && (d.can_delete)(index)
        })
    }

    /// Commit a swipe-to-delete through the sync seam (shortens day's snapshot, defers the app
    /// callback); the list reloads the adapter afterwards. True on commit.
    pub(crate) fn list_delete(host_id: u64, index: u32) -> bool {
        day_spec::ffi_guard::contain(false, || {
            if !list_can_delete(host_id, index) {
                return false;
            }
            let source = LIST_SOURCES.with(|m| m.borrow().get(&host_id).cloned());
            let Some(d) = source.and_then(|s| s.delete) else {
                return false;
            };
            (d.delete_row)(index as usize);
            true
        })
    }

    /// A `NavDestination` disappeared on the ArkTS side (docs/navigation.md). For a pop DAY
    /// initiated (`NavPatch::Popped`) this is just the acknowledgment; for a NATIVE back
    /// (system gesture / title-bar back button) sync the route state: the toolkit already
    /// popped, so the host receives `NavBack { already_popped: true }`.
    pub fn nav_popped(owner: u64, key: u64) {
        day_spec::ffi_guard::contain((), || nav_popped_inner(owner, key));
    }

    /// An adaptive host's Navigation decided its presentation (docs/size-classes.md): the
    /// toolkit tells Day (`Cap::NavRepresent = Emulated`), and the pieces layer reconciles its
    /// model to what ArkUI already drew, the way it does for `SlidingPaneLayout` on Android.
    pub fn nav_presented(owner: u64, split: bool) {
        use day_spec::props::NavPresentation;
        day_spec::ffi_guard::contain((), || {
            let next = if split {
                NavPresentation::Split
            } else {
                NavPresentation::Stack
            };
            emit(day_spec::NodeId(owner), Event::NavPresentationChanged(next));
        });
    }

    fn nav_popped_inner(owner: u64, key: u64) {
        let host = NAV_OWNERS.with(|m| m.borrow().get(&key).copied());
        let Some(host) =
            host.filter(|h| NAV_HOSTS.with(|m| m.borrow().get(h).copied()) == Some(owner))
        else {
            return;
        };
        // The destination's content tree is gone: if the page is still mounted (its Remove
        // patch hasn't landed yet), mark the key so that Remove skips the dead slot.
        if NAV_PUSHED.with(|m| m.borrow().values().any(|k| *k == key)) {
            NAV_POPPED_KEYS.with(|s| s.borrow_mut().insert(key));
        }
        // A destination that never landed can no longer be waited on.
        NAV_PENDING_PUSH.with(|s| {
            s.borrow_mut().remove(&key);
        });
        // Day-initiated pops retired their key from NAV_STACK already; a NATIVE back is the
        // toolkit popping on its own, so drop the key here (keeping Rust's order in sync
        // before the NavBack sync writes the pop into the route state).
        NAV_STACK.with(|s| {
            if let Some(stack) = s.borrow_mut().get_mut(&host) {
                stack.retain(|k| *k != key);
            }
        });
        // The page under it shows now: a page search field follows (docs/search.md).
        paint_page_search(false);
        let expected = NAV_EXPECT_POP.with(|e| e.borrow_mut().remove(&key));
        if expected {
            // The acknowledgment of a Day-initiated pop (`ui_idle`'s pending-pop signal).
            NAV_PENDING_POP.with(|p| {
                p.borrow_mut().remove(&key);
            });
        }
        if !NAV_PAGE_IDS.with(|m| m.borrow().values().any(|id| *id == key)) {
            NAV_OWNERS.with(|m| m.borrow_mut().remove(&key));
        }
        if !expected {
            emit(
                NodeId(owner),
                Event::NavBack {
                    already_popped: true,
                },
            );
        }
    }

    /// A guarded `NavDestination` consumed its back (ArkTS onBackPressed) and asks Day's guard to
    /// decide: emit `NavBack { already_popped: false }` (the native stack did NOT pop, unlike an
    /// unguarded back's [`nav_popped`]).
    pub fn nav_back_requested(owner: u64) {
        day_spec::ffi_guard::contain((), || {
            if NAV_HOSTS.with(|m| m.borrow().values().any(|id| *id == owner)) {
                emit(
                    NodeId(owner),
                    Event::NavBack {
                        already_popped: false,
                    },
                );
            }
        });
    }

    /// A destination's content area changed (vp): relayout that page in its real bounds. The
    /// first report for a key is also the push-landed signal `ui_idle` waits on.
    pub fn nav_area(key: u64, w: f64, h: f64) {
        day_spec::ffi_guard::contain((), || {
            if w > 0.0 && h > 0.0 {
                NAV_PENDING_PUSH.with(|s| {
                    s.borrow_mut().remove(&key);
                });
                if let Some(ptr) = NAV_PAGE_IDS.with(|m| {
                    m.borrow()
                        .iter()
                        .find(|(_, id)| **id == key)
                        .map(|(p, _)| *p)
                }) {
                    node::set_frame(ptr as Handle, 0.0, 0.0, w, h);
                }
                emit(NodeId(key), Event::FrameChanged(Size::new(w, h)));
            }
        });
    }

    /// A title-bar action was tapped (docs/toolbars.md). The bar's menu items carry only an
    /// action id and an optional segment index. A toggle flips; an explicit choice selects
    /// that segment (the legacy action-only path cycles); other items run their command.
    /// Recheck enablement and index bounds because an open popup may outlive a model patch.
    pub fn nav_menu_action(action: u64, selection: i32) {
        day_spec::ffi_guard::contain((), || {
            use day_spec::{ToolbarItemKind as K, ToolbarValue as V};
            let item = WINDOW_BAR.with(|b| b.borrow().by_action(action).cloned());
            if item.as_ref().is_some_and(|i| !i.enabled) {
                return;
            }
            if selection >= 0 {
                if let Some(day_spec::ToolbarItem {
                    kind: K::Segmented { segments, .. },
                    ..
                }) = item
                    && (selection as usize) < segments.len()
                {
                    emit(
                        day_spec::WINDOW_NODE,
                        Event::ToolbarChanged {
                            action,
                            value: V::Selected(selection as usize),
                        },
                    );
                }
                return;
            }
            let ev = match item.map(|i| i.kind) {
                Some(K::Toggle { on }) => Event::ToolbarChanged {
                    action,
                    value: V::On(!on),
                },
                Some(K::Segmented { segments, selected }) if !segments.is_empty() => {
                    Event::ToolbarChanged {
                        action,
                        value: V::Selected((selected + 1) % segments.len()),
                    }
                }
                _ => Event::MenuAction(action),
            };
            emit(day_spec::WINDOW_NODE, ev);
        });
    }

    /// The user edited the navigation surface's search field (docs/search.md): reported against
    /// the nav host, where the `.searchable()` surface listens, whatever its placement asked for.
    pub fn nav_search_changed(owner: u64, text: &str) {
        day_spec::ffi_guard::contain((), || {
            if NAV_HOSTS.with(|m| m.borrow().values().any(|id| *id == owner)) {
                emit(NodeId(owner), Event::SearchChanged(text.to_owned()));
            }
        });
    }

    /// The user pressed the navigation surface's search key (docs/search.md). The host reported
    /// the text through [`nav_search_changed`] first, so this follows the last edit.
    pub fn nav_search_submitted(owner: u64, text: &str) {
        day_spec::ffi_guard::contain((), || {
            if NAV_HOSTS.with(|m| m.borrow().values().any(|id| *id == owner)) {
                emit(NodeId(owner), Event::SearchSubmitted(text.to_owned()));
            }
        });
    }

    /// The user edited (or, with `submit`, submitted) a page's search field (docs/search.md):
    /// the window bar's `day::search` item, drawn on host `owner`'s page by
    /// [`paint_page_search`]. Reported as that item's value: the text when it differs from what
    /// Day last had, then the submission, so a submit always follows the text it carries.
    pub fn nav_page_search(owner: u64, text: &str, submit: bool) {
        day_spec::ffi_guard::contain((), || {
            use day_spec::{ToolbarItemKind as K, ToolbarValue as V};
            if !PAGE_SEARCH.with(|m| m.borrow().get(&owner).is_some_and(|(page, ..)| *page != 0)) {
                return;
            }
            let Some((action, had)) = WINDOW_BAR.with(|b| {
                b.borrow()
                    .get(day_spec::SEARCH_ITEM_ID)
                    .and_then(|i| match &i.kind {
                        K::Search { text, .. } => Some((i.action, text.clone())),
                        _ => None,
                    })
            }) else {
                return;
            };
            if had != text {
                // Day does not echo the user's own edit back, so the mirror takes it here: a
                // later repaint must not put the old text back in the field.
                WINDOW_BAR.with(|b| {
                    b.borrow_mut().patch(&day_spec::ToolbarPatch::Text {
                        item: day_spec::SEARCH_ITEM_ID.to_owned(),
                        text: text.to_owned(),
                    })
                });
                emit(
                    day_spec::WINDOW_NODE,
                    Event::ToolbarChanged {
                        action,
                        value: V::Text(text.to_owned()),
                    },
                );
                // Every other host drawing the field (a hidden tab's) takes the text too.
                paint_page_search(false);
            }
            if submit {
                emit(
                    day_spec::WINDOW_NODE,
                    Event::ToolbarChanged {
                        action,
                        value: V::Submit(text.to_owned()),
                    },
                );
            }
        });
    }

    /// The navigation host `host` sits inside, and the key of the page it sits in: a nested
    /// `nav_stack`'s Navigation is mounted in a page of the one around it. Walks the C-API
    /// parents up to the first page an enclosing host owns.
    fn nav_enclosing(host: usize) -> Option<(usize, u64)> {
        let mut n = node::parent(host as Handle);
        // Bounded: a tree is never this deep, and a cycle must not hang the UI thread.
        for _ in 0..1024 {
            if n.is_null() {
                return None;
            }
            let outer = NAV_PAGE_IDS
                .with(|m| m.borrow().get(&(n as usize)).copied())
                .and_then(|key| {
                    NAV_OWNERS
                        .with(|m| m.borrow().get(&key).copied())
                        .filter(|o| *o != host)
                        .map(|o| (o, key))
                });
            if outer.is_some() {
                return outer;
            }
            n = node::parent(n);
        }
        None
    }

    /// The page host `host` shows on top: its last pushed destination's key, else -1 for its
    /// root page.
    fn nav_top(host: usize) -> i64 {
        NAV_STACK
            .with(|s| s.borrow().get(&host).and_then(|s| s.last().copied()))
            .map_or(-1, |k| k as i64)
    }

    /// Draw the window bar's `day::search` item (docs/search.md, "Page search") as an ArkUI
    /// `Search` at the top of the page that declared it, under its title bar, the place the
    /// navigation surface's inline field takes on the root page.
    ///
    /// The bar is one merged model and says nothing of which page contributed the item; Day
    /// merges only the showing pages, so the field goes on the page each host shows. A sidebar
    /// column's item rides the outermost hosts' root pages; any other the innermost showing
    /// hosts' top pages, so a `nav_stack` nested in a detail page carries the field rather than
    /// the destination around it as well. Each host is told only what changed; `focus` asks the
    /// drawn fields for focus.
    fn paint_page_search(focus: bool) {
        use day_spec::ToolbarItemKind as K;
        let item = WINDOW_BAR.with(|b| b.borrow().get(day_spec::SEARCH_ITEM_ID).cloned());
        let mut wanted: HashMap<u64, (i64, String, String)> = HashMap::new();
        if let Some(day_spec::ToolbarItem {
            kind: K::Search {
                text, placeholder, ..
            },
            column,
            ..
        }) = item
        {
            let hosts: Vec<(usize, u64)> =
                NAV_HOSTS.with(|m| m.borrow().iter().map(|(h, o)| (*h, *o)).collect());
            let enclosing: Vec<Option<(usize, u64)>> =
                hosts.iter().map(|(h, _)| nav_enclosing(*h)).collect();
            for (at, (host, owner)) in hosts.iter().enumerate() {
                let page = if column == day_spec::ToolbarColumn::Sidebar {
                    enclosing[at].is_none().then_some(-1)
                } else {
                    // A host whose showing page holds another host leaves the field to it.
                    let top = nav_top(*host);
                    let covered = enclosing
                        .iter()
                        .flatten()
                        .any(|(outer, key)| outer == host && (top == -1 || top == *key as i64));
                    (!covered).then_some(top)
                };
                if let Some(page) = page {
                    wanted.insert(*owner, (page, placeholder.clone(), text.clone()));
                }
            }
        }
        // Decided under the borrow, drawn after it: the host may call back in synchronously.
        let calls: Vec<(u64, i64, String, String)> = PAGE_SEARCH.with(|m| {
            let mut drawn = m.borrow_mut();
            let mut calls: Vec<_> = drawn
                .keys()
                .filter(|o| !wanted.contains_key(o))
                .map(|o| (*o, 0, String::new(), String::new()))
                .collect();
            calls.extend(
                wanted
                    .iter()
                    .filter(|(o, w)| focus || drawn.get(o) != Some(w))
                    .map(|(o, (page, prompt, text))| (*o, *page, prompt.clone(), text.clone())),
            );
            *drawn = wanted;
            calls
        });
        for (owner, page, prompt, text) in calls {
            crate::host_api::nav_set_page_search(owner, page, &prompt, &text, focus && page != 0);
        }
    }

    /// Paint the window toolbar onto the Navigation's title bars (docs/toolbars.md): one
    /// `.menus()` item per action, shown on the root page and every pushed page alike. The bar
    /// uses native buttons and popup menus through Navigation's custom builder. Page actions
    /// precede window actions. The host tints template icons using system colors, preserves
    /// toggle state, and exposes segment choices rather than silently cycling on a tap.
    /// A pull-down's entries remain flattened; separators, labels and search draw nothing here.
    /// Wire format: five newline-separated parallel fields. Segment addresses are `id:index`
    /// and their label field is `current title` followed by U+001F-separated choices. Enabled
    /// carries bit 0 = enabled, bit 1 = checked. User text is stripped of wire separators.
    fn paint_window_bar() {
        use day_spec::ToolbarItemKind as K;
        let (mut icons, mut labels, mut actions, mut enabled) =
            (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        let mut scopes = Vec::new();
        WINDOW_BAR.with(|b| {
            // No sidebar toggle here: Navigation's own nav bar shows and hides itself.
            let bar = b.borrow();
            let (page, window): (Vec<_>, Vec<_>) = bar
                .items()
                .iter()
                .filter(|i| i.id != day_spec::SIDEBAR_TOGGLE_ID)
                .partition(|i| {
                    matches!(
                        i.column,
                        day_spec::ToolbarColumn::Detail | day_spec::ToolbarColumn::List
                    )
                });
            for item in page.into_iter().chain(window) {
                // Which title bars carry the item (docs/toolbars.md): a detail or list
                // column's over its page (1), the sidebar column's over the root page (0),
                // the window's over both (2). Stacked, only one bar shows at a time, so this
                // changes nothing there; tiled, both show, and each column's commands sit
                // over that column, the way a desktop toolbar spans its panes.
                let scope = match item.column {
                    day_spec::ToolbarColumn::Detail | day_spec::ToolbarColumn::List => "1",
                    day_spec::ToolbarColumn::Sidebar => "0",
                    day_spec::ToolbarColumn::Window => "2",
                };
                let mut add =
                    |icon: Option<&day_spec::Icon>, label: &str, action: u64, on: bool| {
                        if action == 0 {
                            return;
                        }
                        icons.push(icon.and_then(icon_source).unwrap_or_default());
                        let clean = |text: &str| text.replace(['\n', '\u{1f}'], " ");
                        if let K::Segmented { segments, selected } = &item.kind {
                            let mut titles = vec![clean(label)];
                            titles.extend(segments.iter().map(|s| clean(&s.title)));
                            labels.push(titles.join("\u{1f}"));
                            actions.push(format!("{action}:{selected}"));
                        } else {
                            labels.push(clean(label));
                            actions.push(action.to_string());
                        }
                        // Bit 0: enabled; bit 1: checked. Preserve disabled checked state too.
                        let checked = matches!(item.kind, K::Toggle { on: true });
                        enabled.push((u8::from(on) | (u8::from(checked) << 1)).to_string());
                        scopes.push(scope);
                    };
                match &item.kind {
                    K::Button | K::Toggle { .. } => {
                        add(item.icon.as_ref(), &item.label, item.action, item.enabled);
                    }
                    // The choice in force names the control and lends it its glyph, the way a
                    // Material bar folds one (day-toolkit-material).
                    K::Segmented { segments, selected } => {
                        let seg = segments.get(*selected);
                        add(
                            seg.and_then(|s| s.icon.as_ref()).or(item.icon.as_ref()),
                            seg.map_or(item.label.as_str(), |s| s.title.as_str()),
                            item.action,
                            item.enabled,
                        );
                    }
                    K::Menu { items } => {
                        for entry in items {
                            if let day_spec::MenuItem::Action {
                                label,
                                action,
                                enabled: on,
                                ..
                            } = entry
                            {
                                add(None, label, *action, *on && item.enabled);
                            }
                        }
                    }
                    K::Search { .. } | K::Label | K::Separator => {}
                }
            }
        });
        crate::host_api::nav_set_menu(
            &icons.join("\n"),
            &labels.join("\n"),
            &actions.join("\n"),
            &scopes.join("\n"),
            &enabled.join("\n"),
        );
    }

    /// Whether `h` is a secondary window's root (a `DayWindowAbility` page). The title-bar actions
    /// belong to the primary window's `Navigation`; a secondary page has no such bar, so its
    /// toolbar is not drawn, and its edits must not land in the primary's model (docs/toolbars.md).
    fn is_secondary_root(h: &AHandle) -> bool {
        let ptr = h.0 as usize;
        SECONDARY.with(|s| s.borrow().iter().any(|(_, stack)| *stack == ptr))
    }

    /// What a node shows, read back from ArkUI's own attributes (`Toolkit::read_native`). Only
    /// what is read is reported; the accessibility group stays unread (`found: false`), since
    /// ArkUI reports a component's default announcement nowhere a getter reaches.
    fn read_native(n: Handle) -> day_spec::NativeSnapshot {
        use ohos_sys::arkui::native_node::ArkUI_NodeAttributeType as Attr;
        use ohos_sys::arkui::native_type::{ArkUI_TextInputType as Type, ArkUI_Visibility};
        let mut snap = day_spec::NativeSnapshot::default();
        if n.is_null() {
            return snap;
        }
        // An item without a string is an unread attribute, not an empty one.
        let string = |n: Handle, attr: Attr| {
            node::get_item(n, attr)
                .filter(|it| !it.string.is_null())
                .map(|it| node::text_of(it.string))
        };
        match node::node_type(n) {
            Some(node::TEXT) => {
                // A label with runs keeps its text in SPAN children (`set_label_runs`), the
                // Text's own content cleared.
                // The spans come from the backend's own list: ArkUI's child walk does not return a
                // Text's spans (`node::label_spans`).
                let own = string(n, Attr::NODE_TEXT_CONTENT);
                let spans = node::label_spans(n);
                snap.text = match own {
                    Some(own) if own.is_empty() && !spans.is_empty() => spans
                        .iter()
                        .map(|&c| string(c, Attr::NODE_SPAN_CONTENT))
                        .collect::<Option<String>>(),
                    own => own,
                };
            }
            Some(node::BUTTON) => {
                // An icon button's title is a Text beside the image (`apply_button_content`),
                // padded with two spaces; an icon-only one shows no text.
                let content = BUTTON_CHILDREN.with(|m| {
                    m.borrow()
                        .get(&(n as usize))
                        .map(|children| children.get(2).map(|label| label.0))
                });
                snap.text = match content {
                    Some(Some(label)) => string(label, Attr::NODE_TEXT_CONTENT)
                        .map(|s| s.strip_prefix("  ").map(str::to_owned).unwrap_or(s)),
                    Some(None) => None,
                    None => string(n, Attr::NODE_BUTTON_LABEL),
                };
                // The selected state (`apply_button_selected`), which the node itself has no
                // attribute for.
                snap.checked = BUTTON_SELECTED.with(|m| m.borrow().get(&(n as usize)).copied());
            }
            Some(node::TEXT_INPUT) => {
                // A password type masks the text: nothing is reported, nor for an unread type.
                let masked = node::get_i32(n, Attr::NODE_TEXT_INPUT_TYPE, 0).is_none_or(|t| {
                    [
                        Type::ARKUI_TEXTINPUT_TYPE_PASSWORD,
                        Type::ARKUI_TEXTINPUT_TYPE_NUMBER_PASSWORD,
                        Type::ARKUI_TEXTINPUT_TYPE_NEW_PASSWORD,
                    ]
                    .iter()
                    .any(|ty| ty.0 as i32 == t)
                });
                if !masked {
                    snap.text = string(n, Attr::NODE_TEXT_INPUT_TEXT);
                }
            }
            Some(node::TEXT_AREA) => snap.text = string(n, Attr::NODE_TEXT_AREA_TEXT),
            Some(node::TOGGLE | node::CHECKBOX) => {
                snap.checked = node::get_i32(n, node::toggle_attr(n), 0).map(|v| v != 0);
            }
            Some(node::SLIDER) => {
                // ArkUI's 0..100, mapped back onto the range Day gave (`normalize`).
                let range = CTRL_NODE
                    .with(|m| m.borrow().get(&(n as usize)).copied())
                    .and_then(|id| SLIDER_RANGE.with(|m| m.borrow().get(&id).copied()));
                snap.number = node::get_f32(n, Attr::NODE_SLIDER_VALUE, 0)
                    .zip(range)
                    .map(|(v, (min, max))| min + f64::from(v) / 100.0 * (max - min));
            }
            Some(node::TEXT_PICKER) => {
                // The wheel's option at its selected index, split the way `set_picker` joined
                // the range. A menu or segmented picker is an ArkTS piece, out of a getter's reach.
                // The index slot is a u32, read as i32: the same bits for any real index.
                let selected = node::get_i32(n, Attr::NODE_TEXT_PICKER_OPTION_SELECTED, 0)
                    .and_then(|i| usize::try_from(i).ok());
                snap.text = string(n, Attr::NODE_TEXT_PICKER_OPTION_RANGE)
                    .zip(selected)
                    .and_then(|(range, i)| range.split(';').nth(i).map(str::to_owned));
            }
            Some(node::PROGRESS) => {
                // The fraction over the total `set_progress` wrote; a spinner has no value.
                let total = node::get_f32(n, Attr::NODE_PROGRESS_TOTAL, 0).filter(|t| *t > 0.0);
                snap.number = node::get_f32(n, Attr::NODE_PROGRESS_VALUE, 0)
                    .zip(total)
                    .map(|(v, total)| f64::from(v) / f64::from(total));
            }
            _ => {}
        }
        snap.enabled = node::get_i32(n, Attr::NODE_ENABLED, 0).map(|v| v != 0);

        // Walk the C-API ancestors up to a window root: the primary root, the cover layer above
        // it, or a secondary window's. The walk stops short of one where a node sits in an
        // ArkTS host (a Navigation page, a piece), whose own visibility is out of reach.
        // `Platform::run` consumes ROOT when it hands the handle to day-core. Native
        // inspection runs after that handoff, so use the lifetime-long root record,
        // as window snapshots do, or every primary-window frame stays unread.
        let primary = ROOT_KEEP.with(|r| r.get().map(|(root, _, _)| root));
        let cover = COVER_ROOT.with(std::cell::Cell::get).map(|(p, _, _)| p);
        let secondaries: Vec<usize> =
            SECONDARY.with(|s| s.borrow().iter().map(|(_, p)| *p).collect());
        let visible = ArkUI_Visibility::ARKUI_VISIBILITY_VISIBLE.0 as i32;
        let (mut hidden, mut unread, mut window) = (false, false, None);
        let mut at = n;
        // Bounded: a tree is never this deep, and a cycle must not hang the reader.
        for _ in 0..4096 {
            if at.is_null() {
                break;
            }
            match node::get_i32(at, Attr::NODE_VISIBILITY, 0) {
                Some(v) if v != visible => hidden = true,
                Some(_) => {}
                None => unread = true,
            }
            let ptr = at as usize;
            if Some(ptr) == primary || Some(ptr) == cover {
                window = primary;
                break;
            }
            if secondaries.contains(&ptr) {
                window = Some(ptr);
                break;
            }
            at = node::parent(at);
        }
        snap.visible = if hidden {
            Some(false)
        } else if window.is_some() && !unread {
            Some(true)
        } else {
            None
        };

        // The frame against its window's root, Day's content area there. A node the walk did
        // not place still has one window to be in while no secondary is open.
        let base = window.or_else(|| primary.filter(|_| secondaries.is_empty()));
        if let Some(base) = base
            && let Some((x, y, w, h)) = node::layout_frame_px(n)
            && let Some((bx, by, _, _)) = node::layout_frame_px(base as Handle)
        {
            let d = node::density();
            snap.frame = Some(Rect::new((x - bx) / d, (y - by) / d, w / d, h / d));
        }
        snap
    }

    /// The ArkTS host reports a ROOT area change after start (keyboard RESIZE avoidance,
    /// rotation, window resize), routed to Day as a window resize, the shared rail
    /// (docs/focus.md; same shape as Android's kind-15 event). `keyboard` is the keyboard's
    /// avoid-area height, which the size class adds back: a tablet typing is still a tablet.
    pub fn resized(w: f64, h: f64, keyboard: f64) {
        day_spec::ffi_guard::contain((), || {
            if w > 0.0 && h > 0.0 {
                ROOT_KEEP.with(|r| {
                    if let Some((ptr, _, _)) = r.get() {
                        r.set(Some((ptr, w, h)));
                    }
                });
                let size = Size::new(w, h);
                day_core::note_keyboard_overlap(day_spec::WINDOW_NODE, size, keyboard.max(0.0));
                emit(day_spec::WINDOW_NODE, Event::WindowResized(size));
            }
        });
    }

    /// The permission seam for `day-part-permissions` (docs/permissions.md): the part reaches this
    /// by `dlsym` rather than a link-time dependency on this toolkit, and it forwards to the
    /// host's ArkTS-registered prompter. 1 when the request went out (`cb` then runs on the JS
    /// thread with the request id and a bit mask of the grants), 0 when no prompter is
    /// registered, in which case `cb` is never called.
    #[unsafe(no_mangle)]
    #[allow(clippy::not_unsafe_ptr_arg_deref)] // `names` is a valid C string from the part
    pub extern "C" fn day_arkui_request_permissions(
        req: u64,
        names: *const std::ffi::c_char,
        cb: extern "C" fn(u64, u64),
    ) -> std::ffi::c_int {
        day_spec::ffi_guard::contain(0, || {
            let names = node::text_of(names);
            std::ffi::c_int::from(crate::host_api::request_permissions(req, &names, cb))
        })
    }

    /// daybridge's door to an ArkTS arm (docs/bridge.md "Callbacks"): `day_bridge::arkts::invoke`
    /// finds this by `dlsym` rather than a link-time dependency on this toolkit, and it runs the
    /// registered function on the JS thread.
    #[unsafe(no_mangle)]
    #[allow(clippy::not_unsafe_ptr_arg_deref)] // `symbol`/`args` are valid for the call, per the bridge
    pub extern "C" fn day_arkui_bridge_invoke(
        symbol: *const std::ffi::c_char,
        args: *const std::ffi::c_void,
        n: usize,
        done: u64,
        ret: *mut std::ffi::c_void,
    ) -> std::ffi::c_int {
        day_spec::ffi_guard::contain(2, || {
            // SAFETY: the bridge passes `n` `Arg`s of the layout `bridge::Arg` mirrors.
            unsafe { crate::bridge::invoke(symbol, args.cast(), n, done, ret.cast()) }
        })
    }

    /// Whether the caller is the JS thread, the UI thread of a Day app here, where a bridged
    /// crate's blocking call cannot wait for an ArkTS answer.
    #[unsafe(no_mangle)]
    pub extern "C" fn day_arkui_bridge_on_js_thread() -> std::ffi::c_int {
        std::ffi::c_int::from(crate::main_thread::on_js_thread())
    }

    /// The ArkTS host reports the app cache dir here (docs/files.md); it's the app-writable staging
    /// area for `save_file(..)`, since HarmonyOS's OS temp dir isn't writable by the app.
    pub fn set_cache_dir(path: &str) {
        day_spec::ffi_guard::contain((), || {
            if !path.is_empty() {
                day_spec::present::set_app_temp_dir(path.to_owned());
            }
        });
    }

    /// The ArkUI backend. `new` collects any externally-registered renderers (§8.2), like the others.
    pub struct ArkUi {
        registry: Registry<ArkUi>,
    }

    #[distributed_slice]
    pub static RENDERERS: [fn() -> Renderer<ArkUi>];

    impl ArkUi {
        #[must_use]
        pub fn new() -> Self {
            let mut registry = Registry::default();
            for f in RENDERERS {
                registry.register(f());
            }
            ArkUi { registry }
        }
    }

    impl Default for ArkUi {
        fn default() -> Self {
            Self::new()
        }
    }

    /// Warn once per kind that this backend has no registered renderer for `kind`, before falling
    /// back to a placeholder (an empty stack node). A missing renderer usually means the piece's
    /// `arkui` feature wasn't enabled. Deduped per kind so it doesn't spam the log.
    fn warn_missing_renderer(kind: PieceKind) {
        day_spec::placeholder::report(kind, "arkui");
    }

    impl Toolkit for ArkUi {
        type Handle = AHandle;

        fn realize(&mut self, kind: PieceKind, props: &dyn Any, id: NodeId) -> AHandle {
            match Builtin::from_key(kind) {
                Some(Builtin::Container) => {
                    let n = new_node(node::STACK);
                    // No input of its own until something attaches it (docs/gestures.md
                    // "Pass-through"); its children keep theirs.
                    node::make_passive(n.0);
                    if let Some(p) = props.downcast_ref::<ContainerProps>() {
                        if p.role == Some(day_spec::SurfaceRole::SectionCard) {
                            // A translucent neutral fill reads as a subtle card on both the
                            // light and dark ArkUI themes (no public semantic-fill API).
                            SURFACE_ROLE.with(|m| m.insert(n.0 as usize, ()));
                            themed(
                                n.0 as usize,
                                n.0,
                                Paint::Background,
                                0x1480_8080,
                                0x2EFF_FFFF,
                            );
                        } else if p.role == Some(day_spec::SurfaceRole::Window) {
                            // The window background an opaque cover paints.
                            SURFACE_ROLE.with(|m| m.insert(n.0 as usize, ()));
                            themed(
                                n.0 as usize,
                                n.0,
                                Paint::Background,
                                0xFFFF_FFFF,
                                0xFF1A_1A1C,
                            );
                        }
                        apply_surface(n.0, p, true);
                    }
                    n
                }
                Some(Builtin::Scroll) => {
                    let n = new_node(node::SCROLL);
                    let scroll = props.downcast_ref::<day_spec::props::ScrollProps>();
                    let horizontal = scroll.is_some_and(|p| p.horizontal);
                    node::scroll_direction(n.0, horizontal);
                    if let Some(p) = scroll {
                        node::scroll_preferences(n.0, p);
                        // Offsets and phases only for an app that observes them
                        // (docs/scroll.md).
                        crate::events::track_scroll(n.0, id.0, p.track_offset, p.track_phase);
                    }
                    // The one real child ArkUI's Scroll measures its extent from (see
                    // [`SCROLL_CONTENT`]); day children land inside it via `insert`.
                    let content = new_node(node::STACK);
                    node::insert_child(n.0, content.0, 0);
                    SCROLL_CONTENT
                        .with(|m| m.borrow_mut().insert(n.0 as usize, content.0 as usize));
                    n
                }
                Some(Builtin::Image) => {
                    // Here and in every arm below: a props-type mismatch degrades to the same
                    // empty-stack placeholder a missing renderer gets (`props_of` reported it):
                    // realize runs inside native up-calls, where a panic is a process kill.
                    let Some(p) = day_spec::props_of::<ImageProps>(kind, "arkui", props) else {
                        return new_node(node::STACK);
                    };
                    let n = new_node(node::IMAGE);
                    // Resolve `image("name")` through the app's rawfile store, the only resource
                    // root the OpenHarmony NDK can address from native code (app.media is ArkTS-only,
                    // §18.3). The CLI stages each image uncompressed to resources/rawfile/day/<name>
                    // normalized to PNG, so a bare `source` (no extension) maps to `day/<source>.png`.
                    // A vector name resolves to its staged SVG instead (docs/vectors.md): ArkUI
                    // renders it natively at display size, and `.tint(…)` recolors it via
                    // SourceIn compositing (untinted = as authored, matching every backend). A
                    // TEMPLATE glyph with no tint takes the mode's primary text color instead,
                    // repainted on a switch like an un-colored label (docs/vectors.md
                    // "Template"); a raster template with no tint draws as authored.
                    // Bytes and Decoded arrive from `day::decode_image` (docs/images.md), so an
                    // `image()` piece can show a download or a pasted PNG with no staged resource
                    // behind it. A tint recolors every one of them the same way: the color layer
                    // composites over whatever the image node drew.
                    node::make_passive(n.0);
                    arkui_apply_image_source(n.0, &p.source, p.tint);
                    if p.template && p.tint.is_none() && arkui_image_is_svg(&p.source) {
                        themed(n.0 as usize, n.0, Paint::ImageFill, TEXT_LIGHT, TEXT_DARK);
                    }
                    // Scaling (§18.3): ArkUI_ObjectFit CONTAIN=0 (fit) / COVER=1 (fill) / FILL=3.
                    let fit = match p.content_mode {
                        ContentMode::Fit => 0,
                        ContentMode::Fill => 1,
                        ContentMode::Stretch => 3,
                    };
                    node::set_image_fit(n.0, fit);
                    n
                }
                Some(Builtin::Label) => {
                    let Some(p) = day_spec::props_of::<LabelProps>(kind, "arkui", props) else {
                        return new_node(node::STACK);
                    };
                    let n = new_node(node::TEXT);
                    CTRL_NODE.with(|m| m.borrow_mut().insert(n.0 as usize, id.0));
                    node::set_text(n.0, &p.text);
                    node::set_font_size(n.0, label_fp(p.font));
                    if let Some(c) = p.color {
                        paint_ink(n.0 as usize, n.0, Paint::Font, c);
                    } else {
                        // Text defaults don't re-theme through the C API: an un-colored
                        // label takes the mode's primary text color, repainted on a switch.
                        themed(n.0 as usize, n.0, Paint::Font, TEXT_LIGHT, TEXT_DARK);
                    }
                    apply_font_attrs(n.0, p.font);
                    if !p.runs.is_empty() {
                        set_label_runs(n.0, &p.text, &p.runs);
                    }
                    if p.align != day_spec::props::TextAlign::Leading {
                        node::label_align(n.0, p.align);
                    }
                    // After the font: spacing and line height are multiples of its size.
                    apply_paragraph(n.0, p.paragraph(), p.wraps);
                    n
                }
                Some(Builtin::Button) => {
                    let Some(p) = day_spec::props_of::<ButtonProps>(kind, "arkui", props) else {
                        return new_node(node::STACK);
                    };
                    let n = new_node(node::BUTTON);
                    node::set_button_label(n.0, &p.title);
                    node::register_event(n.0, node::EV_CLICK, id.0);
                    node::enable_focus(n.0, id.0, false);
                    apply_button_style(n.0, p.style);
                    if p.icon.is_some() {
                        apply_button_content(n, &p.title, p.icon.as_ref(), p.icon_only);
                    }
                    node::set_enabled(n.0, p.enabled);
                    apply_button_selected(n.0, p.selected);
                    n
                }
                Some(Builtin::TextField) => {
                    let Some(p) = day_spec::props_of::<TextFieldProps>(kind, "arkui", props) else {
                        return new_node(node::STACK);
                    };
                    let n = new_node(node::TEXT_INPUT);
                    CTRL_NODE.with(|m| m.borrow_mut().insert(n.0 as usize, id.0));
                    TEXT_ECHO.with(|m| m.borrow_mut().insert(id.0, p.text.clone()));
                    INPUT_FIELDS.with(|m| m.borrow_mut().insert(id.0, InputField::default()));
                    node::set_input_text(n.0, &p.text);
                    node::set_placeholder(n.0, &p.placeholder);
                    if p.plain {
                        node::set_border(n.0, 0., 0);
                        node::set_bg_color(n.0, 0);
                    }
                    // NODE_TEXT_ALIGN applies to a text input as to a label (`TextField::align`).
                    if p.align.single_line() != day_spec::props::TextAlign::Leading {
                        node::label_align(n.0, p.align.single_line());
                    }
                    node::register_event(n.0, node::EV_TEXT_INPUT_CHANGE, id.0);
                    node::enable_focus(n.0, id.0, true);
                    node::set_enabled(n.0, p.enabled);
                    n
                }
                // Multi-line editor (docs/textarea.md): ARKUI_NODE_TEXT_AREA. min/max-lines
                // aren't a native attribute here: the node grows with content and the measure
                // arm bounds it.
                Some(Builtin::TextArea) => {
                    let Some(p) = day_spec::props_of::<TextAreaProps>(kind, "arkui", props) else {
                        return new_node(node::STACK);
                    };
                    let n = new_node(node::TEXT_AREA);
                    CTRL_NODE.with(|m| m.borrow_mut().insert(n.0 as usize, id.0));
                    TEXT_ECHO.with(|m| m.borrow_mut().insert(id.0, p.text.clone()));
                    INPUT_FIELDS.with(|m| {
                        m.borrow_mut().insert(
                            id.0,
                            InputField {
                                held: (!p.editable).then(|| p.text.clone()),
                                area_selectable: Some(p.selectable),
                                submit_on_enter: p.submit_on_enter,
                                ..Default::default()
                            },
                        )
                    });
                    // The app's style, in fp like a label's; a line is half again its size,
                    // the editor's own spacing.
                    let font = FontSpec::new(p.font);
                    node::set_font_size(n.0, label_fp(font));
                    apply_font_attrs(n.0, font);
                    let line = label_fp(font) * 1.5;
                    TEXTAREA_LINES.with(|m| {
                        m.borrow_mut()
                            .insert(n.0 as usize, (p.min_lines, p.max_lines, line))
                    });
                    node::set_textarea_text(n.0, &p.text);
                    node::set_textarea_placeholder(n.0, &p.placeholder);
                    node::register_event(n.0, node::EV_TEXT_AREA_CHANGE, id.0);
                    node::watch_textarea_edits(n.0, id.0);
                    if p.submit_on_enter {
                        node::enable_textarea_submit(n.0, id.0);
                    }
                    node::set_textarea_editable(n.0, p.editable);
                    node::set_textarea_selectable(n.0, p.selectable);
                    node::enable_focus(n.0, id.0, false);
                    n
                }
                // Option picker (docs/picker.md). A menu picker is HarmonyOS's own dropdown, the
                // ArkTS `Select` the host registers (DaySelect.ets; the C node API has no select
                // kind). The same host builds a compact button row for segmented pickers.
                // Inline pickers and hosts without the built-in piece use the TEXT_PICKER wheel.
                Some(Builtin::Picker) => {
                    let Some(p) = day_spec::props_of::<PickerProps>(kind, "arkui", props) else {
                        return new_node(node::STACK);
                    };
                    if matches!(p.style, PickerStyle::Menu | PickerStyle::Segmented)
                        && let Some(n) = piece::try_make(
                            if p.style == PickerStyle::Segmented {
                                SEGMENTED_PICKER_KIND
                            } else {
                                MENU_PICKER_KIND
                            },
                            id,
                            &select_props(Some(p.selected), &p.options),
                        )
                    {
                        if !p.enabled {
                            set_picker_piece_enabled(&n, false);
                        }
                        if p.style == PickerStyle::Segmented {
                            size_segmented_picker(&n, &p.options);
                        } else {
                            size_menu_picker(
                                &n,
                                p.options.get(p.selected).map(String::as_str),
                                &p.options,
                            );
                        }
                        return n;
                    }
                    let n = new_node(node::TEXT_PICKER);
                    let joined = p.options.join(";");
                    PICKER_SELECTED.with(|m| m.insert(n.0 as usize, p.selected));
                    node::set_picker(n.0, &joined, p.selected as u32);
                    node::register_event(n.0, node::EV_TEXT_PICKER_CHANGE, id.0);
                    node::enable_focus(n.0, id.0, false);
                    node::set_enabled(n.0, p.enabled);
                    n
                }
                Some(Builtin::Toggle) => {
                    let Some(p) = day_spec::props_of::<ToggleProps>(kind, "arkui", props) else {
                        return new_node(node::STACK);
                    };
                    let checkbox = p.style == day_spec::props::ToggleStyle::Checkbox;
                    let n = new_node(if checkbox {
                        node::CHECKBOX
                    } else {
                        node::TOGGLE
                    });
                    // ArkUI's SwitchPattern (and CheckboxPattern) adds theme hot-zone margins by default. Day
                    // already allocates and positions the control's box; those margins
                    // otherwise shift the painted switch down/right into the next row.
                    // Keep the native switch and its hit handling, but own its outer spacing.
                    node::set_margin(n.0, 0.0);
                    CTRL_NODE.with(|m| m.borrow_mut().insert(n.0 as usize, id.0));
                    TOGGLE_GATE.with(|m| {
                        m.borrow_mut().insert(
                            id.0,
                            ToggleGate {
                                handle: n.0 as usize,
                                written: p.on,
                                armed: false,
                            },
                        )
                    });
                    node::set_toggle(n.0, p.on);
                    node::register_event(
                        n.0,
                        if checkbox {
                            node::EV_CHECKBOX_CHANGE
                        } else {
                            node::EV_TOGGLE_CHANGE
                        },
                        id.0,
                    );
                    // What arms the gate: the user's touch, or a key on the focused switch.
                    node::register_event(n.0, node::EV_TOUCH, id.0);
                    node::register_event(n.0, node::EV_KEY, id.0);
                    node::enable_focus(n.0, id.0, false);
                    node::set_enabled(n.0, p.enabled);
                    n
                }
                Some(Builtin::Slider) => {
                    let Some(p) = day_spec::props_of::<SliderProps>(kind, "arkui", props) else {
                        return new_node(node::STACK);
                    };
                    let n = new_node(node::SLIDER);
                    CTRL_NODE.with(|m| m.borrow_mut().insert(n.0 as usize, id.0));
                    SLIDER_ECHO.with(|m| m.borrow_mut().insert(id.0, p.value));
                    SLIDER_RANGE.with(|m| m.borrow_mut().insert(id.0, (p.min, p.max)));
                    node::set_slider(n.0, normalize(p.value, p.min, p.max));
                    node::register_event(n.0, node::EV_SLIDER_CHANGE, id.0);
                    node::enable_focus(n.0, id.0, false);
                    node::set_enabled(n.0, p.enabled);
                    n
                }
                // A 1-vp hairline: a thin Stack tinted with a faint separator color.
                Some(Builtin::Divider) => {
                    let n = new_node(node::STACK);
                    node::make_passive(n.0);
                    themed(
                        n.0 as usize,
                        n.0,
                        Paint::Background,
                        0x3300_0000,
                        0x33FF_FFFF,
                    );
                    n
                }
                // Determinate bar (ARKUI_NODE_PROGRESS) vs indeterminate spinner (LOADING_PROGRESS).
                Some(Builtin::Progress) => {
                    let Some(p) = day_spec::props_of::<ProgressProps>(kind, "arkui", props) else {
                        return new_node(node::STACK);
                    };
                    if p.value.is_none() {
                        return crate::controls::spinner::make(self, p, id);
                    }
                    match p.value {
                        Some(v) => {
                            let n = new_node(node::PROGRESS);
                            node::set_progress(n.0, v);
                            n
                        }
                        None => new_node(node::LOADING),
                    }
                }
                // Each stack is its own ArkTS Navigation, mounted through the piece bridge.
                // Root and pushed pages use that host's content slots, with native title bars,
                // transitions and Back. Tabs remain resident-page ownership boundaries.
                Some(Builtin::Nav) => {
                    let Some(p) = day_spec::props_of::<NavProps>(kind, "arkui", props) else {
                        return new_node(node::STACK);
                    };
                    // Rows as CHROME: a composed bottom bar over resident pages (see NavSuite).
                    // A compact window gets here through `Automatic`.
                    if p.presentation.rows_are_chrome() {
                        let host = new_node(node::COLUMN);
                        let pages = new_node(node::STACK);
                        let bar = new_node(node::ROW);
                        node::insert_child(host.0, pages.0, 0);
                        node::insert_child(host.0, bar.0, 1);
                        themed(
                            host.0 as usize,
                            bar.0,
                            Paint::Background,
                            0xFFF1_F3F5,
                            0xFF1C_1C1E,
                        );
                        SUITE_AWAITING_MENU.with(|c| c.set(Some(host.0 as usize)));
                        NAV_SUITES.with(|c| {
                            c.borrow_mut().insert(
                                host.0 as usize,
                                NavSuite {
                                    documents: p.documents.is_some(),
                                    pages,
                                    bar,
                                    items: Vec::new(),
                                    bar_items: Vec::new(),
                                    bar_inks: Vec::new(),
                                    selected: 0,
                                    page_size: Size::ZERO,
                                    placement: SuitePlacement::Bottom,
                                    menu: None,
                                    labels: Vec::new(),
                                    icons: Vec::new(),
                                },
                            )
                        });
                        // Told once and never revised: the chrome is the same at every width.
                        emit(
                            id,
                            Event::NavPresentationChanged(day_spec::props::NavPresentation::Tabs),
                        );
                        return host;
                    }
                    let n = piece::make("day.navigation.stack", id, &p.title);
                    if p.title_mode == day_spec::props::NavTitleMode::Large {
                        piece::update(&n, "day.largeTitle", "1");
                    }
                    NAV_HOSTS.with(|m| m.borrow_mut().insert(n.0 as usize, id.0));
                    // An adaptive host follows the window: ArkUI's Navigation runs in Auto
                    // mode, tiling the rows beside the detail where both fit (a tablet, a wide
                    // window) and stacking them where they do not, and reports which through
                    // `navModeChanged` (docs/size-classes.md). `Stack` in props is literal, a
                    // host that stacks at every width (a nested `nav_stack`), so it is not.
                    if p.adaptive && p.presentation != day_spec::props::NavPresentation::Stack {
                        piece::update(&n, "day.adaptive", "1");
                    }
                    match p
                        .search
                        .as_ref()
                        .filter(|sp| sp.placement == SearchPlacement::Inline)
                    {
                        Some(sp) => crate::host_api::nav_set_search(id.0, 1, &sp.prompt, &sp.text),
                        None => crate::host_api::nav_set_search(id.0, 0, "", ""),
                    }
                    n
                }
                Some(Builtin::NavPage) => {
                    let n = new_node(node::STACK);
                    themed(
                        n.0 as usize,
                        n.0,
                        Paint::Background,
                        0xFFFF_FFFF,
                        0xFF1A_1A1C,
                    );
                    NAV_PAGE_IDS.with(|m| m.borrow_mut().insert(n.0 as usize, id.0));
                    n
                }
                // Fullscreen cover (docs/cover.md): a Stack that CoverPatch::Present re-homes
                // onto the host's cover layer above Navigation, at full-window bounds.
                Some(Builtin::Cover) => {
                    let n = new_node(node::STACK);
                    COVER_NODES.with(|m| m.borrow_mut().insert(n.0 as usize, id.0));
                    if day_spec::props_of::<CoverProps>(kind, "arkui", props)
                        .is_some_and(|p| p.half)
                    {
                        COVER_HALF.with(|s| s.borrow_mut().insert(n.0 as usize));
                    }
                    n
                }
                // A scrollable column of tappable rows; each row's tap becomes SelectionChanged(index)
                // against this menu host (via a synthetic click id, see on_event).
                Some(Builtin::NavMenu) => {
                    let Some(p) = day_spec::props_of::<NavMenuProps>(kind, "arkui", props) else {
                        return new_node(node::STACK);
                    };
                    // Inside a suite the rows are the bar. The list is still built (it lives in
                    // the sidebar page, which the suite keeps but never shows) so nothing else
                    // has to know which presentation it is in.
                    if let Some(host) = SUITE_AWAITING_MENU.with(std::cell::Cell::take) {
                        MENU_SUITE.with(|m| m.borrow_mut().insert(id.0, host));
                        suite_fill_bar(host, id, &p.items, &p.icons, 0);
                    }
                    build_nav_menu(
                        id,
                        &p.items,
                        &p.icons,
                        &p.tints,
                        &p.badges,
                        &p.badge_icons,
                        &p.badge_tints,
                        &p.sections,
                    )
                }
                // Canvas: a focus-holding host around the custom node whose on-draw callback
                // replays the encoded display list (src/canvas.rs).
                Some(Builtin::Canvas) => {
                    let n = AHandle(crate::canvas::create(id.0));
                    node::make_passive(n.0);
                    n
                }
                // Recycling list: an ARKUI_NODE_LIST driven by a NodeAdapter (attach_list injects the
                // row source; the adapter binds cells on demand). See attach_list / src/list.rs.
                Some(Builtin::List) => {
                    let Some(p) = day_spec::props_of::<ListProps>(kind, "arkui", props) else {
                        return new_node(node::STACK);
                    };
                    let row_h = match p.row_height {
                        RowHeight::Uniform(h) => h,
                        RowHeight::Automatic => 0.0,
                    };
                    // A sectioned list is a Stack around the LIST and its pinned header
                    // (docs/list.md "Sections"); list.rs builds both inside it.
                    let n = new_node(if p.sections { node::STACK } else { node::LIST });
                    LIST_NODE.with(|m| m.borrow_mut().insert(n.0 as usize, id.0));
                    crate::list::init(n.0, id.0, row_h, p);
                    n
                }
                // A recycled list cell is ADOPTED from the native list, never realized
                // through this path; anything else is an extension piece.
                Some(
                    Builtin::ListCell
                    | Builtin::ListItem
                    | Builtin::Tree
                    | Builtin::Inspector
                    | Builtin::InspectorPane
                    | Builtin::Split
                    | Builtin::SplitPane,
                )
                | None => {
                    if let Some(r) = self.registry.get(kind) {
                        let make = r.make;
                        return make(self, props, id);
                    }
                    warn_missing_renderer(kind);
                    new_node(node::STACK)
                }
            }
        }

        fn update(
            &mut self,
            h: &AHandle,
            kind: PieceKind,
            patch: &dyn Any,
            anim: Option<&AnimSpec>,
        ) {
            match kind {
                // Navigation (docs/navigation.md): drive the ArkTS Navigation/NavPathStack.
                kinds::NAV => {
                    let owner = NAV_HOSTS.with(|m| m.borrow().get(&(h.0 as usize)).copied());
                    // Inline search (docs/search.md): the app writing its query fills the field.
                    if let Some(owner) = owner {
                        match patch.downcast_ref::<day_spec::props::SearchPatch>() {
                            Some(day_spec::props::SearchPatch::Focus) => {
                                crate::host_api::nav_set_search(owner, -2, "", "");
                            }
                            Some(day_spec::props::SearchPatch::Text(t)) => {
                                crate::host_api::nav_set_search(owner, -1, "", t);
                            }
                            _ => {}
                        }
                    }
                    if let Some(p) = patch.downcast_ref::<NavPatch>() {
                        match p {
                            NavPatch::Pushed { title, .. } => {
                                // Consume this host's pending child and mount it in a native
                                // destination. It is deliberately not attached to the wrapper:
                                // doing so would paint it on top of the native Navigation.
                                let last = NAV_ATTACHED.with(|v| {
                                    v.borrow_mut()
                                        .get_mut(&(h.0 as usize))
                                        .and_then(std::vec::Vec::pop)
                                });
                                if let Some((page, key)) = last {
                                    let page = page as Handle;
                                    if owner.is_some_and(|owner| {
                                        crate::host_api::nav_push(owner, page, key, title, true)
                                            == 0
                                    }) {
                                        NAV_PUSHED
                                            .with(|m| m.borrow_mut().insert(page as usize, key));
                                        NAV_STACK.with(|s| {
                                            s.borrow_mut()
                                                .entry(h.0 as usize)
                                                .or_default()
                                                .push(key);
                                        });
                                        NAV_PENDING_PUSH.with(|s| s.borrow_mut().insert(key));
                                    } else {
                                        // No ArkTS bridge (old host page): fall back to the
                                        // stacked-children presentation.
                                        node::add_child(h.0, page);
                                    }
                                }
                            }
                            NavPatch::Popped => {
                                // Pop natively only if a destination is actually up and not
                                // already popped by a native back (the NavBack sync path:
                                // `nav_popped` removed its key from NAV_STACK).
                                let popped = NAV_STACK.with(|s| {
                                    s.borrow_mut()
                                        .get_mut(&(h.0 as usize))
                                        .and_then(std::vec::Vec::pop)
                                });
                                if let Some(key) = popped {
                                    NAV_EXPECT_POP.with(|e| e.borrow_mut().insert(key));
                                    // A page popped before it ever landed (pushed and popped
                                    // within one frame) mounts nothing: ArkUI will fire
                                    // neither its area report nor its disappear. Retire the
                                    // pending push and wait on no acknowledgment; only a
                                    // LANDED page's pop blocks `ui_idle`.
                                    let landed =
                                        NAV_PENDING_PUSH.with(|s| !s.borrow_mut().remove(&key));
                                    if landed {
                                        NAV_PENDING_POP.with(|p| p.borrow_mut().insert(key));
                                    }
                                    if let Some(owner) = owner {
                                        crate::host_api::nav_pop(owner);
                                    }
                                }
                            }
                            NavPatch::Title(t) => {
                                if let Some(owner) = owner {
                                    crate::host_api::nav_set_title(owner, t);
                                }
                            }
                            NavPatch::TitleMode(mode) => {
                                if owner.is_some() {
                                    let large = *mode == day_spec::props::NavTitleMode::Large;
                                    piece::update(
                                        h,
                                        "day.largeTitle",
                                        if large { "1" } else { "0" },
                                    );
                                }
                            }
                            NavPatch::GuardTop(on) => {
                                if let Some(owner) = owner {
                                    crate::host_api::nav_set_guard(owner, *on);
                                }
                            }
                            // Never arrives: this backend answers `Cap::NavRepresent =
                            // Emulated`. `Navigation.mode(Auto)` decides at its own threshold
                            // and is OBSERVED through `onNavigationModeChange`
                            // (`nav_presented`), never told (docs/size-classes.md).
                            #[expect(
                                clippy::match_same_arms,
                                reason = "each group of no-op patches keeps its own arm and the comment saying why"
                            )]
                            NavPatch::Presentation(_) => {}
                            // The resident-page switch (docs/navigation.md): show that
                            // destination and move the bar's accent to it.
                            NavPatch::Select(i) => suite_select(h.0 as usize, *i),
                            NavPatch::Reorder(order) => {
                                NAV_SUITES.with(|m| {
                                    if let Some(s) = m.borrow_mut().get_mut(&(h.0 as usize)) {
                                        let old = s.items.clone();
                                        s.items = order
                                            .iter()
                                            .filter_map(|i| old.get(*i).copied())
                                            .collect();
                                    }
                                });
                            }
                            // Never arrives: this backend answers `Cap::NavContentList`
                            // Unsupported, so the pieces layer composes the pane itself
                            // (docs/navigation.md).
                            // `Cap::NavDrawer` is unsupported here, so the pieces layer never sends the
                            // last three.
                            NavPatch::ListVisible(_)
                            | NavPatch::ListInStack(_)
                            | NavPatch::SectionBack(_)
                            | NavPatch::SidebarYields(_)
                            | NavPatch::RowActivated => {}
                        }
                        // A page search field rides whichever page now shows (docs/search.md).
                        if matches!(p, NavPatch::Pushed { .. } | NavPatch::Popped) {
                            paint_page_search(false);
                        }
                    }
                }
                kinds::CONTAINER => match patch.downcast_ref::<ContainerPatch>() {
                    // Under `with_animation` a solid fill fades to the new color (§8.4); a
                    // gradient, or no fill, applies at once (docs/tween.md rule 8).
                    Some(ContainerPatch::Fill(fill)) => apply_fill(h.0, fill.as_ref(), anim),
                    // A reactive surface, radius, border or shadow, or a frame-relative radius
                    // re-resolved (docs/surfaces.md "Reactive surfaces"): the realize-time
                    // styling again, every field. Under an animation ArkUI interpolates the
                    // radius, the border and the colors.
                    Some(ContainerPatch::Surface(p)) => {
                        let (n, p) = (h.0, p.clone());
                        crate::anim::animate(
                            n,
                            crate::anim::Channel::Background,
                            anim,
                            move || {
                                apply_surface(n, &p, false);
                            },
                        );
                    }
                    None => {}
                },
                // Data-driven sidebar rebuild (docs/navigation.md): swap the rows column for a
                // freshly built one. Without this arm the patch was silently dropped: stale
                // rows kept rendering and their synthetic ids kept firing old indices (the same
                // bug the Android path documents fixing). Old synthetic ids are retired first so
                // a late tap on a recycled row cannot emit a wrong SelectionChanged.
                kinds::NAV_MENU => {
                    if let Some(NavMenuPatch::Items {
                        items,
                        icons,
                        tints,
                        badges,
                        badge_icons,
                        badge_tints,
                        sections,
                        ..
                    }) = patch.downcast_ref::<NavMenuPatch>()
                    {
                        let key = h.0 as usize;
                        let Some(menu) = NAV_MENU_IDS.with(|m| m.borrow().get(&key).copied())
                        else {
                            return;
                        };
                        MENU_ROWS.with(|m| m.borrow_mut().retain(|_, v| v.0 != menu));
                        // Data-driven rows: a suite's bar is those rows, so it is rebuilt from
                        // the same set rather than left showing the old destinations.
                        if let Some(host) = MENU_SUITE.with(|m| m.borrow().get(&menu.0).copied()) {
                            let selected = NAV_SUITES
                                .with(|m| m.borrow().get(&host).map_or(0, |s| s.selected));
                            suite_fill_bar(host, menu, items, icons, selected);
                        }
                        if let Some(old) = SCROLL_CONTENT.with(|m| m.borrow_mut().remove(&key)) {
                            forget_themed(old);
                            node::remove_child(h.0, old as Handle);
                            // The rows are this backend's own nodes: the whole column goes.
                            node::dispose_tree(old as Handle);
                        }
                        let col = build_nav_menu_rows(
                            menu,
                            items,
                            icons,
                            tints,
                            badges,
                            badge_icons,
                            badge_tints,
                            sections,
                        );
                        node::insert_child(h.0, col.0, 0);
                        SCROLL_CONTENT.with(|m| m.borrow_mut().insert(key, col.0 as usize));
                    }
                    // NavMenuPatch::Selected: no native highlight on the conventional-rows
                    // menu (realize renders no selected state either).
                }
                kinds::COVER => {
                    if let Some(p) = patch.downcast_ref::<CoverPatch>() {
                        let node_id = COVER_NODES
                            .with(|m| m.borrow().get(&(h.0 as usize)).copied())
                            .map(NodeId);
                        let Some(node_id) = node_id else { return };
                        match p {
                            CoverPatch::Present { background, .. } => {
                                let Some((root, w, hgt)) = COVER_ROOT.with(std::cell::Cell::get)
                                else {
                                    return;
                                };
                                let key = h.0 as usize;
                                if COVER_PRESENTED.with(|s| s.borrow().contains(&key)) {
                                    return; // already presented
                                }
                                let prev = COVER_PARENTS.with(|m| m.borrow().get(&key).copied());
                                // The cover's ground follows the appearance like any ink; the
                                // default is the window's own neutral pair.
                                match background {
                                    Some(c) => paint_ink(key, h.0, Paint::Background, *c),
                                    None => {
                                        themed(
                                            key,
                                            h.0,
                                            Paint::Background,
                                            0xFFFF_FFFF,
                                            0xFF1A_1A1C,
                                        );
                                    }
                                }
                                // Detach from the tree slot it was parked in, then top the
                                // cover layer at full bounds. Navigation's root page is NOT
                                // the window root: its pushed destinations occlude that slot.
                                match prev {
                                    Some(p) => node::remove_child(p as Handle, h.0),
                                    None => node::remove_child(root as Handle, h.0),
                                }
                                node::add_child(root as Handle, h.0);
                                let (y, hgt) = cover_frame(key, hgt);
                                node::set_frame(h.0, 0.0, y, w, hgt);
                                COVER_PARENTS.with(|m| m.borrow_mut().insert(key, root));
                                COVER_PRESENTED.with(|s| s.borrow_mut().insert(key));
                                crate::host_api::show_cover_layer(true);
                                // Report the content size outside this tree borrow.
                                post_emit(node_id, Event::FrameChanged(Size::new(w, hgt)));
                            }
                            // No interactive dismissal on this backend: nothing to disable.
                            CoverPatch::DismissDisabled(_) => {}
                            CoverPatch::Dismiss => {
                                let key = h.0 as usize;
                                if !COVER_PRESENTED.with(|s| s.borrow_mut().remove(&key)) {
                                    // Never presented (or already dismissed): still answer
                                    // the hide confirmation so the piece can dispose.
                                    post_emit(node_id, Event::CoverHidden);
                                    return;
                                }
                                let cur = COVER_PARENTS.with(|m| m.borrow_mut().remove(&key));
                                if let Some(p) = cur {
                                    node::remove_child(p as Handle, h.0);
                                }
                                crate::host_api::show_cover_layer(
                                    COVER_PRESENTED.with(|s| !s.borrow().is_empty()),
                                );
                                // No hide transition: the content can go immediately.
                                post_emit(node_id, Event::CoverHidden);
                            }
                        }
                    }
                }
                kinds::IMAGE => {
                    if let Some(p) = patch.downcast_ref::<day_spec::props::ImagePatch>() {
                        match p {
                            // The recolor realize applies, for a vector or a raster
                            // (docs/vectors.md, docs/images.md "Tinting"). An app color
                            // replaces a template's themed tint.
                            day_spec::props::ImagePatch::Tint(Some(c)) => {
                                forget_paint(h.0 as usize, h.0, Paint::ImageFill);
                                paint_ink(h.0 as usize, h.0, Paint::ImageTint, *c);
                            }
                            // A raster goes back to its own colors. A vector keeps what it
                            // has, including a template's themed tint.
                            day_spec::props::ImagePatch::Tint(None) => {
                                forget_paint(h.0 as usize, h.0, Paint::ImageTint);
                                node::clear_raster_tint(h.0);
                            }
                            // A source swap repaints the same node (docs/images.md).
                            day_spec::props::ImagePatch::Source(source) => {
                                arkui_apply_image_source(h.0, source, None);
                            }
                        }
                    }
                }
                kinds::LABEL => {
                    if let Some(p) = patch.downcast_ref::<LabelPatch>() {
                        match p {
                            // The paragraph attributes are not applied on this toolkit yet.
                            LabelPatch::Paragraph(para) => {
                                let wraps = LABEL_PARA
                                    .with(|t| t.get(h.0 as usize))
                                    .is_none_or(|(_, wraps)| wraps);
                                apply_paragraph(h.0, *para, wraps);
                            }
                            LabelPatch::Text(t) => node::set_text(h.0, t),
                            LabelPatch::Color(c) => match c {
                                Some(c) => paint_ink(h.0 as usize, h.0, Paint::Font, *c),
                                None => {
                                    themed(h.0 as usize, h.0, Paint::Font, TEXT_LIGHT, TEXT_DARK);
                                }
                            },
                            LabelPatch::Font(f) => {
                                node::set_font_size(h.0, label_fp(*f));
                                apply_font_attrs(h.0, *f);
                                // The spacing and line height scale with the new size.
                                if let Some((para, wraps)) =
                                    LABEL_PARA.with(|t| t.get(h.0 as usize))
                                {
                                    apply_paragraph(h.0, para, wraps);
                                }
                            }
                            LabelPatch::Runs(text, runs) => set_label_runs(h.0, text, runs),
                        }
                    }
                }
                kinds::BUTTON => match patch.downcast_ref::<ButtonPatch>() {
                    Some(ButtonPatch::Content(c)) => {
                        apply_button_content(*h, &c.title, c.icon.as_ref(), c.icon_only);
                    }
                    Some(ButtonPatch::Enabled(on)) => node::set_enabled(h.0, *on),
                    Some(ButtonPatch::Selected(on)) => apply_button_selected(h.0, *on),
                    Some(ButtonPatch::Title(t)) => node::set_button_label(h.0, t),
                    Some(ButtonPatch::Style(s)) => apply_button_style(h.0, *s),
                    _ => {}
                },
                kinds::TOGGLE => match patch.downcast_ref::<TogglePatch>() {
                    Some(TogglePatch::On(on)) => {
                        // The gate (see TOGGLE_GATE): this write's echo is not the user's.
                        if let Some(nid) =
                            CTRL_NODE.with(|m| m.borrow().get(&(h.0 as usize)).copied())
                        {
                            toggle_written(nid, *on);
                        }
                        node::set_toggle(h.0, *on);
                    }
                    Some(TogglePatch::Enabled(on)) => node::set_enabled(h.0, *on),
                    None => {}
                },
                kinds::SLIDER => match patch.downcast_ref::<SliderPatch>() {
                    Some(SliderPatch::Value(v)) => {
                        let nid = CTRL_NODE.with(|m| m.borrow().get(&(h.0 as usize)).copied());
                        let (min, max) = nid
                            .and_then(|nid| SLIDER_RANGE.with(|m| m.borrow().get(&nid).copied()))
                            .unwrap_or((0.0, 1.0));
                        // The echo cell (see SLIDER_ECHO): the set below comes back as an
                        // onChange, which must not reach the app as the user's change.
                        if let Some(nid) = nid {
                            SLIDER_ECHO.with(|m| m.borrow_mut().insert(nid, *v));
                        }
                        node::set_slider(h.0, normalize(*v, min, max));
                    }
                    Some(SliderPatch::Enabled(on)) => node::set_enabled(h.0, *on),
                    None => {}
                },
                kinds::TEXT_FIELD => match patch.downcast_ref::<TextFieldPatch>() {
                    // A from_native echo would fight the user's caret: skip it (§4.4).
                    Some(TextFieldPatch::Text { text, from_native }) if !from_native => {
                        if let Some(nid) =
                            CTRL_NODE.with(|m| m.borrow().get(&(h.0 as usize)).copied())
                        {
                            TEXT_ECHO.with(|m| m.borrow_mut().insert(nid, text.clone()));
                            // The app's own write is the text a read-only field holds.
                            INPUT_FIELDS.with(|m| {
                                if let Some(f) = m.borrow_mut().get_mut(&nid)
                                    && f.held.is_some()
                                {
                                    f.held = Some(text.clone());
                                }
                            });
                        }
                        node::set_input_text(h.0, text);
                    }
                    Some(TextFieldPatch::Enabled(on)) => node::set_enabled(h.0, *on),
                    Some(TextFieldPatch::Select(sel)) => node::select_input(h.0, *sel),
                    _ => {}
                },
                kinds::TEXT_AREA => {
                    let nid = CTRL_NODE.with(|m| m.borrow().get(&(h.0 as usize)).copied());
                    match patch.downcast_ref::<TextAreaPatch>() {
                        Some(TextAreaPatch::SetText(text)) => {
                            if let Some(nid) = nid {
                                TEXT_ECHO.with(|m| m.borrow_mut().insert(nid, text.clone()));
                                INPUT_FIELDS.with(|m| {
                                    if let Some(f) = m.borrow_mut().get_mut(&nid)
                                        && f.held.is_some()
                                    {
                                        f.held = Some(text.clone());
                                    }
                                });
                            }
                            node::set_textarea_text(h.0, text);
                        }
                        Some(TextAreaPatch::SetEditable(on)) => {
                            if let Some(nid) = nid {
                                set_area_editable(h.0, nid, *on);
                            }
                        }
                        Some(TextAreaPatch::SetSelectable(on)) => {
                            if let Some(nid) = nid {
                                set_area_selectable(h.0, nid, *on);
                            }
                        }
                        _ => {}
                    }
                }
                kinds::PICKER if piece::is_piece(h) => match patch.downcast_ref::<PickerPatch>() {
                    Some(PickerPatch::Selected(i)) => piece::update(h, "selected", &i.to_string()),
                    // The Select keeps its own live choice across new options, clamped to the list;
                    // its width follows the new widest option (an options patch re-measures).
                    Some(PickerPatch::Options(opts)) => {
                        piece::update(h, "options", &select_props(None, opts));
                        resize_menu_picker(h, opts);
                    }
                    Some(PickerPatch::Enabled(on)) => set_picker_piece_enabled(h, *on),
                    None => {}
                },
                kinds::PICKER => match patch.downcast_ref::<PickerPatch>() {
                    Some(PickerPatch::Selected(i)) => {
                        PICKER_SELECTED.with(|m| m.insert(h.0 as usize, *i));
                        node::set_picker_selected(h.0, *i as u32);
                    }
                    // The wheel's whole option RANGE, re-set: the same attribute realize
                    // seeds. The selection rides along, clamped to the new list.
                    Some(PickerPatch::Options(opts)) => {
                        let joined = opts.join(";");
                        let selected = PICKER_SELECTED
                            .with(|m| m.get(h.0 as usize))
                            .unwrap_or(0)
                            .min(opts.len().saturating_sub(1));
                        node::set_picker(h.0, &joined, selected as u32);
                    }
                    Some(PickerPatch::Enabled(on)) => node::set_enabled(h.0, *on),
                    None => {}
                },
                kinds::PROGRESS => {
                    if let Some(p @ ProgressPatch::Animating(_)) =
                        patch.downcast_ref::<ProgressPatch>()
                    {
                        crate::controls::spinner::update(self, h, p);
                        return;
                    }

                    if let Some(ProgressPatch::Value(Some(v))) =
                        patch.downcast_ref::<ProgressPatch>()
                    {
                        node::set_progress(h.0, *v);
                    }
                }
                kinds::LIST => match patch.downcast_ref::<ListPatch>() {
                    Some(ListPatch::Reload | ListPatch::Splice(_)) => {
                        // Deferred out of the day-core borrow: ReloadAllItems fires the
                        // adapter's ADD/REMOVE synchronously, and a bind pulled while the
                        // borrow is held SKIPS (try_with_tree) and never retries, the
                        // deferred-native-mutation rule (docs/tree.md M1). Coalesced: one
                        // change fires several watches, and adapter reload bursts drop ADDs.
                        let n = h.0 as usize;
                        let fresh = LIST_RELOAD_PENDING.with(|p| p.borrow_mut().insert(n));
                        if fresh {
                            crate::main_thread::post_local(Box::new(move || {
                                LIST_RELOAD_PENDING.with(|p| p.borrow_mut().remove(&n));
                                crate::list::reload(n as Handle);
                            }));
                        }
                    }
                    Some(p @ (ListPatch::ScrollToEnd | ListPatch::ScrollToRow(_))) => {
                        // Scrolling can synchronously ask the adapter to bind cells, just
                        // like a reload. Inside update the core tree is borrowed, so those
                        // binds would be skipped permanently. Queue after pending reloads
                        // and reject work for a disposed/replaced list at the same address.
                        let n = h.0 as usize;
                        let owner = LIST_NODE.with(|m| m.borrow().get(&n).copied());
                        let row = match p {
                            ListPatch::ScrollToRow(row) => Some(*row as u32),
                            _ => None,
                        };
                        if let Some(owner) = owner {
                            crate::list::scroll_posted();
                            crate::main_thread::post_local(Box::new(move || {
                                crate::list::scroll_taken();
                                if LIST_NODE.with(|m| m.borrow().get(&n).copied()) != Some(owner) {
                                    return;
                                }
                                match row {
                                    Some(row) => crate::list::scroll_to_row(n as Handle, row),
                                    None => crate::list::scroll_to_end(n as Handle),
                                }
                            }));
                        }
                    }
                    Some(ListPatch::RowSizeInvalidated { cell, height }) => {
                        // A content-sized row re-laid at a new height: resize its cell, posted
                        // out of the day-core layout pass this arrives from.
                        let (n, cell, height) = (h.0 as usize, *cell, *height);
                        crate::main_thread::post_local(Box::new(move || {
                            crate::list::resize_row(n as Handle, cell as Handle, height);
                        }));
                    }
                    Some(ListPatch::Selected(rows)) => {
                        // Record, then repaint the live cells; newly bound cells pick the
                        // state up in the adapter's add path. Paint only, no echo.
                        if let Some(nid) =
                            LIST_NODE.with(|m| m.borrow().get(&(h.0 as usize)).copied())
                        {
                            LIST_SELECTED.with(|m| {
                                m.borrow_mut().insert(nid, rows.iter().copied().collect());
                            });
                            crate::list::paint_selection(h.0);
                        }
                    }
                    Some(ListPatch::Editing(_)) | None => {}
                },
                // An external piece's own arkui renderer, if one registered for this kind. Without
                // this, every registered piece realized correctly and then ignored every patch:
                // realize and measure consulted the registry but update did not.
                _ => {
                    if let Some(update) = self.registry.get(kind).map(|r| r.update) {
                        update(self, h, patch);
                    }
                }
            }
        }

        /// Offer a satellite piece its teardown hook before `release` frees the handle (§15.2).
        fn release_piece(&mut self, kind: day_spec::PieceKind, h: &Self::Handle) {
            // Copy the fn pointer out first: the registry lookup borrows `self` immutably and
            // the hook needs it mutably.
            let f = self.registry.get(kind).and_then(|r| r.release);
            if let Some(f) = f {
                f(self, h);
            }
        }

        fn release(&mut self, h: AHandle) {
            clear_button_content(h);
            let key = h.0 as usize;
            BUTTON_STYLE.with(|m| m.borrow_mut().remove(&key));
            BUTTON_SELECTED.with(|m| m.borrow_mut().remove(&key));
            // One sweep drops this node's entry from every registered `SideTable`, present
            // and future, before the manual purges below (day_spec::sidetable; the existing
            // maps predate it and keep their explicit lines).
            day_spec::sidetable::sweep(key);
            forget_themed(key);
            // The control's echo cells go with it (a recycled address must not alias them).
            if let Some(nid) = CTRL_NODE.with(|m| m.borrow_mut().remove(&key)) {
                TEXT_ECHO.with(|m| m.borrow_mut().remove(&nid));
                INPUT_FIELDS.with(|m| m.borrow_mut().remove(&nid));
                SLIDER_ECHO.with(|m| m.borrow_mut().remove(&nid));
                SLIDER_RANGE.with(|m| m.borrow_mut().remove(&nid));
                TOGGLE_GATE.with(|m| m.borrow_mut().remove(&nid));
            }
            // A pushed page released without a Remove patch (whole-host teardown) must not
            // leave its re-home bookkeeping behind: a recycled node address would alias it.
            // The ArkTS side still holds the destination slot's keep-alive ref; drop that
            // too (nav_forget touches only the bookkeeping, never the content tree).
            if let Some(nav_key) = NAV_PUSHED.with(|m| m.borrow_mut().remove(&key)) {
                crate::host_api::nav_forget(nav_key);
            }
            NAV_ATTACHED.with(|v| {
                for pages in v.borrow_mut().values_mut() {
                    pages.retain(|(p, _)| *p != key);
                }
            });
            if let Some(owner) = NAV_HOSTS.with(|m| m.borrow_mut().remove(&key)) {
                PAGE_SEARCH.with(|m| m.borrow_mut().remove(&owner));
                NAV_ATTACHED.with(|m| m.borrow_mut().remove(&key));
                NAV_STACK.with(|m| m.borrow_mut().remove(&key));
                let pages: Vec<u64> = NAV_OWNERS.with(|m| {
                    let mut m = m.borrow_mut();
                    let pages = m
                        .iter()
                        .filter(|(_, host)| **host == key)
                        .map(|(page, _)| *page)
                        .collect();
                    m.retain(|_, host| *host != key);
                    pages
                });
                for page in pages {
                    NAV_PENDING_PUSH.with(|m| m.borrow_mut().remove(&page));
                    NAV_PENDING_POP.with(|m| m.borrow_mut().remove(&page));
                    NAV_EXPECT_POP.with(|m| m.borrow_mut().remove(&page));
                    NAV_POPPED_KEYS.with(|m| m.borrow_mut().remove(&page));
                }
            }
            // A cover released while presented, and a secondary window root released after
            // its ability went away, drop their records too (same aliasing hazard).
            COVER_PRESENTED.with(|s| {
                s.borrow_mut().remove(&key);
            });
            if COVER_NODES.with(|m| m.borrow().contains_key(&key)) {
                crate::host_api::show_cover_layer(COVER_PRESENTED.with(|s| !s.borrow().is_empty()));
            }
            SECONDARY.with(|s| s.borrow_mut().retain(|(_, ptr)| *ptr != key));
            if let Some(page) = NAV_PAGE_IDS.with(|m| m.borrow_mut().remove(&key)) {
                // A landed pop retains its owner until ArkTS acknowledges the transition.
                // Unmounted/same-frame pages will never produce that acknowledgment.
                if !NAV_PENDING_POP.with(|m| m.borrow().contains(&page)) {
                    NAV_OWNERS.with(|m| m.borrow_mut().remove(&page));
                    NAV_EXPECT_POP.with(|m| m.borrow_mut().remove(&page));
                    NAV_POPPED_KEYS.with(|m| m.borrow_mut().remove(&page));
                    NAV_PENDING_PUSH.with(|m| m.borrow_mut().remove(&page));
                }
            }
            COVER_NODES.with(|m| {
                m.borrow_mut().remove(&key);
            });
            COVER_PARENTS.with(|m| {
                m.borrow_mut().remove(&key);
            });
            TEXTAREA_LINES.with(|m| {
                m.borrow_mut().remove(&key);
            });
            // A host that is gone takes its suite with it: a stale suite would route the next
            // host at that address's children into freed nodes.
            if let Some(suite) = NAV_SUITES.with(|c| c.borrow_mut().remove(&key)) {
                // The pages area, the bar and its items are this backend's own nodes, which day
                // never releases: dispose them here. Day's pages come out of the pages area
                // first, so their own release frees them. Left attached under a container nobody
                // disposes, each page's whole native subtree stayed resident, and every visit to
                // a tabbed page (Showcase's grid, five demos deep) grew the process for good.
                for (page, _) in &suite.items {
                    node::remove_child(suite.pages.0, page.0);
                }
                for item in &suite.bar_items {
                    node::remove_child(suite.bar.0, item.0);
                    node::dispose_tree(item.0);
                }
                for part in [suite.bar, suite.pages] {
                    node::remove_child(h.0, part.0);
                    node::dispose(part.0);
                }
                MENU_SUITE.with(|m| m.borrow_mut().retain(|_, host| *host != key));
                SUITE_AWAITING_MENU.with(|c| {
                    if c.get() == Some(key) {
                        c.set(None);
                    }
                });
            }
            MENU_BUTTONS.with(|m| m.borrow_mut().retain(|_, button| *button != key));
            if let Some(nid) = TAP_HANDLES.with(|m| m.borrow_mut().remove(&key)) {
                TAP_NODES.with(|s| {
                    s.borrow_mut().remove(&nid);
                });
            }
            if let Some(nid) = LIST_NODE.with(|m| m.borrow_mut().remove(&key)) {
                LIST_SELECTED.with(|m| {
                    m.borrow_mut().remove(&nid);
                });
                let source = LIST_SOURCES.with(|m| m.borrow_mut().remove(&nid));
                // A sectioned list's pinned header is a cell outside the adapter: hand it
                // back so Day disposes the header copy it built there (docs/list.md
                // "Sections"). The node itself goes with the list (`list::forget`).
                if let (Some(source), Some(pin)) = (source, crate::list::pin_cell(h.0)) {
                    (source.release)(pin as day_spec::RawHandle);
                }
            }
            // A released NAV_MENU retires its rows' synthetic click ids: without this every
            // menu rebuild leaked its row entries for the process lifetime.
            let nav_menu = NAV_MENU_IDS.with(|m| m.borrow().contains_key(&key));
            if let Some(menu) = NAV_MENU_IDS.with(|m| m.borrow_mut().remove(&key)) {
                MENU_ROWS.with(|m| m.borrow_mut().retain(|_, v| v.0 != menu));
            }
            // A scroll owns its content container (realize): dispose it with the scroll.
            if let Some(stack) = SCROLL_CONTENT.with(|m| m.borrow_mut().remove(&key)) {
                forget_themed(stack);
                if nav_menu {
                    // A nav menu's content is the rows column this backend built whole.
                    node::remove_child(h.0, stack as Handle);
                    node::dispose_tree(stack as Handle);
                } else {
                    // An ordinary scroll's content holds day's nodes, which day releases itself.
                    node::dispose(stack as Handle);
                }
            }
            // An ArkTS-built piece node belongs to its BuilderNode: detach it from the native
            // wrapper, ask ArkTS to release it, and dispose only the wrapper; a native dispose
            // of the FrameNode would free a node ArkTS still holds.
            if let Some((id, inner)) = PIECE_NODES.with(|m| m.borrow_mut().remove(&key)) {
                MENU_PICKER_SIZE.with(|m| m.borrow_mut().remove(&key));
                PIECE_FRAME.with(|m| m.borrow_mut().remove(&key));
                node::remove_child(h.0, inner as Handle);
                crate::host_api::piece_dispose(id);
            }
            node::dispose(h.0);
        }

        fn insert(&mut self, parent: &AHandle, child: &AHandle, index: usize) {
            // A suite's own pages. The one at index 0 is the SIDEBAR page, whose rows became the
            // bar: it is kept so nothing downstream has to special-case a missing page, but never
            // shown; drawing the rows again as a list would be the same navigation twice.
            let mut report_page = None;
            let into_suite = NAV_SUITES.with(|c| {
                let mut c = c.borrow_mut();
                let Some(suite) = c.get_mut(&(parent.0 as usize)) else {
                    return false;
                };
                let page = suite.page_size;
                node::insert_child(suite.pages.0, child.0, index as i32);
                node::set_size(child.0, page.width, page.height);
                if index == 0 {
                    node::set_visibility(child.0, false);
                } else {
                    let id = NodeId(
                        NAV_PAGE_IDS
                            .with(|m| m.borrow().get(&(child.0 as usize)).copied())
                            .unwrap_or(0),
                    );
                    let position = (index - 1).min(suite.items.len());
                    suite.items.insert(position, (*child, id));
                    node::set_visibility(child.0, position == suite.selected);
                    report_page = Some(id);
                }
                true
            });
            if into_suite {
                if let Some(id) = report_page {
                    let host = parent.0 as usize;
                    // The host can be laid out before any pages join it. Report a new
                    // page's usable bounds after its FrameChanged listener is installed;
                    // otherwise NavLayout keeps the full host-height fallback forever.
                    // Read the current size when delivered: a resize/removal may intervene.
                    crate::main_thread::post_local(Box::new(move || {
                        let size = NAV_SUITES.with(|m| {
                            let m = m.borrow();
                            m.get(&host)
                                .filter(|s| s.items.iter().any(|(_, page)| *page == id))
                                .map(|s| s.page_size)
                        });
                        if let Some(size) = size.filter(|s| s.width > 0.0 && s.height > 0.0) {
                            emit(id, Event::FrameChanged(size));
                        }
                    }));
                }
                return;
            }
            // Root and pushed pages belong to this host's slots, never to a window singleton.
            let owner = NAV_HOSTS.with(|m| m.borrow().get(&(parent.0 as usize)).copied());
            if let Some(owner) = owner
                && let Some(id) =
                    NAV_PAGE_IDS.with(|m| m.borrow().get(&(child.0 as usize)).copied())
            {
                NAV_OWNERS.with(|m| m.borrow_mut().insert(id, parent.0 as usize));
                if index == 0 {
                    if crate::host_api::nav_push(owner, child.0, id, "", false) == 0 {
                        NAV_PUSHED.with(|m| m.borrow_mut().insert(child.0 as usize, id));
                    }
                } else {
                    NAV_ATTACHED.with(|v| {
                        v.borrow_mut()
                            .entry(parent.0 as usize)
                            .or_default()
                            .push((child.0 as usize, id));
                    });
                }
                return;
            }
            // A scroll's day children live in its content container (see [`SCROLL_CONTENT`]).
            let native_parent = SCROLL_CONTENT
                .with(|m| m.borrow().get(&(parent.0 as usize)).copied())
                .unwrap_or(parent.0 as usize);
            // A cover's current parent starts as its tree slot (Present re-homes it).
            if COVER_NODES.with(|m| m.borrow().contains_key(&(child.0 as usize))) {
                COVER_PARENTS.with(|m| m.borrow_mut().insert(child.0 as usize, native_parent));
            }
            node::insert_child(native_parent as Handle, child.0, index as i32);
        }

        fn remove(&mut self, parent: &AHandle, child: &AHandle) {
            let cp = child.0 as usize;
            if NAV_SUITES.with(|m| {
                let mut m = m.borrow_mut();
                let Some(suite) = m.get_mut(&(parent.0 as usize)) else {
                    return false;
                };
                node::remove_child(suite.pages.0, child.0);
                suite.items.retain(|(page, _)| page.0 != child.0);
                true
            }) {
                return;
            }
            NAV_ATTACHED.with(|v| {
                for pages in v.borrow_mut().values_mut() {
                    pages.retain(|(p, _)| *p != cp);
                }
            });
            // A presented cover lives under the window root, not its tree parent.
            if let Some(cur) = COVER_PARENTS.with(|m| m.borrow_mut().remove(&cp)) {
                node::remove_child(cur as Handle, child.0);
                return;
            }
            if let Some(key) = NAV_PUSHED.with(|m| m.borrow_mut().remove(&cp)) {
                // The page lives in an ArkTS NodeContent (NavDestination), not under the host.
                // Detach it only while that destination is still alive (a Day-initiated pop:
                // the Remove patch lands before the pop transition finishes). Once the ArkTS
                // side reported the disappearance (native back: the destination and its
                // content tree are already torn down), touching the slot would walk freed
                // FrameNodes: drop the bookkeeping instead.
                if NAV_POPPED_KEYS.with(|s| s.borrow_mut().remove(&key)) {
                    crate::host_api::nav_forget(key);
                } else {
                    crate::host_api::nav_remove(key, child.0);
                }
                return;
            }
            // Mirror `insert`'s re-routing for scroll children (see [`SCROLL_CONTENT`]).
            let native_parent = SCROLL_CONTENT
                .with(|m| m.borrow().get(&(parent.0 as usize)).copied())
                .unwrap_or(parent.0 as usize);
            node::remove_child(native_parent as Handle, child.0);
        }

        fn move_child(&mut self, parent: &AHandle, child: &AHandle, to: usize) {
            self.remove(parent, child);
            self.insert(parent, child, to);
        }

        fn measure(&mut self, h: &AHandle, kind: PieceKind, p: Proposal) -> Size {
            match kind {
                kinds::LABEL => {
                    // A label measures on a fresh copy: ArkUI answers a Text whose content
                    // changed with the old content's size (see node::measure_label).
                    let (w, hh) =
                        node::measure_label(h.0, p.width.unwrap_or(-1.0), p.height.unwrap_or(-1.0));
                    Size::new(w, hh)
                }
                kinds::BUTTON => {
                    // An icon button is sized from its content Row (see `apply_button_content`),
                    // a title button from a fresh copy (see node::measure_button).
                    let content = BUTTON_CHILDREN
                        .with(|m| {
                            m.borrow()
                                .get(&(h.0 as usize))
                                .and_then(|c| c.first().copied())
                        })
                        .map_or(std::ptr::null_mut(), |row| row.0);
                    let (w, hh) = node::measure_button(
                        h.0,
                        content,
                        p.width.unwrap_or(-1.0),
                        p.height.unwrap_or(-1.0),
                    );
                    Size::new(w, hh)
                }
                kinds::TEXT_FIELD | kinds::SLIDER => Size::new(p.width.unwrap_or(200.0), 40.0),
                kinds::TEXT_AREA => {
                    // Grow with content between the min/max line band (lines of the editor's
                    // font, plus padding).
                    let (min_lines, max_lines, line) = TEXTAREA_LINES
                        .with(|m| m.borrow().get(&(h.0 as usize)).copied())
                        .unwrap_or((1, 0, 24.0));
                    let min_h = f64::from(min_lines) * line + 16.0;
                    let nat = node::measure(h.0, p.width.unwrap_or(0.0), 0.0).1;
                    let capped = if max_lines == 0 {
                        nat.max(min_h)
                    } else {
                        nat.clamp(min_h, f64::from(max_lines) * line + 16.0)
                    };
                    Size::new(p.width.unwrap_or(200.0), capped)
                }
                // The Select button's own size (a wrapper measures its ArkTS child), with a floor
                // for a first measure before the component has laid out.
                kinds::PICKER if piece::is_piece(h) => MENU_PICKER_SIZE
                    .with(|m| m.borrow().get(&(h.0 as usize)).map(|(_, size)| *size))
                    .unwrap_or(Size::new(120.0, 40.0)),
                kinds::PICKER => Size::new(p.width.unwrap_or(200.0), 200.0),
                kinds::TOGGLE => Size::new(50.0, 30.0),
                kinds::DIVIDER => Size::new(p.width.unwrap_or(0.0), 1.0),
                kinds::PROGRESS => match crate::controls::spinner::side(h) {
                    Some(side) => Size::new(side, side),
                    None => Size::new(p.width.unwrap_or(40.0), p.height.unwrap_or(20.0)),
                },
                // These fill their container (host owns scroll/paging; content is laid out inside).
                kinds::NAV_MENU => Size::new(p.width.unwrap_or(240.0), p.height.unwrap_or(400.0)),
                kinds::LIST => Size::new(p.width.unwrap_or(0.0), p.height.unwrap_or(0.0)),
                _ => {
                    if let Some(measure) = self.registry.get(kind).and_then(|r| r.measure) {
                        return measure(self, h, p);
                    }
                    Size::new(p.width.unwrap_or(0.0), p.height.unwrap_or(0.0))
                }
            }
        }

        fn set_selectable(&mut self, h: &AHandle, selectable: bool) -> Option<AHandle> {
            // NODE_TEXT_COPY_OPTION on the Text node; a non-text node ignores it (docs/text.md).
            node::label_set_selectable(h.0, selectable);
            None
        }

        fn set_input_traits(
            &mut self,
            h: &AHandle,
            traits: &day_spec::InputTraits,
        ) -> Option<AHandle> {
            // Attribute flips on the one TextInput node, so there is never a replacement.
            let nid = CTRL_NODE.with(|m| m.borrow().get(&(h.0 as usize)).copied())?;
            let watched = INPUT_FIELDS.with(|m| m.borrow().get(&nid).map(|f| f.watched))?;
            node::set_input_traits(h.0, traits);
            // Read-only (see `InputField`): the first time a field asks for it, start
            // answering its edits; from then on the flag alone decides the answer.
            if traits.read_only && !watched {
                node::watch_input_edits(h.0, nid);
            }
            let held = traits.read_only.then(|| node::input_text(h.0));
            INPUT_FIELDS.with(|m| {
                if let Some(f) = m.borrow_mut().get_mut(&nid) {
                    f.watched |= traits.read_only;
                    f.held = held;
                }
            });
            None
        }

        /// Derived from the node's font size (docs/baseline.md): the ArkUI C API publishes no
        /// baseline, so `Cap::BaselineAlignment` is `Emulated` here.
        fn first_baseline(&mut self, h: &AHandle, kind: PieceKind, size: Size) -> Option<f64> {
            if !day_spec::kind_has_baseline(kind) {
                return None;
            }
            node::baseline(h.0, size.height)
        }

        fn set_frame(&mut self, h: &AHandle, frame: Rect, anim: Option<&AnimSpec>) {
            // The suite divides its own frame between the pages area and the bar, then tells each
            // page how much room it has: day-core sees one host node and gives it one frame.
            if NAV_SUITES.with(|c| c.borrow().contains_key(&(h.0 as usize))) {
                node::set_frame(
                    h.0,
                    frame.origin.x,
                    frame.origin.y,
                    frame.size.width,
                    frame.size.height,
                );
                suite_layout(h.0 as usize, frame.size);
                return;
            }
            // All navigation pages have native-owned frames, including resident tab
            // pages. Day's initial fallback must not overwrite the suite's allocation
            // and extend a scroll viewport underneath the tab bar.
            if NAV_PAGE_IDS.with(|m| m.borrow().contains_key(&(h.0 as usize))) {
                return;
            }
            // A cover's frame is native-owned: full window while presented, parked otherwise.
            if COVER_NODES.with(|m| m.borrow().contains_key(&(h.0 as usize))) {
                return;
            }
            // Under an animation ArkUI interpolates the position and size (docs/tween.md).
            let n = h.0;
            crate::anim::animate(n, crate::anim::Channel::Frame, anim, move || {
                node::set_frame(
                    n,
                    frame.origin.x,
                    frame.origin.y,
                    frame.size.width,
                    frame.size.height,
                );
            });
            // A hit slop's response region is a percentage of the node's size.
            crate::gesture::resized(h.0, frame.size.width, frame.size.height);
            // A surface's gradient follows its frame (docs/surfaces.md).
            let resized = SURFACE_GRADIENTS.with(|m| {
                m.with(h.0 as usize, |(g, size)| {
                    (*size != frame.size).then(|| {
                        *size = frame.size;
                        g.clone()
                    })
                })
                .flatten()
            });
            if let Some(g) = resized {
                apply_surface_gradient(h.0, &g, frame.size);
            }
            // An ArkTS piece is built detached, so a percentage size inside it resolves against
            // the window rather than this wrapper: tell it the size it was laid out at, when that
            // changes, as `day.frame` "<w>,<h>" (vp). A component that fills its frame sizes
            // itself from that; one that doesn't ignores the command.
            if piece::is_piece(h) {
                let key = h.0 as usize;
                let changed = PIECE_FRAME.with(|m| m.borrow_mut().insert(key, frame.size))
                    != Some(frame.size);
                if changed {
                    let size = format!("{},{}", frame.size.width, frame.size.height);
                    piece::update(h, "day.frame", &size);
                }
            }
        }

        fn set_opacity(&mut self, h: &AHandle, opacity: f64, anim: Option<&AnimSpec>) {
            let n = h.0;
            crate::anim::animate(n, crate::anim::Channel::Opacity, anim, move || {
                node::set_opacity(n, opacity);
            });
        }

        fn set_transform(
            &mut self,
            h: &AHandle,
            t: day_spec::Transform,
            _size: Size,
            anim: Option<&AnimSpec>,
        ) {
            // ArkUI takes the pivot as a fraction of the node's own size, so the laid-out size
            // isn't needed. The pivot is not animated: only where the node moves to is.
            let n = h.0;
            node::set_transform_center(n, t.anchor_x, t.anchor_y);
            crate::anim::animate(n, crate::anim::Channel::Transform, anim, move || {
                node::set_transform(n, t.tx, t.ty, t.sx, t.sy, t.rotation.degrees());
            });
        }

        fn set_scroll_content(&mut self, h: &AHandle, content: Size) {
            // Size the backend-owned container (see [`SCROLL_CONTENT`]) so ArkUI's Scroll
            // measures the real extent; that extent is what makes touch and programmatic
            // offsets take effect. Size without position: `NODE_POSITION` removes a child
            // from layout flow, and the Scroll's measure ignores positioned children.
            if let Some(stack) = SCROLL_CONTENT.with(|m| m.borrow().get(&(h.0 as usize)).copied()) {
                node::set_size(stack as Handle, content.width, content.height);
            }
        }

        /// A HarmonyOS list item: 12vp sides, 48vp tall for a single line.
        fn list_row_metrics(&mut self, _h: &AHandle) -> day_spec::RowMetrics {
            day_spec::RowMetrics {
                insets: day_spec::Insets {
                    top: 8.0,
                    leading: 12.0,
                    bottom: 8.0,
                    trailing: 12.0,
                },
                min_height: 48.0,
            }
        }

        fn scroll_offset(&mut self, h: &AHandle) -> Point {
            let (x, y) = node::scroll_offset(h.0);
            Point::new(x, y)
        }

        fn list_scroll(&mut self, h: &AHandle, to: day_spec::ListScroll) -> bool {
            // Posted like the row patches: scrolling binds cells, which a bind under the
            // day-core borrow would skip; queued behind any pending reload.
            let n = h.0 as usize;
            let Some(owner) = LIST_NODE.with(|m| m.borrow().get(&n).copied()) else {
                return false;
            };
            crate::list::scroll_posted();
            crate::main_thread::post_local(Box::new(move || {
                crate::list::scroll_taken();
                if LIST_NODE.with(|m| m.borrow().get(&n).copied()) == Some(owner) {
                    crate::list::scroll_aligned(n as Handle, to.row, to.align, to.animated);
                }
            }));
            true
        }

        fn scroll_to(&mut self, h: &AHandle, target: Rect, animated: bool) {
            // The node module owns the minimal-reveal math (it can read the offset + size).
            node::scroll_to_rect(
                h.0,
                target.origin.x as f32,
                target.origin.y as f32,
                target.size.width as f32,
                target.size.height as f32,
                animated,
            );
        }

        fn focus(&mut self, h: &AHandle, _node: NodeId, focused: bool) {
            // The UI context's focus is cleared only while this node still owns it, and typed
            // non-focusable errors are swallowed: no event, and the signal snaps back.
            node::focus(h.0, focused);
        }

        fn set_event_sink(&mut self, sink: EventSink) {
            SINK.with(|s| *s.borrow_mut() = Some(Rc::from(sink)));
        }

        fn needs_touch_tooltip(&self) -> bool {
            true
        }

        fn open_popover(
            &mut self,
            anchor: &AHandle,
            content: &AHandle,
            size: Size,
            id: NodeId,
        ) -> bool {
            let Some(target) = node::unique_id(anchor.0) else {
                return false;
            };
            node::set_size(content.0, size.width, size.height);
            crate::host_api::open_popover(target, content.0, size, id.0)
        }
        fn resize_popover(&mut self, content: &AHandle, size: Size) {
            node::set_size(content.0, size.width, size.height);
            crate::host_api::resize_popover(content.0, size);
        }
        fn close_popover(&mut self, content: &AHandle) {
            crate::host_api::close_popover(content.0);
        }
        fn show_toast(&mut self, _host: &AHandle, text: &str) {
            crate::host_api::show_toast(text);
        }
        fn set_a11y(&mut self, h: &AHandle, a11y: &A11yProps) {
            // Every member is an ArkUI accessibility attribute (node.rs says which).
            node::set_a11y(h.0, a11y);
        }

        fn read_native(&self, h: &AHandle) -> day_spec::NativeSnapshot {
            read_native(h.0)
        }

        fn announce(&mut self, text: &str, urgent: bool) {
            // The accessibility kit's announcement event (src/host.rs); nothing when the ArkTS
            // arm is not staged, which is also what `Cap::Announce` reports.
            crate::host::announce(text, urgent);
        }

        fn set_button_menu(&mut self, h: &AHandle, node: NodeId, _f: day_spec::ContextMenuFn) {
            // The press arrives in `on_event_inner`, which reports the summon; the provider
            // stays with day-pieces' composed presenter, which asks it then.
            MENU_BUTTONS.with(|m| m.borrow_mut().insert(node.0, h.0 as usize));
        }

        fn enable_gesture(&mut self, h: &AHandle, node_id: NodeId, kind: GestureKind) {
            // Tap is a NODE_ON_CLICK that emits `Event::Tap` (tracked in TAP_NODES so the shared
            // click receiver knows to send Tap, not Pressed). Drag is a native pan recognizer
            // (docs/shapes.md) whose phases arrive on the shared gesture wire.
            match kind {
                GestureKind::Tap => {
                    TAP_NODES.with(|s| s.borrow_mut().insert(node_id.0));
                    TAP_HANDLES.with(|m| m.borrow_mut().insert(h.0 as usize, node_id.0));
                    node::register_event(h.0, node::EV_CLICK, node_id.0);
                    // With a double tap on the node too, its single taps move to a group.
                    crate::gesture::enable_tap(h.0, node_id.0, false);
                }
                GestureKind::Drag => crate::gesture::enable_pan(h.0, node_id.0),
                GestureKind::LongPress => crate::gesture::enable_long_press(h.0, node_id.0),
                // ArkUI's two-tap recognizer (docs/gestures.md "Double tap").
                GestureKind::DoubleTap => crate::gesture::enable_tap(h.0, node_id.0, true),
                // Both observe the node's touch stream without consuming it.
                GestureKind::Press => crate::gesture::enable_touch(h.0, node_id.0, true),
                GestureKind::Touches => crate::gesture::enable_touch(h.0, node_id.0, false),
                // Two-finger recognizers plus the axis events of a wheel or a touchpad
                // (docs/canvas.md "Zoom and pan").
                GestureKind::Pinch => crate::gesture::enable_pinch(h.0, node_id.0),
                GestureKind::Rotate => crate::gesture::enable_rotation(h.0, node_id.0),
                GestureKind::Pan => crate::gesture::enable_viewport_pan(h.0, node_id.0),
                // Hover is deliberately unwired here (docs/canvas.md "Interaction"): the C node
                // API's `NODE_ON_HOVER` reports only entered/exited with no coordinates, and the
                // contract is a POINT. `NODE_ON_MOUSE` carries one, but this is the one target
                // nothing here can run, and a HarmonyOS phone has no pointer to hover with, so
                // it degrades to no gesture rather than to a guessed position.
                GestureKind::Hover => {}
            }
        }

        /// Every kind but hover is ArkUI's own: the long-press and two-tap recognizers, and the
        /// touch stream for presses and contacts (docs/gestures.md "Recognizers"). Hover is
        /// unwired (see `enable_gesture`), so it never fires.
        fn gesture_support(&self, kind: GestureKind) -> Support {
            match kind {
                GestureKind::Hover => Support::Unsupported,
                _ => Support::Native,
            }
        }

        fn set_hit_slop(&mut self, h: &AHandle, _node: NodeId, slop: day_spec::Insets) {
            // The response region (docs/gestures.md "Hit slop"); ArkUI's parent hit test still
            // stops at the parent's own bounds.
            crate::gesture::set_hit_slop(h.0, slop);
        }

        fn set_drag_axis(&mut self, h: &AHandle, _node: NodeId, axis: Option<day_spec::DragAxis>) {
            crate::gesture::set_drag_axis(h.0, axis);
        }

        fn text_scale(&mut self, _style: Font) -> f64 {
            // One global factor (the configuration's `fontSizeScale`), which ArkUI's fp sizes
            // already apply.
            crate::host::font_scale()
        }

        fn set_layout_direction(
            &mut self,
            h: &AHandle,
            kind: PieceKind,
            direction: day_spec::LayoutDirection,
        ) {
            // Leaves only: on a container NODE_DIRECTION would also mirror the children Day
            // placed itself.
            if matches!(
                kind,
                kinds::LABEL
                    | kinds::TEXT_FIELD
                    | kinds::TEXT_AREA
                    | kinds::BUTTON
                    | kinds::TOGGLE
                    | kinds::SLIDER
                    | kinds::PICKER
                    | kinds::PROGRESS
            ) {
                node::set_direction(h.0, direction == day_spec::LayoutDirection::Rtl);
            }
        }

        fn set_subtree_enabled(&mut self, h: &AHandle, _node: NodeId, enabled: bool) {
            // `NODE_ENABLED` on the container: ArkUI stops input to it and its descendants and
            // reports it disabled. Counted, so a node under two disabled roots stays disabled
            // until both are enabled again.
            let key = h.0 as usize;
            let depth = SUBTREE_DISABLED.with(|t| {
                let depth = t.get(key).unwrap_or(0);
                let depth = if enabled {
                    depth.saturating_sub(1)
                } else {
                    depth + 1
                };
                if depth == 0 {
                    let _ = t.remove(key);
                } else {
                    let _ = t.insert(key, depth);
                }
                depth
            });
            if !enabled {
                // Focus inside the subtree is resigned with it.
                node::resign_focus_within(h.0);
            }
            node::set_enabled(h.0, depth == 0);
        }

        fn set_focusable(&mut self, h: &AHandle, node: NodeId, focusable: bool) {
            if !focusable {
                return;
            }
            if crate::canvas::is_canvas(h.0) {
                // A canvas keeps focus in its own focus button (canvas.rs), which reports focus
                // and keys already; it takes touches now, and focus from them.
                crate::canvas::make_focusable(h.0);
            } else {
                // Joins the focus order, takes focus on a touch before its recognizers see the
                // press, reports focus both ways and hears keys while focused (docs/focus.md).
                node::make_focusable(h.0, node.0);
            }
        }

        fn supports_lifecycle(&self, phase: day_spec::Lifecycle) -> bool {
            lifecycle_supported(phase)
        }

        fn request_frame(
            &mut self,
            host: &AHandle,
            cb: day_spec::FrameCallback,
        ) -> day_spec::CancelFrame {
            fn fire(token: u64, timestamp: f64) {
                day_core::frame::native::deliver(token, day_spec::FrameStamp::new(timestamp));
            }
            let token = day_core::frame::native::register(cb);
            if !crate::vsync::request_frame(host.0 as usize, token, fire) {
                day_core::frame::native::cancel(token);
                log::error!("NativeVSync frame request failed");
            }
            Box::new(move || {
                day_core::frame::native::cancel(token);
                crate::vsync::cancel_frame(token);
            })
        }

        fn replay(&mut self, h: &AHandle, ops: &[DrawOp], _size: Size) {
            ensure_canvas_fonts();
            // Encode the display list the shared way (day-toolkit-material uses the same encoder) and hand
            // it to the custom node; its on-draw callback replays it with OH_Drawing (§11).
            let (nums, texts) = day_spec::encode_ops(ops);
            crate::canvas::set_ops(h.0, &nums, &texts);
        }

        fn adopt(&mut self, raw: day_spec::RawHandle) -> AHandle {
            // A recycling LIST cell's inner Stack, created natively and handed back through the
            // adapter's bind callback: day mounts + rebinds the row's content into it.
            AHandle(raw.cast())
        }

        fn attach_list(&mut self, host: &AHandle, source: day_spec::ListSource) {
            // A list whose app observes the viewport reports it whole (docs/list.md), and never
            // the first-row-only report, which would overwrite it with a one-row range.
            if source.viewport.is_some() {
                crate::list::observe_viewport(host.0);
            } else if let Some(report) = &source.first_visible {
                report(0);
            }
            // A list that follows its end hears which scrolls the reader starts.
            if source.reader_scroll.is_some() {
                crate::list::observe_reader(host.0);
            }
            if let Some(nid) = LIST_NODE.with(|m| m.borrow().get(&(host.0 as usize)).copied()) {
                LIST_SOURCES.with(|m| m.borrow_mut().insert(nid, source));
            }
            crate::list::reload(host.0);
        }

        /// `OH_Drawing_FontMgr` families and faces (docs/fonts.md).
        fn font_families(&mut self) -> Vec<day_spec::FontFamilyInfo> {
            let Some(text) = crate::fonts::families_text() else {
                return Vec::new();
            };
            let mut list = day_spec::parse_font_list(&text);
            // The bundled families the ability registered from `day/fonts.json`
            // (`[{"family": …, "file": …}]`): one Regular face each, appended when the
            // manager's own list did not report them.
            if let Some(res) = open_resource("fonts.json") {
                let json = String::from_utf8_lossy(res.as_slice()).into_owned();
                for family in manifest_families(&json) {
                    if !list.iter().any(|f| f.family.eq_ignore_ascii_case(&family)) {
                        list.push(day_spec::FontFamilyInfo {
                            family,
                            faces: vec![day_spec::FontFace {
                                name: "Regular".to_string(),
                                weight: day_spec::FontWeight::Regular,
                                italic: false,
                            }],
                        });
                    }
                }
            }
            list
        }

        /// `OH_Drawing_FontMeasureText` + the font metrics of the face the canvas draws with
        /// (docs/fonts.md).
        fn measure_text(
            &mut self,
            text: &str,
            size: f64,
            font: &day_spec::CanvasFont,
        ) -> Option<day_spec::TextMetrics> {
            ensure_canvas_fonts();
            let out = crate::fonts::measure_text(
                text,
                size,
                i32::from(font.css_weight()),
                font.italic,
                font.family_str(),
            );
            Some(day_spec::TextMetrics::from_slots(&out))
        }

        /// Decode bytes with `OH_ImageSourceNative` (docs/images.md), which reads every container
        /// the platform's image framework knows.
        fn decode_image(&mut self, req: u64, id: day_spec::BitmapId, bytes: &[u8]) {
            let event = match crate::images::decode(id.0, bytes) {
                Some((w, h, has_alpha)) => {
                    let info = day_spec::BitmapInfo {
                        pixels: Size::new(w, h),
                        // Decoded bytes carry no density: a PNG is simply its pixels.
                        scale: 1.0,
                        format: day_spec::ImageFormat::sniff(bytes),
                        // Read from the pixelmap's alpha type, not inferred from the container.
                        has_alpha,
                    };
                    BITMAP_INFO.with(|m| m.borrow_mut().insert(id.0, info));
                    Event::ImageDecoded {
                        req,
                        result: Ok(info),
                    }
                }
                None => Event::ImageDecoded {
                    req,
                    result: Err(day_spec::ImageError::Decode),
                },
            };
            emit(day_spec::WINDOW_NODE, event);
        }

        fn image_info(&mut self, id: day_spec::BitmapId) -> Option<day_spec::BitmapInfo> {
            BITMAP_INFO.with(|m| m.borrow().get(&id.0).copied())
        }

        /// Replay a drawing into an offscreen pixelmap (docs/canvas.md "Exporting"): a CPU
        /// `OH_Drawing_Bitmap` under the canvas node's own painter, kept in the pixelmap registry
        /// a decode fills, so the image piece, `DrawOp::Image` and encoding take it as they are.
        fn render_bitmap(
            &mut self,
            req: u64,
            id: day_spec::BitmapId,
            ops: &[DrawOp],
            size: Size,
            scale: f64,
        ) {
            ensure_canvas_fonts();
            let (pw, ph) = day_spec::export_pixels(size, scale);
            let (nums, texts) = day_spec::encode_ops(ops);
            let result = match crate::canvas::render_bitmap(nums, texts, pw, ph, scale) {
                Ok(pm) => {
                    crate::images::insert(id.0, pm);
                    let info = day_spec::BitmapInfo {
                        pixels: Size::new(f64::from(pw), f64::from(ph)),
                        scale,
                        format: None,
                        has_alpha: true,
                    };
                    BITMAP_INFO.with(|m| m.borrow_mut().insert(id.0, info));
                    Ok(info)
                }
                Err(why) => Err(day_spec::ExportError::Failed(why)),
            };
            emit(day_spec::WINDOW_NODE, Event::BitmapRendered { req, result });
        }

        fn encode_image(&mut self, req: u64, id: day_spec::BitmapId, spec: &day_spec::EncodeSpec) {
            let result = encode_bitmap(id, spec);
            emit(day_spec::WINDOW_NODE, Event::ImageEncoded { req, result });
        }

        /// What the image packer WRITES. The platform READS more, and the asymmetry is its own,
        /// which is why this duty exists rather than letting `Cap::ImageEncode` imply symmetry.
        fn encode_formats(&mut self) -> Vec<day_spec::ImageFormat> {
            use day_spec::ImageFormat::{Jpeg, Png};
            vec![Png, Jpeg]
        }

        fn release_image(&mut self, id: day_spec::BitmapId) {
            BITMAP_INFO.with(|m| {
                m.borrow_mut().remove(&id.0);
            });
            crate::images::release(id.0);
        }

        /// In-process capture of the window root (docs/window-image.md). `hdc shell
        /// snapshot_display` remains what a dayscript screenshot uses on a device (it is the
        /// whole display, including the system status bar this cannot see), but the app itself
        /// needs an answer that does not shell out, and this is it.
        fn snapshot_window(&mut self) -> Result<Vec<u8>, String> {
            let (root, _, _) = ROOT_KEEP
                .with(std::cell::Cell::get)
                .ok_or("no window root to capture")?;
            crate::images::snapshot_png(root as Handle)
                .ok_or_else(|| "the node has no snapshot".into())
        }

        /// The color mode resolved at startup (`DAY_THEME` override, else the host-reported
        /// system mode): the same flag every neutral day-toolkit-arkui paint branches on.
        fn dark_mode(&mut self) -> bool {
            IS_DARK.with(std::cell::Cell::get)
        }

        /// The system theme's `sys.color` resource for `role` in the current color mode
        /// (docs/color.md), or Day's own pair for a role the theme has no color for (success,
        /// warning) and wherever the ArkTS arm is not staged.
        fn system_color(&mut self, role: day_spec::SystemColor) -> day_spec::Color {
            palette_now().color(role)
        }

        /// The settings data's animation duration scale at zero (docs/accessibility.md), read
        /// through the ArkTS arm in src/host.rs; false where the arm is not staged, which is
        /// also what `Cap::ReduceMotion` reports.
        fn reduce_motion(&mut self) -> bool {
            crate::host::reduce_motion()
        }

        /// The application context's color mode (docs/settings.md). ArkTS components and
        /// the C nodes' theme colors restyle in place, and this backend repaints its own neutral
        /// paints (see [`themed`]). A return to the system mode has no answer until the
        /// environment callback `init` subscribed reports the mode it resolved to.
        fn set_appearance(&mut self, dark: Option<bool>) {
            crate::host::set_color_mode(dark);
            // An override repaints now (day-core reads `dark_mode()` right after this returns);
            // the environment callback that follows then finds nothing changed.
            if let Some(dark) = dark {
                repaint_themed(dark, false);
            }
        }

        /// `NotificationKit`'s `setBadgeNumber` (docs/badge.md): a count, which the launcher
        /// draws on the icon; text and a bare dot have no HarmonyOS form.
        fn set_app_badge(&mut self, badge: &day_spec::AppBadge) {
            match badge {
                day_spec::AppBadge::None => crate::host::set_badge(0),
                day_spec::AppBadge::Count(n) => crate::host::set_badge(*n),
                day_spec::AppBadge::Text(_) | day_spec::AppBadge::Dot => {}
            }
        }

        /// Whether nav transitions have settled: dayscript screenshots poll this, so a shot
        /// taken right after a section switch waits for the pushed destination's first area
        /// report (content laid out) and for Day-initiated pops to be acknowledged.
        fn prepare_snapshot(
            &mut self,
            host: Option<&Self::Handle>,
            revision: u32,
        ) -> Result<day_spec::capture::Readiness, String> {
            let window = match host {
                None => 0,
                Some(host) => SECONDARY
                    .with(|s| {
                        s.borrow()
                            .iter()
                            .find(|(_, ptr)| *ptr == host.0 as usize)
                            .map(|(n, _)| *n)
                    })
                    .ok_or("capture window is gone")?,
            };
            crate::host_api::prepare_capture(revision, window)
        }

        /// Armed, the entry page's `onBackPress` hands a back Navigation did not pop to the
        /// app's handlers ([`app_back_requested`]).
        fn set_system_back(&mut self, armed: bool) {
            SYSTEM_BACK.with(|b| b.set(armed));
        }

        /// dayscript's `nav_back: { native: true }`: the path a back takes once Navigation and
        /// the covers have passed on it, the entry page's `onBackPress`, which reaches the
        /// app's handlers while they arm it. ArkUI has no call that presses the system back
        /// itself, so a pushed destination or a cover is not popped this way.
        fn native_back(&mut self) -> bool {
            app_back_requested()
        }

        /// Settled once no nav push or pop is still landing, no list reload is still posted, and
        /// every list has settled (`list::settled`): no programmatic scroll waits to be applied
        /// or is still moving, and no list owes the viewport report of a change ArkUI has not
        /// laid out yet. A scripted step after "scroll to row" or a row change then sees the
        /// rows the list shows now (docs/list.md "Visible rows").
        fn ui_idle(&mut self) -> bool {
            NAV_PENDING_PUSH.with(|s| s.borrow().is_empty())
                && NAV_PENDING_POP.with(|p| p.borrow().is_empty())
                && LIST_RELOAD_PENDING.with(|p| p.borrow().is_empty())
                && crate::list::settled()
        }

        /// Native file open/save via the ArkTS `@kit.CoreFileKit` `DocumentViewPicker` (docs/files.md).
        /// Dialogs/prompts use the ArkTS native modal host (docs/dialogs.md).
        fn present(&mut self, req: u64, spec: &day_spec::present::PresentSpec) {
            use day_spec::present::PresentSpec;
            match spec {
                // Mode 0 picks one file, mode 2 several (`DocumentSelectOptions.maxSelectNumber`).
                PresentSpec::OpenFile { multiple, .. } => {
                    let mode = if *multiple { 2 } else { 0 };
                    crate::host_api::present_file(req, mode, "", "", &spec.filters_joined());
                }
                // No folder chooser on HarmonyOS (`Cap::FolderDialog` is Unsupported): the
                // request resolves at once.
                PresentSpec::OpenFolder { .. } => emit(
                    day_spec::NodeId(req),
                    Event::PresentResult {
                        req,
                        result: day_spec::present::PresentResult::Dismissed,
                    },
                ),
                PresentSpec::SaveFile {
                    suggested_name,
                    src_path,
                    ..
                } => {
                    crate::host_api::present_file(
                        req,
                        1,
                        suggested_name,
                        src_path,
                        &spec.filters_joined(),
                    );
                }
                PresentSpec::Dialog { .. } | PresentSpec::Prompt { .. } => {
                    crate::host_api::present_dialog(req, spec);
                }
            }
        }

        fn dismiss(&mut self, req: u64) {
            crate::host_api::dismiss_dialog(req);
        }

        fn open_url(&mut self, url: &str) {
            crate::host_api::open_url(url);
        }

        fn set_status_bar_hidden(&mut self, hidden: bool) {
            // The ArkTS host hides it with `setSpecificSystemBarEnabled('status', …)`; the page's
            // onAreaChange then reports the taller content area (docs/cover.md).
            crate::host_api::set_status_bar_hidden(hidden);
        }

        fn set_drag_source(&mut self, h: &AHandle, source: day_spec::transfer::Source) {
            crate::transfer::source(h, source);
        }
        fn set_drop_target(&mut self, h: &AHandle, target: day_spec::transfer::Target) {
            crate::transfer::target(h, target);
        }
        fn edit_toolbar(&mut self, h: &AHandle, ops: &[day_spec::ToolbarOp]) -> bool {
            if is_secondary_root(h) {
                return true;
            }
            WINDOW_BAR.with(|b| {
                let mut b = b.borrow_mut();
                for op in ops {
                    b.apply(op);
                }
            });
            paint_window_bar();
            paint_page_search(false);
            true
        }

        fn update_toolbar(&mut self, h: &AHandle, patch: &day_spec::ToolbarPatch) {
            use day_spec::ToolbarPatch as P;
            if is_secondary_root(h) {
                return;
            }
            match patch {
                // A page's search field (docs/search.md, "Page search"): the app writing its
                // query re-texts the drawn field; the host compares, so an echo of the user's
                // own edit changes nothing.
                P::Text { item, .. } if item == day_spec::SEARCH_ITEM_ID => {
                    WINDOW_BAR.with(|b| b.borrow_mut().patch(patch));
                    paint_page_search(false);
                }
                P::Focus { item } if item == day_spec::SEARCH_ITEM_ID => paint_page_search(true),
                // No other search is on this bar (`Cap::ToolbarSearch`, docs/search.md), and
                // ArkUI's `Search` has no completion list to show suggestions in.
                P::Text { .. } | P::Suggestions { .. } | P::Focus { .. } => {}
                _ => {
                    if WINDOW_BAR.with(|b| b.borrow_mut().patch(patch)) {
                        paint_window_bar();
                    }
                }
            }
        }

        #[expect(
            clippy::match_same_arms,
            reason = "one arm per capability, each documented with the ArkUI mechanism behind it"
        )]
        fn capability(&self, cap: Cap) -> Support {
            match cap {
                Cap::SearchField => Support::Native,
                Cap::ComboBox => Support::Native,
                Cap::DisclosureGroup => Support::Emulated,
                Cap::Stepper => Support::Emulated,
                Cap::DateTimePicker => Support::Native,
                Cap::ColorPicker => Support::Emulated,
                Cap::PullRefresh => Support::Native,
                Cap::Pager => Support::Native,
                Cap::PullRefreshGesture => Support::Native,
                Cap::DragDrop
                | Cap::DragExternalImport
                | Cap::DragExternalExport
                | Cap::DragMultipleItems => Support::Native,
                Cap::FileDialogs => Support::Native,
                Cap::Dialogs => Support::Native,
                // `animateTo` interpolates opacity, transform, background color and frames on
                // ArkUI's compositor (§8.4, docs/tween.md).
                Cap::Animation => Support::Native,
                // docs/focus.md, docs/menus.md "Keys", docs/gestures.md "Hit slop": NODE_FOCUSABLE
                // with focus on touch; key repeats read from held keys, releases forwarded; the
                // node's response region.
                Cap::Focusable | Cap::KeyPhases | Cap::HitSlop => Support::Native,
                // docs/list.md, docs/scroll.md, docs/pager.md: the list's index and scroll
                // events, NODE_LIST_SCROLL_TO_INDEX with alignment and animation, the Scroll's
                // scroll events and states, its paging and snap attributes, the Swiper's
                // content-scroll event. The keyboard is dismissed by the shared layer from the
                // phases; the C API's Scroll has no zoom.
                Cap::ListViewport
                | Cap::ListScrollAlign
                | Cap::ScrollOffset
                | Cap::ScrollPhases
                | Cap::ScrollSnap
                | Cap::PagerProgress => Support::Native,
                // The list's will-scroll frames name their `ArkUI_ScrollSource`: a drag, other
                // user input (a wheel, a key) or the scroll bar is the reader's, reported with
                // the first viewport report it moved; the scroller and its animation are the
                // app's (docs/list.md "Following the end").
                Cap::ListReaderScroll => Support::Native,
                Cap::ScrollKeyboardDismiss => Support::Emulated,
                // `OH_Drawing_FontMgr` lists every family and style set (docs/fonts.md).
                Cap::FontList => Support::Native,
                // `OH_ImageSourceNative` decodes every container the platform reads, and the
                // image packer writes back PNG and JPEG (docs/images.md). `Cap::ImageProperties`
                // is deliberately NOT here: the platform does expose
                // `OH_ImageSourceNative_GetImageProperty`, but nothing reads it yet, and an empty
                // struct would read as "this file records nothing" rather than "nobody looked".
                Cap::ImageDecode | Cap::ImageEncode => Support::Native,
                // A drawing replays into a CPU `OH_Drawing_Bitmap` through the canvas node's own
                // painter and lands in the pixelmap registry (docs/canvas.md "Exporting"). No
                // PDF: the platform's PDF Kit edits documents and offers no drawing context.
                Cap::CanvasBitmap => Support::Native,
                // OH_ArkUI_GetNodeSnapshot + the native image packer, both synchronous
                // (docs/window-image.md).
                Cap::Snapshot => Support::Native,
                // Every pushed page is an ArkTS NavDestination with a native title bar
                // (DayNavigation.ets); content needn't repeat the title (docs/navigation.md).
                Cap::NavHeader => Support::Native,
                // `Navigation` in `NavigationMode.Auto` tiles the nav bar (the sidebar rows)
                // beside the content where both fit: a native split (docs/size-classes.md).
                Cap::NavSplit | Cap::NavLargeTitle => Support::Native,
                // `Emulated`: Auto mode decides at layout, so the platform owns the presentation
                // and Day observes it through `Event::NavPresentationChanged` rather than
                // pushing one in, the Android/UIKit policy.
                Cap::NavRepresent => Support::Emulated,
                // A `Navigation`'s title bar carries `.menus()` items, which is where a page's
                // toolbar commands go here (docs/toolbars.md). Emulated rather than Native: the
                // bar belongs to the navigation destination, not to the window, so an app that
                // asks whether there is persistent window chrome gets the honest answer.
                Cap::Toolbar => Support::Emulated,
                // The composed bottom bar (see NavSuite): ArkUI's native node set has no tab
                // container, so this one is built from Day's own primitives; Emulated says so.
                Cap::NavTabs => Support::Emulated,
                // And HarmonyOS should grow one as it narrows: a bottom bar is the phone idiom
                // here as it is on iOS and Android (docs/navigation.md).
                Cap::NavTabsAdaptive => Support::Emulated,
                // ArkUI's own drag pipeline (SetNodeDraggable + NODE_ON_DROP): long-press lift
                // with the system preview; a denied drop springs back natively (docs/list.md).
                Cap::ListReorder => Support::Native,
                // A reordering sidebar is Day's own list standing in for the native one
                // (docs/navigation.md).
                Cap::NavReorder => Support::Emulated,
                // The List's NodeAdapter pools its item nodes: a row scrolling in rebinds a
                // pooled cell, one scrolling out parks it (docs/list.md).
                Cap::ListRecycling => Support::Native,
                // `NODE_LIST_ITEM_SWIPE_ACTION`: the row slides to reveal the app's delete
                // button, ArkUI's own idiom for the gesture (docs/list.md).
                Cap::ListDelete => Support::Native,
                // Header rows are inert, content-sized cells pooled apart from the items; the
                // pinned header is one overlay cell over the list, rebound as the section at
                // the top changes. ArkUI's own sticky headers need `ListItemGroup`s, which the
                // single adapter-fed row space does not have (docs/list.md "Sections").
                Cap::ListSections => Support::Emulated,
                // Emulated: a topmost full-window child of the root, not a system modal.
                Cap::Cover => Support::Emulated,
                // The window's `setSpecificSystemBarEnabled('status', …)` (docs/cover.md).
                Cap::StatusBarHidden => Support::Native,
                // The COMPOSED tree (docs/tree.md M2/M4): the piece flattens onto this
                // backend's NodeAdapter list; disclosure, indentation and row content are
                // day pieces. No native drag wiring, so `Cap::TreeMove` stays Unsupported
                // (`tree_move:` drives the seam synthetically).
                Cap::Tree | Cap::TreeSections => Support::Emulated,
                // Derived from NODE_FONT_SIZE: ArkUI publishes no baseline (docs/baseline.md).
                Cap::BaselineAlignment => Support::Emulated,
                // Native spans own link hit testing, including spans wrapped across lines.
                Cap::TextRuns | Cap::TextLinks => Support::Native,
                // Native TextArea, with edit vetoes and selection collapse enforced by Day.
                Cap::TextEditable | Cap::TextSelectable => Support::Emulated,
                // ArkTS arms (src/host.rs): present wherever `day build` staged them.
                Cap::Appearance => crate::host::color_mode_support(),
                Cap::AppBadgeCount => crate::host::badge_support(),
                // The ArkTS host decides: Native once its announce arm is staged.
                Cap::Announce => {
                    if crate::host::announce_support() == Support::Native {
                        Support::Native
                    } else {
                        Support::Unsupported
                    }
                }
                // Likewise: the settings data's animation scale, read and watched from ArkTS.
                Cap::ReduceMotion => {
                    if crate::host::reduce_motion_support() == Support::Native {
                        Support::Native
                    } else {
                        Support::Unsupported
                    }
                }
                // The window's own calls, made by the ArkTS host (docs/windows.md "Window
                // properties"): `setWindowLayoutFullScreen` with the system bars hidden. Native
                // once the host registered the control; an older host has none. Minimize and
                // maximize stay Unsupported: the phone OS sizes the window.
                Cap::WindowFullscreen => {
                    if crate::host_api::has_window_control() {
                        Support::Native
                    } else {
                        Support::Unsupported
                    }
                }
                // `setWindowPrivacyMode`, which blanks the window in screenshots, recordings and
                // casting. It needs `ohos.permission.PRIVACY_WINDOW`, which an app opts into with
                // `screen-privacy` in Day.toml's `[permissions]` (docs/permissions.md); the host
                // checks the grant when it registers.
                Cap::ContentProtection => {
                    if crate::host_api::can_protect_content() {
                        Support::Native
                    } else {
                        Support::Unsupported
                    }
                }
                // The default display from the NDK display manager, as the one monitor a phone or
                // tablet has (docs/windows.md "Monitors"): no position and no work area of its own.
                Cap::Monitors => Support::Emulated,
                // Multiton DayWindowAbility instances (docs/windows.md): Native only when
                // the ArkTS host registered the launchers; an older host degrades to the
                // cover fallback.
                Cap::MultiWindow => {
                    if crate::host_api::has_windows() {
                        Support::Native
                    } else {
                        Support::Unsupported
                    }
                }
                _ => Support::Unsupported,
            }
        }

        fn open_window(
            &mut self,
            id: NodeId,
            options: &day_spec::WindowOptions,
            kind: day_spec::WindowKind,
        ) -> day_spec::WindowOpenReply<AHandle> {
            // Preferences stay modal on mobile (docs/windows.md); Normal windows become
            // multiton ability instances (their own task cards; freeform on tablets).
            if kind.is_panel() {
                return day_spec::WindowOpenReply::Unsupported;
            }
            if crate::host_api::open_window(id.0, &options.title) {
                day_spec::WindowOpenReply::Pending
            } else {
                day_spec::WindowOpenReply::Unsupported
            }
        }

        fn close_window(&mut self, host: &AHandle) {
            let node_id = SECONDARY.with(|s| {
                s.borrow()
                    .iter()
                    .find(|(_, ptr)| *ptr == host.0 as usize)
                    .map(|(n, _)| *n)
            });
            if let Some(node_id) = node_id {
                crate::host_api::close_window(node_id);
            }
        }

        /// The default display (`OH_NativeDisplayManager_GetDefaultDisplay*`, API 12), in vp:
        /// the whole screen as both frame and work area, since this API level reports no bars.
        fn monitors(&self) -> Vec<day_spec::Monitor> {
            display::default_monitor().into_iter().collect()
        }

        fn apply_window(&mut self, host: &AHandle, change: &day_spec::WindowChange) {
            use crate::host_api::{WindowOp, window_control};
            use day_spec::{WindowChange as C, WindowState as S};
            // The host addresses a secondary window by its day node and the primary as 0; the
            // state report goes to the secondary's node or to WINDOW_NODE.
            let secondary = SECONDARY.with(|s| {
                s.borrow()
                    .iter()
                    .find(|(_, ptr)| *ptr == host.0 as usize)
                    .map(|(n, _)| *n)
            });
            let (node, target) = match secondary {
                Some(n) => (n, NodeId(n)),
                None => (0, day_spec::WINDOW_NODE),
            };
            match change {
                C::State(state) => {
                    // Sent: the host reports the outcome through `windowStateChanged` once its
                    // calls settled, success or not.
                    let sent = matches!(state, S::Fullscreen | S::Normal)
                        && window_control(node, WindowOp::Fullscreen, *state == S::Fullscreen);
                    if sent {
                        return;
                    }
                    // Declined: a phone window cannot be minimized or zoomed, and a host without
                    // the control cannot go fullscreen. Report the state the window is really
                    // in, so day-core's optimistic `state()` settles back to it.
                    let current = WINDOW_STATES
                        .with(|m| m.borrow().get(&target.0).copied())
                        .unwrap_or_default();
                    log::debug!("arkui: window state request declined, still {current:?}");
                    post_emit(target, Event::WindowStateChanged(current));
                }
                // Without the permission the call would only fail; the Cap already says no.
                C::ContentProtected(on) if crate::host_api::can_protect_content() => {
                    window_control(node, WindowOp::Privacy, *on);
                }
                _ => {}
            }
        }
    }

    /// The NDK's display manager (`window_manager/oh_display_manager.h`), for `Toolkit::monitors`.
    mod display {
        use std::ffi::c_int;

        #[link(name = "native_display_manager")]
        unsafe extern "C" {
            // Each returns a `NativeDisplayManager_ErrorCode`, `DISPLAY_MANAGER_OK` (0) on success.
            fn OH_NativeDisplayManager_GetDefaultDisplayId(id: *mut u64) -> c_int;
            fn OH_NativeDisplayManager_GetDefaultDisplayWidth(width: *mut i32) -> c_int;
            fn OH_NativeDisplayManager_GetDefaultDisplayHeight(height: *mut i32) -> c_int;
            fn OH_NativeDisplayManager_GetDefaultDisplayDensityPixels(density: *mut f32) -> c_int;
        }

        /// The default display as a [`day_spec::Monitor`] in vp, or `None` if the service fails.
        pub(super) fn default_monitor() -> Option<day_spec::Monitor> {
            let (mut id, mut w, mut h, mut density) = (0u64, 0i32, 0i32, 0f32);
            // SAFETY: each call writes one value through a pointer to a live local.
            let ok = unsafe {
                OH_NativeDisplayManager_GetDefaultDisplayId(&raw mut id) == 0
                    && OH_NativeDisplayManager_GetDefaultDisplayWidth(&raw mut w) == 0
                    && OH_NativeDisplayManager_GetDefaultDisplayHeight(&raw mut h) == 0
                    && OH_NativeDisplayManager_GetDefaultDisplayDensityPixels(&raw mut density) == 0
            };
            if !ok || w <= 0 || h <= 0 {
                return None;
            }
            let scale = if density > 0.0 {
                f64::from(density)
            } else {
                1.0
            };
            let frame = day_spec::Rect::new(0.0, 0.0, f64::from(w) / scale, f64::from(h) / scale);
            Some(day_spec::Monitor {
                id: id.to_string(),
                name: format!("Display {id}"),
                frame,
                work_area: frame,
                scale,
                primary: true,
            })
        }
    }

    impl Platform for ArkUi {
        const TARGET: &'static str = "harmony-arkui";
        const TOOLKIT: &'static str = "arkui";
        // The host owns the loop: `run` hands back at once, and DidExit is its last callback.
        const RUN_ENDS_APP: bool = false;

        fn run(self, _options: WindowOptions, ready: Box<dyn FnOnce(Self, AHandle, Size)>) {
            // The ArkTS ability owns the loop; init() already created + mounted the root.
            let (root, size) = ROOT
                .with(|r| r.borrow_mut().take())
                .expect("day-toolkit-arkui: init() not called before run()");
            ready(self, root, size);
        }

        fn post(f: Box<dyn FnOnce() + Send>) {
            crate::main_thread::post(f);
        }

        fn post_delayed(ms: u32, f: Box<dyn FnOnce() + Send>) {
            crate::main_thread::post_delayed(ms, f);
        }
    }

    /// Map a day slider value into ArkUI's default 0..100 range.
    fn normalize(v: f64, min: f64, max: f64) -> f64 {
        if max <= min {
            0.0
        } else {
            ((v - min) / (max - min) * 100.0).clamp(0.0, 100.0)
        }
    }

    /// The `"family"` values of the staged font manifest, by a scan rather than a JSON parser:
    /// the CLI writes the file (plain strings, no escapes beyond `\"`), and this backend takes no
    /// JSON dependency for one key.
    fn manifest_families(json: &str) -> Vec<String> {
        manifest_entries(json).into_iter().map(|(f, _)| f).collect()
    }

    /// The manifest's `(family, file)` pairs, in order: each staged font's family name and the
    /// rawfile it was staged as under `day/fonts/`. The same key scan, one object at a time.
    fn manifest_entries(json: &str) -> Vec<(String, String)> {
        fn value_after(rest: &str, key: &str) -> Option<(String, usize)> {
            let i = rest.find(key)?;
            let after = &rest[i + key.len()..];
            let q = after.find('"')?;
            let value = &after[q + 1..];
            let end = value.find('"')?;
            let text = value[..end].replace("\\\"", "\"").replace("\\\\", "\\");
            Some((text, i + key.len() + q + 1 + end + 1))
        }
        let mut out = Vec::new();
        let mut rest = json;
        while let Some(open) = rest.find('{') {
            let Some(close) = rest[open..].find('}') else {
                break;
            };
            let object = &rest[open..open + close];
            let family = value_after(object, "\"family\"").map(|(v, _)| v);
            let file = value_after(object, "\"file\"").map(|(v, _)| v);
            if let (Some(family), Some(file)) = (family, file)
                && !family.is_empty()
                && !file.is_empty()
            {
                out.push((family, file));
            }
            rest = &rest[open + close + 1..];
        }
        out
    }

    /// Hand every bundled font's bytes to the drawing layer, once per process, so canvas text
    /// can draw in it (docs/fonts.md). The ability's ArkTS `font.registerFont` reaches the
    /// text engine that labels use and not `OH_Drawing`'s font manager, which is why the
    /// showcase's canvas came out in the system face while its labels were right.
    fn ensure_canvas_fonts() {
        if CANVAS_FONTS_REGISTERED.with(|d| d.replace(true)) {
            return;
        }
        let Some(manifest) = open_resource("fonts.json") else {
            return;
        };
        let json = String::from_utf8_lossy(manifest.as_slice()).into_owned();
        for (family, file) in manifest_entries(&json) {
            let Some(res) = open_resource(&format!("fonts/{file}")) else {
                log::warn!("bundled font {file:?} ({family:?}) is not in the rawfile store");
                continue;
            };
            if !crate::fonts::register_canvas_font(&family, res.as_slice()) {
                log::warn!("bundled font {file:?} ({family:?}) did not parse as a font");
            }
        }
    }

    /// The rawfile-backed data-resource opener (§18.3), registered once in [`init`]. Serves
    /// `resource("numbers.bin")` from the app's `resources/rawfile/day/<name>` store via the
    /// OpenHarmony `OH_ResourceManager_*` API: zero-copy where the entry is mmap-able, else a copy.
    ///
    /// Returns `None` until the ArkTS entry ability has handed the native side its `resourceManager`
    /// (the host's `registerResourceManager`); without it there is no `NativeResourceManager` to
    /// read through, so no data resources are available.
    fn open_resource(name: &str) -> Option<day_spec::resource::Resource> {
        if !crate::resources::available() {
            return None;
        }
        // OpenRawFile addresses entries relative to the rawfile root, so the lookup key for a staged
        // resource is `day/<name>` (the CLI stages data uncompressed under resources/rawfile/day/).
        let mapped = crate::resources::open(&format!("day/{name}"))?;
        let (data, len) = mapped.as_ptr_len();
        if data.is_null() {
            return None;
        }
        // Safety: `data`/`len` describe a valid immutable region owned by `mapped`, which the
        // Resource keeps until it drops, unmapping or freeing it then.
        Some(unsafe { day_spec::resource::Resource::from_raw(data, len, Box::new(mapped)) })
    }

    use std::any::Any;
}
