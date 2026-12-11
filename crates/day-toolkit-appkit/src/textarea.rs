// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

// ---------------------------------------------------------------------------
// AppKit: an editable NSTextView inside an NSScrollView (the standard scrollable text editor). A
// per-node delegate implements NSTextDelegate::textDidChange: and dispatches Event::TextChanged;
// programmatic setString: does not fire that delegate, so no echo guard is needed on this backend
// (update only writes when the value actually differs). NSTextView has no native placeholder, so an
// empty-state prompt is approximated with a faint NSTextField label added as a subview of the text
// view, toggled hidden whenever the text is non-empty. `measure` grows the editor's height with its
// content between `min_lines` and `max_lines` (then the scroll view scrolls). The text view is a
// subclass that reports gaining and losing the keyboard, so a focus binding follows it
// (docs/focus.md); a focus request goes to the text view, since the piece's handle is the scroll
// view around it.
//
// Each editor has an undo manager of its own (`undoManagerForTextView:`), so Edit ▸ Undo, which
// asks the focused view first, undoes typing in it and never reaches the app's model stack; a
// text the app sets clears it. The view stays on TextKit 2: nothing here asks for its
// `layoutManager`, which would switch it to TextKit 1 for good and leave Writing Tools only its
// panel. `measure` sizes the text with the string-drawing measure instead.
// ---------------------------------------------------------------------------

use day_spec::Event;
use day_spec::ffi_guard;
use day_spec::props::{TextAreaPatch as TextPatch, TextAreaProps as TextProps};
use day_spec::sidetable::SideTable;

use crate::AppKit;
use day_spec::{NodeId, Proposal, Size};
use objc2::rc::Retained;
use objc2::runtime::{NSObjectProtocol, ProtocolObject};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSAutoresizingMaskOptions, NSColor, NSFont, NSLayoutManager, NSScrollView,
    NSStringDrawingOptions, NSTextDelegate, NSTextField, NSTextView, NSTextViewDelegate, NSView,
};
use objc2_foundation::{
    NSNotification, NSObject, NSPoint, NSRect, NSSize, NSString, NSUndoManager,
};

// The container inset, fixed so `measure`'s line-height math is deterministic.
const INSET: f64 = 6.0;

struct TAIvars {
    node: NodeId,
    // The placeholder overlay, held so textDidChange: can toggle it as the user types.
    placeholder: Retained<NSTextField>,
    // Plain Enter emits `Event::Submitted` instead of a newline (Shift+Enter still breaks).
    submit_on_enter: bool,
    // The editor's own typing history (see the header).
    undo: Retained<NSUndoManager>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "DayTextAreaTarget"]
    #[ivars = TAIvars]
    struct TATarget;

    unsafe impl NSObjectProtocol for TATarget {}
    unsafe impl NSTextViewDelegate for TATarget {}

    unsafe impl NSTextDelegate for TATarget {
        // Both delegate entries run contained (§8.5): a panic must not unwind into AppKit.
        #[unsafe(method(textDidChange:))]
        fn text_did_change(&self, notification: &NSNotification) {
            ffi_guard::contain((), || {
                let node = self.ivars().node;
                if let Some(obj) = notification.object()
                    && let Ok(tv) = obj.downcast::<NSTextView>()
                {
                    let s = tv.string().to_string();
                    self.ivars().placeholder.setHidden(!s.is_empty());
                    crate::emit(node, Event::TextChanged(s));
                }
            });
        }
    }

    impl TATarget {
        // The editor's own undo manager, which `NSTextView.undoManager` asks its delegate for
        // before the window: typing undo stays in the editor.
        #[unsafe(method_id(undoManagerForTextView:))]
        fn undo_manager_for(&self, _tv: &NSTextView) -> Option<Retained<NSUndoManager>> {
            Some(self.ivars().undo.clone())
        }

        // Submit-on-enter: claim `insertNewline:` (plain Return) as a submit; Shift+Return
        // falls through to the standard line break. Runs after `textDidChange:` for the
        // preceding keystrokes, so the app's bound text signal is already current.
        #[unsafe(method(textView:doCommandBySelector:))]
        fn do_command(&self, _tv: &NSTextView, sel: objc2::runtime::Sel) -> objc2::runtime::Bool {
            ffi_guard::contain(objc2::runtime::Bool::NO, || {
                if !self.ivars().submit_on_enter || sel != objc2::sel!(insertNewline:) {
                    return objc2::runtime::Bool::NO;
                }
                let shift = objc2_app_kit::NSApplication::sharedApplication(self.mtm())
                    .currentEvent()
                    .is_some_and(|e| {
                        e.modifierFlags()
                            .contains(objc2_app_kit::NSEventModifierFlags::Shift)
                    });
                if shift {
                    return objc2::runtime::Bool::NO;
                }
                crate::emit(self.ivars().node, Event::Submitted);
                objc2::runtime::Bool::YES
            })
        }
    }
);

