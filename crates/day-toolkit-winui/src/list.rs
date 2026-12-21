// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0
//! WinUI `ItemsRepeater` owns realization, layout and the physical cell pool.
//! Native layout only schedules work: `ListSource` pulls run outside day-core borrows.
//! A sectioned list (docs/list.md "Sections") hands the shim its header rows, which it keeps
//! out of selection and keyboard travel, and binds one extra cell: the shim's pinned copy of
//! the current section's header.
use super::*;
use day_spec::{ListScroll, ListSource, RowAlign, SwipeEdge};

#[derive(Clone, Copy)]
struct Binding {
    row: usize,
    generation: u64,
    token: u64,
    width: f64,
}

/// What the pinned header cell holds.
#[derive(Clone, Copy)]
struct Pinned {
    cell: usize,
    row: usize,
    token: u64,
    width: f64,
}

struct Entry {
    node: NodeId,
    props: ListProps,
    source: Option<ListSource>,
    active: HashMap<usize, Binding>,
    selected: BTreeSet<usize>,
    anchor: Option<usize>,
    posted: bool,
    /// Since when a pass has been owed without a break (`settled`): set when one is posted
    /// and cleared when a pass ends with none posted after it.
    owed_since: Option<std::time::Instant>,
    /// Row scrolls posted and not yet handed to the shim (`settled`).
    scrolls: u32,
    reload: bool,
    frame: Size,
    pinned: Option<Pinned>,
}

/// How long a list that keeps asking for another pass holds `ui_idle` (`settled`).
const OWED_FOR: std::time::Duration = std::time::Duration::from_secs(1);

thread_local! {
    static LISTS: RefCell<HashMap<usize, Entry>> = RefCell::new(HashMap::new());
}

fn source(host: usize) -> Option<ListSource> {
    LISTS.with(|m| m.borrow().get(&host)?.source.clone())
}

fn is_header(source: &ListSource, row: usize) -> bool {
    source.is_header.as_ref().is_some_and(|f| f(row))
}

/// A list's header, footer, empty state or padding row (docs/list.md "Supplementary rows").
fn is_supplement(source: &ListSource, row: usize) -> bool {
    source.is_supplement.as_ref().is_some_and(|f| f(row))
}

/// A row that is never selected, activated or given row chrome: a section header or a
/// supplementary row.
fn is_bare(source: &ListSource, row: usize) -> bool {
    is_header(source, row) || is_supplement(source, row)
}

extern "C" fn changed(host: *mut c_void) {
    ffi_guard::contain((), || schedule(host as usize, false));
}

/// The reader started scrolling the list themselves (docs/list.md "Following the end"): the
/// shim calls this for the wheel, a touch or pen pan, the scroll bar and the scrolling keys,
/// never for the list's own scrolls.
extern "C" fn reader(host: *mut c_void) {
    ffi_guard::contain((), || {
        if let Some(report) = source(host as usize).and_then(|s| s.reader_scroll) {
            report();
        }
    });
}

pub(super) fn new(node: NodeId, props: &ListProps) -> *mut c_void {
    let pitch = match props.row_height {
        RowHeight::Uniform(h) => h.max(1.0),
        RowHeight::Automatic => 44.0,
    };
    // SAFETY: a new list host on the UI thread; every callback is `extern "C"` and lives for the
    // program.
    let host = unsafe {
        ffi::day_winui_list_new(
            pitch,
            props.selectable.into(),
            props.activatable.into(),
            props.reorderable.into(),
            changed,
            selected,
            offer,
            action,
            can_move,
            moved,
            reader,
        )
    };
    LISTS.with(|m| {
        m.borrow_mut().insert(
            host as usize,
            Entry {
                node,
                props: props.clone(),
                source: None,
                active: HashMap::new(),
                selected: BTreeSet::new(),
                anchor: None,
                posted: false,
                owed_since: None,
                scrolls: 0,
                reload: false,
                frame: Size::default(),
                pinned: None,
            },
        );
    });
    host
}

