// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

// ---------------------------------------------------------------------------
// AppKit: a rich `NSTextView` in an `NSScrollView`, over the `NSTextStorage` TextKit already
// gives it, the model every other arm here is compared against.
//
// Three things this arm does not do, each shared by every other arm:
//
// - No font panel. `setUsesFontPanel(false)` and no `NSFontManager` wiring, so ⌘B and the
//   Format menu cannot change attributes behind Day's back. Attributes travel Day → native only
//   (see the crate docs); the app's toolbar goes through the bound signal instead.
// - No rich paste. `setImportsGraphics(false)`, and the piece reports the pasted text through
//   the ordinary change path. Pasting styled text keeps its characters and takes the surrounding
//   style, which is what "paste and match style" does, and is the only paste whose result Day's
//   model can describe.
// - No attribute read-back. `textDidChange:` reports characters; `NSTextStorageDelegate`'s
//   `editedAttributes` mask is the hook a future read-back would use, and is named in
//   docs/texteditor.md rather than half-implemented here.
//
// Undo is the editor's own: the delegate hands the view an undo manager per editor, because
// Day's window answers `windowWillReturnUndoManager:` with the app's model stack or nothing, and
// a text view that finds no manager records no typing at all. A document the app sets clears it.
// ---------------------------------------------------------------------------

use super::*;

use day_toolkit_appkit::{AppKit, nsink};
use day_spec::ffi_guard;
use day_spec::props::TextAlign;
use day_spec::sidetable::SideTable;
use day_spec::{Decoration, DecorationStyle, NodeId, Proposal, Size};
use objc2::rc::Retained;
use objc2::runtime::{NSObjectProtocol, ProtocolObject};
use objc2::{AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSAutoresizingMaskOptions, NSColor, NSFont, NSFontManager, NSFontTraitMask, NSMutableParagraphStyle,
    NSScrollView, NSScrollerStyle, NSTextAlignment, NSTextDelegate, NSTextField, NSTextView,
    NSTextViewDelegate, NSView,
};
use objc2_foundation::{
    NSAttributedString, NSDictionary, NSMutableAttributedString, NSNotification, NSNumber, NSObject,
    NSPoint, NSRange, NSSize, NSString, NSUndoManager,
};

/// The base point size the editor draws at, and the container inset. Fixed so `measure`'s line
/// math is deterministic, exactly as the built-in text area does it.
const FONT_SIZE: f64 = 13.0;
const INSET: f64 = 6.0;

