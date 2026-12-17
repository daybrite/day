// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

//! WinUI 3 backend for `windows-winui`, over the `day-toolkit-xaml-sys` C++/WinRT shim.
//! The `winui` feature selects Microsoft.UI.Xaml; the deprecated `windows-xaml`
//! target uses Windows.UI.Xaml through the same shim. Controls live in a
//! `DesktopWindowXamlSource`, with Day layout placing them inside XAML Canvases.
//! Toolkit-independent Windows services come from `day-platform-windows`.
//! The `Xaml` and `xaml_raw` type names remain shared by both target variants.
//!
//! # Unsafe calls
//!
//! Nearly every `unsafe` block here calls the C++/WinRT shim in `day-toolkit-xaml-sys`
//! (`src/shim.cpp` and its `shim-*.cpp`/`*.inc` parts). Those calls share one contract, and a
//! site that relies on nothing more carries the comment "live shim handles on the UI thread":
//!
//! - **Handles.** A [`WinHandle`] is a `Node*` the shim boxed (`boxh`), owning one WinRT
//!   reference to its element. It is live from the `*_new` call that returned it until
//!   `release` hands it to `day_xaml_delete`; day-core releases children before their parent
//!   and never passes a released handle back, and the handle-keyed maps in this crate drop
//!   their entries in `release` (or `remove`) first. A window token from
//!   `day_xaml_window_new2` is live until `day_xaml_window_destroy2`; the primary window's
//!   (`Xaml::window`) is never freed. Calls keyed by a list, tree or canvas look the handle
//!   up in the shim's own registry and do nothing for one it no longer knows.
//! - **Thread.** XAML objects belong to the UI thread that runs `day_xaml_run`. `Xaml` holds
//!   raw pointers, so it is not `Send`: the toolkit, its renderers and the shim's callbacks all
//!   run there. Only `day_xaml_post` is called from other threads, and it locks.
//! - **Strings** go in as NUL-terminated UTF-8, mostly from `cstr` (a `CString` temporary that
//!   lives to the end of its statement); the shim copies them (`hs`) before it returns.
//! - **Out-pointers and arrays** point at locals or `Vec`s that outlive the call, sized for
//!   what the shim writes or reads.
//! - **Callbacks** are `extern "C"` functions, which live for the whole program.
//!
//! A site with any further obligation (a pointer the shim hands into a callback, a boxed
//! closure passed through `day_xaml_post`, a raw Win32 call) carries its own comment.

#![cfg(windows)]

mod controls;

#[cfg(feature = "winui")]
mod list;
#[cfg(not(feature = "winui"))]
#[path = "list_legacy.rs"]
mod list;
mod transfer;
mod tree;

use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::ffi::{CStr, CString};
use std::fmt::Write as _;
use std::os::raw::{c_char, c_double, c_int, c_void};
use std::rc::Rc;

use day_toolkit_xaml_sys as ffi;
use linkme::distributed_slice;

use day_spec::props::*;
use day_spec::{
    A11yProps, AnimSpec, Builtin, Cap, Cursor, DrawOp, Event, EventSink, Font, InputPurpose,
    InputTraits, NodeId, PieceKind, Platform, Point, Proposal, Rect, Registry, Renderer, Size,
    Support, Toolkit, Transform, WindowOptions, ffi_guard, kinds, props_of,
};

/// An `AnimSpec` as the shim plays it ([`ffi::DayAnim`]), owning the samples the struct points
/// at. The shim plays one forward cycle of `AnimSpec::keyframes` as a key-frame animation, so
/// every curve, the physical spring included, runs exactly as the contract samples it
/// (docs/tween.md); `None` sets the value outright.
struct XamlAnim {
    raw: ffi::DayAnim,
    _progress: Vec<f64>,
}

impl XamlAnim {
    fn new(anim: Option<&AnimSpec>) -> Option<XamlAnim> {
        let a = anim?;
        let progress: Vec<f64> = a.keyframes().iter().map(|k| k.progress).collect();
        let raw = ffi::DayAnim {
            delay_ms: c_int::try_from(a.delay_ms).unwrap_or(c_int::MAX),
            duration_ms: c_int::try_from(a.duration_ms).unwrap_or(c_int::MAX),
            repeat: a.repeat,
            autoreverse: c_int::from(a.autoreverse),
            frames: c_int::try_from(progress.len()).unwrap_or(0),
            progress: progress.as_ptr(),
        };
        Some(XamlAnim {
            raw,
            _progress: progress,
        })
    }

