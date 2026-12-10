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

use day_spec::{Event, Icon, Symbol, ToolbarItem, ToolbarItemKind, ToolbarPatch, ToolbarValue};
use day_toolkit_qt_sys as ffi;

use crate::{Qt, QtHandle, build_qt_menu, cstr, emit};

/// `QStyle::StandardPixmap` values, as the fallback for platforms with no freedesktop icon
/// theme (macOS, Windows). `-1` = no standard icon, so the item shows its text instead.
mod sp {
    pub const ARROW_BACK: i32 = 53;
    pub const ARROW_FORWARD: i32 = 54;
    pub const ARROW_UP: i32 = 49;
    pub const ARROW_DOWN: i32 = 52;
    pub const BROWSER_RELOAD: i32 = 58;
    pub const DIALOG_OPEN: i32 = 20;
    pub const DIALOG_SAVE: i32 = 43;
    pub const DIALOG_APPLY: i32 = 44;
    pub const DIALOG_CANCEL: i32 = 39;
    pub const DIALOG_HELP: i32 = 27;
    pub const DIR_ICON: i32 = 37;
    pub const FILE_ICON: i32 = 24;
    pub const NEW_FOLDER: i32 = 46;
    pub const TRASH: i32 = 14;
    pub const MEDIA_PLAY: i32 = 60;
    pub const MEDIA_STOP: i32 = 61;
    pub const MEDIA_PAUSE: i32 = 62;
    pub const MSG_WARNING: i32 = 10;
    pub const MSG_INFORMATION: i32 = 9;
    pub const NONE: i32 = -1;
}

/// The freedesktop icon name and the `QStyle` fallback for each standard symbol.
fn icon_for(s: Symbol) -> (&'static str, i32) {
    match s {
        Symbol::Add => ("list-add", sp::NONE),
        Symbol::Remove => ("list-remove", sp::NONE),
        Symbol::Delete => ("edit-delete", sp::TRASH),
        Symbol::Edit => ("document-edit", sp::NONE),
        Symbol::New => ("document-new", sp::NEW_FOLDER),
        Symbol::Open => ("document-open", sp::DIALOG_OPEN),
        Symbol::Save => ("document-save", sp::DIALOG_SAVE),
        Symbol::Print => ("document-print", sp::NONE),
        Symbol::Refresh => ("view-refresh", sp::BROWSER_RELOAD),
        Symbol::Search => ("system-search", sp::NONE),
        Symbol::Share => ("emblem-shared", sp::NONE),
        Symbol::Settings => ("configure", sp::NONE),
        Symbol::Info => ("dialog-information", sp::MSG_INFORMATION),
        Symbol::Star => ("starred", sp::NONE),
        #[expect(
            clippy::match_same_arms,
            reason = "one row per symbol; two symbols sharing an icon name stay separate rows"
        )]
        Symbol::Bookmark => ("bookmarks", sp::NONE),
        Symbol::Back => ("go-previous", sp::ARROW_BACK),
        Symbol::Forward => ("go-next", sp::ARROW_FORWARD),
        Symbol::Up => ("go-up", sp::ARROW_UP),
        Symbol::Down => ("go-down", sp::ARROW_DOWN),
        Symbol::Home => ("go-home", sp::NONE),
        Symbol::Sidebar => ("sidebar-show", sp::NONE),
        Symbol::Filter => ("view-filter", sp::NONE),
        Symbol::Sort => ("view-sort-ascending", sp::NONE),
        Symbol::More => ("overflow-menu", sp::NONE),
        Symbol::Play => ("media-playback-start", sp::MEDIA_PLAY),
        Symbol::Pause => ("media-playback-pause", sp::MEDIA_PAUSE),
        Symbol::Stop => ("media-playback-stop", sp::MEDIA_STOP),
        Symbol::Camera => ("camera-photo", sp::NONE),
        // A generic file is the closest QStyle has to "source"; better than the item
        // falling back to its full label, which is what makes a toolbar item wide.
        Symbol::Code => ("text-x-script", sp::FILE_ICON),
        Symbol::Light => ("weather-clear", sp::NONE),
        Symbol::Dark => ("weather-clear-night", sp::NONE),
        Symbol::Auto => ("preferences-desktop-theme", sp::NONE),
        Symbol::ZoomIn => ("zoom-in", sp::NONE),
        Symbol::ZoomOut => ("zoom-out", sp::NONE),
        Symbol::ZoomReset => ("zoom-original", sp::NONE),
        Symbol::Undo => ("edit-undo", sp::NONE),
        Symbol::Redo => ("edit-redo", sp::NONE),
        Symbol::Copy => ("edit-copy", sp::NONE),
        Symbol::Cut => ("edit-cut", sp::NONE),
        Symbol::Paste => ("edit-paste", sp::NONE),
        Symbol::Mail => ("mail-send", sp::NONE),
        Symbol::Folder => ("folder", sp::DIR_ICON),
        Symbol::Document => ("text-x-generic", sp::FILE_ICON),
        Symbol::Check => ("dialog-ok", sp::DIALOG_APPLY),
        Symbol::Close => ("window-close", sp::DIALOG_CANCEL),
        Symbol::Warning => ("dialog-warning", sp::MSG_WARNING),
        // The standard drawing-tool names (Inkscape, LibreOffice, KDE's own apps); a theme
        // without them falls through to Day's staged outline.
        Symbol::Rectangle => ("draw-rectangle", sp::NONE),
        Symbol::Oval => ("draw-ellipse", sp::NONE),
        Symbol::Line => ("draw-line", sp::NONE),
        Symbol::Group => ("object-group", sp::NONE),
        Symbol::Ungroup => ("object-ungroup", sp::NONE),
        Symbol::Location => ("find-location", sp::NONE),
        Symbol::Tabs => ("tab-new", sp::NONE),
        Symbol::Book => ("bookmarks", sp::NONE),
        Symbol::History => ("document-open-recent", sp::NONE),
        Symbol::OpenExternal => ("external-link", sp::NONE),
        // The vocabulary is `#[non_exhaustive]`: an unmapped symbol shows the label.
        _ => ("", sp::DIALOG_HELP),
    }
}

