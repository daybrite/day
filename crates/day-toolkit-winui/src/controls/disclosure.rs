// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

use crate::{WinHandle, Xaml};
use day_spec::controls::disclosure::{DisclosurePatch, DisclosureProps, KIND};
use day_spec::{Event, NodeId, Proposal, Size};
use std::ffi::{CString, c_char, c_int, c_void};

unsafe extern "C" {
    fn day_xaml_disclosure_new(
        title: *const c_char,
        expanded: c_int,
        id: u64,
        change: extern "C" fn(u64, c_int),
    ) -> *mut c_void;
    fn day_xaml_disclosure_title(h: *mut c_void, title: *const c_char);
    fn day_xaml_disclosure_expanded(h: *mut c_void, expanded: c_int);
    fn day_xaml_disclosure_measure_header(
        h: *mut c_void,
        avail_w: f64,
        w: *mut f64,
        height: *mut f64,
    );
}

extern "C" fn changed(id: u64, on: c_int) {
    crate::emit(NodeId(id), Event::ToggleChanged(on != 0));
}

fn make(_: &mut Xaml, props: &DisclosureProps, id: NodeId) -> WinHandle {
    let title = CString::new(props.title.as_str()).unwrap_or_default();
    // SAFETY: the UI-thread constructor copies the title. The Loaded callback receives
    // only the node id and schedules a new measurement once WinUI has applied its template.
    unsafe {
        let h = day_xaml_disclosure_new(title.as_ptr(), props.expanded.into(), id.0, changed);
        crate::ffi::day_xaml_on_control_loaded(h, id.0, crate::control_loaded);
        WinHandle(h)
    }
}

fn update(_: &mut Xaml, h: &WinHandle, patch: &DisclosurePatch) {
    // SAFETY: the renderer receives the live widget created by make.
    unsafe {
        match patch {
            DisclosurePatch::Title(s) => day_xaml_disclosure_title(
                h.0,
                CString::new(s.as_str()).unwrap_or_default().as_ptr(),
            ),
            DisclosurePatch::Expanded(on) => day_xaml_disclosure_expanded(h.0, (*on).into()),
        }
    }
}

fn measure(_: &mut Xaml, h: &WinHandle, p: Proposal) -> Size {
    let (mut width, mut height) = (0.0, 0.0);
    // SAFETY: both size outputs are writable for the duration of the call.
    unsafe {
        day_xaml_disclosure_measure_header(
            h.0,
            p.width.unwrap_or(-1.0),
            &raw mut width,
            &raw mut height,
        );
    }
    Size::new(width, height)
}

day_spec::renderer!(crate::RENDERERS, Xaml, kind: KIND, props: DisclosureProps,
    patch: DisclosurePatch, make: make, update: update, measure: measure);