    /// The pointer the shim takes: null for "at once".
    fn ptr(anim: Option<&XamlAnim>) -> *const ffi::DayAnim {
        anim.map_or(std::ptr::null(), |a| &raw const a.raw)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct WinHandle(pub *mut c_void);

// Built-in leaf pieces split into modules (moved in from their satellite crates 2026-07).
mod picker;
mod textarea;
mod toolbar;

pub type Handle = WinHandle;

pub mod ext;
pub use ext::*;

/// The day-core event sink (node-id keyed).
type Sink = Rc<dyn Fn(NodeId, Event)>;

day_core::tls_group! {
    static SINK: RefCell<Option<Sink>> = const { RefCell::new(None) };
    /// Template loads invalidate intrinsic sizes together on the next UI turn.
    static LOADED_MEASURES: RefCell<BTreeSet<u64>> = const { RefCell::new(BTreeSet::new()) };
    /// Label ptr → node id, so a `LabelPatch::Runs` (which carries no id) can still tell a link
    /// run's Hyperlink which node to report against. Entries drop in `release`.
    static LABEL_NODE: RefCell<HashMap<usize, u64>> = RefCell::new(HashMap::new());
    /// Label ptr → what a label held to one line with head or middle truncation shows
    /// (docs/text.md "Truncation"): XAML trims the tail only, so the label shows
    /// `day_spec::elide`'s string and keeps the whole text here for the read-back. Entries drop
    /// in `release`.
    static LABEL_ELIDE: RefCell<HashMap<usize, Elided>> = RefCell::new(HashMap::new());
    /// Node id → the text a selection-reporting label displays, which its UTF-16 selection
    /// offsets index (docs/text.md "Selection"). Entries drop in `release`.
    static LABEL_TEXT: RefCell<HashMap<u64, String>> = RefCell::new(HashMap::new());
    /// Label ptr → its paragraph alignment, re-read when the label is given a reading
    /// direction of its own (`set_layout_direction`). Entries drop in `release`.
    static LABEL_ALIGN: RefCell<HashMap<usize, day_spec::props::TextAlign>> =
        RefCell::new(HashMap::new());
    /// Labels that currently carry runs. Entries drop in `release`.
    static LABEL_RUNS: RefCell<HashSet<usize>> = RefCell::new(HashSet::new());
    /// Every applied ink that follows the appearance, by view and slot, with the call that
    /// applies it again (docs/color.md "Following the appearance"). XAML has no color that
    /// re-resolves itself outside a `{ThemeResource}`, so a switch re-applies these
    /// (`repaint_inks`). Fixed inks have no entry. Entries drop in `release`.
    static INKS: RefCell<HashMap<(usize, InkSlot), Repaint>> = RefCell::new(HashMap::new());
    /// Container ptr → its surface as last applied (docs/surfaces.md), the role kept from
    /// realize, and whether it is drawn as a styled surface. Entries drop in `release`.
    static SURFACES: RefCell<HashMap<usize, Surface>> = RefCell::new(HashMap::new());
    /// Elements marked `.window_drag_region()` (docs/window-chrome.md), so `release` can drop the
    /// shim's reference to one before the element goes.
    static DRAG_REGIONS: RefCell<HashSet<usize>> = RefCell::new(HashSet::new());
    /// Text field ptr → node id. `set_input_traits` carries no id, and a field that turns secure
    /// is rebuilt as a `PasswordBox` whose callbacks must report against the same node. It is
    /// also what tells a text field's handle from any other. Entries drop in `release`.
    static TEXT_FIELD_NODE: RefCell<HashMap<usize, u64>> = RefCell::new(HashMap::new());
    /// Text field node id → the text day last wrote into it. XAML raises `TextChanged` for a
    /// programmatic write too, later and asynchronously, so `on_text` drops a report of exactly
    /// this text as the echo of day's own write instead of handing it back to the app as typing.
    /// Cleared by the first report that differs, and in `release`.
    static TEXT_FIELD_ECHO: RefCell<HashMap<u64, String>> = RefCell::new(HashMap::new());
    /// NAV_MENU widget ptr → (rows, section titles) (for measure).
    static NAV_MENU_ROWS: RefCell<HashMap<usize, (usize, usize)>> = RefCell::new(HashMap::new());
    /// NAV host ptr → its native presentation (NavigationView split / two-pane, docs/navigation.md).
    static NAV_STATE: RefCell<HashMap<usize, NavState>> = RefCell::new(HashMap::new());
    /// NAV_PAGE handle ptr → its node id (so region-resize callbacks can emit FrameChanged).
    static NAV_PAGE_IDS: RefCell<HashMap<usize, NodeId>> = RefCell::new(HashMap::new());
    /// NAV host node id → host handle ptr (the shim's callbacks carry the host node id).
    static NAV_HOST_BY_ID: RefCell<HashMap<u64, *mut c_void>> = RefCell::new(HashMap::new());
    /// A split NavigationView whose NAV_MENU hasn't been created yet (nav is app-root-only, so at
    /// most one is pending). The next NAV_MENU feeds this NavigationView's MenuItems.
    static PENDING_SPLIT_NAV: Cell<*mut c_void> = const { Cell::new(std::ptr::null_mut()) };
    /// NAV_MENU placeholder ptr → its NavigationView (split navs drive MenuItems, not a ListView).
    static NAV_MENU_HOST: RefCell<HashMap<usize, *mut c_void>> = RefCell::new(HashMap::new());
    /// Split-nav sidebar-page ptrs: the NavigationView's PaneHeader, clipped to a fixed height.
    static SPLIT_SIDEBAR_PAGES: RefCell<HashSet<usize>> = RefCell::new(HashSet::new());
    /// SCROLL host ptr → its inner content Canvas ptr (children live in the content, docs §7.6).
    static SCROLL_STATE: RefCell<HashMap<usize, *mut c_void>> = RefCell::new(HashMap::new());
    /// Handles with a native gesture recognizer wired, keyed by (handle ptr, kind) — idempotent.
    static GESTURES: RefCell<HashSet<(usize, c_int)>> = RefCell::new(HashSet::new());
    /// Canvas host ptrs: a wheel pan over a canvas takes every tick, over any other container
    /// only sideways movement, so vertical scrolling keeps its native behavior
    /// (docs/canvas.md "Zoom and pan").
    static CANVASES: RefCell<HashSet<usize>> = RefCell::new(HashSet::new());

    /// INSPECTOR host ptr → its SplitView state.
    static INSPECTOR_STATE: RefCell<HashMap<usize, XamlInspector>> = RefCell::new(HashMap::new());
    /// INSPECTOR_PANE ptr → `(its NodeId, is-panel)`, recorded at realize.
    static INSPECTOR_PANE_IDS: RefCell<HashMap<usize, (NodeId, bool)>> =
        RefCell::new(HashMap::new());
    /// INSPECTOR host node id → its panes' node ids (the shim's size callback carries the
    /// host node id, the NAV_HOST_BY_ID pattern).
    static INSPECTOR_PANES_BY_HOST: RefCell<HashMap<u64, InspectorPaneNodes>> =
        RefCell::new(HashMap::new());

        static RESOLVED: RefCell<HashMap<&'static str, Option<CString>>> =
            RefCell::new(HashMap::new());

    /// Last reported window content size (seeds cover frames at Present).
    static LAST_WINDOW_SIZE: std::cell::Cell<Size> =
        const { std::cell::Cell::new(Size::new(0.0, 0.0)) };
    /// Presented emulated covers: (element, NodeId).
    static COVERS: RefCell<Vec<(*mut c_void, NodeId)>> = const { RefCell::new(Vec::new()) };
    /// Cover element → NodeId (set at realize).
    static COVER_IDS: RefCell<HashMap<usize, NodeId>> = RefCell::new(HashMap::new());
    /// Covers presented as half sheets (`CoverProps::half`, docs/cover.md): the bottom half
    /// of the window.
    static COVER_HALF: RefCell<std::collections::HashSet<usize>> =
        RefCell::new(std::collections::HashSet::new());

}

// Navigation host — always a native `NavigationView` (docs/navigation.md), in one of two modes
// chosen by NavProps.presentation:
//  • Split       → the idiomatic Windows sidebar+header nav host (as in Settings): MenuItems are the
//    destinations, the Header names the current one, Content holds the detail page.
//  • Stack       → a push/pop stack: no menu, the back button appears once a page is pushed, and
//    pages stack in the content region.
// `menu_node` is the NAV_MENU node id whose SelectionChanged the pane synthesizes; `sidebar_page`
// (day's logo/title piece) is the PaneHeader; detail pages live in `content_host` (nv.Content) kept
// with their node ids so a region resize can report FrameChanged (mirrors TABS).
struct SplitNav {
    node: u64,
    nav_view: *mut c_void,
    content_host: *mut c_void,
    menu_node: u64,
    sidebar_page: Option<(*mut c_void, NodeId)>,
    /// (page, node, title) — the title is attached by `NavPatch::Pushed`/`Title` so a pop can
    /// restore the PREVIOUS page's title into the `NavigationView` header (`stack_sync`).
    detail_pages: Vec<(*mut c_void, NodeId, String)>,
    /// A stack's own title (`NavProps.title`), which its root page shows in the header. No
    /// patch carries it: the pieces layer sends `Title` only when it changes.
    root_title: String,
    /// A push/pop stack (NavProps.presentation == Stack): no menu/sidebar, every page stacks in the
    /// content region, and the `NavigationView` back button appears once a page is pushed.
    is_stack: bool,
    /// Whether the destinations are RESIDENT — `Tabs` and `Rail`, where the rows are the chrome
    /// and every page stays realized so `Select` can switch between them. A `Split` nav is not:
    /// day swaps its detail page on navigation, so `detail_pages` holds only the current one and
    /// `selected` (a MENU row index) does not index it. Running the selection pass there would
    /// mean showing row 0's page whatever page is actually up — the two index spaces only
    /// coincide when the pages are resident.
    resident: bool,
    /// The row of `detail_pages` the app has selected — the one resident page that must be
    /// visible. Kept here because the pages arrive after the selection is known: a destination set
    /// realizes its menu first (carrying `NavMenuProps.selected`) and its pages one at a time
    /// after, each landing on top of the last. Without re-applying the selection on every insert,
    /// what showed was whichever page happened to be added last.
    selected: usize,
}

enum NavState {
    Split(SplitNav),
}

/// Fixed height (pt) of the `NavigationView` `PaneHeader` that hosts day's sidebar header piece
/// (logo + app title) — a bare Canvas has no desired size, so the slot needs an explicit one.
const NAV_PANE_HEADER_H: c_int = 60;

/// Tree and reorderable-list sidebars supply their own rows instead of `MenuItems`.
/// Move the page out of the 60-point `PaneHeader` and let Day size the whole sidebar:
/// Canvas children can paint outside that header while remaining unhittable there.
fn attach_custom_sidebar() {
    let pending = PENDING_SPLIT_NAV.with(|v| v.replace(std::ptr::null_mut()));
    if pending.is_null() {
        return;
    }
    let page = NAV_STATE.with(|m| {
        m.borrow().values().find_map(|state| {
            let NavState::Split(s) = state;
            (s.nav_view == pending).then_some(s.sidebar_page).flatten()
        })
    });
    if let Some((page, _)) = page {
        SPLIT_SIDEBAR_PAGES.with(|p| p.borrow_mut().remove(&(page as usize)));
        // SAFETY: live shim handles on the UI thread (crate note "Unsafe calls").
        unsafe { ffi::day_xaml_nav_custom_sidebar(pending, page) };
    }
}

/// Escape over a presented sheet cover (docs/cover.md "Modal sheet"): the topmost cover hears
/// it as its back request, whichever sheet's accelerator fired.
extern "C" fn on_cover_escape(id: u64) {
    ffi_guard::contain((), || {
        let node = COVERS
            .with(|c| c.borrow().last().map(|(_, node)| *node))
            .unwrap_or(NodeId(id));
        emit(
            node,
            Event::NavBack {
                already_popped: false,
            },
        );
    });
}

extern "C" fn nav_menu_changed(id: u64, index: c_int) {
    // Every extern "C" trampoline in this backend runs its body through `ffi_guard::contain`:
    // a panic unwinding into the C++/WinRT shim frame is undefined behavior (day-spec's
    // ffi_guard).
    ffi_guard::contain((), || {
        emit(NodeId(id), Event::SelectionChanged(i64::from(index)));
    });
}

/// A user pick in a `NavigationView` pane: the shim passes the HOST node id + item index; route it to
/// the host's `NAV_MENU` node (whose day handler maps the index back to a route).
extern "C" fn document_event(host_id: u64, kind: c_int, index: c_int, key: *const c_char) {
    ffi_guard::contain((), || {
        let tag = match kind {
            0 => "day:tab-new",
            1 => "day:tab-close",
            _ => "day:tab-move",
        };
        let text = if key.is_null() {
            String::new()
        } else {
            // SAFETY: a non-null string from the shim is NUL-terminated (a `c_str()`) and lives for
            // the call.
            unsafe { std::ffi::CStr::from_ptr(key) }
                .to_string_lossy()
                .into_owned()
        };
        emit(
            NodeId(host_id),
            Event::Custom {
                tag,
                num: f64::from(index),
                text,
            },
        );
    });
}

extern "C" fn nav_selection(host_id: u64, index: c_int) {
    ffi_guard::contain((), || {
        let host = NAV_HOST_BY_ID.with(|m| m.borrow().get(&host_id).copied());
        let Some(host) = host else { return };
        let menu = NAV_STATE.with(|m| match m.borrow().get(&(host as usize)) {
            Some(NavState::Split(s)) if s.menu_node != 0 => Some(s.menu_node),
            _ => None,
        });
        if let Some(menu_node) = menu {
            emit(NodeId(menu_node), Event::SelectionChanged(i64::from(index)));
        }
    });
}

/// A `NavigationView` region reflowed (window resize, pane open/close): report the true size so day
/// re-lays the affected page(s). region 0 = content (detail pages), 1 = pane header (sidebar page).
extern "C" fn nav_region_size(host_id: u64, region: c_int, w: c_int, h: c_int) {
    ffi_guard::contain((), || {
        if w <= 0 || h <= 0 {
            return;
        }
        let host = NAV_HOST_BY_ID.with(|m| m.borrow().get(&host_id).copied());
        let Some(host) = host else { return };
        let size = Size::new(f64::from(w), f64::from(h));
        let reports: Vec<NodeId> = NAV_STATE.with(|m| {
            let m = m.borrow();
            let Some(NavState::Split(s)) = m.get(&(host as usize)) else {
                return Vec::new();
            };
            if region == 1 {
                s.sidebar_page.map(|(_, id)| id).into_iter().collect()
            } else {
                s.detail_pages.iter().map(|(_, id, _)| *id).collect()
            }
        });
        for id in reports {
            emit(id, Event::FrameChanged(size));
        }
    });
}

/// Resolve a deferred page-size report against the live navigation tree. The host's node id
/// survives neither teardown nor reuse of its native handle, and a removed page must not receive
/// the old report even if its host is still alive. Called on the UI thread, immediately before
/// reading the native size; no side-table borrow is held across native code or event delivery.
fn nav_page_content_host(host_id: u64, page: NodeId) -> Option<*mut c_void> {
    let host = NAV_HOST_BY_ID.with(|m| m.borrow().get(&host_id).copied())?;
    NAV_STATE.with(|m| {
        let m = m.borrow();
        let NavState::Split(s) = m.get(&(host as usize))?;
        (s.node == host_id && s.detail_pages.iter().any(|(_, id, _)| *id == page))
            .then_some(s.content_host)
    })
}

#[cfg(test)]
mod button_menu_tests {
    use super::*;

    fn item() -> day_spec::MenuItem {
        day_spec::MenuItem::Action {
            id: None,
            action: 1,
            label: "Open".into(),
            shortcut: None,
            enabled: true,
            checked: None,
            role: None,
            icon: None,
        }
    }

    /// A provider that removes its own button (as `release` does when the app's signal write
    /// rebuilds the tree) still answers items; the press must not hand the freed element on.
    #[test]
    fn a_provider_that_releases_its_button_opens_nothing() {
        let (node, button) = (41_u64, 0x1000_usize);
        let provider: day_spec::ContextMenuFn = Rc::new(move |_| {
            BUTTON_MENUS.with(|m| m.borrow_mut().retain(|_, (b, _)| *b != button));
            vec![item()]
        });
        BUTTON_MENUS.with(|m| m.borrow_mut().insert(node, (button, provider)));
        assert_eq!(button_menu_for(node), ButtonMenu::Nothing);
        assert_eq!(button_menu_for(node), ButtonMenu::NotAMenuButton);
    }

    /// A provider that releases its button while another button takes the same node id does
    /// not open the menu on the replacement either: the handle must match too.
    #[test]
    fn a_replaced_button_is_not_the_pressed_one() {
        let node = 42_u64;
        let provider: day_spec::ContextMenuFn = Rc::new(move |_| {
            let replacement: day_spec::ContextMenuFn = Rc::new(|_| Vec::new());
            BUTTON_MENUS.with(|m| m.borrow_mut().insert(node, (0x2000, replacement)));
            vec![item()]
        });
        BUTTON_MENUS.with(|m| m.borrow_mut().insert(node, (0x1000, provider)));
        assert_eq!(button_menu_for(node), ButtonMenu::Nothing);
        BUTTON_MENUS.with(|m| m.borrow_mut().remove(&node));
    }

    #[test]
    fn a_live_button_shows_its_menu() {
        let node = 43_u64;
        let provider: day_spec::ContextMenuFn = Rc::new(|_| vec![item()]);
        BUTTON_MENUS.with(|m| m.borrow_mut().insert(node, (0x3000, provider)));
        std::assert_matches!(button_menu_for(node), ButtonMenu::Show(0x3000, items) if items.len() == 1);
        BUTTON_MENUS.with(|m| m.borrow_mut().remove(&node));
    }
}

#[cfg(test)]
mod deferred_nav_size_tests {
    use super::*;

    // Opaque test handles are never dereferenced: only a successful live lookup may reach FFI.
    fn register(host_id: u64, page: NodeId) -> *mut c_void {
        let host = std::ptr::without_provenance_mut::<c_void>(1);
        let content = std::ptr::without_provenance_mut::<c_void>(2);
        NAV_HOST_BY_ID.with(|m| m.borrow_mut().insert(host_id, host));
        NAV_STATE.with(|m| {
            m.borrow_mut().insert(
                host as usize,
                NavState::Split(SplitNav {
                    node: host_id,
                    nav_view: host,
                    content_host: content,
                    menu_node: 0,
                    sidebar_page: None,
                    detail_pages: vec![(std::ptr::without_provenance_mut(3), page, String::new())],
                    root_title: String::new(),
                    is_stack: true,
                    resident: false,
                    selected: 0,
                }),
            );
        });
        content
    }

    #[test]
    fn removed_page_does_not_receive_a_deferred_size() {
        let content = register(10, NodeId(20));
        assert_eq!(nav_page_content_host(10, NodeId(20)), Some(content));
        NAV_STATE.with(|m| {
            let mut m = m.borrow_mut();
            let Some(NavState::Split(s)) = m.get_mut(&1) else {
                unreachable!();
            };
            s.detail_pages.clear();
        });
        assert_eq!(nav_page_content_host(10, NodeId(20)), None);
        NAV_STATE.with(|m| m.borrow_mut().clear());
        NAV_HOST_BY_ID.with(|m| m.borrow_mut().clear());
    }

    #[test]
    fn released_host_and_reused_native_address_do_not_resolve() {
        register(10, NodeId(20));
        NAV_STATE.with(|m| m.borrow_mut().clear());
        NAV_HOST_BY_ID.with(|m| m.borrow_mut().remove(&10));
        assert_eq!(nav_page_content_host(10, NodeId(20)), None);

        // Another navigation host reuses exactly the same native allocation.
        let content = register(11, NodeId(21));
        assert_eq!(nav_page_content_host(10, NodeId(20)), None);
        assert_eq!(nav_page_content_host(11, NodeId(20)), None);
        assert_eq!(nav_page_content_host(11, NodeId(21)), Some(content));
        NAV_STATE.with(|m| m.borrow_mut().clear());
        NAV_HOST_BY_ID.with(|m| m.borrow_mut().clear());
    }
}

// Inspector (docs/inspector.md): a SplitView with its pane placed right — the XAML
// trailing-pane container, Inline so the open pane sits beside the content. Day's signal is
// the only visibility driver (Inline panes have no light-dismiss), so this backend never
// emits `Event::InspectorChanged`.
struct XamlInspector {
    content_host: *mut c_void,
    panel_host: *mut c_void,
    node: u64,
}

/// The two pane node ids of one inspector host, for region-size reports.
#[derive(Default)]
struct InspectorPaneNodes {
    content: Option<NodeId>,
    panel: Option<NodeId>,
}

/// An inspector region reflowed (window resize, pane open/close): report the true size so day
/// re-lays that pane's content. region 0 = content, 1 = panel (the shim contract).
extern "C" fn inspector_region_size(host_id: u64, region: c_int, w: c_int, h: c_int) {
    ffi_guard::contain((), || {
        if w <= 0 || h <= 0 {
            return;
        }
        let id = INSPECTOR_PANES_BY_HOST.with(|m| {
            m.borrow()
                .get(&host_id)
                .and_then(|p| if region == 1 { p.panel } else { p.content })
        });
        if let Some(id) = id {
            emit(
                id,
                Event::FrameChanged(Size::new(f64::from(w), f64::from(h))),
            );
        }
    });
}

/// The `NavigationView` back button: pop one level (the stack surface writes it back into its path).
extern "C" fn nav_back(host_id: u64) {
    ffi_guard::contain((), || {
        emit(
            NodeId(host_id),
            Event::NavBack {
                already_popped: false,
            },
        );
    });
}

/// A stack's pages overlap in the content region; show only the top one so a transparent page
/// can't reveal those beneath it, and refresh the back button (visible once a page is pushed).
fn stack_sync(host: *mut c_void) {
    NAV_STATE.with(|m| {
        if let Some(NavState::Split(s)) = m.borrow().get(&(host as usize)) {
            let last = s.detail_pages.len().saturating_sub(1);
            for (i, (page, _, _)) in s.detail_pages.iter().enumerate() {
                // SAFETY: live shim handles on the UI thread (crate note "Unsafe calls").
                unsafe { ffi::day_xaml_set_visible(*page, c_int::from(i == last)) };
            }
            // SAFETY: live shim handles on the UI thread (crate note "Unsafe calls").
            unsafe {
                ffi::day_xaml_nav_set_back_visible(
                    s.nav_view,
                    c_int::from(s.detail_pages.len() >= 2),
                );
            };
            // Restore the (new) top page's title — without this a pop left the POPPED page's
            // title in the NavigationView header until the next push.
            if let Some((_, _, title)) = s.detail_pages.last() {
                // SAFETY: live shim handles on the UI thread (crate note "Unsafe calls").
                unsafe { ffi::day_xaml_nav_set_header(s.nav_view, cstr(title).as_ptr()) };
            }
        }
    });
}

/// Show the selected resident page and hide its siblings — the non-stack counterpart to
/// [`stack_sync`], and the same visibility pass `NavPatch::Select` performs. Run on every insert
/// and remove as well, because a set of resident pages is built one page at a time and each new
/// one covers the rest until something says which is current.
fn select_sync(host: *mut c_void) {
    // The pages are copied out and the borrow dropped before any FFI: `set_visible` lets XAML lay
    // out, which raises SizeChanged, which day turns into a FrameChanged patch that comes straight
    // back through this map and takes it mutably. Holding the borrow across the call is a
    // RefCell double-borrow panic — and one that only shows on a layout that actually reflows,
    // which is why it surfaced first in the RTL pass.
    let pages: Vec<(*mut c_void, bool)> = NAV_STATE.with(|m| {
        match m.borrow().get(&(host as usize)) {
            Some(NavState::Split(s)) if !s.detail_pages.is_empty() => {
                // A removed page can leave the recorded row past the end. The app sends its own
                // selection right after, but between the two every page must not be hidden.
                let shown = s.selected.min(s.detail_pages.len() - 1);
                s.detail_pages
                    .iter()
                    .enumerate()
                    .map(|(i, (page, _, _))| (*page, i == shown))
                    .collect()
            }
            _ => Vec::new(),
        }
    });
    for (page, visible) in pages {
        // SAFETY: live shim handles on the UI thread (crate note "Unsafe calls").
        unsafe { ffi::day_xaml_set_visible(page, c_int::from(visible)) };
    }
}

/// Emit an event into day-core's queue (public for external Day Piece renderers).
pub fn emit(id: NodeId, ev: Event) {
    let sink = SINK.with(|s| s.borrow().clone());
    if let Some(sink) = sink {
        sink(id, ev);
    }
}

fn apply_button_content(
    h: *mut c_void,
    title: &str,
    icon: Option<&day_spec::Icon>,
    icon_only: bool,
) {
    let (glyph, name, geometry) = match icon {
        Some(day_spec::Icon::Symbol(s)) => (toolbar::glyph_for(*s), String::new(), String::new()),
        Some(day_spec::Icon::Image(name)) => {
            ("", name.clone(), vector_geometry(name).unwrap_or_default())
        }
        None => ("", String::new(), String::new()),
    };
    // SAFETY: live shim handles on the UI thread (crate note "Unsafe calls").
    unsafe {
        ffi::day_xaml_button_set_content(
            h,
            cstr(title).as_ptr(),
            cstr(glyph).as_ptr(),
            cstr(&name).as_ptr(),
            cstr(&geometry).as_ptr(),
            c_int::from(icon_only),
        );
    };
}

/// Hand a [`day_spec::props::ButtonStyleSpec`] to the shim, which styles the Button in place.
/// The element stays a `Button`, so focus, keyboard activation and its automation peer are
/// unaffected by the style.
fn apply_button_style(h: *mut c_void, style: day_spec::props::ButtonStyleSpec) {
    use day_spec::props::ButtonStyleSpec as S;
    let (kind, tint) = match style {
        // A XAML Button pads a one-glyph title modestly; Compact takes the stock look.
        S::Automatic | S::Compact => (0, day_spec::Ink::CLEAR),
        S::Bordered => (1, day_spec::Ink::CLEAR),
        S::Prominent => (2, day_spec::Ink::CLEAR),
        S::Tinted(c) => (3, c),
        // Borderless: no fill or border at rest, the template's hover and pressed fills kept.
        S::Plain => (4, day_spec::Ink::CLEAR),
    };
    // The readable title color is computed from the fill on each side (docs/color.md).
    paint_inks(
        h,
        InkSlot::ButtonTint,
        tint.is_dynamic(),
        move |h, palette| {
            let fill = tint.resolve(palette);
            // SAFETY: `h` is a live Button handle from `day_xaml_button_new`; the shim only reads
            // the packed colors.
            unsafe {
                ffi::day_xaml_button_set_style(h, kind, argb(fill), argb(S::on_tint(fill)));
            };
        },
    );
}

/// Send a label's runs across as a begin + one add per run (docs/text-runs.md).
///
/// Runs become `Inline`s in the one `TextBlock`, so the paragraph still wraps and selects as a
/// unit. Flags pack the styling so each run is a single call with no marshaling.
/// A label that shows an elided string ([`LABEL_ELIDE`]): the whole text, the mode, and the
/// width it was last elided for (0 before its first frame).
struct Elided {
    full: String,
    mode: day_spec::props::Truncation,
    width: f64,
}

/// The paragraph attributes on a label (docs/text.md), from `realize` and from
/// `LabelPatch::Paragraph`. `plain` is false for a label with runs, which keeps XAML's tail
/// trimming whatever the mode (elision cuts characters and knows nothing about runs).
fn apply_paragraph(
    h: *mut c_void,
    wraps: bool,
    para: &day_spec::props::LabelParagraph,
    text: &str,
    plain: bool,
) {
    // SAFETY: live shim handles on the UI thread (crate note "Unsafe calls").
    unsafe {
        ffi::day_xaml_label_set_paragraph(
            h,
            c_int::from(wraps),
            c_int::try_from(para.max_lines).unwrap_or(c_int::MAX),
            para.letter_spacing,
            para.line_height,
        );
    }
    let one_line = !wraps || para.max_lines == 1;
    let elides = plain && one_line && para.truncation != day_spec::props::Truncation::Tail;
    let key = h as usize;
    if elides {
        let width = LABEL_ELIDE.with(|m| {
            let mut m = m.borrow_mut();
            let e = m.entry(key).or_insert_with(|| Elided {
                full: text.to_owned(),
                mode: para.truncation,
                width: 0.0,
            });
            e.mode = para.truncation;
            text.clone_into(&mut e.full);
            e.width
        });
        if width > 0.0 {
            elide_label(h, width);
        }
    } else if LABEL_ELIDE.with(|m| m.borrow_mut().remove(&key)).is_some() {
        // Back to the platform's own trimming: show the whole text again.
        let whole = cstr(text);
        // SAFETY: live shim handles on the UI thread (crate note "Unsafe calls").
        unsafe { ffi::day_xaml_label_show_elided(h, whole.as_ptr(), whole.as_ptr()) };
    }
}

/// Show an elided label's text cut to `width` (a no-op for every other label).
fn elide_label(h: *mut c_void, width: f64) {
    let Some((full, mode)) = LABEL_ELIDE.with(|m| {
        let mut m = m.borrow_mut();
        let e = m.get_mut(&(h as usize))?;
        e.width = width;
        Some((e.full.clone(), e.mode))
    }) else {
        return;
    };
    // SAFETY: live shim handles on the UI thread (crate note "Unsafe calls").
    let shown = day_spec::elide(&full, mode, width, |s| unsafe {
        ffi::day_xaml_label_text_width(h, cstr(s).as_ptr())
    });
    // SAFETY: live shim handles on the UI thread (crate note "Unsafe calls").
    unsafe { ffi::day_xaml_label_show_elided(h, cstr(&shown).as_ptr(), cstr(&full).as_ptr()) };
}

/// A label's text changed: the stored copies follow, and an elided label is cut again at its
/// last width.
fn note_label_text(h: *mut c_void, text: &str) {
    if let Some(node) = LABEL_NODE.with(|m| m.borrow().get(&(h as usize)).copied()) {
        LABEL_TEXT.with(|m| {
            if let Some(t) = m.borrow_mut().get_mut(&node) {
                text.clone_into(t);
            }
        });
    }
    let width = LABEL_ELIDE.with(|m| {
        m.borrow_mut().get_mut(&(h as usize)).map(|e| {
            text.clone_into(&mut e.full);
            e.width
        })
    });
    if let Some(width) = width
        && width > 0.0
    {
        elide_label(h, width);
    }
}

/// The label's current text, and whether it is plain (no runs), for a paragraph patch.
fn label_text_of(h: *mut c_void) -> (String, bool) {
    if let Some(full) = LABEL_ELIDE.with(|m| m.borrow().get(&(h as usize)).map(|e| e.full.clone()))
    {
        return (full, true);
    }
    // SAFETY: the shim returns a heap string (or null) released here through its own free.
    let text = unsafe {
        let p = ffi::day_xaml_label_text(h);
        if p.is_null() {
            String::new()
        } else {
            let s = CStr::from_ptr(p).to_string_lossy().into_owned();
            ffi::day_xaml_string_free(p);
            s
        }
    };
    (
        text,
        !LABEL_RUNS.with(|m| m.borrow().contains(&(h as usize))),
    )
}

/// A label's alignment as the shim's code: 0 leading, 1 center, 2 trailing, 3 justified, read in
/// the app's direction (a label with no reading direction of its own is laid out in it).
fn label_align_code(align: day_spec::props::TextAlign) -> c_int {
    let rtl = day_core::layout_direction() == day_spec::LayoutDirection::Rtl;
    match align {
        day_spec::props::TextAlign::Center => 1,
        day_spec::props::TextAlign::Trailing => {
            if rtl {
                0
            } else {
                2
            }
        }
        day_spec::props::TextAlign::Leading => {
            if rtl {
                2
            } else {
                0
            }
        }
        day_spec::props::TextAlign::Justified => 3,
    }
}

/// `FontSpec::{small_caps, oldstyle_figures}` on a label.
fn apply_label_features(h: *mut c_void, f: day_spec::FontSpec) {
    // SAFETY: live shim handles on the UI thread (crate note "Unsafe calls").
    unsafe {
        ffi::day_xaml_label_set_features(
            h,
            c_int::from(f.small_caps),
            c_int::from(f.oldstyle_figures),
        );
    }
}

/// A selection-reporting label's selection changed (`day_xaml_label_report_selection`):
/// UTF-16 offsets into the text it displays, converted to byte offsets for
/// `Event::TextSelected`.
extern "C" fn on_label_selection(id: u64, start: c_int, end: c_int) {
    ffi_guard::contain((), || {
        let text = LABEL_TEXT
            .with(|m| m.borrow().get(&id).cloned())
            .unwrap_or_default();
        let to_byte = |units: c_int| utf16_to_byte(&text, usize::try_from(units).unwrap_or(0));
        emit(
            NodeId(id),
            Event::TextSelected {
                start: to_byte(start),
                end: to_byte(end),
            },
        );
    });
}

/// The byte offset in `text` of the character boundary at `units` UTF-16 code units, clamped
/// to the text.
fn utf16_to_byte(text: &str, units: usize) -> usize {
    let mut seen = 0usize;
    for (byte, ch) in text.char_indices() {
        if seen >= units {
            return byte;
        }
        seen += ch.len_utf16();
    }
    text.len()
}

#[cfg(test)]
mod label_text_tests {
    use super::*;

    #[test]
    fn utf16_offsets_land_on_char_boundaries() {
        let text = "a\u{e9}\u{1f600}b";
        assert_eq!(utf16_to_byte(text, 0), 0);
        assert_eq!(utf16_to_byte(text, 1), 1);
        assert_eq!(utf16_to_byte(text, 2), 3);
        // The emoji is two UTF-16 units and four bytes.
        assert_eq!(utf16_to_byte(text, 4), 7);
        assert_eq!(utf16_to_byte(text, 5), 8);
        assert_eq!(utf16_to_byte(text, 99), 8);
    }

    #[test]
    fn justified_has_its_own_code() {
        assert_eq!(label_align_code(day_spec::props::TextAlign::Justified), 3);
        assert_eq!(label_align_code(day_spec::props::TextAlign::Center), 1);
    }
}

/// An image's tint, kept for the appearance when it follows it; the shim already shows it.
fn keep_image_tint(h: *mut c_void, tint: Option<day_spec::Ink>) {
    let ink = tint.unwrap_or(day_spec::Ink::CLEAR);
    keep_inks(
        h,
        InkSlot::ImageTint,
        ink.is_dynamic(),
        move |h, palette| {
            // SAFETY: the handle is a live image (see `repaint_inks`), on the UI thread.
            unsafe { ffi::day_xaml_image_retint(h, ink_argb(ink, palette)) };
        },
    );
}

/// A label's text color, kept for the appearance when it follows it.
fn paint_label_color(h: *mut c_void, ink: day_spec::Ink) {
    paint_inks(
        h,
        InkSlot::LabelColor,
        ink.is_dynamic(),
        move |h, palette| {
            // SAFETY: the handle is a live label (see `repaint_inks`), on the UI thread.
            unsafe { ffi::day_xaml_label_set_color(h, ink_argb(ink, palette)) };
        },
    );
}

/// Show a label's runs, and keep them for the appearance when a run's color follows it.
fn set_label_runs(h: *mut c_void, node: u64, text: &str, runs: &[day_spec::TextRun]) {
    let dynamic = runs.iter().any(|r| {
        r.color.is_some_and(day_spec::Ink::is_dynamic)
            || r.background.is_some_and(day_spec::Ink::is_dynamic)
    });
    if dynamic {
        let (text, runs) = (text.to_owned(), runs.to_vec());
        paint_inks(h, InkSlot::LabelRuns, true, move |h, palette| {
            apply_label_runs(h, node, &text, &runs, palette);
        });
    } else {
        keep_inks(h, InkSlot::LabelRuns, false, |_, _| {});
        apply_label_runs(h, node, text, runs, &day_spec::Palette::current());
    }
}

/// Send a label's runs, their colors resolved against `palette`.
fn apply_label_runs(
    h: *mut c_void,
    node: u64,
    text: &str,
    runs: &[day_spec::TextRun],
    palette: &day_spec::Palette,
) {
    LABEL_RUNS.with(|m| {
        if runs.is_empty() {
            m.borrow_mut().remove(&(h as usize));
        } else {
            m.borrow_mut().insert(h as usize);
        }
    });
    if runs.is_empty() {
        // The plain setter also clears the Inlines, so a label losing its runs stops rendering
        // the styled version.
        // SAFETY: live shim handles on the UI thread (crate note "Unsafe calls").
        unsafe { ffi::day_xaml_label_set_text(h, cstr(text).as_ptr()) };
        return;
    }
    // SAFETY: live shim handles on the UI thread (crate note "Unsafe calls").
    unsafe { ffi::day_xaml_label_runs_begin(h, node) };
    let mut at = 0usize;
    let add = |slice: &str, run: Option<&day_spec::TextRun>| {
        let mut flags = 0i32;
        let mut argb = 0u32;
        let mut bg_argb = 0u32;
        let mut scale_permille = 1000i32;
        let mut link = String::new();
        if let Some(r) = run {
            scale_permille = (r.font.scale * 1000.0).round() as i32;
            if r.font
                .weight
                .is_some_and(|w| w >= day_spec::FontWeight::Semibold)
            {
                flags |= 1;
            }
            if r.font.italic {
                flags |= 2;
            }
            if r.font.monospace {
                flags |= 4;
            }
            if r.strikethrough.is_some() {
                flags |= 8;
            }
            if let Some(c) = r.color.map(|c| c.resolve(palette)) {
                flags |= 16;
                let f = |v: f64| (v.clamp(0.0, 1.0) * 255.0) as u32;
                argb = (f(c.a) << 24) | (f(c.r) << 16) | (f(c.g) << 8) | f(c.b);
            }
            let pack = |c: day_spec::Color| {
                let f = |v: f64| (v.clamp(0.0, 1.0) * 255.0) as u32;
                (f(c.a) << 24) | (f(c.r) << 16) | (f(c.g) << 8) | f(c.b)
            };
            if let Some(c) = r.background.map(|c| c.resolve(palette)) {
                flags |= 32;
                bg_argb = pack(c);
            }
            if r.underline.is_some() {
                flags |= 64;
            }
            if r.font.small_caps {
                flags |= 128;
            }
            if r.font.oldstyle_figures {
                flags |= 256;
            }
            if let Some(u) = r.link.as_deref() {
                link = u.to_string();
            }
        }
        // SAFETY: live shim handles on the UI thread (crate note "Unsafe calls").
        unsafe {
            ffi::day_xaml_label_runs_add(
                h,
                cstr(slice).as_ptr(),
                flags,
                argb,
                bg_argb,
                scale_permille,
                cstr(&link).as_ptr(),
            );
        };
    };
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

thread_local! {
    /// `BitmapId` → what the container's header stated (docs/images.md). Only the METADATA lives
    /// here; the encoded bytes are the shim's, held under the same id until `release_image`.
    static BITMAP_INFO: std::cell::RefCell<std::collections::HashMap<u64, day_spec::BitmapInfo>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
}

fn cstr(s: &str) -> CString {
    // An interior NUL must not blank the whole string — a label, a menu item, a window title
    // would silently vanish. Strip the NULs and keep the visible text.
    CString::new(s).unwrap_or_else(|_| CString::new(s.replace('\0', "")).unwrap_or_default())
}

/// A styled run's link was clicked (docs/text-runs.md). The Hyperlink carries no `NavigateUri`,
/// so nothing has opened anything yet: the label's `.on_link()` decides.
extern "C" fn on_link(id: u64, url: *const c_char) {
    ffi_guard::contain((), || {
        // SAFETY: the shim passes a NUL-terminated string (a `c_str()`) that lives for the
        // callback.
        let url = unsafe { CStr::from_ptr(url) }
            .to_string_lossy()
            .into_owned();
        emit(NodeId(id), Event::LinkActivated(url));
    });
}

thread_local! {
    /// Menu buttons (`set_button_menu`, docs/menus.md "Menu buttons"): node → (button handle,
    /// provider). The click reports only the node, and the flyout needs the element to anchor
    /// to. Entries leave with their button in `release`.
    static BUTTON_MENUS: RefCell<HashMap<u64, (usize, day_spec::ContextMenuFn)>> =
        RefCell::new(HashMap::new());
}

/// What a press on node `id` does when it may be a menu button.
#[derive(Debug, PartialEq)]
enum ButtonMenu {
    /// No menu is registered: an ordinary press.
    NotAMenuButton,
    /// A menu button whose menu is empty, or whose provider released the button.
    Nothing,
    /// Show these items under this (still registered) button element.
    Show(usize, Vec<day_spec::MenuItem>),
}

/// Ask the provider for node `id`'s menu. The provider is app code: a signal it writes can
/// rebuild the tree synchronously, and `release` then drops this button's entry and the shim
/// frees the element. The registry is read again after the provider returns, and only a button
/// that is still the one registered for `id` is handed back (`day_spec::resolve_button_menu`).
fn button_menu_for(id: u64) -> ButtonMenu {
    let Some((button, f)) = BUTTON_MENUS.with(|m| m.borrow().get(&id).cloned()) else {
        return ButtonMenu::NotAMenuButton;
    };
    let still_registered =
        || BUTTON_MENUS.with(|m| m.borrow().get(&id).is_some_and(|(b, _)| *b == button));
    match day_spec::resolve_button_menu(&f, still_registered) {
        Some(items) => ButtonMenu::Show(button, items),
        None => ButtonMenu::Nothing,
    }
}

extern "C" fn on_press(id: u64) {
    ffi_guard::contain((), || {
        // A menu button's click opens its menu instead of reporting a press. The provider is
        // app code; XAML's Click runs from the message loop, outside any day-core borrow.
        match button_menu_for(id) {
            ButtonMenu::NotAMenuButton => emit(NodeId(id), Event::Pressed),
            ButtonMenu::Nothing => {}
            ButtonMenu::Show(button, items) => {
                let mut spec = String::new();
                serialize_menu_xaml(&items, &mut spec);
                // SAFETY: `button_menu_for` re-read the registry after the provider (app code)
                // returned, and `release` drops a button's entry before the shim frees the
                // element, so `button` is still the live element registered for this node.
                unsafe {
                    ffi::day_xaml_show_button_menu(button as *mut c_void, cstr(&spec).as_ptr());
                };
            }
        }
    });
}
extern "C" fn on_toggle(id: u64, on: c_int) {
    ffi_guard::contain((), || emit(NodeId(id), Event::ToggleChanged(on != 0)));
}
extern "C" fn on_text(id: u64, s: *const c_char) {
    ffi_guard::contain((), || {
        // SAFETY: the shim passes a NUL-terminated string (a `c_str()`) that lives for the
        // callback.
        let text = unsafe { CStr::from_ptr(s) }.to_string_lossy().into_owned();
        // The late echo of day's own write (an address bar's completion) is not typing.
        let echo = TEXT_FIELD_ECHO.with(|m| {
            let mut m = m.borrow_mut();
            if m.get(&id) == Some(&text) {
                return true;
            }
            m.remove(&id);
            false
        });
        if echo {
            return;
        }
        emit(NodeId(id), Event::TextChanged(text));
    });
}
extern "C" fn on_slider(id: u64, v: f64, committed: c_int) {
    // XAML's Slider is driven in the app's real f64 units, so its Value is the event value as-is.
    // The live value always; the settled one additionally, so a drag records once (the shim
    // decides which is which — see `day_xaml_slider_new`).
    ffi_guard::contain((), || {
        emit(NodeId(id), Event::ValueChanged(v));
        if committed != 0 {
            emit(NodeId(id), Event::ValueCommitted(v));
        }
    });
}
/// Whether this node has a `Decorate::on_key` handler (docs/menus.md). The shim asks before it
/// marks a key handled, so an arrow nobody wanted stays XAML's — its own directional focus
/// navigation still moves between controls.
#[cfg(feature = "winui")]
extern "C" fn on_key_handled(id: u64) -> c_int {
    ffi_guard::contain(0, || c_int::from(day_spec::keys::handled(NodeId(id))))
}

/// Whether this node took the whole keyboard (`Decorate::keyboard`, docs/menus.md "The full
/// route"): the shim asks before it names a letter.
#[cfg(feature = "winui")]
extern "C" fn on_text_handled(id: u64) -> c_int {
    ffi_guard::contain(0, || c_int::from(day_spec::keys::text(NodeId(id))))
}

/// A key that reached a focused canvas or focusable container (docs/menus.md): `key` is the day
/// name, `text` what it typed on the full route (null for a key that typed nothing),
/// `modifiers` the [`day_spec::Modifiers`] mask with the phase bits above it. Both strings are
/// valid for the call.
#[cfg(feature = "winui")]
extern "C" fn on_key(id: u64, key: *const c_char, text: *const c_char, modifiers: c_int) {
    ffi_guard::contain((), || {
        if key.is_null() {
            return;
        }
        // SAFETY: the shim passes NUL-terminated UTF-8 strings (or null) that outlive the call.
        let read = |p: *const c_char| unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned();
        let key = read(key);
        // The low byte is the modifier mask; bits 8 and 9 the phase (docs/menus.md "Key phases").
        let phase = day_spec::KeyPhase::from_wire(f64::from(modifiers));
        let modifiers = (modifiers & 0xff) as u8;
        let event = if text.is_null() {
            day_spec::KeyEvent::named(key, modifiers)
        } else {
            day_spec::KeyEvent::typed_by(key, read(text), modifiers)
        };
        emit(NodeId(id), Event::Key(event.with_phase(phase)));
    });
}

/// A text field's Up, Down or Escape (docs/textfield.md "Keys"): reported, and claimed, when
/// the field has a key handler and no modifier is held; repeats and the release of a claimed
/// key arrive with their phase bits above the modifier mask.
extern "C" fn on_field_key(id: u64, name: *const c_char, modifiers: c_int) -> c_int {
    ffi_guard::contain(0, || {
        if name.is_null() {
            return 0;
        }
        // SAFETY: the shim passes one of its own NUL-terminated literals.
        let name = unsafe { CStr::from_ptr(name) }.to_string_lossy();
        let node = NodeId(id);
        let phase = day_spec::KeyPhase::from_wire(f64::from(modifiers));
        let mods = (modifiers & 0xff) as u8;
        // The release of a claimed key is claimed with it: the shim only asks for those.
        if phase != day_spec::KeyPhase::Up && !day_spec::keys::field_claims(node, &name, mods) {
            return 0;
        }
        emit(
            node,
            Event::Key(day_spec::KeyEvent::named(name, 0).with_phase(phase)),
        );
        1
    })
}

/// Focus callback from the shim (docs/focus.md). kind: 0 = lost, 1 = gained, 2 = submitted.
extern "C" fn on_focus(id: u64, kind: c_int) {
    ffi_guard::contain((), || {
        let ev = match kind {
            2 => Event::Submitted,
            k => Event::FocusChanged(k != 0),
        };
        emit(NodeId(id), ev);
    });
}

/// A `0.0..=1.0` fraction as `ProgressBar` ticks (0..1000), clamped.
fn progress_ticks(fraction: f64) -> c_int {
    (fraction.clamp(0.0, 1.0) * 1000.0).round() as c_int
}

/// Renderers registered by external Day Piece crates (§8.2).
#[distributed_slice]
pub static RENDERERS: [fn() -> Renderer<Xaml>];

/// A live secondary window (docs/windows.md): the shim's `SecWindow` plus the day content
/// root the tree adopted.
struct XamlWin {
    win: *mut c_void,
    content: *mut c_void,
    /// A Preferences panel, which carries no menu bar (docs/windows.md). Recorded because the
    /// app menu is re-installed on a locale change, and that pass walks every open window — it
    /// would put a File/Edit/View bar back on the settings panel.
    menuless: bool,
}

pub struct Xaml {
    registry: Registry<Xaml>,
    window: *mut c_void,
    secondary: Vec<XamlWin>,
    /// The app menu's serialized spec, replayed into each window that opens after it was set
    /// (docs/menus.md): one menu for the app, but Windows draws it per window.
    menu_spec: String,
    /// The primary window's root container. Held so `release` can recognize it and destroy the
    /// host — the primary is an ordinary window now (docs/windows.md close policy), torn down
    /// on the same released-root signal as any other.
    primary_root: *mut c_void,
}

impl Xaml {
    /// The shim-side window token owning `h` — the primary window, or the secondary whose content
    /// canvas this is. `None` when the handle belongs to no window day opened, which is how a
    /// chrome call for an unknown host is dropped rather than landing on the wrong window.
    fn window_token(&self, h: &WinHandle) -> Option<*mut c_void> {
        if let Some(w) = self.secondary.iter().find(|w| w.content == h.0) {
            return Some(w.win);
        }
        (!self.window.is_null()).then_some(self.window)
    }
}

impl Xaml {
    #[must_use]
    pub fn new() -> Self {
        let mut registry = Registry::default();
        for f in RENDERERS {
            registry.register(f());
        }
        // Data resources (§18.3): no custom opener registered. Unlike Android/GTK/Qt/ArkUI — whose
        // bytes live inside a packaged store (AAssetManager/GResource/QResource/rawfile) and so need
        // a backend opener — an unpackaged Win32 app reaches loose files next to its exe directly.
        // `day build` stages data under `assets/` there, which is exactly what day-spec's default
        // opener mmaps (env `DAY_ASSET_ROOT`, then exe-relative `assets/`), so `resource("name")`
        // works with zero backend wiring. A custom opener would only earn its keep for embedded
        // RCDATA, which this backend does not use.
        Xaml {
            registry,
            window: std::ptr::null_mut(),
            secondary: Vec::new(),
            menu_spec: String::new(),
            primary_root: std::ptr::null_mut(),
        }
    }
}

impl Default for Xaml {
    fn default() -> Self {
        Self::new()
    }
}

/// Day font intents → (XAML `FontSize` in DIPs, bold).
/// Point size + the style's inherent weight for a logical [`Font`]. XAML's `TextBlock.FontSize`
/// auto-scales with the OS text-scale-factor (Settings ▸ Accessibility ▸ Text size), so these sizes
/// honor accessibility.
///
/// The sizes are the Windows 11 (Fluent) type ramp WinUI's own text styles use, so a Day label
/// sits beside the controls' text as a native one would: Caption 12, Body 14 (the controls'
/// `ControlContentThemeFontSize`), `BodyStrong` 14 semibold, `BodyLarge` 18, Subtitle 20 semibold,
/// Title 28 semibold. Fluent has nothing below 12 px; Caption2 alone goes to 11, as the
/// smallest Windows UI text (the taskbar clock's) does.
fn xaml_style(f: Font) -> (f64, day_spec::FontWeight) {
    use day_spec::FontWeight::{Regular, Semibold};
    match f {
        Font::LargeTitle => (28.0, Semibold), // TitleTextBlockStyle
        Font::Title => (20.0, Semibold),      // SubtitleTextBlockStyle
        Font::Title2 => (18.0, Regular),      // BodyLargeTextBlockStyle
        Font::Title3 => (16.0, Semibold),
        Font::Headline => (14.0, Semibold), // BodyStrongTextBlockStyle
        Font::Subheadline | Font::Footnote | Font::Caption => (12.0, Regular), // CaptionTextBlockStyle
        Font::Body => (14.0, Regular),                                         // BodyTextBlockStyle
        Font::Callout => (13.0, Regular),
        Font::Caption2 => (11.0, Regular),
        Font::System(pt) | Font::Custom(_, pt) => (pt, Regular),
    }
}

/// Apply a `Font::Custom` family on top of `day_xaml_label_set_font` (which set size/weight).
/// Unpackaged Win32 XAML can't load a font by file path — a raw path isn't a valid `Uri` and
/// `file://` is rejected (exactly like `BitmapImage`; see the image-loading path). The one font
/// location system XAML *does* resolve is `ms-appx:///`, which maps to the executable's directory
/// and its subtree, so `stage_bundled_fonts` copies each font under `<exe>/fonts/` and here we
/// reference it as `ms-appx:///fonts/<file>#<family>`. Resolution parses font name tables, so it is
/// cached per family; an unknown family logs once and leaves the system font in place.
fn apply_custom_family(h: *mut c_void, spec: day_spec::FontSpec) {
    let Font::Custom(family, _) = spec.style else {
        return;
    };

    RESOLVED.with(|cache| {
        let mut cache = cache.borrow_mut();
        let entry = cache.entry(family).or_insert_with(|| {
            if let Some(file) = day_spec::fonts::resolve_font_file(family)
                .as_deref()
                .and_then(|p| p.file_name())
                .and_then(|n| n.to_str())
            {
                Some(cstr(&format!("ms-appx:///fonts/{file}#{family}")))
            } else {
                log::warn!(
                    "unknown font family {family:?} — falling back to the system font \
                     (is the file in the project's fonts/ directory?)"
                );
                None
            }
        });
        if let Some(s) = entry {
            // SAFETY: live shim handles on the UI thread (crate note "Unsafe calls").
            unsafe { ffi::day_xaml_label_set_font_family(h, s.as_ptr()) };
        }
    });
}

/// `Win2D` resolves bundled fonts through file URIs. Unlike XAML's `FontFamily`, its ms-appx
/// resolver requires package identity and throws `ERROR_NOT_FOUND` in an unpackaged app.
/// Use Windows' file-URI conversion to match the `StorageFile` resolver used by `Win2D`.
#[cfg(feature = "winui")]
fn win2d_font_family(path: &std::path::Path, family: &str) -> Option<String> {
    use std::os::windows::ffi::OsStrExt;

    #[link(name = "shlwapi")]
    unsafe extern "system" {
        fn UrlCreateFromPathW(path: *const u16, url: *mut u16, len: *mut u32, flags: u32) -> i32;
    }

    let path = std::path::absolute(path).ok()?;
    let path = path.to_str()?;
    // The shell converter does not accept the verbatim prefixes returned by canonicalize.
    let path = if let Some(unc) = path.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}")
    } else {
        path.strip_prefix(r"\\?\").unwrap_or(path).to_string()
    };
    let path: Vec<u16> = std::ffi::OsStr::new(&path)
        .encode_wide()
        .chain(Some(0))
        .collect();
    let mut url = vec![0u16; path.len() * 3 + 16];
    let mut len = u32::try_from(url.len()).ok()?;
    // SAFETY: `path` is NUL-terminated and `len` holds `url`'s capacity in UTF-16 units, the most
    // the call writes.
    let hr = unsafe { UrlCreateFromPathW(path.as_ptr(), url.as_mut_ptr(), &raw mut len, 0) };
    if hr < 0 {
        return None;
    }
    let uri = String::from_utf16(&url[..len as usize]).ok()?;
    Some(format!("{uri}#{family}"))
}

#[cfg(all(test, feature = "winui"))]
#[test]
fn win2d_font_paths_are_windows_file_uris() {
    for (path, expected) in [
        (
            r"C:\Font fixtures\é #100%.ttf",
            "file:///C:/Font%20fixtures/%E9%20%23100%25.ttf#Pacifico",
        ),
        (
            r"\\server\fonts\Pacifico.ttf",
            "file://server/fonts/Pacifico.ttf#Pacifico",
        ),
        (
            r"\\?\C:\fonts\Pacifico.ttf",
            "file:///C:/fonts/Pacifico.ttf#Pacifico",
        ),
        (
            r"\\?\UNC\server\fonts\Pacifico.ttf",
            "file://server/fonts/Pacifico.ttf#Pacifico",
        ),
    ] {
        assert_eq!(
            win2d_font_family(std::path::Path::new(path), "Pacifico").as_deref(),
            Some(expected)
        );
    }
}

/// A bundled canvas family names its file as well as its family, so it cannot silently fall
/// back to a system face. `Win2D` uses file URIs; the deprecated XAML renderer uses ms-appx.
/// System families stay as bare names. Cached because resolution parses font name tables.
fn canvas_family(family: &str) -> String {
    thread_local! {
        static CANVAS_FAMILIES: RefCell<HashMap<String, String>> = RefCell::new(HashMap::new());
    }
    CANVAS_FAMILIES.with(|cache| {
        cache
            .borrow_mut()
            .entry(family.to_string())
            .or_insert_with(|| {
                let Some(path) = day_spec::fonts::resolve_font_file(family) else {
                    return family.to_string();
                };
                #[cfg(feature = "winui")]
                {
                    win2d_font_family(&path, family).unwrap_or_else(|| family.to_string())
                }
                #[cfg(not(feature = "winui"))]
                {
                    path.file_name()
                        .and_then(|n| n.to_str())
                        .map(|file| format!("ms-appx:///fonts/{file}#{family}"))
                        .unwrap_or_else(|| family.to_string())
                }
            })
            .clone()
    })
}

/// The display list with every text font's family in the form the canvas renderer resolves
/// ([`canvas_family`]); ops without a named family are untouched.
fn resolve_canvas_fonts(ops: &[DrawOp]) -> Vec<DrawOp> {
    ops.iter()
        .cloned()
        .map(|op| match op {
            DrawOp::Text {
                text,
                at,
                size,
                color,
                anchor,
                font,
            } if font.family.is_some() => DrawOp::Text {
                text,
                at,
                size,
                color,
                anchor,
                font: day_spec::CanvasFont {
                    family: font.family.as_deref().map(canvas_family),
                    weight: font.weight,
                    italic: font.italic,
                },
            },
            op => op,
        })
        .collect()
}

/// Stage the bundled font files (§18.4) next to the executable so XAML can load them. Unpackaged
/// system XAML only resolves fonts under `ms-appx:///` (the exe directory and its subtree), so copy
/// every `DAY_FONT_ROOT` font into `<exe>/fonts/` — a no-op when packed, where `day pack` already
/// ships them there (`font_dir()` returns that same directory, so src == dst). `apply_custom_family`
/// then references each as `ms-appx:///fonts/<file>#<family>`.
fn stage_bundled_fonts() {
    let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|d| d.join("fonts")))
    else {
        return;
    };
    for src in day_spec::fonts::bundled_fonts() {
        let Some(dst) = src.file_name().map(|n| dir.join(n)) else {
            continue;
        };
        if src == dst {
            continue; // already staged next to the exe (packed apps)
        }
        if let Err(e) =
            std::fs::create_dir_all(&dir).and_then(|()| std::fs::copy(&src, &dst).map(|_| ()))
        {
            log::warn!(
                "day-toolkit-winui: could not stage bundled font {}: {e}",
                src.display()
            );
        }
    }
}

