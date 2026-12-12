// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

// ---------------------------------------------------------------------------
// Qt: this crate's shim (src/lib-qt-shim.cpp). Compact date = QDateEdit with calendar popup,
// Inline date = QCalendarWidget, time = QTimeEdit (with a seconds field when asked; Qt has no
// inline clock, so both time styles are the sectioned field). Values cross the flat C ABI as
// epoch days / seconds-of-day; the wire's numeric `Event::Custom` path decodes them.
// ---------------------------------------------------------------------------

use day_spec::Event;
use day_spec::controls::datetime::*;
use std::os::raw::{c_int, c_void};

use crate::{Qt, QtHandle};
use day_spec::{NodeId, Proposal, Size};

unsafe extern "C" {
    fn day_datetime_date_new(
        inline_style: c_int,
        epoch_days: i64,
        has_min: c_int,
        min_days: i64,
        has_max: c_int,
        max_days: i64,
        id: u64,
        cb: extern "C" fn(u64, i64),
    ) -> *mut c_void;
    fn day_datetime_date_set(w: *mut c_void, epoch_days: i64);
    fn day_datetime_time_new(
        with_seconds: c_int,
        secs: i64,
        id: u64,
        cb: extern "C" fn(u64, i64),
    ) -> *mut c_void;
    fn day_datetime_time_set(w: *mut c_void, secs: i64);
    // From day-toolkit-qt-sys (already linked into the binary):
    fn day_qt_size_hint(w: *mut c_void, out_w: *mut f64, out_h: *mut f64);
}

fn measure(_backend: &mut Qt, h: &QtHandle, _p: Proposal) -> Size {
    let mut w = 0.0;
    let mut hh = 0.0;
    // SAFETY: `h` is a live widget; out-pointers name locals (crate note "Unsafe calls").
    unsafe { day_qt_size_hint(h.0, &raw mut w, &raw mut hh) };
    Size::new(w.max(60.0), hh.max(22.0))
}

mod date_renderer {
    use super::*;

    extern "C" fn on_date(id: u64, epoch_days: i64) {
        crate::emit(
            NodeId(id),
            Event::Custom {
                tag: "datepicker:value",
                num: epoch_days as f64,
                text: String::new(),
            },
        );
    }

    fn make(_backend: &mut Qt, p: &DateProps, id: NodeId) -> QtHandle {
        // SAFETY: a constructor on the GUI thread; `on_date` carries only the node id (crate note
        // "Unsafe calls").
        let h = QtHandle(unsafe {
            day_datetime_date_new(
                c_int::from(p.style == Style::Inline),
                p.date.to_epoch_days(),
                c_int::from(p.min.is_some()),
                p.min.map_or(0, DayDate::to_epoch_days),
                c_int::from(p.max.is_some()),
                p.max.map_or(0, DayDate::to_epoch_days),
                id.0,
                on_date,
            )
        });
        set_enabled(&h, p.enabled);
        h
    }

    fn update(_backend: &mut Qt, h: &QtHandle, patch: &DatePatch) {
        match patch {
            // SAFETY: `h` is the DayDateWidget `make` returned, still live (crate note "Unsafe
            // calls").
            DatePatch::SetDate(d) => unsafe { day_datetime_date_set(h.0, d.to_epoch_days()) },
            DatePatch::SetEnabled(e) => set_enabled(h, *e),
        }
    }

    day_spec::renderer!(crate::RENDERERS, Qt,
        kind: DATE_KIND, props: DateProps, patch: DatePatch,
        make: make, update: update, measure: measure);
}

/// Gray the picker out or bring it back; a disabled `QWidget` disables the editors inside it.
fn set_enabled(h: &QtHandle, enabled: bool) {
    // SAFETY: `h` is a live widget `make` returned, on the GUI thread (crate note "Unsafe calls").
    unsafe { crate::ffi::day_qt_set_enabled(h.0, c_int::from(enabled)) };
}

mod time_renderer {
    use super::*;

    extern "C" fn on_time(id: u64, secs: i64) {
        crate::emit(
            NodeId(id),
            Event::Custom {
                tag: "timepicker:value",
                num: secs as f64,
                text: String::new(),
            },
        );
    }

    fn make(_backend: &mut Qt, p: &TimeProps, id: NodeId) -> QtHandle {
        // SAFETY: a constructor on the GUI thread; `on_time` carries only the node id (crate note
        // "Unsafe calls").
        let h = QtHandle(unsafe {
            day_datetime_time_new(
                c_int::from(p.seconds),
                p.time.seconds_of_day(),
                id.0,
                on_time,
            )
        });
        set_enabled(&h, p.enabled);
        h
    }

    fn update(_backend: &mut Qt, h: &QtHandle, patch: &TimePatch) {
        match patch {
            // SAFETY: `h` is the DayTimeWidget `make` returned, still live (crate note "Unsafe
            // calls").
            TimePatch::SetTime(t) => unsafe { day_datetime_time_set(h.0, t.seconds_of_day()) },
            TimePatch::SetEnabled(e) => set_enabled(h, *e),
        }
    }

    day_spec::renderer!(crate::RENDERERS, Qt,
        kind: TIME_KIND, props: TimeProps, patch: TimePatch,
        make: make, update: update, measure: measure);
}
