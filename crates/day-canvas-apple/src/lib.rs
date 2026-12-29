// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

//! day-canvas-apple: how a Day canvas is drawn on Apple platforms (docs/canvas.md "How Apple
//! platforms draw"), shared by the `UIKit` and `AppKit` toolkits so that the two cannot differ.
//!
//! - [`paint`] draws a display list with Core Graphics: exports, small still drawings, and
//!   everything on a system too old for the GPU painter.
//! - [`Canvas`] is the state behind one canvas view. It moves a drawing that animates, or that is
//!   large, to the GPU painter in [`gpu`], which draws the same list through SwiftUI's
//!   `GraphicsContext`.
//!
//! The toolkit supplies what only it knows, the decoded images and the fonts, as a [`Source`].

#![cfg(any(target_os = "ios", target_os = "macos"))]

pub mod gpu;
mod text;

use core::ffi::c_void;
use std::{collections::HashMap, hash::Hash};

use day_spec::{
    Affine, BitmapId, BlendMode, CanvasFont, Color, ConicGradient, DrawOp, LayerStyle, Paint,
    PathSeg, Point, Rect, Shadow, Shape, Size, Stamp, StrokeStyle,
};
use objc2::{rc::Retained, runtime::AnyObject};
use objc2_core_foundation::{CFRetained, CGAffineTransform, CGFloat, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{
    CGBitmapContextCreate, CGBitmapContextCreateImage, CGBitmapContextGetBytesPerRow,
    CGBitmapContextGetData, CGBlendMode, CGColor, CGColorSpace, CGContext, CGGradient,
    CGGradientDrawingOptions, CGImage, CGImageAlphaInfo, CGInterpolationQuality, CGLineCap,
    CGLineJoin, CGPath, kCGColorSpaceSRGB,
};

pub use gpu::{Canvas, Next};

/// Things worth keeping while they are in use: at most twice `room` of them, the ones not asked
/// for lately going first, half at a time.
struct Recent<K, V> {
    room: usize,
    young: HashMap<K, V>,
    old: HashMap<K, V>,
}

impl<K: Hash + Eq + Clone, V> Recent<K, V> {
    fn new(room: usize) -> Self {
        Recent {
            room,
            young: HashMap::new(),
            old: HashMap::new(),
        }
    }

    fn insert(&mut self, key: K, value: V) {
        if self.young.len() >= self.room {
            self.old = std::mem::take(&mut self.young);
        }
        self.young.insert(key, value);
    }

    fn get(&mut self, key: &K) -> Option<&V> {
        if !self.young.contains_key(key) {
            let value = self.old.remove(key)?;
            self.insert(key.clone(), value);
        }
        self.young.get(key)
    }

    /// The value for `key`, made afresh when there is none or it is not the one meant.
    fn get_or(&mut self, key: &K, is: impl Fn(&V) -> bool, make: impl FnOnce() -> V) -> &V {
        if !self.get(key).is_some_and(is) {
            self.insert(key.clone(), make());
        }
        &self.young[key]
    }
}

/// What a painter needs from the toolkit it draws for.
pub trait Source {
    /// A decoded image the right way up, with its size in pixels; `None` once it is released.
    fn image(&self, id: BitmapId) -> Option<(CFRetained<CGImage>, Size)>;
    /// The `UIFont` or `NSFont` for a canvas font at `size` points.
    fn font(&self, size: f64, font: &CanvasFont) -> Retained<AnyObject>;
}

/// The Core Graphics context a display list is painted into. Its user space must already be the
/// canvas's: points, origin at the top left, y down.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Target {
    /// How many of the context's base units make a canvas point. Core Graphics measures a
    /// shadow in base units and leaves the transform out of it.
    pub scale: f64,
    /// Whether the base space's y axis points up, as everywhere but in a `UIKit` context.
    pub y_up: bool,
    /// Whether this is a PDF page, which has no Porter-Duff operators and no filters.
    pub page: bool,
    /// Whether the context may already hold something that is not this canvas's: the views
    /// behind it, when they share a backing store.
    pub shared: bool,
}

/// Draw `ops` into `cg`. The graphics state is left as it was found.
pub fn paint(cg: &CGContext, ops: &[DrawOp], target: Target, source: &dyn Source) {
    // A canvas is its own compositing group (docs/canvas.md "Blend modes"): a mode reads only
    // what this canvas drew, and `Erase` leaves a hole showing whatever was there before.
    let grouped = target.shared
        && ops.iter().any(|op| match op {
            DrawOp::Blend(mode) => *mode != BlendMode::Normal,
            DrawOp::Layer(style) => style.mask,
            _ => false,
        });
    CGContext::save_g_state(Some(cg));
    if grouped {
        // SAFETY: no auxiliary dictionary, which the function documents as allowed.
        unsafe { CGContext::begin_transparency_layer(Some(cg), None) };
    }
    Painter::new(cg, target, source, Affine::IDENTITY).run(ops);
    if grouped {
        CGContext::end_transparency_layer(Some(cg));
    }
    CGContext::restore_g_state(Some(cg));
}

/// How many copies of an opaque stamp go into one path. Entering the rasterizer once for many
/// copies is what makes a batch cheap where Core Graphics records for the GPU; where it fills in
/// software, the time a path takes grows faster than its subpaths (20,000 in one took 1.3 seconds
/// on an iPhone 13 mini, against 0.08 in small groups).
const JOINED: usize = 64;

/// The part of the graphics state Core Graphics keeps but does not report back.
#[derive(Clone, Copy)]
struct State {
    /// From the drawing's coordinates to the canvas's.
    ctm: Affine,
    shadow: Option<Shadow>,
    blend: BlendMode,
    /// Whether the state was opened by a layer, which its restore has to end.
    layer: bool,
}

struct Painter<'a> {
    cg: &'a CGContext,
    target: Target,
    source: &'a dyn Source,
    now: State,
    saved: Vec<State>,
}

impl<'a> Painter<'a> {
    fn new(cg: &'a CGContext, target: Target, source: &'a dyn Source, ctm: Affine) -> Self {
        let srgb = srgb();
        // Colors are given as sRGB components from here on, one array of four per color in
        // place of a color object.
        CGContext::set_fill_color_space(Some(cg), srgb.as_deref());
        CGContext::set_stroke_color_space(Some(cg), srgb.as_deref());
        Painter {
            cg,
            target,
            source,
            now: State {
                ctm,
                shadow: None,
                blend: BlendMode::Normal,
                layer: false,
            },
            saved: Vec::new(),
        }
    }

    fn run(&mut self, ops: &[DrawOp]) {
        let mut i = 0;
        while let Some(op) = ops.get(i) {
            i += 1;
            // A page has no "destination out": what is drawn to erase is left out of it, so
            // that at least the eraser's own color does not show.
            if self.target.page
                && self.now.blend == BlendMode::Erase
                && !matches!(
                    op,
                    DrawOp::Clip(_)
                        | DrawOp::Shadow(_)
                        | DrawOp::Blend(_)
                        | DrawOp::Layer(_)
                        | DrawOp::Save
                        | DrawOp::Restore
                        | DrawOp::Concat(_)
                )
            {
                continue;
            }
            if let DrawOp::Layer(style) = op {
                let end = i + layer_len(&ops[i..]);
                if self.target.page && (style.mask || self.now.blend == BlendMode::Erase) {
                    i = end + 1;
                } else if style.filters()
                    || (self.target.page && needs_pixels(&ops[i..end]))
                    || self.loses_shadow(style, &ops[i..end])
                {
                    self.draw_pixels(style, &ops[i..end]);
                    i = end + 1;
                } else {
                    self.begin_layer(style);
                }
                continue;
            }
            self.op(op);
        }
        // A list that saves more than it restores must not leave its states behind.
        while self.restore() {}
    }