/// An item's icon as the `(spec, QStyle fallback)` pair the shim's icon resolution takes
/// (`day_qt_toolbar_icon`): a symbol as `theme-name|outline.svg` (the desktop's themed icon,
/// else Day's own outline), a bundled image as its resolved file path (no theme name; Qt loads
/// it through the lookup's file branch), plus the standard pixmap to fall back on (-1 for
/// none). Public for a piece that draws icons in a shim of its own (`day_qt_icon_new`).
#[must_use]
pub fn icon_args(icon: Option<&Icon>) -> (String, c_int) {
    match icon {
        Some(Icon::Symbol(s)) => {
            // `theme-name|outline.svg` — see `day_qt_toolbar_icon`. The staged outline is Day's
            // own drawing, used only when the desktop has neither the themed icon nor a QStyle
            // standard one.
            let (name, fallback) = icon_for(*s);
            let spec = match day_spec::resource::stage_symbol_svg(*s) {
                Some(p) => format!("{name}|{}", p.display()),
                None => name.to_string(),
            };
            (spec, fallback as c_int)
        }
        // The staged glyph SVG first, like every other name-based icon channel here — Qt's SVG
        // icon engine renders it at the toolbar's icon size (docs/vectors.md). The raster cache
        // answers for names with no vector.
        Some(Icon::Image(name)) => (
            day_spec::resource::resolve_vector_svg(name)
                .or_else(|| day_spec::resource::resolve_image_file(name))
                .map_or_default(|p| p.to_string_lossy().into_owned()),
            sp::NONE as c_int,
        ),
        None => (String::new(), sp::NONE as c_int),
    }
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
            // Titles and theme icon names as unit-separated lists — one call rather than
            // one per segment, the same shape the canvas op stream and the label runs use.
            let titles = segments
                .iter()
                .map(|s| s.title.clone())
                .collect::<Vec<_>>()
                .join("\u{1f}");
            let icons = segments
                .iter()
                .map(|s| match &s.icon {
                    Some(day_spec::Icon::Symbol(sym)) => {
                        icon_args(Some(&day_spec::Icon::Symbol(*sym))).0
                    }
                    _ => String::new(),
                })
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