define_class!(
    // The editor's text view. It differs from NSTextView in one way: it tells the app when it
    // takes the keyboard and when it gives it up.
    #[unsafe(super(NSTextView))]
    #[thread_kind = MainThreadOnly]
    #[name = "DayTextAreaView"]
    #[ivars = NodeId]
    struct TAView;

    impl TAView {
        #[unsafe(method(becomeFirstResponder))]
        fn become_first_responder(&self) -> bool {
            // SAFETY: forwards NSResponder's `becomeFirstResponder` (no arguments, BOOL) to
            // NSTextView.
            let accepted: bool = unsafe { msg_send![super(self), becomeFirstResponder] };
            if accepted {
                self.report_focus(true);
            }
            accepted
        }

        #[unsafe(method(resignFirstResponder))]
        fn resign_first_responder(&self) -> bool {
            // SAFETY: forwards NSResponder's `resignFirstResponder` (no arguments, BOOL) to
            // NSTextView.
            let accepted: bool = unsafe { msg_send![super(self), resignFirstResponder] };
            if accepted {
                self.report_focus(false);
            }
            accepted
        }
    }
);

impl TAView {
    fn new(mtm: MainThreadMarker, node: NodeId) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(node);
        // SAFETY: NSTextView's designated `initWithFrame:` (one NSRect) on a fresh TAView
        // allocation with its ivars set; returns it +1. The frame is set at layout.
        unsafe {
            msg_send![
                super(this),
                initWithFrame: NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(0.0, 0.0))
            ]
        }
    }

    // Guard only the dispatch: the responder change already happened, so a contained panic
    // must not flip the answer AppKit acts on.
    fn report_focus(&self, focused: bool) {
        let node = *self.ivars();
        ffi_guard::contain((), || crate::emit(node, Event::FocusChanged(focused)));
    }
}

/// The text view inside a text area's handle, which is what takes the keyboard. `None` for a
/// handle that is not a text area.
pub(crate) fn text_view(h: &crate::Handle) -> Option<Retained<NSTextView>> {
    STATE.with(|t| t.with(key(h), |st| st.tv.clone()))
}

impl TATarget {
    fn new(
        mtm: MainThreadMarker,
        node: NodeId,
        placeholder: Retained<NSTextField>,
        submit_on_enter: bool,
    ) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(TAIvars {
            node,
            placeholder,
            submit_on_enter,
            undo: NSUndoManager::new(mtm),
        });
        // SAFETY: NSObject's `init` on a fresh TATarget allocation with its ivars set; returns it
        // +1.
        unsafe { msg_send![super(this), init] }
    }
}

struct TAState {
    tv: Retained<NSTextView>,
    placeholder: Retained<NSTextField>,
    // Keep the delegate alive for the view's lifetime (the text view holds it weakly).
    #[allow(dead_code)]
    target: Retained<TATarget>,
    font: Retained<NSFont>,
    line_h: f64,
    min_lines: u32,
    max_lines: u32,
}

day_core::tls_group! {
    /// Scroll ptr → the editor's live state. A [`SideTable`], so the backend's release sweep
    /// reclaims the text view, delegate target and placeholder; this map had no release path.
    static STATE: SideTable<TAState> = SideTable::with_teardown(|st: TAState| {
        // The text view outlives this state until its scroll view deallocs: detach the
        // delegate so the dropped target is never reached through a stale reference.
        st.tv.setDelegate(None);
    });

}

fn key(v: &Retained<NSView>) -> usize {
    Retained::as_ptr(v) as usize
}

/// Apply the editable / selectable / spell-check attributes to the `NSTextView`. Spell-check drives
/// all three of continuous spelling, autocorrect, and grammar so the squiggles fully disappear.
fn apply_attrs(tv: &NSTextView, editable: bool, selectable: bool, spell: bool) {
    tv.setEditable(editable);
    tv.setSelectable(selectable);
    // SAFETY: NSTextView's spelling, autocorrection and grammar setters each take one BOOL; `tv` is
    // live, on the main thread.
    unsafe {
        let _: () = msg_send![tv, setContinuousSpellCheckingEnabled: spell];
        let _: () = msg_send![tv, setAutomaticSpellingCorrectionEnabled: spell];
        let _: () = msg_send![tv, setGrammarCheckingEnabled: spell];
    }
}

