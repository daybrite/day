// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

// ---------------------------------------------------------------------------
// GTK: the window's AdwHeaderBar (docs/toolbars.md). GNOME has no separate toolbar — the header
// bar IS the toolbar, holding the window title in the middle and the app's actions at either
// end, and GTK4 removed GtkToolbar outright. So a day toolbar packs into the AdwHeaderBar the
// window already has: items before the first flexible space go to the start, the rest to the
// end, which is exactly how a GNOME app is laid out.
// ---------------------------------------------------------------------------

use std::collections::HashMap;

use day_spec::sidetable::SideTable;
use day_spec::{
    Event, Icon, Symbol, ToolbarItem, ToolbarItemKind, ToolbarPatch, ToolbarValue, ffi_guard,
};
use libadwaita as adw;

// AdwHeaderBar's packing methods and every GTK widget trait this file uses come through the
// libadwaita prelude, which re-exports GTK's.
use adw::prelude::*;

use crate::{Gtk, Handle, emit};

/// The freedesktop icon names a standard symbol can draw as, best first. Symbolic variants,
/// because that is what a header bar wants: they recolor with the theme, in dark mode and on
/// selection. More than one name per symbol because icon themes vary in how complete they are —
/// a bare Adwaita install on a non-Linux host is missing a good number of these.
fn icon_candidates(s: Symbol) -> &'static [&'static str] {
    match s {
        Symbol::Add => &["list-add-symbolic"],
        Symbol::Remove => &["list-remove-symbolic"],
        Symbol::Delete => &["user-trash-symbolic", "edit-delete-symbolic"],
        Symbol::Edit => &["document-edit-symbolic", "edit-symbolic"],
        Symbol::New => &["document-new-symbolic", "list-add-symbolic"],
        Symbol::Open => &["document-open-symbolic", "folder-open-symbolic"],
        Symbol::Save => &["document-save-symbolic"],
        Symbol::Print => &["document-print-symbolic", "printer-symbolic"],
        Symbol::Refresh => &["view-refresh-symbolic"],
        Symbol::Search => &["system-search-symbolic", "edit-find-symbolic"],
        Symbol::Share => &["emblem-shared-symbolic", "send-to-symbolic"],
        Symbol::Settings => &["preferences-system-symbolic", "emblem-system-symbolic"],
        Symbol::Info => &["dialog-information-symbolic", "help-about-symbolic"],
        Symbol::Star => &["starred-symbolic", "non-starred-symbolic", "star-symbolic"],
        Symbol::Bookmark => &["user-bookmarks-symbolic", "bookmark-new-symbolic"],
        Symbol::Back => &["go-previous-symbolic"],
        Symbol::Forward => &["go-next-symbolic"],
        Symbol::Up => &["go-up-symbolic", "pan-up-symbolic"],
        Symbol::Down => &["go-down-symbolic", "pan-down-symbolic"],
        Symbol::Home => &["go-home-symbolic", "user-home-symbolic"],
        Symbol::Sidebar => &["sidebar-show-symbolic", "view-dual-symbolic"],
        Symbol::Filter => &["view-filter-symbolic", "funnel-symbolic"],
        Symbol::Sort => &["view-sort-ascending-symbolic"],
        Symbol::More => &["view-more-symbolic", "open-menu-symbolic"],
        Symbol::Play => &["media-playback-start-symbolic"],
        Symbol::Pause => &["media-playback-pause-symbolic"],
        Symbol::Stop => &["media-playback-stop-symbolic"],
        Symbol::Camera => &["camera-photo-symbolic", "camera-symbolic"],
        Symbol::Code => &["text-x-script-symbolic", "utilities-terminal-symbolic"],
        Symbol::Light => &["weather-clear-symbolic", "display-brightness-symbolic"],
        Symbol::Dark => &["weather-clear-night-symbolic", "night-light-symbolic"],
        Symbol::Auto => &[
            "preferences-desktop-theme-symbolic",
            "emblem-system-symbolic",
        ],
        Symbol::ZoomIn => &["zoom-in-symbolic"],
        Symbol::ZoomOut => &["zoom-out-symbolic"],
        Symbol::ZoomReset => &["zoom-original-symbolic", "zoom-original"],
        Symbol::Undo => &["edit-undo-symbolic"],
        Symbol::Redo => &["edit-redo-symbolic"],
        Symbol::Copy => &["edit-copy-symbolic"],
        Symbol::Cut => &["edit-cut-symbolic"],
        Symbol::Paste => &["edit-paste-symbolic"],
        Symbol::Mail => &["mail-send-symbolic", "mail-unread-symbolic"],
        Symbol::Folder => &["folder-symbolic"],
        Symbol::Document => &["text-x-generic-symbolic", "document-symbolic"],
        Symbol::Check => &["object-select-symbolic", "emblem-ok-symbolic"],
        Symbol::Close => &["window-close-symbolic"],
        Symbol::Warning => &["dialog-warning-symbolic"],
        // Inkscape/LibreOffice ship these under the standard drawing names; a theme without
        // them falls through to Day's own outline (see `dress_button`).
        Symbol::Rectangle => &["draw-rectangle-symbolic", "draw-rectangle"],
        Symbol::Oval => &["draw-ellipse-symbolic", "draw-ellipse"],
        Symbol::Line => &["draw-line-symbolic", "draw-line"],
        Symbol::Group => &["object-group-symbolic", "object-group"],
        Symbol::Ungroup => &["object-ungroup-symbolic", "object-ungroup"],
        Symbol::Location => &["find-location-symbolic", "find-location"],
        Symbol::Tabs => &["view-paged-symbolic", "tab-new"],
        Symbol::Book => &["user-bookmarks-symbolic", "bookmarks"],
        Symbol::History => &["document-open-recent-symbolic", "document-open-recent"],
        Symbol::OpenExternal => &["external-link-symbolic", "adw-external-link-symbolic"],
        // The vocabulary is `#[non_exhaustive]`: an unmapped symbol falls back to the item's
        // label rather than to GTK's broken-image icon.
        _ => &[],
    }
}