pub(super) fn attach(host: &WinHandle, source: ListSource) {
    LISTS.with(|m| {
        if let Some(e) = m.borrow_mut().get_mut(&(host.0 as usize)) {
            e.source = Some(source);
        }
    });
    schedule(host.0 as usize, true);
}

pub(super) fn release(host: usize) {
    if let Some(e) = LISTS.with(|m| m.borrow_mut().remove(&host)) {
        // day-core disposes adopted row scopes; the native factory owns their handles. The
        // pinned header's cell is the list's own, so say goodbye to it here.
        if let (Some(source), Some(pinned)) = (&e.source, e.pinned) {
            (source.release)(pinned.cell as *mut c_void);
        }
        // SAFETY: `host` is this list's live handle: `release` runs this before `day_xaml_delete`.
        unsafe { ffi::day_winui_list_forget(host as *mut c_void) };
    }
}

pub(super) fn frame(host: &WinHandle, frame: Rect) {
    let changed = LISTS.with(|m| {
        let mut m = m.borrow_mut();
        let Some(e) = m.get_mut(&(host.0 as usize)) else {
            return false;
        };
        let changed = e.frame != frame.size;
        e.frame = frame.size;
        changed
    });
    if changed {
        // SAFETY: live shim handles on the UI thread (crate note "Unsafe calls").
        unsafe { ffi::day_winui_list_frame(host.0, frame.size.width, frame.size.height) };
        schedule(host.0 as usize, false);
    }
}

pub(super) fn patch(host: &WinHandle, patch: &ListPatch) {
    match patch {
        ListPatch::Reload | ListPatch::Splice(_) => schedule(host.0 as usize, true),
        ListPatch::ScrollToEnd => scroll(host.0 as usize, None, RowAlign::End, false),
        ListPatch::ScrollToRow(row) => {
            scroll(host.0 as usize, Some(*row), RowAlign::Start, false);
        }
        ListPatch::Selected(rows) => {
            LISTS.with(|m| {
                if let Some(e) = m.borrow_mut().get_mut(&(host.0 as usize)) {
                    e.selected = rows.iter().copied().collect();
                    e.anchor = rows.last().copied();
                }
            });
            paint_selection(host.0 as usize);
        }
        ListPatch::RowSizeInvalidated { .. } => schedule(host.0 as usize, false),
        ListPatch::Editing(_) => {}
    }
}

/// A row scroll with an alignment, animated or not (`Toolkit::list_scroll`, docs/list.md).
/// Queued behind the row updates already posted, so a scroll to a row a splice just added
/// finds it.
pub(super) fn list_scroll(host: &WinHandle, to: ListScroll) {
    scroll(host.0 as usize, to.row, to.align, to.animated);
}

fn scroll(host: usize, row: Option<usize>, align: RowAlign, animated: bool) {
    let node = LISTS.with(|m| m.borrow().get(&host).map(|e| e.node));
    let align = match align {
        RowAlign::Nearest => 0,
        RowAlign::Start => 1,
        RowAlign::Center => 2,
        RowAlign::End => 3,
    };
    LISTS.with(|m| {
        if let Some(e) = m.borrow_mut().get_mut(&host) {
            e.scrolls += 1;
        }
    });
    Xaml::post(Box::new(move || {
        let current = LISTS.with(|m| {
            let mut m = m.borrow_mut();
            let e = m.get_mut(&host)?;
            e.scrolls = e.scrolls.saturating_sub(1);
            Some(e.node)
        });
        if current != node || node.is_none() {
            return;
        }
        // SAFETY: `host` is still this list (its entry holds `node`), on the UI thread
        // (crate note "Unsafe calls").
        unsafe {
            ffi::day_winui_list_scroll_to(
                host as *mut c_void,
                row.map_or(-1, |r| r.min(i32::MAX as usize) as i32),
                align,
                c_int::from(animated),
            );
        };
        schedule(host, false);
    }));
}