/// Stage bundled images (`DAY_IMAGE_ROOT`, plus the vector raster cache `DAY_VECTOR_RASTER_ROOT` —
/// docs/vectors.md) next to the exe under `images/` so a `BitmapIcon` can load them via
/// `ms-appx:///images/<file>` (same unpackaged-islands workaround as the fonts). Only nav
/// icons need this today (regular `image()` loads bytes via a stream); a no-op when packed
/// (`day pack` already merges both trees into the exe-relative `images/`) or when neither
/// root is set.
fn stage_bundled_images() {
    let Some(dst_dir) = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|d| d.join("images")))
    else {
        return;
    };
    let src_dirs: Vec<std::path::PathBuf> = ["DAY_IMAGE_ROOT", "DAY_VECTOR_RASTER_ROOT"]
        .iter()
        .filter_map(|var| std::env::var_os(var).map(std::path::PathBuf::from))
        .collect();
    for src_dir in src_dirs {
        let Ok(entries) = std::fs::read_dir(&src_dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let src = entry.path();
            if !src.is_file() {
                continue;
            }
            let Some(dst) = src.file_name().map(|n| dst_dir.join(n)) else {
                continue;
            };
            if src == dst {
                continue;
            }
            let _ = std::fs::create_dir_all(&dst_dir)
                .and_then(|()| std::fs::copy(&src, &dst).map(|_| ()));
        }
    }
}

/// Day weight → Windows.UI.Text.FontWeight numeric value (Thin=100 … Black=900).
fn xaml_weight(w: day_spec::FontWeight) -> c_int {
    use day_spec::FontWeight as W;
    match w {
        W::Thin => 100,
        W::UltraLight => 200,
        W::Light => 300,
        W::Regular => 400,
        W::Medium => 500,
        W::Semibold => 600,
        W::Bold => 700,
        W::Heavy => 800,
        W::Black => 900,
    }
}

/// (point size, `FontWeight` numeric, italic) for the C++/WinRT shim.
fn font_params(spec: day_spec::FontSpec) -> (f64, c_int, c_int, c_int) {
    let (pt, inherent) = xaml_style(spec.style);
    let weight = xaml_weight(spec.weight.unwrap_or(inherent));
    (
        pt,
        weight,
        c_int::from(spec.italic),
        c_int::from(spec.tabular),
    )
}

/// Natural (unconstrained) desired size from the shim's XAML Measure.
fn natural(h: *mut c_void) -> Size {
    let mut w = 0.0;
    let mut hh = 0.0;
    // SAFETY: live shim handles on the UI thread (crate note "Unsafe calls").
    unsafe { ffi::day_xaml_measure(h, -1.0, -1.0, &raw mut w, &raw mut hh) };
    Size::new(w, hh)
}

// ---- menus (docs/menus.md) -------------------------------------------------

extern "C" fn on_menu_action(id: u64) {
    ffi_guard::contain((), || emit(day_spec::WINDOW_NODE, Event::MenuAction(id)));
}

/// Which lifecycle phases this desktop backend delivers (docs/lifecycle.md): the universal set.
/// `const` so `day::require_lifecycle!` can reject unsupported phases at compile time.
#[must_use]
pub const fn lifecycle_supported(phase: day_spec::Lifecycle) -> bool {
    phase.is_universal()
}

/// Phase codes (from the shim's `WndProc`) → day lifecycle events.
extern "C" fn on_lifecycle(code: c_int) {
    use day_spec::Lifecycle::{DidBecomeActive, WillResignActive, WillTerminate};
    ffi_guard::contain((), || {
        let phase = match code {
            2 => DidBecomeActive,
            3 => WillResignActive,
            7 => WillTerminate,
            _ => return,
        };
        emit(day_spec::WINDOW_NODE, Event::Lifecycle(phase));
    });
}

fn win_role_label(role: day_spec::MenuRole) -> String {
    use day_spec::MenuRole::{
        About, CheckForUpdates, CloseWindow, Copy, Cut, Delete, Fullscreen, Minimize, NewWindow,
        Paste, Preferences, Quit, Redo, SelectAll, Undo,
    };
    match role {
        Cut => "Cut",
        Copy => "Copy",
        Paste => "Paste",
        SelectAll => "Select All",
        Undo => "Undo",
        Redo => "Redo",
        Delete => "Delete",
        About => "About",
        Quit => "Exit",
        Preferences => "Settings",
        Minimize => "Minimize",
        CloseWindow => "Close",
        Fullscreen => "Full Screen",
        NewWindow => "New Window",
        CheckForUpdates => "Check for Updates…",
    }
    .to_string()
}

/// Standard (keycode, modifier-bitmask) for a role: bit0 Control, bit1 Shift, bit2 Alt.
fn win_role_keymods(role: day_spec::MenuRole) -> (i32, i32) {
    use day_spec::MenuRole::{CloseWindow, Copy, Cut, NewWindow, Paste, Redo, SelectAll, Undo};
    match role {
        Cut => (i32::from(b'X'), 1),
        Copy => (i32::from(b'C'), 1),
        Paste => (i32::from(b'V'), 1),
        SelectAll => (i32::from(b'A'), 1),
        Undo => (i32::from(b'Z'), 1),
        Redo => (i32::from(b'Y'), 1),
        NewWindow => (i32::from(b'N'), 1),
        CloseWindow => (i32::from(b'W'), 1),
        _ => (0, 0),
    }
}

fn win_mods(sc: &day_spec::Shortcut) -> i32 {
    let mut m = 0;
    if sc.primary || sc.control {
        m |= 1; // Control is the primary modifier on Windows
    }
    if sc.shift {
        m |= 2;
    }
    if sc.alt {
        m |= 4;
    }
    m
}

/// Windows `VirtualKey` code for a shortcut key string (0 = none/unmapped).
fn win_keycode(key: &str) -> i32 {
    let mut chars = key.chars();
    if let (Some(c), None) = (chars.next(), chars.clone().next()) {
        if c.is_ascii_alphabetic() {
            return c.to_ascii_uppercase() as i32;
        }
        if c.is_ascii_digit() {
            return c as i32;
        }
        return match c {
            ',' => 0xBC,
            '.' => 0xBE,
            '-' => 0xBD,
            '=' => 0xBB,
            '/' => 0xBF,
            _ => 0,
        };
    }
    match key {
        "Return" | "Enter" => 0x0D,
        "Delete" | "Del" => 0x2E,
        "Space" => 0x20,
        "Escape" | "Esc" => 0x1B,
        "Tab" => 0x09,
        "Backspace" | "Back" => 0x08,
        "Left" => 0x25,
        "Up" => 0x26,
        "Right" => 0x27,
        "Down" => 0x28,
        "Home" => 0x24,
        "End" => 0x23,
        _ => key
            .strip_prefix('F')
            .and_then(|n| n.parse::<i32>().ok())
            .filter(|n| (1..=12).contains(n))
            .map_or(0, |n| 0x70 + (n - 1)),
    }
}

/// Serialize the day-neutral tree to the shim's line format:
/// `kind \t action \t role \t key \t mods \t enabled \t label \t glyph \t checked`
/// (kinds A/R/S/E/`-`). Fields are APPENDED, never reordered, so a shim reading only the first
/// seven is unaffected by the two that came later.
fn serialize_menu_xaml(items: &[day_spec::MenuItem], out: &mut String) {
    fn clean(s: &str) -> String {
        s.replace(['\t', '\n'], " ")
    }
    for item in items {
        match item {
            day_spec::MenuItem::Separator => out.push_str("-\t0\t-1\t0\t0\t1\t\n"),
            day_spec::MenuItem::Submenu { label, items, .. } => {
                let _ = writeln!(out, "S\t0\t-1\t0\t0\t1\t{}", clean(label));
                serialize_menu_xaml(items, out);
                out.push_str("E\t0\t-1\t0\t0\t1\t\n");
            }
            day_spec::MenuItem::Action {
                action,
                label,
                shortcut,
                enabled,
                checked,
                role,
                icon,
                ..
            } => {
                let en = i32::from(*enabled);
                // Label/shortcut fall back to the role's platform defaults; the DISPATCH
                // is chosen separately below.
                let text = match role {
                    Some(r) if label.is_empty() => win_role_label(*r),
                    _ => clean(label),
                };
                let (key, mods) = match (shortcut, role) {
                    (Some(sc), _) => (win_keycode(&sc.key), win_mods(sc)),
                    (None, Some(r)) => win_role_keymods(*r),
                    (None, None) => (0, 0),
                };
                // A nonzero id always wins (the appkit precedence, docs/menus.md): the item
                // dispatches the day action and the role only decorates it. day-core's auto
                // Preferences item and `MenuRole::NewWindow` arrive exactly this way — routing
                // them through the role-only path dropped the id, leaving visible-but-DEAD
                // menu items (the same bug macos-qt had).
                // An 8th field carries the item's glyph (docs/menus.md). Appended after the
                // label, so a shim reading only the first seven fields is unaffected — the
                // parser indexes, and the label's own tabs are already cleaned away. Only
                // SYMBOLS cross: a MenuFlyoutItem takes a Segoe Fluent glyph, where a bundled
                // image would need the toolbar's three-field icon channel.
                let glyph = match icon {
                    Some(day_spec::Icon::Symbol(s)) => toolbar::glyph_for(*s),
                    _ => "",
                };
                // A 9th field: -1 a plain command, 0/1 a ToggleMenuFlyoutItem sitting off/on.
                let chk = checked.map_or(-1, i32::from);
                match role {
                    Some(r) if *action == 0 => {
                        let _ = writeln!(
                            out,
                            "R\t0\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                            *r as i32,
                            key,
                            mods,
                            en,
                            clean(&text),
                            glyph,
                            chk
                        );
                    }
                    _ => {
                        let _ = writeln!(
                            out,
                            "A\t{}\t-1\t{}\t{}\t{}\t{}\t{}\t{}",
                            action,
                            key,
                            mods,
                            en,
                            clean(&text),
                            glyph,
                            chk
                        );
                    }
                }
            }
        }
    }
}

/// Warn once per kind that this backend has no registered renderer for `kind`, before falling back to
/// a visible placeholder. A missing renderer usually means the piece's `xaml` feature wasn't enabled
/// (Tier A.2 derives it automatically under `day build`). Deduped per kind so a placeholder rendered
/// every frame doesn't spam the log.
fn warn_missing_renderer(kind: PieceKind) {
    day_spec::placeholder::report(kind, "xaml");
}

/// The visible placeholder a realize arm degrades to when its props payload has the wrong type
/// (`props_of` has already reported the mismatch) — the same label the missing-renderer arm shows.
pub(crate) fn placeholder_handle(kind: PieceKind) -> WinHandle {
    // SAFETY: live shim handles on the UI thread (crate note "Unsafe calls").
    WinHandle(unsafe { ffi::day_xaml_label_new(cstr(&format!("⟨{kind}⟩")).as_ptr(), 1) })
}

/// The shim's cursor code for a [`Cursor`] (docs/cursor.md): 0 releases the element, 1..=16
/// name an `IDC_*` shape in the shim's table, 17 hides the pointer.
fn win_cursor_code(c: &Cursor) -> c_int {
    match c {
        Cursor::Default => 0,
        Cursor::ContextMenu | Cursor::Copy | Cursor::Alias | Cursor::ZoomIn | Cursor::ZoomOut => 1, // arrow
        Cursor::Text | Cursor::VerticalText => 2, // IDC_IBEAM
        Cursor::Wait => 3,                        // IDC_WAIT
        Cursor::Crosshair | Cursor::Cell => 4,    // IDC_CROSS
        Cursor::NwseResize => 6,                  // IDC_SIZENWSE
        Cursor::NeswResize => 7,                  // IDC_SIZENESW
        Cursor::EwResize | Cursor::ColResize => 8, // IDC_SIZEWE
        Cursor::NsResize | Cursor::RowResize => 9, // IDC_SIZENS
        Cursor::Move => 10,                       // IDC_SIZEALL
        Cursor::NotAllowed => 11,                 // IDC_NO
        Cursor::Pointer | Cursor::Grab | Cursor::Grabbing => 12, // IDC_HAND
        Cursor::Progress => 13,                   // IDC_APPSTARTING
        Cursor::Help => 14,                       // IDC_HELP
        Cursor::None => 17,
        Cursor::Native(name) => match &**name {
            "uparrow" => 5,
            "appstarting" => 13,
            "pin" => 15,
            "person" => 16,
            _ => 0,
        },
    }
}

impl Toolkit for Xaml {
    type Handle = WinHandle;

    fn set_drag_source(&mut self, h: &WinHandle, source: day_spec::transfer::Source) {
        transfer::source(h, source);
    }
    fn set_drop_target(&mut self, h: &WinHandle, target: day_spec::transfer::Target) {
        transfer::target(h, target);
    }

    #[cfg(feature = "winui")]
    fn list_scroll(&mut self, h: &WinHandle, to: day_spec::ListScroll) -> bool {
        list::list_scroll(h, to);
        true
    }

    /// Settled once no list's own scroll is still on its way and no list owes its pass of row
    /// binds and viewport report (`list::settled`): a scripted step after "scroll to row" or a
    /// row change then sees the rows the list shows now (docs/list.md "Visible rows").
    #[cfg(feature = "winui")]
    fn ui_idle(&mut self) -> bool {
        list::settled()
    }

    // Holding plus a timed mouse hold, DoubleTapped, the observed pointer down, and the
    // contacts by pointer id: every kind is the platform's own (docs/gestures.md).
    fn gesture_support(&self, _kind: day_spec::GestureKind) -> Support {
        Support::Native
    }

    fn set_hit_slop(&mut self, h: &WinHandle, _node: NodeId, slop: day_spec::Insets) {
        // Leading and trailing follow the app's reading direction.
        let (left, right) = if day_core::layout_direction() == day_spec::LayoutDirection::Rtl {
            (slop.trailing, slop.leading)
        } else {
            (slop.leading, slop.trailing)
        };
        // SAFETY: live shim handles on the UI thread (crate note "Unsafe calls").
        unsafe { ffi::day_xaml_set_hit_slop(h.0, left, slop.top, right, slop.bottom) };
    }

    fn set_drag_axis(&mut self, h: &WinHandle, _node: NodeId, axis: Option<day_spec::DragAxis>) {
        let code = match axis {
            None => 0,
            Some(day_spec::DragAxis::Horizontal) => 1,
            Some(day_spec::DragAxis::Vertical) => 2,
        };
        // SAFETY: live shim handles on the UI thread (crate note "Unsafe calls").
        unsafe { ffi::day_xaml_set_drag_axis(h.0, code) };
    }

    fn set_subtree_enabled(&mut self, h: &WinHandle, _node: NodeId, enabled: bool) {
        // SAFETY: live shim handles on the UI thread (crate note "Unsafe calls").
        unsafe { ffi::day_xaml_set_subtree_enabled(h.0, c_int::from(enabled)) };
    }

    fn primary_pointer(&self) -> day_spec::PointerKind {
        // SAFETY: a shim call without handles, on the UI thread (crate note "Unsafe calls").
        pointer_kind(unsafe { ffi::day_xaml_primary_pointer() })
    }

    // Windows' one "Text size" factor (`UISettings.TextScaleFactor`), which XAML applies to
    // every text element itself; the style does not matter (docs/text.md "System text size").
    fn text_scale(&mut self, _style: Font) -> f64 {
        // SAFETY: a shim call without handles, on the UI thread (crate note "Unsafe calls").
        let f = unsafe { ffi::day_xaml_text_scale() };
        if f.is_finite() && f > 0.0 { f } else { 1.0 }
    }

    fn set_layout_direction(
        &mut self,
        h: &WinHandle,
        kind: PieceKind,
        direction: day_spec::LayoutDirection,
    ) {
        let rtl = c_int::from(direction == day_spec::LayoutDirection::Rtl);
        if kind == kinds::LABEL {
            // The label's own flow, its alignment re-read against it: XAML's Left and Right
            // are that flow's start and end.
            let align = LABEL_ALIGN.with(|m| m.borrow().get(&(h.0 as usize)).copied());
            let code = match align.unwrap_or_default() {
                day_spec::props::TextAlign::Leading => 0,
                day_spec::props::TextAlign::Center => 1,
                day_spec::props::TextAlign::Trailing => 2,
                day_spec::props::TextAlign::Justified => 3,
            };
            // SAFETY: live shim handles on the UI thread (crate note "Unsafe calls").
            unsafe { ffi::day_xaml_label_set_direction(h.0, rtl, code) };
            return;
        }
        // Leaf controls only: a panel's FlowDirection would mirror Day's frames inside it.
        if matches!(
            kind,
            kinds::CONTAINER | kinds::SCROLL | kinds::LIST | kinds::NAV | kinds::NAV_PAGE
        ) {
            return;
        }
        // SAFETY: live shim handles on the UI thread (crate note "Unsafe calls").
        unsafe { ffi::day_xaml_set_flow_direction(h.0, rtl) };
    }

    #[cfg(feature = "winui")]
    fn set_focusable(&mut self, h: &WinHandle, node: NodeId, focusable: bool) {
        if focusable {
            // SAFETY: live shim handles on the UI thread (crate note "Unsafe calls").
            unsafe {
                ffi::day_xaml_set_focusable(
                    h.0,
                    node.0,
                    on_key_handled,
                    on_text_handled,
                    on_key,
                    on_focus,
                );
            };
        }
    }

    fn set_presented(&mut self, handle: &Self::Handle, visible: bool) {
        // SAFETY: live shim handles on the UI thread (crate note "Unsafe calls").
        unsafe {
            day_toolkit_xaml_sys::day_xaml_set_visible(handle.0, i32::from(visible));
        }
    }

    fn capability(&self, cap: Cap) -> Support {
        match cap {
            Cap::SearchField => Support::Native,
            Cap::ComboBox => Support::Native,
            #[cfg(feature = "winui")]
            Cap::DisclosureGroup => Support::Native,
            #[cfg(not(feature = "winui"))]
            Cap::DisclosureGroup => Support::Emulated,
            Cap::Stepper => Support::Emulated,
            Cap::DateTimePicker => Support::Native,
            Cap::ColorPicker => Support::Native,
            Cap::PullRefresh => Support::Emulated,
            Cap::Pager => Support::Emulated,
            Cap::PullRefreshGesture => Support::Unsupported,
            Cap::DragDrop
            | Cap::DragExternalImport
            | Cap::DragExternalExport
            | Cap::DragMultipleItems
            | Cap::DragFileReferences
            | Cap::DragDeferredReceipt => Support::Native,
            // PointerEntered/Exited per element plus WM_SETCURSOR on the host; several CSS
            // shapes take their nearest IDC_* shape (docs/cursor.md).
            Cap::Cursor => Support::Emulated,
            // DirectWrite's system font collection (docs/fonts.md).
            Cap::FontList => Support::Native,
            Cap::Snapshot => Support::Native,
            #[cfg(feature = "winui")]
            Cap::CanvasBitmap | Cap::ImageEncode => Support::Native,
            // A `BitmapImage` decodes every container WIC reads, and the canvas draws it
            // (docs/images.md). WinUI encodes PNG through WIC; system XAML remains decode-only.
            Cap::ImageDecode => Support::Native,
            // TextBlock.BaselineOffset for text, font-derived for templated controls
            // (docs/baseline.md).
            Cap::BaselineAlignment => Support::Emulated,
            // Runs are TextBlock inlines; a link run is a Hyperlink whose Click reports back
            // (docs/text-runs.md).
            Cap::TextRuns | Cap::TextLinks => Support::Native,
            // text_area attributes (docs/textarea.md): editable and spell-check are plain TextBox
            // properties (IsReadOnly / IsSpellCheckEnabled).
            Cap::TextEditable | Cap::TextSpellCheck => Support::Native,
            // Selection is emulated: IsTextSelectionEnabled is TextBlock's, not TextBox's, so the
            // shim collapses selections as they form and suppresses the context menu instead.
            Cap::TextSelectable => Support::Emulated,
            #[cfg(feature = "winui")]
            Cap::ListRecycling | Cap::ListDelete | Cap::ListSwipeActions => Support::Native,
            #[cfg(not(feature = "winui"))]
            Cap::ListRecycling => Support::Emulated,
            // ItemsRepeater has no group headers: header rows are plain unselectable elements,
            // and the shim pins a bound copy of the current one over the viewport, pushed up by
            // the next (docs/list.md "Sections").
            #[cfg(feature = "winui")]
            Cap::ListSections => Support::Emulated,
            // The real WinRT drag pipeline (CanDrag/DragOver/Drop) over the emulated list —
            // system drag visuals + live no-drop cursor from the app's guard (docs/list.md).
            Cap::ListReorder => Support::Native,
            // A reordering sidebar is Day's own list standing in for the NavigationView
            // (docs/navigation.md).
            Cap::NavReorder => Support::Emulated,
            // A second Win32 host + its own XAML island per window (docs/windows.md).
            Cap::MultiWindow => Support::Native,
            // Window properties (docs/windows.md): ShowWindow for minimize, maximize and restore,
            // reported from WM_SIZE; borderless fullscreen over the monitor (WS_POPUP in place of
            // the frame styles); SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE).
            Cap::WindowStates | Cap::WindowFullscreen | Cap::ContentProtection => Support::Native,
            // Window chrome (docs/window-chrome.md). Frameless keeps the frame styles and answers
            // WM_NCCALCSIZE with the whole window, so DWM keeps the shadow and Aero Snap; the
            // overlay title bar is DWM's custom-frame method, its caption buttons cut out of the
            // island; drag regions answer HTCAPTION from WM_NCHITTEST through the island's hooked
            // windows.
            Cap::FramelessWindow | Cap::OverlayTitleBar | Cap::DragRegion => Support::Native,
            // Mica, Mica Alt and Acrylic through DWMWA_SYSTEMBACKDROP_TYPE, Windows 11 22621+.
            Cap::WindowMaterial => {
                // SAFETY: a shim call without handles, on the UI thread
                // (crate note "Unsafe calls").
                if unsafe { ffi::day_xaml_materials_supported() } != 0 {
                    Support::Native
                } else {
                    Support::Unsupported
                }
            }
            // The app outside its windows (docs/status-item.md): notification-area icons, and
            // progress and an overlay badge on the first window's taskbar button.
            Cap::StatusItem | Cap::AppProgress | Cap::AppBadgeCount | Cap::AppBadgeDot => {
                Support::Native
            }
            // Window properties (docs/windows.md): SetWindowPos and WM_GETMINMAXINFO; topmost
            // and the taskbar tab (a window on every virtual desktop has no API); the per-window
            // dark title bar and root theme; FlashWindowEx; EnumDisplayMonitors.
            // The jump list's Tasks (ICustomDestinationList); a task starts a second process,
            // which forwards its route to this one (docs/deep-links.md).
            Cap::DynamicShortcuts => Support::Native,
            Cap::WindowGeometry
            | Cap::WindowPosition
            | Cap::WindowLevel
            | Cap::WindowAppearance
            | Cap::RequestAttention
            | Cap::Monitors => Support::Native,
            // `Cap::TransparentWindow` stays Unsupported: a desktop showing through needs a host
            // with no redirection surface, and a XAML island's DirectComposition content inside
            // such a host is not something this backend can promise. The window stays opaque.
            // A Fluent CommandBar under the menu bar (docs/toolbars.md).
            // The CommandBar holds an AutoSuggestBox (docs/search.md).
            Cap::AppMenu | Cap::Toolbar | Cap::ToolbarSearch => Support::Native,
            // Present `nav()` as split panes: NAV/NAV_PAGE are plain Canvases and day-core's
            // NavLayout positions the sidebar + detail (no native split control needed).
            Cap::NavSplit => Support::Native,
            // A SplitView with PanePlacement=Right — the XAML trailing-pane container
            // (docs/inspector.md).
            Cap::Inspector => Support::Native,
            // The same NavigationView with a different pane: `Top` is WinUI's tab bar and
            // `LeftCompact` a real icon rail (docs/navigation.md).
            //
            // `Cap::NavTabsAdaptive` is deliberately not here: a Windows app may PIN a tab bar,
            // but a narrowing window collapses its pane rather than growing one — the same rule
            // every other desktop follows.
            Cap::NavTabs => Support::Native,
            // Native modals (ContentDialog) + WinRT file and folder pickers (docs/dialogs.md,
            // docs/files.md).
            Cap::Dialogs | Cap::FileDialogs | Cap::FolderDialog => Support::Native,
            // The system light/dark setting, read live and re-reported when the user changes it
            // (docs/settings.md). XAML's own controls follow theme resources by themselves; this
            // is what makes DAY's palette follow too.
            Cap::Appearance => Support::Native,
            // Windows' "Show animations" switch (`UISettings.AnimationsEnabled`), read live and
            // re-reported when the user flips it (docs/accessibility.md).
            Cap::ReduceMotion => Support::Native,
            // XAML Storyboards play the whole AnimSpec (delay, repeat, auto-reverse, the spring as
            // its own samples) on opacity, the transform channels, the frame and a fill
            // (docs/tween.md).
            Cap::Animation => Support::Native,
            // A topmost child of the content Canvas — not a system modal (docs/cover.md).
            Cap::Cover => Support::Emulated,
            // Native TreeView/TreeViewNode disclosure and selection with Day Canvas rows.
            // Native tree drag-to-move is not wired yet.
            Cap::Tree | Cap::TreeSections => Support::Native,
            // The NavigationView shows the current destination in its Header, so pages needn't
            // repeat their title in-content (docs/navigation.md).
            Cap::NavHeader => Support::Native,
            // A UIA notification (AutomationPeer.RaiseNotificationEvent) raised from the
            // primary window's tree (docs/accessibility.md).
            Cap::Announce => Support::Native,
            // KeyStatus.WasKeyDown for repeats and KeyUp for releases on every key route
            // (docs/menus.md "Key phases").
            Cap::KeyPhases => Support::Native,
            // TextBlock.SelectionChanged, with the TextPointer offsets read as UTF-16 units of the
            // displayed text (docs/text.md "Selection").
            Cap::LabelSelection => Support::Native,
            // ScrollViewer.ViewChanged for the offset and the zoom; DirectManipulation started,
            // inertial and completed (and a wheel burst) for the phases; ZoomMode with
            // Min/MaxZoomFactor (docs/scroll.md).
            Cap::ScrollOffset | Cap::ScrollPhases | Cap::ScrollZoom => Support::Native,
            // A ScrollViewer over Day's canvas has no snap points of its own: the shim settles on
            // the nearest stop when a scroll comes to rest.
            Cap::ScrollSnap => Support::Emulated,
            // The ItemsRepeater host reports its realized rows and the ScrollViewer's extent, and
            // brings a row into view with an alignment ratio and the platform's animation.
            #[cfg(feature = "winui")]
            Cap::ListViewport | Cap::ListScrollAlign => Support::Native,
            // The reader's scrolls, told from the list's own BringIntoView: a wheel or a
            // scrolling key that moves the view, a DirectManipulation started under a touch or
            // pen contact, and the scroll bar's user-only Scroll (docs/list.md "Following the
            // end").
            #[cfg(feature = "winui")]
            Cap::ListReaderScroll => Support::Native,
            // Transparent bands around a container, which its recognizers hear (docs/gestures.md
            // "Hit slop").
            Cap::HitSlop => Support::Native,
            // WinUI 3's UIElement tab stop on the container (docs/focus.md).
            #[cfg(feature = "winui")]
            Cap::Focusable => Support::Native,
            _ => Support::Unsupported,
        }
    }

