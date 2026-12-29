// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

//! The canvas (§11): an `ARKUI_NODE_CUSTOM` node whose on-draw callback paints Day's display
//! list with `OH_Drawing` (`ohos_sys::drawing`), inside a host node that holds focus for it
//! ([`create`]).
//!
//! This backend is Rust up to the platform's C API, so the list is not encoded for a trip
//! across a language boundary. [`compile`] turns it into native objects when it arrives: a path
//! per shape, a pen or brush per way of drawing, a filter per layer. [`paint_on`] only hands
//! them to the canvas, however often the node is redrawn. Day records in day points (vp) and the
//! node's canvas is in px, so a density scale is pushed first; an exported bitmap
//! ([`render_bitmap`]) is the same painter with the export's scale in its place.
//!
//! Three things `OH_Drawing` does not keep in the canvas are resolved while compiling
//! (docs/canvas.md): the shadow and the blend mode, which are graphics state to Day and
//! properties of a pen or brush to the platform, and the transform, which a shadow must not
//! follow. A shadow is a pass of its own before each mark: the same geometry in the shadow's
//! color under a blur mask filter, moved by the offset worked back through the transform. A
//! drawing that blends is painted inside a layer, so the canvas is its own compositing group.

// Node handles are opaque runtime tokens (see node.rs), never dereferenced here.
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use std::cell::RefCell;
use std::collections::HashMap;
use std::ptr;
use std::rc::Rc;

use day_spec::props::TextAlign;
use day_spec::{
    Affine, BlendMode, CanvasFont, ColorMatrix, DrawOp, FillRule, ImageTile, Ink, LayerStyle,
    LineCap, LineJoin, Paint, PathSeg, Point, Rect, Shape, StrokeStyle, TextAnchor, TextVAlign,
};
use ohos_sys::arkui::native_node::{
    ArkUI_NodeAttributeType as Attr, ArkUI_NodeCustomEvent, ArkUI_NodeCustomEventType,
    ArkUI_NodeDirtyFlag, ArkUI_NodeEventType as Ev, ArkUI_NodeType,
    OH_ArkUI_NodeCustomEvent_GetDrawContextInDraw, OH_ArkUI_NodeCustomEvent_GetEventType,
    OH_ArkUI_NodeCustomEvent_GetUserData,
};
use ohos_sys::arkui::native_type::{
    ArkUI_AccessibilityMode, ArkUI_ButtonType, OH_ArkUI_DrawContext_GetCanvas,
    OH_ArkUI_DrawContext_GetSize,
};
use ohos_sys::drawing::bitmap::*;
use ohos_sys::drawing::brush::*;
use ohos_sys::drawing::canvas::*;
use ohos_sys::drawing::color_filter::*;
use ohos_sys::drawing::filter::*;
use ohos_sys::drawing::image::*;
use ohos_sys::drawing::image_filter::*;
use ohos_sys::drawing::mask_filter::*;
use ohos_sys::drawing::matrix::*;
use ohos_sys::drawing::path::*;
use ohos_sys::drawing::path_effect::*;
use ohos_sys::drawing::pen::*;
use ohos_sys::drawing::pixel_map::*;
use ohos_sys::drawing::point::*;
use ohos_sys::drawing::rect::*;
use ohos_sys::drawing::round_rect::*;
use ohos_sys::drawing::sampling_options::*;
use ohos_sys::drawing::shader_effect::*;
use ohos_sys::drawing::text_blob::*;
use ohos_sys::drawing::types::*;

use ohos_sys::multimedia::image_kit::native_image::common::ImageResult;
use ohos_sys::multimedia::image_kit::native_image::pixelmap::{
    OH_PixelmapInitializationOptions_Create, OH_PixelmapInitializationOptions_Release,
    OH_PixelmapInitializationOptions_SetAlphaType, OH_PixelmapInitializationOptions_SetHeight,
    OH_PixelmapInitializationOptions_SetPixelFormat,
    OH_PixelmapInitializationOptions_SetSrcPixelFormat, OH_PixelmapInitializationOptions_SetWidth,
    OH_PixelmapNative_CreatePixelmap, PIXEL_FORMAT, PIXELMAP_ALPHA_TYPE,
};

use crate::fonts::{self, FontReq};
use crate::images::OH_PixelmapNative;
use crate::node::{self, Handle};
use crate::paint;

day_reactive::tls_slots! {
    canvas;
    /// The drawing of each canvas, by its surface node.
    static CANVASES: RefCell<HashMap<usize, Rc<Drawing>>> = RefCell::new(HashMap::new());
    static PATH_CACHE: RefCell<PathCache> = RefCell::new(PathCache::default());
    /// Bitmaps that have been tiled, by id, until they are released ([`forget_image`]).
    static TILES: RefCell<HashMap<u64, Rc<TileSource>>> = RefCell::new(HashMap::new());
    /// Day owns the Stack host; its drawing surface and focus button are private children.
    static SURFACES: RefCell<HashMap<usize, CanvasNodes>> = RefCell::new(HashMap::new());
}

struct CanvasNodes {
    surface: Handle,
    focus: Handle,
}

/// Build a canvas for day node `id`, returning its Stack host (null on allocation failure).
///
/// A custom drawing node cannot hold focus. A button with custom content becomes a focus
/// scope during layout, while a labeled button only measures its text child. Keep drawing
/// and focus as siblings: the Stack lays out both, and focus requests on its scope reach the
/// transparent button with an explicitly empty label. Only that button reports focus/keys;
/// accessibility and Day's gestures belong to the host.
pub fn create(id: u64) -> Handle {
    let host = node::create(node::STACK);
    if host.is_null() {
        return host;
    }
    let surface = node::create(node::CUSTOM);
    if surface.is_null() {
        node::dispose_raw(host);
        return surface;
    }
    let focus = node::create(ArkUI_NodeType::ARKUI_NODE_BUTTON);
    if focus.is_null() {
        node::dispose_raw(surface);
        node::dispose_raw(host);
        return focus;
    }
    node::set_i32(
        focus,
        Attr::NODE_BUTTON_TYPE,
        ArkUI_ButtonType::ARKUI_BUTTON_TYPE_NORMAL.0 as i32,
    );
    node::set_u32(focus, Attr::NODE_BACKGROUND_COLOR, 0);
    node::set_f32(focus, Attr::NODE_PADDING, 0.0);
    node::set_f32(focus, Attr::NODE_BORDER_RADIUS, 0.0);
    node::set_button_label(focus, "");
    node::set_i32(
        focus,
        Attr::NODE_ACCESSIBILITY_MODE,
        ArkUI_AccessibilityMode::ARKUI_ACCESSIBILITY_MODE_DISABLED_FOR_DESCENDANTS.0 as i32,
    );
    node::set_f32(surface, Attr::NODE_WIDTH_PERCENT, 1.0);
    node::set_f32(surface, Attr::NODE_HEIGHT_PERCENT, 1.0);
    node::set_f32(focus, Attr::NODE_WIDTH_PERCENT, 1.0);
    node::set_f32(focus, Attr::NODE_HEIGHT_PERCENT, 1.0);
    node::add_child(host, surface);
    node::add_child(host, focus);
    node::add_custom_event_receiver(surface, receiver);
    node::register_custom_event(
        surface,
        ArkUI_NodeCustomEventType::ARKUI_NODE_CUSTOM_EVENT_ON_DRAW,
        node::CANVAS_DRAW_TARGET,
        surface.cast(),
    );
    node::set_i32(host, Attr::NODE_FOCUSABLE, 1);
    node::set_i32(focus, Attr::NODE_FOCUSABLE, 1);
    node::register_event(focus, Ev::NODE_ON_FOCUS, id);
    node::register_event(focus, Ev::NODE_ON_BLUR, id);
    node::register_event(focus, Ev::NODE_ON_KEY_EVENT, id);
    // The focus button covers the canvas, so it takes no touches either until the canvas
    // takes input (docs/gestures.md "Pass-through"; [`accept_input`]). The drawing surface
    // never does: once the canvas takes input the button above it is what a touch hits.
    node::make_passive(focus);
    node::make_passive(surface);
    SURFACES.with(|s| {
        s.borrow_mut()
            .insert(host as usize, CanvasNodes { surface, focus })
    });
    host
}

/// Whether `host` is a canvas host (gesture.rs: a wheel pan over a canvas takes every tick,
/// over any other container only sideways movement).
/// Canvas `host` takes input now: its focus button joins hit testing again, as the press
/// path of the canvas's recognizers and its focus on touch.
pub(crate) fn accept_input(host: Handle) {
    let focus = SURFACES.with(|s| s.borrow().get(&(host as usize)).map(|nodes| nodes.focus));
    if let Some(focus) = focus {
        node::accept_input(focus);
    }
}

/// `Toolkit::set_focusable` on a canvas: a touch focuses its focus button, which reports focus
/// and keys already.
pub(crate) fn make_focusable(host: Handle) {
    node::accept_input(host);
    let focus = SURFACES.with(|s| s.borrow().get(&(host as usize)).map(|nodes| nodes.focus));
    if let Some(focus) = focus {
        node::set_i32(focus, Attr::NODE_FOCUS_ON_TOUCH, 1);
    }
}

pub(crate) fn is_canvas(host: Handle) -> bool {
    !surface_of(host).is_null()
}