struct EdIvars {
    node: NodeId,
    /// The empty-state prompt, held so the change delegate can show and hide it (`NSTextView` has
    /// no placeholder of its own).
    placeholder: Retained<NSTextField>,
    /// The two modes whose keys the delegate claims: Return in a single line, Tab in code.
    single_line: bool,
    code: bool,
    /// This editor's typing history, handed to the view through `undoManagerForTextView:`.
    undo: Retained<NSUndoManager>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "DayTextEditorTarget"]
    #[ivars = EdIvars]
    struct EdTarget;

    unsafe impl NSObjectProtocol for EdTarget {}
    unsafe impl NSTextViewDelegate for EdTarget {}

    unsafe impl NSTextDelegate for EdTarget {
        // Contained (§8.5): a panic must not unwind into AppKit.
        #[unsafe(method(textDidChange:))]
        fn text_did_change(&self, notification: &NSNotification) {
            ffi_guard::contain((), || {
                if let Some(obj) = notification.object()
                    && let Ok(tv) = obj.downcast::<NSTextView>()
                {
                    let text = tv.string().to_string();
                    self.ivars().placeholder.setHidden(!text.is_empty());
                    day_toolkit_appkit::emit(self.ivars().node, Event::TextChanged(text));
                }
            });
        }
    }

    impl EdTarget {
        // The keys the two modes claim, reported as the key events a dayscript `key` step
        // delivers so the piece handles both the same way: Return in a single line (a submit,
        // no newline), Tab in code (indentation, no focus move). Everything else, including
        // Shift+Return, is the view's.
        #[unsafe(method(textView:doCommandBySelector:))]
        fn do_command(&self, _tv: &NSTextView, sel: objc2::runtime::Sel) -> objc2::runtime::Bool {
            ffi_guard::contain(objc2::runtime::Bool::NO, || {
                let key = if self.ivars().single_line && sel == objc2::sel!(insertNewline:) {
                    "Enter"
                } else if self.ivars().code && sel == objc2::sel!(insertTab:) {
                    "Tab"
                } else {
                    return objc2::runtime::Bool::NO;
                };
                day_toolkit_appkit::emit(
                    self.ivars().node,
                    Event::Key(day_spec::KeyEvent::named(key, 0)),
                );
                objc2::runtime::Bool::YES
            })
        }

        // Edit ▸ Undo and ⌘Z ask the focused view for its undo manager, and the view asks
        // its delegate first.
        #[unsafe(method_id(undoManagerForTextView:))]
        fn undo_manager_for(&self, _tv: &NSTextView) -> Option<Retained<NSUndoManager>> {
            Some(self.ivars().undo.clone())
        }

        #[unsafe(method(textViewDidChangeSelection:))]
        fn selection_changed(&self, notification: &NSNotification) {
            ffi_guard::contain((), || {
                let Some(obj) = notification.object() else { return };
                let Ok(tv) = obj.downcast::<NSTextView>() else { return };
                let text = tv.string().to_string();
                let r = tv.selectedRange();
                // UTF-16 back to BYTES: the two disagree the moment the document has an emoji,
                // and a selection reported in the wrong unit styles the wrong words.
                let start = byte_of_utf16(&text, r.location);
                let end = byte_of_utf16(&text, r.location + r.length);
                day_toolkit_appkit::emit(
                    self.ivars().node,
                    Event::custom("texteditor:sel", selection_payload(start, end)),
                );
            });
        }
    }
);

impl EdTarget {
    fn new(
        mtm: MainThreadMarker,
        node: NodeId,
        placeholder: Retained<NSTextField>,
        p: &EditorProps,
    ) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(EdIvars {
            node,
            placeholder,
            single_line: p.single_line,
            code: p.code,
            undo: NSUndoManager::new(mtm),
        });
        unsafe { msg_send![super(this), init] }
    }
}

struct EdState {
    tv: Retained<NSTextView>,
    placeholder: Retained<NSTextField>,
    target: Retained<EdTarget>,
    base: Font,
    line_h: f64,
    min_lines: u32,
    max_lines: u32,
}

day_core::tls_group! {
    static STATE: SideTable<EdState> = SideTable::with_teardown(|st: EdState| {
        // The text view outlives this state until its scroll view deallocs: detach the delegate
        // so the dropped target is never reached through a stale reference.
        st.tv.setDelegate(None);
    });

}

fn key(v: &Retained<NSView>) -> usize {
    Retained::as_ptr(v) as usize
}

/// The `NSFont` a run resolves to. `FontSpec::resolved_points` is what applies the relative
/// scale, so every backend's editor scales the same way its labels do.
fn run_font(spec: day_spec::FontSpec, mtm: MainThreadMarker) -> Retained<NSFont> {
    let pts = spec.resolved_points(FONT_SIZE);
    let weight = if spec.weight.is_some_and(|w| w >= day_spec::FontWeight::Semibold) {
        unsafe { objc2_app_kit::NSFontWeightBold }
    } else {
        unsafe { objc2_app_kit::NSFontWeightRegular }
    };
    let base = if spec.monospace {
        NSFont::monospacedSystemFontOfSize_weight(pts, weight)
    } else {
        NSFont::systemFontOfSize_weight(pts, weight)
    };
    if spec.italic {
        NSFontManager::sharedFontManager(mtm)
            .convertFont_toHaveTrait(&base, NSFontTraitMask::ItalicFontMask)
    } else {
        base
    }
}

/// `Underline` as an `NSUnderlineStyle` bitmask: line style low, pattern second byte.
fn underline_bits(u: Option<Decoration>) -> i64 {
    match u.map(|d| d.style) {
        None => 0,
        Some(DecorationStyle::Single) => 0x01,
        Some(DecorationStyle::Double) => 0x09,
        Some(DecorationStyle::Dotted) => 0x01 | 0x0100,
        Some(DecorationStyle::Wavy) => 0x01 | 0x0400,
    }
}

