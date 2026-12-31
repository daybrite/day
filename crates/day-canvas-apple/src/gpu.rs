// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

//! The GPU painter: a display list drawn through SwiftUI's `GraphicsContext`, which records it
//! for the GPU where Core Graphics fills every shape on the CPU (docs/canvas.md "How Apple
//! platforms draw"). `swift/DayCanvasGpu.swift` is the other half: it hosts the SwiftUI view and
//! has one small function for each step a painter takes. `day build` compiles it into the app;
//! where it is missing, [`Host::new`] answers `None` and Core Graphics draws.

use core::ffi::c_void;
use std::{
    borrow::Cow, cell::Cell, cell::RefCell, rc::Rc, sync::OnceLock, time::Duration, time::Instant,
};

use day_spec::{
    BitmapId, BlendMode, CanvasRenderer, DrawOp, LayerStyle, Paint, PathSeg, Rect, Shape, Size,
    StrokeStyle,
};
use objc2::{msg_send, rc::Allocated, rc::Retained, runtime::AnyClass, runtime::AnyObject};
use objc2_core_foundation::CFRetained;
use objc2_core_graphics::{CGContext, CGImage};

use crate::{Recent, Source, Target, layer_len, paint, srgb, text};

/// Drawings this large go to the GPU at once: Core Graphics needs about 10 ms for a thousand
/// shapes on an iPhone 13 mini, most of a frame.
const MANY: usize = 1000;
/// Replays in a row, each within [`SOON`] of the last, that make a drawing an animated one. A
/// canvas replays two or three times while its first layout settles.
const ANIMATED: u32 = 4;
/// Long enough for the drawings that need the GPU most: Core Graphics takes 220 ms for 200 cards
/// with shadows on an iPad mini 4.
const SOON: Duration = Duration::from_millis(500);
/// An animated drawing whose shapes would fill no more square points than this, if each covered
/// the whole canvas, stays on Core Graphics. A hosted view costs the main thread 0.5 ms a frame on
/// an iPad mini 4 whatever it draws, and a screen may hold dozens of gauges or sparklines.
const LIGHT: f64 = 40_000.0;
/// The longest side in pixels every GPU Day runs on accepts for a texture.
const LONGEST: f64 = 8192.0;

/// What the toolkit's view has to do after [`Canvas::replay`] or [`Canvas::resized`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Next {
    /// Ask to be redrawn; its draw method calls [`Canvas::paint`].
    Redraw,
    /// Nothing: the hosted view redraws itself in this same frame, or nothing has changed.
    Nothing,
    /// Let go of what it drew before, which the hosted view now covers.
    Clear,
}

/// The state behind one canvas view: its display list, and the hosted view that draws the list
/// on the GPU once there is one.
pub struct Canvas {
    renderer: CanvasRenderer,
    shared: Rc<Shared>,
    host: Option<Host>,
    streak: u32,
    last: Option<Instant>,
    heavy: bool,
}

/// What the hosted view reads when SwiftUI asks it to draw.
struct Shared {
    ops: RefCell<Rc<Vec<DrawOp>>>,
    source: &'static dyn Source,
}

impl Canvas {
    #[must_use]
    pub fn new(source: &'static dyn Source, renderer: CanvasRenderer) -> Self {
        Canvas {
            renderer: forced().unwrap_or(renderer),
            shared: Rc::new(Shared {
                ops: RefCell::default(),
                source,
            }),
            host: None,
            streak: 0,
            last: None,
            heavy: false,
        }
    }

    /// Take a new display list for `view`, whose canvas is `size` points at `density` pixels a
    /// point.
    pub fn replay(
        &mut self,
        view: &AnyObject,
        ops: Rc<Vec<DrawOp>>,
        size: Size,
        density: f64,
    ) -> Next {
        let now = Instant::now();
        let soon = self.last.is_some_and(|t| now - t < SOON);
        self.streak = if soon { self.streak + 1 } else { 0 };
        self.last = Some(now);
        self.heavy = weight(&ops) >= MANY;
        self.shared.ops.replace(ops);
        let hosted = self.host.is_some();
        match self.place(view, size, density) {
            Next::Nothing if hosted => {
                if let Some(host) = &self.host {
                    host.redraw();
                }
                Next::Nothing
            }
            Next::Nothing => Next::Redraw,
            next => next,
        }
    }