fn schedule(host: usize, reload: bool) {
    let node = LISTS.with(|m| {
        let mut m = m.borrow_mut();
        let e = m.get_mut(&host)?;
        e.reload |= reload;
        if e.posted {
            return None;
        }
        e.posted = true;
        e.owed_since.get_or_insert_with(std::time::Instant::now);
        Some(e.node)
    });
    if let Some(node) = node {
        Xaml::post(Box::new(move || fill(host, node)));
    }
}

fn fill(host: usize, node: NodeId) {
    let work = LISTS.with(|m| {
        let mut m = m.borrow_mut();
        let e = m.get_mut(&host)?;
        if e.node != node {
            return None;
        }
        e.posted = false;
        if e.source.is_none() {
            e.owed_since = None;
        }
        Some((
            e.source.clone()?,
            std::mem::take(&mut e.reload),
            e.active.clone(),
            e.props.row_height,
        ))
    });
    let Some((source, reload, previous, height)) = work else {
        return;
    };
    let raw = host as *mut c_void;
    if reload {
        let len = (source.len)().min(i32::MAX as usize);
        if let Some(is_header) = &source.is_header {
            // Before the reload, so the factory pools the new rows by kind.
            let headers: Vec<i32> = (0..len)
                .filter(|r| is_header(*r))
                .map(|r| r as i32)
                .collect();
            // SAFETY: `host` is still this list (its entry holds `node`), on the UI thread;
            // `headers` outlives the call, which copies it.
            unsafe { ffi::day_winui_list_headers(raw, headers.as_ptr(), headers.len() as i32) };
        }
        if let Some(is_supplement) = &source.is_supplement {
            let plain: Vec<i32> = (0..len)
                .filter(|r| is_supplement(*r))
                .map(|r| r as i32)
                .collect();
            // SAFETY: `host` is still this list (its entry holds `node`), on the UI thread;
            // `plain` outlives the call, which copies it.
            unsafe { ffi::day_winui_list_plain(raw, plain.as_ptr(), plain.len() as i32) };
        }
        // SAFETY: `host` is still this list (its entry holds `node`), on the UI thread
        // (crate note "Unsafe calls").
        unsafe { ffi::day_winui_list_reload(raw, len as i32) };
    }
    // SAFETY: `host` is still this list (its entry holds `node`), on the UI thread
    // (crate note "Unsafe calls").
    unsafe { ffi::day_winui_list_layout(raw) };
    // SAFETY: `host` is still this list; a null buffer with capacity 0 only counts the cells.
    let count = unsafe { ffi::day_winui_list_cells(raw, std::ptr::null_mut(), 0) }.max(0) as usize;
    let mut cells = vec![
        ffi::DayWinuiListCell {
            cell: std::ptr::null_mut(),
            row: -1,
            generation: 0,
            width: 0.0,
            visible: 0
        };
        count
    ];
    // SAFETY: `cells` holds `count` entries and the shim writes at most `count` of them.
    unsafe { ffi::day_winui_list_cells(raw, cells.as_mut_ptr(), count as i32) };
    let live: HashMap<usize, _> = cells
        .iter()
        .filter(|c| c.row >= 0)
        .map(|c| (c.cell as usize, c))
        .collect();
    let len = (source.len)();
    // A cell still placed at a row past a shrunk source is no row of the list's any more: its
    // row is released here, or it would answer for that row until the cell is reused.
    for (&cell, old) in &previous {
        if live.get(&cell).is_none_or(|c| {
            c.generation != old.generation || c.row as usize != old.row || old.row >= len
        }) {
            (source.recycle)(cell as *mut c_void);
        }
    }
    let mut active = HashMap::new();
    let mut first = None;
    let mut last = None;
    for c in cells.into_iter().filter(|c| c.row >= 0 && c.width > 0.0) {
        let row = c.row as usize;
        if row >= len {
            continue;
        }
        let token = (source.token_at)(row);
        let old = previous.get(&(c.cell as usize));
        let rebind = reload
            || old.is_none_or(|b| b.row != row || b.generation != c.generation || b.token != token);
        if rebind {
            (source.bind_row)(row, c.cell);
        }
        if rebind || old.is_none_or(|b| (b.width - c.width).abs() > 0.25) {
            (source.layout_cell)(c.cell, c.width);
        }
        // A header sizes to its content even among uniform rows.
        let measured = match height {
            RowHeight::Uniform(h) if !is_bare(&source, row) => h.max(1.0),
            _ => (source.cell_height)(c.cell).max(1.0),
        };
        // SAFETY: `host` is still this list and `c.cell` one of its cells, as the shim just listed
        // them.
        unsafe { ffi::day_winui_list_cell_size(raw, c.cell, c.generation, c.width, measured) };
        active.insert(
            c.cell as usize,
            Binding {
                row,
                generation: c.generation,
                token,
                width: c.width,
            },
        );
        if c.visible != 0 {
            first = Some(first.map_or(row, |f: usize| f.min(row)));
            last = Some(last.map_or(row, |l: usize| l.max(row)));
        }
        if rebind {
            offer(raw, c.cell, c.row);
        }
    }
    LISTS.with(|m| {
        if let Some(e) = m.borrow_mut().get_mut(&host).filter(|e| e.node == node) {
            e.active = active;
        }
    });
    if source.is_header.is_some() {
        pin(host, node, &source, reload);
    }
    paint_selection(host);
    if let Some(report) = &source.viewport {
        // The rows in view and the distance from the viewport's bottom to the content's
        // (docs/list.md "Visible rows"), after every scroll step, resize and reload.
        if let (Some(first), Some(last)) = (first, last) {
            let (mut extent, mut offset, mut viewport) = (0.0, 0.0, 0.0);
            // SAFETY: `host` is still this list (its entry holds `node`), on the UI thread;
            // the three out-pointers are locals.
            unsafe {
                ffi::day_winui_list_metrics(
                    raw,
                    &raw mut extent,
                    &raw mut offset,
                    &raw mut viewport,
                );
            };
            report(day_spec::ListViewport {
                first,
                last: last.max(first),
                end_distance: (extent - offset - viewport).max(0.0),
            });
        }
    } else if let (Some(report), Some(first)) = (&source.first_visible, first) {
        report(first);
    }
    // Settled, unless this pass asked for another (a bind that changed a row's height).
    LISTS.with(|m| {
        if let Some(e) = m.borrow_mut().get_mut(&host).filter(|e| !e.posted) {
            e.owed_since = None;
        }
    });
}