/// The drawing node inside canvas host `host`, or null for a handle that is not a canvas.
fn surface_of(host: Handle) -> Handle {
    SURFACES.with(|s| {
        s.borrow()
            .get(&(host as usize))
            .map_or(ptr::null_mut(), |nodes| nodes.surface)
    })
}

/// Give canvas `host` a new drawing and ask for its surface to be redrawn.
pub fn set_ops(host: Handle, ops: &[DrawOp]) {
    let n = surface_of(host);
    if n.is_null() {
        return;
    }
    let drawing = Rc::new(compile(ops));
    CANVASES.with(|c| c.borrow_mut().insert(n as usize, drawing));
    node::mark_dirty(n, ArkUI_NodeDirtyFlag::NODE_NEED_RENDER);
}

/// Drop the display list and both private children before the host is disposed.
pub fn forget(host: Handle) {
    let Some(nodes) = SURFACES.with(|s| s.borrow_mut().remove(&(host as usize))) else {
        return;
    };
    CANVASES.with(|c| c.borrow_mut().remove(&(nodes.surface as usize)));
    node::remove_child(host, nodes.focus);
    node::dispose_raw(nodes.focus);
    node::remove_child(host, nodes.surface);
    node::dispose_raw(nodes.surface);
}

/// Paint a display list into a new pixelmap of `pw` × `ph` pixels at `scale` pixels per point,
/// transparent where nothing draws (docs/canvas.md "Exporting"). The drawing canvas binds a CPU
/// bitmap over a buffer owned here, painted by the same [`paint_on`] the node's callback runs;
/// the pixelmap copies the buffer, and the caller owns it. `Err` is the platform's refusal.
pub fn render_bitmap(
    ops: &[DrawOp],
    pw: u32,
    ph: u32,
    scale: f64,
) -> Result<*mut OH_PixelmapNative, String> {
    let drawing = compile(ops);
    let row = pw as usize * 4;
    let len = row
        .checked_mul(ph as usize)
        .ok_or_else(|| format!("a {pw}x{ph} bitmap overflows memory"))?;
    let mut px: Vec<u8> = Vec::new();
    px.try_reserve_exact(len)
        .map_err(|e| format!("cannot allocate a {pw}x{ph} bitmap: {e}"))?;
    // Zeroed premultiplied pixels are fully transparent: the export's background.
    px.resize(len, 0);
    // BGRA is the byte order `OH_PixelmapNative_CreatePixelmap` documents for its buffer, so the
    // copy below never depends on a format conversion.
    let mut info = OH_Drawing_Image_Info {
        width: pw as i32,
        height: ph as i32,
        colorType: OH_Drawing_ColorFormat::COLOR_FORMAT_BGRA_8888,
        alphaType: OH_Drawing_AlphaFormat::ALPHA_FORMAT_PREMUL,
    };
    // SAFETY: the bitmap borrows `px`, which outlives it and the canvas bound to it; both are
    // destroyed before the buffer is read. The options object is released on every path, and
    // the pixelmap copies `px` rather than keeping it.
    unsafe {
        let bmp =
            OH_Drawing_BitmapCreateFromPixels(&raw mut info, px.as_mut_ptr().cast(), row as u32);
        if bmp.is_null() {
            return Err(format!(
                "OH_Drawing_BitmapCreateFromPixels refused {pw}x{ph}"
            ));
        }
        let cv = OH_Drawing_CanvasCreate();
        if cv.is_null() {
            OH_Drawing_BitmapDestroy(bmp);
            return Err("OH_Drawing_CanvasCreate failed".to_string());
        }
        OH_Drawing_CanvasBind(cv, bmp);
        let scale = scale as f32;
        paint_on(&drawing, cv, scale, (pw as f32 / scale, ph as f32 / scale));
        OH_Drawing_CanvasDestroy(cv);
        OH_Drawing_BitmapDestroy(bmp);

        let mut opts = ptr::null_mut();
        if OH_PixelmapInitializationOptions_Create(&raw mut opts) != ImageResult::SUCCESS
            || opts.is_null()
        {
            return Err("OH_PixelmapInitializationOptions_Create failed".to_string());
        }
        let bgra = PIXEL_FORMAT::PIXEL_FORMAT_BGRA_8888.0 as i32;
        OH_PixelmapInitializationOptions_SetWidth(opts, pw);
        OH_PixelmapInitializationOptions_SetHeight(opts, ph);
        OH_PixelmapInitializationOptions_SetSrcPixelFormat(opts, bgra);
        OH_PixelmapInitializationOptions_SetPixelFormat(opts, bgra);
        OH_PixelmapInitializationOptions_SetAlphaType(
            opts,
            PIXELMAP_ALPHA_TYPE::PIXELMAP_ALPHA_TYPE_PREMULTIPLIED.0 as i32,
        );
        let mut pm = ptr::null_mut();
        let rc = OH_PixelmapNative_CreatePixelmap(px.as_mut_ptr(), px.len(), opts, &raw mut pm);
        OH_PixelmapInitializationOptions_Release(opts);
        if rc != ImageResult::SUCCESS || pm.is_null() {
            return Err(format!(
                "OH_PixelmapNative_CreatePixelmap failed with code {}",
                rc.0
            ));
        }
        Ok(pm)
    }
}

unsafe extern "C" fn receiver(ev: *mut ArkUI_NodeCustomEvent) {
    if ev.is_null() {
        return;
    }
    day_spec::ffi_guard::contain((), || {
        // SAFETY: a live custom event; the draw context and canvas are ArkUI's for the call.
        unsafe {
            if OH_ArkUI_NodeCustomEvent_GetEventType(ev)
                != ArkUI_NodeCustomEventType::ARKUI_NODE_CUSTOM_EVENT_ON_DRAW
            {
                return;
            }
            let n = OH_ArkUI_NodeCustomEvent_GetUserData(ev) as usize;
            let dc = OH_ArkUI_NodeCustomEvent_GetDrawContextInDraw(ev);
            if dc.is_null() {
                return;
            }
            let cv = OH_ArkUI_DrawContext_GetCanvas(dc).cast::<OH_Drawing_Canvas>();
            if cv.is_null() {
                return;
            }
            let Some(drawing) = CANVASES.with(|c| c.borrow().get(&n).cloned()) else {
                return;
            };
            let density = node::density() as f32;
            let px = OH_ArkUI_DrawContext_GetSize(dc);
            let size = (px.width as f32 / density, px.height as f32 / density);
            paint_on(&drawing, cv, density, size);
        }
    });
}

/// An `OH_Drawing` object this backend made, destroyed with its last user.
struct Owned<T> {
    ptr: *mut T,
    free: unsafe extern "C" fn(*mut T),
}

impl<T> Owned<T> {
    /// `ptr` with the function that destroys it; `None` when the platform refused to make one.
    fn new(ptr: *mut T, free: unsafe extern "C" fn(*mut T)) -> Option<Rc<Self>> {
        (!ptr.is_null()).then(|| Rc::new(Owned { ptr, free }))
    }
}

impl<T> Drop for Owned<T> {
    fn drop(&mut self) {
        // SAFETY: `ptr` came from the constructor `free` belongs to, and nothing else frees it.
        unsafe { (self.free)(self.ptr) };
    }
}

type NativePath = Rc<Owned<OH_Drawing_Path>>;

/// Native paths by their content ([`day_spec::geometry_key`]), so an entry can never go stale and
/// one is safely shared by every canvas: drawing and clipping only READ a path. A drawing that
/// re-records every frame finds the shapes that have not changed already built.
///
/// Two generations of a bounded number of segments each. A hit moves its entry to the young one;
/// when that is full it becomes the old one, and what was still in the old one goes. An
/// animation whose shapes all change costs a bounded amount of memory, and a drawing larger than
/// the bound loses its oldest entries instead of all of them.
#[derive(Default)]
struct PathCache {
    young: HashMap<u64, (NativePath, usize)>,
    old: HashMap<u64, (NativePath, usize)>,
    held: usize,
}

impl PathCache {
    const SEGMENTS: usize = 1 << 17;

    fn put(&mut self, key: u64, path: NativePath, segments: usize) {
        if self.held + segments > Self::SEGMENTS {
            self.old = std::mem::take(&mut self.young);
            self.held = 0;
        }
        self.held += segments;
        self.young.insert(key, (path, segments));
    }

    fn get(&mut self, key: u64) -> Option<NativePath> {
        if let Some((path, _)) = self.young.get(&key) {
            return Some(path.clone());
        }
        let (path, segments) = self.old.remove(&key)?;
        self.put(key, path.clone(), segments);
        Some(path)
    }
}

/// A shape's path: a [`Shape::Path`] or [`Shape::Polygon`] as it is, and any other shape as the
/// path that draws it.
fn native_path(shape: &Shape) -> Option<NativePath> {
    let key = day_spec::geometry_key(shape).to_bits();
    if key != 0
        && let Some(path) = PATH_CACHE.with(|c| c.borrow_mut().get(key))
    {
        return Some(path);
    }
    // SAFETY: a fresh path, owned from here on and filled before anything else sees it.
    let (path, segments) = unsafe {
        let raw = OH_Drawing_PathCreate();
        let path = Owned::new(raw, OH_Drawing_PathDestroy)?;
        let segments = match shape {
            Shape::Polygon(pts) => {
                for (i, p) in pts.iter().enumerate() {
                    if i == 0 {
                        OH_Drawing_PathMoveTo(raw, p.x as f32, p.y as f32);
                    } else {
                        OH_Drawing_PathLineTo(raw, p.x as f32, p.y as f32);
                    }
                }
                if !pts.is_empty() {
                    OH_Drawing_PathClose(raw);
                }
                pts.len()
            }
            Shape::Path(p) => {
                fill_path(raw, p);
                p.segs.len()
            }
            _ => {
                let p = shape.to_path();
                fill_path(raw, &p);
                p.segs.len()
            }
        };
        (path, segments)
    };
    if key != 0 {
        // The path object itself counts for a few segments.
        PATH_CACHE.with(|c| c.borrow_mut().put(key, path.clone(), segments + 8));
    }
    Some(path)
}

