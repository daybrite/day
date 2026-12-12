// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

// ---------------------------------------------------------------------------
// UIKit: UIDatePicker for both pieces. Compact → .compact (field → calendar popover / time
// keypad, the modern iOS idiom), Inline → .inline for dates (embedded calendar) and .wheels for
// times (iOS has no inline clock face; wheels are its embedded time UI). Calendar/timeZone pinned
// to proleptic-Gregorian GMT (locale stays the user's) so civil values map 1:1 onto NSDate epoch
// seconds. iOS 15 floor ⊇ every style used here.
// ---------------------------------------------------------------------------

use day_spec::Event;
use day_spec::controls::datetime::*;
use std::cell::RefCell;
use std::collections::HashMap;

use crate::Uikit;
use day_spec::{NodeId, Proposal, Size};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObjectProtocol};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_core_foundation::CGSize;
use objc2_foundation::{NSCalendar, NSCalendarIdentifierGregorian, NSDate, NSTimeZone};
use objc2_ui_kit::{UIControlEvents, UIDatePicker, UIDatePickerMode, UIDatePickerStyle, UIView};

struct TargetIvars {
    node: NodeId,
    /// `true` → this target belongs to a time picker (report seconds-of-day, not epoch days).
    time: bool,
}

define_class!(
    #[unsafe(super(objc2_foundation::NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "DayDateTimeUIKitTarget"]
    #[ivars = TargetIvars]
    struct DateTimeTarget;

    unsafe impl NSObjectProtocol for DateTimeTarget {}

    impl DateTimeTarget {
        #[unsafe(method(fire:))]
        fn fire(&self, sender: &AnyObject) {
            let Some(p) = sender.downcast_ref::<UIDatePicker>() else {
                return;
            };
            let ti = p.date().timeIntervalSince1970();
            let iv = self.ivars();
            if iv.time {
                let t = DayTime::from_seconds_of_day(ti.rem_euclid(86_400.0).round() as i64);
                crate::emit(iv.node, Event::custom("timepicker:value", t.to_string()));
            } else {
                let d = DayDate::from_epoch_days((ti / 86_400.0).floor() as i64);
                crate::emit(iv.node, Event::custom("datepicker:value", d.to_string()));
            }
        }
    }
);

impl DateTimeTarget {
    fn new(mtm: MainThreadMarker, node: NodeId, time: bool) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(TargetIvars { node, time });
        // SAFETY: `this` is a fresh DayDateTimeTarget with ivars set; NSObject's `init` takes no
        // arguments and returns the initialized object.
        unsafe { msg_send![super(this), init] }
    }
}

day_core::tls_group! {
    static TARGETS: RefCell<HashMap<usize, Retained<DateTimeTarget>>> =
        RefCell::new(HashMap::new());

}

fn date_at_epoch_seconds(secs: i64) -> Retained<NSDate> {
    NSDate::dateWithTimeIntervalSince1970(secs as f64)
}

/// A shared `UIDatePicker` skeleton pinned to Gregorian GMT (user locale kept for display).
fn make_picker(
    mode: UIDatePickerMode,
    style: UIDatePickerStyle,
    node: NodeId,
    time: bool,
) -> (Retained<UIDatePicker>, Retained<UIView>) {
    let mtm = MainThreadMarker::new().unwrap();
    let p = UIDatePicker::new(mtm);
    p.setDatePickerMode(mode);
    p.setPreferredDatePickerStyle(style);
    let gmt = NSTimeZone::timeZoneForSecondsFromGMT(0);
    p.setTimeZone(Some(&gmt));
    // SAFETY: unaudited Apple API; live operands on the main thread (crate note "Unsafe calls").
    if let Some(cal) = NSCalendar::calendarWithIdentifier(unsafe { NSCalendarIdentifierGregorian })
    {
        cal.setTimeZone(&gmt);
        // A calendar made from an identifier starts its weeks on Sunday whatever the region;
        // the user's own calendar says where the week starts for them.
        let own = NSCalendar::currentCalendar();
        cal.setFirstWeekday(own.firstWeekday());
        cal.setMinimumDaysInFirstWeek(own.minimumDaysInFirstWeek());
        p.setCalendar(Some(&cal));
    }
    let target = DateTimeTarget::new(mtm, node, time);
    // SAFETY: UIControl does not retain its target; `TARGETS` holds `target` until `release` drops
    // it with the picker. Main thread (`mtm`); `fire:` takes the sender.
    unsafe {
        p.addTarget_action_forControlEvents(
            Some(&target as &DateTimeTarget as &AnyObject),
            sel!(fire:),
            UIControlEvents::ValueChanged,
        );
    }
    let view: Retained<UIView> = Retained::from(<UIDatePicker as AsRef<UIView>>::as_ref(&p));
    TARGETS.with(|m| {
        m.borrow_mut()
            .insert(std::ptr::from_ref::<UIView>(view.as_ref()) as usize, target)
    });
    (p, view)
}

fn set_if_changed(p: &UIDatePicker, secs: i64) {
    if p.date().timeIntervalSince1970() as i64 != secs {
        p.setDate(&date_at_epoch_seconds(secs));
    }
}

