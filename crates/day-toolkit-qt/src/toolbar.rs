// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

// ---------------------------------------------------------------------------
// Qt: a QToolBar under the menu bar (docs/toolbars.md). Items are QActions, so the toolbar
// takes its icon size and its icon/text style from the user's Qt settings the way every other
// Qt app on their desktop does — which is the KDE convention, and why nothing here sets those
// explicitly. Search is a QLineEdit with the clear button and the leading find action; a menu
// item is a QToolButton in InstantPopup mode, which draws Qt's own pull-down chevron.
// ---------------------------------------------------------------------------

use std::ffi::{CStr, c_char, c_int, c_void};

use day_spec::{Event, Icon, ToolbarItem, ToolbarItemKind, ToolbarPatch, ToolbarValue};
use day_toolkit_qt_sys as ffi;

use crate::{Qt, QtHandle, build_qt_menu, cstr, emit};

/// A staged SVG or image path for the Qt toolbar, menu or settings dialog.
#[must_use]
pub fn icon_args(icon: Option<&Icon>) -> (String, c_int) {
    let file = icon.and_then(|icon| {
        day_spec::resource::resolve_vector_svg(&icon.0)
            .or_else(|| day_spec::resource::resolve_image_file(&icon.0))
    });
    (
        file.map_or_default(|p| p.to_string_lossy().into_owned()),
        -1,
    )
}

/// Values from the shim: kind 0 = a toggle's new state, kind 1 = a search field's text, kind 2 =
/// a segment index, kind 3 = a search field's text submitted with Return.
pub(crate) extern "C" fn on_toolbar_value(
    action: u64,
    kind: c_int,
    on: c_int,
    text: *const c_char,
) {
    // Contained: a panic unwinding into the C++ shim frame is UB (day-spec's ffi_guard).
    day_spec::ffi_guard::contain((), || {
        let value = if kind == 2 {
            ToolbarValue::Selected(on.max(0) as usize)
        } else if kind == 0 {
            ToolbarValue::On(on != 0)
        } else {
            // SAFETY: the shim passes a NUL-terminated UTF-8 buffer (a QByteArray's `constData`)
            // that outlives this call.
            let text = unsafe { CStr::from_ptr(text) }
                .to_string_lossy()
                .into_owned();
            if kind == 3 {
                ToolbarValue::Submit(text)
            } else {
                ToolbarValue::Text(text)
            }
        };
        emit(
            day_spec::WINDOW_NODE,
            Event::ToolbarChanged { action, value },
        );
    });
}

/// Where an item goes on this bar (docs/toolbars.md): its column's track (0 sidebar, 1 list,
/// 2 detail; everything shares the detail track on a bar without columns) and its group there
/// (0 leading, 1 principal, 2 trailing). The shim's stretches between the groups do the packing:
/// leading roles at the left, the principal item between, the trailing ones at the right edge.
fn slot_of(item: &ToolbarItem, columns: bool) -> (c_int, c_int) {
    use day_spec::{ToolbarColumn as C, ToolbarPlacement as P};
    let col = match item.column {
        _ if !columns => 2,
        C::Sidebar => 0,
        C::List => 1,
        C::Detail | C::Window => 2,
    };
    let group = match item.placement {
        P::Navigation | P::Automatic => 0,
        P::Principal => 1,
        P::Primary | P::Secondary | P::Bottom => 2,
    };
    (col, group)
}