/// The first candidate the running icon theme actually has. Setting a name the theme lacks
/// paints GTK's broken-image glyph, which is worse than the item's own text.
#[must_use]
pub fn icon_name_for(s: Symbol) -> Option<&'static str> {
    icon_name(s)
}

fn icon_name(s: Symbol) -> Option<&'static str> {
    let theme = gtk4::gdk::Display::default().map(|d| gtk4::IconTheme::for_display(&d));
    icon_candidates(s)
        .iter()
        .copied()
        .find(|name| theme.as_ref().is_some_and(|t| t.has_icon(name)))
}

/// Apply an item's icon to a button, falling back to its label when there is no icon (a header
/// bar button with neither would be an invisible click target).
fn dress_button(button: &impl IsA<gtk4::Button>, item: &ToolbarItem) {
    let button = button.as_ref();
    let mut dressed = false;
    match &item.icon {
        Some(Icon::Symbol(s)) => {
            if let Some(name) = icon_name(*s) {
                button.set_icon_name(name);
                dressed = true;
            } else if let Some(img) = crate::symbol_outline_icon(*s) {
                // The theme does not carry this one — draw Day's own (see symbol_outline_icon).
                button.set_child(Some(&img));
                dressed = true;
            }
        }
        // A bundled image: tint it to the theme foreground like the sidebar icons, so a black
        // template glyph stays visible on a dark-mode toolbar instead of rendering dark-on-dark.
        Some(Icon::Image(name)) => {
            if let Some(img) = crate::tinted_template_icon(name, None) {
                button.set_child(Some(&img));
                dressed = true;
            }
        }
        _ => {}
    }
    // A header-bar button with neither an icon nor a label is an invisible click target.
    if !dressed {
        button.set_label(&item.label);
    }
    // GNOME HIG: header-bar buttons are flat until hovered.
    button.add_css_class("flat");
    button.set_tooltip_text(Some(item.tooltip.as_deref().unwrap_or(&item.label)));
    button.set_sensitive(item.enabled);
}

