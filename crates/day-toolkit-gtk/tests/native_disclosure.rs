// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

use day_spec::{
    Event, NodeId, Toolkit,
    controls::disclosure::{DisclosurePatch, DisclosureProps, KIND},
};
use day_toolkit_gtk::Gtk;
use gtk4::prelude::*;
use std::{cell::RefCell, rc::Rc};

fn main() {
    gtk4::init().expect("native disclosure test needs a display");
    let mut toolkit = Gtk::new();
    let events = Rc::new(RefCell::new(Vec::new()));
    let recorded = events.clone();
    toolkit.set_event_sink(Box::new(move |_, event| match event {
        Event::ToggleChanged(on) => recorded.borrow_mut().push(on),
        Event::Pressed => panic!("GTK must report its settled expansion state"),
        _ => {}
    }));
    let widget = toolkit.realize(
        KIND,
        &DisclosureProps {
            title: String::from("Fixture"),
            expanded: false,
            grouped: false,
        },
        NodeId(1),
    );
    let expander = widget.downcast_ref::<gtk4::Expander>().unwrap();
    for expected in [true, false, true] {
        expander.emit_activate();
        assert_eq!(expander.is_expanded(), expected);
        assert_eq!(events.take(), [expected]);
        toolkit.update(&widget, KIND, &DisclosurePatch::Expanded(expected), None);
        assert!(events.borrow().is_empty());
    }
    toolkit.update(&widget, KIND, &DisclosurePatch::Expanded(false), None);
    assert!(!expander.is_expanded());
    assert!(
        events.borrow().is_empty(),
        "binding write echoed as user input"
    );
}