    fn op(&mut self, op: &DrawOp) {
        let cg = Some(self.cg);
        match op {
            DrawOp::Fill(shape, Paint::Solid(ink)) => {
                self.fill_color(ink.resolved());
                self.fill(shape);
            }
            DrawOp::Fill(shape, paint) => {
                let Some(gradient) = native_gradient(paint) else {
                    return;
                };
                self.shade(paint, &gradient, shape, None);
            }
            DrawOp::Stroke(shape, Paint::Solid(ink), style) => {
                self.stroke_color(ink.resolved());
                stroke_style(self.cg, style);
                CGContext::begin_path(cg);
                add_shape(self.cg, shape, 0.0, 0.0);
                CGContext::stroke_path(cg);
            }
            DrawOp::Stroke(shape, paint, style) => {
                let Some(gradient) = native_gradient(paint) else {
                    return;
                };
                self.shade(paint, &gradient, shape, Some(style));
            }
            DrawOp::Stamp(stamp) => self.stamp(stamp),
            DrawOp::Text {
                text,
                at,
                size,
                color,
                anchor,
                font,
            } => text::draw(
                self.cg,
                self.source,
                text,
                *at,
                *size,
                *color,
                *anchor,
                font,
            ),
            DrawOp::Image {
                image,
                rect,
                opacity,
                source,
            } => self.image(*image, *rect, *opacity, *source),
            DrawOp::Tile(tile) => {
                let Some((image, _)) = self.source.image(tile.image) else {
                    return;
                };
                CGContext::save_g_state(cg);
                CGContext::clip_to_rect(cg, cg_rect(tile.rect));
                let origin = tile.rect.origin;
                flip(self.cg, origin.x, origin.y + tile.tile.height);
                let size = CGSize::new(tile.tile.width, tile.tile.height);
                let one = CGRect::new(CGPoint::new(0.0, 0.0), size);
                CGContext::draw_tiled_image(cg, one, Some(&image));
                CGContext::restore_g_state(cg);
            }
            DrawOp::Clip(shape) => {
                CGContext::begin_path(cg);
                let even_odd = add_shape(self.cg, &shape.as_clip(), 0.0, 0.0);
                if CGContext::is_path_empty(cg) {
                    // Core Graphics takes a clip to nothing for no clip.
                    CGContext::clip_to_rect(cg, CGRect::ZERO);
                } else if even_odd {
                    CGContext::eo_clip(cg);
                } else {
                    CGContext::clip(cg);
                }
            }
            DrawOp::Shadow(shadow) => {
                // A shadow in a fully transparent color is the clearing form.
                let shadow = shadow.filter(|s| s.color.resolved().a > 0.0);
                self.now.shadow = shadow;
                self.set_shadow(shadow.as_ref());
            }
            DrawOp::Blend(mode) => {
                self.now.blend = *mode;
                CGContext::set_blend_mode(cg, blend_mode(*mode));
            }
            DrawOp::Save => {
                self.saved.push(self.now);
                self.now.layer = false;
                CGContext::save_g_state(cg);
            }
            DrawOp::Restore => {
                self.restore();
            }
            DrawOp::Concat(m) => {
                self.now.ctm = m.then(self.now.ctm);
                CGContext::concat_ctm(cg, transform(*m));
            }
            // Handled by `run`, which knows where the layer ends.
            DrawOp::Layer(_) => {}
        }
    }

    /// Put back the state of the matching save, and say whether there was one. A restore
    /// without a save is ignored: popping the context then would undo the caller's setup.
    fn restore(&mut self) -> bool {
        let Some(was) = self.saved.pop() else {
            return false;
        };
        if self.now.layer {
            CGContext::end_transparency_layer(Some(self.cg));
        }
        CGContext::restore_g_state(Some(self.cg));
        self.now = was;
        true
    }

    /// Whether a layer of `ops` would come out without some of its shadow: on a window Core
    /// Graphics cuts a layer off at the clip, and what is past the clip casts nothing back. A
    /// PDF page keeps all of it.
    fn loses_shadow(&self, style: &LayerStyle, ops: &[DrawOp]) -> bool {
        !self.target.page
            && self.now.shadow.is_some()
            && !style.mask
            && !day_spec::stays_inside(ops, self.now.ctm, self.seen(true))
    }

    /// A layer Core Graphics can compose by itself: faded, or used as a mask.
    fn begin_layer(&mut self, style: &LayerStyle) {
        let cg = Some(self.cg);
        self.saved.push(self.now);
        CGContext::save_g_state(cg);
        CGContext::set_alpha(cg, style.opacity.clamp(0.0, 1.0));
        if style.mask {
            CGContext::set_blend_mode(cg, CGBlendMode::DestinationIn);
            self.set_shadow(None);
        }
        // A transparency layer starts with no shadow, normal blending and full alpha, and is
        // composed under the ones in force now.
        // SAFETY: no auxiliary dictionary; `restore` ends the layer on the same context.
        unsafe { CGContext::begin_transparency_layer(cg, None) };
        if style.mask {
            // A layer is composed no further than something was drawn in it, and a mask has to
            // clear all the clip lets through: draw too faintly everywhere to change a pixel.
            CGContext::save_g_state(cg);
            self.fill_color(Color::rgba(0.0, 0.0, 0.0, 1.0 / 1024.0));
            CGContext::fill_rect(cg, CGContext::clip_bounding_box(cg));
            CGContext::restore_g_state(cg);
        }
        self.now.layer = true;
        self.now.shadow = None;
        self.now.blend = BlendMode::Normal;
    }

    /// A layer whose pixels have to be worked on: painted into a bitmap of its own, recolored
    /// and blurred there, and drawn as an image.
    fn draw_pixels(&mut self, style: &LayerStyle, ops: &[DrawOp]) {
        let cg = Some(self.cg);
        let sigma = style.blur.max(0.0) / 2.0;
        // As far around what can be seen as the blur carries color in from.
        let area = self.seen(style.mask).inset(-3.0 * sigma);
        // Whole pixels of the context, so that the bitmap's own fall on them.
        let full = self.density();
        let (x, y) = (
            (area.min_x() * full).floor() / full,
            (area.min_y() * full).floor() / full,
        );
        let area = Rect::new(x, y, area.max_x() - x, area.max_y() - y);
        let Some((raster, density)) = Raster::new(area, full) else {
            return;
        };
        CGContext::concat_ctm(Some(&raster.cg), transform(self.now.ctm));
        let target = Target {
            scale: density,
            y_up: true,
            page: false,
            shared: false,
        };
        Painter::new(&raster.cg, target, self.source, self.now.ctm).run(ops);
        raster.work(|pixels, width, height, stride| {
            if let Some(colors) = &style.colors {
                colors.apply_premultiplied(pixels, [0, 1, 2, 3]);
            }
            day_spec::blur_premultiplied(pixels, width, height, stride, sigma * density);
        });
        let Some(image) = CGBitmapContextCreateImage(Some(&raster.cg)) else {
            return;
        };
        let Some(back) = inverse(self.now.ctm) else {
            return;
        };
        CGContext::save_g_state(cg);
        CGContext::set_alpha(cg, style.opacity.clamp(0.0, 1.0));
        if style.mask {
            CGContext::set_blend_mode(cg, CGBlendMode::DestinationIn);
            self.set_shadow(None);
        }
        // The bitmap is in canvas points, whatever transform the layer was opened under.
        CGContext::concat_ctm(cg, transform(back));
        if density >= full {
            // Pixel for pixel, which Core Graphics would still smooth where a point is one pixel.
            CGContext::set_interpolation_quality(cg, CGInterpolationQuality::None);
        }
        draw_upright(self.cg, &image, raster.area);
        CGContext::restore_g_state(cg);
    }