    /// Follow `view` to a new size. A drawing that does not depend on its size is recorded once,
    /// before its view has one, so this is as much the moment to choose a painter as a replay.
    pub fn resized(&mut self, view: &AnyObject, size: Size, density: f64) -> Next {
        self.place(view, size, density)
    }

    /// Choose the painter. This is where a canvas moves to the GPU, and it stays there: going
    /// back and forth would cost more than it saves.
    fn place(&mut self, view: &AnyObject, size: Size, density: f64) -> Next {
        if size.width <= 0.0 || size.height <= 0.0 {
            return Next::Nothing;
        }
        let fits = size.width.max(size.height) * density <= LONGEST;
        if self.host.is_some() {
            if fits {
                return Next::Nothing;
            }
            self.host = None;
            return Next::Redraw;
        }
        let wanted = match self.renderer {
            CanvasRenderer::Automatic => {
                self.heavy || self.streak >= ANIMATED && !light(&self.shared.ops.borrow(), size)
            }
            CanvasRenderer::Gpu => true,
            CanvasRenderer::Cpu => false,
        };
        if !(fits && wanted) {
            return Next::Nothing;
        }
        self.host = Host::new(view, &self.shared);
        log::debug!(
            "day-canvas-apple: canvas {}x{} {}",
            size.width,
            size.height,
            if self.host.is_some() {
                "moves to the GPU"
            } else {
                "stays on Core Graphics: the app has no GPU painter"
            }
        );
        if self.host.is_some() {
            Next::Clear
        } else {
            Next::Nothing
        }
    }

    /// Take a display list the view shows by itself, without drawing it.
    pub fn hold(&mut self, ops: Rc<Vec<DrawOp>>) {
        self.shared.ops.replace(ops);
        self.last = None;
        self.heavy = false;
    }

    /// Whether the hosted view draws this canvas, so that the view itself has nothing to draw.
    #[must_use]
    pub fn on_gpu(&self) -> bool {
        self.host.is_some()
    }

    /// Draw the list with Core Graphics, unless the hosted view does it.
    pub fn paint(&self, cg: &CGContext, target: Target) {
        if self.host.is_none() {
            let ops = self.shared.ops.borrow().clone();
            paint(cg, &ops, target, self.shared.source);
        }
    }
}

/// `DAY_CANVAS_GPU`: `always` and `never` choose for every canvas, for comparing the two.
fn forced() -> Option<CanvasRenderer> {
    static FORCED: OnceLock<Option<CanvasRenderer>> = OnceLock::new();
    *FORCED.get_or_init(|| match std::env::var("DAY_CANVAS_GPU").as_deref() {
        Ok("always") => Some(CanvasRenderer::Gpu),
        Ok("never") => Some(CanvasRenderer::Cpu),
        _ => None,
    })
}

/// Roughly how many shapes a list draws, counted no further than matters.
fn weight(ops: &[DrawOp]) -> usize {
    let mut n = 0;
    for op in ops {
        n += match op {
            DrawOp::Stamp(stamp) => stamp.at.len(),
            DrawOp::Fill(Shape::Path(p), _) | DrawOp::Stroke(Shape::Path(p), ..) => {
                1 + p.segs.len() / 16
            }
            _ => 1,
        };
        if n >= MANY {
            break;
        }
    }
    n
}

/// Whether Core Graphics draws this list sooner than a hosted view draws anything at all.
fn light(ops: &[DrawOp], size: Size) -> bool {
    weight(ops) as f64 * size.width * size.height <= LIGHT
}

/// The hosted SwiftUI view, a subview of the canvas's own.
struct Host {
    object: Retained<AnyObject>,
}

impl Host {
    fn new(view: &AnyObject, shared: &Rc<Shared>) -> Option<Self> {
        calls()?;
        let class = class()?;
        let canvas = Rc::as_ptr(shared).cast::<c_void>();
        let draw: extern "C" fn(*const c_void) = draw_canvas;
        // SAFETY: `-[DayCanvasGpu initWithView:canvas:draw:]` as the Swift file declares it: the
        // view, the pointer handed back to `draw`, and `draw` itself, as pointers. The pointer
        // outlives its use: the `Canvas` owning `shared` drops the host first, which stops it.
        let object = unsafe {
            let this: Allocated<AnyObject> = msg_send![class, alloc];
            let this: Option<Retained<AnyObject>> =
                msg_send![this, initWithView: view, canvas: canvas, draw: draw as *const c_void];
            this?
        };
        Some(Host { object })
    }

