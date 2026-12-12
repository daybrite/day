// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

// ---------------------------------------------------------------------------
// Android: this crate's Java factory (`dev.daybrite.day.piece.datetime.DayDateTime`, bundled
// in src/DayDateTime.java and folded into the app's Gradle build via [package.metadata.day.android]).
// Compact = a value button launching the modal MaterialDatePicker / MaterialTimePicker through
// DayActivity's FragmentManager (the Material idiom: a dialog, not a popover); Inline = the
// framework DatePicker / TimePicker widgets. Picks come back through DayBridge.nativeOnEvent
// kind 12 → `Event::Custom { tag: "", num, .. }` carrying epoch days / seconds-of-day.
// ---------------------------------------------------------------------------

use crate::{AHandle, DayBridge, Material, java};
use day_spec::NodeId;
use day_spec::controls::datetime::*;

// This piece's Java class (src/DayDateTime.java, on the app classpath at build).
crate::java_class! {
    DayDateTime => dev.daybrite.day.piece.datetime.DayDateTime,
    methods {
        static fn makeDatePicker(id: jlong, inline: jboolean, days: jlong, has_min: jboolean,
            min: jlong, has_max: jboolean, max: jlong) -> android.view.View,
        static fn setDate(view: android.view.View, days: jlong),
        static fn makeTimePicker(id: jlong, inline: jboolean, seconds: jlong) -> android.view.View,
        static fn setTime(view: android.view.View, seconds: jlong),
    },
}

/// Gray the picker out or bring it back: the compact value button and the inline widgets are
/// both plain Views, so `View.setEnabled` covers either.
fn set_enabled(h: &AHandle, enabled: bool) {
    java(|env| DayBridge::setEnabled(env, h.0.as_obj(), enabled));
}

mod date_renderer {
    use super::*;

    fn make(_backend: &mut Material, p: &DateProps, id: NodeId) -> AHandle {
        let h = crate::realize("date_picker", |env| {
            DayDateTime::makeDatePicker(
                env,
                id.0 as i64,
                p.style == Style::Inline,
                p.date.to_epoch_days(),
                p.min.is_some(),
                p.min.map_or(0, DayDate::to_epoch_days),
                p.max.is_some(),
                p.max.map_or(0, DayDate::to_epoch_days),
            )
        });
        set_enabled(&h, p.enabled);
        h
    }

    fn update(_backend: &mut Material, h: &AHandle, patch: &DatePatch) {
        match patch {
            DatePatch::SetDate(d) => {
                let days = d.to_epoch_days();
                java(|env| DayDateTime::setDate(env, h.0.as_obj(), days));
            }
            DatePatch::SetEnabled(e) => set_enabled(h, *e),
        }
    }

    day_spec::renderer!(crate::RENDERERS, Material,
        kind: DATE_KIND, props: DateProps, patch: DatePatch,
        make: make, update: update);
}

mod time_renderer {
    use super::*;

    #[expect(
        clippy::trivially_copy_pass_by_ref,
        reason = "`day_spec::renderer!` fixes the signature: the props arrive by reference"
    )]
    fn make(_backend: &mut Material, p: &TimeProps, id: NodeId) -> AHandle {
        // `seconds` is a documented no-op: neither Material nor the framework clock edits seconds.
        let h = crate::realize("time_picker", |env| {
            DayDateTime::makeTimePicker(
                env,
                id.0 as i64,
                p.style == Style::Inline,
                p.time.seconds_of_day(),
            )
        });
        set_enabled(&h, p.enabled);
        h
    }

    #[expect(
        clippy::trivially_copy_pass_by_ref,
        reason = "`day_spec::renderer!` fixes the signature: the patch arrives by reference"
    )]
    fn update(_backend: &mut Material, h: &AHandle, patch: &TimePatch) {
        match patch {
            TimePatch::SetTime(t) => {
                let secs = t.seconds_of_day();
                java(|env| DayDateTime::setTime(env, h.0.as_obj(), secs));
            }
            TimePatch::SetEnabled(e) => set_enabled(h, *e),
        }
    }

    day_spec::renderer!(crate::RENDERERS, Material,
        kind: TIME_KIND, props: TimeProps, patch: TimePatch,
        make: make, update: update);
}