/// One window's toolbar: the two boxes Day packs into its header bar, one per end, and the
/// widget for each item on them.
///
/// Day owns the boxes, so an item goes in and out of them one at a time (docs/toolbars.md)
/// without Adwaita's own children (the window controls, the title) being in the way, and a
/// widget no edit names is never touched: a search entry being typed into keeps its focus while
/// the page commands around it change.
struct WinToolbar {
    header: adw::HeaderBar,
    /// `Navigation` and `Principal` items, packed at the header bar's start.
    lead: gtk4::Box,
    /// Everything else, packed at its end.
    trail: gtk4::Box,
    widgets: HashMap<String, gtk4::Widget>,
    mirror: day_spec::ToolbarMirror,
    /// Guards every programmatic set (a patch, a seed): GTK emits the same signal for it that it
    /// emits for the user, which would report Day's own write back as input.
    suppress: std::rc::Rc<std::cell::Cell<bool>>,
}

/// Placement decides the end (docs/toolbars.md): `Navigation` and `Principal` items pack to the
/// header bar's start, everything else to its end. GNOME's header bar has no center slot an app
/// can fill (the title owns it), so a `Principal` item joins the leading group.
fn leading(item: &ToolbarItem) -> bool {
    matches!(
        item.placement,
        day_spec::ToolbarPlacement::Navigation | day_spec::ToolbarPlacement::Principal
    )
}

/// Release a widget Day took off the bar one main-loop turn later, not here.
///
/// A button dressed by `set_icon_name` holds a themed `GIcon`, and GTK resolves that to a
/// paintable LAZILY — inside the frame clock's CSS validation (`gtk_image_css_changed` →
/// `gtk_icon_helper_ensure_paintable` → `gtk_icon_theme_lookup_icon`), which runs after the
/// removal returns. Finalizing the button inline leaves that pass walking an object the toolkit
/// has already torn down; `object_ref: assertion '!object_already_finalized' failed` is GTK
/// saying so, and the segfault a frame later is the same pass reading past it. An idle hop is
/// the GTK spelling of Qt's `deleteLater`, which day-toolkit-qt uses for the same reason (§8.1 permits a
/// backend to defer a release further).
fn release_later<T: 'static>(held: T) {
    gtk4::glib::idle_add_local_once(move || {
        ffi_guard::contain((), || drop(held));
    });
}

day_core::tls_group! {
    /// One live toolbar per window (window ptr → its boxes and widgets). The teardown takes
    /// day's boxes back out of the header bar — it runs when the bar empties AND on the release
    /// sweep when a secondary window closes, so a recycled window address can never inherit a
    /// dead bar.
    static BARS: SideTable<WinToolbar> = SideTable::with_teardown(|bar: WinToolbar| {
        bar.header.remove(&bar.lead);
        bar.header.remove(&bar.trail);
        release_later((bar.lead, bar.trail, bar.widgets));
    });
    /// Every Day window's header bar (window ptr → bar), registered as the window is built —
    /// the only way back from a content handle to the chrome, since AdwToolbarView does not
    /// enumerate its bars. Swept by window pointer when a secondary window closes.
    static HEADERS: SideTable<adw::HeaderBar> = SideTable::new();

}

/// Remember a window's header bar (called for every window `build_day_window` makes).
pub(crate) fn register_header(window: &impl IsA<gtk4::Window>, header: &adw::HeaderBar) {
    HEADERS.with(|t| t.insert(window.as_ref().as_ptr() as usize, header.clone()));
}

/// The header bar of the window `h` lives in.
#[must_use]
pub fn header_of(h: &Handle) -> Option<(gtk4::Window, adw::HeaderBar)> {
    let root = h.root()?;
    let window = root.downcast::<gtk4::Window>().ok()?;
    let header = HEADERS.with(|t| t.get(window.as_ptr() as usize))?;
    Some((window, header))
}

