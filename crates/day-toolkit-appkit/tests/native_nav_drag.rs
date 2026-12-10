// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
fn main() {
    native::run();
}

/// Dragging rows of a real AppKit sidebar (docs/navigation.md "Reordering sidebar
/// destinations"). A press and drag on a row that cannot move must leave the row showing: the
/// outline's Gap feedback hides a pressed row before it asks for a pasteboard writer, so a row
/// that offered none stayed hidden until the outline reloaded. A row that can move drops
/// through the outline's own drop methods and lands where the app's callback put it.
/// The mouse events are synthetic `NSEvent`s handed to the outline inside this process, not
/// input posted to the screen, and the window stays behind every other one.
#[cfg(target_os = "macos")]
mod native {
    use day_pieces::prelude::*;
    use day_spec::{Size, WindowOptions};
    use day_toolkit_appkit::AppKit;
    use objc2::{
        DefinedClass, MainThreadMarker, MainThreadOnly, Message, define_class, msg_send,
        rc::Retained,
        runtime::{AnyObject, Bool, Imp, ProtocolObject, Sel},
    };
    use objc2_app_kit::{
        NSApplication, NSDragOperation, NSEvent, NSEventModifierFlags, NSEventType, NSOutlineView,
        NSPasteboard, NSPasteboardItem, NSPasteboardWriting, NSTableCellView, NSView, NSWindow,
    };
    use objc2_foundation::{NSArray, NSIndexSet, NSObject, NSObjectProtocol, NSPoint};

    // A synthetic local drag supplies the two NSDraggingInfo selectors the sidebar reads.
    struct DragState {
        outline: Retained<NSOutlineView>,
        board: Retained<NSPasteboard>,
    }
    define_class!(
        #[unsafe(super(NSObject))]
        #[thread_kind = MainThreadOnly]
        #[ivars = DragState]
        struct FixtureNavDrag;
        unsafe impl NSObjectProtocol for FixtureNavDrag {}
        impl FixtureNavDrag {
            #[unsafe(method_id(draggingSource))]
            fn source(&self) -> Retained<NSOutlineView> {
                self.ivars().outline.clone()
            }
            #[unsafe(method_id(draggingPasteboard))]
            fn board(&self) -> Retained<NSPasteboard> {
                self.ivars().board.clone()
            }
        }
    );

    extern "C-unwind" fn yes(_this: &AnyObject, _cmd: Sel) -> Bool {
        Bool::YES
    }

    /// Have this process's windows answer that they are key and its application that it is
    /// active. An outline ignores a press in a window that is not key, and making the window
    /// key for real would take the keyboard from whoever is at the machine.
    fn pose_as_key() {
        for (class, selector) in [
            (objc2::class!(NSWindow), objc2::sel!(isKeyWindow)),
            (objc2::class!(NSWindow), objc2::sel!(isMainWindow)),
            (objc2::class!(NSApplication), objc2::sel!(isActive)),
        ] {
            let method = class.instance_method(selector).unwrap();
            // SAFETY: the replacement has the replaced methods' signature (no arguments, a
            // BOOL result), and this test process runs nothing else that relies on the
            // answers.
            unsafe {
                method.set_implementation(std::mem::transmute::<
                    extern "C-unwind" fn(&AnyObject, Sel) -> Bool,
                    Imp,
                >(yes));
            }
        }
    }

    fn find_outline(view: &NSView) -> Option<Retained<NSOutlineView>> {
        if let Some(outline) = view.downcast_ref::<NSOutlineView>() {
            return Some(outline.retain());
        }
        view.subviews().iter().find_map(|v| find_outline(&v))
    }

    fn window() -> Retained<NSWindow> {
        let app = NSApplication::sharedApplication(MainThreadMarker::new().unwrap());
        app.windows().objectAtIndex(0)
    }

    fn check(ok: bool, what: &str) {
        if !ok {
            eprintln!("native nav drag: FAILED {what}");
            std::process::exit(1);
        }
        println!("native nav drag: {what}");
    }

