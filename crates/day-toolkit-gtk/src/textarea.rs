// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

// ---------------------------------------------------------------------------
// GTK: a GtkTextView inside a GtkScrolledWindow (vertical scrolling only), wrapped in a GtkOverlay that
// carries a dim placeholder GtkLabel pinned top-left (GtkTextView has no native placeholder). The
// buffer's "changed" signal fires on user input and on programmatic set_text, so a per-node `suppress`
// cell guards the programmatic sync in `update` from echoing back as an Event::TextChanged. `measure`
// grows the editor's height with its content between `min_lines` and `max_lines`, then the scrolled
// window scrolls.
//
// GtkTextView has no selection switch, so `selectable = false` is emulated (Cap::TextSelectable
// `Emulated`, docs/textarea.md): every selection the buffer reports through `mark-set` collapses to
// the insertion point, the copy/cut/select-all keybinding signals stop before their default
// handlers, and the context menu (right click, the Menu key, the app's extra menu) is set aside.
// Typing is untouched; editability is its own native property.
//
// The app's style (`TextAreaProps::font`) reaches the text view and the placeholder through a CSS
// class per resolved size and weight, each registered with the display once; GTK styles widgets
// through CSS, and a provider per widget is deprecated.
// ---------------------------------------------------------------------------

use day_spec::Event;
use day_spec::props::{TextAreaPatch as TextPatch, TextAreaProps as TextProps};
use std::cell::Cell;
use std::rc::Rc;

use crate::Gtk;
use day_spec::sidetable::SideTable;
use day_spec::{NodeId, Proposal, Size, ffi_guard};
use gtk4::prelude::*;

// Text view margins (px) — a little breathing room around the text; `PAD` is their vertical sum, used
// so the line-based min/max height band lines up with the measured content height.
const MARGIN_V: i32 = 4;
const MARGIN_H: i32 = 6;
const PAD: f64 = (2 * MARGIN_V) as f64;

struct TAState {
    textview: gtk4::TextView,
    buffer: gtk4::TextBuffer,
    suppress: Rc<Cell<bool>>,
    line_h: f64,
    min_lines: u32,
    max_lines: u32,
    /// `TextAreaProps::selectable`, read by the emulation's handlers.
    selectable: Rc<Cell<bool>>,
    /// The app's extra context-menu model, held aside while selection is off.
    extra_menu: Option<gtk4::gio::MenuModel>,
}

day_core::tls_group! {
    /// Overlay widget ptr → text-area state. A [`SideTable`]: no local release path exists
    /// here, so the backend's release sweep is what drops a dead editor's entry.
    static STATE: SideTable<TAState> = SideTable::new();

    /// The font classes already registered with the display (see the header).
    static FONT_CLASSES: std::cell::RefCell<std::collections::HashSet<String>> =
        std::cell::RefCell::new(std::collections::HashSet::new());
}

/// The CSS class that draws text in `spec`, registered with the display the first time it is
/// asked for, and the font's description, for the line height.
fn font_class(spec: day_spec::FontSpec) -> (String, gtk4::pango::FontDescription) {
    let px = crate::resolved_font_px(spec);
    let weight = spec.weight.unwrap_or(crate::gtk_style(spec.style).1);
    let mut desc = crate::default_ui_font_desc();
    desc.set_absolute_size(px * f64::from(gtk4::pango::SCALE));
    desc.set_weight(crate::pango_weight(weight));
    let class = format!("day-text-area-{}-{}", (px * 100.0).round(), weight.css());
    let fresh = FONT_CLASSES.with(|known| known.borrow_mut().insert(class.clone()));
    if fresh && let Some(display) = gtk4::gdk::Display::default() {
        let provider = gtk4::CssProvider::new();
        provider.load_from_data(&format!(
            ".{class} {{ font-size: {px}px; font-weight: {}; }}",
            weight.css()
        ));
        gtk4::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }
    (class, desc)
}

fn key(w: &gtk4::Widget) -> usize {
    w.as_ptr() as usize
}

fn buffer_text(b: &gtk4::TextBuffer) -> String {
    b.text(&b.start_iter(), &b.end_iter(), false).to_string()
}