    fn realize(&mut self, kind: PieceKind, props: &dyn std::any::Any, id: NodeId) -> WinHandle {
        // SAFETY: every arm creates an element or passes this node's live handles, on the UI thread
        // (crate note "Unsafe calls").
        unsafe {
            let handle = match Builtin::from_key(kind) {
                Some(Builtin::Container) => {
                    let h = ffi::day_xaml_container_new();
                    if let Some(p) = props.downcast_ref::<ContainerProps>() {
                        realize_surface(h, p);
                    }
                    WinHandle(h)
                }
                Some(Builtin::Scroll) => {
                    let p = props
                        .downcast_ref::<day_spec::props::ScrollProps>()
                        .cloned()
                        .unwrap_or_default();
                    let mut content: *mut c_void = std::ptr::null_mut();
                    let sv = ffi::day_xaml_scroll_new(&raw mut content, c_int::from(p.horizontal));
                    SCROLL_STATE.with(|m| m.borrow_mut().insert(sv as usize, content));
                    configure_scroll(sv, id, &p);
                    WinHandle(sv)
                }
                Some(Builtin::Canvas) => {
                    #[cfg(feature = "winui")]
                    {
                        // Win2D paints; a persistent control owns focus and pointer input.
                        let h =
                            ffi::day_xaml_canvas_new(id.0, on_key_handled, on_text_handled, on_key);
                        ffi::day_xaml_enable_focus(h, id.0, on_focus);
                        CANVASES.with(|c| c.borrow_mut().insert(h as usize));
                        WinHandle(h)
                    }
                    #[cfg(not(feature = "winui"))]
                    {
                        placeholder_handle(kind)
                    }
                }
                Some(Builtin::Nav) => {
                    let Some(p) = props_of::<NavProps>(kind, "xaml", props) else {
                        return placeholder_handle(kind);
                    };
                    // Both presentations are a native NavigationView: a sidebar+header nav host
                    // (split) or a push/pop stack with a back button (docs/navigation.md).
                    // Only a real push/pop stack stacks. `Tabs` and `Rail` are this same
                    // NavigationView wearing a different pane (`rows_are_chrome`), and their pages
                    // are RESIDENT: `Select` switches which one shows. Folding them in with Stack
                    // — which `!is_split()` does — sent every insert through `stack_sync`, whose
                    // answer is "show the last page added", so a tab set opened on its final tab.
                    let is_stack =
                        matches!(p.presentation, day_spec::props::NavPresentation::Stack);
                    let mut content: *mut c_void = std::ptr::null_mut();
                    // Where the rows are the CHROME the same NavigationView wears a different
                    // pane: `Top` is WinUI's tab bar and `LeftCompact` a real icon rail, so a
                    // rail lands on a rail here rather than rounding to a sidebar the way it must
                    // on macOS (docs/navigation.md). Pages stay resident and `Select` switches
                    // them, exactly as the tab presentation does everywhere else.
                    let pane_mode = match p.presentation {
                        day_spec::props::NavPresentation::Tabs => 2,
                        day_spec::props::NavPresentation::Rail => 3,
                        // Split and Stack keep the NavigationView's own pane display mode, which
                        // is what `is_stack` above already configured.
                        _ => -1,
                    };
                    let nav = ffi::day_xaml_nav_new(
                        id.0,
                        nav_selection,
                        nav_region_size,
                        nav_back,
                        &raw mut content,
                        c_int::from(is_stack),
                        c_int::from(day_core::layout_direction() == day_spec::LayoutDirection::Rtl),
                        c_int::from(p.documents.is_some()),
                        c_int::from(p.documents.as_ref().is_some_and(|d| d.can_add)),
                        cstr(p.documents.as_ref().map_or("", |d| d.new_label.as_str())).as_ptr(),
                        document_event,
                    );
                    if pane_mode >= 0 {
                        ffi::day_xaml_nav_set_pane_mode(nav, pane_mode);
                    }
                    NAV_STATE.with(|m| {
                        m.borrow_mut().insert(
                            nav as usize,
                            NavState::Split(SplitNav {
                                node: id.0,
                                nav_view: nav,
                                content_host: content,
                                menu_node: 0,
                                sidebar_page: None,
                                detail_pages: Vec::new(),
                                root_title: if is_stack {
                                    p.title.clone()
                                } else {
                                    String::new()
                                },
                                is_stack,
                                resident: p.presentation.rows_are_chrome(),
                                selected: 0,
                            }),
                        )
                    });
                    NAV_HOST_BY_ID.with(|m| m.borrow_mut().insert(id.0, nav));
                    if !is_stack {
                        // The next NAV_MENU (built into the sidebar page) feeds this pane's items.
                        PENDING_SPLIT_NAV.with(|c| c.set(nav));
                    }
                    WinHandle(nav)
                }
                Some(Builtin::NavPage) => {
                    let page = ffi::day_xaml_container_new();
                    NAV_PAGE_IDS.with(|m| m.borrow_mut().insert(page as usize, id));
                    WinHandle(page)
                }
                Some(Builtin::Inspector) => {
                    let (visible, width, leading) =
                        props
                            .downcast_ref::<InspectorProps>()
                            .map_or((false, 280.0, false), |p| {
                                (
                                    p.visible,
                                    p.width,
                                    p.edge == day_spec::props::PaneEdge::Leading,
                                )
                            });
                    let mut content: *mut c_void = std::ptr::null_mut();
                    let mut panel: *mut c_void = std::ptr::null_mut();
                    let sv = ffi::day_xaml_inspector_new(
                        id.0,
                        width,
                        c_int::from(visible),
                        c_int::from(leading),
                        inspector_region_size,
                        &raw mut content,
                        &raw mut panel,
                    );
                    INSPECTOR_STATE.with(|m| {
                        m.borrow_mut().insert(
                            sv as usize,
                            XamlInspector {
                                content_host: content,
                                panel_host: panel,
                                node: id.0,
                            },
                        )
                    });
                    INSPECTOR_PANES_BY_HOST
                        .with(|m| m.borrow_mut().insert(id.0, InspectorPaneNodes::default()));
                    WinHandle(sv)
                }
                Some(Builtin::InspectorPane) => {
                    let pane = ffi::day_xaml_container_new();
                    let panel = props
                        .downcast_ref::<InspectorPaneProps>()
                        .is_some_and(|p| p.panel);
                    INSPECTOR_PANE_IDS.with(|m| m.borrow_mut().insert(pane as usize, (id, panel)));
                    WinHandle(pane)
                }
                // Emulated fullscreen cover (docs/cover.md): parked hidden; Present re-homes
                // it onto the window's content Canvas, appended last (= topmost), at the
                // content size.
                Some(Builtin::Cover) => {
                    let cover = ffi::day_xaml_container_new();
                    ffi::day_xaml_set_visible(cover, 0);
                    COVER_IDS.with(|m| m.borrow_mut().insert(cover as usize, id));
                    let p = props_of::<CoverProps>(kind, "xaml", props);
                    if p.is_some_and(|p| p.half) {
                        COVER_HALF.with(|s| s.borrow_mut().insert(cover as usize));
                    }
                    if p.is_some_and(|p| (p.sheet || p.large) && !p.half) {
                        ffi::day_xaml_cover_escape(cover, id.0, on_cover_escape);
                    }
                    WinHandle(cover)
                }
                Some(Builtin::NavMenu) => {
                    let Some(p) = props_of::<NavMenuProps>(kind, "xaml", props) else {
                        return placeholder_handle(kind);
                    };
                    let pending = PENDING_SPLIT_NAV.with(std::cell::Cell::get);
                    if pending.is_null() {
                        // Standalone ListView (non-split fallback).
                        let w = ffi::day_xaml_navlist_new(id.0, nav_menu_changed);
                        ffi::day_xaml_navlist_set_items(
                            w,
                            cstr(&p.items.join("\n")).as_ptr(),
                            cstr(&join_sections(&p.sections)).as_ptr(),
                        );
                        ffi::day_xaml_navlist_set_selected(
                            w,
                            p.selected.map_or(-1, |i| i as c_int),
                        );
                        let headings = p.sections.iter().filter(|s| s.is_some()).count();
                        NAV_MENU_ROWS
                            .with(|m| m.borrow_mut().insert(w as usize, (p.items.len(), headings)));
                        WinHandle(w)
                    } else {
                        // Split nav: the destinations become the NavigationView's own MenuItems, so
                        // the menu node is just an invisible placeholder inside the sidebar page.
                        let icons_joined = p
                            .icons
                            .iter()
                            .map(|ic| ic.as_deref().map_or_default(icon_file_name))
                            .collect::<Vec<_>>()
                            .join("\n");
                        // The trailing status glyph rides the same three channels the leading
                        // icon does: staged file name, vector geometry, tint.
                        let badge_icons_joined = p
                            .badge_icons
                            .iter()
                            .map(|ic| ic.as_deref().map_or_default(icon_file_name))
                            .collect::<Vec<_>>()
                            .join("\n");
                        ffi::day_xaml_document_items(
                            pending,
                            cstr(&p.items.join("\u{1f}")).as_ptr(),
                            cstr(&p.document_keys.join("\u{1f}")).as_ptr(),
                        );
                        ffi::day_xaml_nav_set_items(
                            pending,
                            cstr(&p.items.join("\n")).as_ptr(),
                            cstr(&icons_joined).as_ptr(),
                            cstr(&join_geoms(&p.icons)).as_ptr(),
                            cstr(&join_tints(&p.tints)).as_ptr(),
                            cstr(&badge_icons_joined).as_ptr(),
                            cstr(&join_geoms(&p.badge_icons)).as_ptr(),
                            cstr(&join_tints(&p.badge_tints)).as_ptr(),
                            cstr(&join_sections(&p.sections)).as_ptr(),
                        );
                        ffi::day_xaml_nav_set_selected(
                            pending,
                            p.selected.map_or(-1, |i| i as c_int),
                        );
                        NAV_STATE.with(|m| {
                            if let Some(NavState::Split(s)) =
                                m.borrow_mut().get_mut(&(pending as usize))
                            {
                                s.menu_node = id.0;
                                s.selected = p.selected.unwrap_or(0);
                            }
                        });
                        // Pages realized before their menu (order is the tree's, not ours) are
                        // still showing whichever came last.
                        select_sync(pending);
                        PENDING_SPLIT_NAV.with(|c| c.set(std::ptr::null_mut()));
                        let placeholder = ffi::day_xaml_container_new();
                        NAV_MENU_HOST
                            .with(|m| m.borrow_mut().insert(placeholder as usize, pending));
                        WinHandle(placeholder)
                    }
                }
                Some(Builtin::Label) => {
                    let Some(p) = props_of::<LabelProps>(kind, "xaml", props) else {
                        return placeholder_handle(kind);
                    };
                    let h = ffi::day_xaml_label_new(cstr(&p.text).as_ptr(), c_int::from(p.wraps));
                    let (pt, weight, italic, tabular) = font_params(p.font);
                    ffi::day_xaml_label_set_font(h, pt, weight, italic, tabular);
                    apply_custom_family(h, p.font);
                    apply_label_features(h, p.font);
                    // Realize-only, as on Qt: `LabelPatch` carries no `Align`, so a label whose
                    // alignment changes is rebuilt rather than patched.
                    ffi::day_xaml_label_set_align(h, label_align_code(p.align));
                    LABEL_ALIGN.with(|m| m.borrow_mut().insert(h as usize, p.align));
                    if p.reports_selection {
                        LABEL_TEXT.with(|m| m.borrow_mut().insert(id.0, p.text.clone()));
                        ffi::day_xaml_label_report_selection(h, id.0, on_label_selection);
                    }
                    if p.role == day_spec::props::TextRole::Secondary {
                        ffi::day_xaml_label_set_secondary(h);
                    }
                    if let Some(c) = p.color {
                        paint_label_color(h, c);
                    }
                    LABEL_NODE.with(|m| m.borrow_mut().insert(h as usize, id.0));
                    if !p.runs.is_empty() {
                        set_label_runs(h, id.0, &p.text, &p.runs);
                    }
                    apply_paragraph(h, p.wraps, &p.paragraph(), &p.text, p.runs.is_empty());
                    WinHandle(h)
                }
                Some(Builtin::Button) => {
                    let Some(p) = props_of::<ButtonProps>(kind, "xaml", props) else {
                        return placeholder_handle(kind);
                    };
                    let h = ffi::day_xaml_button_new(cstr(&p.title).as_ptr(), id.0, on_press);
                    if p.custom_content {
                        // The artwork supplies all press feedback, including while held.
                        ffi::day_xaml_button_set_style(h, 5, 0, 0);
                    } else {
                        apply_button_style(h, p.style);
                    }
                    if p.icon.is_some() {
                        apply_button_content(h, &p.title, p.icon.as_ref(), p.icon_only);
                    }
                    ffi::day_xaml_enable_focus(h, id.0, on_focus);
                    ffi::day_xaml_set_enabled(h, c_int::from(p.enabled));
                    ffi::day_xaml_button_set_selected(h, c_int::from(p.selected));
                    WinHandle(h)
                }
                Some(Builtin::Toggle) => {
                    let Some(p) = props_of::<ToggleProps>(kind, "xaml", props) else {
                        return placeholder_handle(kind);
                    };
                    let h = match p.style {
                        day_spec::props::ToggleStyle::Switch => {
                            ffi::day_xaml_toggle_new(c_int::from(p.on), id.0, on_toggle)
                        }
                        day_spec::props::ToggleStyle::Checkbox => {
                            ffi::day_xaml_checkbox_new(c_int::from(p.on), id.0, on_toggle)
                        }
                    };
                    ffi::day_xaml_enable_focus(h, id.0, on_focus);
                    ffi::day_xaml_set_enabled(h, c_int::from(p.enabled));
                    WinHandle(h)
                }
                Some(Builtin::Slider) => {
                    let Some(p) = props_of::<SliderProps>(kind, "xaml", props) else {
                        return placeholder_handle(kind);
                    };
                    // Default to a fine 1/1000-of-range step (matching the GTK backend) when the app
                    // leaves it unset, so the slider stays effectively continuous.
                    let step = p.step.unwrap_or((p.max - p.min) / 1000.0).max(1e-9);
                    let h = ffi::day_xaml_slider_new(p.value, p.min, p.max, step, id.0, on_slider);
                    ffi::day_xaml_enable_focus(h, id.0, on_focus);
                    ffi::day_xaml_set_enabled(h, c_int::from(p.enabled));
                    WinHandle(h)
                }
                Some(Builtin::Picker) => picker::realize_any(self, props, id),
                Some(Builtin::TextArea) => textarea::realize_any(self, props, id),
                Some(Builtin::TextField) => {
                    let Some(p) = props_of::<TextFieldProps>(kind, "xaml", props) else {
                        return placeholder_handle(kind);
                    };
                    ffi::day_xaml_set_field_keys(on_field_key);
                    let h = ffi::day_xaml_textbox_new(
                        cstr(&p.text).as_ptr(),
                        cstr(&p.placeholder).as_ptr(),
                        id.0,
                        on_text,
                    );
                    ffi::day_xaml_enable_focus(h, id.0, on_focus);
                    ffi::day_xaml_set_enabled(h, c_int::from(p.enabled));
                    if p.plain {
                        ffi::day_xaml_textbox_set_plain(h);
                    }
                    let align = label_align_code(p.align.single_line());
                    if align != 0 {
                        ffi::day_xaml_label_set_align(h, align);
                    }
                    TEXT_FIELD_NODE.with(|m| m.borrow_mut().insert(h as usize, id.0));
                    WinHandle(h)
                }
                Some(Builtin::Divider) => {
                    let vertical = day_spec::props_of::<DividerProps>(kind, "xaml", props)
                        .is_some_and(|p| p.vertical);
                    WinHandle(ffi::day_xaml_divider_new(c_int::from(vertical)))
                }
                Some(Builtin::List) => {
                    let Some(p) = props_of::<ListProps>(kind, "xaml", props) else {
                        return placeholder_handle(kind);
                    };
                    attach_custom_sidebar();
                    WinHandle(list::new(id, p))
                }
                Some(Builtin::Progress) => {
                    let Some(p) = props_of::<ProgressProps>(kind, "xaml", props) else {
                        return placeholder_handle(kind);
                    };
                    if p.value.is_none() {
                        return crate::controls::spinner::make(self, p, id);
                    }
                    match p.value {
                        Some(v) => WinHandle(ffi::day_xaml_progress_new(1, progress_ticks(v))),
                        None => WinHandle(ffi::day_xaml_progress_new(0, 0)),
                    }
                }
                Some(Builtin::Image) => {
                    let Some(p) = props_of::<ImageProps>(kind, "xaml", props) else {
                        return placeholder_handle(kind);
                    };
                    // Scaling: 0=fit, 1=fill (crop), 2=stretch.
                    let mode = match p.content_mode {
                        ContentMode::Fit => 0,
                        ContentMode::Fill => 1,
                        ContentMode::Stretch => 2,
                    };
                    // A `vector(…)` glyph draws as real geometry (docs/vectors.md) — vector at
                    // any size, and its tint composed as a brush at realize time. Tried first,
                    // tinted or not; `vector_geometry` is None for a raster `image(…)` name and
                    // for art the CLI could not convert, which is what falls through below.
                    // Bytes and shared decodes arrive through `decode_image` (docs/images.md);
                    // this arm is the staged-asset path, unchanged.
                    let named = match &p.source {
                        day_spec::ImageSource::Named(name) => name.clone(),
                        _ => String::new(),
                    };
                    // Bytes and shared decodes (docs/images.md) never resolve to a staged file:
                    // the shim builds a `BitmapImage` over the buffer instead, so an `image()`
                    // piece can show a download or a pasted PNG with no resource behind it. The
                    // vector/raster resolution below is NAMED-only, so it stays inside that arm
                    // rather than running for sources that have no name to resolve.
                    match &p.source {
                        // A raster takes its tint after it exists (docs/images.md "Tinting"):
                        // the shim recolors the pixels it holds, as it does for a later patch.
                        day_spec::ImageSource::Bytes(bytes) => {
                            let h = ffi::day_xaml_image_bytes_new(
                                bytes.as_ptr(),
                                bytes.len() as c_int,
                                mode,
                            );
                            if let Some(tint) = p.tint {
                                ffi::day_xaml_image_set_tint(h, argb(tint), 1);
                            }
                            WinHandle(h)
                        }
                        day_spec::ImageSource::Decoded(id) => {
                            let h = ffi::day_xaml_image_bitmap_new(id.0, mode);
                            if let Some(tint) = p.tint {
                                ffi::day_xaml_image_set_tint(h, argb(tint), 1);
                            }
                            WinHandle(h)
                        }
                        day_spec::ImageSource::Named(_) => {
                            // The shim's tint mode: 0 draws the art as authored, 1 composes
                            // `argb`, 2 is a template glyph in the theme foreground
                            // (docs/vectors.md "Template"), which follows a theme switch.
                            let tinted = match p.tint {
                                Some(_) if p.template => 3,
                                Some(_) => 1,
                                None if p.template => 2,
                                None => 0,
                            };
                            let geometry = vector_geometry(&named).and_then(|spec| {
                                let h = ffi::day_xaml_vector_new(
                                    cstr(&spec).as_ptr(),
                                    mode,
                                    p.tint.map_or(0, argb),
                                    tinted,
                                );
                                (!h.is_null()).then_some(h)
                            });
                            // A tinted raster that is not a template: the image itself,
                            // recolored by the shim, so it keeps its content mode. WinUI
                            // only; system XAML has no Win2D to recolor with and falls
                            // through to the icon below.
                            let recolored = || {
                                let uri = image_uri(&named);
                                if tinted != 1 || uri.is_empty() || !cfg!(feature = "winui") {
                                    return None;
                                }
                                let h = ffi::day_xaml_image_new(cstr(&uri).as_ptr(), mode);
                                ffi::day_xaml_image_set_tint(h, p.tint.map_or(0, argb), 1);
                                Some(h)
                            };
                            // Raster fallbacks: a monochrome BitmapIcon still honors a tint (or
                            // the theme foreground), and a plain Image carries the art as
                            // authored.
                            let tinted = || {
                                if tinted == 0 {
                                    return None;
                                }
                                let file = icon_file_name(&named);
                                if file.is_empty() {
                                    return None;
                                }
                                let h = ffi::day_xaml_image_tinted_new(
                                    cstr(&file).as_ptr(),
                                    mode,
                                    p.tint.map_or(0, argb),
                                    tinted,
                                );
                                (!h.is_null()).then_some(h)
                            };
                            WinHandle(geometry.or_else(recolored).or_else(tinted).unwrap_or_else(
                                || ffi::day_xaml_image_new(cstr(&image_uri(&named)).as_ptr(), mode),
                            ))
                        }
                    }
                }
                Some(Builtin::Tree) => {
                    let Some(p) = props_of::<TreeProps>(kind, "xaml", props) else {
                        return placeholder_handle(kind);
                    };
                    attach_custom_sidebar();
                    WinHandle(tree::new(id, p))
                }
                // A recycled list cell is ADOPTED from the native list, never realized
                // through this path; anything else is an extension piece.
                Some(
                    Builtin::ListCell | Builtin::ListItem | Builtin::Split | Builtin::SplitPane,
                )
                | None => {
                    if let Some(make) = self.registry.get(kind).map(|r| r.make) {
                        return make(self, props, id);
                    }
                    warn_missing_renderer(kind);
                    placeholder_handle(kind)
                }
            };
            match Builtin::from_key(kind) {
                // Pass-through (docs/gestures.md): no pointer input until something that takes
                // it is attached.
                Some(Builtin::Image) => {
                    ffi::day_xaml_set_passive(handle.0);
                    if let Some(p) = props.downcast_ref::<day_spec::props::ImageProps>() {
                        keep_image_tint(handle.0, p.tint);
                    }
                }
                Some(Builtin::Divider) => ffi::day_xaml_set_passive(handle.0),
                _ => {}
            }
            ffi::day_xaml_on_control_loaded(handle.0, id.0, control_loaded);
            handle
        }
    }