unsafe fn fill_path(raw: *mut OH_Drawing_Path, path: &day_spec::Path) {
    let f = |p: &Point| (p.x as f32, p.y as f32);
    // SAFETY: a live path the caller is building.
    unsafe {
        OH_Drawing_PathSetFillType(
            raw,
            match path.rule {
                FillRule::EvenOdd => OH_Drawing_PathFillType::PATH_FILL_TYPE_EVEN_ODD,
                FillRule::NonZero => OH_Drawing_PathFillType::PATH_FILL_TYPE_WINDING,
            },
        );
        for seg in &path.segs {
            match seg {
                PathSeg::Move(p) => {
                    let (x, y) = f(p);
                    OH_Drawing_PathMoveTo(raw, x, y);
                }
                PathSeg::Line(p) => {
                    let (x, y) = f(p);
                    OH_Drawing_PathLineTo(raw, x, y);
                }
                PathSeg::Quad(c, p) => {
                    let ((cx, cy), (x, y)) = (f(c), f(p));
                    OH_Drawing_PathQuadTo(raw, cx, cy, x, y);
                }
                PathSeg::Cubic(a, b, p) => {
                    let ((ax, ay), (bx, by), (x, y)) = (f(a), f(b), f(p));
                    OH_Drawing_PathCubicTo(raw, ax, ay, bx, by, x, y);
                }
                PathSeg::Close => OH_Drawing_PathClose(raw),
            }
        }
    }
}

/// `r` as `[left, top, right, bottom]`; measured from its far corner it is the same rectangle.
fn edges(r: &Rect) -> [f32; 4] {
    let (x, y) = (r.origin.x + r.size.width, r.origin.y + r.size.height);
    [
        r.origin.x.min(x) as f32,
        r.origin.y.min(y) as f32,
        r.origin.x.max(x) as f32,
        r.origin.y.max(y) as f32,
    ]
}

/// What a record draws, or clips to. Rectangles are `[left, top, right, bottom]`.
enum Geo {
    Rect([f32; 4]),
    RoundRect([f32; 4], f32),
    Oval([f32; 4]),
    /// Start and sweep, in degrees.
    Arc([f32; 4], f32, f32),
    /// `[x1, y1, x2, y2]`.
    Line([f32; 4]),
    Path(NativePath),
    /// A line of text and its baseline origin.
    Text(Rc<Owned<OH_Drawing_TextBlob>>, f32, f32),
}

impl Geo {
    /// `shape` for a pen or for a brush. An arc and a line have an outline and no inside, so
    /// a brush gets the path that closes them.
    fn of(shape: &Shape, stroke: bool) -> Option<Geo> {
        Some(match shape {
            Shape::Rect(r) => Geo::Rect(edges(r)),
            Shape::RoundedRect(r, radius) => Geo::RoundRect(edges(r), *radius as f32),
            Shape::Ellipse(r) => Geo::Oval(edges(r)),
            Shape::Arc { rect, start, sweep } if stroke => {
                Geo::Arc(edges(rect), start.degrees() as f32, sweep.degrees() as f32)
            }
            Shape::Line(a, b) if stroke => {
                Geo::Line([a.x as f32, a.y as f32, b.x as f32, b.y as f32])
            }
            _ => Geo::Path(native_path(shape)?),
        })
    }

    /// Draw (`dx`, `dy`) away from where it is, with whatever pen or brush is attached to `cv`.
    unsafe fn draw(&self, cv: *mut OH_Drawing_Canvas, dx: f32, dy: f32) {
        let by = |r: &[f32; 4]| [r[0] + dx, r[1] + dy, r[2] + dx, r[3] + dy];
        // SAFETY: a live canvas; scratch rects are destroyed here, and the path or blob is
        // owned by `self`.
        unsafe {
            match self {
                Geo::Rect(r) => with_rect(by(r), |rect| OH_Drawing_CanvasDrawRect(cv, rect)),
                Geo::RoundRect(r, radius) => with_round_rect(by(r), *radius, |rr| {
                    OH_Drawing_CanvasDrawRoundRect(cv, rr);
                }),
                Geo::Oval(r) => with_rect(by(r), |rect| OH_Drawing_CanvasDrawOval(cv, rect)),
                Geo::Arc(r, start, sweep) => with_rect(by(r), |rect| {
                    OH_Drawing_CanvasDrawArc(cv, rect, *start, *sweep);
                }),
                Geo::Line(l) => {
                    let [x1, y1, x2, y2] = by(l);
                    OH_Drawing_CanvasDrawLine(cv, x1, y1, x2, y2);
                }
                Geo::Path(path) if dx == 0.0 && dy == 0.0 => {
                    OH_Drawing_CanvasDrawPath(cv, path.ptr);
                }
                Geo::Path(path) => {
                    OH_Drawing_CanvasSave(cv);
                    OH_Drawing_CanvasTranslate(cv, dx, dy);
                    OH_Drawing_CanvasDrawPath(cv, path.ptr);
                    OH_Drawing_CanvasRestore(cv);
                }
                Geo::Text(blob, x, y) => {
                    OH_Drawing_CanvasDrawTextBlob(cv, blob.ptr, x + dx, y + dy);
                }
            }
        }
    }

    /// Narrow the clip of `cv` to this shape, until the restore that matches the save around it.
    unsafe fn clip(&self, cv: *mut OH_Drawing_Canvas) {
        const NARROW: OH_Drawing_CanvasClipOp = OH_Drawing_CanvasClipOp::INTERSECT;
        // SAFETY: as `draw`.
        unsafe {
            match self {
                Geo::Rect(r) => with_rect(*r, |rect| {
                    OH_Drawing_CanvasClipRect(cv, rect, NARROW, true);
                }),
                Geo::RoundRect(r, radius) => with_round_rect(*r, *radius, |rr| {
                    OH_Drawing_CanvasClipRoundRect(cv, rr, NARROW, true);
                }),
                Geo::Path(path) => OH_Drawing_CanvasClipPath(cv, path.ptr, NARROW, true),
                // [`compile`] clips to a path for these.
                Geo::Oval(_) | Geo::Arc(..) | Geo::Line(_) | Geo::Text(..) => {}
            }
        }
    }
}

unsafe fn with_rect<R>(r: [f32; 4], f: impl FnOnce(*mut OH_Drawing_Rect) -> R) -> R {
    // SAFETY: a scratch rect that outlives the call it is made for.
    unsafe {
        let rect = OH_Drawing_RectCreate(r[0], r[1], r[2], r[3]);
        let out = f(rect);
        OH_Drawing_RectDestroy(rect);
        out
    }
}

unsafe fn with_round_rect(r: [f32; 4], radius: f32, f: impl FnOnce(*mut OH_Drawing_RoundRect)) {
    // SAFETY: as `with_rect`.
    unsafe {
        with_rect(r, |rect| {
            let rr = OH_Drawing_RoundRectCreate(rect, radius, radius);
            f(rr);
            OH_Drawing_RoundRectDestroy(rr);
        });
    }
}

type Shader = Rc<Owned<OH_Drawing_ShaderEffect>>;

fn stops_of(paint: &Paint) -> Option<&[(f64, Ink)]> {
    match paint {
        Paint::Solid(_) => None,
        Paint::Linear(g) => Some(&g.stops),
        Paint::Radial(g) => Some(&g.stops),
        Paint::Conic(g) => Some(&g.stops),
    }
}