    /// Where the content of a layer opened now can show, in canvas points: what the clip lets
    /// through, and what is out of sight and casts the shadow in force into there. A mask casts
    /// none.
    fn seen(&self, mask: bool) -> Rect {
        let clip = CGContext::clip_bounding_box(Some(self.cg));
        let clip = Rect::new(
            clip.origin.x,
            clip.origin.y,
            clip.size.width,
            clip.size.height,
        );
        let seen = through(self.now.ctm, clip);
        let Some(s) = self.now.shadow.filter(|_| !mask) else {
            return seen;
        };
        let from = Rect {
            origin: Point::new(seen.origin.x - s.dx, seen.origin.y - s.dy),
            size: seen.size,
        };
        union(seen, from.inset(-1.5 * s.blur.max(0.0)))
    }

    /// Pixels per canvas point the context is drawn at.
    fn density(&self) -> f64 {
        let m = self.now.ctm;
        density(self.cg, m.a.hypot(m.b).max(m.c.hypot(m.d)))
    }

    fn fill_color(&self, c: Color) {
        let c = [c.r, c.g, c.b, c.a];
        // SAFETY: four components, for the sRGB fill space set when the painter was made.
        unsafe { CGContext::set_fill_color(Some(self.cg), c.as_ptr()) };
    }

    fn stroke_color(&self, c: Color) {
        let c = [c.r, c.g, c.b, c.a];
        // SAFETY: four components, for the sRGB stroke space set when the painter was made.
        unsafe { CGContext::set_stroke_color(Some(self.cg), c.as_ptr()) };
    }

    fn fill(&self, shape: &Shape) {
        let cg = Some(self.cg);
        if let Shape::Rect(r) = shape {
            CGContext::fill_rect(cg, cg_rect(*r));
            return;
        }
        CGContext::begin_path(cg);
        if add_shape(self.cg, shape, 0.0, 0.0) {
            CGContext::eo_fill_path(cg);
        } else {
            CGContext::fill_path(cg);
        }
    }

    fn stamp(&self, stamp: &Stamp) {
        let cg = Some(self.cg);
        let Paint::Solid(ink) = &stamp.paint else {
            // One gradient object for all of them; its geometry fits each copy.
            if let Some(gradient) = native_gradient(&stamp.paint) {
                for p in &stamp.at {
                    let copy = stamp.shape.translated(p.x, p.y);
                    self.shade(&stamp.paint, &gradient, &copy, stamp.stroke.as_ref());
                }
            }
            return;
        };
        let color = ink.resolved();
        // Copies may share a path when nothing tells the result from drawing them one by one:
        // an opaque ink over figures that wind one way, with nothing cast or blended.
        let plain =
            color.a >= 1.0 && self.now.shadow.is_none() && self.now.blend == BlendMode::Normal;
        let one_way = matches!(
            stamp.shape,
            Shape::Rect(_) | Shape::RoundedRect(..) | Shape::Ellipse(_)
        );
        let joined = if plain && (one_way || stamp.stroke.is_some()) {
            JOINED
        } else {
            1
        };
        match &stamp.stroke {
            None => self.fill_color(color),
            Some(style) => {
                self.stroke_color(color);
                stroke_style(self.cg, style);
            }
        }
        for group in stamp.at.chunks(joined) {
            CGContext::begin_path(cg);
            let mut even_odd = false;
            for p in group {
                even_odd = add_shape(self.cg, &stamp.shape, p.x, p.y);
            }
            match (&stamp.stroke, even_odd) {
                (Some(_), _) => CGContext::stroke_path(cg),
                (None, true) => CGContext::eo_fill_path(cg),
                (None, false) => CGContext::fill_path(cg),
            }
        }
    }

    /// Fill or stroke `shape` with a gradient: clip to what it covers and draw the gradient
    /// through that. Under a shadow the pair goes into a layer, or the clip would cut the
    /// shadow off with it.
    fn shade(
        &self,
        paint: &Paint,
        gradient: &CGGradient,
        shape: &Shape,
        stroke: Option<&StrokeStyle>,
    ) {
        let cg = Some(self.cg);
        let bounds = shape.bounds();
        CGContext::save_g_state(cg);
        if self.now.shadow.is_some() {
            // SAFETY: no auxiliary dictionary; the layer is ended below on the same context.
            unsafe { CGContext::begin_transparency_layer(cg, None) };
            CGContext::save_g_state(cg);
        }
        CGContext::begin_path(cg);
        let even_odd = add_shape(self.cg, shape, 0.0, 0.0);
        if let Some(style) = stroke {
            // The region a stroke covers is cut with the context's own line state.
            stroke_style(self.cg, style);
            CGContext::replace_path_with_stroked_path(cg);
        }
        if even_odd && stroke.is_none() {
            CGContext::eo_clip(cg);
        } else {
            CGContext::clip(cg);
        }
        pour(self.cg, gradient, paint, bounds, self.density());
        if self.now.shadow.is_some() {
            CGContext::restore_g_state(cg);
            CGContext::end_transparency_layer(cg);
        }
        CGContext::restore_g_state(cg);
    }

    fn image(&self, id: BitmapId, rect: Rect, opacity: f64, source: Option<Rect>) {
        // A released bitmap draws nothing: a canvas records again on every tracked read, so a
        // handle can be dropped between the record and the replay, and a frame that omits an
        // image is better than one that flashes a gray box.
        let Some((image, pixels)) = self.source.image(id) else {
            return;
        };
        let (crop, dest) = match source {
            None => (None, rect),
            Some(region) => {
                // The region counts pixels from the top left, as the crop does.
                let Some((region, dest)) = day_spec::clamp_image_source(region, rect, pixels)
                else {
                    return;
                };
                let crop = CGImage::with_image_in_rect(Some(&image), cg_rect(region));
                if crop.is_none() {
                    return;
                }
                (crop, dest)
            }
        };
        if dest.size.width <= 0.0 || dest.size.height <= 0.0 {
            return;
        }
        CGContext::save_g_state(Some(self.cg));
        CGContext::set_alpha(Some(self.cg), opacity.clamp(0.0, 1.0));
        draw_upright(self.cg, crop.as_deref().unwrap_or(&image), dest);
        CGContext::restore_g_state(Some(self.cg));
    }

    fn set_shadow(&self, shadow: Option<&Shadow>) {
        let cg = Some(self.cg);
        let Some(s) = shadow else {
            // No color is Core Graphics' "off".
            CGContext::set_shadow_with_color(cg, CGSize::new(0.0, 0.0), 0.0, None);
            return;
        };
        let c = s.color.resolved();
        let color = CGColor::new_srgb(c.r, c.g, c.b, c.a);
        let (scale, up) = (self.target.scale, if self.target.y_up { -1.0 } else { 1.0 });
        // Its blur is the width of the soft edge, the spec's own measure.
        CGContext::set_shadow_with_color(
            cg,
            CGSize::new(s.dx * scale, s.dy * scale * up),
            s.blur.max(0.0) * scale,
            Some(&color),
        );
    }
}

/// A bitmap standing in for part of a canvas: sRGB, premultiplied, its user space the canvas's.
struct Raster {
    cg: CFRetained<CGContext>,
    /// The canvas rectangle the bitmap covers, grown to whole pixels.
    area: Rect,
    width: usize,
    height: usize,
}

impl Raster {
    /// The most pixels one may have; a larger area is drawn more coarsely and scaled up, which
    /// a blur and a gradient take well.
    const BUDGET: f64 = 8_000_000.0;