    fn update(
        &mut self,
        h: &WinHandle,
        kind: PieceKind,
        patch: &dyn std::any::Any,
        anim: Option<&AnimSpec>,
    ) {
        if let Some(patch) = patch.downcast_ref::<TreePatch>() {
            tree::patch(h.0 as usize, patch);
            return;
        }
        // SAFETY: every arm passes this node's live handles, on the UI thread
        // (crate note "Unsafe calls").
        unsafe {
            match kind {
                kinds::IMAGE => {
                    if let Some(patch) = patch.downcast_ref::<day_spec::props::ImagePatch>() {
                        match patch {
                            day_spec::props::ImagePatch::Tint(tint) => {
                                ffi::day_xaml_image_set_tint(
                                    h.0,
                                    tint.map_or(0, argb),
                                    i32::from(tint.is_some()),
                                );
                                keep_image_tint(h.0, *tint);
                            }
                            day_spec::props::ImagePatch::Source(source) => match source {
                                day_spec::ImageSource::Named(name) => {
                                    if let Some(spec) = vector_geometry(name) {
                                        ffi::day_xaml_image_set_vector(h.0, cstr(&spec).as_ptr());
                                    } else {
                                        ffi::day_xaml_image_set_uri(
                                            h.0,
                                            cstr(&image_uri(name)).as_ptr(),
                                        );
                                    }
                                }
                                day_spec::ImageSource::Bytes(b) => {
                                    ffi::day_xaml_image_set_bytes(
                                        h.0,
                                        b.as_ptr(),
                                        b.len() as c_int,
                                    );
                                }
                                day_spec::ImageSource::Decoded(id) => {
                                    ffi::day_xaml_image_set_bitmap(h.0, id.0);
                                }
                            },
                        }
                    }
                }
                kinds::CONTAINER => match patch.downcast_ref::<ContainerPatch>() {
                    Some(ContainerPatch::Fill(fill)) => patch_fill(h.0, fill.as_ref(), anim),
                    Some(ContainerPatch::Surface(p)) => patch_surface(h.0, p),
                    None => {}
                },
                kinds::LABEL => {
                    if let Some(p) = patch.downcast_ref::<LabelPatch>() {
                        match p {
                            LabelPatch::Paragraph(para) => {
                                // `wraps` is realize-time; the shim keeps it on the block.
                                let wraps = ffi::day_xaml_label_wraps(h.0) != 0;
                                let (text, plain) = label_text_of(h.0);
                                apply_paragraph(h.0, wraps, para, &text, plain);
                            }
                            LabelPatch::Text(t) => {
                                // Plain text replaces the runs, and their colors with them.
                                keep_inks(h.0, InkSlot::LabelRuns, false, |_, _| {});
                                ffi::day_xaml_label_set_text(h.0, cstr(t).as_ptr());
                                note_label_text(h.0, t);
                            }
                            LabelPatch::Font(f) => {
                                let (pt, weight, italic, tabular) = font_params(*f);
                                ffi::day_xaml_label_set_font(h.0, pt, weight, italic, tabular);
                                apply_custom_family(h.0, *f);
                                apply_label_features(h.0, *f);
                                // An elided string was cut for the old font.
                                let width = LABEL_ELIDE.with(|m| {
                                    m.borrow().get(&(h.0 as usize)).map_or(0.0, |e| e.width)
                                });
                                if width > 0.0 {
                                    elide_label(h.0, width);
                                }
                            }
                            LabelPatch::Runs(text, runs) => {
                                let node = LABEL_NODE
                                    .with(|m| m.borrow().get(&(h.0 as usize)).copied())
                                    .unwrap_or(0);
                                set_label_runs(h.0, node, text, runs);
                                note_label_text(h.0, text);
                            }
                            LabelPatch::Color(c) => {
                                paint_label_color(h.0, c.unwrap_or(day_spec::Ink::CLEAR));
                            }
                        }
                    }
                }
                kinds::BUTTON => {
                    if let Some(p) = patch.downcast_ref::<ButtonPatch>() {
                        match p {
                            ButtonPatch::Content(c) => {
                                apply_button_content(h.0, &c.title, c.icon.as_ref(), c.icon_only);
                            }
                            ButtonPatch::Title(t) => {
                                ffi::day_xaml_button_set_title(h.0, cstr(t).as_ptr());
                            }
                            ButtonPatch::Enabled(e) => {
                                ffi::day_xaml_set_enabled(h.0, c_int::from(*e));
                            }
                            ButtonPatch::Selected(on) => {
                                ffi::day_xaml_button_set_selected(h.0, c_int::from(*on));
                            }
                            ButtonPatch::Style(s) => apply_button_style(h.0, *s),
                        }
                    }
                }
                kinds::TOGGLE => {
                    if let Some(p) = patch.downcast_ref::<TogglePatch>() {
                        match p {
                            TogglePatch::On(on) => ffi::day_xaml_toggle_set(h.0, c_int::from(*on)),
                            TogglePatch::Enabled(e) => {
                                ffi::day_xaml_set_enabled(h.0, c_int::from(*e));
                            }
                        }
                    }
                }
                kinds::SLIDER => {
                    if let Some(p) = patch.downcast_ref::<SliderPatch>() {
                        match p {
                            SliderPatch::Value(v) => ffi::day_xaml_slider_set(h.0, *v),
                            SliderPatch::Enabled(e) => {
                                ffi::day_xaml_set_enabled(h.0, c_int::from(*e));
                            }
                        }
                    }
                }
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
                        ffi::day_xaml_progress_set(h.0, progress_ticks(*v));
                    }
                }
                kinds::LIST => {
                    if let Some(patch) = patch.downcast_ref::<ListPatch>() {
                        list::patch(h, patch);
                    }
                }
                kinds::SCROLL => {
                    // Zoom is WinUI's: system XAML builds no zooming scroll view.
                    #[cfg(feature = "winui")]
                    if let Some(day_spec::props::ScrollPatch::Zoom { scale, animated }) =
                        patch.downcast_ref::<day_spec::props::ScrollPatch>()
                    {
                        ffi::day_xaml_scroll_zoom(h.0, *scale, c_int::from(*animated));
                    }
                }
                kinds::NAV_MENU => {
                    // Split navs drive the NavigationView pane; a plain ListView otherwise.
                    let host = NAV_MENU_HOST.with(|m| m.borrow().get(&(h.0 as usize)).copied());
                    match patch.downcast_ref::<NavMenuPatch>() {
                        Some(NavMenuPatch::Selected(sel)) => {
                            let idx = sel.map_or(-1, |i| i as c_int);
                            match host {
                                Some(nav) => ffi::day_xaml_nav_set_selected(nav, idx),
                                None => ffi::day_xaml_navlist_set_selected(h.0, idx),
                            }
                        }
                        // The row set changed (a filtered sidebar, a data-driven list). Without
                        // this the pane kept its original rows for the life of the window, and
                        // NAV_MENU_ROWS — which `measure` sizes the list from — went stale.
                        // Text badges still have no NavigationView counterpart and are dropped
                        // here as at realize; the trailing status GLYPH does have one (it
                        // composes into the item's Content) and rides along below, as do the
                        // section titles (a NavigationViewItemHeader ahead of the group).
                        Some(NavMenuPatch::Items {
                            items,
                            icons,
                            tints,
                            badge_icons,
                            badge_tints,
                            sections,
                            selected,
                            document_keys,
                            ..
                        }) => {
                            let idx = selected.map_or(-1, |i| i as c_int);
                            let joined = cstr(&items.join("\n"));
                            let sections_joined = cstr(&join_sections(sections));
                            if let Some(nav) = host {
                                let icons_joined = icons
                                    .iter()
                                    .map(|ic| ic.as_deref().map_or_default(icon_file_name))
                                    .collect::<Vec<_>>()
                                    .join("\n");
                                ffi::day_xaml_document_items(
                                    nav,
                                    cstr(&items.join("\u{1f}")).as_ptr(),
                                    cstr(&document_keys.join("\u{1f}")).as_ptr(),
                                );
                                ffi::day_xaml_nav_set_items(
                                    nav,
                                    joined.as_ptr(),
                                    cstr(&icons_joined).as_ptr(),
                                    cstr(&join_geoms(icons)).as_ptr(),
                                    cstr(&join_tints(tints)).as_ptr(),
                                    cstr(
                                        &badge_icons
                                            .iter()
                                            .map(|ic| ic.as_deref().map_or_default(icon_file_name))
                                            .collect::<Vec<_>>()
                                            .join("\n"),
                                    )
                                    .as_ptr(),
                                    cstr(&join_geoms(badge_icons)).as_ptr(),
                                    cstr(&join_tints(badge_tints)).as_ptr(),
                                    sections_joined.as_ptr(),
                                );
                                ffi::day_xaml_nav_set_selected(nav, idx);
                            } else {
                                ffi::day_xaml_navlist_set_items(
                                    h.0,
                                    joined.as_ptr(),
                                    sections_joined.as_ptr(),
                                );
                                ffi::day_xaml_navlist_set_selected(h.0, idx);
                                let headings = sections.iter().filter(|s| s.is_some()).count();
                                NAV_MENU_ROWS.with(|m| {
                                    m.borrow_mut().insert(h.0 as usize, (items.len(), headings))
                                });
                            }
                        }
                        Some(NavMenuPatch::IconProgress(_) | NavMenuPatch::BadgeSpinner(_))
                        | None => {}
                    }
                }
                // Split navs show the current destination in the NavigationView Header (the whole
                // point of the Settings-like presentation); Pushed/Title carry that title. Two-pane
                // navs need no native work — NavLayout re-places the pages.
                // Emulated cover (docs/cover.md): present = re-home onto the content Canvas
                // (appended last = topmost) with an opaque theme-background surface; dismiss =
                // hide + report `CoverHidden` at once. No interactive dismissal here.
                kinds::COVER => {
                    if let Some(p) = patch.downcast_ref::<CoverPatch>() {
                        let node = COVER_IDS
                            .with(|m| m.borrow().get(&(h.0 as usize)).copied())
                            .unwrap_or(day_spec::WINDOW_NODE);
                        match p {
                            CoverPatch::Present { background, .. } => {
                                // The cover takes every press over the content beneath it.
                                ffi::day_xaml_hit_on(h.0);
                                // Its ground follows the appearance: an ink, or the page
                                // background of the scheme in force.
                                match *background {
                                    Some(bg) => paint_inks(
                                        h.0,
                                        InkSlot::Surface,
                                        bg.is_dynamic(),
                                        // A live cover handle, on the UI thread.
                                        move |h, palette| {
                                            ffi::day_xaml_container_set_bg(
                                                h,
                                                ink_argb(bg, palette),
                                            );
                                        },
                                    ),
                                    None => paint_inks(h.0, InkSlot::Surface, true, |h, _| {
                                        ffi::day_xaml_cover_ground(h);
                                    }),
                                }
                                // The ROOT canvas, not the content one: a cover parented to the
                                // content canvas is bounded by the page area, leaving the menu
                                // bar, toolbar and nav pane on show and still clickable — so the
                                // "fullscreen" cover covered neither the chrome nor the user's
                                // ability to navigate out from under it.
                                let root = ffi::day_xaml_window_chrome_root(self.window);
                                // Reparent, not add: the cover is realized under its day parent
                                // in the content canvas, and XAML refuses a second logical parent
                                // (the throw is swallowed), so an `add_child` here moved nothing.
                                ffi::day_xaml_reparent(root, h.0);
                                let (y, size) = cover_frame(h.0, cover_extent(self.window));
                                ffi::day_xaml_set_geometry(
                                    h.0,
                                    0,
                                    y.round() as c_int,
                                    size.width.round() as c_int,
                                    size.height.round() as c_int,
                                );
                                ffi::day_xaml_set_visible(h.0, 1);
                                COVERS.with(|c| c.borrow_mut().push((h.0, node)));
                                emit(node, Event::FrameChanged(size));
                            }
                            CoverPatch::DismissDisabled(_) => {}
                            CoverPatch::Dismiss => {
                                ffi::day_xaml_set_visible(h.0, 0);
                                COVERS.with(|c| c.borrow_mut().retain(|(w, _)| *w != h.0));
                                emit(node, Event::CoverHidden);
                            }
                        }
                    }
                }
                kinds::INSPECTOR => {
                    if let Some(InspectorPatch::Visible(v)) = patch.downcast_ref::<InspectorPatch>()
                    {
                        ffi::day_xaml_inspector_set_open(h.0, c_int::from(*v));
                    }
                }
                kinds::NAV => {
                    if let Some(p) = patch.downcast_ref::<day_spec::props::DocumentTabsPatch>() {
                        ffi::day_xaml_document_chrome(h.0, c_int::from(p.native));
                        return;
                    }
                    if let Some(np) = patch.downcast_ref::<NavPatch>() {
                        #[expect(
                            clippy::match_same_arms,
                            reason = "each variant that sets no title keeps its own explanation"
                        )]
                        let title = match np {
                            NavPatch::Pushed { title, .. } => Some(title.as_str()),
                            NavPatch::Title(t) => Some(t.as_str()),
                            // The pop's header restore happens in stack_sync (after the page
                            // leaves detail_pages), where the new top's title is known.
                            NavPatch::Popped => None,
                            // NavigationView BackRequested already routes back through Day
                            // (never a native auto-pop), so nothing to suppress here.
                            NavPatch::GuardTop(_) => None,
                            NavPatch::Reorder(order) => {
                                NAV_STATE.with(|m| {
                                    if let Some(NavState::Split(st)) =
                                        m.borrow_mut().get_mut(&(h.0 as usize))
                                    {
                                        let old = st.detail_pages.clone();
                                        st.detail_pages = order
                                            .iter()
                                            .filter_map(|i| old.get(*i).cloned())
                                            .collect();
                                    }
                                });
                                None
                            }
                            // Unreachable: this backend answers `Cap::NavRepresent =
                            // Unsupported`, so the pieces layer never sends it. A NavigationView
                            // owns its own PaneDisplayMode, so re-presenting here means driving
                            // that rather than re-homing pages (docs/size-classes.md).
                            NavPatch::Presentation(_) => None,
                            // The resident-page switch (docs/navigation.md): show that
                            // destination and hide its siblings — the same visibility pass
                            // `stack_sync` makes, driven by the app's selection rather than depth.
                            // No header change: a tab bar names the destination itself.
                            NavPatch::Select(i) => {
                                // Recorded, not just applied: pages inserted later (a data-driven
                                // tab set growing) have to land on the same answer.
                                NAV_STATE.with(|m| {
                                    if let Some(NavState::Split(st)) =
                                        m.borrow_mut().get_mut(&(h.0 as usize))
                                    {
                                        st.selected = *i;
                                    }
                                });
                                select_sync(h.0);
                                None
                            }
                            // Never arrive: this backend answers `Cap::NavContentList`
                            // Unsupported, so the pieces layer composes the pane itself
                            // (docs/navigation.md) — the qt twin's arm.
                            // `Cap::NavDrawer` is unsupported here, so the pieces layer never sends the
                            // last three.
                            NavPatch::ListVisible(_)
                            | NavPatch::ListInStack(_)
                            | NavPatch::SectionBack(_)
                            | NavPatch::SidebarYields(_)
                            | NavPatch::TitleMode(_)
                            | NavPatch::RowActivated => None,
                        };
                        if let Some(title) = title {
                            let nav = NAV_STATE.with(|m| {
                                let mut m = m.borrow_mut();
                                match m.get_mut(&(h.0 as usize)) {
                                    Some(NavState::Split(s)) => {
                                        // Record on the top entry so a later pop can restore it.
                                        if let Some(top) = s.detail_pages.last_mut() {
                                            top.2 = title.to_string();
                                        }
                                        Some(s.nav_view)
                                    }
                                    _ => None,
                                }
                            });
                            if let Some(nav) = nav {
                                ffi::day_xaml_nav_set_header(nav, cstr(title).as_ptr());
                            }
                        }
                    }
                }
                kinds::PICKER => picker::update_any(self, h, patch),
                kinds::TEXT_AREA => textarea::update_any(self, h, patch),
                kinds::TEXT_FIELD => {
                    if let Some(p) = patch.downcast_ref::<TextFieldPatch>() {
                        match p {
                            TextFieldPatch::Text { text, from_native } => {
                                if !*from_native {
                                    let node = TEXT_FIELD_NODE
                                        .with(|m| m.borrow().get(&(h.0 as usize)).copied());
                                    if let Some(node) = node {
                                        TEXT_FIELD_ECHO
                                            .with(|m| m.borrow_mut().insert(node, text.clone()));
                                    }
                                    ffi::day_xaml_textbox_set_text(h.0, cstr(text).as_ptr());
                                }
                            }
                            TextFieldPatch::Placeholder(t) => {
                                ffi::day_xaml_textbox_set_placeholder(h.0, cstr(t).as_ptr());
                            }
                            // Only a toolkit answering `Cap::FieldLabel` draws a field's own label.
                            TextFieldPatch::Label(_) => {}
                            TextFieldPatch::Enabled(e) => {
                                ffi::day_xaml_set_enabled(h.0, c_int::from(*e));
                            }
                            TextFieldPatch::Select(sel) => {
                                let at = |n: usize| n.min(c_int::MAX as usize) as c_int;
                                ffi::day_xaml_textbox_select(h.0, at(sel.start), at(sel.end));
                            }
                        }
                    }
                }
                _ => {
                    if let Some(update) = self.registry.get(kind).map(|r| r.update) {
                        update(self, h, patch);
                    }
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
    fn release(&mut self, h: WinHandle) {
        tree::release(h.0 as usize);
        // A drag region's element is held by the shim's hit test; let it go with the node.
        if DRAG_REGIONS.with(|d| d.borrow_mut().remove(&(h.0 as usize))) {
            // SAFETY: live shim handles on the UI thread (crate note "Unsafe calls").
            unsafe { ffi::day_xaml_set_drag_region(h.0, 0) };
        }
        // A released window content = that window is gone (docs/windows.md teardown): Now
        // destroy the whole secondary window, never before (child releases come first).
        self.secondary.retain(|w| {
            if w.content == h.0 {
                // SAFETY: `w.win` is this window's live token, destroyed once here, after its
                // content's children.
                unsafe { ffi::day_xaml_window_destroy2(w.win) };
                false
            } else {
                true
            }
        });
        // The PRIMARY window's root, released the same way now that it is an ordinary window
        // (docs/windows.md close policy). day-core has finished with its content, so the host
        // can go — and if that was the last primary, `quit_app` follows right behind.
        if !self.primary_root.is_null() && self.primary_root == h.0 {
            self.primary_root = std::ptr::null_mut();
            // SAFETY: the primary host is destroyed once: `primary_root` is cleared just above (UI
            // thread).
            unsafe { ffi::day_xaml_destroy_primary() };
        }
        let key = h.0 as usize;
        BUTTON_MENUS.with(|m| m.borrow_mut().retain(|_, (button, _)| *button != key));
        if let Some(node) = LABEL_NODE.with(|m| m.borrow_mut().remove(&key)) {
            LABEL_TEXT.with(|m| m.borrow_mut().remove(&node));
        }
        LABEL_ELIDE.with(|m| m.borrow_mut().remove(&key));
        LABEL_ALIGN.with(|m| m.borrow_mut().remove(&key));
        LABEL_RUNS.with(|m| m.borrow_mut().remove(&key));
        INKS.with(|m| m.borrow_mut().retain(|(view, _), _| *view != key));
        SURFACES.with(|m| m.borrow_mut().remove(&key));
        if let Some(node) = TEXT_FIELD_NODE.with(|m| m.borrow_mut().remove(&key)) {
            TEXT_FIELD_ECHO.with(|m| m.borrow_mut().remove(&node));
        }
        NAV_MENU_ROWS.with(|m| m.borrow_mut().remove(&key));
        NAV_PAGE_IDS.with(|m| m.borrow_mut().remove(&key));
        // A disposed inspector host drops its state AND its by-node-id pane map, so a recycled
        // address (or node id) can't inherit the dead split's panes.
        if let Some(insp) = INSPECTOR_STATE.with(|m| m.borrow_mut().remove(&key)) {
            INSPECTOR_PANES_BY_HOST.with(|m| {
                m.borrow_mut().remove(&insp.node);
            });
        }
        INSPECTOR_PANE_IDS.with(|m| m.borrow_mut().remove(&key));
        NAV_MENU_HOST.with(|m| m.borrow_mut().remove(&key));
        SPLIT_SIDEBAR_PAGES.with(|m| m.borrow_mut().remove(&key));
        if let Some(NavState::Split(s)) = NAV_STATE.with(|m| m.borrow_mut().remove(&key)) {
            NAV_HOST_BY_ID.with(|m| m.borrow_mut().retain(|_, v| *v != s.nav_view));
            // SAFETY: `content_host` was boxed for this nav host alone and is deleted once, with
            // it.
            unsafe { ffi::day_xaml_delete(s.content_host) };
        }
        list::release(key);
        // The scroll host's content Canvas is boxed separately from the ScrollViewer handle.
        if let Some(content) = SCROLL_STATE.with(|m| m.borrow_mut().remove(&key)) {
            // SAFETY: the content Canvas was boxed for this scroll host alone and is deleted once,
            // with it.
            unsafe { ffi::day_xaml_delete(content) };
        }
        GESTURES.with(|g| g.borrow_mut().retain(|(ptr, _)| *ptr != key));
        CANVASES.with(|c| c.borrow_mut().remove(&key));
        // A cover torn down while presented (no Dismiss patch first) must leave the
        // presented set — `window_resized` writes through every entry's raw pointer, and a
        // stale one is a use-after-free once `day_xaml_delete` runs below.
        COVERS.with(|c| c.borrow_mut().retain(|(w, _)| *w != h.0));
        COVER_HALF.with(|s| s.borrow_mut().remove(&(h.0 as usize)));
        COVER_IDS.with(|m| {
            m.borrow_mut().remove(&key);
        });
        // One sweep drops this handle from every SideTable registered on this thread — the
        // textarea line bands today, and any table added later — so an element recycling the
        // freed address can't inherit the dead element's entries. (The explicit purges above
        // stay: they key by node id / value pairs, not this address.)
        day_spec::sidetable::sweep(key);
        // SAFETY: day-core releases `h` once, after its children; the maps above have dropped it.
        unsafe { ffi::day_xaml_delete(h.0) };
    }

    fn insert(&mut self, parent: &WinHandle, child: &WinHandle, index: usize) {
        // Nav host: for a nav host, page index 0 = sidebar (PaneHeader), the rest = detail. For a
        // stack, every page stacks in the content region.
        enum NavInsert {
            No,
            Done,
            /// A page landed in the content region: seed its frame. `nav_stack` also re-syncs the
            /// stack's top-page visibility + back button.
            Content {
                node: NodeId,
                host_id: u64,
                stack: bool,
                resident: bool,
            },
        }
        let nav = NAV_STATE.with(|m| {
            let mut m = m.borrow_mut();
            let Some(NavState::Split(s)) = m.get_mut(&(parent.0 as usize)) else {
                return NavInsert::No;
            };
            let node = NAV_PAGE_IDS
                .with(|ids| ids.borrow().get(&(child.0 as usize)).copied())
                .unwrap_or(NodeId(0));
            if !s.is_stack && index == 0 {
                // The sidebar page (day's logo/title header piece) → the NavigationView's
                // PaneHeader; clipped to a fixed height by set_frame.
                // SAFETY: live shim handles on the UI thread (crate note "Unsafe calls").
                unsafe { ffi::day_xaml_nav_set_pane_header(s.nav_view, child.0) };
                s.sidebar_page = Some((child.0, node));
                SPLIT_SIDEBAR_PAGES.with(|p| p.borrow_mut().insert(child.0 as usize));
                NavInsert::Done
            } else {
                // Detail / stack page → nv.Content (day positions it by absolute frame).
                // SAFETY: live shim handles on the UI thread (crate note "Unsafe calls").
                unsafe { ffi::day_xaml_add_child(s.content_host, child.0) };
                // A stack's first page is its root, titled by the stack itself.
                let title = if s.is_stack && s.detail_pages.is_empty() {
                    s.root_title.clone()
                } else {
                    String::new()
                };
                s.detail_pages.push((child.0, node, title));
                NavInsert::Content {
                    node,
                    host_id: s.node,
                    stack: s.is_stack,
                    resident: s.resident,
                }
            }
        });
        match nav {
            NavInsert::No => {}
            NavInsert::Done => return,
            NavInsert::Content {
                node,
                host_id,
                stack,
                resident,
            } => {
                // The NavigationView content region is already sized, and adding a child won't
                // refire its SizeChanged — so seed the new page with the current content bounds
                // (else NavLayout would fall back to the split size). Emitted outside the NAV_STATE
                // borrow (FrameChanged re-enters the tree).
                //
                // Posted to the next loop turn, not emitted here: the page is inserted while Day
                // is still building it, before its FrameChanged handler exists, so an event sent
                // now was dropped and the page kept NavLayout's fallback, the whole host height.
                // Under WinUI 3 that is wrong by the NavigationView's header (the page title band
                // above the content), so every newly opened page overhung the window by that
                // much, clipped at the bottom and short of its scroll extent until a resize
                // re-reported the size. (System XAML shows no header there, so the fallback
                // happened to be right.) Resolve by node ids when the post runs: the host can
                // be released before then, freeing content_host, or this page can be removed
                // while the host stays alive. Capturing the raw handle would use freed memory.
                let boxed: Box<dyn FnOnce() + Send> = Box::new(move || {
                    let Some(host) = nav_page_content_host(host_id, node) else {
                        return;
                    };
                    let (mut w, mut h) = (0.0, 0.0);
                    // SAFETY: live shim handles on the UI thread (crate note "Unsafe calls").
                    unsafe { ffi::day_xaml_widget_size(host, &raw mut w, &raw mut h) };
                    if w > 0.0 && h > 0.0 {
                        emit(node, Event::FrameChanged(Size::new(w, h)));
                    }
                });
                let data = Box::into_raw(Box::new(boxed)).cast::<c_void>();
                // SAFETY: `day_xaml_post` takes ownership of `data` and hands it to `run_posted`
                // once, on the UI thread; it locks, so any thread may call it.
                unsafe { ffi::day_xaml_post(run_posted, data) };
                if stack {
                    stack_sync(parent.0);
                } else if resident {
                    select_sync(parent.0);
                }
                return;
            }
        }
        // Inspector host: each pane's content lands in its side's Canvas, and the pane's node
        // id is recorded so region-size reports can reach it (docs/inspector.md).
        let inspected = INSPECTOR_STATE.with(|m| {
            let m = m.borrow();
            let state = m.get(&(parent.0 as usize))?;
            let (pane_id, panel) = INSPECTOR_PANE_IDS
                .with(|ids| ids.borrow().get(&(child.0 as usize)).copied())
                .unwrap_or((NodeId(0), index == 1));
            let host = if panel {
                state.panel_host
            } else {
                state.content_host
            };
            // SAFETY: live shim handles on the UI thread (crate note "Unsafe calls").
            unsafe { ffi::day_xaml_add_child(host, child.0) };
            INSPECTOR_PANES_BY_HOST.with(|p| {
                if let Some(nodes) = p.borrow_mut().get_mut(&state.node) {
                    if panel {
                        nodes.panel = Some(pane_id);
                    } else {
                        nodes.content = Some(pane_id);
                    }
                }
            });
            Some((host, pane_id))
        });
        if let Some((host, pane_id)) = inspected {
            // Seed the pane with the host's current bounds — adding a child does not refire
            // SizeChanged (the nav content-region rule above).
            let (mut w, mut h) = (0.0, 0.0);
            // SAFETY: live shim handles on the UI thread (crate note "Unsafe calls").
            unsafe { ffi::day_xaml_widget_size(host, &raw mut w, &raw mut h) };
            if w > 0.0 && h > 0.0 && pane_id.0 != 0 {
                emit(pane_id, Event::FrameChanged(Size::new(w, h)));
            }
            return;
        }
        // Scroll host: children live in the inner content Canvas, not the ScrollViewer itself.
        let target = SCROLL_STATE
            .with(|m| m.borrow().get(&(parent.0 as usize)).copied())
            .unwrap_or(parent.0);
        // SAFETY: live shim handles on the UI thread (crate note "Unsafe calls").
        unsafe { ffi::day_xaml_add_child(target, child.0) };
    }

    fn remove(&mut self, parent: &WinHandle, child: &WinHandle) {
        // Nav pages live in a pane / the NavigationView content — remove from wherever they landed.
        let removed = NAV_STATE.with(|m| {
            let mut m = m.borrow_mut();
            let Some(NavState::Split(s)) = m.get_mut(&(parent.0 as usize)) else {
                return None;
            };
            s.detail_pages.retain(|&(p, _, _)| p != child.0);
            SPLIT_SIDEBAR_PAGES.with(|p| p.borrow_mut().remove(&(child.0 as usize)));
            // SAFETY: live shim handles on the UI thread (crate note "Unsafe calls").
            unsafe { ffi::day_xaml_remove_child(s.content_host, child.0) };
            Some((s.is_stack, s.resident))
        });
        match removed {
            Some((true, _)) => {
                // A stack page popped: re-show the new top + refresh the back button.
                stack_sync(parent.0);
                return;
            }
            Some((false, true)) => {
                // A resident page went away (a data-driven tab set shrinking): the survivors have
                // shifted, so re-apply the selection rather than leave a hidden page on screen.
                select_sync(parent.0);
                return;
            }
            // A split nav's page was swapped out. Its successor is shown as it arrives, exactly
            // as before this pass existed — there is no resident set here to choose among.
            Some((false, false)) => return,
            None => {}
        }
        // Inspector pane content: remove from whichever side's Canvas it landed in.
        let inspected = INSPECTOR_STATE.with(|m| {
            m.borrow().get(&(parent.0 as usize)).map(|state| {
                let panel = INSPECTOR_PANE_IDS
                    .with(|ids| ids.borrow().get(&(child.0 as usize)).map(|(_, p)| *p))
                    .unwrap_or(false);
                if panel {
                    state.panel_host
                } else {
                    state.content_host
                }
            })
        });
        if let Some(host) = inspected {
            // SAFETY: live shim handles on the UI thread (crate note "Unsafe calls").
            unsafe { ffi::day_xaml_remove_child(host, child.0) };
            return;
        }
        let target = SCROLL_STATE
            .with(|m| m.borrow().get(&(parent.0 as usize)).copied())
            .unwrap_or(parent.0);
        // SAFETY: live shim handles on the UI thread (crate note "Unsafe calls").
        unsafe { ffi::day_xaml_remove_child(target, child.0) };
    }

    fn move_child(&mut self, _parent: &WinHandle, _child: &WinHandle, _to: usize) {
        // Absolute frames don't overlap: sibling z-order is irrelevant.
    }

    fn measure(&mut self, h: &WinHandle, kind: PieceKind, p: Proposal) -> Size {
        match kind {
            kinds::LABEL => {
                let nat = natural(h.0);
                match p.width {
                    Some(pw) if nat.width > pw => {
                        // Height-for-width: re-measure wrapped at the proposed width.
                        let mut w = 0.0;
                        let mut hh = 0.0;
                        // SAFETY: live shim handles on the UI thread (crate note "Unsafe calls").
                        unsafe { ffi::day_xaml_measure(h.0, pw, -1.0, &raw mut w, &raw mut hh) };
                        Size::new(pw.ceil(), hh.ceil())
                    }
                    _ => Size::new(nat.width.ceil(), nat.height.ceil()),
                }
            }
            // Buttons hug their text like every other toolkit: the generic arm would take a
            // COLUMN's cross-axis width proposal and stretch the button across the full span.
            kinds::BUTTON => {
                let nat = natural(h.0);
                Size::new(nat.width.ceil(), nat.height.ceil())
            }
            kinds::SLIDER => Size::new(p.width.unwrap_or(180.0), natural(h.0).height.max(24.0)),
            kinds::PICKER => picker::measure_any(self, h, p),
            kinds::TEXT_AREA => textarea::measure_any(self, h, p),
            kinds::TEXT_FIELD => Size::new(p.width.unwrap_or(180.0), natural(h.0).height.max(28.0)),
            kinds::DIVIDER => Size::new(p.width.unwrap_or(0.0), 1.0),
            // The list host fills whatever frame layout gives it; cells fill its width.
            kinds::LIST => Size::new(p.width.unwrap_or(0.0), p.height.unwrap_or(0.0)),
            kinds::NAV_MENU => {
                // Split navs render the menu as the NavigationView's own pane, so the day node is an
                // invisible placeholder that must take no layout space.
                if NAV_MENU_HOST.with(|m| m.borrow().contains_key(&(h.0 as usize))) {
                    return Size::new(0.0, 0.0);
                }
                let (rows, headings) = NAV_MENU_ROWS
                    .with(|m| m.borrow().get(&(h.0 as usize)).copied().unwrap_or((0, 0)));
                Size::new(
                    p.width.unwrap_or(220.0),
                    p.height
                        .unwrap_or(rows as f64 * 40.0 + headings as f64 * 32.0 + 8.0),
                )
            }
            kinds::PROGRESS => {
                // Determinate bar fills the proposed width; the indeterminate ring is square.
                let nat = natural(h.0);
                // SAFETY: live shim handles on the UI thread (crate note "Unsafe calls").
                if unsafe { ffi::day_xaml_progress_is_ring(h.0) } != 0 {
                    let side = nat.width.max(nat.height).max(20.0);
                    Size::new(side, side)
                } else {
                    Size::new(p.width.unwrap_or(nat.width.max(20.0)), nat.height.max(6.0))
                }
            }
            _ => {
                if let Some(measure) = self.registry.get(kind).and_then(|r| r.measure) {
                    return measure(self, h, p);
                }
                let nat = natural(h.0);
                Size::new(
                    p.width.unwrap_or(nat.width).ceil(),
                    p.height.unwrap_or(nat.height).ceil(),
                )
            }
        }
    }

    fn set_cursor(&mut self, h: &WinHandle, cursor: Cursor) {
        // The shim hooks PointerEntered/Exited on the element and the host window answers
        // WM_SETCURSOR with a Win32 `IDC_*` shape (docs/cursor.md). Grab, zoom, column/row
        // resize, copy, alias, cell, and vertical text take their nearest, so `Cap::Cursor`
        // answers Emulated.
        // SAFETY: live shim handles on the UI thread (crate note "Unsafe calls").
        unsafe { ffi::day_xaml_set_cursor(h.0, win_cursor_code(&cursor)) };
    }

    fn set_selectable(&mut self, h: &WinHandle, selectable: bool) -> Option<WinHandle> {
        // The shim try_as's to a TextBlock, so a non-label handle is a safe no-op (docs/text.md).
        // SAFETY: live shim handles on the UI thread (crate note "Unsafe calls").
        unsafe { ffi::day_xaml_label_set_selectable(h.0, c_int::from(selectable)) };
        None
    }

    /// XAML hides characters with a class of its own, so `secure` rebuilds the field: a `TextBox`
    /// becomes a `PasswordBox` and back, in the shim, which builds the replacement through the
    /// calls `realize` makes and hands it the old control's text, state, place and focus
    /// (docs/textfield.md). Everything else is a property of whichever class is live.
    fn set_input_traits(&mut self, h: &WinHandle, traits: &InputTraits) -> Option<WinHandle> {
        let key = h.0 as usize;
        let node = TEXT_FIELD_NODE.with(|m| m.borrow().get(&key).copied())?;
        // SAFETY: live shim handles on the UI thread (crate note "Unsafe calls").
        let swapped = unsafe {
            ffi::day_xaml_field_set_secure(h.0, c_int::from(traits.secure), node, on_text, on_focus)
        };
        let live = if swapped.is_null() { h.0 } else { swapped };
        // The shim declines the rebuild when the field hangs somewhere it cannot take the
        // replacement's place. A password left in a `TextBox` is worth saying out loud.
        // SAFETY: live shim handles on the UI thread (crate note "Unsafe calls").
        if traits.secure && unsafe { ffi::day_xaml_field_is_secure(live) } == 0 {
            log::error!(
                "day-toolkit-winui: a secure text field could not be rebuilt as a PasswordBox; its \
                 characters are showing"
            );
        }
        // The InputScope the touch keyboard lays itself out from, and whether the text is an
        // identifier, which is never spell-checked or predicted. A password or a one-time code
        // has no scope of its own on a `TextBox`; a secure field takes the PIN pad for the
        // numeric ones and is otherwise XAML's own password scope.
        let (scope, plain) = match traits.purpose {
            InputPurpose::Text => (0, false),
            InputPurpose::Name => (1, true),
            InputPurpose::Email => (2, true),
            InputPurpose::Url => (3, true),
            InputPurpose::Phone => (4, true),
            InputPurpose::Number | InputPurpose::Decimal => (5, false),
            InputPurpose::OneTimeCode => (5, true),
            InputPurpose::Username | InputPurpose::Password | InputPurpose::NewPassword => {
                (0, true)
            }
        };
        // No native length limit: `MaxLength` counts UTF-16 units where the bound counts
        // characters, so it would refuse text the bound allows. day-pieces holds the bound. The
        // action key's label has no counterpart on this keyboard.
        // SAFETY: live shim handles on the UI thread (crate note "Unsafe calls").
        unsafe {
            ffi::day_xaml_field_set_traits(
                live,
                c_int::from(traits.read_only),
                scope,
                c_int::from(plain),
            );
        };
        if swapped.is_null() {
            return None;
        }
        let new = WinHandle(swapped);
        // day-core adopts the replacement and drops the old handle without a `release`, so
        // everything keyed by the old pointer moves or goes here.
        TEXT_FIELD_NODE.with(|m| m.borrow_mut().insert(swapped as usize, node));
        let gestures: Vec<c_int> = GESTURES.with(|g| {
            g.borrow()
                .iter()
                .filter(|(ptr, _)| *ptr == key)
                .map(|(_, k)| *k)
                .collect()
        });
        for k in gestures {
            GESTURES.with(|g| g.borrow_mut().insert((swapped as usize, k)));
            // SAFETY: live shim handles on the UI thread (crate note "Unsafe calls").
            unsafe { ffi::day_xaml_enable_gesture(swapped, node, k, on_gesture) };
        }
        transfer::migrate(key, &new);
        // The replacement's template is not built yet, and its height is the template's.
        // SAFETY: live shim handles on the UI thread (crate note "Unsafe calls").
        unsafe { ffi::day_xaml_on_control_loaded(swapped, node, control_loaded) };
        self.release(*h);
        Some(new)
    }

    // Animatable visual channels (DESIGN.md §8.4): cheap per-node opacity + transform that don't
    // relayout. `anim = Some` hands the target to XAML's compositor as a Storyboard; `None` sets it
    // outright. Day never ticks these frames itself (§0.3).
    fn set_opacity(&mut self, h: &WinHandle, opacity: f64, anim: Option<&AnimSpec>) {
        let anim = XamlAnim::new(anim);
        // SAFETY: live shim handles on the UI thread (crate note "Unsafe calls").
        unsafe { ffi::day_xaml_set_opacity(h.0, opacity, XamlAnim::ptr(anim.as_ref())) };
    }

    fn set_transform(&mut self, h: &WinHandle, t: Transform, _size: Size, anim: Option<&AnimSpec>) {
        // A CompositeTransform about the element's center — the same anchor AppKit's layer and
        // Qt's painter transform use, so a rotated/scaled box matches across backends.
        let anim = XamlAnim::new(anim);
        // SAFETY: live shim handles on the UI thread (crate note "Unsafe calls").
        unsafe {
            ffi::day_xaml_set_transform(
                h.0,
                t.tx,
                t.ty,
                t.sx,
                t.sy,
                t.rotation.degrees(),
                XamlAnim::ptr(anim.as_ref()),
            );
        };
    }

    /// A `TextBlock` publishes `BaselineOffset`; every other control keeps its text inside a
    /// template that is not built until the control is in the visual tree, so the shim derives
    /// those from the control's font size and its own padding/border (docs/baseline.md). Hence
    /// `Emulated` — accurate for the Segoe faces XAML ships, not read off the platform.
    fn first_baseline(&mut self, h: &WinHandle, kind: PieceKind, size: Size) -> Option<f64> {
        if !day_spec::kind_has_baseline(kind) {
            return None;
        }
        // SAFETY: live shim handles on the UI thread (crate note "Unsafe calls").
        let b = unsafe { ffi::day_xaml_baseline(h.0, size.height) };
        (b >= 0.0).then_some(b)
    }

    fn set_frame(&mut self, h: &WinHandle, frame: Rect, anim: Option<&AnimSpec>) {
        // A split nav's sidebar page IS the NavigationView's PaneHeader: clip it to a fixed header
        // height (a Canvas has no desired size) so day's logo/title piece sits at the pane top; the
        // NavigationView owns everything below it. Width follows the frame day proposes.
        if SPLIT_SIDEBAR_PAGES.with(|m| m.borrow().contains(&(h.0 as usize))) {
            // SAFETY: live shim handles on the UI thread (crate note "Unsafe calls").
            unsafe {
                ffi::day_xaml_set_geometry(
                    h.0,
                    0,
                    0,
                    frame.size.width.round() as c_int,
                    NAV_PANE_HEADER_H,
                );
            };
            return;
        }
        if let Some(anim) = XamlAnim::new(anim) {
            // Position and size played from the frame shown now (docs/tween.md).
            // SAFETY: live shim handles on the UI thread (crate note "Unsafe calls").
            unsafe {
                ffi::day_xaml_set_geometry_animated(
                    h.0,
                    frame.origin.x.round(),
                    frame.origin.y.round(),
                    frame.size.width.round(),
                    frame.size.height.round(),
                    &raw const anim.raw,
                );
            }
        } else {
            // SAFETY: live shim handles on the UI thread (crate note "Unsafe calls").
            unsafe {
                ffi::day_xaml_set_geometry(
                    h.0,
                    frame.origin.x.round() as c_int,
                    frame.origin.y.round() as c_int,
                    frame.size.width.round() as c_int,
                    frame.size.height.round() as c_int,
                );
            };
        }
        // (Nav hosts are NavigationViews — they reflow their own regions, which report FrameChanged.)
        list::frame(h, frame);
        // A head- or middle-truncated label is cut again for its new width.
        let elided_at = LABEL_ELIDE.with(|m| m.borrow().get(&(h.0 as usize)).map(|e| e.width));
        if let Some(width) = elided_at
            && (width - frame.size.width).abs() > 0.25
        {
            elide_label(h.0, frame.size.width);
        }
    }

    // Scroll (docs §7.6): size the ScrollViewer's inner content Canvas to the content extent so it
    // clips + scrolls; the offset/scroll-to operate on the ScrollViewer handle directly.
    fn set_scroll_content(&mut self, h: &WinHandle, content: Size) {
        if let Some(c) = SCROLL_STATE.with(|m| m.borrow().get(&(h.0 as usize)).copied()) {
            // SAFETY: live shim handles on the UI thread (crate note "Unsafe calls").
            unsafe {
                ffi::day_xaml_scroll_set_content_size(
                    c,
                    content.width.round() as c_int,
                    content.height.round() as c_int,
                );
            };
        }
    }

    /// A WinUI `ListViewItem`: 12px horizontal padding and a 40px minimum height.
    fn list_row_metrics(&mut self, _h: &WinHandle) -> day_spec::RowMetrics {
        day_spec::RowMetrics {
            insets: day_spec::Insets {
                top: 0.0,
                leading: 12.0,
                bottom: 0.0,
                trailing: 12.0,
            },
            min_height: 40.0,
        }
    }

    fn scroll_to(&mut self, h: &WinHandle, target: Rect, animated: bool) {
        // SAFETY: live shim handles on the UI thread (crate note "Unsafe calls").
        unsafe {
            ffi::day_xaml_scroll_to_rect(
                h.0,
                target.origin.x,
                target.origin.y,
                target.size.width,
                target.size.height,
                c_int::from(animated),
            );
        };
    }

    fn scroll_offset(&mut self, h: &WinHandle) -> Point {
        let (mut x, mut y) = (0.0_f64, 0.0_f64);
        // SAFETY: live shim handles on the UI thread (crate note "Unsafe calls").
        unsafe { ffi::day_xaml_scroll_offset(h.0, &raw mut x, &raw mut y) };
        Point::new(x, y)
    }

    fn enable_gesture(&mut self, h: &WinHandle, node: NodeId, kind: day_spec::GestureKind) {
        let k = match kind {
            // DoubleTapped, with the single tap held for the double-click time while both are
            // enabled; the pointer down observed with handledEventsToo; every contact by pointer
            // id (docs/gestures.md).
            day_spec::GestureKind::DoubleTap => 8,
            day_spec::GestureKind::Press => 9,
            day_spec::GestureKind::Touches => 10,
            day_spec::GestureKind::Tap => 0,
            day_spec::GestureKind::LongPress => 1,
            day_spec::GestureKind::Drag => 2,
            day_spec::GestureKind::Hover => 3,
            // A scale manipulation plus ctrl+wheel, and wheel ticks: every tick over a canvas,
            // sideways ones over any other container (docs/canvas.md "Zoom and pan").
            day_spec::GestureKind::Pinch => 4,
            // The same manipulation's rotation, so it runs alongside the pinch and the drag.
            day_spec::GestureKind::Rotate => 7,
            day_spec::GestureKind::Pan => {
                if CANVASES.with(|c| c.borrow().contains(&(h.0 as usize))) {
                    5
                } else {
                    6
                }
            }
        };
        // Idempotent per (handle, kind) — day-core may re-enable on rebuild.
        if !GESTURES.with(|g| g.borrow_mut().insert((h.0 as usize, k))) {
            return;
        }
        // SAFETY: live shim handles on the UI thread (crate note "Unsafe calls").
        unsafe { ffi::day_xaml_enable_gesture(h.0, node.0, k, on_gesture) };
    }

    fn focus(&mut self, h: &WinHandle, _node: NodeId, focused: bool) {
        // The shim resigns to the window's invisible focus sink — system XAML has no
        // "focus nothing" — and only while this control still owns focus.
        // SAFETY: live shim handles on the UI thread (crate note "Unsafe calls").
        unsafe { ffi::day_xaml_control_focus(h.0, c_int::from(focused)) };
    }

    fn set_event_sink(&mut self, sink: EventSink) {
        SINK.with(|s| *s.borrow_mut() = Some(Rc::from(sink)));
    }

    fn set_tooltip(&mut self, h: &WinHandle, text: &str) {
        // SAFETY: live shim handles on the UI thread (crate note "Unsafe calls").
        unsafe { ffi::day_xaml_set_tooltip(h.0, cstr(text).as_ptr()) };
    }
    fn open_popover(
        &mut self,
        anchor: &WinHandle,
        content: &WinHandle,
        size: Size,
        id: NodeId,
    ) -> bool {
        extern "C" fn dismissed(id: u64) {
            day_spec::ffi_guard::contain((), || emit(NodeId(id), Event::PopoverDismissed));
        }
        // SAFETY: live shim handles on the UI thread (crate note "Unsafe calls").
        unsafe {
            ffi::day_xaml_popover(
                anchor.0,
                content.0,
                size.width,
                size.height,
                id.0,
                dismissed,
            ) != 0
        }
    }
    fn resize_popover(&mut self, content: &WinHandle, size: Size) {
        // SAFETY: live shim handles on the UI thread (crate note "Unsafe calls").
        unsafe { ffi::day_xaml_resize_popover(content.0, size.width, size.height) };
    }
    fn close_popover(&mut self, content: &WinHandle) {
        // SAFETY: live shim handles on the UI thread (crate note "Unsafe calls").
        unsafe { ffi::day_xaml_close_popover(content.0) };
    }
    fn show_toast(&mut self, host: &WinHandle, text: &str) {
        // SAFETY: live shim handles on the UI thread (crate note "Unsafe calls").
        unsafe { ffi::day_xaml_toast(host.0, cstr(text).as_ptr()) };
        self.announce(text, false);
    }

    fn set_a11y(&mut self, h: &WinHandle, a11y: &A11yProps) {
        use day_spec::Role;
        if let Some(id) = &a11y.identifier {
            // SAFETY: live shim handles on the UI thread (crate note "Unsafe calls").
            unsafe { ffi::day_xaml_set_name(h.0, cstr(id).as_ptr()) };
        }
        // The rest crosses in one call; an unset member goes over as an empty string / 0 and
        // the shim leaves that property alone (docs/accessibility.md). Role codes are `Role`'s
        // declaration order, the table the shim's `day_xaml_set_a11y` documents too.
        let (role, level) = match a11y.role {
            Role::None => (0, 0),
            Role::Button => (1, 0),
            Role::Toggle => (2, 0),
            Role::Slider => (3, 0),
            Role::TextInput => (4, 0),
            Role::Heading(n) => (5, c_int::from(n)),
            Role::Image => (6, 0),
            Role::Meter => (7, 0),
            Role::Group => (8, 0),
            Role::Tree => (9, 0),
            Role::TreeItem => (10, 0),
            Role::Tab => (11, 0),
            Role::TabList => (12, 0),
        };
        let label = cstr(a11y.label.as_deref().unwrap_or(""));
        let hint = cstr(a11y.hint.as_deref().unwrap_or(""));
        let value = cstr(a11y.value.as_deref().unwrap_or(""));
        let hidden = c_int::from(a11y.hidden || a11y.decorative);
        // SAFETY: live shim handles on the UI thread (crate note "Unsafe calls").
        unsafe {
            ffi::day_xaml_set_a11y(
                h.0,
                label.as_ptr(),
                hint.as_ptr(),
                value.as_ptr(),
                role,
                level,
                hidden,
            );
        };
    }

    fn announce(&mut self, text: &str, urgent: bool) {
        // SAFETY: a shim call without handles, on the UI thread (crate note "Unsafe calls").
        unsafe { ffi::day_xaml_announce(cstr(text).as_ptr(), c_int::from(urgent)) };
    }

    /// The element's own answers, read back by the shim: the automation peer's name, `ItemStatus`
    /// (where `set_a11y` puts a value), `AutomationId` and the role `set_a11y` wrote; the text a
    /// `TextBlock`, `TextBox` or Button shows; a Slider's value or a progress bar's fraction; a
    /// toggle's state; `IsEnabled`; Visibility up to the content canvas and the bounds in it.
    fn read_native(&self, h: &WinHandle) -> day_spec::NativeSnapshot {
        use day_spec::Role;
        let mut raw = ffi::DayXamlNative {
            found: 0,
            role: 0,
            level: 0,
            label: std::ptr::null_mut(),
            value: std::ptr::null_mut(),
            identifier: std::ptr::null_mut(),
            text: std::ptr::null_mut(),
            has_number: 0,
            number: 0.0,
            checked: -1,
            enabled: -1,
            visible: -1,
            has_frame: 0,
            x: 0.0,
            y: 0.0,
            w: 0.0,
            h: 0.0,
        };
        // SAFETY: `raw` is a live, writable `DayXamlNative`; the shim fills it in place.
        unsafe { ffi::day_xaml_read_native(h.0, &raw mut raw) };
        // Takes ownership of one of the shim's heap strings: copied out, then released.
        let take = |p: *mut c_char| -> Option<String> {
            if p.is_null() {
                return None;
            }
            // SAFETY: a non-null string from the shim is NUL-terminated and released exactly
            // once, here, through the shim's own free.
            unsafe {
                let s = CStr::from_ptr(p).to_string_lossy().into_owned();
                ffi::day_xaml_string_free(p);
                Some(s)
            }
        };
        let tri = |v: c_int| (v >= 0).then_some(v != 0);
        let found = raw.found != 0;
        let role = match raw.role {
            1 => Role::Button,
            2 => Role::Toggle,
            3 => Role::Slider,
            4 => Role::TextInput,
            5 => Role::Heading(raw.level.clamp(1, 9) as u8),
            6 => Role::Image,
            7 => Role::Meter,
            8 => Role::Group,
            9 => Role::Tree,
            10 => Role::TreeItem,
            11 => Role::Tab,
            12 => Role::TabList,
            _ => Role::None,
        };
        let (label, value, identifier) = (take(raw.label), take(raw.value), take(raw.identifier));
        // An elided label reads back whole (docs/text.md "Truncation").
        let shown = take(raw.text);
        let text = LABEL_ELIDE
            .with(|m| m.borrow().get(&(h.0 as usize)).map(|e| e.full.clone()))
            .or(shown);
        day_spec::NativeSnapshot {
            found,
            role: if found { role } else { Role::None },
            label: label.filter(|_| found),
            value: value.filter(|_| found),
            identifier: identifier.filter(|_| found),
            text,
            number: (raw.has_number != 0).then_some(raw.number),
            checked: tri(raw.checked),
            enabled: tri(raw.enabled),
            visible: tri(raw.visible),
            frame: (raw.has_frame != 0).then(|| Rect::new(raw.x, raw.y, raw.w, raw.h)),
        }
    }

    // The values the storyboards write through the property system as they play, read on the
    // UI thread: opacity, the CompositeTransform's translation, the frame from Canvas.Left/Top
    // and Width/Height, and the fill brush's color (docs/tween.md "Mid-flight read-back").
    fn read_displayed(&self, h: &WinHandle) -> day_spec::Displayed {
        let mut out = [0.0f64; 11];
        // SAFETY: `out` has the eleven slots the shim writes.
        let read = unsafe { ffi::day_xaml_read_displayed(h.0, out.as_mut_ptr()) };
        let mut shown = day_spec::Displayed::default();
        if read & 1 != 0 {
            shown.opacity = Some(out[0]);
        }
        if read & 2 != 0 {
            shown.translation = Some(Point::new(out[1], out[2]));
        }
        if read & 4 != 0 {
            shown.frame = Some(Rect::new(out[3], out[4], out[5], out[6]));
        }
        if read & 8 != 0 {
            shown.background = Some(day_spec::Color::rgba(out[7], out[8], out[9], out[10]));
        }
        shown
    }

    fn attach_tree(&mut self, host: &WinHandle, source: day_spec::TreeSource) {
        tree::attach(host.0 as usize, source);
    }

    fn attach_list(&mut self, host: &WinHandle, source: day_spec::ListSource) {
        list::attach(host, source);
    }

    fn set_context_menu(&mut self, h: &WinHandle, _node: NodeId, items: &[day_spec::MenuItem]) {
        // The RAW items, verbatim: a right-click menu is the app's own tree, never the menu
        // bar — `standard_menu_bar_for` here (a copy-paste from `set_app_menu`) injected
        // File/Edit/View/Help slot-filling into every context menu.
        let mut spec = String::new();
        serialize_menu_xaml(items, &mut spec);
        // SAFETY: live shim handles on the UI thread (crate note "Unsafe calls").
        unsafe { ffi::day_xaml_set_context_menu(h.0, cstr(&spec).as_ptr()) };
    }

    fn set_button_menu(&mut self, h: &WinHandle, node: NodeId, f: day_spec::ContextMenuFn) {
        // The click arrives through `on_press`, which opens the menu (docs/menus.md).
        BUTTON_MENUS.with(|m| m.borrow_mut().insert(node.0, (h.0 as usize, f)));
    }

    fn edit_toolbar(&mut self, h: &WinHandle, ops: &[day_spec::ToolbarOp]) -> bool {
        self.edit_toolbar(h, ops)
    }

    fn update_toolbar(&mut self, h: &WinHandle, patch: &day_spec::ToolbarPatch) {
        self.patch_toolbar(h, patch);
    }

    fn set_app_menu(&mut self, items: &[day_spec::MenuItem]) {
        if self.window.is_null() {
            return;
        }
        // Windows' bar: File, Edit, View, the app's own menus, then Help. No Window menu (MDI
        // is long gone) and no app menu — Exit lives in File, About in Help.
        let items = day_core::menu::standard_menu_bar_for(
            day_core::menu::MenuBarStyle::Windows,
            items.to_vec(),
        );
        let mut spec = String::new();
        serialize_menu_xaml(&items, &mut spec);
        // Kept, because day's app menu is installed once but Windows draws it per window: a
        // window opened later has to be given the menu that was set before it existed
        // (see `open_window`). Re-set on a locale change, so the stored spec stays current.
        self.menu_spec.clone_from(&spec);
        let c = cstr(&spec);
        // SAFETY: a live window token (crate note "Unsafe calls"), on the UI thread.
        unsafe { ffi::day_xaml_set_app_menu(self.window, c.as_ptr()) };
        // Every window already open shows the same bar — the menu is app-level, not per-window.
        // A Preferences panel is the exception and stays bare.
        for w in self.secondary.iter().filter(|w| !w.menuless) {
            // SAFETY: a live window token (crate note "Unsafe calls"), on the UI thread.
            unsafe { ffi::day_xaml_window_set_menu2(w.win, c.as_ptr()) };
        }
    }

    fn present(&mut self, req: u64, spec: &day_spec::present::PresentSpec) {
        use day_spec::present::PresentSpec;
        match spec {
            // SAFETY: a live window token (crate note "Unsafe calls"), on the UI thread.
            PresentSpec::Dialog { .. } => unsafe {
                ffi::day_xaml_present_dialog(
                    req,
                    cstr(spec.title()).as_ptr(),
                    cstr(spec.message().unwrap_or("")).as_ptr(),
                    cstr(&spec.buttons_joined()).as_ptr(),
                    cstr(&spec.roles_joined()).as_ptr(),
                    self.window,
                );
            },
            PresentSpec::Prompt {
                placeholder,
                initial,
                ok,
                cancel,
                ..
                // SAFETY: a live window token (crate note "Unsafe calls"), on the UI thread.
            } => unsafe {
                ffi::day_xaml_present_prompt(
                    req,
                    cstr(spec.title()).as_ptr(),
                    cstr(spec.message().unwrap_or("")).as_ptr(),
                    cstr(placeholder).as_ptr(),
                    cstr(initial).as_ptr(),
                    cstr(ok).as_ptr(),
                    cstr(cancel).as_ptr(),
                    self.window,
                );
            },
            // SAFETY: a live window token (crate note "Unsafe calls"), on the UI thread.
            PresentSpec::OpenFile { multiple, .. } => unsafe {
                ffi::day_xaml_present_file_open(
                    req,
                    cstr(spec.title()).as_ptr(),
                    cstr(&spec.filters_joined()).as_ptr(),
                    c_int::from(*multiple),
                    self.window,
                );
            },
            // SAFETY: a live window token (crate note "Unsafe calls"), on the UI thread.
            PresentSpec::OpenFolder { .. } => unsafe {
                ffi::day_xaml_present_folder_open(req, cstr(spec.title()).as_ptr(), self.window);
            },
            // SAFETY: a live window token (crate note "Unsafe calls"), on the UI thread.
            PresentSpec::SaveFile { suggested_name, .. } => unsafe {
                // The pieces layer copies the staged bytes to the chosen path (docs/files.md).
                ffi::day_xaml_present_file_save(
                    req,
                    cstr(spec.title()).as_ptr(),
                    cstr(suggested_name).as_ptr(),
                    cstr(&spec.filters_joined()).as_ptr(),
                    self.window,
                );
            },
        }
    }

    fn dismiss(&mut self, req: u64) {
        // SAFETY: a shim call without handles, on the UI thread (crate note "Unsafe calls").
        unsafe { ffi::day_xaml_dismiss_present(req) };
    }

    #[cfg(windows)]
    fn share_support(&self) -> day_spec::Support {
        day_spec::Support::Native
    }
    #[cfg(windows)]
    fn share(&mut self, spec: &day_spec::share::ShareSpec, _anchor: Option<&Self::Handle>) -> bool {
        let (url, title) = (spec.url.as_str(), spec.title.as_str());
        day_platform_windows::share::share(url, title)
    }
    fn open_url(&mut self, url: &str) {
        let c = cstr(url);
        // SAFETY: a shim call without handles, on the UI thread (crate note "Unsafe calls").
        unsafe { ffi::day_xaml_open_url(c.as_ptr()) };
    }

    fn adopt(&mut self, raw: day_spec::RawHandle) -> WinHandle {
        // A recycling-list cell (a plain Canvas) — Day builds/rebinds its row content in place.
        WinHandle(raw)
    }

    fn request_frame(
        &mut self,
        _host: &WinHandle,
        cb: day_spec::FrameCallback,
    ) -> day_spec::CancelFrame {
        extern "C" fn fire(token: u64, timestamp: f64) {
            // XAML can raise Rendering inside the nested layout/screenshot pump while
            // day-core holds its tree borrow. Deliver through WM_APP+1, which those pumps
            // exclude, so reactive frame work runs only after that borrow has ended.
            Xaml::post(Box::new(move || {
                day_core::frame::native::deliver(token, day_spec::FrameStamp::new(timestamp));
            }));
        }
        let token = day_core::frame::native::register(cb);
        // SAFETY: `fire` lives for the program; the token stays registered until delivered or
        // cancelled.
        unsafe { ffi::day_xaml_request_frame(token, fire) };
        Box::new(move || {
            day_core::frame::native::cancel(token);
            // SAFETY: an id-keyed lookup; `CancelFrame` is not `Send`, so this runs on the UI
            // thread.
            unsafe { ffi::day_xaml_cancel_frame(token) };
        })
    }

    fn replay(&mut self, h: &WinHandle, ops: &[DrawOp], _size: Size) {
        // Bundled families name a file URI for Win2D (ms-appx for the legacy XAML renderer).
        let ops = resolve_canvas_fonts(ops);
        let (nums, texts) = day_spec::encode_ops(&ops);
        let joined = cstr(&texts.join("\u{1f}"));
        // SAFETY: live canvas handle on the UI thread; `nums` and `joined` outlive the call, which
        // copies them.
        unsafe {
            ffi::day_xaml_canvas_set_ops(h.0, nums.as_ptr(), nums.len() as c_int, joined.as_ptr());
        };
    }

    fn native_document_tabs(&self) -> bool {
        cfg!(feature = "winui")
    }

    fn open_window(
        &mut self,
        id: NodeId,
        options: &WindowOptions,
        kind: day_spec::WindowKind,
    ) -> day_spec::WindowOpenReply<WinHandle> {
        let fixed = c_int::from(kind.is_panel());
        let chrome = window_chrome(options);
        // SAFETY: the title and `chrome` outlive the call, which returns a new window token (UI
        // thread).
        let win = unsafe {
            ffi::day_xaml_window_new2(
                cstr(&options.title).as_ptr(),
                options.size.width as c_int,
                options.size.height as c_int,
                id.0,
                fixed,
                &raw const chrome,
            )
        };
        if win.is_null() {
            return day_spec::WindowOpenReply::Unsupported;
        }
        if options.min_size.is_some() || options.max_size.is_some() {
            set_limits(win, options.min_size, options.max_size);
        }
        // SAFETY: `win` is the live token `day_xaml_window_new2` just returned (UI thread).
        let content = unsafe { ffi::day_xaml_window_content2(win) };
        // The app menu was installed before this window existed, and Windows draws one per
        // window — so replay it here rather than leaving the new window bare.
        //
        // Except into a Preferences window: that is a panel, not a second main window
        // (docs/windows.md), and a settings dialog carrying File/Edit/View is not an idiom
        // Windows has. It keeps the menu-less frame the shim gives it.
        let menuless = kind.is_panel();
        if !menuless && !self.menu_spec.is_empty() {
            // SAFETY: a live window token (crate note "Unsafe calls"), on the UI thread.
            unsafe { ffi::day_xaml_window_set_menu2(win, cstr(&self.menu_spec).as_ptr()) };
        }
        self.secondary.push(XamlWin {
            win,
            content,
            menuless,
        });
        day_spec::WindowOpenReply::Open(WinHandle(content))
    }

    fn close_window(&mut self, host: &WinHandle) {
        if let Some(w) = self.secondary.iter().find(|w| w.content == host.0) {
            // SAFETY: a live window token (crate note "Unsafe calls"), on the UI thread.
            unsafe { ffi::day_xaml_window_close2(w.win) };
        }
    }

    fn quit_app(&mut self) {
        // Just the platform's exit: day-core has already disposed the other windows and
        // delivered WillTerminate (docs/windows.md close policy).
        // SAFETY: a shim call without handles, on the UI thread (crate note "Unsafe calls").
        unsafe { ffi::day_xaml_quit() };
    }

    fn focus_window(&mut self, host: &WinHandle) {
        // The primary too: a forwarded launch focuses whichever window is in front.
        if let Some(win) = self.window_token(host) {
            // SAFETY: a live window token (crate note "Unsafe calls"), on the UI thread.
            unsafe { ffi::day_xaml_window_raise2(win) };
        }
    }

    fn set_window_title(&mut self, host: &WinHandle, title: &str) {
        // `window_token` covers the primary too — it is an ordinary window (docs/windows.md),
        // and `day::window_title` in the first window's shell arrives here like any other.
        if let Some(win) = self.window_token(host) {
            // SAFETY: a live window token (crate note "Unsafe calls"), on the UI thread.
            unsafe { ffi::day_xaml_window_set_title2(win, cstr(title).as_ptr()) };
        }
    }

    /// `.window_drag_region()` (docs/window-chrome.md): the window's `WM_NCHITTEST` answers
    /// HTCAPTION over the element's own background, so Windows runs its own title-bar move
    /// (Aero Snap included), double-click maximize and window menu. Controls inside keep their
    /// clicks: the hit test stops at the first Control above the region.
    fn set_drag_region(&mut self, h: &WinHandle, drag: bool) {
        DRAG_REGIONS.with(|d| {
            let mut d = d.borrow_mut();
            if drag {
                d.insert(h.0 as usize);
            } else {
                d.remove(&(h.0 as usize));
            }
        });
        // SAFETY: live shim handles on the UI thread (crate note "Unsafe calls").
        unsafe { ffi::day_xaml_set_drag_region(h.0, c_int::from(drag)) };
    }

    fn apply_window(&mut self, host: &WinHandle, change: &day_spec::WindowChange) {
        use day_spec::WindowChange as C;
        // `window_token` covers the primary too, as for the title.
        let Some(win) = self.window_token(host) else {
            return;
        };
        match change {
            // ShowWindow for minimize, maximize and restore; fullscreen is borderless, over the
            // window's whole monitor. The shim reports the outcome through `win_state`.
            // SAFETY: a live window token (crate note "Unsafe calls"), on the UI thread.
            C::State(state) => unsafe { ffi::day_xaml_window_set_state(win, state.code()) },
            // Captures, recordings and screen sharing leave the window out; the user still sees it.
            // SAFETY: a live window token (crate note "Unsafe calls"), on the UI thread.
            C::ContentProtected(on) => unsafe {
                ffi::day_xaml_window_set_protected(win, c_int::from(*on));
            },
            // SetWindowPos: the outer frame's origin, the content size around which the frame
            // and the docked chrome are added.
            // SAFETY: a live window token (crate note "Unsafe calls"), on the UI thread.
            C::Frame { origin, size } => unsafe {
                let p = origin.unwrap_or(Point::ZERO);
                let z = size.unwrap_or(Size::new(0.0, 0.0));
                ffi::day_xaml_window_set_frame(
                    win,
                    c_int::from(origin.is_some()),
                    p.x,
                    p.y,
                    c_int::from(size.is_some()),
                    z.width,
                    z.height,
                );
            },
            // WM_GETMINMAXINFO's track sizes.
            C::Limits { min, max } => set_limits(win, *min, *max),
            // SAFETY: live shim handles on the UI thread (crate note "Unsafe calls").
            C::Level(level) => unsafe {
                ffi::day_xaml_window_set_flag(
                    win,
                    0,
                    c_int::from(*level == day_spec::WindowLevel::Floating),
                );
            },
            // ITaskbarList::DeleteTab / AddTab.
            // SAFETY: a live window token (crate note "Unsafe calls"), on the UI thread.
            C::SkipTaskbar(skip) => unsafe {
                ffi::day_xaml_window_set_flag(win, 1, c_int::from(*skip));
            },
            // SAFETY: a live window token (crate note "Unsafe calls"), on the UI thread.
            C::Resizable(on) => unsafe { ffi::day_xaml_window_set_flag(win, 2, c_int::from(*on)) },
            // SAFETY: a live window token (crate note "Unsafe calls"), on the UI thread.
            C::Minimizable(on) => unsafe {
                ffi::day_xaml_window_set_flag(win, 3, c_int::from(*on));
            },
            // SAFETY: a live window token (crate note "Unsafe calls"), on the UI thread.
            C::Maximizable(on) => unsafe {
                ffi::day_xaml_window_set_flag(win, 4, c_int::from(*on));
            },
            // SAFETY: a live window token (crate note "Unsafe calls"), on the UI thread.
            C::Closable(on) => unsafe { ffi::day_xaml_window_set_flag(win, 5, c_int::from(*on)) },
            // SAFETY: a live window token (crate note "Unsafe calls"), on the UI thread.
            C::Visible(on) => unsafe { ffi::day_xaml_window_set_flag(win, 6, c_int::from(*on)) },
            // The title bar's DWM dark flag and the island root's RequestedTheme.
            C::Appearance(dark) => {
                // SAFETY: a live window token (crate note "Unsafe calls"), on the UI thread.
                unsafe { ffi::day_xaml_window_set_appearance(win, dark.map_or(-1, c_int::from)) };
                // The window's inks, for its own scheme.
                repaint_inks();
            }
            // FlashWindowEx.
            // SAFETY: a live window token (crate note "Unsafe calls"), on the UI thread.
            C::RequestAttention(a) => unsafe {
                ffi::day_xaml_window_attention(
                    win,
                    c_int::from(*a == day_spec::Attention::Critical),
                );
            },
            // Windows has no API to put a window on every virtual desktop.
            C::OnAllWorkspaces(_) => {}
        }
    }

    fn window_frame(&self, host: &WinHandle) -> Option<day_spec::Rect> {
        let win = self.window_token(host)?;
        let mut r = [0.0f64; 4];
        // SAFETY: a live window token; `r` has the four slots the shim writes.
        (unsafe { ffi::day_xaml_window_frame(win, r.as_mut_ptr()) } != 0)
            .then(|| day_spec::Rect::new(r[0], r[1], r[2], r[3]))
    }

    fn monitors(&self) -> Vec<day_spec::Monitor> {
        // SAFETY: a null buffer with capacity 0 only counts the monitors (UI thread).
        let count = unsafe { ffi::day_xaml_monitors(std::ptr::null_mut(), 0) }.max(0);
        let mut raw: Vec<ffi::DayXamlMonitor> = (0..count)
            .map(|_| ffi::DayXamlMonitor {
                frame: [0.0; 4],
                work: [0.0; 4],
                scale: 1.0,
                primary: 0,
                id: [0; 160],
                name: [0; 128],
            })
            .collect();
        // SAFETY: `raw` holds `count` structs and the shim fills at most `count` of them.
        let filled = unsafe { ffi::day_xaml_monitors(raw.as_mut_ptr(), count) }.clamp(0, count);
        raw.truncate(filled as usize);
        let text = |chars: &[c_char]| {
            // SAFETY: the shim NUL-terminates both fields inside their arrays.
            unsafe { CStr::from_ptr(chars.as_ptr()) }
                .to_string_lossy()
                .into_owned()
        };
        let rect = |r: [f64; 4]| day_spec::Rect::new(r[0], r[1], r[2], r[3]);
        raw.iter()
            .map(|m| day_spec::Monitor {
                id: text(&m.id),
                name: text(&m.name),
                frame: rect(m.frame),
                work_area: rect(m.work),
                scale: m.scale,
                primary: m.primary != 0,
            })
            .collect()
    }

    /// Notification-area icons (docs/status-item.md): `Shell_NotifyIconW` on the shim's hidden
    /// shell window; a left click runs `activate` (or opens the menu), a right click opens the
    /// menu as a Win32 popup lowered from the app menu's spec.
    fn set_status_items(&mut self, items: &[day_spec::StatusItemSpec]) {
        for item in items {
            let (glyph, image) = match &item.icon {
                Some(day_spec::Icon::Symbol(sym)) => {
                    (toolbar::glyph_for(*sym).to_owned(), String::new())
                }
                // A raster file; a vector-only name has no file to load and shows the app icon.
                Some(day_spec::Icon::Image(name)) => (String::new(), image_uri(name)),
                None => (String::new(), String::new()),
            };
            let tip = if item.tooltip.is_empty() {
                &item.title
            } else {
                &item.tooltip
            };
            let mut menu = String::new();
            serialize_menu_xaml(&item.menu, &mut menu);
            // SAFETY: a shim call without handles, on the UI thread (crate note "Unsafe calls").
            unsafe {
                ffi::day_xaml_status_set(
                    cstr(&item.id).as_ptr(),
                    cstr(tip).as_ptr(),
                    cstr(&glyph).as_ptr(),
                    cstr(&image).as_ptr(),
                    c_int::from(item.template),
                    item.activate,
                    cstr(&menu).as_ptr(),
                );
            };
        }
        let ids = items
            .iter()
            .map(|i| i.id.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        // SAFETY: a shim call without handles, on the UI thread (crate note "Unsafe calls").
        unsafe { ffi::day_xaml_status_retain(cstr(&ids).as_ptr()) };
    }

    /// The jump list's Tasks, rebuilt with the app's declared shortcuts after these.
    fn set_launcher_shortcuts(&mut self, shortcuts: &[day_spec::LauncherShortcut]) {
        set_jump_tasks(shortcuts);
    }

    /// `ITaskbarList3::SetProgressState` / `SetProgressValue` on the first window's button.
    fn set_app_progress(&mut self, progress: day_spec::AppProgress) {
        use day_spec::AppProgress as P;
        let (kind, value) = match progress {
            P::None => (0, 0.0),
            P::Indeterminate => (1, 0.0),
            P::Value(v) => (2, v),
            P::Paused(v) => (3, v),
            P::Error(v) => (4, v),
        };
        // SAFETY: a shim call without handles, on the UI thread (crate note "Unsafe calls").
        unsafe { ffi::day_xaml_set_app_progress(kind, value) };
    }

    /// `ITaskbarList3::SetOverlayIcon` with a drawn disc: a count or a dot. Text has no overlay
    /// that would read (`Cap::AppBadgeText` is Unsupported), so it is ignored, never substituted.
    fn set_app_badge(&mut self, badge: &day_spec::AppBadge) {
        use day_spec::AppBadge as B;
        let (kind, count) = match badge {
            B::None => (0, 0),
            B::Count(n) => (1, *n),
            B::Dot => (2, 0),
            B::Text(_) => return,
        };
        // SAFETY: a shim call without handles, on the UI thread (crate note "Unsafe calls").
        unsafe { ffi::day_xaml_set_app_badge(kind, count) };
    }

    /// The primary's close is already reported, never acted on (`WM_CLOSE` → `WindowClosed`), so
    /// day-core decides about quitting; what keeping the app alive needs here is somewhere for
    /// Day's posts to go once that window is gone.
    fn set_keep_running(&mut self, keep: bool) {
        // SAFETY: a shim call without handles, on the UI thread (crate note "Unsafe calls").
        unsafe { ffi::day_xaml_set_keep_running(c_int::from(keep)) };
    }

    /// A SECONDARY window's own pixels (docs/windows.md). Previously this kept the trait default,
    /// which captures the primary — so a `screenshot: { window: day.preferences }` step passed
    /// while writing an image of the main window, with nothing to indicate the target was ignored.
    fn snapshot_window_of(&mut self, host: &WinHandle) -> Result<Vec<u8>, String> {
        let Some(w) = self.secondary.iter().find(|w| w.content == host.0) else {
            // Not one of ours: the primary's own root arrives here too.
            return self.snapshot_window();
        };
        let win = w.win;
        // SAFETY: a live window token; `path` is a NUL-terminated `CString` that outlives the call.
        snapshot_via(|path| unsafe { ffi::day_xaml_snapshot_png2(win, path) })
    }

    fn toggle_sidebar(&mut self, _host: &WinHandle) -> bool {
        // The primary window's NavigationView is the only split here (secondary windows carry
        // no chrome), so the host is implied. The same call the toolbar's own AppBarButton
        // makes, so a dayscript walkthrough drives the real path (docs/toolbars.md).
        // SAFETY: a shim call without handles, on the UI thread (crate note "Unsafe calls").
        unsafe { ffi::day_xaml_toggle_sidebar() != 0 }
    }

    /// The app's appearance override (docs/settings.md) — what the showcase's Preferences
    /// Appearance picker drives. Without this the backend took the trait default, which ignores
    /// the call: picking Light or Dark changed nothing at all, while `Cap::Appearance` promised
    /// the opposite. `dark_mode` below answers from the same override, so day's palette and the
    /// native controls agree.
    fn set_appearance(&mut self, dark: Option<bool>) {
        let mode = match dark {
            None => 0,        // follow the system again
            Some(false) => 1, // light
            Some(true) => 2,  // dark
        };
        // SAFETY: a shim call without handles, on the UI thread (crate note "Unsafe calls").
        unsafe { ffi::day_xaml_set_appearance(mode) };
        // Every ink that follows the appearance, for the scheme now shown (docs/color.md).
        repaint_inks();
    }

    /// The Fluent theme resource of each role (docs/color.md "Roles"), read for the app's
    /// appearance from the theme dictionaries; Day's fallback where the resource set has none.
    fn system_color(&mut self, role: day_spec::SystemColor) -> day_spec::Color {
        theme_color(role, self.dark_mode())
    }

    /// The system's light/dark setting (a `DAY_THEME` force wins). Previously this took the trait
    /// default, which reads `DAY_THEME` and nothing else — so on Windows every palette closure day
    /// evaluated resolved LIGHT no matter what the system was set to, while the XAML controls
    /// around it themed themselves correctly. That mismatch is what made a dark-mode window show
    /// app-painted surfaces in light colors.
    fn dark_mode(&mut self) -> bool {
        // SAFETY: a shim call without handles, on the UI thread (crate note "Unsafe calls").
        unsafe { ffi::day_xaml_is_dark() != 0 }
    }

    /// Windows' "Show animations" switch, off (docs/accessibility.md): `UISettings` publishes it
    /// as `AnimationsEnabled`, and the shim re-reads it on every call so the answer is current
    /// after each change report.
    fn reduce_motion(&mut self) -> bool {
        // SAFETY: a shim call without handles, on the UI thread (crate note "Unsafe calls").
        unsafe { ffi::day_xaml_reduce_motion() != 0 }
    }

    /// Hold the bytes and answer from their HEADER (docs/images.md).
    ///
    /// XAML decodes lazily: a `BitmapImage` reports `PixelWidth`/`PixelHeight` only after the
    /// element it feeds has been shown, so there is nothing to ask at this point. Reading the
    /// container's own header gives the same numbers the decoder would, synchronously — and it
    /// is the one part of this backend that is testable off Windows (`ImageFormat::dimensions`).
    fn decode_image(&mut self, req: u64, id: day_spec::BitmapId, bytes: &[u8]) {
        let held =
            // SAFETY: `bytes` is live for the call; the shim copies them under `id` (UI thread).
            unsafe { ffi::day_xaml_image_decode(id.0, bytes.as_ptr(), bytes.len() as c_int) != 0 };
        let format = day_spec::ImageFormat::sniff(bytes);
        let event = if let (true, Some((w, h))) = (held, day_spec::ImageFormat::dimensions(bytes)) {
            let info = day_spec::BitmapInfo {
                pixels: Size::new(f64::from(w), f64::from(h)),
                // Decoded bytes carry no density — a PNG is simply its pixels.
                scale: 1.0,
                format,
                // Derived from the container rather than measured: nothing here decodes far
                // enough to inspect an alpha channel.
                has_alpha: !matches!(
                    format,
                    Some(day_spec::ImageFormat::Jpeg | day_spec::ImageFormat::Bmp)
                ),
            };
            BITMAP_INFO.with(|m| m.borrow_mut().insert(id.0, info));
            Event::ImageDecoded {
                req,
                result: Ok(info),
            }
        } else {
            // A container whose header this does not parse would leave the caller with no size
            // to lay out against, so it is refused rather than answered with zeros.
            // SAFETY: a shim call without handles, on the UI thread (crate note "Unsafe calls").
            unsafe { ffi::day_xaml_image_release(id.0) };
            Event::ImageDecoded {
                req,
                result: Err(day_spec::ImageError::Decode),
            }
        };
        emit(day_spec::WINDOW_NODE, event);
    }

    fn image_info(&mut self, id: day_spec::BitmapId) -> Option<day_spec::BitmapInfo> {
        BITMAP_INFO.with(|m| m.borrow().get(&id.0).copied())
    }

    #[cfg(feature = "winui")]
    fn render_bitmap(
        &mut self,
        req: u64,
        id: day_spec::BitmapId,
        ops: &[DrawOp],
        size: Size,
        scale: f64,
    ) {
        let (width, height) = day_spec::export_pixels(size, scale);
        let (nums, texts) = day_spec::encode_ops(&resolve_canvas_fonts(ops));
        let texts = cstr(&texts.join("\u{1f}"));
        // SAFETY: core validated dimensions and limits; `nums` and `texts` outlive this synchronous
        // call, on the UI thread.
        let rc = unsafe {
            ffi::day_xaml_canvas_bitmap(
                id.0,
                nums.as_ptr(),
                nums.len() as c_int,
                texts.as_ptr(),
                width as c_int,
                height as c_int,
                scale,
            )
        };
        let result = if rc == 0 {
            let info = day_spec::BitmapInfo {
                pixels: Size::new(f64::from(width), f64::from(height)),
                scale,
                format: None,
                has_alpha: true,
            };
            BITMAP_INFO.with(|m| m.borrow_mut().insert(id.0, info));
            Ok(info)
        } else {
            Err(day_spec::ExportError::Failed(format!(
                "Win2D bitmap rendering failed ({rc})"
            )))
        };
        emit(day_spec::WINDOW_NODE, Event::BitmapRendered { req, result });
    }

    #[cfg(feature = "winui")]
    fn encode_formats(&mut self) -> Vec<day_spec::ImageFormat> {
        vec![day_spec::ImageFormat::Png]
    }

    #[cfg(feature = "winui")]
    fn encode_image(&mut self, req: u64, id: day_spec::BitmapId, spec: &day_spec::EncodeSpec) {
        let mut result = Err(day_spec::ImageError::Encode);
        if spec.format == day_spec::ImageFormat::Png {
            let fit = spec.fit.unwrap_or(Size::ZERO);
            let mut len = 0;
            // The shim allocates the returned bytes; copy before freeing through its allocator.
            // SAFETY: the shim writes `len` before it returns; its `malloc`ed bytes are copied and
            // then freed once through its own allocator.
            unsafe {
                let bytes = ffi::day_xaml_encode_png(
                    id.0,
                    fit.width as c_int,
                    fit.height as c_int,
                    &raw mut len,
                );
                if !bytes.is_null() {
                    result = Ok(std::slice::from_raw_parts(bytes, len as usize).to_vec());
                    ffi::day_xaml_bytes_free(bytes);
                }
            }
        }
        emit(day_spec::WINDOW_NODE, Event::ImageEncoded { req, result });
    }

    fn release_image(&mut self, id: day_spec::BitmapId) {
        BITMAP_INFO.with(|m| {
            m.borrow_mut().remove(&id.0);
        });
        // SAFETY: an id the shim either knows or does not; releasing an absent one is a no-op.
        unsafe { ffi::day_xaml_image_release(id.0) };
    }

    fn snapshot_window(&mut self) -> Result<Vec<u8>, String> {
        if self.window.is_null() {
            return Err("no window".into());
        }
        let win = self.window;
        // SAFETY: a live window token; `path` is a NUL-terminated `CString` that outlives the call.
        snapshot_via(|path| unsafe { ffi::day_xaml_snapshot_png(win, path) })
    }

    /// The content's offset in the capture: the system-XAML capture is the whole window rect,
    /// title bar and resize borders included (the shim's `day_xaml_snapshot_origin`). WinUI
    /// reports its visible-frame offset, or zero for the XAML-tree capture fallback.
    fn snapshot_origin(&mut self, _root: &WinHandle) -> Option<Point> {
        if self.window.is_null() {
            return None;
        }
        let mut out = [0.0f64; 2];
        // SAFETY: `window` is the live AppWindow token the shim handed out, and `out` holds the
        // two doubles the shim writes.
        let rc = unsafe { ffi::day_xaml_snapshot_origin(self.window, out.as_mut_ptr()) };
        (rc == 0).then(|| Point::new(out[0], out[1]))
    }

    /// DirectWrite's system font collection, decoded from the shim's list text
    /// (docs/fonts.md).
    fn font_families(&mut self) -> Vec<day_spec::FontFamilyInfo> {
        // SAFETY: the shim returns a NUL-terminated heap string (or null); it is read once and
        // released through the shim's own free.
        unsafe {
            let p = ffi::day_xaml_font_families();
            if p.is_null() {
                return Vec::new();
            }
            let text = std::ffi::CStr::from_ptr(p).to_string_lossy().into_owned();
            ffi::day_xaml_string_free(p);
            day_spec::parse_font_list(&text)
        }
    }

    /// `Win2D` text layout measured with the font the canvas draws with (docs/fonts.md).
    fn measure_text(
        &mut self,
        text: &str,
        size: f64,
        font: &day_spec::CanvasFont,
    ) -> Option<day_spec::TextMetrics> {
        let text = cstr(text);
        // The same family form `replay` draws with, so the measurement is of the same face.
        let family = cstr(&font.family.as_deref().map_or_default(canvas_family));
        let mut out = [0.0f64; 8];
        // SAFETY: both strings outlive the call and `out` has the eight slots the shim fills.
        let rc = unsafe {
            ffi::day_xaml_measure_text(
                text.as_ptr(),
                size,
                c_int::from(font.css_weight()),
                c_int::from(font.italic),
                family.as_ptr(),
                out.as_mut_ptr(),
            )
        };
        (rc == 0).then(|| day_spec::TextMetrics::from_slots(&out))
    }
}

/// Run one of the shim's PNG writers into a temp file and hand back the bytes. The primary and
/// secondary captures differ only in which entry point they call, so the file dance lives here.
/// One name per process is enough: captures are sequential, and the file is read and removed
/// before the next one starts.
fn snapshot_via(capture: impl FnOnce(*const c_char) -> c_int) -> Result<Vec<u8>, String> {
    let path = std::env::temp_dir().join(format!("day-xaml-snap-{}.png", std::process::id()));
    let cpath = cstr(&path.to_string_lossy());
    let rc = capture(cpath.as_ptr());
    if rc != 0 {
        return Err(format!("snapshot failed (rc={rc})"));
    }
    let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_file(&path);
    Ok(bytes)
}

/// An ink as the shim's packed ARGB, resolved for the app's current appearance.
fn argb(c: impl Into<day_spec::Ink>) -> u32 {
    ink_argb(c.into(), &day_spec::Palette::current())
}

/// The app's tint as the seven colors XAML builds its accent brushes from (docs/color.md "The
/// app tint"), each `0xRRGGBB`: `SystemAccentColor`, `Light1` to `Light3`, `Dark1` to `Dark3`.
///
/// The light theme fills with `Dark1` and writes accent text in `Dark2` and `Dark3`; the dark
/// theme fills with `Light2` and writes in `Light3`. So the light tint is `Dark1` and the base
/// color, the dark tint is `Light2`, and the text shades step away from each in lightness.
fn accent_ramp(tint: day_spec::Tint) -> [std::os::raw::c_uint; 7] {
    let shade = |c: day_spec::Color, by: f64| {
        let (lightness, chroma, hue) = c.to_oklch();
        day_spec::Color::oklch(lightness + by, chroma, hue)
    };
    let rgb = |c: day_spec::Color| {
        let channel = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
        (channel(c.r) << 16) | (channel(c.g) << 8) | channel(c.b)
    };
    [
        tint.light,
        day_core::tween::mix_oklab(tint.light, tint.dark, 0.5),
        tint.dark,
        shade(tint.dark, 0.07),
        tint.light,
        shade(tint.light, -0.07),
        shade(tint.light, -0.14),
    ]
    .map(rgb)
}

/// An ink as the shim's packed ARGB, resolved against `palette`.
fn ink_argb(ink: day_spec::Ink, palette: &day_spec::Palette) -> u32 {
    let c = ink.resolve(palette);
    let a = (c.a.clamp(0.0, 1.0) * 255.0) as u32;
    let r = (c.r.clamp(0.0, 1.0) * 255.0) as u32;
    let g = (c.g.clamp(0.0, 1.0) * 255.0) as u32;
    let b = (c.b.clamp(0.0, 1.0) * 255.0) as u32;
    (a << 24) | (r << 16) | (g << 8) | b
}

/// A packed ARGB from the shim as a color.
fn color_of_argb(argb: u32) -> day_spec::Color {
    let channel = |shift: u32| f64::from((argb >> shift) & 0xff) / 255.0;
    day_spec::Color::rgba(channel(16), channel(8), channel(0), channel(24))
}

/// The Fluent theme resources a role reads, first found wins, and the alpha its color is
/// multiplied by (docs/color.md "Roles"). `HyperlinkForeground`, `TextControlPlaceholderForeground`
/// and `TextControlSelectionHighlightColor` are what XAML's own controls draw with; the accent
/// text brush is the link color where the first is missing.
fn role_keys(role: day_spec::SystemColor) -> (&'static [&'static CStr], f64) {
    use day_spec::SystemColor as R;
    match role {
        R::Accent => (&[c"AccentFillColorDefaultBrush"], 1.0),
        R::Text => (&[c"TextFillColorPrimaryBrush"], 1.0),
        R::SecondaryText => (&[c"TextFillColorSecondaryBrush"], 1.0),
        R::TertiaryText => (&[c"TextFillColorTertiaryBrush"], 1.0),
        R::Placeholder => (
            &[
                c"TextControlPlaceholderForeground",
                c"TextFillColorSecondaryBrush",
            ],
            1.0,
        ),
        R::Link => (
            &[c"HyperlinkForeground", c"AccentTextFillColorPrimaryBrush"],
            1.0,
        ),
        R::Separator => (&[c"DividerStrokeColorDefaultBrush"], 1.0),
        R::ControlFill => (&[c"ControlFillColorDefaultBrush"], 1.0),
        R::Background | R::GroupedBackground => (&[c"SolidBackgroundFillColorBaseBrush"], 1.0),
        R::Surface => (&[c"CardBackgroundFillColorDefaultBrush"], 1.0),
        R::ElevatedSurface => (&[c"SolidBackgroundFillColorTertiaryBrush"], 1.0),
        R::Selection => (
            &[
                c"TextControlSelectionHighlightColor",
                c"AccentFillColorDefaultBrush",
            ],
            0.35,
        ),
        R::Destructive => (&[c"SystemFillColorCriticalBrush"], 1.0),
        R::Success => (&[c"SystemFillColorSuccessBrush"], 1.0),
        R::Warning => (&[c"SystemFillColorCautionBrush"], 1.0),
    }
}