/// A gradient as the shader of whichever of pen and brush draws `shape`, its unit points
/// resolved against the shape's bounds. `None` for a solid color, and for a ramp of one stop.
fn gradient(paint: &Paint, shape: &Shape) -> Option<Shader> {
    let mut stops: Vec<(f32, u32)> = stops_of(paint)?
        .iter()
        .map(|(at, c)| (*at as f32, argb(c.resolved())))
        .collect();
    if stops.len() < 2 {
        return None;
    }
    if let Paint::Conic(g) = paint {
        // The native sweep gradient turns clockwise from +x as Day's does, but always starts at
        // 0°, so the start angle goes into the stops instead.
        stops = paint::sweep_stops(g.start.degrees() as f32, &stops);
    }
    let (offsets, colors): (Vec<f32>, Vec<u32>) = stops.into_iter().unzip();
    let n = colors.len() as u32;
    let bounds = shape.bounds();
    let at = |u: day_spec::UnitPoint| {
        (
            (bounds.origin.x + u.x * bounds.size.width) as f32,
            (bounds.origin.y + u.y * bounds.size.height) as f32,
        )
    };
    let clamp = OH_Drawing_TileMode::CLAMP;
    // SAFETY: the color and offset arrays outlive the constructor, which copies them; every
    // other object made here is destroyed here, except the effect, which is owned.
    unsafe {
        let point = |u: day_spec::UnitPoint| {
            let (x, y) = at(u);
            OH_Drawing_PointCreate(x, y)
        };
        let effect = match paint {
            Paint::Solid(_) => return None,
            Paint::Linear(g) => {
                let (start, end) = (point(g.start), point(g.end));
                let effect = OH_Drawing_ShaderEffectCreateLinearGradient(
                    start,
                    end,
                    colors.as_ptr(),
                    offsets.as_ptr(),
                    n,
                    clamp,
                );
                OH_Drawing_PointDestroy(start);
                OH_Drawing_PointDestroy(end);
                effect
            }
            Paint::Radial(g) => {
                // Elliptical to the bounds: a circle in unit space, stretched onto them by the
                // shader's local matrix (the same rule as every other backend).
                let center = OH_Drawing_Point2D {
                    x: g.center.x as f32,
                    y: g.center.y as f32,
                };
                // A straight line's bounds have no height, and a matrix that flattens the
                // gradient to nothing makes no shader.
                let w = (bounds.size.width as f32).max(1e-3);
                let h = (bounds.size.height as f32).max(1e-3);
                let (x, y) = (bounds.origin.x as f32, bounds.origin.y as f32);
                let m = OH_Drawing_MatrixCreate();
                OH_Drawing_MatrixSetMatrix(m, w, 0.0, x, 0.0, h, y, 0.0, 0.0, 1.0);
                let effect = OH_Drawing_ShaderEffectCreateRadialGradientWithLocalMatrix(
                    &raw const center,
                    (g.radius as f32).max(1e-4),
                    colors.as_ptr(),
                    offsets.as_ptr(),
                    n,
                    clamp,
                    m,
                );
                OH_Drawing_MatrixDestroy(m);
                effect
            }
            Paint::Conic(g) => {
                // The center is a unit point of the bounds and the angle stays in canvas space,
                // so no local matrix is involved.
                let center = point(g.center);
                let effect = OH_Drawing_ShaderEffectCreateSweepGradient(
                    center,
                    colors.as_ptr(),
                    offsets.as_ptr(),
                    n,
                    clamp,
                );
                OH_Drawing_PointDestroy(center);
                effect
            }
        };
        Owned::new(effect, OH_Drawing_ShaderEffectDestroy)
    }
}

/// `color` as `0xAARRGGBB`, the form `OH_Drawing` takes.
fn argb(c: day_spec::Color) -> u32 {
    let f = |x: f64| (x.clamp(0.0, 1.0) * 255.0).round() as u32;
    (f(c.a) << 24) | (f(c.r) << 16) | (f(c.g) << 8) | f(c.b)
}

/// How opaque an `0xAARRGGBB` color is, `0.0..=1.0`.
fn alpha_of(color: u32) -> f32 {
    (color >> 24) as f32 / 255.0
}

/// The `OH_Drawing` mode for a mark drawn under `mode`.
fn blend_mode(mode: BlendMode) -> OH_Drawing_BlendMode {
    match mode {
        BlendMode::Normal => OH_Drawing_BlendMode::BLEND_MODE_SRC_OVER,
        BlendMode::Multiply => OH_Drawing_BlendMode::BLEND_MODE_MULTIPLY,
        BlendMode::Screen => OH_Drawing_BlendMode::BLEND_MODE_SCREEN,
        BlendMode::Overlay => OH_Drawing_BlendMode::BLEND_MODE_OVERLAY,
        BlendMode::Darken => OH_Drawing_BlendMode::BLEND_MODE_DARKEN,
        BlendMode::Lighten => OH_Drawing_BlendMode::BLEND_MODE_LIGHTEN,
        BlendMode::Add => OH_Drawing_BlendMode::BLEND_MODE_PLUS,
        // Destination-out removes what was drawn by the source's alpha.
        BlendMode::Erase => OH_Drawing_BlendMode::BLEND_MODE_DST_OUT,
        BlendMode::ColorDodge => OH_Drawing_BlendMode::BLEND_MODE_COLOR_DODGE,
        BlendMode::ColorBurn => OH_Drawing_BlendMode::BLEND_MODE_COLOR_BURN,
        BlendMode::HardLight => OH_Drawing_BlendMode::BLEND_MODE_HARD_LIGHT,
        BlendMode::SoftLight => OH_Drawing_BlendMode::BLEND_MODE_SOFT_LIGHT,
        BlendMode::Difference => OH_Drawing_BlendMode::BLEND_MODE_DIFFERENCE,
        BlendMode::Exclusion => OH_Drawing_BlendMode::BLEND_MODE_EXCLUSION,
    }
}

/// What a pen or brush is set up with, besides a shader. Marks that agree on it share one.
#[derive(Clone, PartialEq)]
struct ToolKey {
    color: u32,
    blend: BlendMode,
    /// `None` fills.
    stroke: Option<StrokeStyle>,
    /// The standard deviation of the blur a shadow is drawn with, `0.0` for a crisp mark.
    sigma: f32,
}

enum Handheld {
    Pen(Rc<Owned<OH_Drawing_Pen>>),
    Brush(Rc<Owned<OH_Drawing_Brush>>),
}

/// The pen or the brush a mark is drawn with, set up once. It refers to its shader, dash and
/// filter, and the filter to its mask, so they are kept beside it and go after it.
struct Tool {
    held: Handheld,
    _shader: Option<Shader>,
    _dash: Option<Rc<Owned<OH_Drawing_PathEffect>>>,
    _filter: Option<Rc<Owned<OH_Drawing_Filter>>>,
    _mask: Option<Rc<Owned<OH_Drawing_MaskFilter>>>,
}

impl Tool {
    fn new(key: &ToolKey, shader: Option<Shader>) -> Option<Rc<Tool>> {
        let shader_ptr = shader.as_ref().map(|s| s.ptr);
        // SAFETY: every object is fresh and live for its setters, and owned by the tool from
        // then on, the ones the pen or brush refers to included.
        unsafe {
            let (mut filter, mut mask) = (None, None);
            if key.sigma > 0.0 {
                let blur = Owned::new(
                    OH_Drawing_MaskFilterCreateBlur(OH_Drawing_BlurType::NORMAL, key.sigma, true),
                    OH_Drawing_MaskFilterDestroy,
                )?;
                let holder = Owned::new(OH_Drawing_FilterCreate(), OH_Drawing_FilterDestroy)?;
                OH_Drawing_FilterSetMaskFilter(holder.ptr, blur.ptr);
                (filter, mask) = (Some(holder), Some(blur));
            }
            let mut dash = None;
            let held = if let Some(style) = &key.stroke {
                let pen = Owned::new(OH_Drawing_PenCreate(), OH_Drawing_PenDestroy)?;
                dash = set_stroke(pen.ptr, style);
                OH_Drawing_PenSetAntiAlias(pen.ptr, true);
                OH_Drawing_PenSetColor(pen.ptr, key.color);
                OH_Drawing_PenSetBlendMode(pen.ptr, blend_mode(key.blend));
                if let Some(shader) = shader_ptr {
                    OH_Drawing_PenSetShaderEffect(pen.ptr, shader);
                }
                if let Some(filter) = &filter {
                    OH_Drawing_PenSetFilter(pen.ptr, filter.ptr);
                }
                Handheld::Pen(pen)
            } else {
                let brush = Owned::new(OH_Drawing_BrushCreate(), OH_Drawing_BrushDestroy)?;
                OH_Drawing_BrushSetAntiAlias(brush.ptr, true);
                OH_Drawing_BrushSetColor(brush.ptr, key.color);
                OH_Drawing_BrushSetBlendMode(brush.ptr, blend_mode(key.blend));
                if let Some(shader) = shader_ptr {
                    OH_Drawing_BrushSetShaderEffect(brush.ptr, shader);
                }
                if let Some(filter) = &filter {
                    OH_Drawing_BrushSetFilter(brush.ptr, filter.ptr);
                }
                Handheld::Brush(brush)
            };
            Some(Rc::new(Tool {
                held,
                _shader: shader,
                _dash: dash,
                _filter: filter,
                _mask: mask,
            }))
        }
    }

    /// Run `draw` with this pen or brush attached to `cv`.
    unsafe fn with(&self, cv: *mut OH_Drawing_Canvas, draw: impl FnOnce()) {
        // SAFETY: a live canvas, and a pen or brush alive as long as `self`.
        unsafe {
            match &self.held {
                Handheld::Pen(pen) => {
                    OH_Drawing_CanvasAttachPen(cv, pen.ptr);
                    draw();
                    OH_Drawing_CanvasDetachPen(cv);
                }
                Handheld::Brush(brush) => {
                    OH_Drawing_CanvasAttachBrush(cv, brush.ptr);
                    draw();
                    OH_Drawing_CanvasDetachBrush(cv);
                }
            }
        }
    }
}