    /// A clear bitmap of `area` at up to `density` pixels a point, and the density it got.
    fn new(area: Rect, density: f64) -> Option<(Self, f64)> {
        let (w, h) = (area.size.width, area.size.height);
        if !(w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0) {
            return None;
        }
        let density = density.min((Self::BUDGET / (w * h)).sqrt());
        let width = ((w * density).ceil() as usize).max(1);
        let height = ((h * density).ceil() as usize).max(1);
        // SAFETY: a null data pointer asks Core Graphics to allocate (and clear) the buffer, and
        // a zero row stride lets it choose one; 8-bit premultiplied RGBA is a supported layout.
        let cg = unsafe {
            CGBitmapContextCreate(
                core::ptr::null_mut(),
                width,
                height,
                8,
                0,
                srgb().as_deref(),
                CGImageAlphaInfo::PremultipliedLast.0,
            )
        }?;
        CGContext::translate_ctm(Some(&cg), 0.0, height as f64);
        CGContext::scale_ctm(Some(&cg), density, -density);
        CGContext::translate_ctm(Some(&cg), -area.origin.x, -area.origin.y);
        let area = Rect::new(
            area.origin.x,
            area.origin.y,
            width as f64 / density,
            height as f64 / density,
        );
        Some((
            Raster {
                cg,
                area,
                width,
                height,
            },
            density,
        ))
    }

    /// Run `f` over the pixels: rows from the top, their width, height and stride in bytes.
    fn work(&self, f: impl FnOnce(&mut [u8], usize, usize, usize)) {
        let data = CGBitmapContextGetData(Some(&self.cg)).cast::<u8>();
        let stride = CGBitmapContextGetBytesPerRow(Some(&self.cg));
        if data.is_null() {
            return;
        }
        // SAFETY: the context owns `height` rows of `stride` bytes at `data`, and nothing draws
        // into it while the slice is borrowed.
        let pixels = unsafe { core::slice::from_raw_parts_mut(data, stride * self.height) };
        f(pixels, self.width, self.height, stride);
    }
}

/// How many operations a layer's content has: up to the restore that matches it, or to the end
/// of the list. `ops` starts after the layer operation.
fn layer_len(ops: &[DrawOp]) -> usize {
    let mut depth = 0;
    ops.iter()
        .position(|op| {
            match op {
                DrawOp::Save | DrawOp::Layer(_) => depth += 1,
                DrawOp::Restore if depth == 0 => return true,
                DrawOp::Restore => depth -= 1,
                _ => {}
            }
            false
        })
        .unwrap_or(ops.len())
}

/// Whether a layer holds what a PDF page cannot express, and so goes onto one as a picture.
fn needs_pixels(ops: &[DrawOp]) -> bool {
    ops.iter().any(|op| match op {
        DrawOp::Blend(mode) => *mode == BlendMode::Erase,
        DrawOp::Layer(style) => style.mask,
        _ => false,
    })
}

fn srgb() -> Option<CFRetained<CGColorSpace>> {
    // SAFETY: `kCGColorSpaceSRGB` is an immutable CFString constant.
    CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB }))
}

fn cg_rect(r: Rect) -> CGRect {
    CGRect::new(
        CGPoint::new(r.origin.x, r.origin.y),
        CGSize::new(r.size.width, r.size.height),
    )
}

/// `day_spec::Affine` has Core Graphics' own row-vector convention.
fn transform(m: Affine) -> CGAffineTransform {
    CGAffineTransform {
        a: m.a,
        b: m.b,
        c: m.c,
        d: m.d,
        tx: m.tx,
        ty: m.ty,
    }
}

fn inverse(m: Affine) -> Option<Affine> {
    let det = m.a * m.d - m.b * m.c;
    if det == 0.0 || !det.is_finite() {
        return None;
    }
    Some(Affine {
        a: m.d / det,
        b: -m.b / det,
        c: -m.c / det,
        d: m.a / det,
        tx: (m.c * m.ty - m.d * m.tx) / det,
        ty: (m.b * m.tx - m.a * m.ty) / det,
    })
}

/// The upright box around `r` moved by `m`.
fn through(m: Affine, r: Rect) -> Rect {
    let corners = [
        (r.min_x(), r.min_y()),
        (r.max_x(), r.min_y()),
        (r.min_x(), r.max_y()),
        (r.max_x(), r.max_y()),
    ]
    .map(|(x, y)| m.apply(Point::new(x, y)));
    let (mut lo, mut hi) = (corners[0], corners[0]);
    for p in corners {
        lo = Point::new(lo.x.min(p.x), lo.y.min(p.y));
        hi = Point::new(hi.x.max(p.x), hi.y.max(p.y));
    }
    Rect::new(lo.x, lo.y, hi.x - lo.x, hi.y - lo.y)
}

/// The smallest rectangle around both.
fn union(a: Rect, b: Rect) -> Rect {
    let (x, y) = (a.min_x().min(b.min_x()), a.min_y().min(b.min_y()));
    Rect::new(
        x,
        y,
        a.max_x().max(b.max_x()) - x,
        a.max_y().max(b.max_y()) - y,
    )
}

/// Turn y upward from the line `y`: what Core Graphics' image drawing expects.
fn flip(cg: &CGContext, x: f64, y: f64) {
    CGContext::translate_ctm(Some(cg), x, y);
    CGContext::scale_ctm(Some(cg), 1.0, -1.0);
}

/// Draw `image` into `rect` of a y-down space, its first row at the top. Moves the transform; the
/// caller restores it.
fn draw_upright(cg: &CGContext, image: &CGImage, rect: Rect) {
    flip(cg, rect.origin.x, rect.origin.y + rect.size.height);
    let size = CGSize::new(rect.size.width, rect.size.height);
    CGContext::draw_image(
        Some(cg),
        CGRect::new(CGPoint::new(0.0, 0.0), size),
        Some(image),
    );
}

/// Add `shape`, moved by (`dx`, `dy`), to the context's current path, and say whether it fills
/// by the even-odd rule.
fn add_shape(cg: &CGContext, shape: &Shape, dx: f64, dy: f64) -> bool {
    let ctx = Some(cg);
    let moved = |r: &Rect| {
        CGRect::new(
            CGPoint::new(r.origin.x + dx, r.origin.y + dy),
            CGSize::new(r.size.width, r.size.height),
        )
    };
    match shape {
        Shape::Rect(r) => CGContext::add_rect(ctx, moved(r)),
        Shape::Ellipse(r) => CGContext::add_ellipse_in_rect(ctx, moved(r)),
        Shape::RoundedRect(r, radius) => {
            // Core Graphics refuses a radius over half a side.
            let most = (r.size.width.min(r.size.height) / 2.0).max(0.0);
            let radius = radius.clamp(0.0, most);
            // SAFETY: no transform; the radius fits the rectangle, which the call requires.
            let path =
                unsafe { CGPath::with_rounded_rect(moved(r), radius, radius, core::ptr::null()) };
            CGContext::add_path(ctx, Some(&path));
        }
        Shape::Arc { rect, start, sweep } => {
            // Along the rectangle's inscribed ellipse, which no arc call here draws.
            for seg in day_spec::arc_cubics(Point::ZERO, 1.0, *start, *sweep)
                .into_iter()
                .enumerate()
            {
                let at = |p: Point| {
                    let c = rect.center();
                    (
                        c.x + p.x * rect.size.width / 2.0 + dx,
                        c.y + p.y * rect.size.height / 2.0 + dy,
                    )
                };
                if seg.0 == 0 {
                    let (sin, cos) = start.sin_cos();
                    let (x, y) = at(Point::new(cos, sin));
                    CGContext::move_to_point(ctx, x, y);
                }
                if let PathSeg::Cubic(a, b, p) = seg.1 {
                    let (a, b, p) = (at(a), at(b), at(p));
                    CGContext::add_curve_to_point(ctx, a.0, a.1, b.0, b.1, p.0, p.1);
                }
            }
        }
        Shape::Line(a, b) => {
            CGContext::move_to_point(ctx, a.x + dx, a.y + dy);
            CGContext::add_line_to_point(ctx, b.x + dx, b.y + dy);
        }
        Shape::Polygon(points) => {
            let Some((first, rest)) = points.split_first() else {
                return false;
            };
            CGContext::move_to_point(ctx, first.x + dx, first.y + dy);
            for p in rest {
                CGContext::add_line_to_point(ctx, p.x + dx, p.y + dy);
            }
            CGContext::close_path(ctx);
        }
        Shape::Path(path) => {
            // Core Graphics complains to the console about a line or a close with no current
            // point, so a path that does not begin with a move is given one.
            let mut open = false;
            for seg in &path.segs {
                if !open && !matches!(seg, PathSeg::Move(_)) {
                    match seg {
                        PathSeg::Line(p) | PathSeg::Quad(p, _) | PathSeg::Cubic(p, _, _) => {
                            CGContext::move_to_point(ctx, p.x + dx, p.y + dy);
                        }
                        _ => continue,
                    }
                }
                open = true;
                match seg {
                    PathSeg::Move(p) => CGContext::move_to_point(ctx, p.x + dx, p.y + dy),
                    PathSeg::Line(p) => CGContext::add_line_to_point(ctx, p.x + dx, p.y + dy),
                    PathSeg::Quad(c, p) => CGContext::add_quad_curve_to_point(
                        ctx,
                        c.x + dx,
                        c.y + dy,
                        p.x + dx,
                        p.y + dy,
                    ),
                    PathSeg::Cubic(a, b, p) => CGContext::add_curve_to_point(
                        ctx,
                        a.x + dx,
                        a.y + dy,
                        b.x + dx,
                        b.y + dy,
                        p.x + dx,
                        p.y + dy,
                    ),
                    PathSeg::Close => CGContext::close_path(ctx),
                }
            }
            return path.rule == day_spec::FillRule::EvenOdd;
        }
    }
    false
}

