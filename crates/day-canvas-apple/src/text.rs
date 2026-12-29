// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

//! Canvas text: typeset once with Core Text, drawn from the typeset lines afterwards. Laying a
//! label out is most of what drawing it costs, and a canvas that animates draws the same labels
//! in every frame.

use core::{hash::BuildHasher, ptr::NonNull};
use std::{cell::RefCell, hash::BuildHasherDefault, hash::DefaultHasher};

use day_spec::{CanvasFont, Color, Point, TextAnchor};
use objc2::{msg_send, rc::Retained, runtime::AnyObject};
use objc2_core_foundation::{CFRetained, CFType, CGAffineTransform, CGSize};
use objc2_core_graphics::CGContext;
use objc2_foundation::{NSAttributedString, NSDictionary, NSNumber, NSString};

use crate::{Recent, Source};

#[link(name = "CoreText", kind = "framework")]
unsafe extern "C-unwind" {
    /// `CTLineRef CTLineCreateWithAttributedString(CFAttributedStringRef)`, following the create
    /// rule. `NSAttributedString` is toll-free bridged to its argument.
    fn CTLineCreateWithAttributedString(string: &NSAttributedString) -> Option<NonNull<CFType>>;
    /// `void CTLineDraw(CTLineRef, CGContextRef)`.
    fn CTLineDraw(line: &CFType, cg: &CGContext);
}

/// One typeset label.
struct Label {
    text: String,
    size: u64,
    font: CanvasFont,
    lines: Vec<CFRetained<CFType>>,
    /// The line box `measure_text` reports: all of it, and one line of it.
    width: f64,
    height: f64,
    ascent: f64,
}

/// Labels kept typeset, beyond which the ones not drawn lately go.
const KEPT: usize = 2048;

thread_local! {
    static LABELS: RefCell<Recent<u64, Label>> = RefCell::new(Recent::new(KEPT));
}

fn key(text: &str, size: f64, font: &CanvasFont) -> u64 {
    BuildHasherDefault::<DefaultHasher>::default().hash_one((
        text,
        size.to_bits(),
        font.family.as_deref(),
        font.weight.map(|w| w as u32),
        font.italic,
    ))
}

fn typeset(source: &dyn Source, text: &str, size: f64, font: &CanvasFont) -> Label {
    let native = source.font(size, font);
    let ns = NSString::from_str(text);
    // The names behind `NSFontAttributeName` and `kCTForegroundColorFromContextAttributeName`;
    // the second leaves the color to the context, so a label that changes color stays typeset.
    let keys = [
        &*NSString::from_str("NSFont"),
        &*NSString::from_str("CTForegroundColorFromContext"),
    ];
    let yes = NSNumber::new_bool(true);
    let values: [&AnyObject; 2] = [&native, &yes];
    let attributes: Retained<NSDictionary<NSString, AnyObject>> =
        NSDictionary::from_slices(&keys, &values);
    // SAFETY: `sizeWithAttributes:` is UIKit's and AppKit's own addition to `NSString`
    // (attributes in, size out), and what the toolkits' `measure_text` answers with.
    let bounds: CGSize = unsafe { msg_send![&ns, sizeWithAttributes: &*attributes] };
    // SAFETY: `ascender` is a plain metric of both font classes a source may return.
    let ascent: f64 = unsafe { msg_send![&native, ascender] };
    let lines = text
        .split('\n')
        .filter_map(|line| {
            let line = NSString::from_str(line.trim_end_matches('\r'));
            // SAFETY: the attributes are a font and a number under Core Text's own names.
            let string = unsafe { NSAttributedString::new_with_attributes(&line, &attributes) };
            // SAFETY: a live attributed string; the result is owned, or null.
            unsafe { CTLineCreateWithAttributedString(&string).map(|l| CFRetained::from_raw(l)) }
        })
        .collect();
    Label {
        text: text.to_owned(),
        size: size.to_bits(),
        font: font.clone(),
        lines,
        width: bounds.width,
        height: bounds.height,
        ascent,
    }
}

/// Draw one text operation. The fill color space of `cg` must be sRGB.
#[expect(
    clippy::too_many_arguments,
    reason = "the fields of one drawing operation, taken apart by the caller's match"
)]
pub(crate) fn draw(
    cg: &CGContext,
    source: &dyn Source,
    text: &str,
    at: Point,
    size: f64,
    color: Color,
    anchor: TextAnchor,
    font: &CanvasFont,
) {
    if text.is_empty() || color.a <= 0.0 {
        return;
    }
    LABELS.with(|labels| {
        let mut labels = labels.borrow_mut();
        let label = labels.get_or(
            &key(text, size, font),
            |l| l.text == text && l.size == size.to_bits() && l.font == *font,
            || typeset(source, text, size, font),
        );
        let ctx = Some(cg);
        let (dx, dy) = anchor.offset(label.width, label.height, label.ascent);
        let step = label.height / label.lines.len().max(1) as f64;
        let ink = [color.r, color.g, color.b, 1.0];
        // SAFETY: four components, for the sRGB fill space the caller has set.
        unsafe { CGContext::set_fill_color(ctx, ink.as_ptr()) };
        // The context's alpha and not the ink's, so that color glyphs (emoji) fade as well. It
        // is always one here: only a layer changes it, and that starts over with one inside.
        CGContext::set_alpha(ctx, color.a);
        CGContext::set_text_matrix(
            ctx,
            CGAffineTransform {
                a: 1.0,
                b: 0.0,
                c: 0.0,
                d: -1.0,
                tx: 0.0,
                ty: 0.0,
            },
        );
        let mut y = at.y + dy + label.ascent;
        for line in &label.lines {
            CGContext::set_text_position(ctx, at.x + dx, y);
            // SAFETY: a line Core Text created and a live context.
            unsafe { CTLineDraw(line, cg) };
            y += step;
        }
        CGContext::set_alpha(ctx, 1.0);
    });
}
