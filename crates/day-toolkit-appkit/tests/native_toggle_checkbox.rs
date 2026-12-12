// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

#[cfg(not(target_os = "macos"))]
fn main() {}

/// A toggle drawn as a check box (docs/toggle.md "Styles") against the real `NSButton`: a click
/// reports `Event::ToggleChanged` rather than a press, a patch moves it, and `read_native` reads
/// its state as `checked`. The switch style stays an `NSSwitch`.
#[cfg(target_os = "macos")]
fn main() {
    use std::{cell::RefCell, rc::Rc};

    use day_spec::props::{TogglePatch, ToggleProps, ToggleStyle};
    use day_spec::{Event, NodeId, Toolkit, kinds};
    use day_toolkit_appkit::AppKit;
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSApplication, NSButton, NSSwitch};

    const CHECK: NodeId = NodeId(61);
    const SWITCH: NodeId = NodeId(62);

    let mtm = MainThreadMarker::new().expect("native test runs on main thread");
    let _app = NSApplication::sharedApplication(mtm);
    let mut toolkit = AppKit::new();
    let events = Rc::new(RefCell::new(Vec::new()));
    let captured = events.clone();
    toolkit.set_event_sink(Box::new(move |node, event| {
        captured.borrow_mut().push((node, event));
    }));

    let props = |style| ToggleProps {
        on: false,
        enabled: true,
        style,
    };
    let check = toolkit.realize(kinds::TOGGLE, &props(ToggleStyle::Checkbox), CHECK);
    let switch = toolkit.realize(kinds::TOGGLE, &props(ToggleStyle::Switch), SWITCH);
    assert!(
        switch.downcast_ref::<NSSwitch>().is_some(),
        "the default stays a switch"
    );
    let button = check
        .downcast_ref::<NSButton>()
        .expect("a check box is an NSButton");
    assert_eq!(toolkit.read_native(&check).checked, Some(false));

    // SAFETY: a live button on the main thread, with its target held by the toolkit.
    unsafe { button.performClick(None) };
    let got = events.borrow().clone();
    assert!(
        matches!(got.as_slice(), [(CHECK, Event::ToggleChanged(true))]),
        "a click reports the new state, not a press: {got:?}"
    );
    assert_eq!(toolkit.read_native(&check).checked, Some(true));

    toolkit.update(&check, kinds::TOGGLE, &TogglePatch::On(false), None);
    assert_eq!(
        toolkit.read_native(&check).checked,
        Some(false),
        "a patch moves it"
    );
    toolkit.update(&check, kinds::TOGGLE, &TogglePatch::Enabled(false), None);
    assert!(!button.isEnabled());

    println!("native_toggle_checkbox: ok");
}