/// Width, cap, join and dash of a pen; the dash effect comes back for the caller to keep.
unsafe fn set_stroke(
    pen: *mut OH_Drawing_Pen,
    style: &StrokeStyle,
) -> Option<Rc<Owned<OH_Drawing_PathEffect>>> {
    // SAFETY: a live pen; the dash array outlives the constructor, which copies it.
    unsafe {
        OH_Drawing_PenSetWidth(
            pen,
            if style.width > 0.0 {
                style.width as f32
            } else {
                1.0
            },
        );
        OH_Drawing_PenSetCap(
            pen,
            match style.cap {
                LineCap::Butt => OH_Drawing_PenLineCapStyle::LINE_FLAT_CAP,
                LineCap::Round => OH_Drawing_PenLineCapStyle::LINE_ROUND_CAP,
                LineCap::Square => OH_Drawing_PenLineCapStyle::LINE_SQUARE_CAP,
            },
        );
        OH_Drawing_PenSetJoin(
            pen,
            match style.join {
                LineJoin::Miter => OH_Drawing_PenLineJoinStyle::LINE_MITER_JOIN,
                LineJoin::Round => OH_Drawing_PenLineJoinStyle::LINE_ROUND_JOIN,
                LineJoin::Bevel => OH_Drawing_PenLineJoinStyle::LINE_BEVEL_JOIN,
            },
        );
        OH_Drawing_PenSetMiterLimit(pen, style.miter_limit as f32);
        let mut runs: Vec<f32> = style.dash.iter().map(|v| *v as f32).collect();
        // `OH_Drawing` wants an even count; an odd pattern runs twice to become even, as on
        // the other backends.
        if runs.len() % 2 == 1 {
            runs.extend_from_within(..);
        }
        if runs.is_empty() {
            return None;
        }
        let dash = Owned::new(
            OH_Drawing_CreateDashPathEffect(
                runs.as_mut_ptr(),
                runs.len() as i32,
                style.dash_phase as f32,
            ),
            OH_Drawing_PathEffectDestroy,
        )?;
        OH_Drawing_PenSetPathEffect(pen, dash.ptr);
        Some(dash)
    }
}

/// One thing done to a finished layer before it is drawn.
enum Effect<'a> {
    Recolor(&'a ColorMatrix),
    /// Every pixel in this color by its own alpha: a silhouette, which blurred is a shadow.
    Tint(u32),
    /// A Gaussian of this standard deviation, in the coordinates the layer is opened in.
    Blur(f32),
}

/// The brush a layer is drawn back with, and the filters it refers to, which go after it.
struct LayerBrush {
    brush: Rc<Owned<OH_Drawing_Brush>>,
    _filter: Option<Rc<Owned<OH_Drawing_Filter>>>,
    _images: Vec<Rc<Owned<OH_Drawing_ImageFilter>>>,
    _colors: Vec<Rc<Owned<OH_Drawing_ColorFilter>>>,
}

impl LayerBrush {
    /// `effects` in the order they apply, then `opacity`, then `mode`.
    ///
    /// All of them are image filters, the color changes too: a color filter set on the brush
    /// itself would see the layer after the brush's alpha, and a matrix that reads or adds alpha
    /// would come out different.
    fn new(effects: &[Effect], opacity: f32, mode: OH_Drawing_BlendMode) -> Option<LayerBrush> {
        let (mut images, mut colors) = (Vec::new(), Vec::new());
        // SAFETY: every object is fresh, live for the calls that chain it to the next, and owned
        // by the result from then on; the matrix outlives the constructor that copies it.
        unsafe {
            let brush = Owned::new(OH_Drawing_BrushCreate(), OH_Drawing_BrushDestroy)?;
            OH_Drawing_BrushSetAlpha(brush.ptr, (opacity.clamp(0.0, 1.0) * 255.0).round() as u8);
            OH_Drawing_BrushSetBlendMode(brush.ptr, mode);
            let mut last: *mut OH_Drawing_ImageFilter = ptr::null_mut();
            for effect in effects {
                let recolor = match effect {
                    Effect::Blur(sigma) => {
                        // Beyond the layer is nothing, not its edge pixels stretched.
                        let clear = OH_Drawing_TileMode::DECAL;
                        let blur = Owned::new(
                            OH_Drawing_ImageFilterCreateBlur(*sigma, *sigma, clear, last),
                            OH_Drawing_ImageFilterDestroy,
                        )?;
                        last = blur.ptr;
                        images.push(blur);
                        continue;
                    }
                    Effect::Recolor(m) => {
                        let m = m.0.map(|v| v as f32);
                        OH_Drawing_ColorFilterCreateMatrix(m.as_ptr())
                    }
                    Effect::Tint(color) => OH_Drawing_ColorFilterCreateBlendMode(
                        *color,
                        OH_Drawing_BlendMode::BLEND_MODE_SRC_IN,
                    ),
                };
                let recolor = Owned::new(recolor, OH_Drawing_ColorFilterDestroy)?;
                let image = Owned::new(
                    OH_Drawing_ImageFilterCreateFromColorFilter(recolor.ptr, last),
                    OH_Drawing_ImageFilterDestroy,
                )?;
                last = image.ptr;
                colors.push(recolor);
                images.push(image);
            }
            let mut filter = None;
            if !last.is_null() {
                let holder = Owned::new(OH_Drawing_FilterCreate(), OH_Drawing_FilterDestroy)?;
                OH_Drawing_FilterSetImageFilter(holder.ptr, last);
                OH_Drawing_BrushSetFilter(brush.ptr, holder.ptr);
                filter = Some(holder);
            }
            Some(LayerBrush {
                brush,
                _filter: filter,
                _images: images,
                _colors: colors,
            })
        }
    }

    /// Open the layer this brush draws back; the matching restore does it. `bounds` is where
    /// anything can be drawn in it, `None` for all of the clip.
    unsafe fn open(&self, cv: *mut OH_Drawing_Canvas, bounds: Option<[f32; 4]>) {
        // SAFETY: a live canvas and brush; a null rectangle is the clip's.
        unsafe {
            match bounds {
                Some(r) => with_rect(r, |r| OH_Drawing_CanvasSaveLayer(cv, r, self.brush.ptr)),
                None => OH_Drawing_CanvasSaveLayer(cv, ptr::null_mut(), self.brush.ptr),
            }
        }
    }
}

type Matrix = Rc<Owned<OH_Drawing_Matrix>>;

fn matrix(m: &Affine) -> Option<Matrix> {
    // SAFETY: a fresh matrix, owned by the result.
    unsafe {
        let out = Owned::new(OH_Drawing_MatrixCreate(), OH_Drawing_MatrixDestroy)?;
        OH_Drawing_MatrixSetMatrix(
            out.ptr,
            m.a as f32,
            m.c as f32,
            m.tx as f32,
            m.b as f32,
            m.d as f32,
            m.ty as f32,
            0.0,
            0.0,
            1.0,
        );
        Some(out)
    }
}

/// What casts a mark's shadow, and how far away, in the mark's own coordinates.
struct Cast {
    dx: f32,
    dy: f32,
    by: CastBy,
}

enum CastBy {
    /// The same shape in the shadow's color, through a mask filter: a true Gaussian over the
    /// shape's coverage, so a stroke's shadow is the stroke's and text's is its glyphs'.
    Shape(Rc<Tool>),
    /// The mark itself in a layer that is tinted and blurred: the shadow of a picture or a
    /// gradient with transparency, whose silhouette is its pixels. The layer covers the
    /// rectangle, which reaches three standard deviations past the mark, where a Gaussian has
    /// faded out.
    Pixels(LayerBrush, [f32; 4]),
}

/// A shape or a line of text.
struct Mark {
    geo: Geo,
    tool: Rc<Tool>,
    /// The tool's shader is fitted to the shape, so it moves with each copy of a stamp.
    fitted: bool,
    cast: Option<Cast>,
    /// Where a stamp puts its copies; `None` draws the mark once, where it is.
    places: Option<Vec<(f32, f32)>>,
}

impl Mark {
    unsafe fn draw(&self, cv: *mut OH_Drawing_Canvas) {
        // SAFETY: a live canvas, and objects alive as long as `self`.
        unsafe {
            let home = [(0.0, 0.0)];
            let places = self.places.as_deref().unwrap_or(&home);
            let Some(cast) = &self.cast else {
                self.tool.with(cv, || {
                    for &(x, y) in places {
                        self.copy(cv, x, y);
                    }
                });
                return;
            };
            // Each copy after its own shadow, as if it were drawn alone.
            for &(x, y) in places {
                match &cast.by {
                    CastBy::Shape(tool) => {
                        tool.with(cv, || self.geo.draw(cv, x + cast.dx, y + cast.dy));
                    }
                    CastBy::Pixels(brush, [x0, y0, x1, y1]) => {
                        brush.open(cv, Some([x0 + x, y0 + y, x1 + x, y1 + y]));
                        self.tool
                            .with(cv, || self.copy(cv, x + cast.dx, y + cast.dy));
                        OH_Drawing_CanvasRestore(cv);
                    }
                }
                self.tool.with(cv, || self.copy(cv, x, y));
            }
        }
    }

    unsafe fn copy(&self, cv: *mut OH_Drawing_Canvas, x: f32, y: f32) {
        // SAFETY: as `draw`.
        unsafe {
            if self.fitted && (x != 0.0 || y != 0.0) {
                OH_Drawing_CanvasSave(cv);
                OH_Drawing_CanvasTranslate(cv, x, y);
                self.geo.draw(cv, 0.0, 0.0);
                OH_Drawing_CanvasRestore(cv);
            } else {
                self.geo.draw(cv, x, y);
            }
        }
    }
}

/// An image, or a region of one.
struct Picture {
    id: u64,
    /// In the bitmap's pixels.
    from: [f32; 4],
    to: [f32; 4],
    cast: Option<Cast>,
    /// Opacity and the blend mode: a pixel map is drawn without a brush, so a brush on a layer
    /// is the only way to compose it below full strength or in another mode.
    layer: Option<LayerBrush>,
}