    fn redraw(&self) {
        // SAFETY: `-[DayCanvasGpu redraw]`, no arguments and no result.
        let _: () = unsafe { msg_send![&self.object, redraw] };
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        // SAFETY: `-[DayCanvasGpu stop]`, no arguments and no result. It forgets the pointer to
        // the display list and takes the view out.
        let _: () = unsafe { msg_send![&self.object, stop] };
    }
}

fn class() -> Option<&'static AnyClass> {
    AnyClass::get(c"DayCanvasGpu")
}

/// The Swift half's functions, in the order `DayCanvasGpu.calls` lists them. Each works on the
/// context SwiftUI is drawing into at that moment, and does nothing outside a drawing.
#[repr(C)]
struct Calls {
    /// The number of functions, which says that the two halves are of the same version.
    count: usize,
    /// Make a rectangle (0), rounded rectangle (1), ellipse (2) or line (3) the current path.
    shape: extern "C" fn(i32, f64, f64, f64, f64, f64),
    /// Make verbs (move, line, quad, cubic, close) with their points the current path.
    path: extern "C" fn(*const u8, usize, *const f64),
    /// Draw in a color from here on.
    color: extern "C" fn(f64, f64, f64, f64),
    /// Draw in a linear (0), radial (1) or conic (2) gradient from here on.
    gradient: extern "C" fn(i32, f64, f64, f64, f64, *const f64, usize),
    /// Fill the current path; the flag chooses the even-odd rule.
    fill: extern "C" fn(bool),
    /// Stroke the current path: width, cap, join, miter limit, dash and its phase.
    stroke: extern "C" fn(f64, i32, i32, f64, *const f64, usize, f64),
    /// Repeat the last fill or stroke of the current path at each of these offsets.
    stamp: extern "C" fn(*const f64, usize, i32, bool),
    clip: extern "C" fn(bool),
    shadow: extern "C" fn(*const f64),
    blend: extern "C" fn(i32),
    save: extern "C" fn(),
    restore: extern "C" fn(),
    concat: extern "C" fn(f64, f64, f64, f64, f64, f64),
    /// Draw an image into a rectangle, faded.
    image: extern "C" fn(*const c_void, f64, f64, f64, f64, f64),
    /// Repeat an image over a rectangle, each copy the given size.
    tile: extern "C" fn(*const c_void, f64, f64, f64, f64, f64, f64),
    /// Compose what the callback draws as one: opacity, blur, whether it masks, color matrix.
    layer: extern "C" fn(f64, f64, bool, *const f64, *const c_void, extern "C" fn(*const c_void)),
    /// Hand the callback a Core Graphics context that records into this one.
    core_graphics: extern "C" fn(*const c_void, extern "C" fn(*const c_void, &CGContext)),
}

const CALLS: usize = 17;
const _: () = assert!(size_of::<Calls>() == (CALLS + 1) * size_of::<usize>());

fn calls() -> Option<&'static Calls> {
    static FOUND: OnceLock<Option<&'static Calls>> = OnceLock::new();
    *FOUND.get_or_init(|| {
        // SAFETY: `+[DayCanvasGpu calls]` answers a table that lives as long as the process, laid
        // out as `Calls`: a count, then that many function pointers of the C convention.
        let table: *const c_void = unsafe { msg_send![class()?, calls] };
        // SAFETY: as above; the count is read before anything that depends on it.
        let count = unsafe { table.cast::<usize>().as_ref()? };
        if *count != CALLS {
            log::warn!("the app's canvas painter is of another version of Day; drawing without it");
            return None;
        }
        // SAFETY: the count has confirmed the layout.
        unsafe { table.cast::<Calls>().as_ref() }
    })
}

/// Called by the hosted view, on the main thread, while SwiftUI draws it.
extern "C" fn draw_canvas(canvas: *const c_void) {
    day_spec::ffi_guard::contain((), || {
        // SAFETY: the pointer `Host::new` passed, which the host forgets before it dies.
        let Some(shared) = (unsafe { canvas.cast::<Shared>().as_ref() }) else {
            return;
        };
        let Some(calls) = calls() else { return };
        let ops = shared.ops.borrow().clone();
        Part {
            calls,
            source: shared.source,
            ops: &ops,
            path: Cell::new(None),
        }
        .run();
    });
}