fn nscolor(c: day_spec::Color) -> Retained<NSColor> {
    NSColor::colorWithSRGBRed_green_blue_alpha(c.r, c.g, c.b, c.a)
}

/// Build the attributed string for a document, the one place runs become AppKit attributes, so
/// realize and every attribute patch produce identical results.
fn attributed(doc: &StyledText, base: Font, mtm: MainThreadMarker) -> Retained<NSAttributedString> {
    let ns = NSString::from_str(&doc.text);
    let s = NSMutableAttributedString::initWithString(NSMutableAttributedString::alloc(), &ns);
    let whole = NSRange::new(0, ns.length());
    unsafe {
        s.addAttribute_value_range(
            objc2_app_kit::NSFontAttributeName,
            &run_font(day_spec::FontSpec::new(base), mtm),
            whole,
        );
        // Always a foreground: an attributed range with no color draws black, unreadable in dark
        // mode. `labelColor` is the adaptive default the view would have picked itself.
        s.addAttribute_value_range(
            objc2_app_kit::NSForegroundColorAttributeName,
            &NSColor::labelColor(),
            whole,
        );
    }
    for r in &doc.runs {
        let Some((start, len)) = utf16_range(&doc.text, &r.range) else {
            continue;
        };
        let range = NSRange::new(start, len);
        unsafe {
            s.addAttribute_value_range(
                objc2_app_kit::NSFontAttributeName,
                &run_font(r.font, mtm),
                range,
            );
            // Inks become dynamic colors, which AppKit resolves for the appearance the text
            // view is drawn in, so a light/dark switch recolors the runs with no patch.
            if let Some(ink) = r.color {
                s.addAttribute_value_range(
                    objc2_app_kit::NSForegroundColorAttributeName,
                    &nsink(ink),
                    range,
                );
            }
            if let Some(ink) = r.background {
                s.addAttribute_value_range(
                    objc2_app_kit::NSBackgroundColorAttributeName,
                    &nsink(ink),
                    range,
                );
            }
            if r.underline.is_some() {
                s.addAttribute_value_range(
                    objc2_app_kit::NSUnderlineStyleAttributeName,
                    &NSNumber::new_i64(underline_bits(r.underline)),
                    range,
                );
            }
            if let Some(ink) = r.underline.and_then(|d| d.color) {
                s.addAttribute_value_range(
                    objc2_app_kit::NSUnderlineColorAttributeName,
                    &nsink(ink),
                    range,
                );
            }
            if r.strikethrough.is_some() {
                s.addAttribute_value_range(
                    objc2_app_kit::NSStrikethroughStyleAttributeName,
                    &NSNumber::new_i64(1),
                    range,
                );
            }
            if let Some(ink) = r.strikethrough.and_then(|d| d.color) {
                s.addAttribute_value_range(
                    objc2_app_kit::NSStrikethroughColorAttributeName,
                    &nsink(ink),
                    range,
                );
            }
            if let Some(url) = r.link.as_deref() {
                s.addAttribute_value_range(
                    objc2_app_kit::NSLinkAttributeName,
                    &NSString::from_str(url),
                    range,
                );
            }
        }
    }
    for p in &doc.paragraphs {
        let Some((start, len)) = utf16_range(&doc.text, &p.range) else {
            continue;
        };
        let ps = NSMutableParagraphStyle::new();
        ps.setAlignment(match p.align {
            TextAlign::Leading => NSTextAlignment::Natural,
            TextAlign::Center => NSTextAlignment::Center,
            TextAlign::Trailing => NSTextAlignment::Right,
            TextAlign::Justified => NSTextAlignment::Justified,
        });
        // A list item's marker sits in the space the indent reserves, which is why the head
        // indent is the full one and the FIRST-line indent stops short of it.
        let indent = p.indent + f64::from(p.list_level) * 24.0;
        ps.setHeadIndent(indent + if p.list == day_spec::ListStyle::None { 0.0 } else { 18.0 });
        ps.setFirstLineHeadIndent(indent);
        ps.setParagraphSpacingBefore(p.space_before);
        ps.setParagraphSpacing(p.space_after);
        unsafe {
            s.addAttribute_value_range(
                objc2_app_kit::NSParagraphStyleAttributeName,
                &ps,
                NSRange::new(start, len),
            );
        }
    }
    s.into_super()
}