impl Picture {
    unsafe fn draw(&self, cv: *mut OH_Drawing_Canvas) {
        // A canvas re-records on every tracked read, so an app can let go of a bitmap between
        // the record and this paint. It draws nothing then, rather than a placeholder.
        let pm = crate::images::bitmap(self.id);
        if pm.is_null() {
            return;
        }
        // SAFETY: a live canvas and pixelmap; its drawing view is dissolved here.
        unsafe {
            let map = OH_Drawing_PixelMapGetFromOhPixelMapNative(pm);
            if map.is_null() {
                return;
            }
            if let Some(cast) = &self.cast {
                OH_Drawing_CanvasSave(cv);
                match &cast.by {
                    CastBy::Shape(tool) => {
                        tool.with(cv, || Geo::Rect(self.to).draw(cv, cast.dx, cast.dy));
                    }
                    CastBy::Pixels(brush, bounds) => {
                        brush.open(cv, Some(*bounds));
                        OH_Drawing_CanvasTranslate(cv, cast.dx, cast.dy);
                        draw_pixel_map(cv, map, self.from, self.to);
                        OH_Drawing_CanvasRestore(cv);
                    }
                }
                OH_Drawing_CanvasRestore(cv);
            }
            if let Some(layer) = &self.layer {
                layer.open(cv, Some(self.to));
            }
            draw_pixel_map(cv, map, self.from, self.to);
            if self.layer.is_some() {
                OH_Drawing_CanvasRestore(cv);
            }
            OH_Drawing_PixelMapDissolve(map);
        }
    }
}

/// Draw a pixel map region into `to` with nothing attached to the canvas.
unsafe fn draw_pixel_map(
    cv: *mut OH_Drawing_Canvas,
    map: *mut OH_Drawing_PixelMap,
    from: [f32; 4],
    to: [f32; 4],
) {
    // SAFETY: a live canvas and pixel map; the scratch objects die here.
    unsafe {
        with_rect(to, |to| {
            // A fully transparent rect first. A recording whose only content is pixel map draws
            // renders nothing; the clear fill gives the recording content without changing a
            // pixel.
            let clear = OH_Drawing_BrushCreate();
            OH_Drawing_BrushSetColor(clear, 0x0000_0000);
            OH_Drawing_CanvasAttachBrush(cv, clear);
            OH_Drawing_CanvasDrawRect(cv, to);
            OH_Drawing_CanvasDetachBrush(cv);
            OH_Drawing_BrushDestroy(clear);
            let smooth = OH_Drawing_SamplingOptionsCreate(
                OH_Drawing_FilterMode::FILTER_MODE_LINEAR,
                OH_Drawing_MipmapMode::MIPMAP_MODE_NONE,
            );
            with_rect(from, |from| {
                OH_Drawing_CanvasDrawPixelMapRect(cv, map, from, to, smooth);
            });
            OH_Drawing_SamplingOptionsDestroy(smooth);
        });
    }
}

/// A bitmap in the form a repeating shader takes, made the first time it is tiled.
struct TileSource {
    image: Rc<Owned<OH_Drawing_Image>>,
    /// The image may share its pixels.
    _bitmap: Rc<Owned<OH_Drawing_Bitmap>>,
    size: (u32, u32),
}

/// The tile source of bitmap `id`. The pixelmap is drawn into a bitmap of the same size, which
/// takes any pixel format the image kit decodes to.
fn tile_source(id: u64) -> Option<Rc<TileSource>> {
    if let Some(source) = TILES.with(|t| t.borrow().get(&id).cloned()) {
        return Some(source);
    }
    let pm = crate::images::bitmap(id);
    if pm.is_null() {
        return None;
    }
    let (w, h, _) = crate::images::info(pm);
    if w == 0 || h == 0 {
        return None;
    }
    // SAFETY: fresh objects, owned or destroyed here; the canvas is gone before the image reads
    // the bitmap it drew into.
    let source = unsafe {
        let bitmap = Owned::new(OH_Drawing_BitmapCreate(), OH_Drawing_BitmapDestroy)?;
        let format = OH_Drawing_BitmapFormat {
            colorFormat: OH_Drawing_ColorFormat::COLOR_FORMAT_BGRA_8888,
            alphaFormat: OH_Drawing_AlphaFormat::ALPHA_FORMAT_PREMUL,
        };
        OH_Drawing_BitmapBuild(bitmap.ptr, w, h, &raw const format);
        let cv = Owned::new(OH_Drawing_CanvasCreate(), OH_Drawing_CanvasDestroy)?;
        OH_Drawing_CanvasBind(cv.ptr, bitmap.ptr);
        OH_Drawing_CanvasClear(cv.ptr, 0);
        let map = OH_Drawing_PixelMapGetFromOhPixelMapNative(pm);
        if map.is_null() {
            return None;
        }
        let whole = [0.0, 0.0, w as f32, h as f32];
        draw_pixel_map(cv.ptr, map, whole, whole);
        OH_Drawing_PixelMapDissolve(map);
        drop(cv);
        let image = Owned::new(OH_Drawing_ImageCreate(), OH_Drawing_ImageDestroy)?;
        if !OH_Drawing_ImageBuildFromBitmap(image.ptr, bitmap.ptr) {
            return None;
        }
        Rc::new(TileSource {
            image,
            _bitmap: bitmap,
            size: (w, h),
        })
    };
    TILES.with(|t| t.borrow_mut().insert(id, source.clone()));
    Some(source)
}

/// Bitmap `id` is gone: so is what was made from it.
pub(crate) fn forget_image(id: u64) {
    TILES.with(|t| t.borrow_mut().remove(&id));
}

/// The shader that repeats bitmap `t.image` at the size and place `t` asks for.
fn tile_shader(t: &ImageTile) -> Option<Shader> {
    let source = tile_source(t.image.0)?;
    let local = matrix(&Affine {
        a: t.tile.width / f64::from(source.size.0),
        d: t.tile.height / f64::from(source.size.1),
        tx: t.rect.origin.x,
        ty: t.rect.origin.y,
        ..Affine::IDENTITY
    })?;
    // SAFETY: live objects; the shader keeps what it needs of them.
    unsafe {
        let smooth = Owned::new(
            OH_Drawing_SamplingOptionsCreate(
                OH_Drawing_FilterMode::FILTER_MODE_LINEAR,
                OH_Drawing_MipmapMode::MIPMAP_MODE_NONE,
            ),
            OH_Drawing_SamplingOptionsDestroy,
        )?;
        let repeat = OH_Drawing_TileMode::REPEAT;
        Owned::new(
            OH_Drawing_ShaderEffectCreateImageShader(
                source.image.ptr,
                repeat,
                repeat,
                smooth.ptr,
                local.ptr,
            ),
            OH_Drawing_ShaderEffectDestroy,
        )
    }
}

/// A layer, from its record to the restore that ends it.
struct Layer {
    /// Draws the finished layer. For a mask, into `mask`'s layer.
    brush: LayerBrush,
    /// Set for a mask. A layer of its own, over all of the clip, so that what is outside the
    /// picture the filters leave is cleared too.
    mask: Option<LayerBrush>,
    /// The layer's shadow: its content once more, filtered the same and then into a silhouette.
    cast: Option<(LayerBrush, f32, f32)>,
    /// Out of the current transform and into it again. A blur and a shadow's offset are measured
    /// on the canvas, so a layer with either is opened in the canvas's own coordinates.
    base: Option<(Matrix, Matrix)>,
    /// Where in the list the restore is.
    end: usize,
}

impl Layer {
    /// The layer `style` describes, under the state `gs`.
    fn new(style: &LayerStyle, gs: &State) -> Option<Layer> {
        let sigma = (style.blur / 2.0) as f32;
        let opacity = style.opacity.clamp(0.0, 1.0) as f32;
        let effects = || {
            let mut out = Vec::new();
            out.extend(style.colors.as_ref().map(Effect::Recolor));
            if sigma.is_finite() && sigma > 0.0 {
                out.push(Effect::Blur(sigma));
            }
            out
        };
        let shadow = gs.shadow.filter(|_| !style.mask);
        let base = if sigma > 0.0 || shadow.is_some() {
            paint::inverse(gs.m.as_array())
                .and_then(|out| Some((matrix(&Affine::from_array(out))?, matrix(&gs.m)?)))
        } else {
            None
        };
        let mode = blend_mode(gs.blend);
        let normal = OH_Drawing_BlendMode::BLEND_MODE_SRC_OVER;
        Some(Layer {
            brush: LayerBrush::new(&effects(), opacity, if style.mask { normal } else { mode })?,
            mask: if style.mask {
                Some(LayerBrush::new(
                    &[],
                    1.0,
                    OH_Drawing_BlendMode::BLEND_MODE_DST_IN,
                )?)
            } else {
                None
            },
            cast: match shadow {
                Some(s) => {
                    let mut effects = effects();
                    effects.push(Effect::Tint(s.color));
                    if s.blur > 0.0 {
                        effects.push(Effect::Blur(s.blur / 2.0));
                    }
                    Some((LayerBrush::new(&effects, opacity, mode)?, s.dx, s.dy))
                }
                None => None,
            },
            base,
            end: usize::MAX,
        })
    }

