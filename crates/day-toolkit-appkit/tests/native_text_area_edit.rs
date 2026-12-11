// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

#[cfg(not(target_os = "macos"))]
fn main() {}

/// A text area as an editor (docs/textarea.md): it draws in the style the app chose, typing
/// in it undoes and redoes through an undo manager of its own, a text the app sets clears
/// that history, and the view stays on `TextKit` 2 with Writing Tools offered in full. Driven
/// through the toolkit's own entry points and the text view's editing methods, so it needs
/// neither Accessibility permissions nor synthetic key events.
#[cfg(target_os = "macos")]
fn main() {
    use day_spec::props::{TextAreaPatch, TextAreaProps};
    use day_spec::{Font, NodeId, Proposal, Toolkit, kinds};
    use day_toolkit_appkit::AppKit;
    use objc2::msg_send;
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2::{MainThreadMarker, MainThreadOnly};
    use objc2_app_kit::{
        NSApplication, NSBackingStoreType, NSFont, NSFontTextStyleTitle3, NSScrollView, NSTextView,
        NSWindow, NSWindowStyleMask,
    };
    use objc2_foundation::{NSDictionary, NSPoint, NSRect, NSSize, NSString};

    const AREA: NodeId = NodeId(71);

    let mtm = MainThreadMarker::new().expect("native test runs on main thread");
    let _app = NSApplication::sharedApplication(mtm);
    let mut toolkit = AppKit::new();
    toolkit.set_event_sink(Box::new(|_, _| {}));

    // SAFETY: unaudited Apple API; live operands on the main thread (day-toolkit-appkit's
    // "Unsafe calls" note).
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

    let props = TextAreaProps {
        font: Font::Title3,
        min_lines: 3,
        ..TextAreaProps::default()
    };
    let handle = toolkit.realize(kinds::TEXT_AREA, &props, AREA);
    handle.setFrame(NSRect::new(
        NSPoint::new(0.0, 0.0),
        NSSize::new(400.0, 200.0),
    ));
    content.addSubview(&handle);
    let text: Retained<NSTextView> = handle
        .downcast_ref::<NSScrollView>()
        .expect("a text area's handle is its scroll view")
        .documentView()
        .and_then(|view| view.downcast::<NSTextView>().ok())
        .expect("the scroll view holds the text view");

    // The style the app chose, from the system's own type scale.
    // SAFETY: a system text style constant and an empty options dictionary.
    let title3 = unsafe {
        NSFont::preferredFontForTextStyle_options(
            NSFontTextStyleTitle3,
            &NSDictionary::<NSString, AnyObject>::new(),
        )
    };
    let drawn = text.font().expect("the text view has a font");
    assert!(
        (drawn.pointSize() - title3.pointSize()).abs() < 0.01,
        "the editor draws in Title 3 ({} pt, wanted {} pt)",
        drawn.pointSize(),
        title3.pointSize()
    );
    let empty = toolkit.measure(&handle, kinds::TEXT_AREA, Proposal::new(Some(400.0), None));

    // Typing undoes and redoes, and the history belongs to the editor.
    assert!(window.makeFirstResponder(Some(&text)));
    let undo = text.undoManager().expect("the editor has an undo manager");
    let window_undo = window.undoManager();
    assert!(
        window_undo.is_none_or(|w| !std::ptr::eq(Retained::as_ptr(&w), Retained::as_ptr(&undo))),
        "the editor's history is its own, not the window's"
    );
    // A running app closes an undo group at the end of each event; with no event loop here,
    // each edit gets a group of its own.
    undo.setGroupsByEvent(false);
    let typed = "First paragraph.\nSecond paragraph.\nThird paragraph.\n";
    undo.beginUndoGrouping();
    // SAFETY: NSTextView's `insertText:` with an NSString, on the main thread.
    unsafe {
        let _: () = msg_send![&text, insertText: &*NSString::from_str(typed)];
    }
    undo.endUndoGrouping();
    text.breakUndoCoalescing();
    assert_eq!(text.string().to_string(), typed);
    let longer = toolkit.measure(&handle, kinds::TEXT_AREA, Proposal::new(Some(400.0), None));
    assert!(
        longer.height > empty.height,
        "four lines of text measure taller than an empty editor"
    );

    // Delete a paragraph, then bring it back.
    let second = typed.find("Second").expect("the paragraph is there");
    text.setSelectedRange(objc2_foundation::NSRange::new(
        second,
        "Second paragraph.\n".len(),
    ));
    undo.beginUndoGrouping();
    // SAFETY: NSResponder's `deleteBackward:` with no sender, on the main thread.
    unsafe {
        let _: () = msg_send![&text, deleteBackward: Option::<&AnyObject>::None];
    }
    undo.endUndoGrouping();
    text.breakUndoCoalescing();
    assert_eq!(
        text.string().to_string(),
        "First paragraph.\nThird paragraph.\n"
    );
    assert!(undo.canUndo(), "the deletion can be undone");
    undo.undo();
    assert_eq!(
        text.string().to_string(),
        typed,
        "undo brings the paragraph back"
    );
    assert!(undo.canRedo());
    undo.redo();
    assert_eq!(
        text.string().to_string(),
        "First paragraph.\nThird paragraph.\n",
        "redo deletes it again"
    );
    // Edit ▸ Undo and Command-Z send `undo:` up the responder chain from the focused view;
    // that route reaches the editor's history too.
    // SAFETY: `undo:` and `redo:` take an optional sender; the text view is live, on the main
    // thread.
    let (undone, redone) = unsafe {
        let undone = text.tryToPerform_with(objc2::sel!(undo:), None);
        let after_undo = text.string().to_string();
        let redone = text.tryToPerform_with(objc2::sel!(redo:), None);
        ((undone, after_undo), redone)
    };
    assert!(undone.0, "something on the chain performs undo:");
    assert_eq!(
        undone.1, typed,
        "the Edit menu's undo: brings the paragraph back"
    );
    assert!(redone, "something on the chain performs redo:");
    assert_eq!(
        text.string().to_string(),
        "First paragraph.\nThird paragraph.\n",
        "the Edit menu's redo: deletes it again"
    );

    // A text the app sets starts a new history.
    toolkit.update(
        &handle,
        kinds::TEXT_AREA,
        &TextAreaPatch::SetText("Another draft".into()),
        None,
    );
    assert_eq!(text.string().to_string(), "Another draft");
    assert!(
        !undo.canUndo(),
        "a text the app sets leaves nothing to undo"
    );

    // Still on TextKit 2 after realizing and measuring, which the inline Writing Tools need.
    // SAFETY: NSTextView's `textLayoutManager` (macOS 12) returns a nullable object.
    let layout: Option<Retained<AnyObject>> = unsafe { msg_send![&text, textLayoutManager] };
    assert!(layout.is_some(), "the editor stays on TextKit 2");
    // SAFETY: `respondsToSelector:` guards the getter, which returns an NSInteger.
    unsafe {
        let has: bool = msg_send![&text, respondsToSelector: objc2::sel!(writingToolsBehavior)];
        if has {
            let behavior: isize = msg_send![&text, writingToolsBehavior];
            assert_eq!(behavior, 1, "Writing Tools are offered in full");
        }
    }

    // SAFETY: unaudited Apple API; live operands on the main thread.
    unsafe { window.endEditingFor(None) };
    window.close();
    println!("native text area: font, undo, redo, history reset and TextKit 2 passed");
}