/// The native gradient for `paint`, or `None` for a solid or one without stops.
fn native_gradient(paint: &Paint) -> Option<CFRetained<CGGradient>> {
    let stops = match paint {
        Paint::Solid(_) => return None,
        Paint::Linear(g) => day_spec::resolved_stops(&g.stops),
        Paint::Radial(g) => day_spec::resolved_stops(&g.stops),
        Paint::Conic(g) => day_spec::full_turn(&day_spec::resolved_stops(&g.stops)),
    };
    if stops.is_empty() {
        return None;
    }
    let components: Vec<CGFloat> = stops
        .iter()
        .flat_map(|(_, c)| [c.r, c.g, c.b, c.a])
        .collect();
    let locations: Vec<CGFloat> = stops.iter().map(|(at, _)| *at).collect();
    // SAFETY: four components and one location per stop, both alive for the call, which
    // copies them; the space has the three color channels the components are in.
    unsafe {
        CGGradient::with_color_components(
            srgb().as_deref(),
            components.as_ptr(),
            locations.as_ptr(),
            stops.len(),
        )
    }
}

/// Draw the gradient of `paint` through the clip in force; its unit points are relative to
/// `bounds`. For a surface filled with a gradient, which is no canvas but should look like one.
pub fn draw_gradient(cg: &CGContext, paint: &Paint, bounds: Rect) {
    if let Some(gradient) = native_gradient(paint) {
        CGContext::save_g_state(Some(cg));
        pour(cg, &gradient, paint, bounds, density(cg, 1.0));
        CGContext::restore_g_state(Some(cg));
    }
}

/// Draw `gradient`, the native form of `paint`, through the clip in force, which is moved by it.
fn pour(ctx: &CGContext, gradient: &CGGradient, paint: &Paint, bounds: Rect, density: f64) {
    let cg = Some(ctx);
    let past_ends = CGGradientDrawingOptions::DrawsBeforeStartLocation
        | CGGradientDrawingOptions::DrawsAfterEndLocation;
    match paint {
        Paint::Solid(_) => {}
        Paint::Linear(g) => {
            let (s, e) = (g.start.resolve(bounds), g.end.resolve(bounds));
            CGContext::draw_linear_gradient(
                Some(ctx),
                Some(gradient),
                CGPoint::new(s.x, s.y),
                CGPoint::new(e.x, e.y),
                past_ends,
            );
        }
        Paint::Radial(g) => {
            // A circle in the unit square, stretched to the bounds.
            CGContext::translate_ctm(cg, bounds.origin.x, bounds.origin.y);
            CGContext::scale_ctm(cg, bounds.size.width, bounds.size.height);
            let c = CGPoint::new(g.center.x, g.center.y);
            CGContext::draw_radial_gradient(cg, Some(gradient), c, 0.0, c, g.radius, past_ends);
        }
        Paint::Conic(g) => {
            let c = g.center.resolve(bounds);
            if let Some(draw) = native_conic() {
                // SAFETY: the function `native_conic` found, called with its own signature.
                // In a y-down space its growing angle turns clockwise, as Day's does.
                unsafe {
                    draw(
                        ctx,
                        Some(gradient),
                        CGPoint::new(c.x, c.y),
                        g.start.radians(),
                    );
                };
            } else {
                conic_pixels(ctx, g, c, density);
            }
        }
    }
}

/// The conic gradient of a system without one (before iOS 17 and macOS 14): every pixel of
/// the clipped area computed from the gradient itself, drawn through the clip as an image.
fn conic_pixels(cg: &CGContext, g: &ConicGradient, center: Point, density: f64) {
    let clip = CGContext::clip_bounding_box(Some(cg));
    let area = Rect::new(
        clip.origin.x,
        clip.origin.y,
        clip.size.width,
        clip.size.height,
    );
    let Some((raster, density)) = Raster::new(area, density) else {
        return;
    };
    let byte = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    raster.work(|pixels, _, _, stride| {
        for (j, row) in pixels.chunks_mut(stride).enumerate() {
            let dy = raster.area.origin.y + (j as f64 + 0.5) / density - center.y;
            for (i, px) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let dx = raster.area.origin.x + (i as f64 + 0.5) / density - center.x;
                // y points down, so `atan2` already turns clockwise from +x.
                let c = g.color_at(day_spec::Angle::rad(dy.atan2(dx)));
                px.copy_from_slice(&[byte(c.r * c.a), byte(c.g * c.a), byte(c.b * c.a), byte(c.a)]);
            }
        }
    });
    if let Some(image) = CGBitmapContextCreateImage(Some(&raster.cg)) {
        draw_upright(cg, &image, raster.area);
    }
}

/// Pixels per canvas point at a context whose own transform scales by `own`: two at the least,
/// which is what softens an edge and gives a PDF page something to print.
fn density(cg: &CGContext, own: f64) -> f64 {
    let d = CGContext::user_space_to_device_space_transform(Some(cg));
    let all = d.a.hypot(d.b).max(d.c.hypot(d.d));
    let density = if own > 0.0 { all / own } else { all };
    if density.is_finite() {
        density.clamp(2.0, 8.0)
    } else {
        2.0
    }
}

/// Put a [`StrokeStyle`] on the context. Every field is set, because the graphics state keeps
/// the previous stroke's cap, join and dash, and a plain stroke must not inherit them.
fn stroke_style(cg: &CGContext, style: &StrokeStyle) {
    use day_spec::{LineCap, LineJoin};
    let ctx = Some(cg);
    CGContext::set_line_width(ctx, style.width);
    CGContext::set_line_cap(
        ctx,
        match style.cap {
            LineCap::Butt => CGLineCap::Butt,
            LineCap::Round => CGLineCap::Round,
            LineCap::Square => CGLineCap::Square,
        },
    );
    CGContext::set_line_join(
        ctx,
        match style.join {
            LineJoin::Miter => CGLineJoin::Miter,
            LineJoin::Round => CGLineJoin::Round,
            LineJoin::Bevel => CGLineJoin::Bevel,
        },
    );
    CGContext::set_miter_limit(ctx, style.miter_limit);
    if style.dash.is_empty() {
        // SAFETY: a null pattern with a zero count clears the dash, per the CGContext docs.
        unsafe { CGContext::set_line_dash(ctx, 0.0, core::ptr::null(), 0) };
    } else {
        // SAFETY: the pattern outlives the call, and the count is its length.
        unsafe {
            CGContext::set_line_dash(ctx, style.dash_phase, style.dash.as_ptr(), style.dash.len());
        };
    }
}