    /// Draw the layer, whose content is `steps[from..self.end]`.
    unsafe fn draw(&self, cv: *mut OH_Drawing_Canvas, steps: &[Step], from: usize) {
        // SAFETY: a live canvas, and objects alive as long as `self`; every save opened here is
        // restored here, and [`compile`] balances those of the content.
        unsafe {
            let once = |brush: &LayerBrush, dx: f32, dy: f32| {
                OH_Drawing_CanvasSave(cv);
                if let Some((out, _)) = &self.base {
                    OH_Drawing_CanvasConcatMatrix(cv, out.ptr);
                    OH_Drawing_CanvasTranslate(cv, dx, dy);
                }
                if let Some(mask) = &self.mask {
                    mask.open(cv, None);
                }
                brush.open(cv, None);
                if let Some((_, back)) = &self.base {
                    OH_Drawing_CanvasConcatMatrix(cv, back.ptr);
                }
                run(cv, steps, from, self.end);
                OH_Drawing_CanvasRestore(cv);
                if self.mask.is_some() {
                    OH_Drawing_CanvasRestore(cv);
                }
                OH_Drawing_CanvasRestore(cv);
            };
            if let Some((brush, dx, dy)) = &self.cast {
                once(brush, *dx, *dy);
            }
            once(&self.brush, 0.0, 0.0);
        }
    }
}

/// One operation of a drawing, worked out when the drawing arrives rather than on every paint:
/// paths and shaders built, colors, fonts and the graphics state resolved.
enum Step {
    Mark(Box<Mark>),
    Picture(Box<Picture>),
    Save,
    Restore,
    Concat(Matrix),
    Clip(Geo),
    Layer(Box<Layer>),
}

/// A canvas's drawing, ready to paint.
#[derive(Default)]
struct Drawing {
    steps: Vec<Step>,
    /// Whether it combines with what the canvas already holds, outside any layer.
    blends: bool,
}

/// A shadow in points, its color resolved.
#[derive(Clone, Copy)]
struct CastShadow {
    dx: f32,
    dy: f32,
    blur: f32,
    color: u32,
}

/// The graphics state Day scopes with save and restore that `OH_Drawing` keeps on the pen and
/// brush, not in the canvas: the shadow and the blend mode. The transform is tracked beside them
/// because a shadow is not transformed and has to be worked back through it.
#[derive(Clone, Copy)]
struct State {
    shadow: Option<CastShadow>,
    blend: BlendMode,
    m: Affine,
}

/// Works a display list out into a [`Drawing`].
struct Compiler {
    gs: State,
    saved: Vec<State>,
    /// The last few pens and brushes made, the newest last: a drawing uses few, and usually the
    /// one it has just used.
    tools: Vec<(ToolKey, Rc<Tool>)>,
}

impl Compiler {
    /// The tool for `key`, shared unless a shader makes it one shape's own.
    fn tool(&mut self, key: ToolKey, shader: Option<Shader>) -> Option<Rc<Tool>> {
        const KEPT: usize = 8;
        if shader.is_some() {
            return Tool::new(&key, shader);
        }
        if let Some((_, tool)) = self.tools.iter().rev().find(|(k, _)| *k == key) {
            return Some(tool.clone());
        }
        let tool = Tool::new(&key, None)?;
        if self.tools.len() == KEPT {
            self.tools.remove(0);
        }
        self.tools.push((key, tool.clone()));
        Some(tool)
    }

    /// The offset of the current shadow and its blur's standard deviation in the current
    /// coordinates, which the transform scales back to what was asked for in points. `None`
    /// without a shadow, and when the transform has collapsed and nothing is visible.
    fn shadow(&self) -> Option<(CastShadow, f32)> {
        let s = self.gs.shadow?;
        let (dx, dy) = paint::unmap(self.gs.m.as_array(), s.dx, s.dy)?;
        let sigma = s.blur / 2.0 / paint::radius_scale(self.gs.m.as_array());
        let sigma = if sigma.is_finite() { sigma } else { 0.0 };
        Some((CastShadow { dx, dy, ..s }, sigma))
    }

    /// The shadow of a shape drawn in `color`, filled or stroked: it takes the strength of what
    /// casts it, so a half-transparent fill casts half a shadow.
    fn shape_cast(&mut self, opacity: f32, stroke: Option<&StrokeStyle>) -> Option<Cast> {
        let (s, sigma) = self.shadow()?;
        let key = ToolKey {
            color: paint::scale_alpha(s.color, opacity),
            blend: self.gs.blend,
            stroke: stroke.cloned(),
            sigma,
        };
        Some(Cast {
            dx: s.dx,
            dy: s.dy,
            by: CastBy::Shape(self.tool(key, None)?),
        })
    }

    /// The shadow of what is painted within `to`: the rectangle's when that is opaque all over,
    /// its pixels' when it is not.
    fn picture_cast(&mut self, to: [f32; 4], opacity: f32, opaque: bool) -> Option<Cast> {
        if opaque {
            return self.shape_cast(opacity, None);
        }
        let (s, sigma) = self.shadow()?;
        let tint = Effect::Tint(paint::scale_alpha(s.color, opacity));
        let mode = blend_mode(self.gs.blend);
        let brush = if sigma > 0.0 {
            LayerBrush::new(&[tint, Effect::Blur(sigma)], 1.0, mode)
        } else {
            LayerBrush::new(&[tint], 1.0, mode)
        }?;
        let pad = sigma * 3.0 + 1.0;
        let bounds = [
            to[0] + s.dx - pad,
            to[1] + s.dy - pad,
            to[2] + s.dx + pad,
            to[3] + s.dy + pad,
        ];
        Some(Cast {
            dx: s.dx,
            dy: s.dy,
            by: CastBy::Pixels(brush, bounds),
        })
    }

    fn shape(
        &mut self,
        shape: &Shape,
        paint: &Paint,
        stroke: Option<&StrokeStyle>,
        at: Option<&[Point]>,
    ) -> Option<Step> {
        let geo = Geo::of(shape, stroke.is_some())?;
        let shader = gradient(paint, shape);
        let color = match paint {
            Paint::Solid(c) => argb(c.resolved()),
            // A shader is modulated by the color's alpha.
            _ if shader.is_some() => 0xFFFF_FFFF,
            // A ramp with nothing to run between is its last color.
            _ => stops_of(paint)
                .and_then(<[_]>::last)
                .map_or(0, |(_, c)| argb(c.resolved())),
        };
        let see_through = shader.is_some()
            && stops_of(paint).is_some_and(|stops| stops.iter().any(|(_, c)| c.resolved().a < 1.0));
        let cast = if see_through {
            // As far as the stroke's corners can reach; the layer is only bounded by this.
            let reach = stroke.map_or(0.0, |s| s.width / 2.0 * s.miter_limit.max(1.5)) as f32;
            let [x0, y0, x1, y1] = edges(&shape.bounds());
            self.picture_cast([x0 - reach, y0 - reach, x1 + reach, y1 + reach], 1.0, false)
        } else {
            self.shape_cast(alpha_of(color), stroke)
        };
        Some(Step::Mark(Box::new(Mark {
            geo,
            fitted: shader.is_some(),
            cast,
            tool: self.tool(
                ToolKey {
                    color,
                    blend: self.gs.blend,
                    stroke: stroke.cloned(),
                    sigma: 0.0,
                },
                shader,
            )?,
            places: at.map(|at| at.iter().map(|p| (p.x as f32, p.y as f32)).collect()),
        })))
    }

    fn text(&mut self, geo: Geo, color: u32) -> Option<Step> {
        Some(Step::Mark(Box::new(Mark {
            geo,
            fitted: false,
            cast: self.shape_cast(alpha_of(color), None),
            tool: self.tool(
                ToolKey {
                    color,
                    blend: self.gs.blend,
                    stroke: None,
                    sigma: 0.0,
                },
                None,
            )?,
            places: None,
        })))
    }

    fn picture(&mut self, id: u64, rect: Rect, region: Option<Rect>, opacity: f32) -> Option<Step> {
        let (w, h, opaque) = bitmap_info(id)?;
        let whole = Rect::new(0.0, 0.0, f64::from(w), f64::from(h));
        // `DrawPixelMapRect` takes the source in the bitmap's pixels, the space the op names it
        // in; a region past the bitmap's edge is cut with its mapping into the rectangle kept.
        let (from, to) = match region {
            None => (whole, rect),
            Some(region) => day_spec::clamp_image_source(region, rect, whole.size)?,
        };
        if to.size.width <= 0.0 || to.size.height <= 0.0 {
            return None;
        }
        let to = edges(&to);
        Some(Step::Picture(Box::new(Picture {
            id,
            from: edges(&from),
            to,
            cast: self.picture_cast(to, opacity, opaque),
            layer: if opacity < 0.999 || self.gs.blend != BlendMode::Normal {
                Some(LayerBrush::new(&[], opacity, blend_mode(self.gs.blend))?)
            } else {
                None
            },
        })))
    }

    fn tile(&mut self, t: &ImageTile) -> Option<Step> {
        let (_, _, opaque) = bitmap_info(t.image.0)?;
        let to = edges(&t.rect);
        let cast = self.picture_cast(to, 1.0, opaque);
        let key = ToolKey {
            color: 0xFFFF_FFFF,
            blend: self.gs.blend,
            stroke: None,
            sigma: 0.0,
        };
        Some(Step::Mark(Box::new(Mark {
            geo: Geo::Rect(to),
            // Without its shader the brush would paint the rectangle white.
            tool: self.tool(key, Some(tile_shader(t)?))?,
            fitted: true,
            cast,
            places: None,
        })))
    }