fn make(_backend: &mut Gtk, p: &TextProps, id: NodeId) -> gtk4::Widget {
    let textview = gtk4::TextView::new();
    textview.set_wrap_mode(gtk4::WrapMode::WordChar);
    // GtkTextView honors editability natively; selection off is emulated (`emulate_unselectable`)
    // and there is no built-in spell-check (Cap::TextSpellCheck is Unsupported here).
    textview.set_editable(p.editable);
    textview.set_top_margin(MARGIN_V);
    textview.set_bottom_margin(MARGIN_V);
    textview.set_left_margin(MARGIN_H);
    textview.set_right_margin(MARGIN_H);
    let buffer = textview.buffer();
    if !p.text.is_empty() {
        buffer.set_text(&p.text);
    }

    // The app's style, and one line's pixel height in it, for the line-based min/max band.
    let (font_class, font) = font_class(day_spec::FontSpec::new(p.font));
    textview.add_css_class(&font_class);
    let ctx = textview.pango_context();
    let layout = gtk4::pango::Layout::new(&ctx);
    layout.set_font_description(Some(&font));
    layout.set_text("Ag");
    let line_h = f64::from(layout.pixel_size().1);

    // Submit-on-enter: claim a plain Return/Enter press as `Event::Submitted`; Shift+Return
    // falls through to the buffer as a line break. CAPTURE phase, so the press never reaches
    // the GtkTextView's own key handling.
    if p.submit_on_enter {
        let keys = gtk4::EventControllerKey::new();
        keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
        keys.connect_key_pressed(move |_, keyval, _, state| {
            // Contained with Proceed: a panic must not swallow the key press.
            ffi_guard::contain(gtk4::glib::Propagation::Proceed, || {
                let enter = matches!(keyval, gtk4::gdk::Key::Return | gtk4::gdk::Key::KP_Enter);
                if enter && !state.contains(gtk4::gdk::ModifierType::SHIFT_MASK) {
                    crate::emit(id, Event::Submitted);
                    return gtk4::glib::Propagation::Stop;
                }
                gtk4::glib::Propagation::Proceed
            })
        });
        textview.add_controller(keys);
    }

    let scroll = gtk4::ScrolledWindow::new();
    scroll.set_policy(gtk4::PolicyType::Never, gtk4::PolicyType::Automatic);
    scroll.set_hexpand(true);
    scroll.set_vexpand(true);
    scroll.set_child(Some(&textview));

    let overlay = gtk4::Overlay::new();
    overlay.set_child(Some(&scroll));

    // Placeholder overlay: a dim label at the text origin, non-interactive, shown only when empty.
    let placeholder = gtk4::Label::new(Some(&p.placeholder));
    placeholder.add_css_class("dim-label");
    placeholder.add_css_class(&font_class);
    placeholder.set_halign(gtk4::Align::Start);
    placeholder.set_valign(gtk4::Align::Start);
    placeholder.set_margin_start(MARGIN_H);
    placeholder.set_margin_top(MARGIN_V);
    placeholder.set_can_target(false);
    placeholder.set_visible(p.text.is_empty());
    overlay.add_overlay(&placeholder);

    let suppress = Rc::new(Cell::new(false));
    let sup = suppress.clone();
    let ph = placeholder.clone();
    buffer.connect_changed(move |b| {
        ffi_guard::contain((), || {
            let text = buffer_text(b);
            ph.set_visible(text.is_empty());
            if sup.get() {
                return;
            }
            crate::emit(id, Event::TextChanged(text));
        });
    });

    let selectable = Rc::new(Cell::new(true));
    emulate_unselectable(&textview, &buffer, &selectable);

    let w: gtk4::Widget = overlay.upcast();
    let mut state = TAState {
        textview,
        buffer,
        suppress,
        line_h,
        min_lines: p.min_lines,
        max_lines: p.max_lines,
        selectable,
        extra_menu: None,
    };
    set_selectable(&mut state, p.selectable);
    STATE.with(|m| m.insert(key(&w), state));
    w
}

/// Wire the selection-off emulation. Each handler acts only while `selectable` is off.
///
/// - `mark-set`: a selection (a drag, a double click, Shift+arrows, a programmatic one)
///   collapses to the insertion point as soon as the buffer reports it, before the buffer's own
///   handler offers it as the PRIMARY selection.
/// - `copy-clipboard`, `cut-clipboard`, `select-all`: the keybinding signals behind Ctrl+C,
///   Ctrl+X and Ctrl+A stop before their default handlers run.
/// - A capture-phase secondary click claims its press, so the view's own menu never opens.
fn emulate_unselectable(
    textview: &gtk4::TextView,
    buffer: &gtk4::TextBuffer,
    selectable: &Rc<Cell<bool>>,
) {
    let sel = selectable.clone();
    // `place_cursor` moves `insert` before `selection_bound`, so the nested `mark-set` for
    // `insert` still sees a selection: without the guard the collapse recurses until the stack
    // overflows (a drag in GtkTextView selects from an anonymous mark on every motion).
    let collapsing = Cell::new(false);
    buffer.connect_mark_set(move |b, _, _| {
        ffi_guard::contain((), || {
            if !sel.get() && !collapsing.get() && b.has_selection() {
                collapsing.set(true);
                b.place_cursor(&b.iter_at_mark(&b.get_insert()));
                collapsing.set(false);
            }
        });
    });
    for signal in ["copy-clipboard", "cut-clipboard", "select-all"] {
        let sel = selectable.clone();
        textview.connect_local(signal, false, move |args| {
            if !sel.get()
                && let Some(Ok(view)) = args.first().map(gtk4::glib::Value::get::<gtk4::TextView>)
            {
                view.stop_signal_emission_by_name(signal);
            }
            None
        });
    }
    let menu = gtk4::GestureClick::new();
    menu.set_button(gtk4::gdk::BUTTON_SECONDARY);
    menu.set_propagation_phase(gtk4::PropagationPhase::Capture);
    let sel = selectable.clone();
    menu.connect_pressed(move |g, _, _, _| {
        if !sel.get() {
            g.set_state(gtk4::EventSequenceState::Claimed);
        }
    });
    textview.add_controller(menu);
}