/// A display list, or the content of one layer of it.
struct Part<'a> {
    calls: &'static Calls,
    source: &'a dyn Source,
    ops: &'a [DrawOp],
    /// The shape the Swift half has as its current path, and whether it fills by the even-odd
    /// rule.
    path: Cell<Option<(&'a Shape, bool)>>,
}

/// Whether what is drawn next has to be composed operation by operation.
#[derive(Clone, Copy, Default)]
struct Apart {
    shadow: bool,
    blend: bool,
}

/// An image and the part of it, as the bits of its four numbers.
type Region = (u64, [u64; 4]);

thread_local! {
    /// The parts of images drawn lately. The GPU keeps an image it has seen by its identity, so
    /// the same region has to stay the same image from one frame to the next.
    static REGIONS: RefCell<Recent<Region, CFRetained<CGImage>>> =
        RefCell::new(Recent::new(512));
}

impl<'a> Part<'a> {
    fn run(&self) {
        let c = self.calls;
        let mut now = Apart::default();
        let mut saved = Vec::new();
        let mut i = 0;
        while let Some(op) = self.ops.get(i) {
            i += 1;
            match op {
                DrawOp::Fill(shape, paint) => {
                    let even_odd = self.shape(shape);
                    if self.ink(paint, shape.bounds()) {
                        (c.fill)(even_odd);
                    }
                }
                DrawOp::Stroke(shape, paint, style) => {
                    self.shape(shape);
                    if self.ink(paint, shape.bounds()) {
                        self.stroke(style);
                    }
                }
                DrawOp::Stamp(stamp) => {
                    let even_odd = self.shape(&stamp.shape);
                    // Each copy is the shape and its gradient moved together.
                    if self.ink(&stamp.paint, stamp.shape.bounds()) {
                        let kind = match (&stamp.shape, &stamp.stroke) {
                            (Shape::Rect(_), None) => 0,
                            (Shape::Ellipse(_), None) => 2,
                            _ => -1,
                        };
                        let at: Vec<f64> = stamp.at.iter().flat_map(|p| [p.x, p.y]).collect();
                        match &stamp.stroke {
                            None => (c.stamp)(at.as_ptr(), stamp.at.len(), kind, even_odd),
                            Some(style) => {
                                for p in &stamp.at {
                                    (c.save)();
                                    (c.concat)(1.0, 0.0, 0.0, 1.0, p.x, p.y);
                                    self.stroke(style);
                                    (c.restore)();
                                }
                            }
                        }
                    }
                }
                DrawOp::Text { .. } => {
                    // Labels in a row are recorded together: entering Core Graphics for each
                    // would cost more than drawing it.
                    let more = if now.shadow || now.blend {
                        0
                    } else {
                        self.ops[i..]
                            .iter()
                            .take_while(|op| matches!(op, DrawOp::Text { .. }))
                            .count()
                    };
                    let run = Part {
                        ops: &self.ops[i - 1..i + more],
                        path: Cell::new(None),
                        ..*self
                    };
                    i += more;
                    (c.core_graphics)((&raw const run).cast(), draw_text);
                }
                DrawOp::Image {
                    image,
                    rect,
                    opacity,
                    source,
                } => self.image(*image, *rect, *opacity, *source),
                DrawOp::Tile(tile) => {
                    if let Some((image, _)) = self.source.image(tile.image) {
                        let (r, each) = (tile.rect, tile.tile);
                        (c.tile)(
                            CFRetained::as_ptr(&image).as_ptr().cast(),
                            r.origin.x,
                            r.origin.y,
                            r.size.width,
                            r.size.height,
                            each.width,
                            each.height,
                        );
                    }
                }
                DrawOp::Clip(shape) => {
                    let even_odd = match shape.as_clip() {
                        Cow::Borrowed(shape) => self.shape(shape),
                        Cow::Owned(shape) => {
                            self.path.set(None);
                            self.build(&shape)
                        }
                    };
                    (c.clip)(even_odd);
                }
                DrawOp::Shadow(shadow) => {
                    let shadow = shadow
                        .map(|s| (s, s.color.resolved()))
                        .filter(|s| s.1.a > 0.0);
                    now.shadow = shadow.is_some();
                    match shadow {
                        None => (c.shadow)(core::ptr::null()),
                        Some((s, k)) => {
                            let all = [k.r, k.g, k.b, k.a, s.blur.max(0.0), s.dx, s.dy];
                            (c.shadow)(all.as_ptr());
                        }
                    }
                }
                DrawOp::Blend(mode) => {
                    now.blend = *mode != BlendMode::Normal;
                    (c.blend)(mode.wire());
                }
                DrawOp::Save => {
                    saved.push(now);
                    (c.save)();
                }
                DrawOp::Restore => {
                    if let Some(was) = saved.pop() {
                        now = was;
                        (c.restore)();
                    }
                }
                DrawOp::Concat(m) => (c.concat)(m.a, m.b, m.c, m.d, m.tx, m.ty),
                DrawOp::Layer(style) => {
                    let end = i + layer_len(&self.ops[i..]);
                    self.layer(style, &self.ops[i..end]);
                    i = end + 1;
                }
            }
        }
    }