    fn step(&mut self, op: &DrawOp) -> Option<Step> {
        match op {
            DrawOp::Fill(shape, paint) => self.shape(shape, paint, None, None),
            DrawOp::Stroke(shape, paint, style) => self.shape(shape, paint, Some(style), None),
            DrawOp::Stamp(st) if st.at.is_empty() => None,
            DrawOp::Stamp(st) => self.shape(&st.shape, &st.paint, st.stroke.as_ref(), Some(&st.at)),
            DrawOp::Text {
                text,
                at,
                size,
                color,
                anchor,
                font,
            } => {
                let geo = line_of_text(text, *at, *size as f32, *anchor, font)?;
                self.text(geo, argb(*color))
            }
            DrawOp::Image {
                image,
                rect,
                opacity,
                source,
            } => self.picture(image.0, *rect, *source, opacity.clamp(0.0, 1.0) as f32),
            DrawOp::Tile(tile) => self.tile(tile),
            DrawOp::Clip(shape) => Some(Step::Clip(match shape.as_clip().as_ref() {
                shape @ (Shape::Rect(_) | Shape::RoundedRect(..)) => Geo::of(shape, false)?,
                shape => Geo::Path(native_path(shape)?),
            })),
            DrawOp::Shadow(s) => {
                self.gs.shadow = s.and_then(|s| {
                    let color = argb(s.color.resolved());
                    (color >> 24 != 0).then_some(CastShadow {
                        dx: s.dx as f32,
                        dy: s.dy as f32,
                        blur: (s.blur as f32).max(0.0),
                        color,
                    })
                });
                None
            }
            DrawOp::Blend(mode) => {
                self.gs.blend = *mode;
                None
            }
            DrawOp::Concat(m) => {
                self.gs.m = m.then(self.gs.m);
                Some(Step::Concat(matrix(m)?))
            }
            DrawOp::Save => {
                self.saved.push(self.gs);
                Some(Step::Save)
            }
            DrawOp::Layer(style) => {
                let layer = Layer::new(style, &self.gs);
                self.saved.push(self.gs);
                self.gs.shadow = None;
                self.gs.blend = BlendMode::Normal;
                // Something has to match the restore even when the platform refuses the layer.
                Some(layer.map_or(Step::Save, |layer| Step::Layer(Box::new(layer))))
            }
            DrawOp::Restore => {
                self.gs = self.saved.pop()?;
                Some(Step::Restore)
            }
        }
    }
}

/// A decoded bitmap's size in pixels and whether every one of them is opaque; `None` once the app
/// has let go of it.
fn bitmap_info(id: u64) -> Option<(u32, u32, bool)> {
    let pm = crate::images::bitmap(id);
    if pm.is_null() {
        return None;
    }
    let (w, h, alpha) = crate::images::info(pm);
    let opaque = alpha == PIXELMAP_ALPHA_TYPE::PIXELMAP_ALPHA_TYPE_OPAQUE.0 as i32;
    (w > 0 && h > 0).then_some((w, h, opaque))
}

/// Work a display list out for painting.
fn compile(ops: &[DrawOp]) -> Drawing {
    let mut compiler = Compiler {
        gs: State {
            shadow: None,
            blend: BlendMode::Normal,
            m: Affine::IDENTITY,
        },
        saved: Vec::new(),
        tools: Vec::new(),
    };
    let mut steps: Vec<Step> = Vec::with_capacity(ops.len());
    // Where each open save or layer began. What the drawing left open ends with it, so that
    // every layer has an end.
    let mut open: Vec<usize> = Vec::new();
    let (mut blends, mut layers) = (false, 0usize);
    let end = |steps: &mut Vec<Step>, layers: &mut usize, from: usize| {
        let here = steps.len();
        if let Some(Step::Layer(layer)) = steps.get_mut(from) {
            layer.end = here;
            *layers -= 1;
        }
        steps.push(Step::Restore);
    };
    for op in ops {
        let Some(step) = compiler.step(op) else {
            continue;
        };
        match &step {
            Step::Mark(_) | Step::Picture(_) => {
                blends |= layers == 0 && compiler.gs.blend != BlendMode::Normal;
            }
            Step::Layer(layer) => {
                let outer = compiler.saved.last().map_or(BlendMode::Normal, |s| s.blend);
                blends |= layers == 0 && (layer.mask.is_some() || outer != BlendMode::Normal);
                layers += 1;
                open.push(steps.len());
            }
            Step::Save => open.push(steps.len()),
            Step::Restore => {
                if let Some(from) = open.pop() {
                    end(&mut steps, &mut layers, from);
                }
                continue;
            }
            Step::Concat(_) | Step::Clip(_) => {}
        }
        steps.push(step);
    }
    while let Some(from) = open.pop() {
        end(&mut steps, &mut layers, from);
    }
    Drawing { steps, blends }
}

/// Paint `steps[from..to]`.
unsafe fn run(cv: *mut OH_Drawing_Canvas, steps: &[Step], from: usize, to: usize) {
    let mut i = from;
    while i < to {
        // SAFETY: a live canvas, and objects the steps own; saves and restores are balanced.
        unsafe {
            match &steps[i] {
                Step::Mark(mark) => mark.draw(cv),
                Step::Picture(picture) => picture.draw(cv),
                Step::Save => OH_Drawing_CanvasSave(cv),
                Step::Restore => OH_Drawing_CanvasRestore(cv),
                Step::Concat(m) => OH_Drawing_CanvasConcatMatrix(cv, m.ptr),
                Step::Clip(geo) => geo.clip(cv),
                Step::Layer(layer) => {
                    layer.draw(cv, steps, i + 1);
                    // Past the restore too, which the layer has done.
                    i = layer.end;
                }
            }
        }
        i += 1;
    }
}

/// Paint `drawing` onto `cv` at `px_per_vp` pixels per day point: the node's density on screen,
/// the export scale for [`render_bitmap`]. The one painter both share. `size` is the canvas in
/// points; nothing is drawn past it.
unsafe fn paint_on(
    drawing: &Drawing,
    cv: *mut OH_Drawing_Canvas,
    px_per_vp: f32,
    size: (f32, f32),
) {
    // SAFETY: the canvas is the caller's (ArkUI's draw callback, or an export's bitmap) for the
    // call, and what is saved here is restored here.
    unsafe {
        OH_Drawing_CanvasSave(cv);
        OH_Drawing_CanvasScale(cv, px_per_vp, px_per_vp);
        if size.0 > 0.0 && size.1 > 0.0 {
            Geo::Rect([0.0, 0.0, size.0, size.1]).clip(cv);
        }
        // A canvas is its own compositing group (docs/canvas.md "Blend modes"): a blend mode
        // combines with what this canvas has drawn, never with the views behind it, and Erase
        // leaves a hole those views show through. The node's drawing is recorded and replayed
        // into whatever surface its ancestors share, so a drawing that blends goes into a layer
        // of its own, transparent to start with and composited normally when it ends. One that
        // does not pays nothing.
        let group = drawing
            .blends
            .then(|| LayerBrush::new(&[], 1.0, OH_Drawing_BlendMode::BLEND_MODE_SRC_OVER))
            .flatten();
        if let Some(group) = &group {
            group.open(cv, None);
        }
        run(cv, &drawing.steps, 0, drawing.steps.len());
        if group.is_some() {
            OH_Drawing_CanvasRestore(cv);
        }
        OH_Drawing_CanvasRestore(cv);
    }
}

/// A line of text, placed by its anchor.
fn line_of_text(
    text: &str,
    at: Point,
    size: f32,
    anchor: TextAnchor,
    font: &CanvasFont,
) -> Option<Geo> {
    if text.is_empty() || !(size > 0.0 && size.is_finite()) {
        return None;
    }
    // The cache's font: resolved once, whatever draws with it.
    let font = fonts::font(
        size,
        &FontReq {
            weight: i32::from(font.css_weight()),
            italic: font.italic,
            family: font.family_str().to_owned(),
        },
    );
    let string = node::cstr(text);
    // SAFETY: a live font and a NUL-terminated string that outlives the call, which copies both.
    let blob = unsafe {
        Owned::new(
            OH_Drawing_TextBlobCreateFromString(
                string.as_ptr(),
                font,
                OH_Drawing_TextEncoding::TEXT_ENCODING_UTF8,
            ),
            OH_Drawing_TextBlobDestroy,
        )
    }?;
    // DrawTextBlob takes the BASELINE; the anchor positions the line box from the font metrics
    // (Skia-style: ascent negative, descent positive), the same formula as TextAnchor::offset
    // and the Android canvas backend, so glyphs land in the same place on every platform.
    let m = fonts::metrics(font);
    let (x, y) = (at.x as f32, at.y as f32);
    let x = match anchor.h {
        TextAlign::Leading | TextAlign::Justified => x,
        TextAlign::Center => x - fonts::text_width(font, text, size) / 2.0,
        TextAlign::Trailing => x - fonts::text_width(font, text, size),
    };
    let y = match anchor.v {
        TextVAlign::Top => y - m.ascent,
        TextVAlign::Middle => y - f32::midpoint(m.ascent, m.descent),
        TextVAlign::Baseline => y,
        TextVAlign::Bottom => y - m.descent,
    };
    Some(Geo::Text(blob, x, y))
}
