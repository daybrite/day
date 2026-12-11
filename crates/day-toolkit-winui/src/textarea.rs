// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

// ---------------------------------------------------------------------------
// XAML: this crate's C++/WinRT shim (src/lib-xaml-shim.cpp) — a multi-line TextBox (AcceptsReturn
// = true, TextWrapping = Wrap, a native PlaceholderText) boxed into a Day handle via the
// day_xaml_box/unbox seam that day-toolkit-xaml-sys exports. This mirrors the searchfield XAML renderer (own
// shim for the control; reuse the sys crate's generic measure), then clamps the natural height to the
// [min_lines, max_lines] band with an approximate line height. Windows-only, built in CI, not verified
// locally.
// ---------------------------------------------------------------------------

use day_spec::Event;
use day_spec::props::{TextAreaPatch as TextPatch, TextAreaProps as TextProps};
use day_spec::sidetable::SideTable;
use std::ffi::CStr;
use std::os::raw::{c_char, c_int, c_void};

use crate::{WinHandle, Xaml, cstr};
use day_spec::{NodeId, Proposal, Size};

// Approximate line height, as a multiple of the font size, for the min/max-lines clamp — XAML has no
// cheap exact per-control line metric here, and this backend is best-effort. 20 px for the 14 pt
// body text, the measured default.
const LINE_PER_PT: f64 = 20.0 / 14.0;
const PAD: f64 = 12.0;

unsafe extern "C" {
    fn day_textarea_xaml_new(
        placeholder: *const c_char,
        initial: *const c_char,
        id: u64,
        cb: extern "C" fn(u64, *const c_char),
    ) -> *mut c_void;
    fn day_textarea_xaml_set_text(w: *mut c_void, text: *const c_char);
    // The three attributes (docs/textarea.md). editable → TextBox::IsReadOnly, spell-check →
    // IsSpellCheckEnabled; selectable has no TextBox property and is emulated in the shim.
    fn day_textarea_xaml_set_editable(w: *mut c_void, on: c_int);
    fn day_textarea_xaml_set_selectable(w: *mut c_void, on: c_int);
    fn day_textarea_xaml_set_spellcheck(w: *mut c_void, on: c_int);
    fn day_textarea_xaml_set_font(w: *mut c_void, pt: f64, weight: c_int, italic: c_int);
    // Generic size hint from day-toolkit-xaml-sys (already linked), like the searchfield renderer.
    fn day_xaml_measure(
        w: *mut c_void,
        avail_w: f64,
        avail_h: f64,
        out_w: *mut f64,
        out_h: *mut f64,
    );
}

day_core::tls_group! {
    // The line band per handle (min and max lines, line height) — `measure` gets no props, so
    // remember them from `make`.
    // A SideTable, so the backend's release sweep retires the entry with the control.
    static DIMS: SideTable<(u32, u32, f64)> = SideTable::new();

}

extern "C" fn on_text(id: u64, text: *const c_char) {
    // Contained: a panic unwinding into the C++/WinRT shim frame is UB (day-spec's ffi_guard).
    day_spec::ffi_guard::contain((), || {
        let s = if text.is_null() {
            String::new()
        } else {
            // SAFETY: a non-null string from the shim is NUL-terminated (a `c_str()`) and lives for
            // the call.
            unsafe { CStr::from_ptr(text) }
                .to_string_lossy()
                .into_owned()
        };
        crate::emit(NodeId(id), Event::TextChanged(s));
    });
}