/// The typing attributes a `RunStyle` becomes: what AppKit applies to the next typed character.
fn typing_attributes(
    style: &RunStyle,
    mtm: MainThreadMarker,
) -> Retained<NSDictionary<NSString, objc2::runtime::AnyObject>> {
    let mut keys: Vec<&NSString> = Vec::new();
    let mut objs: Vec<Retained<objc2::runtime::AnyObject>> = Vec::new();
    let font = run_font(style.font, mtm);
    unsafe {
        keys.push(objc2_app_kit::NSFontAttributeName);
        objs.push(Retained::cast_unchecked(font));
        keys.push(objc2_app_kit::NSForegroundColorAttributeName);
        objs.push(Retained::cast_unchecked(
            style.color.map_or_else(NSColor::labelColor, nscolor),
        ));
        if let Some(c) = style.background {
            keys.push(objc2_app_kit::NSBackgroundColorAttributeName);
            objs.push(Retained::cast_unchecked(nscolor(c)));
        }
        if style.underline.is_some() {
            keys.push(objc2_app_kit::NSUnderlineStyleAttributeName);
            objs.push(Retained::cast_unchecked(NSNumber::new_i64(underline_bits(
                style.underline,
            ))));
        }
        if style.strikethrough.is_some() {
            keys.push(objc2_app_kit::NSStrikethroughStyleAttributeName);
            objs.push(Retained::cast_unchecked(NSNumber::new_i64(1)));
        }
        let refs: Vec<&objc2::runtime::AnyObject> = objs.iter().map(|o| &**o).collect();
        NSDictionary::from_slices(&keys, &refs)
    }
}

/// Replace the view's attributed string while keeping the caret where the user left it.
///
/// This is what makes a live syntax highlighter usable: it pushes fresh runs on every keystroke,
/// and a plain `setAttributedString:` would send the caret to the start of the document each time.
fn set_attributed_preserving_selection(tv: &NSTextView, s: &NSAttributedString) {
    let sel = tv.selectedRange();
    let Some(storage) = (unsafe { tv.textStorage() }) else {
        return;
    };
    // One begin/end pair, so TextKit relays out once rather than per attribute.
    storage.beginEditing();
    storage.setAttributedString(s);
    storage.endEditing();
    let len = tv.string().length();
    let start = sel.location.min(len);
    tv.setSelectedRange(NSRange::new(start, sel.length.min(len - start)));
}

