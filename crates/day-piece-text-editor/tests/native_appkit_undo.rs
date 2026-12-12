// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

#[cfg(not(target_os = "macos"))]
fn main() {}

/// The AppKit editor's undo (docs/texteditor.md): typing undoes and redoes through an undo
/// manager of the editor's own, from the Edit menu's `undo:` too; new attributes over the same
/// text (syntax highlighting) keep the history, and a document the app sets clears it. Driven
/// through the toolkit's own entry points and the text view's editing methods, so it needs
/// neither Accessibility permissions nor synthetic key events.
#[cfg(target_os = "macos")]
fn main() {
    use day_piece_text_editor::{EditorPatch, EditorProps, KIND};
    use day_spec::{NodeId, StyledText, Toolkit};
    use day_toolkit_appkit::AppKit;
    use objc2::msg_send;
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2::{MainThreadMarker, MainThreadOnly};
    use objc2_app_kit::{
        NSApplication, NSBackingStoreType, NSScrollView, NSTextView, NSWindow, NSWindowStyleMask,
    };
    use objc2_foundation::{NSPoint, NSRange, NSRect, NSSize, NSString};

    const EDITOR: NodeId = NodeId(72);
    const TYPED: &str = "First paragraph.\nSecond paragraph.\nThird paragraph.\n";
    const CUT: &str = "First paragraph.\nThird paragraph.\n";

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

    let handle = toolkit.realize(KIND, &EditorProps::default(), EDITOR);
    handle.setFrame(NSRect::new(
        NSPoint::new(0.0, 0.0),
        NSSize::new(400.0, 200.0),
    ));
    content.addSubview(&handle);
    let text: Retained<NSTextView> = handle
        .downcast_ref::<NSScrollView>()
        .expect("an editor's handle is its scroll view")
        .documentView()
        .and_then(|view| view.downcast::<NSTextView>().ok())
        .expect("the scroll view holds the text view");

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
    undo.beginUndoGrouping();
    // SAFETY: NSTextView's `insertText:` with an NSString, on the main thread.
    unsafe {
        let _: () = msg_send![&text, insertText: &*NSString::from_str(TYPED)];
    }
    undo.endUndoGrouping();
    text.breakUndoCoalescing();
    assert_eq!(text.string().to_string(), TYPED);

    // Delete a paragraph.
    let second = TYPED.find("Second").expect("the paragraph is there");
    text.setSelectedRange(NSRange::new(second, "Second paragraph.\n".len()));
    undo.beginUndoGrouping();
    // SAFETY: NSResponder's `deleteBackward:` with no sender, on the main thread.
    unsafe {
        let _: () = msg_send![&text, deleteBackward: Option::<&AnyObject>::None];
    }
    undo.endUndoGrouping();
    text.breakUndoCoalescing();
    assert_eq!(text.string().to_string(), CUT);

    // New attributes over the same characters, as syntax highlighting sends after each edit,
    // leave the history alone.
    toolkit.update(
        &handle,
        KIND,
        &EditorPatch::SetAttributes(StyledText::plain(CUT)),
        None,
    );
    assert!(undo.canUndo(), "restyling keeps the deletion undoable");

    // Edit ▸ Undo and Command-Z send `undo:` up the responder chain from the focused view.
    // SAFETY: `undo:` and `redo:` take an optional sender; the text view is live, on the main
    // thread.
    let (undone, after_undo, redone) = unsafe {
        let undone = text.tryToPerform_with(objc2::sel!(undo:), None);
        let after_undo = text.string().to_string();
        let redone = text.tryToPerform_with(objc2::sel!(redo:), None);
        (undone, after_undo, redone)
    };
    assert!(undone, "something on the chain performs undo:");
    assert_eq!(after_undo, TYPED, "undo brings the paragraph back");
    assert!(redone, "something on the chain performs redo:");
    assert_eq!(text.string().to_string(), CUT, "redo deletes it again");

    // A document the app sets starts a new history.
    toolkit.update(
        &handle,
        KIND,
        &EditorPatch::SetDocument(StyledText::plain("Another document")),
        None,
    );
    assert_eq!(text.string().to_string(), "Another document");
    assert!(
        !undo.canUndo(),
        "a document the app sets leaves nothing to undo"
    );

    // SAFETY: unaudited Apple API; live operands on the main thread.
    unsafe { window.endEditingFor(None) };
    window.close();
    println!("native text editor: undo, redo, restyle and history reset passed");
}