    fn layer(&self, style: &LayerStyle, ops: &[DrawOp]) {
        let content = Part {
            ops,
            path: Cell::new(None),
            ..*self
        };
        (self.calls.layer)(
            style.opacity.clamp(0.0, 1.0),
            style.blur.max(0.0),
            style.mask,
            style
                .colors
                .as_ref()
                .map_or(core::ptr::null(), |m| m.0.as_ptr()),
            (&raw const content).cast(),
            draw_part,
        );
    }

    /// Make `shape` the current path; answers whether it fills by the even-odd rule.
    fn shape(&self, shape: &'a Shape) -> bool {
        match self.path.get() {
            // Filled and then stroked: the second time round it is there already.
            Some((was, even_odd)) if was == shape => even_odd,
            _ => {
                let even_odd = self.build(shape);
                self.path.set(Some((shape, even_odd)));
                even_odd
            }
        }
    }

    fn build(&self, shape: &Shape) -> bool {
        let simple = |kind, r: &Rect, radius| {
            (self.calls.shape)(
                kind,
                r.origin.x,
                r.origin.y,
                r.size.width,
                r.size.height,
                radius,
            );
        };
        match shape {
            Shape::Rect(r) => simple(0, r, 0.0),
            Shape::RoundedRect(r, radius) => {
                let most = (r.size.width.min(r.size.height) / 2.0).max(0.0);
                simple(1, r, radius.clamp(0.0, most));
            }
            Shape::Ellipse(r) => simple(2, r, 0.0),
            Shape::Line(a, b) => (self.calls.shape)(3, a.x, a.y, b.x, b.y, 0.0),
            Shape::Polygon(points) => {
                let mut verbs = vec![1_u8; points.len()];
                if let Some(first) = verbs.first_mut() {
                    *first = 0;
                }
                verbs.push(4);
                let xy: Vec<f64> = points.iter().flat_map(|p| [p.x, p.y]).collect();
                (self.calls.path)(verbs.as_ptr(), verbs.len(), xy.as_ptr());
            }
            Shape::Arc { .. } | Shape::Path(_) => {
                let path = shape.to_path();
                let mut verbs = Vec::with_capacity(path.segs.len());
                let mut xy = Vec::with_capacity(path.segs.len() * 6);
                for seg in &path.segs {
                    match seg {
                        PathSeg::Move(p) => {
                            verbs.push(0);
                            xy.extend([p.x, p.y]);
                        }
                        PathSeg::Line(p) => {
                            verbs.push(1);
                            xy.extend([p.x, p.y]);
                        }
                        PathSeg::Quad(c, p) => {
                            verbs.push(2);
                            xy.extend([c.x, c.y, p.x, p.y]);
                        }
                        PathSeg::Cubic(a, b, p) => {
                            verbs.push(3);
                            xy.extend([a.x, a.y, b.x, b.y, p.x, p.y]);
                        }
                        PathSeg::Close => verbs.push(4),
                    }
                }
                (self.calls.path)(verbs.as_ptr(), verbs.len(), xy.as_ptr());
                return path.rule == day_spec::FillRule::EvenOdd;
            }
        }
        false
    }

    fn stroke(&self, style: &StrokeStyle) {
        (self.calls.stroke)(
            style.width,
            match style.cap {
                day_spec::LineCap::Butt => 0,
                day_spec::LineCap::Round => 1,
                day_spec::LineCap::Square => 2,
            },
            match style.join {
                day_spec::LineJoin::Miter => 0,
                day_spec::LineJoin::Round => 1,
                day_spec::LineJoin::Bevel => 2,
            },
            style.miter_limit,
            style.dash.as_ptr(),
            style.dash.len(),
            style.dash_phase,
        );
    }