fn make(backend: &mut AppKit, p: &EditorProps, id: NodeId) -> Retained<NSView> {
    let mtm = backend.mtm();
    let scroll = NSScrollView::new(mtm);
    scroll.setDrawsBackground(false);
    scroll.setHasVerticalScroller(true);
    scroll.setScrollerStyle(NSScrollerStyle::Overlay);
    scroll.setHasHorizontalScroller(false);

    let tv = NSTextView::new(mtm);
    // Rich text: the one line that separates this from the built-in `text_area`.
    tv.setRichText(true);
    tv.setEditable(p.editable);
    tv.setAllowsUndo(true);
    tv.setSelectable(true);
    // No font panel and no graphics import: attributes are Day's (see the header).
    tv.setUsesFontPanel(false);
    tv.setImportsGraphics(false);
    unsafe {
        let _: () = msg_send![&tv, setContinuousSpellCheckingEnabled: p.spellcheck];
        let _: () = msg_send![&tv, setAutomaticSpellingCorrectionEnabled: p.spellcheck];
        let _: () = msg_send![&tv, setGrammarCheckingEnabled: p.spellcheck];
        // Smart quotes and dashes replace what was typed, which would be an edit Day never asked
        // for in a document whose text an app may be parsing (the syntax-highlighting case).
        let _: () = msg_send![&tv, setAutomaticQuoteSubstitutionEnabled: false];
        let _: () = msg_send![&tv, setAutomaticDashSubstitutionEnabled: false];
    }
    tv.setTextContainerInset(NSSize::new(INSET, INSET));
    tv.setVerticallyResizable(true);
    tv.setMinSize(NSSize::new(0.0, 0.0));
    tv.setMaxSize(NSSize::new(1.0e7, 1.0e7));
    if p.single_line {
        // One line that scrolls sideways: the container is unbounded in width and does not
        // track the view, so nothing wraps, and the view grows to its text; the scroll view
        // follows the caret (`scrollRangeToVisible:` is what typing does) without a scroller.
        tv.setHorizontallyResizable(true);
        tv.setAutoresizingMask(NSAutoresizingMaskOptions::empty());
        if let Some(tc) = unsafe { tv.textContainer() } {
            tc.setWidthTracksTextView(false);
            tc.setContainerSize(NSSize::new(1.0e7, 1.0e7));
        }
        scroll.setHasVerticalScroller(false);
    } else {
        tv.setHorizontallyResizable(false);
        tv.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable);
        if let Some(tc) = unsafe { tv.textContainer() } {
            tc.setWidthTracksTextView(true);
        }
    }
    if p.code {
        // Code: no completion, no text replacement, no smart insert/delete; every character
        // is the one that was typed.
        unsafe {
            let _: () = msg_send![&tv, setAutomaticTextCompletionEnabled: false];
            let _: () = msg_send![&tv, setAutomaticTextReplacementEnabled: false];
            let _: () = msg_send![&tv, setSmartInsertDeleteEnabled: false];
        }
    }
    let base_font = run_font(day_spec::FontSpec::new(p.base), mtm);
    tv.setFont(Some(&base_font));
    if !p.doc.is_empty() {
        set_attributed_preserving_selection(&tv, &attributed(&p.doc, p.base, mtm));
    }
    // SAFETY: the dictionary's values are the attribute types AppKit documents for these keys
    // (an NSFont, NSColors, NSNumbers), which is the whole of what makes this setter unsafe.
    unsafe { tv.setTypingAttributes(&typing_attributes(&RunStyle::plain(p.base), mtm)) };
    let line_h = unsafe { tv.layoutManager() }
        .map_or(FONT_SIZE * 1.3, |lm| lm.defaultLineHeightForFont(&base_font));

    // Empty-state prompt: a dim label at the text origin, a subview of the text view itself so it
    // sits in the same coordinate space as the first line. Non-interactive, hidden once there is
    // text; NSTextView, unlike NSTextField, has no placeholder of its own.
    let ph = NSTextField::labelWithString(&NSString::from_str(&p.placeholder), mtm);
    ph.setFont(Some(&base_font));
    ph.setTextColor(Some(&NSColor::tertiaryLabelColor()));
    ph.setSelectable(false);
    ph.sizeToFit();
    let lfp = unsafe { tv.textContainer() }
        .map_or(0.0, |tc| tc.lineFragmentPadding());
    ph.setFrameOrigin(NSPoint::new(INSET + lfp, INSET));
    ph.setHidden(p.placeholder.is_empty() || !p.doc.is_empty());
    tv.addSubview(<NSTextField as AsRef<NSView>>::as_ref(&ph));

    let target = EdTarget::new(mtm, id, ph.clone(), p);
    tv.setDelegate(Some(ProtocolObject::from_ref(&*target)));
    scroll.setDocumentView(Some(&tv));

    let ns: Retained<NSView> = Retained::from(<NSScrollView as AsRef<NSView>>::as_ref(&scroll));
    STATE.with(|t| {
        t.insert(
            key(&ns),
            EdState {
                tv,
                placeholder: ph,
                target,
                base: p.base,
                line_h,
                min_lines: p.min_lines,
                max_lines: p.max_lines,
            },
        )
    });
    ns
}