/// Whether every list has settled (`Toolkit::ui_idle`, docs/list.md "Visible rows"): no row
/// scroll waiting for its turn or still on its way to its row, and no pass of row binds and
/// viewport report still posted. Until then the app reads the rows a list showed before. A list
/// that keeps asking for another pass stops counting after [`OWED_FOR`], and the shim bounds
/// its scrolls the same way, so nothing here can hold a script for good.
pub(super) fn settled() -> bool {
    let Some(hosts) = LISTS.with(|m| {
        let m = m.borrow();
        let owed = m.values().any(|e| {
            e.scrolls > 0 || (e.posted && e.owed_since.is_some_and(|t| t.elapsed() < OWED_FOR))
        });
        (!owed).then(|| m.keys().copied().collect::<Vec<_>>())
    }) else {
        return false;
    };
    hosts
        .into_iter()
        // SAFETY: `host` is a key of `LISTS`, so a live list, on the UI thread.
        .all(|host| unsafe { ffi::day_winui_list_settling(host as *mut c_void) } == 0)
}

/// Bind the shim's pinned header cell to the header it asks for, and keep its height current.
fn pin(host: usize, node: NodeId, source: &ListSource, reload: bool) {
    let raw = host as *mut c_void;
    let (mut cell, mut width) = (std::ptr::null_mut(), 0.0);
    // SAFETY: `host` is still this list; `cell` and `width` are locals the shim writes.
    let want = unsafe { ffi::day_winui_list_pinned(raw, &raw mut cell, &raw mut width) };
    if want < 0 || cell.is_null() || width <= 0.0 || want as usize >= (source.len)() {
        return;
    }
    let row = want as usize;
    if !is_header(source, row) {
        return;
    }
    let token = (source.token_at)(row);
    let old = LISTS.with(|m| m.borrow().get(&host).and_then(|e| e.pinned));
    let rebind = reload || old.is_none_or(|p| p.row != row || p.token != token);
    if rebind {
        // The copy carries no element ids: lookups of a header's id find the real row.
        (source.bind_pinned)(row, cell);
    }
    if rebind || old.is_none_or(|p| (p.width - width).abs() > 0.25) {
        (source.layout_cell)(cell, width);
    }
    let height = (source.cell_height)(cell).max(1.0);
    // SAFETY: `host` is still this list (its entry holds `node`), on the UI thread
    // (crate note "Unsafe calls").
    unsafe { ffi::day_winui_list_pinned_bound(raw, want, width, height) };
    LISTS.with(|m| {
        if let Some(e) = m.borrow_mut().get_mut(&host).filter(|e| e.node == node) {
            e.pinned = Some(Pinned {
                cell: cell as usize,
                row,
                token,
                width,
            });
        }
    });
}