/// Offer Writing Tools in full, rewriting in place, where the system has them (macOS 15 and
/// later): the text view is editable and on `TextKit` 2, which is what the inline experience
/// needs, and its results are plain text like the editor's.
fn offer_writing_tools(tv: &NSTextView) {
    // NSWritingToolsBehaviorComplete and NSWritingToolsResultPlainText.
    const COMPLETE: isize = 1;
    const PLAIN_TEXT: usize = 1;
    // SAFETY: `respondsToSelector:` guards each setter, which takes one NSInteger or
    // NSUInteger; `tv` is live, on the main thread.
    unsafe {
        let behavior: bool =
            msg_send![tv, respondsToSelector: objc2::sel!(setWritingToolsBehavior:)];
        if behavior {
            let _: () = msg_send![tv, setWritingToolsBehavior: COMPLETE];
        }
        let results: bool =
            msg_send![tv, respondsToSelector: objc2::sel!(setAllowedWritingToolsResultOptions:)];
        if results {
            let _: () = msg_send![tv, setAllowedWritingToolsResultOptions: PLAIN_TEXT];
        }
    }
}

fn make(backend: &mut AppKit, p: &TextProps, id: NodeId) -> Retained<NSView> {
    let mtm = backend.mtm();
    let font = crate::nsfont(day_spec::FontSpec::new(p.font));

    let scroll = NSScrollView::new(mtm);
    scroll.setDrawsBackground(false);
    scroll.setHasVerticalScroller(true);
    // Overlay scrollers, like every day scroll view: a legacy scroller would narrow the
    // editor under the "always show scroll bars" system setting.
    scroll.setScrollerStyle(objc2_app_kit::NSScrollerStyle::Overlay);
    scroll.setHasHorizontalScroller(false);

    let tv: Retained<NSTextView> = Retained::into_super(TAView::new(mtm, id));
    tv.setFont(Some(&font));
    tv.setRichText(false);
    apply_attrs(&tv, p.editable, p.selectable, p.spellcheck);
    tv.setUsesFontPanel(false);
    tv.setAllowsUndo(true);
    offer_writing_tools(&tv);
    tv.setTextContainerInset(NSSize::new(INSET, INSET));
    tv.setVerticallyResizable(true);
    tv.setHorizontallyResizable(false);
    tv.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable);
    tv.setMinSize(NSSize::new(0.0, 0.0));
    tv.setMaxSize(NSSize::new(1.0e7, 1.0e7));
    // SAFETY: unaudited Apple API; live operands on the main thread (crate note "Unsafe calls").
    if let Some(tc) = unsafe { tv.textContainer() } {
        tc.setWidthTracksTextView(true);
    }
    if !p.text.is_empty() {
        tv.setString(&NSString::from_str(&p.text));
    }
    // The line height from a layout manager of its own: the text view's would move it to
    // TextKit 1 (see the header).
    let line_h = NSLayoutManager::new().defaultLineHeightForFont(&font);

    // Placeholder overlay (NSTextView has no native placeholder): a faint label pinned top-left, in the
    // text view's flipped coordinates, hidden while the editor has text.
    let ph = NSTextField::labelWithString(&NSString::from_str(&p.placeholder), mtm);
    ph.setTextColor(Some(&NSColor::placeholderTextColor()));
    ph.setFont(Some(&font));
    ph.setFrame(NSRect::new(
        NSPoint::new(INSET + 5.0, INSET),
        NSSize::new(320.0, line_h.ceil()),
    ));
    ph.setHidden(!p.text.is_empty());
    tv.addSubview(<NSTextField as AsRef<NSView>>::as_ref(&ph));

    let target = TATarget::new(mtm, id, ph.clone(), p.submit_on_enter);
    tv.setDelegate(Some(ProtocolObject::from_ref(&*target)));
    scroll.setDocumentView(Some(&tv));

    let ns: Retained<NSView> = Retained::from(<NSScrollView as AsRef<NSView>>::as_ref(&scroll));
    STATE.with(|t| {
        t.insert(
            key(&ns),
            TAState {
                tv,
                placeholder: ph,
                target,
                font,
                line_h,
                min_lines: p.min_lines,
                max_lines: p.max_lines,
            },
        )
    });
    ns
}

fn update(_backend: &mut AppKit, h: &Retained<NSView>, patch: &TextPatch) {
    STATE.with(|t| {
        t.with(key(h), |st| match patch {
            TextPatch::SetText(t) => {
                if st.tv.string().to_string() != *t {
                    st.tv.setString(&NSString::from_str(t));
                    st.placeholder.setHidden(!t.is_empty());
                    // The history was of a text that is gone; undoing it here would edit the
                    // new one at stale ranges.
                    st.target.ivars().undo.removeAllActions();
                }
            }
            TextPatch::SetEditable(v) => st.tv.setEditable(*v),
            TextPatch::SetSelectable(v) => st.tv.setSelectable(*v),
            // SAFETY: NSTextView's spelling, autocorrection and grammar setters each take one BOOL;
            // `st.tv` is live, on the main thread.
            TextPatch::SetSpellCheck(v) => unsafe {
                let _: () = msg_send![&st.tv, setContinuousSpellCheckingEnabled: *v];
                let _: () = msg_send![&st.tv, setAutomaticSpellingCorrectionEnabled: *v];
                let _: () = msg_send![&st.tv, setGrammarCheckingEnabled: *v];
            },
        });
    });
}