/// One model item onto the bar, or into the column it is packing.
fn add_item(win: *mut c_void, bar: *mut c_void, item: &ToolbarItem) {
    let id = cstr(&item.id);
    let label = cstr(&item.label);
    let tip = cstr(item.tooltip.as_deref().unwrap_or(&item.label));
    let (icon, fallback) = icon_args(item.icon.as_ref());
    let icon = cstr(&icon);
    match &item.kind {
        ToolbarItemKind::Button | ToolbarItemKind::Toggle { .. } => {
            let (checkable, checked) = match item.kind {
                ToolbarItemKind::Toggle { on } => (1, c_int::from(on)),
                _ => (0, 0),
            };
            let action = item.action;
            // SAFETY: `bar` is the window's live QToolBar; strings outlive the call (crate note
            // "Unsafe calls").
            unsafe {
                ffi::day_qt_toolbar_add_action(
                    bar,
                    id.as_ptr(),
                    label.as_ptr(),
                    icon.as_ptr(),
                    fallback,
                    tip.as_ptr(),
                    action,
                    c_int::from(item.enabled),
                    checkable,
                    checked,
                );
            };
        }
        ToolbarItemKind::Segmented { segments, selected } => {
            // Titles and staged icon paths as unit-separated lists — one call rather than
            // one per segment, the same shape the canvas op stream and the label runs use.
            let titles = segments
                .iter()
                .map(|s| s.title.clone())
                .collect::<Vec<_>>()
                .join("\u{1f}");
            let icons = segments
                .iter()
                .map(|s| icon_args(s.icon.as_ref()).0)
                .collect::<Vec<_>>()
                .join("\u{1f}");
            let (titles, icons) = (cstr(&titles), cstr(&icons));
            // SAFETY: `bar` is the window's live QToolBar; strings outlive the call (crate note
            // "Unsafe calls").
            unsafe {
                ffi::day_qt_toolbar_add_segmented(
                    bar,
                    id.as_ptr(),
                    titles.as_ptr(),
                    icons.as_ptr(),
                    *selected as c_int,
                    item.action,
                    c_int::from(item.enabled),
                );
            };
        }
        ToolbarItemKind::Menu { items } => {
            // SAFETY: `bar` is the window's live QToolBar; the menu returned is the bar's (crate
            // note "Unsafe calls").
            let menu = unsafe {
                ffi::day_qt_toolbar_add_menu(
                    bar,
                    id.as_ptr(),
                    label.as_ptr(),
                    icon.as_ptr(),
                    fallback,
                    tip.as_ptr(),
                    c_int::from(item.enabled),
                )
            };
            if !menu.is_null() {
                build_qt_menu(menu, items);
            }
        }
        ToolbarItemKind::Search {
            text,
            placeholder,
            suggestions,
        } => {
            let text = cstr(text);
            let ph = cstr(placeholder);
            // SAFETY: `bar` and `win` are the live bar and DayWindow; strings outlive the call
            // (crate note "Unsafe calls").
            unsafe {
                ffi::day_qt_toolbar_add_search(
                    bar,
                    id.as_ptr(),
                    text.as_ptr(),
                    ph.as_ptr(),
                    item.action,
                    c_int::from(item.enabled),
                );
                // Qt's own QCompleter drives the popup (docs/search.md).
                let joined = cstr(&suggestions.join("\n"));
                ffi::day_qt_toolbar_set_suggestions(win, id.as_ptr(), joined.as_ptr());
            };
        }
        // SAFETY: `bar` is the window's live QToolBar; strings outlive the call (crate note "Unsafe
        // calls").
        ToolbarItemKind::Label => unsafe {
            ffi::day_qt_toolbar_add_label(bar, id.as_ptr(), label.as_ptr());
        },
        // SAFETY: `bar` is the window's live QToolBar; `id` outlives the call (crate note "Unsafe
        // calls").
        ToolbarItemKind::Separator => unsafe {
            ffi::day_qt_toolbar_add_separator(bar, id.as_ptr());
        },
    }
}

impl Qt {
    /// Edit this window's toolbar (docs/toolbars.md): each op adds or takes away one item, and
    /// nothing else on the bar moves.
    pub(crate) fn edit_toolbar(&mut self, h: &QtHandle, ops: &[day_spec::ToolbarOp]) -> bool {
        let Some(win) = self.window_of(h) else {
            return false;
        };
        // SAFETY: `win` is a live DayWindow from `window_of` (crate note "Unsafe calls").
        let bar = unsafe { ffi::day_qt_window_toolbar(win) };
        if bar.is_null() {
            return false;
        }
        // SAFETY: `bar` is the window's live QToolBar, checked non-null (crate note "Unsafe
        // calls").
        let columns = unsafe { ffi::day_qt_toolbar_has_columns(bar) } != 0;
        let mirror = self.toolbars.entry(win as usize).or_default();
        for op in ops {
            match op {
                day_spec::ToolbarOp::Remove { id } => {
                    mirror.remove(id);
                    let id = cstr(id);
                    // SAFETY: `win` is a live DayWindow; the shim ignores an unknown id (crate note
                    // "Unsafe calls").
                    unsafe { ffi::day_qt_toolbar_remove(win, id.as_ptr()) };
                }
                day_spec::ToolbarOp::Insert { index, item } => {
                    let slot = slot_of(item, columns);
                    let after = mirror
                        .prev_where(*index, |i| slot_of(i, columns) == slot)
                        .map_or_default(|i| i.id.clone());
                    let after = cstr(&after);
                    // The column as asked, not as this layout folds it: the shim re-places by it
                    // when a split arrives or leaves.
                    let (col, _) = slot_of(item, true);
                    // SAFETY: `bar` is the window's live QToolBar; `after` outlives the call (crate
                    // note "Unsafe calls").
                    unsafe {
                        ffi::day_qt_toolbar_begin_insert(
                            bar,
                            *index as c_int,
                            col,
                            slot.1,
                            after.as_ptr(),
                        );
                    };
                    add_item(win, bar, item);
                    mirror.insert(*index, item.clone());
                }
            }
        }
        // SAFETY: `win` is a live DayWindow from `window_of` (crate note "Unsafe calls").
        unsafe { ffi::day_qt_window_toolbar_done(win) };
        true
    }