fn blend_mode(mode: BlendMode) -> CGBlendMode {
    use BlendMode as B;
    use CGBlendMode as M;
    match mode {
        B::Normal => M::Normal,
        B::Multiply => M::Multiply,
        B::Screen => M::Screen,
        B::Overlay => M::Overlay,
        B::Darken => M::Darken,
        B::Lighten => M::Lighten,
        B::Add => M::PlusLighter,
        B::Erase => M::DestinationOut,
        B::ColorDodge => M::ColorDodge,
        B::ColorBurn => M::ColorBurn,
        B::HardLight => M::HardLight,
        B::SoftLight => M::SoftLight,
        B::Difference => M::Difference,
        B::Exclusion => M::Exclusion,
    }
}

/// `void CGContextDrawConicGradient(CGContextRef, CGGradientRef, CGPoint center, CGFloat angle)`.
type ConicFn = unsafe extern "C-unwind" fn(&CGContext, Option<&CGGradient>, CGPoint, CGFloat);

/// `CGContextDrawConicGradient`, where the running system has it (iOS 17, macOS 14). Looked up by
/// name: Day deploys further back, and a linked symbol the system lacks stops the app at launch.
fn native_conic() -> Option<ConicFn> {
    unsafe extern "C" {
        fn dlsym(handle: *mut c_void, symbol: *const core::ffi::c_char) -> *mut c_void;
    }
    static FOUND: std::sync::OnceLock<Option<ConicFn>> = std::sync::OnceLock::new();
    *FOUND.get_or_init(|| {
        // `RTLD_DEFAULT`: search every image the process has loaded.
        let default = -2isize as *mut c_void;
        // SAFETY: a NUL-terminated name and the documented pseudo-handle.
        let symbol = unsafe { dlsym(default, c"CGContextDrawConicGradient".as_ptr()) };
        // SAFETY: a non-null result is the address of the function of that name, whose C
        // signature `ConicFn` spells out.
        (!symbol.is_null()).then(|| unsafe { core::mem::transmute::<*mut c_void, ConicFn>(symbol) })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use day_spec::{ColorMatrix, LineCap};

    const RED: Color = Color::rgb(1.0, 0.0, 0.0);
    const GREEN: Color = Color::rgb(0.0, 1.0, 0.0);
    const BLUE: Color = Color::rgb(0.0, 0.0, 1.0);
    const YELLOW: Color = Color::rgb(1.0, 1.0, 0.0);
    const HALF: Color = Color::rgba(0.0, 0.0, 0.0, 0.5);

    /// No images, and text is not drawn here: fonts belong to the toolkits, whose conformance
    /// cases compare real text.
    struct Nothing;
    impl Source for Nothing {
        fn image(&self, _: BitmapId) -> Option<(CFRetained<CGImage>, Size)> {
            None
        }
        fn font(&self, _: f64, _: &CanvasFont) -> Retained<AnyObject> {
            unreachable!("no test here draws text")
        }
    }

    fn rect(x: f64, y: f64, w: f64, h: f64) -> Shape {
        Shape::Rect(Rect::new(x, y, w, h))
    }

    fn fill(shape: Shape, paint: impl Into<Paint>) -> DrawOp {
        DrawOp::Fill(shape, paint.into())
    }

    fn layer(style: LayerStyle) -> DrawOp {
        DrawOp::Layer(Box::new(style))
    }

    /// Four hard-edged quarters, clockwise from +x: red, green, blue, yellow.
    fn quarters() -> ConicGradient {
        let stops = [RED, GREEN, BLUE, YELLOW]
            .iter()
            .enumerate()
            .flat_map(|(i, c)| [(i as f64 * 0.25, *c), (i as f64 * 0.25 + 0.25, *c)])
            .collect::<Vec<_>>();
        ConicGradient::centered(day_spec::Angle::deg(0.0), stops)
    }

    /// A clear bitmap of `w` by `h` points, `f` run on its context, and the premultiplied RGBA
    /// of the pixels `at`, counted from the top left.
    fn drawn(
        (w, h): (f64, f64),
        scale: f64,
        at: &[(usize, usize)],
        f: impl FnOnce(&CGContext),
    ) -> Vec<[u8; 4]> {
        let (raster, _) = Raster::new(Rect::new(0.0, 0.0, w, h), scale).unwrap();
        f(&raster.cg);
        let mut out = Vec::new();
        raster.work(|pixels, _, _, stride| {
            out.extend(
                at.iter()
                    .map(|(x, y)| <[u8; 4]>::try_from(&pixels[y * stride + x * 4..][..4]).unwrap()),
            );
        });
        out
    }

    /// [`drawn`] with a display list.
    fn painted(
        ops: &[DrawOp],
        size: (f64, f64),
        scale: f64,
        at: &[(usize, usize)],
    ) -> Vec<[u8; 4]> {
        let target = Target {
            scale,
            y_up: true,
            page: false,
            shared: false,
        };
        drawn(size, scale, at, |cg| paint(cg, ops, target, &Nothing))
    }

    fn near(px: [u8; 4], want: [u8; 4]) -> bool {
        px.iter().zip(want).all(|(a, b)| a.abs_diff(b) <= 4)
    }

    #[test]
    fn a_restore_without_a_save_changes_nothing() {
        let ops = [
            DrawOp::Concat(Affine::translate(10.0, 0.0)),
            DrawOp::Restore,
            fill(rect(0.0, 0.0, 10.0, 10.0), RED),
        ];
        let px = painted(&ops, (20.0, 10.0), 1.0, &[(5, 5), (15, 5)]);
        assert_eq!(px, [[0; 4], [255, 0, 0, 255]]);
    }

    #[test]
    fn a_layer_ends_at_the_restore_that_matches_it() {
        let ops = [
            DrawOp::Save,
            layer(LayerStyle::default()),
            DrawOp::Restore,
            DrawOp::Restore,
            DrawOp::Restore,
        ];
        assert_eq!(layer_len(&ops), 4);
        assert_eq!(layer_len(&ops[1..2]), 1);
    }

    #[test]
    fn a_page_keeps_erasing_inside_a_picture() {
        assert!(!needs_pixels(&[DrawOp::Blend(BlendMode::Multiply)]));
        assert!(needs_pixels(&[DrawOp::Blend(BlendMode::Erase)]));
        assert!(needs_pixels(&[layer(LayerStyle::mask())]));
    }

    #[test]
    fn a_conic_gradient_turns_clockwise() {
        let ops = [fill(rect(0.0, 0.0, 100.0, 100.0), quarters())];
        let at = [(75, 75), (25, 75), (25, 25), (75, 25)];
        let px = painted(&ops, (100.0, 100.0), 1.0, &at);
        assert!(near(px[0], [255, 0, 0, 255]), "{px:?}");
        assert!(near(px[1], [0, 255, 0, 255]), "{px:?}");
        assert!(near(px[2], [0, 0, 255, 255]), "{px:?}");
        assert!(near(px[3], [255, 255, 0, 255]), "{px:?}");
    }

    /// A 100-point disc under `gradient`, the way systems without a conic gradient get it.
    fn fanned(gradient: &ConicGradient, at: &[(usize, usize)]) -> Vec<[u8; 4]> {
        drawn((100.0, 100.0), 1.0, at, |cg| {
            CGContext::add_ellipse_in_rect(Some(cg), cg_rect(Rect::new(0.0, 0.0, 100.0, 100.0)));
            CGContext::clip(Some(cg));
            conic_pixels(cg, gradient, Point::new(50.0, 50.0), 1.0);
        })
    }

    #[test]
    fn the_emulated_conic_paints_the_same_quarters() {
        let at = [(75, 75), (25, 75), (25, 25), (75, 25), (2, 2)];
        let px = fanned(&quarters(), &at);
        assert_eq!(
            px,
            [
                [255, 0, 0, 255],
                [0, 255, 0, 255],
                [0, 0, 255, 255],
                [255, 255, 0, 255],
                // Outside the clip, nothing.
                [0; 4],
            ]
        );
        // The start angle turns the whole wheel: from 90 degrees, red is bottom left.
        let turned = ConicGradient::centered(day_spec::Angle::deg(90.0), quarters().stops);
        assert_eq!(fanned(&turned, &[(25, 75)]), [[255, 0, 0, 255]]);
    }

    #[test]
    fn the_emulated_conic_is_one_even_coat() {
        // Half transparent, so a gap would read 0 and an overlap about 191.
        let gradient =
            ConicGradient::centered(day_spec::Angle::deg(17.0), vec![(0.0, HALF), (1.0, HALF)]);
        let inside: Vec<(usize, usize)> = (20..80)
            .flat_map(|y| (20..80).map(move |x| (x, y)))
            .collect();
        for (px, at) in fanned(&gradient, &inside).iter().zip(&inside) {
            assert!(px[3].abs_diff(128) <= 1, "uneven at {at:?}: {px:?}");
        }
    }

    #[test]
    fn a_shadow_is_in_points_and_scoped() {
        // At two pixels per point the box lands on (30, 20) to (70, 50) points and its shadow 20
        // points lower, whatever the transform and the scale.
        let ops = [
            fill(rect(0.0, 0.0, 200.0, 100.0), Color::WHITE),
            DrawOp::Save,
            DrawOp::Concat(Affine::scale(2.0, 2.0)),
            DrawOp::Save,
            DrawOp::Shadow(Some(Shadow::new(Color::BLACK, 2.0).offset(0.0, 20.0))),
            fill(rect(15.0, 10.0, 20.0, 15.0), BLUE),
            DrawOp::Restore,
            DrawOp::Restore,
            fill(rect(130.0, 20.0, 40.0, 30.0), BLUE),
        ];
        let at = [(100, 70), (100, 120), (100, 170), (300, 70), (300, 120)];
        let px = painted(&ops, (200.0, 100.0), 2.0, &at);
        assert!(near(px[0], [0, 0, 255, 255]), "{px:?}");
        assert!(near(px[1], [0, 0, 0, 255]), "{px:?}");
        assert!(near(px[2], [255, 255, 255, 255]), "{px:?}");
        assert!(near(px[3], [0, 0, 255, 255]), "{px:?}");
        assert!(near(px[4], [255, 255, 255, 255]), "{px:?}");
    }

    #[test]
    fn a_gradient_casts_a_whole_shadow() {
        // A gradient is poured through a clip, which would cut its shadow off too.
        let ops = [
            DrawOp::Shadow(Some(Shadow::new(BLUE, 0.0).offset(0.0, 30.0))),
            fill(rect(10.0, 10.0, 40.0, 20.0), quarters()),
        ];
        let px = painted(&ops, (60.0, 80.0), 1.0, &[(30, 50), (30, 70)]);
        assert!(near(px[0], [0, 0, 255, 255]), "{px:?}");
        assert_eq!(px[1], [0; 4]);
    }

    #[test]
    fn blending_and_erasing_end_with_their_scope() {
        let ops = [
            fill(rect(0.0, 0.0, 90.0, 30.0), Color::WHITE),
            fill(rect(0.0, 0.0, 30.0, 30.0), YELLOW),
            DrawOp::Save,
            DrawOp::Blend(BlendMode::Multiply),
            fill(rect(0.0, 0.0, 30.0, 30.0), Color::rgb(0.0, 1.0, 1.0)),
            DrawOp::Restore,
            fill(rect(30.0, 0.0, 30.0, 30.0), RED),
            DrawOp::Save,
            DrawOp::Blend(BlendMode::Add),
            fill(rect(30.0, 0.0, 30.0, 30.0), BLUE),
            DrawOp::Restore,
            DrawOp::Save,
            DrawOp::Blend(BlendMode::Erase),
            fill(rect(60.0, 0.0, 15.0, 30.0), GREEN),
            // A gradient erases by its alpha as one piece, like a solid.
            fill(rect(75.0, 0.0, 15.0, 15.0), quarters()),
            DrawOp::Restore,
            fill(rect(80.0, 20.0, 10.0, 10.0), BLUE),
        ];
        let at = [(15, 15), (45, 15), (67, 15), (82, 7), (78, 25), (85, 25)];
        let px = painted(&ops, (90.0, 30.0), 1.0, &at);
        assert!(near(px[0], [0, 255, 0, 255]), "{px:?}");
        assert!(near(px[1], [255, 0, 255, 255]), "{px:?}");
        assert_eq!(px[2], [0; 4], "{px:?}");
        assert!(near(px[3], [0; 4]), "{px:?}");
        assert!(near(px[4], [255, 255, 255, 255]), "{px:?}");
        assert!(near(px[5], [0, 0, 255, 255]), "{px:?}");
    }

    #[test]
    fn overlapping_copies_of_a_stamp_add_up_unless_opaque() {
        // More copies than go into one path, all on the same square.
        let at = vec![Point::new(0.0, 0.0); 2];
        let stamp = |paint: Color, at: Vec<Point>| {
            DrawOp::Stamp(Box::new(Stamp {
                shape: rect(0.0, 0.0, 10.0, 10.0),
                at,
                paint: paint.into(),
                stroke: None,
            }))
        };
        let px = painted(&[stamp(HALF, at)], (10.0, 10.0), 1.0, &[(5, 5)]);
        assert!(near(px[0], [0, 0, 0, 191]), "{px:?}");
        // An even count of windings leaves no hole in the joined path.
        let many = vec![Point::new(0.0, 0.0); JOINED * 2];
        let px = painted(&[stamp(RED, many)], (10.0, 10.0), 1.0, &[(5, 5)]);
        assert_eq!(px, [[255, 0, 0, 255]]);
    }

    #[test]
    fn each_copy_of_a_stamp_has_the_whole_gradient() {
        let gradient = day_spec::LinearGradient::new(
            day_spec::UnitPoint::LEADING,
            day_spec::UnitPoint::TRAILING,
            vec![(0.0, RED), (0.5, RED), (0.5, BLUE), (1.0, BLUE)],
        );
        let ops = [DrawOp::Stamp(Box::new(Stamp {
            shape: rect(0.0, 0.0, 20.0, 10.0),
            at: vec![Point::new(0.0, 0.0), Point::new(40.0, 0.0)],
            paint: gradient.into(),
            stroke: None,
        }))];
        let px = painted(
            &ops,
            (60.0, 10.0),
            1.0,
            &[(5, 5), (15, 5), (45, 5), (55, 5)],
        );
        let (red, blue) = ([255, 0, 0, 255], [0, 0, 255, 255]);
        for (px, want) in px.iter().zip([red, blue, red, blue]) {
            assert!(near(*px, want), "{px:?}");
        }
    }

    #[test]
    fn a_stroke_does_not_inherit_the_last_ones_cap() {
        let line = |y: f64, cap: LineCap| {
            DrawOp::Stroke(
                Shape::Line(Point::new(10.0, y), Point::new(30.0, y)),
                RED.into(),
                StrokeStyle {
                    width: 8.0,
                    cap,
                    ..Default::default()
                },
            )
        };
        let ops = [line(5.0, LineCap::Square), line(15.0, LineCap::Butt)];
        let px = painted(&ops, (40.0, 20.0), 1.0, &[(7, 5), (7, 15), (12, 15)]);
        assert_eq!(px, [[255, 0, 0, 255], [0; 4], [255, 0, 0, 255]]);
    }

    #[test]
    fn a_layer_fades_as_one_picture() {
        let ops = [
            layer(LayerStyle::opacity(0.5)),
            fill(rect(0.0, 0.0, 20.0, 10.0), RED),
            fill(rect(10.0, 0.0, 20.0, 10.0), BLUE),
            DrawOp::Restore,
            fill(rect(30.0, 0.0, 10.0, 10.0), GREEN),
        ];
        let px = painted(&ops, (40.0, 10.0), 1.0, &[(5, 5), (15, 5), (35, 5)]);
        assert!(near(px[0], [128, 0, 0, 128]), "{px:?}");
        assert!(near(px[1], [0, 0, 128, 128]), "{px:?}");
        assert_eq!(px[2], [0, 255, 0, 255]);
    }

    #[test]
    fn a_mask_clears_what_it_leaves_empty_out_to_the_clip() {
        for style in [
            LayerStyle::mask(),
            // The same mask through the bitmap a filter needs.
            LayerStyle {
                colors: Some(ColorMatrix::IDENTITY),
                ..LayerStyle::mask()
            },
        ] {
            let ops = [
                fill(rect(0.0, 0.0, 40.0, 10.0), RED),
                DrawOp::Save,
                DrawOp::Clip(rect(0.0, 0.0, 30.0, 10.0)),
                layer(style),
                fill(rect(0.0, 0.0, 10.0, 10.0), Color::BLACK),
                DrawOp::Restore,
                DrawOp::Restore,
            ];
            let px = painted(&ops, (40.0, 10.0), 1.0, &[(5, 5), (20, 5), (35, 5)]);
            assert_eq!(px, [[255, 0, 0, 255], [0; 4], [255, 0, 0, 255]]);
        }
    }

    #[test]
    fn a_filtered_layer_recolors_and_blurs_in_place() {
        let ops = [
            DrawOp::Concat(Affine::translate(10.0, 0.0)),
            layer(LayerStyle {
                blur: 8.0,
                colors: Some(ColorMatrix::INVERT),
                ..Default::default()
            }),
            fill(rect(10.0, -40.0, 60.0, 100.0), Color::WHITE),
            DrawOp::Restore,
        ];
        // The middle, the pixel just inside the edge at x = 20, and well outside it.
        let px = painted(&ops, (100.0, 20.0), 1.0, &[(50, 10), (20, 10), (5, 10)]);
        assert!(near(px[0], [0, 0, 0, 255]), "{px:?}");
        assert!(px[1][3].abs_diff(140) <= 16, "{px:?}");
        assert!(px[2][3] <= 2, "{px:?}");
    }

    #[test]
    fn a_layer_casts_the_shadow_of_what_is_off_the_canvas() {
        // From the left, the right and above, with and without the bitmap a filter needs.
        let sources = [
            (rect(-30.0, 10.0, 10.0, 10.0), 40.0, 0.0),
            (rect(120.0, 10.0, 10.0, 10.0), -110.0, 0.0),
            (rect(10.0, -60.0, 10.0, 10.0), 0.0, 70.0),
        ];
        for style in [
            LayerStyle::default(),
            LayerStyle::colors(ColorMatrix::IDENTITY),
            LayerStyle::blur(2.0),
        ] {
            for (from, dx, dy) in &sources {
                let shadow = |dx, dy| DrawOp::Shadow(Some(Shadow::new(BLUE, 2.0).offset(dx, dy)));
                let ops = [
                    shadow(*dx, *dy),
                    layer(style),
                    fill(from.clone(), RED),
                    DrawOp::Restore,
                ];
                let px = painted(&ops, (100.0, 100.0), 2.0, &[(30, 30), (90, 90)]);
                assert!(near(px[0], [0, 0, 255, 255]), "{style:?} {from:?} {px:?}");
                assert_eq!(px[1], [0; 4]);
            }
            // The shadow of a shadow, and what is left of it without the marks out of reach.
            let shadow = |dx| DrawOp::Shadow(Some(Shadow::new(BLUE, 0.0).offset(dx, 0.0)));
            let ops = vec![
                shadow(40.0),
                layer(style),
                shadow(10.0),
                fill(rect(-35.0, 10.0, 10.0, 10.0), RED),
                DrawOp::Restore,
            ];
            let at = [(10, 15), (20, 15), (40, 15)];
            let all = painted(&ops, (100.0, 100.0), 1.0, &at);
            assert!(
                near(all[0], [0, 0, 255, 255]) && near(all[1], all[0]),
                "{all:?}"
            );
            assert_eq!(all[2], [0; 4]);
            let seen = day_spec::visible_ops(ops, Size::new(100.0, 100.0));
            assert_eq!(painted(&seen, (100.0, 100.0), 1.0, &at), all);
        }
    }

    #[test]
    fn a_layer_drawn_through_a_bitmap_keeps_its_edges_sharp() {
        for scale in [1.0, 2.0] {
            // The square itself at 20, and its shadow at 60.
            for x in [20.0, -30.0] {
                let ops = [
                    DrawOp::Shadow(Some(Shadow::new(BLUE, 0.0).offset(40.0, 0.0))),
                    layer(LayerStyle::colors(ColorMatrix::IDENTITY)),
                    fill(rect(x, 10.0, 10.0, 10.0), RED),
                    DrawOp::Restore,
                ];
                for edge in [x, x + 40.0].into_iter().filter(|e| *e > 0.0) {
                    let (e, y) = ((edge * scale) as usize, (15.0 * scale) as usize);
                    let px = painted(&ops, (100.0, 100.0), scale, &[(e - 1, y), (e, y)]);
                    assert_eq!([px[0][3], px[1][3]], [0, 255], "{edge} at {scale}");
                }
            }
        }
    }

    #[test]
    fn a_clip_to_an_arc_keeps_what_filling_it_paints() {
        let clipped = |clip: Shape| {
            let ops = [DrawOp::Clip(clip), fill(rect(0.0, 0.0, 40.0, 20.0), RED)];
            painted(&ops, (40.0, 20.0), 1.0, &[(20, 15), (20, 5), (1, 18)])
        };
        let arc = |sweep| Shape::Arc {
            rect: Rect::new(0.0, 0.0, 40.0, 20.0),
            start: day_spec::Angle::ZERO,
            sweep: day_spec::Angle::deg(sweep),
        };
        assert_eq!(clipped(arc(180.0)), [[255, 0, 0, 255], [0; 4], [0; 4]]);
        assert_eq!(clipped(arc(0.0)), [[0; 4]; 3]);
        // A line has no inside, and clips to its bounds.
        let line = Shape::Line(Point::new(0.0, 10.0), Point::new(40.0, 20.0));
        let red = [255, 0, 0, 255];
        assert_eq!(clipped(line), [red, [0; 4], red]);
    }

    #[test]
    fn values_out_of_use_go_first() {
        let mut kept = Recent::new(2);
        for k in 0..4 {
            kept.insert(k, k);
            assert!(kept.get(&0).is_some(), "asked for each time");
        }
        assert!(kept.get(&1).is_none());
        // A value that is not the one meant is made again.
        assert_eq!(kept.get_or(&0, |v| *v == 7, || 7), &7);
    }
}