/// A role's color in one appearance: its theme resource, or Day's fallback where the resource
/// set has none (system XAML without WinUI's Fluent resources).
fn theme_color(role: day_spec::SystemColor, dark: bool) -> day_spec::Color {
    let (keys, alpha) = role_keys(role);
    for key in keys {
        let mut packed: std::os::raw::c_uint = 0;
        // SAFETY: `key` is NUL-terminated and `packed` outlives the call, which only writes it.
        let found =
            unsafe { ffi::day_xaml_theme_color(key.as_ptr(), c_int::from(dark), &raw mut packed) };
        if found != 0 {
            let mut c = color_of_argb(packed);
            c.a *= alpha;
            return c;
        }
    }
    role.fallback(dark)
}

/// Every role in one appearance, as `system_color` answers them.
fn theme_palette(dark: bool) -> day_spec::Palette {
    day_spec::Palette {
        dark,
        colors: day_spec::SystemColor::ALL.map(|role| theme_color(role, dark)),
    }
}

/// Which inks of a view an entry in [`INKS`] applies.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum InkSlot {
    /// A container's fill, border and shadow, or a cover's ground.
    Surface,
    /// A label's text color.
    LabelColor,
    /// A label's runs (their colors and highlights).
    LabelRuns,
    /// A tinted button's fill and title.
    ButtonTint,
    /// An image's tint.
    ImageTint,
}

