// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

// ---------------------------------------------------------------------------
// XAML: a Fluent `CommandBar` docked under the menu bar (docs/toolbars.md). That is the Windows
// toolbar — the commands are AppBarButtons, so they take the icon size, the label position and
// the pressed/checked visuals of every other Fluent app, which is why nothing here styles them.
// The CommandBar template right-aligns `PrimaryCommands` and left-aligns `Content`, so the
// model's flexible space IS that split: items before it become leading `Content`, items after it
// become primary commands — the same rule the GTK backend applies with pack_start/pack_end.
//
// The bar is edited one item at a time (docs/toolbars.md): each inserted item crosses the FFI
// as its own tab-separated spec, exactly like the menu spec next door. `serialize_toolbar`
// writes it, the shim's `day_xaml_toolbar_insert` parses it, and a menu item's own spec nests
// inside it (see the format comment on `serialize_toolbar`).
// ---------------------------------------------------------------------------

use std::ffi::CStr;
use std::fmt::Write as _;
use std::os::raw::{c_char, c_int};

use day_spec::{Event, ToolbarItem, ToolbarItemKind, ToolbarPatch, ToolbarValue};
use day_toolkit_xaml_sys as ffi;

use crate::{WinHandle, Xaml, cstr, emit, icon_file_name, serialize_menu_xaml};