    /// Set what the next shape is drawn in, `bounds` being what a gradient's unit points are
    /// relative to. False for a gradient without stops, which draws nothing.
    fn ink(&self, paint: &Paint, bounds: Rect) -> bool {
        let flat = |stops: &[(f64, day_spec::Color)]| -> Vec<f64> {
            stops
                .iter()
                .flat_map(|(at, c)| [*at, c.r, c.g, c.b, c.a])
                .collect()
        };
        let set = |kind, a, b, c, d, stops: &[f64]| {
            (self.calls.gradient)(kind, a, b, c, d, stops.as_ptr(), stops.len() / 5);
            !stops.is_empty()
        };
        match paint {
            Paint::Solid(ink) => {
                let c = ink.resolved();
                (self.calls.color)(c.r, c.g, c.b, c.a);
                true
            }
            Paint::Linear(g) => {
                let (s, e) = (g.start.resolve(bounds), g.end.resolve(bounds));
                let stops = flat(&day_spec::resolved_stops(&g.stops));
                set(0, s.x, s.y, e.x, e.y, &stops)
            }
            Paint::Radial(g) => {
                let c = g.center.resolve(bounds);
                let stops = flat(&day_spec::resolved_stops(&g.stops));
                let r = g.radius;
                set(
                    1,
                    c.x,
                    c.y,
                    r * bounds.size.width,
                    r * bounds.size.height,
                    &stops,
                )
            }
            Paint::Conic(g) => {
                let c = g.center.resolve(bounds);
                let stops = flat(&day_spec::full_turn(&day_spec::resolved_stops(&g.stops)));
                set(2, c.x, c.y, g.start.radians(), 0.0, &stops)
            }
        }
    }

    fn image(&self, id: BitmapId, rect: Rect, opacity: f64, source: Option<Rect>) {
        let Some((image, pixels)) = self.source.image(id) else {
            return;
        };
        let (image, dest) = match source {
            None => (image, rect),
            Some(region) => {
                let Some((region, dest)) = day_spec::clamp_image_source(region, rect, pixels)
                else {
                    return;
                };
                let key = [
                    region.origin.x,
                    region.origin.y,
                    region.size.width,
                    region.size.height,
                ]
                .map(f64::to_bits);
                let part = REGIONS.with(|all| {
                    let mut all = all.borrow_mut();
                    if let Some(found) = all.get(&(id.0, key)) {
                        return Some(found.clone());
                    }
                    let made = CGImage::with_image_in_rect(Some(&image), crate::cg_rect(region))?;
                    all.insert((id.0, key), made.clone());
                    Some(made)
                });
                let Some(part) = part else { return };
                (part, dest)
            }
        };
        if dest.size.width > 0.0 && dest.size.height > 0.0 {
            (self.calls.image)(
                CFRetained::as_ptr(&image).as_ptr().cast(),
                dest.origin.x,
                dest.origin.y,
                dest.size.width,
                dest.size.height,
                opacity.clamp(0.0, 1.0),
            );
        }
    }
}

extern "C" fn draw_part(part: *const c_void) {
    day_spec::ffi_guard::contain((), || {
        // SAFETY: the pointer `Part::layer` passed, which waits for this call to return.
        if let Some(part) = unsafe { part.cast::<Part>().as_ref() } {
            part.run();
        }
    });
}

extern "C" fn draw_text(run: *const c_void, cg: &CGContext) {
    day_spec::ffi_guard::contain((), || {
        // SAFETY: the pointer `Part::run` passed, which waits for this call to return.
        let Some(run) = (unsafe { run.cast::<Part>().as_ref() }) else {
            return;
        };
        CGContext::set_fill_color_space(Some(cg), srgb().as_deref());
        for op in run.ops {
            if let DrawOp::Text {
                text,
                at,
                size,
                color,
                anchor,
                font,
            } = op
            {
                text::draw(cg, run.source, text, *at, *size, *color, *anchor, font);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use day_spec::Color;

    #[test]
    fn only_a_small_simple_drawing_is_light() {
        let dot = Shape::Ellipse(Rect::new(0.0, 0.0, 4.0, 4.0));
        let dots = |n| vec![DrawOp::Fill(dot.clone(), Color::BLACK.into()); n];
        let gauge = Size::new(60.0, 60.0);
        assert!(light(&dots(3), gauge));
        assert!(light(&dots(3), Size::new(120.0, 40.0)));
        assert!(!light(&dots(50), gauge));
        assert!(!light(&dots(3), Size::new(390.0, 200.0)));
    }
}