impl Gtk {
    /// Edit this window's header-bar items (docs/toolbars.md): each op adds or takes away one
    /// widget, and nothing else on the bar moves.
    pub(crate) fn edit_toolbar(h: &Handle, ops: &[day_spec::ToolbarOp]) -> bool {
        let Some((window, header)) = header_of(h) else {
            return false;
        };
        let key = window.as_ptr() as usize;
        if !BARS.with(|b| b.contains(key)) {
            let group = || {
                // The header bar's own spacing between packed children, so an item inside a box
                // sits exactly where it would have sat packed directly.
                let bx = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
                bx.set_valign(gtk4::Align::Center);
                bx
            };
            let (lead, trail) = (group(), group());
            header.pack_start(&lead);
            header.pack_end(&trail);
            BARS.with(|b| {
                b.insert(
                    key,
                    WinToolbar {
                        header,
                        lead,
                        trail,
                        widgets: HashMap::new(),
                        mirror: day_spec::ToolbarMirror::default(),
                        suppress: std::rc::Rc::new(std::cell::Cell::new(false)),
                    },
                )
            });
        }
        let empty = BARS.with(|b| {
            b.with(key, |bar| {
                for op in ops {
                    match op {
                        day_spec::ToolbarOp::Remove { id } => {
                            bar.mirror.remove(id);
                            if let Some(w) = bar.widgets.remove(id) {
                                if let Some(parent) = w.parent().and_downcast::<gtk4::Box>() {
                                    parent.remove(&w);
                                }
                                release_later(w);
                            }
                        }
                        day_spec::ToolbarOp::Insert { index, item } => {
                            let w = build_item(item, &bar.suppress);
                            let lead = leading(item);
                            let after = bar
                                .mirror
                                .prev_where(*index, |i| leading(i) == lead)
                                .and_then(|i| bar.widgets.get(&i.id))
                                .cloned();
                            let bx = if lead { &bar.lead } else { &bar.trail };
                            bx.insert_child_after(&w, after.as_ref());
                            bar.mirror.insert(*index, item.clone());
                            bar.widgets.insert(item.id.clone(), w);
                        }
                    }
                }
                bar.mirror.is_empty()
            })
            .unwrap_or(false)
        });
        if empty {
            BARS.with(|b| {
                let _ = b.remove(key);
            });
        }
        true
    }

    /// Apply a targeted change to one live item.
    pub(crate) fn patch_toolbar(h: &Handle, patch: &ToolbarPatch) {
        let Some((window, _)) = header_of(h) else {
            return;
        };
        let key = window.as_ptr() as usize;
        BARS.with(|b| {
            b.with(key, |bar| {
                bar.mirror.patch(patch);
                match patch {
                    ToolbarPatch::Focus { item } => {
                        if let Some(w) = bar.widgets.get(item) {
                            w.grab_focus();
                        }
                    }
                    ToolbarPatch::Text { item, text } => {
                        if let Some(w) = bar.widgets.get(item)
                            && let Some(e) = w.downcast_ref::<gtk4::SearchEntry>()
                            && e.text() != text.as_str()
                        {
                            // `set_text` emits `changed`, synchronously (see the entry's handler),
                            // which would report Day's own write back as typing.
                            bar.suppress.set(true);
                            e.set_text(text);
                            bar.suppress.set(false);
                        }
                    }
                    ToolbarPatch::Selected { item, index } => {
                        if let Some(w) = bar.widgets.get(item)
                            && let Some(bx) = w.downcast_ref::<gtk4::Box>()
                        {
                            // Suppressed like the toggle above: activating a grouped button emits
                            // `toggled` for it AND for the one going off.
                            bar.suppress.set(true);
                            let mut child = bx.first_child();
                            let mut i = 0usize;
                            while let Some(c) = child {
                                if let Some(t) = c.downcast_ref::<gtk4::ToggleButton>() {
                                    t.set_active(i == *index);
                                }
                                child = c.next_sibling();
                                i += 1;
                            }
                            bar.suppress.set(false);
                        }
                    }
                    ToolbarPatch::On { item, on } => {
                        if let Some(w) = bar.widgets.get(item)
                            && let Some(t) = w.downcast_ref::<gtk4::ToggleButton>()
                            && t.is_active() != *on
                        {
                            // Suppressed like the search field's set below: `set_active` emits
                            // `toggled`, which would report Day's own write back as a user action.
                            bar.suppress.set(true);
                            t.set_active(*on);
                            bar.suppress.set(false);
                        }
                    }
                    // No native completion list on this toolkit's search widget (docs/search.md).
                    ToolbarPatch::Suggestions { .. } => {}
                    ToolbarPatch::Label {
                        item,
                        label,
                        tooltip,
                    } => {
                        if let Some(w) = bar.widgets.get(item) {
                            // A button drawn with words shows the new ones; an icon button only
                            // ever carried them as its tooltip and accessible name.
                            if let Some(b) = w.downcast_ref::<gtk4::Button>()
                                && b.label().is_some()
                            {
                                b.set_label(label);
                            }
                            // A label item is its words.
                            if let Some(l) = w.downcast_ref::<gtk4::Label>() {
                                l.set_label(label);
                            }
                            w.set_tooltip_text(Some(tooltip.as_deref().unwrap_or(label)));
                            w.update_property(&[gtk4::accessible::Property::Label(label)]);
                        }
                    }
                    ToolbarPatch::Placeholder { item, text } => {
                        if let Some(w) = bar.widgets.get(item)
                            && let Some(e) = w.downcast_ref::<gtk4::SearchEntry>()
                        {
                            e.set_placeholder_text(Some(text));
                        }
                    }
                    ToolbarPatch::Enabled { item, on } => {
                        if let Some(w) = bar.widgets.get(item) {
                            w.set_sensitive(*on);
                        }
                    }
                }
            });
        });
    }
}