fn paint_selection(host: usize) {
    let rows = LISTS.with(|m| {
        m.borrow()
            .get(&host)
            .map(|e| e.selected.iter().map(|r| *r as i32).collect::<Vec<_>>())
    });
    if let Some(rows) = rows {
        // SAFETY: `host` is a key of `LISTS`, so a live list; `rows` outlives the call, which
        // copies it.
        unsafe {
            ffi::day_winui_list_select(host as *mut c_void, rows.as_ptr(), rows.len() as i32);
        };
    }
}

extern "C" fn selected(host: *mut c_void, row: i32, modifiers: i32) {
    ffi_guard::contain((), || {
        let Some(source) = source(host as usize) else {
            return;
        };
        let len = (source.len)();
        // Headers and supplementary rows are never selected or activated (docs/list.md).
        if row >= 0 && is_bare(&source, row as usize) {
            return;
        }
        let event = LISTS.with(|m| {
            let mut m = m.borrow_mut();
            let e = m.get_mut(&(host as usize))?;
            if modifiers == 4 {
                return (e.props.activatable && row >= 0 && (row as usize) < len)
                    .then_some((e.node, Event::ListActivated(row as usize)));
            }
            if !e.props.selectable {
                return None;
            }
            if modifiers == 16 && e.props.multi_select {
                e.selected = (0..len).filter(|r| !is_bare(&source, *r)).collect();
            } else if row < 0 || row as usize >= len {
                return None;
            } else {
                let row = row as usize;
                if modifiers == 64 {
                    e.selected.remove(&row);
                } else if modifiers == 32 {
                    if !e.props.multi_select {
                        e.selected.clear();
                    }
                    e.selected.insert(row);
                    e.anchor = Some(row);
                } else if e.props.multi_select && modifiers & 2 != 0 {
                    let anchor = e.anchor.unwrap_or(row).min(len.saturating_sub(1));
                    e.selected = (anchor.min(row)..=anchor.max(row))
                        .filter(|r| !is_bare(&source, *r))
                        .collect();
                } else if e.props.multi_select && modifiers & 1 != 0 {
                    if !e.selected.remove(&row) {
                        e.selected.insert(row);
                    }
                    e.anchor = Some(row);
                } else {
                    e.selected = BTreeSet::from([row]);
                    e.anchor = Some(row);
                }
            }
            Some((
                e.node,
                if e.props.multi_select {
                    Event::SelectionSet(e.selected.iter().map(|r| *r as i64).collect())
                } else {
                    Event::SelectionChanged(e.selected.first().map_or(-1, |r| *r as i64))
                },
            ))
        });
        paint_selection(host as usize);
        if let Some((node, event)) = event {
            emit(node, event);
        }
    });
}