/// What applies one view's inks again for a palette.
type Repaint = Rc<dyn Fn(*mut c_void, &day_spec::Palette)>;

/// Apply a view's inks with the current palette and keep the call for the next appearance switch
/// when any of them follows the appearance (`dynamic`); otherwise the slot is forgotten.
fn paint_inks(
    h: *mut c_void,
    slot: InkSlot,
    dynamic: bool,
    apply: impl Fn(*mut c_void, &day_spec::Palette) + 'static,
) {
    apply(h, &day_spec::Palette::current());
    keep_inks(h, slot, dynamic, apply);
}

/// Keep (when `dynamic`) or forget the call that applies a view's inks, without applying them now:
/// for a value the caller has just applied its own way (an animated fill).
fn keep_inks(
    h: *mut c_void,
    slot: InkSlot,
    dynamic: bool,
    apply: impl Fn(*mut c_void, &day_spec::Palette) + 'static,
) {
    let key = (h as usize, slot);
    INKS.with(|m| {
        let mut m = m.borrow_mut();
        if dynamic {
            m.insert(key, Rc::new(apply));
        } else {
            m.remove(&key);
        }
    });
}

/// The appearance changed (the system's, the app's override or one window's): every kept ink
/// again, each for the appearance its view is shown in. Runs where the shim has already
/// re-themed the windows, before or after day-core refreshes `Palette::current`, so it reads the
/// palettes from the theme resources itself.
fn repaint_inks() {
    let entries: Vec<(usize, Repaint)> = INKS.with(|m| {
        m.borrow()
            .iter()
            .map(|(&(h, _), apply)| (h, Rc::clone(apply)))
            .collect()
    });
    if entries.is_empty() {
        return;
    }
    let palettes = [theme_palette(false), theme_palette(true)];
    for (h, apply) in entries {
        let h = h as *mut c_void;
        // SAFETY: a kept view is live; `release` forgets its entries.
        let dark = unsafe { ffi::day_xaml_element_dark(h) } != 0;
        apply(h, &palettes[usize::from(dark)]);
    }
}

/// Per-row section titles (docs/navigation.md) as one line-joined list, parallel to the rows: the
/// title that opens before a row, an empty line for none.
fn join_sections(sections: &[Option<String>]) -> String {
    sections
        .iter()
        .map(|s| s.as_deref().unwrap_or_default())
        .collect::<Vec<_>>()
        .join("\n")
}

/// A container's surface as last applied (docs/surfaces.md).
#[derive(Clone, Debug, Default)]
struct Surface {
    /// The styling; `role` is the realize-time one and never changes.
    props: ContainerProps,
    /// Drawn by the shim's styled surface (a `Border`) rather than the plain fill rectangle.
    styled: bool,
}

/// Whether a container needs the styled-surface path (docs/surfaces.md): a border, a gradient,
/// a shadow, or a corner radius on some corners only. Everything else, role surfaces included,
/// keeps the plain fill and uniform corner path it has always had.
fn styled_surface(p: &ContainerProps) -> bool {
    p.role.is_none()
        && (p.border.is_some()
            || p.fill
                .as_ref()
                .is_some_and(|f| !matches!(f, day_spec::Paint::Solid(_)))
            || p.shadow.is_some()
            || (p.corner_radius > 0.0 && p.corners != day_spec::Corners::ALL))
}

/// Whether any color of a surface follows the appearance.
fn surface_is_dynamic(p: &ContainerProps) -> bool {
    p.fill.as_ref().is_some_and(day_spec::Paint::is_dynamic)
        || p.border.is_some_and(|b| b.color.is_dynamic())
        || p.shadow.is_some_and(|s| s.color.is_dynamic())
}

/// A gradient's stops as the two parallel arrays the shim takes: offsets clamped to 0..=1,
/// and ARGB colors resolved against `palette`.
fn gradient_stops(
    stops: &[(f64, day_spec::Ink)],
    palette: &day_spec::Palette,
) -> (Vec<c_double>, Vec<u32>) {
    stops
        .iter()
        .map(|&(at, color)| (at.clamp(0.0, 1.0), ink_argb(color, palette)))
        .unzip()
}

/// Realize a container's surface on `h`: the plain fill and corner path, or a styled surface,
/// and its colors.
///
/// # Safety
///
/// `h` is a live container handle and this runs on the UI thread, like every shim call.
unsafe fn realize_surface(h: *mut c_void, p: &ContainerProps) {
    let styled = styled_surface(p);
    // SAFETY: `h` is live per this function's contract.
    unsafe {
        if styled {
            shape_surface(h, p);
        } else {
            if p.role == Some(day_spec::SurfaceRole::SectionCard) {
                // Theme-resource card brush — tracks light/dark automatically.
                ffi::day_xaml_container_set_card(h, p.corner_radius);
            }
            if p.role == Some(day_spec::SurfaceRole::Window) {
                // The page background an opaque cover is grounded in.
                ffi::day_xaml_cover_ground(h);
            }
            if p.corner_radius > 0.0 && p.role != Some(day_spec::SurfaceRole::SectionCard) {
                ffi::day_xaml_container_set_corner(h, p.corner_radius);
            }
        }
    }
    let surface = Surface {
        props: p.clone(),
        styled,
    };
    SURFACES.with(|m| m.borrow_mut().insert(h as usize, surface.clone()));
    paint_surface(h, surface, true);
}

/// Apply a surface's colors now and keep them for the appearance. `realize`: nothing was
/// applied before, so an absent fill, border or shadow has nothing to clear.
fn paint_surface(h: *mut c_void, surface: Surface, realize: bool) {
    let dynamic = surface_is_dynamic(&surface.props);
    paint_inks(h, InkSlot::Surface, dynamic, move |h, palette| {
        // SAFETY: the handle is live (see `repaint_inks`) and this runs on the UI thread.
        unsafe { surface_colors(h, &surface, palette, realize) };
    });
}

/// The shape of a styled surface: corners, which corners, and the clip.
///
/// # Safety
///
/// `h` is a live container handle and this runs on the UI thread.
unsafe fn shape_surface(h: *mut c_void, p: &ContainerProps) {
    // SAFETY: `h` is live per this function's contract.
    unsafe {
        ffi::day_xaml_container_set_surface(
            h,
            p.corner_radius,
            c_int::from(p.corners.bits()),
            c_int::from(p.clips),
        );
    }
}

/// A surface's fill, border and shadow, resolved against `palette`. A plain surface has a
/// solid fill at most.
///
/// # Safety
///
/// `h` is a live container handle and this runs on the UI thread. Every pointer passed below
/// names a local that outlives its call, with the length passed beside it.
unsafe fn surface_colors(
    h: *mut c_void,
    surface: &Surface,
    palette: &day_spec::Palette,
    realize: bool,
) {
    use day_spec::Paint;
    let p = &surface.props;
    // SAFETY: per this function's contract.
    unsafe {
        if !surface.styled {
            if let Some(Paint::Solid(ink)) = p.fill {
                ffi::day_xaml_container_set_bg(h, ink_argb(ink, palette));
            }
            return;
        }
        match &p.fill {
            Some(Paint::Solid(ink)) => ffi::day_xaml_container_set_bg(h, ink_argb(*ink, palette)),
            Some(Paint::Linear(g)) => {
                let line = [g.start.x, g.start.y, g.end.x, g.end.y];
                let (offsets, colors) = gradient_stops(&g.stops, palette);
                ffi::day_xaml_container_set_gradient(
                    h,
                    line.as_ptr(),
                    offsets.as_ptr(),
                    colors.as_ptr(),
                    offsets.len() as c_int,
                );
            }
            Some(Paint::Radial(g)) => {
                let (offsets, colors) = gradient_stops(&g.stops, palette);
                ffi::day_xaml_container_set_radial(
                    h,
                    g.center.x,
                    g.center.y,
                    g.radius,
                    offsets.as_ptr(),
                    colors.as_ptr(),
                    offsets.len() as c_int,
                );
            }
            Some(Paint::Conic(g)) => {
                let (offsets, colors) = gradient_stops(&g.stops, palette);
                ffi::day_xaml_container_set_conic(
                    h,
                    g.center.x,
                    g.center.y,
                    g.start.degrees(),
                    offsets.as_ptr(),
                    colors.as_ptr(),
                    offsets.len() as c_int,
                );
            }
            None if !realize => ffi::day_xaml_container_set_bg(h, 0),
            None => {}
        }
        match p.border {
            Some(border) => {
                ffi::day_xaml_container_set_border(
                    h,
                    ink_argb(border.color, palette),
                    border.width,
                );
            }
            None if !realize => ffi::day_xaml_container_set_border(h, 0, 0.0),
            None => {}
        }
        let shadow = p.shadow.filter(|s| s.color.resolve(palette).a > 0.0);
        match shadow {
            Some(s) => ffi::day_xaml_container_set_shadow(
                h,
                ink_argb(s.color, palette),
                s.blur,
                s.dx,
                s.dy,
            ),
            None if !realize => ffi::day_xaml_container_set_shadow(h, 0, 0.0, 0.0, 0.0),
            None => {}
        }
    }
}

/// `ContainerPatch::Fill`: a solid fill (or none) keeps the motion contract (docs/tween.md rule
/// 8: animated with `anim`, appearing or going away at once); a gradient applies at once and
/// makes the container a styled surface.
///
/// # Safety
///
/// `h` is a live container handle and this runs on the UI thread.
unsafe fn patch_fill(h: *mut c_void, fill: Option<&day_spec::Paint>, anim: Option<&AnimSpec>) {
    let mut surface = SURFACES
        .with(|m| m.borrow().get(&(h as usize)).cloned())
        .unwrap_or_default();
    surface.props.fill = fill.cloned();
    let solid = match fill {
        None => Some(None),
        Some(day_spec::Paint::Solid(ink)) => Some(Some(*ink)),
        Some(_) => None,
    };
    if let Some(solid) = solid {
        // Unlike the other desktop backends this one INTERPOLATES an animated fill (DESIGN.md
        // §8.4): the fill is a SolidColorBrush we own, and XAML tweens brush color given
        // EnableDependentAnimation. A cleared background maps to fully transparent.
        let anim = XamlAnim::new(anim.filter(|_| solid.is_some()));
        // SAFETY: `h` is live per this function's contract; `anim` outlives the call.
        unsafe {
            ffi::day_xaml_container_animate_bg(
                h,
                argb(solid.unwrap_or(day_spec::Ink::CLEAR)),
                XamlAnim::ptr(anim.as_ref()),
            );
        }
        let dynamic = surface_is_dynamic(&surface.props);
        let kept = surface.clone();
        keep_inks(h, InkSlot::Surface, dynamic, move |h, palette| {
            // SAFETY: the handle is live (see `repaint_inks`) and this runs on the UI thread.
            unsafe { surface_colors(h, &kept, palette, false) };
        });
    } else {
        if !surface.styled {
            // SAFETY: `h` is live per this function's contract.
            unsafe { shape_surface(h, &surface.props) };
            surface.styled = true;
        }
        paint_surface(h, surface.clone(), false);
    }
    SURFACES.with(|m| m.borrow_mut().insert(h as usize, surface));
}

/// `ContainerPatch::Surface`: every styling field at once (docs/surfaces.md "Reactive
/// surfaces"), applied in place by reshaping the container as a styled surface. XAML cannot
/// animate a `CornerRadius`, so the change applies at once. A role surface (a section card, a
/// cover's ground) keeps its realize-time look.
///
/// # Safety
///
/// `h` is a live container handle and this runs on the UI thread.
unsafe fn patch_surface(h: *mut c_void, p: &ContainerProps) {
    let mut surface = SURFACES
        .with(|m| m.borrow().get(&(h as usize)).cloned())
        .unwrap_or_default();
    if surface.props.role.is_some() {
        return;
    }
    surface.props = ContainerProps {
        role: None,
        ..p.clone()
    };
    surface.styled = true;
    // SAFETY: `h` is live per this function's contract.
    unsafe { shape_surface(h, &surface.props) };
    SURFACES.with(|m| m.borrow_mut().insert(h as usize, surface.clone()));
    paint_surface(h, surface, false);
}

#[cfg(test)]
mod styled_surface_tests {
    use super::*;
    use day_spec::{Border, Color, Corners, LinearGradient, Shadow, SurfaceRole};

    fn plain() -> ContainerProps {
        ContainerProps {
            fill: Some(Color::rgb(0.0, 0.0, 1.0).into()),
            corner_radius: 12.0,
            clips: true,
            ..Default::default()
        }
    }

    #[test]
    fn plain_fill_and_uniform_corners_keep_the_plain_path() {
        assert!(!styled_surface(&ContainerProps::default()));
        assert!(!styled_surface(&plain()));
        // A corner selection with nothing to round is not a styled surface either.
        let square = ContainerProps {
            corner_radius: 0.0,
            corners: Corners::TOP,
            ..plain()
        };
        assert!(!styled_surface(&square));
    }

    #[test]
    fn each_new_property_takes_the_styled_path() {
        let border = ContainerProps {
            border: Some(Border::new(Color::BLACK, 2.0)),
            ..plain()
        };
        let gradient = ContainerProps {
            fill: Some(LinearGradient::vertical(Color::WHITE, Color::BLACK).into()),
            ..plain()
        };
        let shadow = ContainerProps {
            shadow: Some(Shadow::new(Color::BLACK, 4.0)),
            clips: false,
            ..plain()
        };
        let corners = ContainerProps {
            corners: Corners::TOP,
            ..plain()
        };
        for props in [border, gradient, shadow, corners] {
            assert!(styled_surface(&props));
        }
    }

    #[test]
    fn a_role_surface_keeps_its_theme_material() {
        let card = ContainerProps {
            role: Some(SurfaceRole::SectionCard),
            border: Some(Border::new(Color::BLACK, 2.0)),
            ..plain()
        };
        assert!(!styled_surface(&card));
    }