fn update(backend: &mut AppKit, h: &Retained<NSView>, patch: &EditorPatch) {
    let mtm = backend.mtm();
    STATE.with(|t| {
        t.with(key(h), |st| match patch {
            EditorPatch::SetDocument(doc) => {
                set_attributed_preserving_selection(&st.tv, &attributed(doc, st.base, mtm));
                st.placeholder.setHidden(!doc.is_empty());
                // Other characters than the typed ones: the history's ranges belong to a text
                // that is gone, so undoing into it would garble this one.
                st.target.ivars().undo.removeAllActions();
            }
            EditorPatch::SetAttributes(attrs) => {
                // Same characters: rebuild the attributed string over the text the view holds,
                // so a document one edit stale can never replace what the user just typed.
                let doc = StyledText {
                    text: st.tv.string().to_string(),
                    runs: attrs.runs.clone(),
                    paragraphs: attrs.paragraphs.clone(),
                };
                set_attributed_preserving_selection(&st.tv, &attributed(&doc, st.base, mtm));
            }
            EditorPatch::SetSelection(r) => {
                let text = st.tv.string().to_string();
                let Some((start, len)) = utf16_range(&text, r) else {
                    return;
                };
                st.tv.setSelectedRange(NSRange::new(start, len));
            }
            EditorPatch::SetTypingStyle(style) => {
                // SAFETY: as at realize; `typing_attributes` builds only documented pairings.
                unsafe { st.tv.setTypingAttributes(&typing_attributes(style, mtm)) };
            }
            EditorPatch::SetEditable(v) => st.tv.setEditable(*v),
            EditorPatch::Insert { at, text } => {
                // Through the text input path, not the storage: `insertText:replacementRange:`
                // is what a keystroke goes through, so the undo manager records it as one and
                // the caret ends after the inserted text.
                let current = st.tv.string().to_string();
                let Some((start, _)) = utf16_range(&current, &(*at..*at)) else {
                    return;
                };
                let ns = NSString::from_str(text);
                unsafe {
                    let _: () = msg_send![&st.tv, insertText: &*ns, replacementRange: NSRange::new(start, 0)];
                }
            }
        });
    });
}

fn measure(_backend: &mut AppKit, h: &Retained<NSView>, p: Proposal) -> Size {
    let wanted_w = p.width.unwrap_or(320.0);
    let avail_w = wanted_w.max(width_floor(0));
    STATE
        .with(|t| {
            t.with(key(h), |st| {
                let avail_w = wanted_w.max(width_floor(st.max_lines));
                let pad = 2.0 * INSET;
                let min_h = f64::from(st.min_lines) * st.line_h + pad;
                let max_h = if st.max_lines > 0 {
                    f64::from(st.max_lines) * st.line_h + pad
                } else {
                    f64::MAX
                };
                // One line is one line at any width. Its container is unbounded and does not
                // track the view (`make`), which is what keeps a long value on that line; the
                // wrapped measure below would bound the container and switch the tracking
                // back on, and from then on a value wider than the field wraps under itself.
                if st.target.ivars().single_line {
                    return Size::new(avail_w, min_h.ceil());
                }
                let (Some(tc), Some(lm)) =
                    (unsafe { st.tv.textContainer() }, unsafe { st.tv.layoutManager() })
                else {
                    return Size::new(avail_w, min_h.ceil());
                };
                // Measure the wrapped content at the proposed inner width, with width-tracking
                // temporarily off so the query does not depend on a frame that is not set yet.
                let lfp = tc.lineFragmentPadding();
                let inner_w = (avail_w - 2.0 * INSET - 2.0 * lfp).max(1.0);
                tc.setWidthTracksTextView(false);
                tc.setContainerSize(NSSize::new(inner_w, 1.0e7));
                let _ = lm.glyphRangeForTextContainer(&tc);
                let used = lm.usedRectForTextContainer(&tc);
                tc.setWidthTracksTextView(true);
                let h = (used.size.height + pad).clamp(min_h, max_h);
                Size::new(avail_w, h.ceil())
            })
        })
        .unwrap_or(Size::new(avail_w, 88.0))
}

fn release(_backend: &mut AppKit, h: &Retained<NSView>) {
    STATE.with(|t| {
        let _ = t.remove(key(h));
    });
}

day_spec::renderer!(day_toolkit_appkit::RENDERERS, AppKit,
    kind: KIND, props: EditorProps, patch: EditorPatch,
    make: make, update: update, measure: measure, release: release);