fn make(_backend: &mut Xaml, p: &TextProps, id: NodeId) -> WinHandle {
    // SAFETY: live shim handles on the UI thread (crate note "Unsafe calls").
    let ptr = unsafe {
        day_textarea_xaml_new(
            cstr(&p.placeholder).as_ptr(),
            cstr(&p.text).as_ptr(),
            id.0,
            on_text,
        )
    };
    // The attributes are applied at build too, not only through patches: a text_area that starts
    // read-only (or with spell-check off) must come up that way rather than after its first patch.
    // SAFETY: live shim handles on the UI thread (crate note "Unsafe calls").
    unsafe {
        day_textarea_xaml_set_editable(ptr, c_int::from(p.editable));
        day_textarea_xaml_set_selectable(ptr, c_int::from(p.selectable));
        day_textarea_xaml_set_spellcheck(ptr, c_int::from(p.spellcheck));
    }
    // The app's style, at the size, weight and slant a label in it has.
    let (pt, weight, italic, _) = crate::font_params(day_spec::FontSpec::new(p.font));
    // SAFETY: live shim handles on the UI thread (crate note "Unsafe calls").
    unsafe { day_textarea_xaml_set_font(ptr, pt, weight, italic) };
    DIMS.with(|m| m.insert(ptr as usize, (p.min_lines, p.max_lines, pt * LINE_PER_PT)));
    WinHandle(ptr)
}

fn update(_backend: &mut Xaml, h: &WinHandle, patch: &TextPatch) {
    match patch {
        // SAFETY: live shim handles on the UI thread (crate note "Unsafe calls").
        TextPatch::SetText(t) => unsafe { day_textarea_xaml_set_text(h.0, cstr(t).as_ptr()) },
        // SAFETY: live shim handles on the UI thread (crate note "Unsafe calls").
        TextPatch::SetEditable(v) => unsafe {
            day_textarea_xaml_set_editable(h.0, c_int::from(*v));
        },
        // Emulated, not native: TextBox has no IsTextSelectionEnabled (that is TextBlock's), so the
        // shim collapses selections as they form and suppresses the context menu (docs/textarea.md).
        // SAFETY: live shim handles on the UI thread (crate note "Unsafe calls").
        TextPatch::SetSelectable(v) => unsafe {
            day_textarea_xaml_set_selectable(h.0, c_int::from(*v));
        },
        // SAFETY: live shim handles on the UI thread (crate note "Unsafe calls").
        TextPatch::SetSpellCheck(v) => unsafe {
            day_textarea_xaml_set_spellcheck(h.0, c_int::from(*v));
        },
    }
}

fn measure(_backend: &mut Xaml, h: &WinHandle, p: Proposal) -> Size {
    let (min_lines, max_lines, line_h) = DIMS.with(|m| m.get(h.0 as usize)).unwrap_or((1, 0, 20.0));
    let avail_w = p.width.unwrap_or(300.0).max(160.0);
    let mut w = 0.0;
    let mut hh = 0.0;
    // SAFETY: live shim handles on the UI thread (crate note "Unsafe calls").
    unsafe { day_xaml_measure(h.0, avail_w, -1.0, &raw mut w, &raw mut hh) };
    let min_h = f64::from(min_lines) * line_h + PAD;
    let max_h = if max_lines > 0 {
        f64::from(max_lines) * line_h + PAD
    } else {
        f64::MAX
    };
    let hgt = hh.clamp(min_h, max_h);
    Size::new(avail_w, hgt)
}

// Built-in dispatch adapters: the backend's realize/update matches call these (the downcasts
// the satellite-era `renderer!` macro used to generate).
pub(crate) fn realize_any(
    b: &mut crate::Xaml,
    props: &dyn std::any::Any,
    id: day_spec::NodeId,
) -> crate::WinHandle {
    match day_spec::props_of::<TextProps>(day_spec::kinds::TEXT_AREA, "xaml", props) {
        Some(p) => make(b, p, id),
        None => crate::placeholder_handle(day_spec::kinds::TEXT_AREA),
    }
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "the handle arrives by reference from the `Toolkit` method that dispatches here"
)]
pub(crate) fn update_any(b: &mut crate::Xaml, h: &crate::WinHandle, patch: &dyn std::any::Any) {
    if let Some(p) = patch.downcast_ref::<TextPatch>() {
        update(b, h, p);
    }
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "the handle arrives by reference from the `Toolkit` method that dispatches here"
)]
pub(crate) fn measure_any(
    b: &mut crate::Xaml,
    h: &crate::WinHandle,
    p: day_spec::Proposal,
) -> day_spec::Size {
    measure(b, h, p)
}
