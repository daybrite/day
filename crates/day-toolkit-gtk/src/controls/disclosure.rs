// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

use crate::Gtk;
use day_spec::controls::disclosure::{DisclosurePatch, DisclosureProps, KIND};
use day_spec::{Event, NodeId, Proposal, Size};
use gtk4::prelude::*;

fn make(_: &mut Gtk, props: &DisclosureProps, id: NodeId) -> gtk4::Widget {
    let header = gtk4::Expander::new(Some(&props.title));
    header.set_expanded(props.expanded);
    // GtkExpander performs its default activation before notifying this property.
    let handler = header.connect_expanded_notify(move |widget| {
        crate::emit(id, Event::ToggleChanged(widget.is_expanded()));
    });
    // SAFETY: this renderer owns the key and stores only this expander's SignalHandlerId.
    unsafe { header.set_data("day-disclosure-notify", handler) };
    header.upcast()
}

fn update(_: &mut Gtk, h: &gtk4::Widget, patch: &DisclosurePatch) {
    if let Some(header) = h.downcast_ref::<gtk4::Expander>() {
        match patch {
            DisclosurePatch::Title(s) => header.set_label(Some(s)),
            DisclosurePatch::Expanded(on) => {
                if header.is_expanded() != *on {
                    // SAFETY: make installed this handler on the same live expander.
                    let handler = unsafe {
                        header
                            .data::<gtk4::glib::SignalHandlerId>("day-disclosure-notify")
                            .expect("expander handler")
                            .as_ref()
                    };
                    header.block_signal(handler);
                    header.set_expanded(*on);
                    header.unblock_signal(handler);
                }
            }
        }
    }
}

fn measure(_: &mut Gtk, h: &gtk4::Widget, _: Proposal) -> Size {
    // GTK places the label and native arrow together in the title widget.
    let title = h
        .downcast_ref::<gtk4::Expander>()
        .and_then(gtk4::Expander::label_widget)
        .and_then(|label| label.parent());
    let header = title.as_ref().unwrap_or(h);
    let (_, w, _, _) = header.measure(gtk4::Orientation::Horizontal, -1);
    let (_, h, _, _) = header.measure(gtk4::Orientation::Vertical, w);
    Size::new(w.into(), h.into())
}

day_spec::renderer!(crate::RENDERERS, Gtk, kind: KIND, props: DisclosureProps,
    patch: DisclosurePatch, make: make, update: update, measure: measure);