fn measure(_backend: &mut AppKit, h: &Retained<NSView>, p: Proposal) -> Size {
    let avail_w = p.width.unwrap_or(300.0).max(120.0);
    STATE.with(|t| {
        t.with(key(h), |st| {
            let pad = 2.0 * INSET;
            let min_h = f64::from(st.min_lines) * st.line_h + pad;
            let max_h = if st.max_lines > 0 {
                f64::from(st.max_lines) * st.line_h + pad
            } else {
                f64::MAX
            };
            // The wrapped height at the proposed width, measured on the text itself: the
            // container's own width is the view's, which is not set yet.
            // SAFETY: unaudited Apple API; live operands on the main thread (crate note
            // "Unsafe calls").
            let lfp = unsafe { st.tv.textContainer() }.map_or(5.0, |tc| tc.lineFragmentPadding());
            let inner_w = (avail_w - 2.0 * INSET - 2.0 * lfp).max(1.0);
            let text = st.tv.string();
            let mut content_h = if text.length() == 0 {
                st.line_h
            } else {
                use objc2_app_kit::NSAttributedStringNSExtendedStringDrawing;
                use objc2_foundation::{NSMutableAttributedString, NSRange};
                let drawn = NSMutableAttributedString::initWithString(
                    <NSMutableAttributedString as objc2::AnyThread>::alloc(),
                    &text,
                );
                // SAFETY: an NSFont under NSFontAttributeName, the type AppKit documents for
                // that key; live operands on the main thread.
                unsafe {
                    drawn.addAttribute_value_range(
                        objc2_app_kit::NSFontAttributeName,
                        &st.font,
                        NSRange::new(0, text.length()),
                    );
                }
                let used = drawn.boundingRectWithSize_options_context(
                    NSSize::new(inner_w, 1.0e7),
                    NSStringDrawingOptions::UsesLineFragmentOrigin
                        | NSStringDrawingOptions::UsesFontLeading,
                    None,
                );
                used.size.height
            };
            // A text that ends in a line break has an empty last line the caret sits on, which
            // the drawing measure leaves out.
            if text.to_string().ends_with('\n') {
                content_h += st.line_h;
            }
            let hgt = (content_h + pad).clamp(min_h, max_h);
            Size::new(avail_w, hgt.ceil())
        })
        .unwrap_or(Size::new(avail_w, 44.0))
    })
}

// Built-in dispatch adapters: the backend's realize/update matches call these (the downcasts
// the satellite-era `renderer!` macro used to generate).
pub(crate) fn realize_any(
    b: &mut AppKit,
    props: &dyn std::any::Any,
    id: day_spec::NodeId,
) -> crate::Handle {
    // A mismatched payload warns once and degrades to the shared placeholder (never panics
    // inside a native up-call), the same policy as the builtin arms in lib.rs.
    match day_spec::props_of::<TextProps>(day_spec::kinds::TEXT_AREA, "appkit", props) {
        Some(p) => make(b, p, id),
        None => crate::placeholder_view(b.mtm(), day_spec::kinds::TEXT_AREA),
    }
}

pub(crate) fn update_any(b: &mut AppKit, h: &crate::Handle, patch: &dyn std::any::Any) {
    if let Some(p) = patch.downcast_ref::<TextPatch>() {
        update(b, h, p);
    }
}

/// The editor's reading direction (`Toolkit::set_layout_direction`): the text view's base
/// writing direction, which its natural alignment follows, and the view's layout direction.
/// The placeholder follows too. The scroll view is left alone: Day places it.
pub(crate) fn set_direction(
    h: &crate::Handle,
    ui: objc2_app_kit::NSUserInterfaceLayoutDirection,
    writing: objc2_app_kit::NSWritingDirection,
) {
    STATE.with(|t| {
        t.with(key(h), |st| {
            st.tv.setUserInterfaceLayoutDirection(ui);
            st.tv.setBaseWritingDirection(writing);
            st.placeholder.setUserInterfaceLayoutDirection(ui);
            st.placeholder.setBaseWritingDirection(writing);
        });
    });
}

pub(crate) fn measure_any(
    b: &mut AppKit,
    h: &crate::Handle,
    p: day_spec::Proposal,
) -> day_spec::Size {
    measure(b, h, p)
}
