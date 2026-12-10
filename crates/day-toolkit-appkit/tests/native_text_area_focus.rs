// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

#[cfg(not(target_os = "macos"))]
fn main() {}

/// A text area's focus against the real window (docs/focus.md): a focus request puts the
/// keyboard in the text view inside the piece's scroll view, the text view reports gaining and
/// losing it, and a request to give it up leaves a sibling that took it since alone. Driven
/// through the toolkit's own entry points, so it needs neither Accessibility permissions nor
/// synthetic key events.
#[cfg(target_os = "macos")]
fn main() {
    use std::{cell::RefCell, rc::Rc};

    use day_spec::props::TextAreaProps;
    use day_spec::{Event, NodeId, Toolkit, kinds};
    use day_toolkit_appkit::AppKit;
    use objc2::rc::Retained;
    use objc2::{MainThreadMarker, MainThreadOnly};
    use objc2_app_kit::{
        NSApplication, NSBackingStoreType, NSResponder, NSScrollView, NSTextView, NSWindow,
        NSWindowStyleMask,
    };
    use objc2_foundation::{NSPoint, NSRect, NSSize};

    const FIRST: NodeId = NodeId(61);
    const SECOND: NodeId = NodeId(62);

    let mtm = MainThreadMarker::new().expect("native test runs on main thread");
    let _app = NSApplication::sharedApplication(mtm);
    let mut toolkit = AppKit::new();
    let reports = Rc::new(RefCell::new(Vec::new()));
    let captured = reports.clone();
    toolkit.set_event_sink(Box::new(move |node, event| {
        if let Event::FocusChanged(focused) = event {
            captured.borrow_mut().push((node, focused));
        }
    }));

    // SAFETY: unaudited Apple API; live operands on the main thread (day-toolkit-appkit's "Unsafe calls" note).
    let window = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(mtm),
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(440.0, 240.0)),
            NSWindowStyleMask::Titled,
            NSBackingStoreType::Buffered,
            false,
        )
    };
    // SAFETY: the test owns the window through `Retained`; closing must not release it again.
    unsafe { window.setReleasedWhenClosed(false) };
    let content = window.contentView().expect("window has a content view");

    let mut areas = Vec::new();
    for (node, y) in [(FIRST, 0.0), (SECOND, 110.0)] {
        let handle = toolkit.realize(kinds::TEXT_AREA, &TextAreaProps::default(), node);
        handle.setFrame(NSRect::new(NSPoint::new(0.0, y), NSSize::new(400.0, 100.0)));
        content.addSubview(&handle);
        let text = handle
            .downcast_ref::<NSScrollView>()
            .expect("a text area's handle is its scroll view")
            .documentView()
            .and_then(|view| view.downcast::<NSTextView>().ok())
            .expect("the scroll view holds the text view");
        areas.push((handle, text));
    }
    let holds = |text: &Retained<NSTextView>| {
        let text: &NSResponder = text;
        window
            .firstResponder()
            .is_some_and(|first| std::ptr::eq(Retained::as_ptr(&first), text))
    };
    let (first, second) = (&areas[0], &areas[1]);

    // A request reaches the text view and is reported once.
    toolkit.focus(&first.0, FIRST, true);
    assert!(
        holds(&first.1),
        "the first editor's text view has the keyboard"
    );
    assert_eq!(*reports.borrow(), [(FIRST, true)]);

    // Moving to the other editor reports the loss, then the gain.
    reports.borrow_mut().clear();
    toolkit.focus(&second.0, SECOND, true);
    assert!(holds(&second.1));
    assert_eq!(*reports.borrow(), [(FIRST, false), (SECOND, true)]);

    // A late release from the editor that no longer has it takes nothing from its sibling.
    reports.borrow_mut().clear();
    toolkit.focus(&first.0, FIRST, false);
    assert!(
        holds(&second.1),
        "a stale release leaves the sibling focused"
    );
    assert!(reports.borrow().is_empty());

    // The editor that has it gives it up when asked.
    toolkit.focus(&second.0, SECOND, false);
    assert!(!holds(&second.1));
    assert_eq!(*reports.borrow(), [(SECOND, false)]);

    // The user's own click is reported the same way: AppKit makes the text view the first
    // responder, which is the route a press takes.
    reports.borrow_mut().clear();
    assert!(window.makeFirstResponder(Some(&first.1)));
    assert_eq!(*reports.borrow(), [(FIRST, true)]);

    // SAFETY: unaudited Apple API; live operands on the main thread (day-toolkit-appkit's "Unsafe calls" note).
    unsafe { window.endEditingFor(None) };
    window.close();
    println!("native text area: focus requests and reports passed");
}