extern "C" fn offer(host: *mut c_void, cell: *mut c_void, row: i32) {
    ffi_guard::contain((), || {
        let Some(source) = source(host as usize) else {
            return;
        };
        if row < 0 || row as usize >= (source.len)() || is_bare(&source, row as usize) {
            return;
        }
        let row = row as usize;
        let token = (source.token_at)(row);
        // SAFETY: `host` and `cell` come from the shim for this callback, and `host` is still in
        // `LISTS`.
        unsafe { ffi::day_winui_list_actions_begin(host, cell) };
        if let Some(swipe) = &source.swipe {
            for (edge, code) in [(SwipeEdge::Leading, 0), (SwipeEdge::Trailing, 1)] {
                for (index, action) in (swipe.actions_at)(row, edge).into_iter().enumerate() {
                    let color = action
                        .tint
                        .map(day_spec::Ink::resolved)
                        .map(|c| [c.r, c.g, c.b, c.a]);
                    let geometry = action
                        .symbol
                        .as_ref()
                        .and_then(|name| super::vector_geometry(name.as_str()))
                        .unwrap_or_default();
                    // SAFETY: `host` and `cell` come from the shim for this callback, and `host` is
                    // still in `LISTS`; the strings and `color` outlive the call.
                    unsafe {
                        ffi::day_winui_list_action_add(
                            host,
                            cell,
                            token,
                            code,
                            index as i32,
                            cstr(&action.label).as_ptr(),
                            c"".as_ptr(),
                            cstr(&geometry).as_ptr(),
                            action.destructive.into(),
                            color.as_ref().map_or(std::ptr::null(), |c| c.as_ptr()),
                        );
                    }
                }
            }
        }
        if let Some(delete) = &source.delete
            && (delete.can_delete)(row)
        {
            let label = LISTS
                .with(|m| {
                    m.borrow()
                        .get(&(host as usize))
                        .map(|e| e.props.delete_label.clone())
                })
                .unwrap_or_default();
            // SAFETY: `host` and `cell` come from the shim for this callback, and `host` is still
            // in `LISTS`; the strings and `color` outlive the call.
            unsafe {
                ffi::day_winui_list_action_add(
                    host,
                    cell,
                    token,
                    1,
                    -1,
                    cstr(&label).as_ptr(),
                    cstr("E74D").as_ptr(),
                    c"".as_ptr(),
                    1,
                    std::ptr::null(),
                );
            };
        }
        // SAFETY: `host` and `cell` come from the shim for this callback, and `host` is still in
        // `LISTS`.
        unsafe { ffi::day_winui_list_actions_end(host, cell) };
    });
}

extern "C" fn action(host: *mut c_void, row: i32, token: u64, edge: i32, index: i32) {
    ffi_guard::contain((), || {
        let Some(source) = source(host as usize) else {
            return;
        };
        if row < 0 || row as usize >= (source.len)() || (source.token_at)(row as usize) != token {
            return;
        }
        if index < 0 {
            if let Some(delete) = &source.delete
                && (delete.can_delete)(row as usize)
            {
                (delete.delete_row)(row as usize);
            }
        } else if let Some(swipe) = &source.swipe {
            (swipe.perform)(
                row as usize,
                if edge == 0 {
                    SwipeEdge::Leading
                } else {
                    SwipeEdge::Trailing
                },
                index as usize,
            );
        }
        schedule(host as usize, true);
    });
}

extern "C" fn can_move(host: *mut c_void, from: i32, to: i32) -> i32 {
    ffi_guard::contain(-1, || {
        let Some(source) = source(host as usize) else {
            return -1;
        };
        let n = (source.len)();
        if from < 0 || to < 0 || from as usize >= n || to as usize >= n {
            return -1;
        }
        source.reorder.as_ref().map_or(-1, |r| {
            (r.can_move)(from as usize, to as usize).min(n as i64 - 1) as i32
        })
    })
}

extern "C" fn moved(host: *mut c_void, from: i32, to: i32) {
    ffi_guard::contain((), || {
        let Some(source) = source(host as usize) else {
            return;
        };
        if let Some(reorder) = &source.reorder
            && from >= 0
            && to >= 0
            && (from as usize) < (source.len)()
            && (to as usize) < (source.len)()
        {
            (reorder.move_row)(from as usize, to as usize);
            schedule(host as usize, true);
        }
    });
}