/// Values from the shim: kind 0 = a toggle's new state, kind 1 = a search field's text, kind 2
/// = a segmented item's index, kind 3 = a search field's text submitted (docs/search.md).
pub(crate) extern "C" fn on_toolbar_value(
    action: u64,
    kind: c_int,
    on: c_int,
    text: *const c_char,
) {
    // Contained: a panic unwinding into the C++/WinRT shim frame is UB (day-spec's ffi_guard).
    day_spec::ffi_guard::contain((), || {
        let value = if kind == 2 {
            ToolbarValue::Selected(on.max(0) as usize)
        } else if kind == 0 {
            ToolbarValue::On(on != 0)
        } else {
            // SAFETY: kinds 1 and 3 carry a NUL-terminated string (a `c_str()`) that lives for the
            // callback.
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

/// Tabs and newlines are the record separators, so they can never appear inside a field.
fn clean(s: &str) -> String {
    s.replace(['\t', '\n'], " ")
}

/// Serialize the toolbar model to the shim's line format — one item per line:
///
/// `kind \t id \t action \t enabled \t on \t glyph \t image \t label \t tooltip \t text \t placeholder \t suggestions \t geom \t place \t style`
///
/// with kinds `B` button, `T` toggle, `G` segmented, `M` menu, `F` search field, `L` label and
/// `-` separator. `on` seeds a toggle (or a segmented item's index) and `text` a search field;
/// `glyph` is a Segoe Fluent Icons code point in hex and `image` a bundled image FILE NAME (the
/// shim loads it as `ms-appx:///images/<file>`). `place` is the item's region and folding rank
/// (`content`, `automatic`, `primary`, `secondary`), `style` its label style (`icon`, `title`, or
/// empty for the default).
///
/// An `M` line is followed by that item's MENU spec — the very lines [`serialize_menu_xaml`]
/// already writes for the menu bar — closed by an `X` line, so the shim can slice the sub-spec
/// out and hand it to its own `build_menu_items`. One blob, one entry point, both formats.
fn serialize_toolbar(items: &[ToolbarItem]) -> String {
    let mut out = String::new();
    for item in items {
        // Completions ride a 12th field, unit-separated — tabs and newlines are the record
        // separators, so they can never appear inside one (docs/search.md).
        let mut sug = String::new();
        let (kind, on, text, placeholder) = match &item.kind {
            ToolbarItemKind::Button => ("B", 0, "", ""),
            ToolbarItemKind::Toggle { on } => ("T", i32::from(*on), "", ""),
            // "G" — the segment lines follow, as a menu's items do, closed by the same `X`.
            // `on` carries the selected index.
            ToolbarItemKind::Segmented { selected, .. } => ("G", *selected as i32, "", ""),
            ToolbarItemKind::Menu { .. } => ("M", 0, "", ""),
            ToolbarItemKind::Search {
                text,
                placeholder,
                suggestions,
            } => {
                sug = suggestions.join("\x1f");
                ("F", 0, text.as_str(), placeholder.as_str())
            }
            // "S" — the shim maps it to NavigationView.IsPaneOpen (docs/toolbars.md).
            ToolbarItemKind::Label => ("L", 0, "", ""),
            ToolbarItemKind::Separator => ("-", 0, "", ""),
        };
        // The shim prefers geometry and uses the staged bitmap as a fallback.
        let image = item
            .icon
            .as_ref()
            .map_or_default(|icon| icon_file_name(&icon.0));
        let geom = crate::encoded_geometry(item.icon.as_ref());
        // A 14th field: where the item sits on the bar (docs/toolbars.md). A `CommandBar` splits
        // into `Content` (left) and `PrimaryCommands` (right) with `SecondaryCommands` in the
        // overflow "…", which is exactly the three roles Day's placements reduce to here. The
        // COLUMN an item came from has nowhere to land — a `CommandBar` spans the window and
        // knows nothing of a `NavigationView`'s panes — so it is dropped.
        let place = match item.placement {
            day_spec::ToolbarPlacement::Navigation | day_spec::ToolbarPlacement::Principal => {
                "content"
            }
            day_spec::ToolbarPlacement::Secondary | day_spec::ToolbarPlacement::Bottom => {
                "secondary"
            }
            // Both land in `PrimaryCommands`, but the shim folds `Automatic` into the overflow
            // before `Primary` when the bar is crowded, so the two cross apart.
            day_spec::ToolbarPlacement::Automatic => "automatic",
            day_spec::ToolbarPlacement::Primary => "primary",
        };
        // A 15th: `.label_style(…)`. "icon" collapses the label where the item is drawn, "title"
        // drops the icon; the overflow shows the label either way.
        let style = match item.label_style {
            day_spec::LabelStyle::IconOnly => "icon",
            day_spec::LabelStyle::TitleOnly => "title",
            _ => "",
        };
        // The sixth field stays empty: it is reserved for native commands.
        let _ = writeln!(
            out,
            "{}\t{}\t{}\t{}\t{}\t\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
            kind,
            clean(&item.id),
            item.action,
            i32::from(item.enabled),
            on,
            image,
            clean(&item.label),
            clean(item.tooltip.as_deref().unwrap_or(&item.label)),
            clean(text),
            clean(placeholder),
            clean(&sug),
            geom, // already escaped above; `clean` would eat the spec's own tabs
            place,
            style,
        );
        if let ToolbarItemKind::Menu { items } = &item.kind {
            serialize_menu_xaml(items, &mut out);
            out.push_str("X\t\n");
        }
        if let ToolbarItemKind::Segmented { segments, .. } = &item.kind {
            for seg in segments {
                let g = crate::encoded_geometry(seg.icon.as_ref());
                let img = seg
                    .icon
                    .as_ref()
                    .map_or_default(|icon| icon_file_name(&icon.0));
                let _ = writeln!(out, "g\t{}\t{}\t{}", g, img, clean(&seg.title));
            }
            out.push_str("X\t\n");
        }
    }
    out
}

impl Xaml {
    /// Edit the window's toolbar (docs/toolbars.md): each op adds or takes away one command, and
    /// the shim puts a new one right after its predecessor in its region of the `CommandBar`.
    pub(crate) fn edit_toolbar(&mut self, h: &WinHandle, ops: &[day_spec::ToolbarOp]) -> bool {
        // Into the window that asked for it. Secondary windows carry the same docked chrome as
        // the primary (docs/windows.md), so an app that declares a toolbar per window — which is
        // what `register_new_window` builders do — gets one in each.
        let Some(win) = self.window_token(h) else {
            return false;
        };
        let secondary = c_int::from(win != self.window);
        for op in ops {
            match op {
                // SAFETY: `win` is a live window token (crate note "Unsafe calls"); every string
                // outlives the call.
                day_spec::ToolbarOp::Remove { id } => unsafe {
                    ffi::day_xaml_toolbar_remove(win, cstr(id).as_ptr());
                },
                day_spec::ToolbarOp::Insert { index, item } => {
                    let spec = serialize_toolbar(std::slice::from_ref(item));
                    // SAFETY: `win` is a live window token (crate note "Unsafe calls"); every
                    // string outlives the call.
                    unsafe {
                        ffi::day_xaml_toolbar_insert(
                            win,
                            secondary,
                            *index as c_int,
                            cstr(&spec).as_ptr(),
                        );
                    };
                }
            }
        }
        // SAFETY: `win` is a live window token (crate note "Unsafe calls"); every string outlives
        // the call.
        unsafe { ffi::day_xaml_toolbar_done(win, secondary) };
        true
    }

    /// Apply a targeted change to one live item, in the window that owns it — item ids repeat
    /// across windows, so the window is half the address.
    pub(crate) fn patch_toolbar(&mut self, h: &WinHandle, patch: &ToolbarPatch) {
        let Some(win) = self.window_token(h) else {
            return;
        };
        match patch {
            ToolbarPatch::Focus { item } => {
                let id = cstr(item);
                // SAFETY: `win` is a live window token (crate note "Unsafe calls"); every string
                // outlives the call.
                unsafe { ffi::day_xaml_toolbar_focus(win, id.as_ptr()) };
            }
            ToolbarPatch::Text { item, text } => {
                let (id, text) = (cstr(item), cstr(text));
                // SAFETY: `win` is a live window token (crate note "Unsafe calls"); every string
                // outlives the call.
                unsafe { ffi::day_xaml_toolbar_set_text(win, id.as_ptr(), text.as_ptr()) };
            }
            ToolbarPatch::On { item, on } => {
                let id = cstr(item);
                // SAFETY: `win` is a live window token (crate note "Unsafe calls"); every string
                // outlives the call.
                unsafe { ffi::day_xaml_toolbar_set_checked(win, id.as_ptr(), c_int::from(*on)) };
            }
            ToolbarPatch::Selected { item, index } => {
                let id = cstr(item);
                // SAFETY: `win` is a live window token (crate note "Unsafe calls"); every string
                // outlives the call.
                unsafe { ffi::day_xaml_toolbar_set_selected(win, id.as_ptr(), *index as c_int) };
            }
            ToolbarPatch::Suggestions { item, list } => {
                let (id, joined) = (cstr(item), cstr(&list.join("\x1f")));
                // SAFETY: `win` is a live window token (crate note "Unsafe calls"); every string
                // outlives the call.
                unsafe { ffi::day_xaml_toolbar_set_suggestions(win, id.as_ptr(), joined.as_ptr()) };
            }
            ToolbarPatch::Enabled { item, on } => {
                let id = cstr(item);
                // SAFETY: `win` is a live window token (crate note "Unsafe calls"); every string
                // outlives the call.
                unsafe { ffi::day_xaml_toolbar_set_enabled(win, id.as_ptr(), c_int::from(*on)) };
            }
            ToolbarPatch::Label {
                item,
                label,
                tooltip,
            } => {
                let (id, words) = (cstr(item), cstr(label));
                let tip = tooltip.as_deref().map(cstr);
                // SAFETY: `win` is a live window token (crate note "Unsafe calls"); every string
                // outlives the call, and a null tooltip leaves the item's own in place.
                unsafe {
                    ffi::day_xaml_toolbar_set_label(
                        win,
                        id.as_ptr(),
                        words.as_ptr(),
                        tip.as_ref().map_or(std::ptr::null(), |t| t.as_ptr()),
                    );
                }
            }
            // Not applied yet: the shim has no setter for a search box's prompt, so a language
            // change leaves the old one until the bar is next edited (docs/toolbars.md
            // "Limits").
            ToolbarPatch::Placeholder { .. } => {}
        }
    }
}