/// Turn selection on or off (`TextAreaProps::selectable`, `TextAreaPatch::SetSelectable`).
/// Turning it off collapses the current selection and sets the context menu aside: the
/// `menu.popup` action (the Menu key, Shift+F10) is disabled and the app's extra menu held.
fn set_selectable(st: &mut TAState, on: bool) {
    if st.selectable.replace(on) == on {
        return;
    }
    st.textview.action_set_enabled("menu.popup", on);
    if on {
        st.textview.set_extra_menu(st.extra_menu.take().as_ref());
    } else {
        st.extra_menu = st.textview.extra_menu();
        st.textview.set_extra_menu(None::<&gtk4::gio::MenuModel>);
        if st.buffer.has_selection() {
            st.buffer
                .place_cursor(&st.buffer.iter_at_mark(&st.buffer.get_insert()));
        }
    }
}

fn update(_backend: &mut Gtk, h: &gtk4::Widget, patch: &TextPatch) {
    STATE.with(|m| {
        m.with(key(h), |st| match patch {
            TextPatch::SetText(t) => {
                if buffer_text(&st.buffer) != *t {
                    st.suppress.set(true);
                    st.buffer.set_text(t); // fires "changed" → placeholder updates; emit suppressed
                    st.suppress.set(false);
                }
            }
            TextPatch::SetEditable(v) => st.textview.set_editable(*v),
            TextPatch::SetSelectable(v) => set_selectable(st, *v),
            // GtkTextView has no spell-check (see the make() note).
            TextPatch::SetSpellCheck(_) => {}
        });
    });
}

/// The buffer's contents of the text area `h` backs, for `read_native`; `None` when `h` is not
/// a text area's overlay.
pub(crate) fn text_of(h: &gtk4::Widget) -> Option<String> {
    STATE.with(|m| m.with(key(h), |st| buffer_text(&st.buffer)))
}

fn measure(_backend: &mut Gtk, h: &gtk4::Widget, p: Proposal) -> Size {
    STATE
        .with(|m| {
            m.with(key(h), |st| {
                let (_, nat_w, _, _) = st.textview.measure(gtk4::Orientation::Horizontal, -1);
                let avail_w = p.width.unwrap_or(f64::from(nat_w)).max(120.0);
                // Natural content height at the proposed width (includes the text view margins).
                let (_, nat_h, _, _) = st
                    .textview
                    .measure(gtk4::Orientation::Vertical, avail_w as i32);
                let min_h = f64::from(st.min_lines) * st.line_h + PAD;
                let max_h = if st.max_lines > 0 {
                    f64::from(st.max_lines) * st.line_h + PAD
                } else {
                    f64::MAX
                };
                let hgt = f64::from(nat_h).clamp(min_h, max_h);
                Size::new(avail_w, hgt)
            })
        })
        .unwrap_or_else(|| {
            let (_, nat_w, _, _) = h.measure(gtk4::Orientation::Horizontal, -1);
            Size::new(p.width.unwrap_or(f64::from(nat_w)).max(120.0), 44.0)
        })
}

// Built-in dispatch adapters: the backend's realize/update matches call these (the downcasts
// the satellite-era `renderer!` macro used to generate).
pub(crate) fn realize_any(
    b: &mut crate::Gtk,
    props: &dyn std::any::Any,
    id: day_spec::NodeId,
) -> crate::Handle {
    // A wrong payload degrades to the placeholder (props_of reports it) — never a panic.
    match day_spec::props_of::<TextProps>(day_spec::kinds::TEXT_AREA, "gtk", props) {
        Some(p) => make(b, p, id),
        None => crate::placeholder_label(day_spec::kinds::TEXT_AREA),
    }
}

pub(crate) fn update_any(b: &mut crate::Gtk, h: &crate::Handle, patch: &dyn std::any::Any) {
    if let Some(p) = patch.downcast_ref::<TextPatch>() {
        update(b, h, p);
    }
}

pub(crate) fn measure_any(
    b: &mut crate::Gtk,
    h: &crate::Handle,
    p: day_spec::Proposal,
) -> day_spec::Size {
    measure(b, h, p)
}
