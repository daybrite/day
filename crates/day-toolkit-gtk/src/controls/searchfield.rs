// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

// ---------------------------------------------------------------------------
// GTK: GtkSearchEntry, a native search entry (magnifier + clear icon). Its "search-changed" signal
// fires on user input and on programmatic set_text, so a per-node `suppress` cell guards the
// programmatic sync in `update` from echoing back as an Event::TextChanged.
// ---------------------------------------------------------------------------

use day_spec::Event;
use day_spec::controls::searchfield::*;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use crate::Gtk;
use day_spec::{NodeId, Proposal, Size};
use gtk4::prelude::*;

struct SearchState {
    entry: gtk4::SearchEntry,
    suppress: Rc<Cell<bool>>,
}

day_core::tls_group! {
    static STATE: RefCell<HashMap<usize, SearchState>> = RefCell::new(HashMap::new());

}

fn key(w: &gtk4::Widget) -> usize {
    w.as_ptr() as usize
}

fn make(_backend: &mut Gtk, p: &SearchProps, id: NodeId) -> gtk4::Widget {
    let entry = gtk4::SearchEntry::new();
    if !p.placeholder.is_empty() {
        entry.set_placeholder_text(Some(&p.placeholder));
    }
    if !p.text.is_empty() {
        entry.set_text(&p.text);
    }
    let suppress = Rc::new(Cell::new(false));
    let sup = suppress.clone();
    entry.connect_search_changed(move |e| {
        if sup.get() {
            return;
        }
        crate::emit(id, Event::TextChanged(e.text().to_string()));
    });
    let w: gtk4::Widget = entry.clone().upcast();
    STATE.with(|m| {
        m.borrow_mut()
            .insert(key(&w), SearchState { entry, suppress })
    });
    w
}

fn update(_backend: &mut Gtk, h: &gtk4::Widget, patch: &SearchPatch) {
    let SearchPatch::SetText(t) = patch;
    STATE.with(|m| {
        let m = m.borrow();
        let Some(st) = m.get(&key(h)) else {
            return;
        };
        if st.entry.text().as_str() != t {
            st.suppress.set(true);
            st.entry.set_text(t);
            st.suppress.set(false);
        }
    });
}

fn measure(_backend: &mut Gtk, h: &gtk4::Widget, p: Proposal) -> Size {
    // Grow to the proposed width; natural (single-line) height. Asked with the size request
    // lifted: GTK never measures a widget smaller than its request, which Day set to the last
    // frame, so a field that filled a row once would report that width as its natural one, and
    // a wrapping row would break its line as soon as a sibling grew.
    let (req_w, req_h) = h.size_request();
    h.set_size_request(-1, -1);
    let (_, nat_w, _, _) = h.measure(gtk4::Orientation::Horizontal, -1);
    let (_, nat_h, _, _) = h.measure(gtk4::Orientation::Vertical, -1);
    h.set_size_request(req_w, req_h);
    let w = p.width.unwrap_or(f64::from(nat_w)).max(120.0);
    Size::new(w, f64::from(nat_h).max(24.0))
}

/// Drop the per-widget state when the widget goes away.
///
/// Without this the map grows by one entry per realized search field, and, worse, its key is
/// the widget's address, which the allocator reuses: a later widget landing on a freed address
/// would inherit the dead entry's suppress cell and entry and drive the wrong one.
fn release(_backend: &mut Gtk, h: &gtk4::Widget) {
    STATE.with(|m| {
        m.borrow_mut().remove(&key(h));
    });
}

day_spec::renderer!(crate::RENDERERS, Gtk,
    kind: KIND, props: SearchProps, patch: SearchPatch,
    make: make, update: update, measure: measure, release: release);