    #[test]
    fn gradient_stops_split_into_clamped_offsets_and_argb() {
        let (offsets, colors) = gradient_stops(
            &[
                (-0.5, Color::rgb(1.0, 0.0, 0.0).into()),
                (0.5, Color::rgba(0.0, 1.0, 0.0, 0.0).into()),
                (1.5, Color::rgb(0.0, 0.0, 1.0).into()),
            ],
            &day_spec::Palette::fallback(false),
        );
        assert_eq!(offsets, [0.0, 0.5, 1.0]);
        assert_eq!(colors, [0xffff_0000, 0x0000_ff00, 0xff00_00ff]);
    }

    #[test]
    fn radial_and_conic_fills_take_the_styled_path() {
        let stops = [(0.0, Color::WHITE), (1.0, Color::BLACK)];
        let radial = ContainerProps {
            fill: Some(
                day_spec::RadialGradient::new(day_spec::UnitPoint::CENTER, 0.5, stops).into(),
            ),
            ..plain()
        };
        let conic = ContainerProps {
            fill: Some(day_spec::ConicGradient::centered(day_spec::Angle::ZERO, stops).into()),
            ..plain()
        };
        assert!(styled_surface(&radial));
        assert!(styled_surface(&conic));
    }

    #[test]
    fn an_ink_resolves_per_palette_and_only_dynamic_surfaces_are_kept() {
        let pair = day_spec::Ink::adaptive(Color::rgb(1.0, 0.0, 0.0), Color::rgb(0.0, 0.0, 1.0));
        assert_eq!(
            ink_argb(pair, &day_spec::Palette::fallback(false)),
            0xffff_0000
        );
        assert_eq!(
            ink_argb(pair, &day_spec::Palette::fallback(true)),
            0xff00_00ff
        );
        assert!(!surface_is_dynamic(&plain()));
        let role = ContainerProps {
            border: Some(Border::new(day_spec::SystemColor::Separator, 1.0)),
            ..plain()
        };
        assert!(surface_is_dynamic(&role));
        assert_eq!(color_of_argb(0x80ff_0000).r, 1.0);
        assert!((color_of_argb(0x80ff_0000).a - 128.0 / 255.0).abs() < 1e-9);
    }

    #[test]
    fn every_role_names_a_theme_resource() {
        for role in day_spec::SystemColor::ALL {
            let (keys, alpha) = role_keys(role);
            assert_ne!(keys.len(), 0);
            assert!(alpha > 0.0 && alpha <= 1.0);
        }
    }
}

/// Per-row nav icon tints (docs/vectors.md) as one line-joined ARGB list, parallel to the rows.
/// `0` is the untinted row — fully transparent is not a color anyone can mean, and it keeps the
/// list positional so a row without a tint cannot shift the ones after it.
fn join_tints(tints: &[Option<day_spec::Ink>]) -> String {
    tints
        .iter()
        .map(|t| t.map_or(0, argb).to_string())
        .collect::<Vec<_>>()
        .join("\n")
}

/// A vector NAME's staged XAML geometry (docs/vectors.md), or `None` when the name is not a
/// vector or its art was outside the convertible subset — the caller then draws the raster.
pub(crate) fn vector_geometry(name: &str) -> Option<String> {
    let path = day_spec::resource::resolve_vector_xaml(name)?;
    std::fs::read_to_string(path).ok()
}

/// Per-row nav geometry, parallel to the rows. The specs are multi-line, and the FFI carries one
/// row per line, so each spec's newlines ride as `\x1f` (a unit separator cannot occur in path
/// data or a color) and the shim puts them back.
fn join_geoms(icons: &[Option<String>]) -> String {
    icons
        .iter()
        .map(|ic| {
            ic.as_deref()
                .and_then(vector_geometry)
                .map_or_default(|s| s.replace('\n', "\x1f"))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Resolve an image NAME to a `file:///` URI the XAML `BitmapImage` can load (§18.3).
///
/// Unpackaged Win32 + XAML has no MRT/`.pri` resource store (that path is packaged/MSIX-only), so
/// images resolve to the loose files `day build` stages next to the exe under `images/` then
/// `assets/`. The shared [`resolve_image_file`](day_spec::resource::resolve_image_file) does that
/// lookup (probing `DAY_IMAGE_ROOT`/`DAY_ASSET_ROOT` for dev/`day launch` runs, then the exe-relative
/// dirs, inferring the extension), exactly as the AppKit/GTK/Qt backends do. An unresolved name
/// yields `""`, which `day_xaml_image_new` renders as an empty placeholder — the prior behavior.
/// A nav-icon name → the bundled file's NAME (e.g. "`nav_controls`" → "`nav_controls.png`"), which the
/// shim loads as `ms-appx:///images/<file>` (staged by `stage_bundled_images`). Empty if unresolved.
fn icon_file_name(name: &str) -> String {
    day_spec::resource::resolve_image_file(name)
        .as_deref()
        .and_then(|p| p.file_name())
        .map_or_default(|n| n.to_string_lossy().into_owned())
}

fn image_uri(source: &str) -> String {
    // Pass the resolved NATIVE path to the shim, which reads the bytes and `SetSource`s a
    // BitmapImage — the system-XAML image loader does NOT accept `file://` (or bare-path) URIs (a
    // UWP restriction that carries into XAML Islands), so the old `file:///…` Uri silently loaded
    // nothing. An http(s) source (if ever resolved to one) is passed through and loaded as a Uri.
    match day_spec::resource::resolve_image_file(source) {
        Some(p) => p.to_string_lossy().into_owned(),
        None => String::new(),
    }
}

// Secondary-window event trampolines (docs/windows.md). Sizes arrive in points: the shim divides
// the client pixels by the window's DPI scale, as for `window_resized`.
extern "C" fn win_resized(node: u64, w: c_int, h: c_int) {
    ffi_guard::contain((), || {
        emit(
            day_spec::NodeId(node),
            Event::WindowResized(Size::new(f64::from(w), f64::from(h))),
        );
    });
}
extern "C" fn win_closed(node: u64) {
    ffi_guard::contain((), || emit(day_spec::NodeId(node), Event::WindowClosed));
}
/// The primary window's close — the same event a secondary window reports, addressed to the
/// root node day-core adopted it under (docs/windows.md close policy).
extern "C" fn primary_closed() {
    ffi_guard::contain((), || emit(day_spec::WINDOW_NODE, Event::WindowClosed));
}
/// The user flipped Windows between light and dark: re-read the setting into day's dark signal so
/// palette closures recolor live, the same way GTK's `StyleManager` `dark` notify drives it.
extern "C" fn appearance_changed() {
    ffi_guard::contain((), || {
        day_core::note_appearance_changed();
        repaint_inks();
    });
}
/// The user flipped Windows' "Show animations" switch: re-read it into day's reduce-motion gate
/// (docs/accessibility.md). The shim has already crossed from `UISettings`' thread-pool thread
/// to the UI thread, so this runs where the gate lives, like `appearance_changed`.
extern "C" fn motion_changed() {
    ffi_guard::contain((), day_core::note_motion_changed);
}
extern "C" fn win_focused(node: u64, active: c_int) {
    ffi_guard::contain((), || {
        emit(day_spec::NodeId(node), Event::WindowFocused(active != 0));
    });
}
/// A window's display state changed, or a request for one did not land (docs/windows.md "Window
/// properties"): `node` is the secondary window's root node, or `WINDOW_NODE` for the primary,
/// which the shim reports as `u64::MAX`.
extern "C" fn win_state(node: u64, state: c_int) {
    ffi_guard::contain((), || {
        let state = day_spec::WindowState::from_code(state);
        log::debug!("xaml: window state now {state:?}");
        emit(day_spec::NodeId(node), Event::WindowStateChanged(state));
    });
}
/// An overlay window's title bar now covers `top` DIPs of its content (docs/window-chrome.md):
/// the window's safe-area top inset. The content reads it while it builds, so the first report
/// has to land before that: a secondary window's comes from inside `open_window` and is written
/// straight away (only a signal write: safe inside the tree's borrow, its readers run at turn
/// end); the primary's comes before `ready` and seeds the first window's ambient. A later
/// primary change looks the root up in the tree, which the caller may hold, so it is posted.
extern "C" fn chrome_inset(node: u64, top: c_double) {
    ffi_guard::contain((), || {
        log::debug!("xaml: overlay title bar inset {top}");
        let insets = day_spec::Insets {
            top,
            ..Default::default()
        };
        if node != day_spec::WINDOW_NODE.0 {
            day_core::set_window_safe_area(day_core::id_to_rnode(NodeId(node)), insets);
        } else if !day_core::has_tree() {
            day_core::seed_safe_area(insets);
        } else {
            Xaml::post(Box::new(move || day_core::set_safe_area(insets)));
        }
    });
}

/// The app's id (Day.toml `[app] id`): `DAY_APP_ID` from `day launch`, else the value `day build`
/// baked into the binary, as day-core's remembered frames read it. Empty when neither has one.
fn app_id() -> String {
    std::env::var("DAY_APP_ID")
        .ok()
        .filter(|s| !s.is_empty())
        .or_else(|| option_env!("DAY_APP_ID").map(str::to_owned))
        .unwrap_or_default()
}

/// Launch arguments a second instance forwarded (docs/deep-links.md "Single-instance
/// forwarding"). Posted: this runs inside a sent message, which a nested pump can deliver while
/// day-core holds its tree.
extern "C" fn forwarded_args(data: *const c_char, len: c_int) {
    ffi_guard::contain((), || {
        if data.is_null() || len <= 0 {
            return;
        }
        // SAFETY: the shim passes `len` bytes it owns for the duration of this call.
        let bytes = unsafe { std::slice::from_raw_parts(data.cast::<u8>(), len as usize) };
        let args: Vec<String> = bytes
            .split(|b| *b == 0)
            .map(|a| String::from_utf8_lossy(a).into_owned())
            .collect();
        Xaml::post(Box::new(move || day_core::forward_launch_args(args)));
    });
}

/// Put the jump list's Tasks up (docs/deep-links.md "Launcher shortcuts"): the shortcuts the app
/// set while running first, then the ones Day.toml declares, each opening its route through
/// `--day-open-url`.
fn set_jump_tasks(dynamic: &[day_spec::LauncherShortcut]) {
    let id = app_id();
    let clean = |s: &str| s.replace(['\t', '\n'], " ");
    let spec = dynamic
        .iter()
        .map(|s| (s.route.clone(), s.label.clone()))
        .chain(
            day_core::shortcuts::launcher_shortcuts()
                .into_iter()
                .map(|(route, key)| (route.to_owned(), day_localization::t(key))),
        )
        .map(|(route, label)| {
            format!(
                "{}\t{}",
                clean(&label),
                clean(&day_core::launch_link(&route))
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    // SAFETY: a shim call without handles, on the UI thread (crate note "Unsafe calls").
    unsafe { ffi::day_xaml_set_jump_tasks(cstr(&id).as_ptr(), cstr(&spec).as_ptr()) };
}

/// Content-size limits for one window, in points; an absent bound is 0 (none) to the shim.
fn set_limits(win: *mut c_void, min: Option<Size>, max: Option<Size>) {
    let min = min.unwrap_or(Size::new(0.0, 0.0));
    let max = max.unwrap_or(Size::new(0.0, 0.0));
    // SAFETY: a live window token (crate note "Unsafe calls"), on the UI thread.
    unsafe { ffi::day_xaml_window_set_limits(win, min.width, min.height, max.width, max.height) };
}

/// A status item's click action or menu choice (docs/status-item.md): dispatched straight to
/// day-core, which needs no window to be open; `kind` 1 is the menu's Quit role.
extern "C" fn status_action(kind: c_int, id: u64) {
    ffi_guard::contain((), || {
        if kind == 1 {
            day_core::quit();
        } else {
            day_core::dispatch_menu_action(id);
        }
    });
}

/// `WindowOptions`' chrome fields as the shim takes them (docs/window-chrome.md).
fn window_chrome(options: &WindowOptions) -> ffi::DayXamlChrome {
    use day_spec::WindowPlacement as P;
    use day_spec::{WindowBackground as B, WindowChrome as C, WindowMaterial as M};
    let (background, material) = match options.background {
        B::Opaque => (0, 0),
        B::Transparent => (1, 0),
        B::Material(M::Window) => (2, 0),
        B::Material(M::Sidebar) => (2, 1),
        B::Material(M::Transient) => (2, 2),
    };
    let (placement, x, y) = match options.placement {
        P::Automatic => (0, 0.0, 0.0),
        P::Centered => (1, 0.0, 0.0),
        P::At(p) => (2, p.x, p.y),
    };
    ffi::DayXamlChrome {
        chrome: match options.chrome {
            C::Standard => 0,
            C::Overlay => 1,
            C::Frameless => 2,
        },
        background,
        material,
        shadow: c_int::from(options.shadow),
        resizable: c_int::from(options.resizable),
        placement,
        x,
        y,
    }
}

/// The area a presented cover has to fill: the whole client area, docked chrome included.
///
/// Read from the root element rather than from `LAST_WINDOW_SIZE`, which the resize callback
/// fills with the CONTENT size — what day's layout wants, and smaller than the window by exactly
/// the chrome a cover must hide. Falls back to the content size if the root has not been laid out
/// yet (a cover presented before the first frame), which is no worse than the old behavior.
/// A presented cover's place in a window `area` large: the whole area, or the bottom half for
/// a half sheet (docs/cover.md). Answers the y offset and the cover's own size.
fn cover_frame(cover: *mut c_void, area: Size) -> (f64, Size) {
    if COVER_HALF.with(|s| s.borrow().contains(&(cover as usize))) {
        let h = (area.height * 0.5).floor();
        (area.height - h, Size::new(area.width, h))
    } else {
        (0.0, area)
    }
}

fn cover_extent(window: *mut c_void) -> Size {
    let (mut w, mut h) = (0.0f64, 0.0f64);
    // SAFETY: `window` is a live window token or null for the primary; locals take the size.
    unsafe { ffi::day_xaml_window_chrome_size(window, &raw mut w, &raw mut h) };
    if w > 0.0 && h > 0.0 {
        Size::new(w, h)
    } else {
        LAST_WINDOW_SIZE.with(std::cell::Cell::get)
    }
}

extern "C" fn window_resized(w: c_int, h: c_int) {
    // The content size in points (DIPs): the shim divides the client pixels by the window's
    // DPI scale. Window creation still takes `WindowOptions::size` as pixels, so a window opens
    // smaller than asked above 100% scale, but day's layout and the XAML elements it places
    // agree at every scale.
    ffi_guard::contain((), || {
        let size = Size::new(f64::from(w), f64::from(h));
        LAST_WINDOW_SIZE.with(|c| c.set(size));
        emit(day_spec::WINDOW_NODE, Event::WindowResized(size));
        // Presented emulated covers track the WHOLE window, chrome included (docs/cover.md) —
        // `size` above is the content area, which is what day's layout wants and what a cover
        // must not be limited to. Null = the primary window (this callback carries no handle).
        let full = cover_extent(std::ptr::null_mut());
        COVERS.with(|c| {
            for (cover, node) in c.borrow().iter() {
                let (y, full) = cover_frame(*cover, full);
                // SAFETY: live shim handles on the UI thread (crate note "Unsafe calls").
                unsafe {
                    ffi::day_xaml_set_geometry(
                        *cover,
                        0,
                        y.round() as c_int,
                        full.width.round() as c_int,
                        full.height.round() as c_int,
                    );
                };
                emit(*node, Event::FrameChanged(full));
            }
        });
    });
}

extern "C" fn control_loaded(id: u64) {
    ffi_guard::contain((), || {
        let post = LOADED_MEASURES.with(|pending| {
            let mut pending = pending.borrow_mut();
            let first = pending.is_empty();
            pending.insert(id);
            first
        });
        if !post {
            return;
        }
        // Loaded can fire inside Measure/UpdateLayout while Day holds its tree borrow.
        // Defer, batch the invalidations, and retain only generational node ids: a control
        // may be removed before this runs, and its native address may already be reused.
        let boxed: Box<dyn FnOnce() + Send> = Box::new(|| {
            let nodes = LOADED_MEASURES.with(|p| std::mem::take(&mut *p.borrow_mut()));
            day_core::try_with_tree(|t| {
                for id in nodes {
                    let node = day_core::id_to_rnode(NodeId(id));
                    if t.node_exists(node) {
                        t.mark_needs_measure(node);
                    }
                }
                t.layout_if_needed();
            });
        });
        let data = Box::into_raw(Box::new(boxed)).cast::<c_void>();
        // SAFETY: `day_xaml_post` takes ownership of `data` and hands it to `run_posted` once, on
        // the UI thread; it locks, so any thread may call it.
        unsafe { ffi::day_xaml_post(run_posted, data) };
    });
}

extern "C" fn run_posted(data: *mut c_void) {
    // The posted-closure trampoline runs arbitrary Rust (deferred emits, list populates) —
    // contained like every other FFI entry (day-spec's ffi_guard).
    // SAFETY: `data` is the `Box` that `post` or a `day_xaml_post` caller leaked, and the shim
    // passes it here exactly once.
    let f: Box<Box<dyn FnOnce() + Send>> = unsafe { Box::from_raw(data.cast()) };
    ffi_guard::contain((), f);
}

// A native modal answered (docs/dialogs.md): the shim reports (req, tag, index, text); decode into a
// PresentResult and route it to the window node, where day-core's executor resolves the future.
extern "C" fn present_cb(req: u64, tag: c_int, index: i64, text: *const c_char) {
    ffi_guard::contain((), || {
        let text = if text.is_null() {
            String::new()
        } else {
            // SAFETY: a non-null string from the shim is NUL-terminated (a `c_str()`) and lives for
            // the call.
            unsafe { CStr::from_ptr(text) }
                .to_string_lossy()
                .into_owned()
        };
        let result = day_spec::present::PresentResult::decode(tag, index, text);
        emit(day_spec::WINDOW_NODE, Event::PresentResult { req, result });
    });
}

// A native pointer recognizer fired (docs/shapes.md). Phase codes match the shim's
// day_xaml_enable_gesture: 0 Tap, 1/2/3 Drag Began/Changed/Ended, 4 LongPress, 5/6/7 Pinch
// Began/Changed/Ended, 8 Pan, 10/11/12 Hover, 13/14/15 Rotate Began/Changed/Ended. `x,y` are the
// node-local location; `tx,ty` the cumulative drag translation, or for a pinch `tx` the scale
// (cumulative since Began for a manipulation, the tick's own factor for a lone ctrl+wheel
// Changed), for a rotation `tx` the cumulative radians, for a pan the tick's delta
// (docs/canvas.md "Zoom and pan").
extern "C" fn on_gesture(
    id: u64,
    phase: c_int,
    x: c_double,
    y: c_double,
    tx: c_double,
    ty: c_double,
) {
    use day_spec::DragPhase;
    ffi_guard::contain((), || {
        let at = Point::new(x, y);
        let ev = match phase {
            0 => Event::Tap(at),
            4 => Event::LongPress(at),
            16 => Event::DoubleTap(at),
            17 | 18 => Event::Press {
                pressed: phase == 17,
                location: at,
            },
            // The manipulation's own release velocity, already in DIPs per second.
            19 => Event::GestureVelocity {
                kind: day_spec::GestureKind::Drag,
                velocity: Point::new(tx, ty),
            },
            5..=7 => Event::Pinch {
                phase: match phase {
                    5 => DragPhase::Began,
                    7 => DragPhase::Ended,
                    _ => DragPhase::Changed,
                },
                scale: tx,
                location: at,
            },
            13..=15 => Event::Rotate {
                phase: match phase {
                    13 => DragPhase::Began,
                    15 => DragPhase::Ended,
                    _ => DragPhase::Changed,
                },
                rotation: tx,
                location: at,
            },
            8 => Event::Pan {
                phase: DragPhase::Changed,
                delta: Point::new(tx, ty),
                location: at,
            },
            10..=12 => Event::Hover {
                phase: match phase {
                    10 => DragPhase::Began,
                    12 => DragPhase::Ended,
                    _ => DragPhase::Changed,
                },
                location: at,
            },
            1 => Event::Drag {
                phase: DragPhase::Began,
                location: at,
                translation: Point::ZERO,
            },
            3 => Event::Drag {
                phase: DragPhase::Ended,
                location: at,
                translation: Point::new(tx, ty),
            },
            _ => Event::Drag {
                phase: DragPhase::Changed,
                location: at,
                translation: Point::new(tx, ty),
            },
        };
        emit(NodeId(id), ev);
    });
}

/// The touches recognizer's report (`day_xaml_set_touches_cb`): every contact on the node as
/// `"id,phase,x,y,pressure,kind;…"`.
extern "C" fn on_touches(id: u64, encoded: *const c_char) {
    ffi_guard::contain((), || {
        if encoded.is_null() {
            return;
        }
        // SAFETY: the shim passes a NUL-terminated string that outlives the call.
        let encoded = unsafe { CStr::from_ptr(encoded) }.to_string_lossy();
        let touches = parse_touches(&encoded);
        if !touches.is_empty() {
            emit(NodeId(id), Event::Touches(touches));
        }
    });
}

/// The shim's touches wire, contact by contact; a malformed contact is skipped.
fn parse_touches(encoded: &str) -> Vec<day_spec::Touch> {
    use day_spec::{Touch, TouchPhase};
    encoded
        .split(';')
        .filter_map(|contact| {
            let mut f = contact.split(',');
            let id = f.next()?.parse::<u64>().ok()?;
            let phase = match f.next()?.parse::<u8>().ok()? {
                0 => TouchPhase::Began,
                1 => TouchPhase::Moved,
                2 => TouchPhase::Stationary,
                3 => TouchPhase::Ended,
                _ => TouchPhase::Cancelled,
            };
            let x = f.next()?.parse::<f64>().ok()?;
            let y = f.next()?.parse::<f64>().ok()?;
            let pressure = f.next()?.parse::<f64>().ok()?;
            let kind = pointer_kind(f.next()?.parse::<c_int>().ok()?);
            Some(
                Touch::new(id, phase, Point::new(x, y))
                    .with_pressure(pressure)
                    .with_kind(kind),
            )
        })
        .collect()
}

/// The shim's input-kind code: 0 touch, 1 mouse, 2 stylus.
fn pointer_kind(code: c_int) -> day_spec::PointerKind {
    match code {
        0 => day_spec::PointerKind::Touch,
        2 => day_spec::PointerKind::Stylus,
        _ => day_spec::PointerKind::Mouse,
    }
}

/// A scroll view's realize-time preferences (docs/scroll.md): hidden bars, snapping, zoom and
/// the reports the app asked for. `bounce` stays the platform's: a `ScrollViewer` has no
/// switch for its overscroll.
#[cfg(feature = "winui")]
fn configure_scroll(sv: *mut c_void, id: NodeId, p: &day_spec::props::ScrollProps) {
    use day_spec::props::{ScrollIndicators, ScrollSnap};
    let (snap, interval) = match p.snap {
        ScrollSnap::None => (0, 0.0),
        ScrollSnap::Page => (1, 0.0),
        ScrollSnap::Interval(points) => (2, points),
    };
    let (zoom_min, zoom_max) = p.zoom.map_or((0.0, 0.0), |z| (z.min, z.max));
    // SAFETY: live shim handles on the UI thread (crate note "Unsafe calls").
    unsafe {
        ffi::day_xaml_scroll_configure(
            sv,
            id.0,
            c_int::from(p.indicators == ScrollIndicators::Hidden),
            snap,
            interval,
            zoom_min,
            zoom_max,
            c_int::from(p.track_offset),
            c_int::from(p.track_phase),
            on_scroll_event,
        );
    }
}

/// System XAML keeps its scroll view as realized: the preferences above are WinUI's.
#[cfg(not(feature = "winui"))]
fn configure_scroll(_sv: *mut c_void, _id: NodeId, _p: &day_spec::props::ScrollProps) {}

/// A scroll view's report (`day_xaml_scroll_configure`): kind 0 the offset, 1 the phase, 2 the
/// zoom scale.
#[cfg(feature = "winui")]
extern "C" fn on_scroll_event(id: u64, kind: c_int, a: c_double, b: c_double) {
    ffi_guard::contain((), || {
        let event = match kind {
            0 => Event::ScrollChanged(Point::new(a, b)),
            1 => Event::ScrollPhase(match a as i32 {
                1 => day_spec::ScrollPhase::Dragging,
                2 => day_spec::ScrollPhase::Coasting,
                _ => day_spec::ScrollPhase::Idle,
            }),
            _ => Event::ScrollZoomed(a),
        };
        emit(NodeId(id), event);
    });
}

/// Windows' "Text size" changed; XAML has re-scaled its text already (docs/text.md).
extern "C" fn text_scale_changed() {
    ffi_guard::contain((), day_core::note_text_size_changed);
}

/// The device behind the latest pointer input changed (docs/gestures.md "Input kind").
extern "C" fn on_pointer_kind(code: c_int) {
    ffi_guard::contain((), || {
        emit(
            day_spec::WINDOW_NODE,
            Event::PointerKindChanged(pointer_kind(code)),
        );
    });
}

#[cfg(test)]
mod touches_tests {
    use super::*;

    #[test]
    fn the_wire_reads_every_contact() {
        let t = parse_touches("0,0,1.500,2.000,1.0000,1;7,3,3.000,4.000,0.5000,0");
        assert_eq!(t.len(), 2);
        assert_eq!(t[0].id, 0);
        assert_eq!(t[0].phase, day_spec::TouchPhase::Began);
        assert_eq!(t[0].location, Point::new(1.5, 2.0));
        assert_eq!(t[0].kind, day_spec::PointerKind::Mouse);
        assert_eq!(t[1].id, 7);
        assert_eq!(t[1].phase, day_spec::TouchPhase::Ended);
        assert!((t[1].pressure - 0.5).abs() < 1e-9);
        assert_eq!(t[1].kind, day_spec::PointerKind::Touch);
    }

    #[test]
    fn a_malformed_contact_is_skipped() {
        let t = parse_touches("x;1,1,0,0,1,2;");
        assert_eq!(t.len(), 1);
        assert_eq!(t[0].kind, day_spec::PointerKind::Stylus);
        assert_eq!(t[0].phase, day_spec::TouchPhase::Moved);
    }
}

impl Platform for Xaml {
    // One backend serves both targets; `winui` is its WinUI 3 build (docs/winui.md).
    const TARGET: &'static str = if cfg!(feature = "winui") {
        "windows-winui"
    } else {
        "windows-xaml"
    };
    const TOOLKIT: &'static str = if cfg!(feature = "winui") {
        "winui"
    } else {
        "xaml"
    };

    fn run(mut self, options: WindowOptions, ready: Box<dyn FnOnce(Self, WinHandle, Size)>) {
        // SAFETY: the window and callbacks are installed on this thread, which becomes the UI
        // thread; every string and `chrome` outlive their calls, and every callback is `extern
        // "C"`.
        unsafe {
            let (min_w, min_h) = options
                .min_size
                .map_or((0, 0), |s| (s.width as c_int, s.height as c_int));
            // One process per app (docs/deep-links.md "Single-instance forwarding"): a second
            // launch hands its arguments to the running one and ends here, before any window.
            ffi::day_xaml_set_forward_cb(forwarded_args);
            if ffi::day_xaml_claim_instance(cstr(&app_id()).as_ptr()) == 0 {
                std::process::exit(0);
            }
            // The app's tint (`Day.toml [app] tint`), which the Application states as it is
            // constructed with the window.
            if let Some(tint) = day_core::app_tint() {
                ffi::day_xaml_set_tint(accent_ramp(tint).as_ptr());
            }
            // Before the window exists: an overlay primary reports its inset as it lays out.
            ffi::day_xaml_set_chrome_inset_cb(chrome_inset);
            let chrome = window_chrome(&options);
            let win = ffi::day_xaml_window_new(
                cstr(&options.title).as_ptr(),
                options.size.width as c_int,
                options.size.height as c_int,
                min_w,
                min_h,
                &raw const chrome,
            );
            if win.is_null() {
                log::error!(
                    "day-toolkit-winui: could not create the XAML window (see error above)"
                );
                return;
            }
            self.window = win;
            // Bundled fonts (§18.4): stage every file into `<exe>/fonts/` before the app builds its
            // tree, so `Font::Custom` families resolve via `ms-appx:///fonts/…` inside XAML.
            stage_bundled_fonts();
            // Nav icons load as ms-appx BitmapIcons, so stage the project's images/ next to the exe.
            stage_bundled_images();
            // Taskbar/title icon (§18.2): the .ico `day launch` resolved from icons/windows/.
            if let Ok(icon) = std::env::var("DAY_APP_ICON") {
                ffi::day_xaml_set_app_icon(win, cstr(&icon).as_ptr());
            }
            // A maximum (the minimum alone keeps the shim's original WindowOptions path).
            if options.max_size.is_some() {
                set_limits(win, options.min_size, options.max_size);
            }
            ffi::day_xaml_set_status_cb(status_action);
            // COM is up with the window; the catalog was installed before `run`.
            set_jump_tasks(&[]);
            ffi::day_xaml_set_menu_cb(on_menu_action);
            ffi::day_xaml_label_link_cb(on_link);
            ffi::day_xaml_set_toolbar_cb(toolbar::on_toolbar_value);
            ffi::day_xaml_set_lifecycle_cb(on_lifecycle);
            ffi::day_xaml_set_touches_cb(on_touches);
            ffi::day_xaml_set_pointer_kind_cb(on_pointer_kind);
            ffi::day_xaml_watch_text_scale(text_scale_changed);
            ffi::day_xaml_set_present_cb(present_cb);
            // Before `ready`: the app's first build may already ask for a window state.
            ffi::day_xaml_set_window_state_cb(win_state);
            let root = ffi::day_xaml_window_root(win);
            self.primary_root = root;
            ready(self, WinHandle(root), options.size);
            ffi::day_xaml_window_on_resize(win, window_resized);
            ffi::day_xaml_set_primary_closed_cb(primary_closed);
            ffi::day_xaml_set_appearance_cb(appearance_changed);
            ffi::day_xaml_watch_reduce_motion(motion_changed);
            ffi::day_xaml_set_window_events_cb(win_resized, win_closed, win_focused);
            ffi::day_xaml_window_show(win);
            ffi::day_xaml_run(win);
        }
    }

    fn post(f: Box<dyn FnOnce() + Send>) {
        let data = Box::into_raw(Box::new(f)).cast::<c_void>();
        // SAFETY: `day_xaml_post` takes ownership of `data` and hands it to `run_posted` once, on
        // the UI thread; it locks, so any thread may call it.
        unsafe { ffi::day_xaml_post(run_posted, data) };
    }

    fn post_delayed(ms: u32, f: Box<dyn FnOnce() + Send>) {
        // The timer door behind `day::sleep` (docs/async.md): a Win32 timer on the UI thread's
        // message queue (the shim hops there first), no helper thread. `SetTimer` caps a delay
        // at USER_TIMER_MAXIMUM (0x7FFFFFFF ms); a longer one runs as a chain of timers.
        const STEP: u32 = 0x7FFF_FFFF;
        if ms > STEP {
            Self::post_delayed(STEP, Box::new(move || Self::post_delayed(ms - STEP, f)));
            return;
        }
        let data = Box::into_raw(Box::new(f)).cast::<c_void>();
        // SAFETY: `day_xaml_post_delayed` takes ownership of `data` and hands it to `run_posted`
        // once, on the UI thread; it posts through the locking `day_xaml_post`.
        unsafe { ffi::day_xaml_post_delayed(ms, run_posted, data) };
    }
}