fn measure_picker(h: &Retained<UIView>, p: Proposal) -> Size {
    let style = (**h)
        .downcast_ref::<UIDatePicker>()
        .map(UIDatePicker::datePickerStyle);
    match style {
        // The compact pill hugs its value. Asked what fits in no space at all, the picker
        // answers with the pill's own size; asked about any real width it echoes that width
        // back (the compact view stretches to fill and right-aligns its pill inside), which
        // measured a row's two pickers as wide as the row and clipped the second. A pill that
        // hugs sits at the row's trailing edge, where a settings row puts it, and two of them
        // sit side by side.
        Some(UIDatePickerStyle::Compact) => {
            let s = h.sizeThatFits(CGSize::new(0.0, 0.0));
            Size::new(s.width.ceil().max(44.0), s.height.ceil().max(28.0))
        }
        // The inline calendar spans the row it is given, as it does in a Settings cell: its
        // own width is only the least it draws at, and left there it stood in the leading
        // three quarters of a card with its month arrows mid-row.
        Some(UIDatePickerStyle::Inline) => {
            let s = h.sizeThatFits(CGSize::new(p.width.unwrap_or(0.0), 1.0e6));
            Size::new(
                p.width.map_or(s.width, |w| w.max(s.width)).ceil(),
                s.height.ceil(),
            )
        }
        // Wheels report their intrinsic size whatever the probe.
        _ => {
            let cap = p.width.unwrap_or(400.0).clamp(60.0, 400.0);
            let s = h.sizeThatFits(CGSize::new(cap, 1.0e6));
            Size::new(
                s.width.ceil().clamp(60.0, cap.ceil()),
                s.height.ceil().max(28.0),
            )
        }
    }
}

/// Drop the retained target when the picker goes away (shared by both renderers, as the map is).
///
/// Without this the map grows by one entry per realized picker, and, worse, its key is the
/// view's address, which the allocator reuses: a later view landing on a freed address would
/// inherit the dead node's target.
fn release(_backend: &mut Uikit, h: &Retained<UIView>) {
    TARGETS.with(|m| {
        m.borrow_mut()
            .remove(&(std::ptr::from_ref::<UIView>(h.as_ref()) as usize));
    });
}

mod date_renderer {
    use super::*;

    fn make(_backend: &mut Uikit, p: &DateProps, id: NodeId) -> Retained<UIView> {
        let (picker, view) = make_picker(
            UIDatePickerMode::Date,
            match p.style {
                Style::Inline => UIDatePickerStyle::Inline,
                Style::Automatic | Style::Compact => UIDatePickerStyle::Compact,
            },
            id,
            false,
        );
        picker.setDate(&date_at_epoch_seconds(p.date.to_epoch_days() * 86_400));
        if let Some(min) = p.min {
            picker.setMinimumDate(Some(&date_at_epoch_seconds(min.to_epoch_days() * 86_400)));
        }
        if let Some(max) = p.max {
            picker.setMaximumDate(Some(&date_at_epoch_seconds(max.to_epoch_days() * 86_400)));
        }
        picker.setEnabled(p.enabled);
        view
    }

    fn update(_backend: &mut Uikit, h: &Retained<UIView>, patch: &DatePatch) {
        let Some(p) = (**h).downcast_ref::<UIDatePicker>() else {
            return;
        };
        match patch {
            DatePatch::SetDate(d) => set_if_changed(p, d.to_epoch_days() * 86_400),
            DatePatch::SetEnabled(e) => p.setEnabled(*e),
        }
    }

    fn measure(_backend: &mut Uikit, h: &Retained<UIView>, p: Proposal) -> Size {
        measure_picker(h, p)
    }

    day_spec::renderer!(crate::RENDERERS, Uikit,
        kind: DATE_KIND, props: DateProps, patch: DatePatch,
        make: make, update: update, measure: measure, release: release);
}

mod time_renderer {
    use super::*;

    #[expect(
        clippy::trivially_copy_pass_by_ref,
        reason = "`day_spec::renderer!` fixes the signature: the props arrive by reference"
    )]
    fn make(_backend: &mut Uikit, p: &TimeProps, id: NodeId) -> Retained<UIView> {
        // `seconds` is a documented no-op: UIDatePicker has no seconds field (docs/datepicker.md).
        let (picker, view) = make_picker(
            UIDatePickerMode::Time,
            match p.style {
                // iOS has no inline clock face; wheels are its embedded time UI.
                Style::Inline => UIDatePickerStyle::Wheels,
                Style::Automatic | Style::Compact => UIDatePickerStyle::Compact,
            },
            id,
            true,
        );
        picker.setDate(&date_at_epoch_seconds(p.time.seconds_of_day()));
        picker.setEnabled(p.enabled);
        view
    }

    #[expect(
        clippy::trivially_copy_pass_by_ref,
        reason = "`day_spec::renderer!` fixes the signature: the patch arrives by reference"
    )]
    fn update(_backend: &mut Uikit, h: &Retained<UIView>, patch: &TimePatch) {
        let Some(p) = (**h).downcast_ref::<UIDatePicker>() else {
            return;
        };
        match patch {
            TimePatch::SetTime(t) => set_if_changed(p, t.seconds_of_day()),
            TimePatch::SetEnabled(e) => p.setEnabled(*e),
        }
    }

    fn measure(_backend: &mut Uikit, h: &Retained<UIView>, p: Proposal) -> Size {
        measure_picker(h, p)
    }

    day_spec::renderer!(crate::RENDERERS, Uikit,
        kind: TIME_KIND, props: TimeProps, patch: TimePatch,
        make: make, update: update, measure: measure, release: release);
}