/// The widget for one item. `suppress` is the bar's flag for Day's own writes.
fn build_item(item: &ToolbarItem, suppress: &std::rc::Rc<std::cell::Cell<bool>>) -> gtk4::Widget {
    match &item.kind {
        ToolbarItemKind::Button => {
            let b = gtk4::Button::new();
            dress_button(&b, item);
            let action = item.action;
            if action != 0 {
                b.connect_clicked(move |_| {
                    ffi_guard::contain((), || {
                        emit(day_spec::WINDOW_NODE, Event::MenuAction(action));
                    });
                });
            }
            b.upcast()
        }
        ToolbarItemKind::Segmented { segments, selected } => {
            // GNOME's segmented control is a `.linked` box of grouped ToggleButtons: the
            // group makes the choice exclusive natively, and `.linked` draws them joined.
            let bx = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
            bx.add_css_class("linked");
            let action = item.action;
            let mut first: Option<gtk4::ToggleButton> = None;
            for (i, seg) in segments.iter().enumerate() {
                let b = gtk4::ToggleButton::new();
                match seg.icon.as_ref() {
                    Some(Icon::Symbol(sym)) if icon_name(*sym).is_some() => {
                        // `icon_name` is checked above, so this cannot paint the
                        // broken-image glyph.
                        if let Some(n) = icon_name(*sym) {
                            b.set_icon_name(n);
                        }
                    }
                    Some(Icon::Image(name)) => match crate::tinted_template_icon(name, None) {
                        Some(img) => b.set_child(Some(&img)),
                        None => b.set_label(&seg.title),
                    },
                    _ => b.set_label(&seg.title),
                }
                b.set_tooltip_text(Some(&seg.title));
                b.set_sensitive(item.enabled);
                b.add_css_class("flat");
                match &first {
                    None => first = Some(b.clone()),
                    Some(f) => b.set_group(Some(f)),
                }
                b.set_active(i == *selected);
                if action != 0 {
                    let suppress = suppress.clone();
                    b.connect_toggled(move |t| {
                        ffi_guard::contain((), || {
                            // Only the segment turning ON reports, and only when the
                            // change came from the user — a grouped set emits for both
                            // the button going off and the one coming on.
                            if suppress.get() || !t.is_active() {
                                return;
                            }
                            emit(
                                day_spec::WINDOW_NODE,
                                Event::ToolbarChanged {
                                    action,
                                    value: ToolbarValue::Selected(i),
                                },
                            );
                        });
                    });
                }
                bx.append(&b);
            }
            bx.upcast()
        }
        ToolbarItemKind::Toggle { on } => {
            let b = gtk4::ToggleButton::new();
            dress_button(&b, item);
            b.set_active(*on);
            let action = item.action;
            if action != 0 {
                let suppress = suppress.clone();
                b.connect_toggled(move |t| {
                    ffi_guard::contain((), || {
                        // `set_active` from the patch below emits `toggled` too, and this
                        // is the same handler a click uses — so without the guard day-core
                        // is told the USER flipped an item Day itself just flipped. Qt
                        // (`blockSignals`) and XAML (its own flag) suppress it in their
                        // shims; AppKit's `setState:` never fires the action. An app whose
                        // toggle runs a COMMAND rather than just storing a value sees the
                        // difference: the echo re-runs the command.
                        if suppress.get() {
                            return;
                        }
                        emit(
                            day_spec::WINDOW_NODE,
                            Event::ToolbarChanged {
                                action,
                                value: ToolbarValue::On(t.is_active()),
                            },
                        );
                    });
                });
            }
            b.upcast()
        }
        ToolbarItemKind::Menu { items } => {
            let b = gtk4::MenuButton::new();
            let group = gtk4::gio::SimpleActionGroup::new();
            let model = crate::build_gio_menu(items, &group);
            // The menu model names its actions `daymenu.aN`; inserting the group on the
            // button itself shadows the window's menu-bar group rather than replacing it.
            b.insert_action_group("daymenu", Some(&group));
            b.set_menu_model(Some(&model));
            // A pull-down takes the same two icon sources a plain button does. It used
            // to accept only a themed symbol and fall back to the LABEL for a bundled
            // image, so an app that dressed its menu button with its own artwork got a
            // word instead — on this backend alone.
            match item.icon.as_ref() {
                Some(Icon::Symbol(s)) => match icon_name(*s) {
                    Some(name) => b.set_icon_name(name),
                    None => b.set_label(&item.label),
                },
                Some(Icon::Image(name)) => match crate::tinted_template_icon(name, None) {
                    Some(img) => b.set_child(Some(&img)),
                    None => b.set_label(&item.label),
                },
                None => b.set_label(&item.label),
            }
            b.add_css_class("flat");
            b.set_tooltip_text(Some(item.tooltip.as_deref().unwrap_or(&item.label)));
            b.set_sensitive(item.enabled);
            b.upcast()
        }
        // `suggestions` unused: GTK4 deprecated GtkEntryCompletion and GtkSearchEntry
        // has no replacement, so there is no native completion list to fill.
        ToolbarItemKind::Search {
            text, placeholder, ..
        } => {
            let e = gtk4::SearchEntry::new();
            e.set_text(text);
            if !placeholder.is_empty() {
                e.set_placeholder_text(Some(placeholder));
            }
            // A header-bar search entry is sized, not stretched: GNOME keeps the title
            // visible beside it.
            e.set_max_width_chars(24);
            e.set_sensitive(item.enabled);
            let action = item.action;
            let suppress = suppress.clone();
            // `changed`, not `search-changed`: the latter is DEBOUNCED (~150 ms), so a
            // report arrived after the flag guarding a programmatic set had come down,
            // and Day's own write came back as typing. It also made the list lag the
            // field. `changed` fires inside the call that changed the text, so the flag
            // covers exactly Day's writes and every user edit reports as it happens,
            // including the one that empties the field.
            e.connect_changed(move |entry| {
                ffi_guard::contain((), || {
                    if suppress.get() || action == 0 {
                        return;
                    }
                    emit(
                        day_spec::WINDOW_NODE,
                        Event::ToolbarChanged {
                            action,
                            value: ToolbarValue::Text(entry.text().to_string()),
                        },
                    );
                });
            });
            // Enter submits (docs/search.md). `changed` above has already reported every edit,
            // synchronously, so the submit follows the last text and carries the same string.
            if action != 0 {
                e.connect_activate(move |entry| {
                    ffi_guard::contain((), || {
                        emit(
                            day_spec::WINDOW_NODE,
                            Event::ToolbarChanged {
                                action,
                                value: ToolbarValue::Submit(entry.text().to_string()),
                            },
                        );
                    });
                });
            }
            e.upcast()
        }
        ToolbarItemKind::Label => {
            let l = gtk4::Label::new(Some(&item.label));
            l.add_css_class("dim-label");
            l.upcast()
        }
        ToolbarItemKind::Separator => gtk4::Separator::new(gtk4::Orientation::Vertical).upcast(),
    }
}