    fn mouse(kind: NSEventType, at: NSPoint, window: isize) -> Retained<NSEvent> {
        NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
            kind,
            at,
            NSEventModifierFlags::empty(),
            0.,
            window,
            None,
            0,
            1,
            1.,
        )
        .unwrap()
    }

    /// Press on `row`, drag `by` points down over a quarter of a second, and let go. The drag
    /// and the release arrive from another thread while the outline's tracking loop runs, as
    /// a hand's do: an outline decides between a click and a drag from how the events arrive.
    fn drag_row(outline: &NSOutlineView, row: isize, by: f64) {
        let rect = outline.rectOfRow(row);
        let center = NSPoint::new(
            rect.origin.x + rect.size.width / 2.,
            rect.origin.y + rect.size.height / 2.,
        );
        let from = outline.convertPoint_toView(center, None);
        let number = window().windowNumber();
        let (x, y) = (from.x, from.y);
        std::thread::spawn(move || {
            let post = |kind: NSEventType, at: NSPoint| {
                let event = mouse(kind, at, number);
                // SAFETY: `postEvent:atStart:` may be called from any thread, and the shared
                // application lives as long as the process.
                unsafe {
                    let app: *mut AnyObject =
                        msg_send![objc2::class!(NSApplication), sharedApplication];
                    let _: () = msg_send![app, postEvent: &*event, atStart: false];
                }
            };
            for step in 1..=6 {
                std::thread::sleep(std::time::Duration::from_millis(40));
                // The window's coordinates grow upward.
                post(
                    NSEventType::LeftMouseDragged,
                    NSPoint::new(x, y - by * f64::from(step) / 6.),
                );
            }
            std::thread::sleep(std::time::Duration::from_millis(40));
            post(NSEventType::LeftMouseUp, NSPoint::new(x, y - by));
        });
        outline.mouseDown(&mouse(NSEventType::LeftMouseDown, from, number));
    }

    /// Whether the outline would let a press on `row` become a drag.
    fn can_drag(outline: &NSOutlineView, row: isize) -> bool {
        let rect = outline.rectOfRow(row);
        outline.canDragRowsWithIndexes_atPoint(
            &NSIndexSet::indexSetWithIndex(row as usize),
            NSPoint::new(rect.origin.x + 20., rect.origin.y + rect.size.height / 2.),
        )
    }

    /// Each row's label, and whether any row's view is hidden.
    fn rows(outline: &NSOutlineView) -> (Vec<String>, bool) {
        let mut labels = Vec::new();
        let mut hidden = false;
        for row in 0..outline.numberOfRows() {
            if let Some(view) = outline.rowViewAtRow_makeIfNecessary(row, false) {
                hidden |= view.isHidden();
            }
            let label = outline
                .viewAtColumn_row_makeIfNecessary(0, row, false)
                .and_then(|view| {
                    let cell = view.downcast_ref::<NSTableCellView>()?;
                    // SAFETY: reads the cell's own outlet on the main thread.
                    let field = unsafe { cell.textField() }?;
                    hidden |= field.isHidden() || cell.isHidden();
                    Some(field.stringValue().to_string())
                })
                .unwrap_or_default();
            labels.push(label);
        }
        (labels, hidden)
    }

    /// Drop the row at `from` into the gap above row `gap`, through the outline's own data
    /// source: the pasteboard writer it hands a drag, then its validation and its acceptance.
    fn native_drop(outline: &NSOutlineView, from: isize, gap: isize) -> bool {
        let mtm = MainThreadMarker::new().unwrap();
        // SAFETY: unaudited Apple API; live operands on the main thread.
        let source = unsafe { outline.dataSource() }.unwrap();
        let Some(item) = outline.itemAtRow(from) else {
            return false;
        };
        // SAFETY: the backend's data source implements `outlineView:pasteboardWriterForItem:`
        // as (NSOutlineView, id) -> a pasteboard item or nil; main thread.
        let writer: Option<Retained<NSPasteboardItem>> =
            unsafe { msg_send![&*source, outlineView: outline, pasteboardWriterForItem: &*item] };
        let Some(writer) = writer else {
            return false;
        };
        let board = NSPasteboard::pasteboardWithUniqueName();
        board.clearContents();
        let writer: Retained<ProtocolObject<dyn NSPasteboardWriting>> =
            ProtocolObject::from_retained(writer);
        board.writeObjects(&NSArray::from_retained_slice(&[writer]));
        let drag = FixtureNavDrag::alloc(mtm).set_ivars(DragState {
            outline: outline.retain(),
            board: board.clone(),
        });
        // SAFETY: NSObject's `init` on a fresh FixtureNavDrag allocation with its ivars set.
        let drag: Retained<FixtureNavDrag> = unsafe { msg_send![super(drag), init] };
        // SAFETY: the backend's data source implements both drop methods with these argument
        // types, as NSOutlineViewDataSource declares them; main thread.
        let accepted = unsafe {
            let operation: NSDragOperation = msg_send![
                &*source,
                outlineView: outline,
                validateDrop: &*drag,
                proposedItem: None::<&AnyObject>,
                proposedChildIndex: gap
            ];
            operation == NSDragOperation::Move && {
                let accepted: bool = msg_send![
                    &*source,
                    outlineView: outline,
                    acceptDrop: &*drag,
                    item: None::<&AnyObject>,
                    childIndex: gap
                ];
                accepted
            }
        };
        // SAFETY: a no-argument NSPasteboard method; frees the uniquely named pasteboard made
        // above, which nothing else knows of.
        let _: () = unsafe { msg_send![&*board, releaseGlobally] };
        accepted
    }

    const FIXED: &str = "account:fixed";

    pub fn run() {
        std::thread::spawn(|| {
            std::thread::sleep(std::time::Duration::from_secs(40));
            eprintln!("native nav drag test timed out");
            std::process::exit(2);
        });
        let selected = Signal::new(Some(FIXED.to_string()));
        let accounts = Signal::new(vec![
            FIXED.to_string(),
            "account:b".to_string(),
            "account:c".to_string(),
            "account:d".to_string(),
        ]);
        day_core::launch_with(
            AppKit::new(),
            WindowOptions {
                title: "Fixture nav drag".into(),
                size: Size::new(700., 420.),
                // Shown below, behind every other window and never active.
                start_hidden: true,
                ..Default::default()
            },
            move || {
                day_core::task(async move {
                    day_core::sleep(200).await;
                    window().orderBack(None);
                    pose_as_key();
                    day_core::sleep(400).await;
                    let outline = find_outline(&window().contentView().unwrap()).unwrap();
                    // Rows: 0 a header, 1 and 2 its rows, 3 a header, 4 the fixed account,
                    // 5 to 7 the accounts that move.
                    check(
                        outline.numberOfRows() == 8 && outline.selectedRow() == 4,
                        "the sidebar shows its rows, the fixed account selected",
                    );
                    check(
                        !can_drag(&outline, 4) && !can_drag(&outline, 3) && !can_drag(&outline, 1),
                        "a fixed row and a header offer no drag",
                    );
                    check(can_drag(&outline, 5), "a row that moves offers a drag");

                    // A press on the selected row and a short drag: what a person does who
                    // tries to move a row that stays put.
                    drag_row(&outline, 4, 6.);
                    day_core::sleep(200).await;
                    let (labels, hidden) = rows(&outline);
                    check(
                        !hidden && labels[4] == FIXED,
                        "a drag on a fixed row leaves the row showing",
                    );
                    check(
                        selected.get_untracked().as_deref() == Some(FIXED),
                        "and leaves it selected",
                    );

                    // Account b dropped in the gap under the last account takes its place.
                    check(
                        native_drop(&outline, 5, 8),
                        "the outline accepts a drop in its run",
                    );
                    day_core::sleep(300).await;
                    check(
                        accounts.get_untracked() == [FIXED, "account:c", "account:d", "account:b"],
                        "the dropped row lands where it was dropped",
                    );
                    let (labels, hidden) = rows(&outline);
                    check(
                        !hidden && labels[4..] == [FIXED, "account:c", "account:d", "account:b"],
                        "the outline shows the new order, every row showing",
                    );
                    // A drop above the fixed account lands at the start of the run instead.
                    check(native_drop(&outline, 7, 4), "a drop past the run is taken");
                    day_core::sleep(300).await;
                    check(
                        accounts.get_untracked() == [FIXED, "account:b", "account:c", "account:d"],
                        "and lands at the run's start, under the fixed row",
                    );
                    check(
                        !native_drop(&outline, 4, 6),
                        "the fixed row hands a drag nothing to carry",
                    );
                    std::process::exit(0);
                });
                nav(selected)
                    .style(NavStyle::Sidebar)
                    .section(
                        "Fixture posts",
                        (
                            item("all".to_string(), "Fixture all").page(|| label("Fixture page")),
                            item("recent".to_string(), "Fixture recent")
                                .page(|| label("Fixture page")),
                        ),
                    )
                    .section(
                        "Fixture accounts",
                        nav_items(
                            move || accounts.get(),
                            |key| item(key.clone(), key.clone()).badge("12"),
                        ),
                    )
                    .destination(|_| label("Fixture account page"))
                    .reorder_items(
                        |key: &Option<String>| {
                            key.as_deref()
                                .is_some_and(|k| k.starts_with("account:") && k != FIXED)
                        },
                        move |moved, target| {
                            accounts.update(|rows| {
                                let from = rows.iter().position(|k| Some(k) == moved.as_ref());
                                let to = rows.iter().position(|k| Some(k) == target.as_ref());
                                if let (Some(from), Some(to)) = (from, to) {
                                    let row = rows.remove(from);
                                    rows.insert(to, row);
                                }
                            });
                        },
                    )
                    .any()
            },
        );
    }
}
