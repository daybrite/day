// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

// ---------------------------------------------------------------------------
// Qt: this crate's shim (src/lib-qt-shim.cpp) — a QPlainTextEdit (multi-line plain-text editor) with
// a native placeholder, word wrap, and an internal scrollbar, behind a flat C ABI. textChanged
// dispatches Event::TextChanged; programmatic setPlainText is wrapped in blockSignals so it never echoes
// back (like the searchfield shim). `measure` calls the shim's content-height helper, clamped to the
// [min_lines, max_lines] band (kept per handle since `measure` receives no props).
// ---------------------------------------------------------------------------

use day_spec::Event;
use day_spec::props::{TextAreaPatch as TextPatch, TextAreaProps as TextProps};
use day_spec::sidetable::SideTable;
use std::ffi::CStr;
use std::os::raw::{c_char, c_void};

use crate::{Qt, QtHandle, cstr};
use day_spec::{NodeId, Proposal, Size};

unsafe extern "C" {
    fn day_textarea_new(
        placeholder: *const c_char,
        initial: *const c_char,
        id: u64,
        cb: extern "C" fn(u64, *const c_char),
    ) -> *mut c_void;
    fn day_textarea_set_text(w: *mut c_void, text: *const c_char);
    fn day_textarea_set_submit(w: *mut c_void, id: u64, cb: extern "C" fn(u64));
    fn day_textarea_set_attrs(w: *mut c_void, editable: i32, selectable: i32);
    fn day_textarea_set_read_only(w: *mut c_void, read_only: i32);
    fn day_textarea_set_selectable(w: *mut c_void, selectable: i32);
    fn day_textarea_set_font(w: *mut c_void, pt: f64, weight: i32, italic: i32);
    fn day_textarea_measure(
        w: *mut c_void,
        avail_w: f64,
        min_lines: u32,
        max_lines: u32,
        out_w: *mut f64,
        out_h: *mut f64,
    );
}

day_core::tls_group! {
    // The line band per handle — `measure` gets no props, so remember min/max lines from `make`.
    // A SideTable, so the backend's release sweep retires the entry with the widget.
    static DIMS: SideTable<(u32, u32)> = SideTable::new();

}

extern "C" fn on_submit(id: u64) {
    // Contained: a panic unwinding into the C++ shim frame is UB (day-spec's ffi_guard).
    day_spec::ffi_guard::contain((), || crate::emit(NodeId(id), Event::Submitted));
}

extern "C" fn on_text(id: u64, text: *const c_char) {
    day_spec::ffi_guard::contain((), || {
        let s = if text.is_null() {
            String::new()
        } else {
            // SAFETY: non-null here; the shim passes a QByteArray's NUL-terminated data, alive for
            // this call.
            unsafe { CStr::from_ptr(text) }
                .to_string_lossy()
                .into_owned()
        };
        crate::emit(NodeId(id), Event::TextChanged(s));
    });
}

fn make(_backend: &mut Qt, p: &TextProps, id: NodeId) -> QtHandle {
    // SAFETY: a constructor on the GUI thread; the strings outlive the call and `on_text` carries
    // only the node id (crate note "Unsafe calls").
    let ptr = unsafe {
        day_textarea_new(
            cstr(&p.placeholder).as_ptr(),
            cstr(&p.text).as_ptr(),
            id.0,
            on_text,
        )
    };
    // Qt has no spell-check; editable + selectable are applied together (they interact).
    // SAFETY: `ptr` is the text area just created (crate note "Unsafe calls").
    unsafe { day_textarea_set_attrs(ptr, i32::from(p.editable), i32::from(p.selectable)) };
    if p.submit_on_enter {
        // SAFETY: `ptr` is the text area just created; `on_submit` carries only the node id (crate
        // note "Unsafe calls").
        unsafe { day_textarea_set_submit(ptr, id.0, on_submit) };
    }
    // The app's style, at the size and weight a label in it has.
    let font = crate::font_params(day_spec::FontSpec::new(p.font));
    // SAFETY: `ptr` is the text area just created (crate note "Unsafe calls").
    unsafe { day_textarea_set_font(ptr, font.pt, font.weight, font.italic) };
    DIMS.with(|m| m.insert(ptr as usize, (p.min_lines, p.max_lines)));
    QtHandle(ptr)
}

fn update(_backend: &mut Qt, h: &QtHandle, patch: &TextPatch) {
    // SAFETY: `h` is the text area `make` returned, still live; strings borrowed for each call
    // (crate note "Unsafe calls").
    unsafe {
        match patch {
            TextPatch::SetText(t) => day_textarea_set_text(h.0, cstr(t).as_ptr()),
            TextPatch::SetEditable(v) => day_textarea_set_read_only(h.0, i32::from(!*v)),
            TextPatch::SetSelectable(v) => day_textarea_set_selectable(h.0, i32::from(*v)),
            // Qt ships no built-in spell-check (Cap::TextSpellCheck = Unsupported).
            TextPatch::SetSpellCheck(_) => {}
        }
    }
}

fn measure(_backend: &mut Qt, h: &QtHandle, p: Proposal) -> Size {
    let (min_lines, max_lines) = DIMS.with(|m| m.get(h.0 as usize)).unwrap_or((1, 0));
    let avail_w = p.width.unwrap_or(300.0).max(120.0);
    let mut w = 0.0;
    let mut hh = 0.0;
    // SAFETY: `h` is the text area `make` returned; out-pointers name locals (crate note "Unsafe
    // calls").
    unsafe { day_textarea_measure(h.0, avail_w, min_lines, max_lines, &raw mut w, &raw mut hh) };
    Size::new(w.max(120.0), hh.max(24.0))
}

// Built-in dispatch adapters: the backend's realize/update matches call these (the downcasts
// the satellite-era `renderer!` macro used to generate).
pub(crate) fn realize_any(
    b: &mut crate::Qt,
    props: &dyn std::any::Any,
    id: day_spec::NodeId,
) -> crate::Handle {
    match day_spec::props_of::<TextProps>(day_spec::kinds::TEXT_AREA, "qt", props) {
        Some(p) => make(b, p, id),
        None => crate::placeholder_handle(day_spec::kinds::TEXT_AREA),
    }
}

pub(crate) fn update_any(b: &mut crate::Qt, h: crate::Handle, patch: &dyn std::any::Any) {
    if let Some(p) = patch.downcast_ref::<TextPatch>() {
        update(b, &h, p);
    }
}

pub(crate) fn measure_any(
    b: &mut crate::Qt,
    h: crate::Handle,
    p: day_spec::Proposal,
) -> day_spec::Size {
    measure(b, &h, p)
}