    /// Apply a targeted change to one live item.
    pub(crate) fn patch_toolbar(&mut self, h: &QtHandle, patch: &ToolbarPatch) {
        let Some(win) = self.window_of(h) else { return };
        if let Some(mirror) = self.toolbars.get_mut(&(win as usize)) {
            mirror.patch(patch);
        }
        let id = cstr(patch.item());
        match patch {
            // SAFETY: `win` is a live DayWindow; the shim ignores an unknown id (crate note "Unsafe
            // calls").
            ToolbarPatch::Focus { .. } => unsafe { ffi::day_qt_toolbar_focus(win, id.as_ptr()) },
            ToolbarPatch::Text { text, .. } => {
                let text = cstr(text);
                // SAFETY: `win` is a live DayWindow; the shim ignores an unknown id (crate note
                // "Unsafe calls").
                unsafe { ffi::day_qt_toolbar_set_text(win, id.as_ptr(), text.as_ptr()) };
            }
            // SAFETY: `win` is a live DayWindow; the shim ignores an unknown id (crate note "Unsafe
            // calls").
            ToolbarPatch::On { on, .. } => unsafe {
                ffi::day_qt_toolbar_set_checked(win, id.as_ptr(), c_int::from(*on));
            },
            // SAFETY: `win` is a live DayWindow; the shim ignores an unknown id (crate note "Unsafe
            // calls").
            ToolbarPatch::Selected { index, .. } => unsafe {
                ffi::day_qt_toolbar_set_selected(win, id.as_ptr(), *index as c_int);
            },
            // SAFETY: `win` is a live DayWindow; the shim ignores an unknown id (crate note "Unsafe
            // calls").
            ToolbarPatch::Suggestions { list, .. } => unsafe {
                let joined = cstr(&list.join("\n"));
                ffi::day_qt_toolbar_set_suggestions(win, id.as_ptr(), joined.as_ptr());
            },
            // SAFETY: `win` is a live DayWindow; the shim ignores an unknown id (crate note "Unsafe
            // calls").
            ToolbarPatch::Enabled { on, .. } => unsafe {
                ffi::day_qt_toolbar_set_enabled(win, id.as_ptr(), c_int::from(*on));
            },
            ToolbarPatch::Label { label, tooltip, .. } => {
                let tip = cstr(tooltip.as_deref().unwrap_or(label));
                let label = cstr(label);
                // SAFETY: `win` is a live DayWindow; the shim ignores an unknown id (crate note
                // "Unsafe calls").
                unsafe {
                    ffi::day_qt_toolbar_set_words(win, id.as_ptr(), label.as_ptr(), tip.as_ptr());
                };
            }
            ToolbarPatch::Placeholder { text, .. } => {
                let text = cstr(text);
                // SAFETY: `win` is a live DayWindow; the shim ignores an unknown id (crate note
                // "Unsafe calls").
                unsafe { ffi::day_qt_toolbar_set_placeholder(win, id.as_ptr(), text.as_ptr()) };
            }
        }
    }

    /// The window a day root handle belongs to: the primary window, or the secondary whose
    /// content area is this handle.
    pub(crate) fn window_of(&self, h: &QtHandle) -> Option<*mut c_void> {
        if let Some(w) = self.secondary.iter().find(|w| w.content == h.0) {
            return Some(w.win);
        }
        (!self.window.is_null()).then_some(self.window)
    }
}
