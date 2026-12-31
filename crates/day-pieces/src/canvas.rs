// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

//! The `canvas` immediate-mode drawing surface (record a `Draw` display list that backends
//! replay natively; `day::motion` and `day::frame` drive per-frame animation), plus the general
//! `Reactive<T>` (value / `Signal` / `Animated` / closure) abstraction that pieces accept for
//! animatable inputs.

use std::rc::Rc;

use day_core::*;
use day_reactive::Signal;
use day_spec::props::*;
use day_spec::{
    Angle, CanvasRenderer, CornerRadii, DrawOp, Event, ExportError, FillRule, ImageTile, Ink,
    LayerStyle, Paint, PathSeg, Point, Rect, Shape, Size, StrokeStyle, SystemColor, kinds,
};

use crate::*;

// ---------------------------------------------------------------------------
// Canvas (§11): record a display list reactively; backends replay natively.
// ---------------------------------------------------------------------------

pub struct Draw {
    ops: Vec<DrawOp>,
    /// The transform in force, and those to come back to: [`Draw::clip_out`] needs to know how
    /// far away the edge of the canvas is.
    ctm: day_geometry::Affine,
    saved: Vec<day_geometry::Affine>,
}

impl Default for Draw {
    fn default() -> Self {
        Draw {
            ops: Vec::new(),
            ctm: day_geometry::Affine::IDENTITY,
            saved: Vec::new(),
        }
    }
}

impl Draw {
    /// An empty recorder, for a test that calls a draw function directly and asserts on what
    /// it records: the same list the canvas replays.
    #[must_use]
    pub fn new() -> Self {
        Draw::default()
    }
    /// What has been recorded so far, in order.
    #[must_use]
    pub fn ops(&self) -> &[DrawOp] {
        &self.ops
    }
}

/// Build a [`Shape::Path`]: several contours, straight or curved, with a fill rule.
///
/// ```ignore
/// let ring = PathBuilder::new()
///     .rule(FillRule::EvenOdd)          // the inner circle cuts a hole
///     .circle(center, 40.0)
///     .circle(center, 24.0)
///     .build();
/// d.fill(ring, Color::BLUE);
/// ```
#[derive(Clone, Debug, Default)]
#[must_use]
pub struct PathBuilder {
    segs: Vec<PathSeg>,
    rule: FillRule,
}

impl PathBuilder {
    pub fn new() -> Self {
        Self::default()
    }
    /// Which points count as inside where contours overlap (default [`FillRule::NonZero`]).
    pub fn rule(mut self, rule: FillRule) -> Self {
        self.rule = rule;
        self
    }
    /// Start a new contour.
    pub fn move_to(mut self, p: Point) -> Self {
        self.segs.push(PathSeg::Move(p));
        self
    }
    pub fn line_to(mut self, p: Point) -> Self {
        self.segs.push(PathSeg::Line(p));
        self
    }
    /// Quadratic bezier through control point `c` to `p`.
    pub fn quad_to(mut self, c: Point, p: Point) -> Self {
        self.segs.push(PathSeg::Quad(c, p));
        self
    }
    /// Cubic bezier with control points `c1`, `c2` to `p`.
    pub fn cubic_to(mut self, c1: Point, c2: Point, p: Point) -> Self {
        self.segs.push(PathSeg::Cubic(c1, c2, p));
        self
    }
    /// Close the current contour back to its start.
    pub fn close(mut self) -> Self {
        self.segs.push(PathSeg::Close);
        self
    }
    /// A whole circular contour, as four cubics.
    ///
    /// 0.5523 is the standard circle-from-beziers constant (`4/3·tan(π/8)`); the error against a
    /// true circle is under a thousandth of the radius, which is well inside a pixel at any size
    /// a UI draws.
    /// Append a circular arc: `sweep_deg` of a circle of `radius` about `center`, starting at
    /// `start_deg`. Degrees, `0` = the +x axis, positive sweeping clockwise, the same convention
    /// [`Shape::Arc`] and [`PathBuilder::circle`] already use, so the crate has one.
    ///
    /// A *segment*, not a shape: the arc joins whatever came before it, which is what lets a
    /// donut wedge, a rounded gauge or a pie slice with a hole be one closed path. Without it
    /// every such figure is hand-rolled from cubics; `day-piece-charts` carried forty lines of
    /// exactly this to draw a wedge.
    ///
    /// Emitted as cubics rather than as an arc op on the wire. Every rasterizer under Day has its
    /// own rule for joining an arc to the line before it, and its own flattening tolerance; the
    /// same beziers everywhere means the same pixels everywhere.
    ///
    /// A cubic cannot be a circle, so this is an approximation, and the quarter turns it splits
    /// into are where that is cheapest: the radial error of a cubic quarter-circle peaks at
    /// 2.7 × 10⁻⁴ of the radius, a quarter of a pixel on a circle a thousand points across, and
    /// proportionally less on anything smaller. Splitting finer would halve nothing anyone can
    /// see and double the segment count. It is the same tradeoff Core Graphics, cairo and every
    /// SVG renderer make.
    ///
    /// Continues the current subpath when there is one, and starts a new one otherwise.
    pub fn arc_to(mut self, center: Point, radius: f64, start: Angle, sweep: Angle) -> Self {
        // Reach the arc's start: a line from wherever the path is, or a move if it is nowhere.
        // `Close` ends a subpath, so a path that just closed is "nowhere" too.
        let fresh = self.segs.last().is_none_or(|s| matches!(s, PathSeg::Close));
        let first = day_spec::arc_point(center, radius, start);
        self.segs.push(if fresh {
            PathSeg::Move(first)
        } else {
            PathSeg::Line(first)
        });
        self.segs
            .extend(day_spec::arc_cubics(center, radius, start, sweep));
        self
    }

    pub fn circle(self, center: Point, radius: f64) -> Self {
        const K: f64 = 0.552_284_749_8;
        let (cx, cy, r, k) = (center.x, center.y, radius, radius * K);
        self.move_to(Point::new(cx + r, cy))
            .cubic_to(
                Point::new(cx + r, cy + k),
                Point::new(cx + k, cy + r),
                Point::new(cx, cy + r),
            )
            .cubic_to(
                Point::new(cx - k, cy + r),
                Point::new(cx - r, cy + k),
                Point::new(cx - r, cy),
            )
            .cubic_to(
                Point::new(cx - r, cy - k),
                Point::new(cx - k, cy - r),
                Point::new(cx, cy - r),
            )
            .cubic_to(
                Point::new(cx + k, cy - r),
                Point::new(cx + r, cy - k),
                Point::new(cx + r, cy),
            )
            .close()
    }
    /// A contour through `pts` as a Catmull-Rom spline converted to cubics: the smooth line a
    /// chart wants through its data points, without the caller doing bezier arithmetic.
    ///
    /// The curve passes through every point (unlike a plain bezier fit), and the tangent at each
    /// point follows its neighbors. `tension` 0.0 is a straight polyline and 1.0 is the
    /// standard Catmull-Rom; values above about 1.2 overshoot visibly.
    pub fn smooth_polyline(mut self, pts: &[Point], tension: f64) -> Self {
        if pts.len() < 2 {
            return match pts.first() {
                Some(p) => self.move_to(*p),
                None => self,
            };
        }
        self.segs.push(PathSeg::Move(pts[0]));
        let t = tension / 6.0;
        for i in 0..pts.len() - 1 {
            // The neighbors on each side, clamped at the ends so the first and last segments
            // keep the same construction as the middle ones.
            let p0 = pts[i.saturating_sub(1)];
            let (p1, p2) = (pts[i], pts[i + 1]);
            let p3 = pts[(i + 2).min(pts.len() - 1)];
            self.segs.push(PathSeg::Cubic(
                Point::new(p1.x + (p2.x - p0.x) * t, p1.y + (p2.y - p0.y) * t),
                Point::new(p2.x - (p3.x - p1.x) * t, p2.y - (p3.y - p1.y) * t),
                p2,
            ));
        }
        self
    }
    /// Append a rectangle with its own radius on each corner, as one closed contour: the path
    /// [`Shape::rounded_rect`] draws when its corners differ, for a figure that needs it as one
    /// contour among several (a rounded frame with a hole cut out of it).
    pub fn rounded_rect(mut self, rect: Rect, radii: CornerRadii) -> Self {
        self.segs.extend(day_spec::rounded_rect_segs(rect, radii));
        self
    }

    /// Finish, as a [`Shape`] ready for `fill`, `stroke` or `clip`.
    pub fn build(self) -> Shape {
        Shape::Path(day_spec::Path {
            segs: self.segs,
            rule: self.rule,
        })
    }
}

/// Canvas text styling (named fields per the API style rule, docs/api-style.md). Fill what you
/// set and take the rest from `..Default::default()`: 12 points, the platform's text color,
/// top-leading, the platform's own face.
#[derive(Clone, Debug, PartialEq)]
pub struct TextStyle {
    /// Absolute canvas points, with no accessibility scale (docs/canvas.md "Text").
    pub size: f64,
    /// Any ink; a role or a light/dark pair re-records the drawing when the appearance changes.
    pub color: Ink,
    pub anchor: day_spec::TextAnchor,
    /// Family, weight and slant (docs/fonts.md); the default is the platform's UI face.
    pub font: day_spec::CanvasFont,
}

impl Default for TextStyle {
    fn default() -> Self {
        TextStyle {
            size: 12.0,
            color: Ink::system(SystemColor::Text),
            anchor: day_spec::TextAnchor::LEADING,
            font: day_spec::CanvasFont::default(),
        }
    }
}

/// A paint as a canvas records it: every ink resolved for the current appearance. Reading the
/// palette is tracked, so a drawing that uses a role or a light/dark pair re-records when the
/// appearance changes, and one with fixed colors only does not subscribe at all.
fn recorded(paint: impl Into<Paint>) -> Paint {
    let paint = paint.into();
    if paint.is_dynamic() {
        paint.resolve(&day_core::palette())
    } else {
        paint
    }
}

/// An ink as a canvas records it (see [`recorded`]).
fn recorded_ink(ink: impl Into<Ink>) -> Ink {
    match ink.into() {
        Ink::Fixed(c) => Ink::Fixed(c),
        dynamic => Ink::Fixed(dynamic.resolve(&day_core::palette())),
    }
}

impl Draw {
    /// Fill a shape with any [`Paint`]: a [`Color`](day_spec::Color), a [`SystemColor`], an
    /// [`Ink`], or a linear, radial or conic gradient, whose unit points resolve against the
    /// shape's bounding box (docs/shapes.md §3.2). A role or a light/dark pair resolves for the
    /// current appearance, and the drawing re-records when it changes.
    pub fn fill(&mut self, shape: Shape, paint: impl Into<Paint>) {
        self.ops.push(DrawOp::Fill(shape, recorded(paint)));
    }
    /// Stroke a shape with one ink at `width`, the everyday case.
    pub fn stroke(&mut self, shape: Shape, color: impl Into<Ink>, width: f64) {
        self.ops.push(DrawOp::Stroke(
            shape,
            Paint::Solid(recorded_ink(color)),
            StrokeStyle::width(width),
        ));
    }
    /// Stroke with a full [`StrokeStyle`] (dash, cap, join) and any paint, gradients included.
    pub fn stroke_styled(&mut self, shape: Shape, paint: impl Into<Paint>, style: StrokeStyle) {
        self.ops.push(DrawOp::Stroke(shape, recorded(paint), style));
    }
    /// Draw `shape` once at every position in `at`: one op for the whole batch.
    ///
    /// The template is authored around the origin and each copy is it translated by one point, so
    /// a 6-point dot is `Shape::Ellipse(Rect::new(-3.0, -3.0, 6.0, 6.0))`. Order is drawing order.
    ///
    /// Reach for this the moment a drawing has more marks than it has kinds of mark. A scatter of
    /// fifty thousand points drawn one `fill` at a time is fifty thousand ops to build, compare
    /// and clone on every frame that re-records; as one stamp it is one op and a flat array of
    /// coordinates (docs/canvas.md "Stamping"). The picture is the same either way. Every copy
    /// shares the shape, size and paint, so group by whatever varies.
    pub fn stamp(&mut self, shape: Shape, at: Vec<Point>, paint: impl Into<Paint>) {
        self.ops.push(DrawOp::Stamp(Box::new(day_spec::Stamp {
            shape,
            at,
            paint: recorded(paint),
            stroke: None,
        })));
    }

    /// [`Draw::stamp`], stroking each copy instead of filling it.
    pub fn stamp_styled(
        &mut self,
        shape: Shape,
        at: Vec<Point>,
        paint: impl Into<Paint>,
        style: StrokeStyle,
    ) {
        self.ops.push(DrawOp::Stamp(Box::new(day_spec::Stamp {
            shape,
            at,
            paint: recorded(paint),
            stroke: Some(style),
        })));
    }

    /// Draw a decoded image into `rect` (docs/images.md).
    ///
    /// Takes a decoded [`Bitmap`](day_core::Bitmap), not bytes: the draw closure re-records on
    /// every tracked read, and a buffer here would be compared (and re-decoded) every frame.
    /// Decode once with `day::decode_image`, hold the handle, and draw it as often as you like.
    ///
    /// ```ignore
    /// let photo = day::decode_image(bytes).await?;          // once
    /// canvas(move |d, size| d.image(&photo, Rect::from_size(size)))
    /// ```
    ///
    /// Needs [`Cap::ImageDecode`](day_spec::Cap::ImageDecode); a backend without it draws
    /// nothing here, the same as for any op it does not know.
    pub fn image(&mut self, image: &day_core::Bitmap, rect: day_spec::Rect) {
        self.image_with_opacity(image, rect, 1.0);
    }

    /// [`Draw::image`] with an opacity in `0.0..=1.0` multiplying the image's own alpha.
    pub fn image_with_opacity(
        &mut self,
        image: &day_core::Bitmap,
        rect: day_spec::Rect,
        opacity: f64,
    ) {
        self.ops.push(DrawOp::Image {
            image: image.id(),
            rect,
            opacity: opacity.clamp(0.0, 1.0),
            source: None,
        });
    }

    /// Draw the `source` region of a decoded image into `rect` (docs/images.md "Drawing on a
    /// canvas").
    ///
    /// `source` is in the bitmap's own PIXELS, not points: a sprite sheet lays its cells out in
    /// pixels, and [`Bitmap::info`](day_core::Bitmap::info) says how many of them make a point.
    /// The region is scaled into `rect` exactly as [`Draw::image`] scales the whole image. A
    /// region reaching outside the bitmap is clamped to it, never an error, and an empty
    /// intersection draws nothing.
    ///
    /// ```ignore
    /// let sheet = day::decode_image(sprites).await?;         // once
    /// canvas(move |d, _| d.image_region(&sheet, icon.cell, Rect::new(10.0, 10.0, 24.0, 24.0)))
    /// ```
    pub fn image_region(
        &mut self,
        image: &day_core::Bitmap,
        source: day_spec::Rect,
        rect: day_spec::Rect,
    ) {
        self.image_region_with_opacity(image, source, rect, 1.0);
    }

    /// [`Draw::image_region`] with an opacity in `0.0..=1.0` multiplying the image's own alpha.
    pub fn image_region_with_opacity(
        &mut self,
        image: &day_core::Bitmap,
        source: day_spec::Rect,
        rect: day_spec::Rect,
        opacity: f64,
    ) {
        self.ops.push(DrawOp::Image {
            image: image.id(),
            rect,
            opacity: opacity.clamp(0.0, 1.0),
            source: Some(source),
        });
    }

    /// Cover `rect` with copies of a decoded image, each drawn `tile` points in size and the
    /// first at the rectangle's top left corner (docs/images.md "Tiling"). Copies at the far
    /// edges are cut off by `rect`.
    ///
    /// ```ignore
    /// d.image_tiled(&linen, Rect::from_size(size), Size::new(32.0, 32.0));
    /// ```
    pub fn image_tiled(&mut self, image: &day_core::Bitmap, rect: Rect, tile: Size) {
        if tile.width > 0.0 && tile.height > 0.0 {
            self.ops.push(DrawOp::Tile(ImageTile {
                image: image.id(),
                rect,
                tile,
            }));
        }
    }

    /// Confine everything drawn afterwards to `shape`.
    ///
    /// The clip lasts until the enclosing [`Draw::restore`], so the usual shape is
    /// `save` → `clip` → draw → `restore`; [`Draw::clipped`] does exactly that for you.
    pub fn clip(&mut self, shape: Shape) {
        self.ops.push(DrawOp::Clip(shape));
    }
    /// Draw `f` clipped to `shape`, restoring the previous clip afterwards.
    pub fn clipped(&mut self, shape: Shape, f: impl FnOnce(&mut Draw)) {
        self.save();
        self.clip(shape);
        f(self);
        self.restore();
    }
    /// Keep everything drawn afterwards out of `shape`: [`Draw::clip`] turned round, and scoped
    /// the same way.
    pub fn clip_out(&mut self, shape: &Shape) {
        self.ops.push(DrawOp::Clip(shape.outside_under(&self.ctm)));
    }
    /// Draw `f` into a layer of its own, then the layer onto the canvas as one picture
    /// (docs/canvas.md "Layers"): faded, blurred or recolored as `style` says, and under the
    /// shadow and blend mode in force here.
    ///
    /// ```ignore
    /// // Two overlapping shapes fade together, with no darker patch where they meet.
    /// d.layer(LayerStyle::opacity(0.5), |d| {
    ///     d.fill(Shape::Ellipse(left), Color::RED);
    ///     d.fill(Shape::Ellipse(right), Color::RED);
    /// });
    /// ```
    pub fn layer(&mut self, style: LayerStyle, f: impl FnOnce(&mut Draw)) {
        self.saved.push(self.ctm);
        self.ops.push(DrawOp::Layer(Box::new(style)));
        f(self);
        self.restore();
    }
    /// Draw `f` showing only where `mask` has drawn: fully where the mask is opaque, faintly
    /// where it is faint. The mask's colors do not matter, only its alpha.
    ///
    /// ```ignore
    /// // A list that fades out toward the bottom.
    /// d.masked(|m| m.fill(Shape::Rect(all), fade_to_clear), |d| draw_rows(d));
    /// ```
    pub fn masked(&mut self, mask: impl FnOnce(&mut Draw), f: impl FnOnce(&mut Draw)) {
        self.layer(LayerStyle::default(), |d| {
            f(d);
            d.layer(LayerStyle::mask(), mask);
        });
    }
    /// Text wrapped into `rect` (docs/canvas.md "Text"): lines break between words, at every
    /// line break in `text`, and inside a word only when it alone is too wide. Text that does
    /// not fit the height ends in an ellipsis. The style's anchor places the block in the
    /// rectangle, so `TextAnchor::CENTERED` centers it both ways, each line on its own.
    ///
    /// The first line is drawn even where the rectangle is not quite as tall: line heights
    /// differ between platforms, and a tight fit on one must not lose the text on another. A
    /// rectangle without a width or a height gets no text, and an empty box back.
    ///
    /// Answers the box the lines occupy, for what is drawn next to them.
    pub fn text_in(&mut self, text: &str, rect: Rect, style: TextStyle) -> Rect {
        use day_spec::{TextVAlign, props::TextAlign};
        let block = style.anchor;
        // Each line hangs from its own top, wherever the block goes.
        let style = TextStyle {
            anchor: day_spec::TextAnchor {
                h: block.h,
                v: TextVAlign::Top,
            },
            ..style
        };
        let measure = |s: &str| day_core::measure_text(s, style.size, &style.font);
        let line = measure("Xg").height;
        if !(line > 0.0 && rect.size.width > 0.0 && rect.size.height > 0.0) {
            return Rect::new(rect.origin.x, rect.origin.y, 0.0, 0.0);
        }
        let fits = ((rect.size.height / line + 1e-6) as usize).max(1);
        let lines = wrap(text, rect.size.width, fits, |s| measure(s).width);
        let height = line * lines.len() as f64;
        let top = rect.origin.y
            + match block.v {
                TextVAlign::Top | TextVAlign::Baseline => 0.0,
                TextVAlign::Middle => (rect.size.height - height) / 2.0,
                TextVAlign::Bottom => rect.size.height - height,
            };
        // Where the lines hang from, as a fraction of the width.
        let hang = match block.h {
            TextAlign::Leading | TextAlign::Justified => 0.0,
            TextAlign::Center => 0.5,
            TextAlign::Trailing => 1.0,
        };
        let mut width = 0.0_f64;
        for (i, s) in lines.iter().enumerate() {
            width = width.max(measure(s).width);
            if !s.is_empty() {
                let at = Point::new(rect.min_x() + rect.size.width * hang, top + line * i as f64);
                self.text(s, at, style.clone());
            }
        }
        let x = rect.origin.x + (rect.size.width - width) * hang;
        Rect::new(x, top, width, height)
    }
    /// One line of text hung on `at` per the style's anchor (docs/canvas.md "Text"); measure it
    /// first with `day::measure_text` when the drawing needs its extent. A line break in `text`
    /// draws as a space; [`text_in`](Draw::text_in) draws several lines.
    pub fn text(&mut self, text: &str, at: Point, style: TextStyle) {
        self.ops.push(DrawOp::Text {
            text: day_spec::one_line(text).into_owned(),
            at,
            size: style.size,
            color: match style.color {
                Ink::Fixed(c) => c,
                dynamic => day_core::resolve(dynamic),
            },
            anchor: style.anchor,
            font: style.font,
        });
    }
    /// Cast `shadow` from everything drawn afterwards: each fill, stroke, text and image gets
    /// its own (docs/canvas.md "Shadows"). `None` stops casting one.
    ///
    /// The shadow lasts until the enclosing [`Draw::restore`], like a clip;
    /// [`Draw::shadowed`] saves, sets, draws and restores for you.
    pub fn shadow(&mut self, shadow: impl Into<Option<day_spec::Shadow>>) {
        let shadow = shadow.into().map(|s| day_spec::Shadow {
            color: recorded_ink(s.color),
            ..s
        });
        self.ops.push(DrawOp::Shadow(shadow));
    }
    /// Draw `f` with everything in it casting `shadow`, restoring the previous shadow
    /// afterwards.
    ///
    /// ```ignore
    /// d.shadowed(Shadow::new(Color::rgba(0.0, 0.0, 0.0, 0.3), 16.0).offset(0.0, 6.0), |d| {
    ///     d.fill(Shape::RoundedRect(card, 14.0), Color::WHITE);
    /// });
    /// ```
    pub fn shadowed(&mut self, shadow: day_spec::Shadow, f: impl FnOnce(&mut Draw)) {
        self.save();
        self.shadow(shadow);
        f(self);
        self.restore();
    }
    /// Set how everything drawn afterwards combines with what the canvas already holds
    /// (docs/canvas.md "Blend modes"). Lasts until the enclosing [`Draw::restore`];
    /// [`Draw::blended`] scopes it for you.
    pub fn blend(&mut self, mode: day_spec::BlendMode) {
        self.ops.push(DrawOp::Blend(mode));
    }
    /// Draw `f` in blend mode `mode`, restoring the previous mode afterwards.
    ///
    /// ```ignore
    /// d.fill(Shape::RoundedRect(ticket, 14.0), paper);
    /// d.blended(BlendMode::Erase, |d| d.fill(Shape::Ellipse(hole), Color::BLACK));
    /// ```
    pub fn blended(&mut self, mode: day_spec::BlendMode, f: impl FnOnce(&mut Draw)) {
        self.save();
        self.blend(mode);
        f(self);
        self.restore();
    }
    /// Save the current transform, clip, shadow and blend mode; pair with [`Draw::restore`].
    pub fn save(&mut self) {
        self.saved.push(self.ctm);
        self.ops.push(DrawOp::Save);
    }
    /// Restore the transform, clip, shadow and blend mode saved by the matching [`Draw::save`].
    pub fn restore(&mut self) {
        self.ctm = self.saved.pop().unwrap_or(self.ctm);
        self.ops.push(DrawOp::Restore);
    }
    /// Multiply an affine onto the current transform (shape rotate/scale/offset, §11).
    pub fn concat(&mut self, m: day_geometry::Affine) {
        self.ctm = m.then(self.ctm);
        self.ops.push(DrawOp::Concat(m));
    }
    /// Draw within `m` applied to the CTM, restoring afterwards.
    pub fn transformed(&mut self, m: day_geometry::Affine, f: impl FnOnce(&mut Draw)) {
        self.save();
        self.concat(m);
        f(self);
        self.restore();
    }
}

/// Whether `c` belongs to the character before it: a mark, a variation selector, a joiner, a
/// skin tone, a tag.
fn attached(c: char) -> bool {
    matches!(u32::from(c), 0x0300..=0x036F | 0x200D | 0x20D0..=0x20FF | 0xFE00..=0xFE0F | 0x1F3FB..=0x1F3FF | 0xE0020..=0xE007F)
}

/// Where `text` may be cut without taking a character apart, in bytes, its end included. What
/// is attached or joined to a character stays with it, and so do the two halves of a flag.
fn cuts(text: &str) -> impl Iterator<Item = usize> + '_ {
    let (mut before, mut halves) = (None::<char>, 0_u32);
    text.char_indices()
        .filter_map(move |(i, c)| {
            let half = matches!(c, '\u{1F1E6}'..='\u{1F1FF}');
            let whole = !(attached(c) || before == Some('\u{200D}') || (half && halves % 2 == 1));
            halves = if half { halves + 1 } else { 0 };
            before = Some(c);
            (i > 0 && whole).then_some(i)
        })
        .chain((!text.is_empty()).then_some(text.len()))
}

/// Break `text` into at most `most` lines no wider than `width` as `measure` gives it, the last
/// ending in an ellipsis when there was more.
fn wrap(text: &str, width: f64, most: usize, measure: impl Fn(&str) -> f64) -> Vec<String> {
    // Between ideographs a line may break with no space; between anything else it may not.
    let ideograph = |c: char| matches!(u32::from(c), 0x2E80..=0x9FFF | 0xAC00..=0xD7AF | 0xF900..=0xFAFF | 0xFF00..=0xFF60 | 0x20000..=0x3FFFF);
    let mut lines: Vec<String> = Vec::new();
    let mut paragraphs = text
        .split('\n')
        .map(|p| p.trim_end_matches('\r'))
        .peekable();
    while let Some(paragraph) = paragraphs.next() {
        let mut rest = paragraph;
        loop {
            // The longest start of `rest` that fits: `best` ends at a place a line may break.
            let (mut best, mut chars_fit, mut before) = (0, 0, None::<char>);
            for (i, c) in rest.char_indices().chain([(rest.len(), ' ')]) {
                let may_break = i == rest.len()
                    || before.is_some_and(|b| {
                        (c.is_whitespace() && !b.is_whitespace())
                            || b == '-'
                            || (ideograph(b) && !attached(c))
                    });
                if i > 0 && may_break {
                    if measure(&rest[..i]) > width {
                        break;
                    }
                    best = i;
                }
                before = Some(c);
            }
            if best == 0 && !rest.is_empty() {
                // One word wider than the line: break it at the last character that fits, and
                // take one regardless, so a very narrow box still ends.
                for i in cuts(rest) {
                    if chars_fit > 0 && measure(&rest[..i]) > width {
                        break;
                    }
                    chars_fit = i;
                }
                best = chars_fit;
            }
            let (now, after) = rest.split_at(best);
            rest = after.trim_start();
            let more = !rest.is_empty() || paragraphs.peek().is_some();
            if more && lines.len() + 1 >= most {
                // As many whole characters as leave room for the ellipsis.
                let now = now.trim_end();
                let last = (cuts(now).collect::<Vec<_>>().into_iter().rev())
                    .map(|i| format!("{}…", now[..i].trim_end()))
                    .find(|s| measure(s) <= width);
                lines.push(last.unwrap_or_else(|| "…".to_owned()));
                return lines;
            }
            lines.push(now.trim_end().to_owned());
            if rest.is_empty() {
                break;
            }
        }
    }
    lines
}

/// Create + wire a reactive canvas leaf with a given flex: the draw closure re-records on any
/// tracked read and on `FrameChanged`; replay is equality-gated by `DrawOp: PartialEq` (§4.2).
/// Shared by [`canvas`] (intrinsic) and [`shape`] (grows to fill, §shapes).
pub(crate) fn canvas_leaf(
    cx: &mut BuildCx,
    flex: Flex,
    draw: impl Fn(&mut Draw, Size) + 'static,
) -> RNode {
    canvas_leaf_with(cx, flex, CanvasRenderer::Automatic, draw)
}

/// [`canvas_leaf`], drawn by `renderer`.
fn canvas_leaf_with(
    cx: &mut BuildCx,
    flex: Flex,
    renderer: CanvasRenderer,
    draw: impl Fn(&mut Draw, Size) + 'static,
) -> RNode {
    use day_reactive::{Trigger, bind};
    let props = CanvasProps {
        renderer,
        ..CanvasProps::default()
    };
    let node = cx.leaf(kinds::CANVAS, &props, flex);
    let trig = Trigger::new();
    cx.on(node, move |ev| {
        if matches!(ev, Event::FrameChanged(_)) {
            trig.notify();
        }
    });
    let draw = std::rc::Rc::new(draw);
    let d2 = draw.clone();
    bind(
        move || {
            trig.track();
            let size = with_tree(|t| t.node_frame(node)).map_or(Size::new(0.0, 0.0), |f| f.size);
            let mut d = Draw::new();
            (d2)(&mut d, size);
            // Left out here, once, instead of clipped away by every painter: what is off the
            // canvas now comes back when the size changes, which records again.
            std::rc::Rc::new(day_spec::visible_ops(d.ops, size))
        },
        move |ops: &std::rc::Rc<Vec<DrawOp>>| {
            with_tree(|t| t.replay(node, ops));
        },
    );
    node
}

/// The drawing closure is a binding: signal reads re-record; layout size changes re-record
/// (via `FrameChanged`); replay is equality-gated by `DrawOp`'s `PartialEq` (§4.2).
pub fn canvas<F: Fn(&mut Draw, Size) + 'static>(draw: F) -> Canvas<F> {
    Canvas {
        draw,
        renderer: CanvasRenderer::Automatic,
    }
}

/// A drawing surface, from [`canvas`]. See docs/canvas.md.
#[must_use]
pub struct Canvas<F> {
    draw: F,
    renderer: CanvasRenderer,
}

#[day_macros::builder(CanvasBuilder)]
impl<F: Fn(&mut Draw, Size) + 'static> Canvas<F> {
    /// Ask for the CPU or the GPU instead of the toolkit's own choice (docs/canvas.md "Choosing a
    /// renderer"). iOS and macOS follow either request, and Android follows
    /// [`CanvasRenderer::Cpu`]; the other toolkits have no choice to make and ignore it.
    pub fn renderer(mut self, renderer: CanvasRenderer) -> Self {
        self.renderer = renderer;
        self
    }
}

impl<F: Fn(&mut Draw, Size) + 'static> Piece for Canvas<F> {
    fn build(self, cx: &mut BuildCx) -> RNode {
        canvas_leaf_with(cx, Flex::default(), self.renderer, self.draw)
    }
}

// ---------------------------------------------------------------------------
// Export (docs/canvas.md "Exporting"): the same draw function, replayed offscreen.
// ---------------------------------------------------------------------------

/// A recorded drawing at a fixed size: what a [`canvas`] would replay, kept for export.
///
/// Write the drawing once as a plain function and call it from the canvas and from export:
///
/// ```ignore
/// fn draw_chart(d: &mut Draw, size: Size, series: &[f64]) { /* … */ }
///
/// canvas(move |d, size| draw_chart(d, size, &series.get()))           // on screen
/// let drawing = Drawing::record(Size::new(600.0, 400.0), |d, size| {
///     draw_chart(d, size, &series.get_untracked())
/// });
/// day::task(async move {
///     if let Ok(png) = drawing.to_png(2.0).await { /* save it */ }
/// });
/// ```
///
/// Rendering goes through the toolkit's own canvas painter (Core Graphics, cairo, `QPainter`,
/// an android `Canvas`, …), so an export matches the screen. Probe [`canvas_exports`] before
/// offering a command.
#[derive(Clone, Debug, PartialEq)]
pub struct Drawing {
    size: Size,
    ops: Vec<DrawOp>,
}

impl Drawing {
    /// Run `draw` once, untracked, at `size` points. Signal reads inside it subscribe nothing,
    /// so recording from a binding or a menu action is safe.
    pub fn record(size: Size, draw: impl FnOnce(&mut Draw, Size)) -> Drawing {
        let mut d = Draw::new();
        day_reactive::untrack(|| draw(&mut d, size));
        Drawing { size, ops: d.ops }
    }

    /// A drawing of ops recorded elsewhere, at `size` points.
    #[must_use]
    pub fn from_ops(size: Size, ops: Vec<DrawOp>) -> Drawing {
        Drawing { size, ops }
    }

    /// The size the drawing was recorded at, in points.
    pub fn size(&self) -> Size {
        self.size
    }

    /// The recorded display list.
    #[must_use]
    pub fn ops(&self) -> &[DrawOp] {
        &self.ops
    }

    /// Render to a bitmap of `size × scale` pixels whose `info().scale` is `scale`, so
    /// `image(&bitmap)` shows it at the drawing's point size. Await it inside `day::task`.
    ///
    /// `Err(ExportError::Unsupported)` where the toolkit has no offscreen painter
    /// ([`Cap::CanvasBitmap`](day_spec::Cap::CanvasBitmap)); `Err(ExportError::TooLarge)` above
    /// 16,384 pixels a side or 64 megapixels.
    #[must_use]
    pub fn to_bitmap(&self, scale: f64) -> day_core::RenderBitmap {
        let ops = day_spec::visible_ops(self.ops.clone(), self.size);
        day_core::render_bitmap(ops, self.size, scale)
    }

    /// Render to a bitmap and encode it as PNG: [`Drawing::to_bitmap`] then
    /// [`Bitmap::encode`]. `Err(ExportError::Unsupported)` where either half is missing
    /// ([`CanvasExports::png`] answers that up front).
    ///
    /// # Errors
    ///
    /// Resolves to the errors of [`Drawing::to_bitmap`], `ExportError::Unsupported` where the
    /// toolkit cannot encode, or `ExportError::Failed` with the encoder's message.
    pub fn to_png(
        &self,
        scale: f64,
    ) -> impl std::future::Future<Output = Result<Vec<u8>, ExportError>> + 'static {
        let render = self.to_bitmap(scale);
        async move {
            let bitmap = render.await?;
            bitmap
                .encode(day_spec::EncodeSpec::default())
                .await
                .map_err(|e| match e {
                    day_spec::ImageError::Unsupported | day_spec::ImageError::Encode => {
                        ExportError::Unsupported
                    }
                    other => ExportError::Failed(other.to_string()),
                })
        }
    }

    /// A one-page PDF the size of the drawing. `Err(ExportError::Unsupported)` where the
    /// platform has no PDF writer ([`Cap::CanvasPdf`](day_spec::Cap::CanvasPdf)).
    #[must_use]
    pub fn to_pdf(&self) -> day_core::RenderPdf {
        PdfDocument::new().page(self.clone()).render()
    }
}

/// A PDF of one or more drawings, one per page; each page takes its drawing's size in PDF
/// points (1/72 inch, the same unit as canvas points: US Letter is 612 × 792, A4 595 × 842).
///
/// ```ignore
/// let mut doc = PdfDocument::new().title("Quarterly report");
/// for region in &regions {
///     doc = doc.page(Drawing::record(LETTER, |d, size| draw_region(d, size, region)));
/// }
/// let pdf = doc.render().await?;
/// ```
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PdfDocument {
    pages: Vec<Drawing>,
    info: day_spec::PdfInfo,
}

impl PdfDocument {
    /// An empty document; rendering it before adding a page answers `ExportError::Invalid`.
    pub fn new() -> Self {
        Self::default()
    }

    /// Append `drawing` as the next page, at the drawing's size.
    #[must_use]
    pub fn page(mut self, drawing: Drawing) -> Self {
        self.pages.push(drawing);
        self
    }

    /// The document title. Android's writer has no metadata API and ignores it.
    #[must_use]
    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.info.title = Some(title.into());
        self
    }

    /// The document author. Android's writer ignores it, as it does the title.
    #[must_use]
    pub fn author(mut self, author: impl Into<String>) -> Self {
        self.info.author = Some(author.into());
        self
    }

    /// How many pages have been added.
    #[must_use]
    pub fn len(&self) -> usize {
        self.pages.len()
    }

    /// Whether no page has been added yet.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.pages.is_empty()
    }

    /// Render the document through the platform's PDF writer. Await it inside `day::task`.
    #[must_use]
    pub fn render(self) -> day_core::RenderPdf {
        let pages = self
            .pages
            .into_iter()
            .map(|d| day_spec::PdfPage {
                size: d.size,
                ops: d.ops,
            })
            .collect();
        day_core::render_pdf(pages, self.info)
    }
}

// ---------------------------------------------------------------------------
// Reactive<T>: a value, a Signal, or a closure; the generalization of IntoText/IntoFraction.
// ---------------------------------------------------------------------------

/// A parameter that is either a constant or a reactive source. `get()` is a tracked read, so any
/// `Reactive` used inside a canvas draw closure makes that shape re-record when the source changes.
pub enum Reactive<T: Clone + 'static> {
    Const(T),
    Dyn(Rc<dyn Fn() -> T>),
}
impl<T: Clone + 'static> Clone for Reactive<T> {
    fn clone(&self) -> Self {
        match self {
            Reactive::Const(v) => Reactive::Const(v.clone()),
            Reactive::Dyn(f) => Reactive::Dyn(f.clone()),
        }
    }
}
impl<T: Clone + 'static> Reactive<T> {
    pub fn get(&self) -> T {
        match self {
            Reactive::Const(v) => v.clone(),
            Reactive::Dyn(f) => f(),
        }
    }
    pub fn get_untracked(&self) -> T {
        match self {
            Reactive::Const(v) => v.clone(),
            Reactive::Dyn(f) => day_reactive::untrack(|| f()),
        }
    }
}
/// Disjoint-marker conversion (like [`IntoText`]): accepts `T`, `Signal<T>`, an
/// `Animated<T>`, or `Fn() -> T`.
pub trait IntoReactive<T: Clone + 'static, M> {
    fn into_reactive(self) -> Reactive<T>;
}
impl<T: Clone + 'static> IntoReactive<T, StaticMark> for T {
    fn into_reactive(self) -> Reactive<T> {
        Reactive::Const(self)
    }
}
impl<T: Clone + 'static> IntoReactive<T, SignalMark> for Signal<T> {
    fn into_reactive(self) -> Reactive<T> {
        Reactive::Dyn(Rc::new(move || self.get()))
    }
}
impl<T: Clone + 'static, F: Fn() -> T + 'static> IntoReactive<T, FnMark> for F {
    fn into_reactive(self) -> Reactive<T> {
        Reactive::Dyn(Rc::new(self))
    }
}
/// Marker for the [`IntoReactive`] impl of an animated value.
pub struct AnimatedMark;
/// An animated value (`day::motion::Animated`) is a reactive read of itself, so it goes
/// straight into `.opacity(fade)`, `.translation(0.0, lift)` or `.background(tint)`.
impl<T: day_core::tween::Lerp + 'static> IntoReactive<T, AnimatedMark>
    for day_core::motion::Animated<T>
{
    fn into_reactive(self) -> Reactive<T> {
        Reactive::Dyn(Rc::new(move || self.get()))
    }
}

/// Marker for the [`IntoReactive`] impls that convert as they read: a [`Color`](day_spec::Color)
/// where an [`Ink`](day_spec::Ink) is taken, a gradient where a [`Paint`](day_spec::Paint) is,
/// a [`Radius`](crate::Radius) where a [`Corner`](crate::Corner) is, a [`Space`](crate::Space)
/// where a length is. `S` names the source, so each conversion is its own impl and a constant,
/// a signal and a closure of the source all work.
pub struct IntoMark<S>(std::marker::PhantomData<S>);

/// `IntoReactive<target>` for constants, signals and closures of each source type, converting
/// with `Into`.
macro_rules! reactive_into {
    ($target:ty: $($source:ty),+ $(,)?) => {$(
        impl IntoReactive<$target, IntoMark<$source>> for $source {
            fn into_reactive(self) -> Reactive<$target> {
                Reactive::Const(self.into())
            }
        }
        impl IntoReactive<$target, IntoMark<Signal<$source>>> for Signal<$source> {
            fn into_reactive(self) -> Reactive<$target> {
                Reactive::Dyn(Rc::new(move || self.get().into()))
            }
        }
        impl<F: Fn() -> $source + 'static> IntoReactive<$target, IntoMark<fn() -> $source>> for F {
            fn into_reactive(self) -> Reactive<$target> {
                Reactive::Dyn(Rc::new(move || self().into()))
            }
        }
    )+};
}

reactive_into!(day_spec::ImageName: day_spec::VectorName, String);
reactive_into!(day_spec::Ink: day_spec::Color, day_spec::SystemColor);
reactive_into!(
    day_spec::Paint: day_spec::Color,
    day_spec::SystemColor,
    day_spec::Ink,
    day_spec::LinearGradient,
    day_spec::RadialGradient,
    day_spec::ConicGradient,
);
reactive_into!(crate::Corner: f64, crate::Radius);
reactive_into!(f64: crate::Space);
reactive_into!(day_spec::Insets: f64, crate::Space);

/// An animated color goes wherever an ink or a paint does: `.background(fade)`.
impl IntoReactive<day_spec::Ink, IntoMark<day_core::motion::Animated<day_spec::Color>>>
    for day_core::motion::Animated<day_spec::Color>
{
    fn into_reactive(self) -> Reactive<day_spec::Ink> {
        Reactive::Dyn(Rc::new(move || self.get().into()))
    }
}
impl IntoReactive<day_spec::Paint, IntoMark<day_core::motion::Animated<day_spec::Color>>>
    for day_core::motion::Animated<day_spec::Color>
{
    fn into_reactive(self) -> Reactive<day_spec::Paint> {
        Reactive::Dyn(Rc::new(move || self.get().into()))
    }
}
impl IntoReactive<day_spec::Paint, IntoMark<day_core::motion::Animated<day_spec::Ink>>>
    for day_core::motion::Animated<day_spec::Ink>
{
    fn into_reactive(self) -> Reactive<day_spec::Paint> {
        Reactive::Dyn(Rc::new(move || self.get().into()))
    }
}

// ---------------------------------------------------------------------------
// Conformance cases (docs/testing.md)
// ---------------------------------------------------------------------------

/// The canvas's `#[day::test]` cases, next to its constructor.
#[cfg(feature = "conformance")]
pub(crate) mod conformance {
    use day_core::conformance::{Case, Drive};
    use day_reactive::Signal;
    use day_spec::{Cap, Color, Role, Shape, kinds};

    use crate::*;

    /// A canvas with an explicit role, label and a value that follows a signal reports all
    /// three natively, after the value changes too (the showcase gauge's shape). Its value is
    /// also its text, so a drawn readout is checked with `assert_text` like a label.
    #[day_macros::test(day_core)]
    fn canvas_a11y_value() -> Case {
        let level = Signal::new(40.0f64);
        Case::new()
            .proves(kinds::CANVAS)
            .proves_modifier("a11y")
            .page(move || {
                column((
                    canvas(move |d, size| {
                        let w = size.width * level.get() / 100.0;
                        d.fill(
                            Shape::Rect(day_spec::Rect::new(0.0, 0.0, w, size.height)),
                            Color::rgb(0.2, 0.5, 0.9),
                        );
                    })
                    .a11y(move |a| {
                        a.role(Role::Meter)
                            .label("Level")
                            .value(move || format!("{:.0}", level.get()))
                    })
                    .id(day_core::id!(meter))
                    .frame(160.0, 24.0),
                    button("Raise")
                        .action(move || level.set(80.0))
                        .id(day_core::id!(raise)),
                ))
                .spacing(8.0)
            })
            .drive(|d: Drive| async move {
                d.a11y_audit(Some("meter")).await?;
                d.assert_text("meter", "40").await?;
                d.tap("raise").await?;
                d.a11y_audit(Some("meter")).await?;
                d.assert_text("meter", "80").await
            })
    }

    /// Native layout must not turn a canvas into a focus scope with no focusable children.
    #[day_macros::test(day_core)]
    fn canvas_focus_after_layout() -> Case {
        Case::new()
            .proves(kinds::CANVAS)
            .proves_duty("focus")
            .requires(Cap::Snapshot)
            .page(|| {
                column((
                    canvas(|d, size| {
                        d.fill(
                            Shape::Rect(day_spec::Rect::from_size(size)),
                            Color::hex(0x00ff_0000),
                        );
                    })
                    .frame(80.0, 60.0)
                    .id(day_core::id!(painted)),
                    canvas(|_, _| {}).frame(40.0, 40.0).id(day_core::id!(empty)),
                ))
            })
            .drive(|d: Drive| async move {
                // A real rendered frame, rather than a timing delay: requesting focus before
                // ArkUI's first native layout hid its canvas host's loss of focusability.
                d.shot("before-focus").await?;
                d.sample_pixel("painted", 0.5, 0.5, "#ff0000").await?;
                d.focus("painted").await?;
                d.assert_focused("painted", true).await?;
                d.sample_pixel("painted", 0.5, 0.5, "#ff0000").await?;
                d.focus("empty").await?;
                d.assert_focused("empty", true).await
            })
    }

    /// Bitmap origins participate in the whole canvas transform, just like shape coordinates.
    /// Reading the recorded rectangle alone cannot detect a native replay placing it elsewhere.
    #[day_macros::test(day_core)]
    fn canvas_image_transform_and_opacity() -> Case {
        Case::new()
            .proves(kinds::CANVAS)
            .proves_cap(Cap::ImageDecode)
            .requires(Cap::ImageDecode)
            .requires(Cap::Snapshot)
            .page(|| {
                let bitmap = Signal::new(None::<day_core::Bitmap>);
                day_core::decode_image_async(
                    std::sync::Arc::new(crate::image::conformance::RED_BLUE.to_vec()),
                    move |result| bitmap.set(Some(result.expect("decode the fixture PNG"))),
                );
                column((
                    canvas(move |d, size| {
                        d.fill(Shape::Rect(day_spec::Rect::from_size(size)), Color::WHITE);
                        if let Some(image) = bitmap.get() {
                            d.transformed(
                                day_spec::Affine::scale(2.0, 2.0)
                                    .then(day_spec::Affine::rotate(day_spec::Angle::QUARTER))
                                    .then(day_spec::Affine::translate(160.0, 20.0)),
                                |d| {
                                    d.image_with_opacity(
                                        &image,
                                        day_spec::Rect::new(20.0, 10.0, 40.0, 20.0),
                                        0.5,
                                    );
                                },
                            );
                        }
                    })
                    .frame(200.0, 200.0)
                    .id(day_core::id!(canvas_image::painted)),
                    label(move || {
                        if bitmap.get().is_some() {
                            "ready"
                        } else {
                            "loading"
                        }
                    })
                    .id(day_core::id!(canvas_image::state)),
                ))
            })
            .drive(|d: Drive| async move {
                d.assert_text("canvas_image::state", "ready").await?;
                // Rotated and doubled: x=100..140, red y=60..100, blue y=100..140.
                d.sample_pixel("canvas_image::painted", 0.6, 0.4, "#ff8080")
                    .await?;
                d.sample_pixel("canvas_image::painted", 0.6, 0.6, "#8080ff")
                    .await?;
                d.sample_pixel("canvas_image::painted", 0.4, 0.5, "#ffffff")
                    .await?;
                d.sample_pixel("canvas_image::painted", 0.6, 0.2, "#ffffff")
                    .await
            })
    }

    /// A conic gradient turns clockwise from its start angle about the shape's center: with
    /// four hard-edged quarters, each quadrant of the canvas is one color.
    #[day_macros::test(day_core)]
    fn canvas_conic_gradient() -> Case {
        Case::new()
            .proves(kinds::CANVAS)
            .requires(Cap::Snapshot)
            .page(|| {
                canvas(|d, size| {
                    let quarter = |at: f64, color: u32| {
                        [(at, Color::hex(color)), (at + 0.25, Color::hex(color))]
                    };
                    let stops = [
                        quarter(0.0, 0x00ff_0000),
                        quarter(0.25, 0x0000_ff00),
                        quarter(0.5, 0x0000_00ff),
                        quarter(0.75, 0x00ff_ff00),
                    ]
                    .concat();
                    d.fill(
                        Shape::Rect(day_spec::Rect::from_size(size)),
                        day_spec::ConicGradient::centered(day_spec::Angle::ZERO, stops),
                    );
                })
                .frame(100.0, 100.0)
                .id(day_core::id!(canvas_conic::painted))
            })
            .drive(|d: Drive| async move {
                // 0° is +x and the sweep is clockwise, so the first quarter is bottom-right.
                d.sample_pixel("canvas_conic::painted", 0.75, 0.75, "#ff0000")
                    .await?;
                d.sample_pixel("canvas_conic::painted", 0.25, 0.75, "#00ff00")
                    .await?;
                d.sample_pixel("canvas_conic::painted", 0.25, 0.25, "#0000ff")
                    .await?;
                d.sample_pixel("canvas_conic::painted", 0.75, 0.25, "#ffff00")
                    .await
            })
    }

    /// A shadow is cast by what is drawn while it is set, lands at its offset, is not moved by
    /// the canvas transform, and ends with the scope that set it.
    #[day_macros::test(day_core)]
    fn canvas_shadow_offset_and_scope() -> Case {
        Case::new()
            .proves(kinds::CANVAS)
            .requires(Cap::Snapshot)
            .page(|| {
                canvas(|d, size| {
                    d.fill(Shape::Rect(day_spec::Rect::from_size(size)), Color::WHITE);
                    // Drawn at half size under a doubling transform: the box lands on
                    // (30, 20) to (70, 50), and its shadow 20 points below that, not 40.
                    d.transformed(day_spec::Affine::scale(2.0, 2.0), |d| {
                        d.shadowed(
                            day_spec::Shadow::new(Color::hex(0x0000_0000), 2.0).offset(0.0, 20.0),
                            |d| {
                                d.fill(
                                    Shape::Rect(day_spec::Rect::new(15.0, 10.0, 20.0, 15.0)),
                                    Color::hex(0x0000_00ff),
                                );
                            },
                        );
                    });
                    // After the scope: no shadow under this one.
                    d.fill(
                        Shape::Rect(day_spec::Rect::new(130.0, 20.0, 40.0, 30.0)),
                        Color::hex(0x0000_00ff),
                    );
                })
                .frame(200.0, 100.0)
                .id(day_core::id!(canvas_shadow::painted))
            })
            .drive(|d: Drive| async move {
                d.sample_pixel("canvas_shadow::painted", 0.25, 0.35, "#0000ff")
                    .await?;
                d.sample_pixel("canvas_shadow::painted", 0.25, 0.6, "#000000")
                    .await?;
                d.sample_pixel("canvas_shadow::painted", 0.25, 0.85, "#ffffff")
                    .await?;
                d.sample_pixel("canvas_shadow::painted", 0.75, 0.35, "#0000ff")
                    .await?;
                d.sample_pixel("canvas_shadow::painted", 0.75, 0.6, "#ffffff")
                    .await
            })
    }

    /// Multiply and add combine with what the canvas already holds, and the mode ends with the
    /// scope that set it.
    #[day_macros::test(day_core)]
    fn canvas_blend_multiply_and_add() -> Case {
        Case::new()
            .proves(kinds::CANVAS)
            .requires(Cap::Snapshot)
            .page(|| {
                canvas(|d, size| {
                    let third = size.width / 3.0;
                    let band = |i: f64| {
                        Shape::Rect(day_spec::Rect::new(third * i, 0.0, third, size.height))
                    };
                    d.fill(Shape::Rect(day_spec::Rect::from_size(size)), Color::WHITE);
                    // Yellow times cyan is green.
                    d.fill(band(0.0), Color::hex(0x00ff_ff00));
                    d.blended(day_spec::BlendMode::Multiply, |d| {
                        d.fill(band(0.0), Color::hex(0x0000_ffff));
                    });
                    // Red plus blue is magenta.
                    d.fill(band(1.0), Color::hex(0x00ff_0000));
                    d.blended(day_spec::BlendMode::Add, |d| {
                        d.fill(band(1.0), Color::hex(0x0000_00ff));
                    });
                    // Back to normal: blue simply covers yellow.
                    d.fill(band(2.0), Color::hex(0x00ff_ff00));
                    d.fill(band(2.0), Color::hex(0x0000_00ff));
                })
                .frame(150.0, 60.0)
                .id(day_core::id!(canvas_blend::painted))
            })
            .drive(|d: Drive| async move {
                d.sample_pixel("canvas_blend::painted", 0.16, 0.5, "#00ff00")
                    .await?;
                d.sample_pixel("canvas_blend::painted", 0.5, 0.5, "#ff00ff")
                    .await?;
                d.sample_pixel("canvas_blend::painted", 0.84, 0.5, "#0000ff")
                    .await
            })
    }

    /// The picture is the same whoever draws it. The last canvas is larger than a phone's screen,
    /// more than Android draws on the CPU: it has to show all the same.
    #[day_macros::test(day_core)]
    fn canvas_renderers_draw_the_same() -> Case {
        fn halves(d: &mut Draw, size: day_spec::Size) {
            let half = size.width / 2.0;
            d.fill(
                Shape::Rect(day_spec::Rect::from_size(size)),
                Color::hex(0x00ff_0000),
            );
            d.fill(
                Shape::Rect(day_spec::Rect::new(half, 0.0, half, size.height)),
                Color::hex(0x0000_00ff),
            );
        }
        Case::new()
            .proves(kinds::CANVAS)
            .requires(Cap::Snapshot)
            .page(|| {
                column((
                    canvas(halves)
                        .renderer(day_spec::CanvasRenderer::Automatic)
                        .frame(120.0, 40.0)
                        .id(day_core::id!(canvas_renderers::automatic)),
                    canvas(halves)
                        .renderer(day_spec::CanvasRenderer::Gpu)
                        .frame(120.0, 40.0)
                        .id(day_core::id!(canvas_renderers::gpu)),
                    canvas(halves)
                        .renderer(day_spec::CanvasRenderer::Cpu)
                        .frame(120.0, 40.0)
                        .id(day_core::id!(canvas_renderers::cpu)),
                    zstack((canvas(halves)
                        .renderer(day_spec::CanvasRenderer::Cpu)
                        .frame(200.0, 2400.0)
                        .id(day_core::id!(canvas_renderers::tall)),))
                    .frame(200.0, 40.0),
                ))
                .spacing(8.0)
            })
            .drive(|d: Drive| async move {
                for id in [
                    "canvas_renderers::automatic",
                    "canvas_renderers::gpu",
                    "canvas_renderers::cpu",
                    "canvas_renderers::tall",
                ] {
                    let halves = vec![(0.25, 0.5, "#ff0000".into()), (0.75, 0.5, "#0000ff".into())];
                    d.sample_pixels(id, halves, 64).await?;
                }
                Ok(())
            })
    }

    /// Erase removes what the canvas has drawn and shows what lies behind the canvas, not a
    /// black or white hole.
    #[day_macros::test(day_core)]
    fn canvas_blend_erase_shows_behind() -> Case {
        Case::new()
            .proves(kinds::CANVAS)
            .requires(Cap::Snapshot)
            .page(|| {
                zstack((
                    rectangle().fill(Color::hex(0x00ff_0000)),
                    canvas(|d, size| {
                        d.fill(Shape::Rect(day_spec::Rect::from_size(size)), Color::WHITE);
                        d.blended(day_spec::BlendMode::Erase, |d| {
                            d.fill(
                                Shape::Ellipse(day_spec::Rect::new(
                                    size.width / 2.0 - 20.0,
                                    size.height / 2.0 - 20.0,
                                    40.0,
                                    40.0,
                                )),
                                Color::hex(0x0000_ff00),
                            );
                        });
                    })
                    .frame(100.0, 100.0),
                ))
                .id(day_core::id!(canvas_erase::ground))
                .frame(100.0, 100.0)
            })
            .drive(|d: Drive| async move {
                d.sample_pixel("canvas_erase::ground", 0.5, 0.5, "#ff0000")
                    .await?;
                d.sample_pixel("canvas_erase::ground", 0.1, 0.1, "#ffffff")
                    .await
            })
    }

    /// The drawing the export cases render: red left half, blue right half, a white disc in
    /// the middle, and a dark bar across the bottom fifth. Solid colors, so a sample has one
    /// right answer on every toolkit.
    fn export_swatch(d: &mut Draw, size: day_spec::Size) {
        let (w, h) = (size.width, size.height);
        d.fill(
            Shape::Rect(day_spec::Rect::new(0.0, 0.0, w / 2.0, h)),
            Color::hex(0x00ff_0000),
        );
        d.fill(
            Shape::Rect(day_spec::Rect::new(w / 2.0, 0.0, w / 2.0, h)),
            Color::hex(0x0000_00ff),
        );
        d.fill(
            Shape::Ellipse(day_spec::Rect::new(
                w / 2.0 - 15.0,
                h / 2.0 - 15.0,
                30.0,
                30.0,
            )),
            Color::hex(0x00ff_ffff),
        );
        d.fill(
            Shape::Rect(day_spec::Rect::new(0.0, h * 0.8, w, h * 0.2)),
            Color::hex(0x0020_2020),
        );
    }

    /// An exported bitmap shown beside the live canvas reads the same colors in the same places:
    /// the export path and the on-screen path paint with one painter, with the same origin and
    /// orientation (docs/canvas.md "Exporting").
    #[day_macros::test(day_core)]
    fn canvas_export_matches_screen() -> Case {
        let size = day_spec::Size::new(120.0, 80.0);
        Case::new()
            .proves(kinds::CANVAS)
            .proves_cap(Cap::CanvasBitmap)
            .requires(Cap::CanvasBitmap)
            .requires(Cap::Snapshot)
            .page(move || {
                let shown = Signal::new(None::<day_core::Bitmap>);
                day_core::render_bitmap_async(
                    Drawing::record(size, export_swatch).ops().to_vec(),
                    size,
                    2.0,
                    move |result| shown.set(result.ok()),
                );
                column((
                    canvas(export_swatch)
                        .frame(size.width, size.height)
                        .id(day_core::id!(export::live)),
                    keyed(
                        move || shown.get(),
                        move |bitmap| {
                            image(bitmap)
                                .stretch()
                                .frame(size.width, size.height)
                                .id(day_core::id!(export::rendered))
                        },
                    ),
                    label(move || match shown.get() {
                        Some(b) => {
                            let info = b.info();
                            format!(
                                "{}x{}@{}",
                                info.pixels.width, info.pixels.height, info.scale
                            )
                        }
                        None => "rendering".to_string(),
                    })
                    .id(day_core::id!(export::state)),
                ))
                .spacing(8.0)
            })
            .shot("default")
            .drive(|d: Drive| async move {
                // 120 × 80 points at 2× is 240 × 160 pixels that draw back at 120 × 80 points.
                d.assert_text("export::state", "240x160@2").await?;
                d.assert_size("export::rendered", 120.0, 80.0).await?;
                for id in ["export::live", "export::rendered"] {
                    d.sample_pixel(id, 0.15, 0.3, "#ff0000").await?;
                    d.sample_pixel(id, 0.85, 0.3, "#0000ff").await?;
                    d.sample_pixel(id, 0.5, 0.5, "#ffffff").await?;
                    // The bar is at the bottom in both: a flipped export would put it on top.
                    d.sample_pixel(id, 0.5, 0.92, "#202020").await?;
                    d.sample_pixel(id, 0.15, 0.08, "#ff0000").await?;
                }
                Ok(())
            })
    }

    /// What a drawing should show: fractions of a [`BOARD`] and the color there.
    type Samples = Vec<(f64, f64, String)>;

    const BOARD: day_spec::Size = day_spec::Size::new(240.0, 300.0);

    fn hex(c: [f64; 3]) -> String {
        let b = c.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
        format!("#{:02x}{:02x}{:02x}", b[0], b[1], b[2])
    }

    /// `drawing` on screen, then exported, each reading `samples` (in points).
    fn board(
        drawing: impl Fn(&mut Draw, Option<&day_core::Bitmap>) + Clone + 'static,
        samples: Samples,
    ) -> Case {
        Case::new()
            .proves(kinds::CANVAS)
            .requires(Cap::CanvasBitmap)
            .requires(Cap::ImageDecode)
            .requires(Cap::Snapshot)
            .page(move || {
                let tile = Signal::new(None::<day_core::Bitmap>);
                let rendered = Signal::new(None::<day_core::Bitmap>);
                let live = Signal::new(true);
                let recorder = drawing.clone();
                day_core::decode_image_async(
                    std::sync::Arc::new(crate::image::conformance::RED_BLUE.to_vec()),
                    move |result| {
                        let decoded = result.ok();
                        let export = Drawing::record(BOARD, |d, _| recorder(d, decoded.as_ref()));
                        tile.set(decoded);
                        day_core::render_bitmap_async(
                            export.ops().to_vec(),
                            BOARD,
                            2.0,
                            move |result| rendered.set(result.ok()),
                        );
                    },
                );
                let drawing = drawing.clone();
                column((
                    keyed(
                        move || Some((live.get(), rendered.get())),
                        move |(live, bitmap)| {
                            let drawing = drawing.clone();
                            match bitmap {
                                Some(bitmap) if !live => image(bitmap)
                                    .stretch()
                                    .frame(BOARD.width, BOARD.height)
                                    .id(day_core::id!(board::shown))
                                    .any(),
                                _ => canvas(move |d, _| drawing(d, tile.get().as_ref()))
                                    .frame(BOARD.width, BOARD.height)
                                    .id(day_core::id!(board::shown))
                                    .any(),
                            }
                        },
                    ),
                    row((
                        label(move || {
                            if rendered.get().is_some() {
                                "ready"
                            } else {
                                "rendering"
                            }
                        })
                        .id(day_core::id!(board::state)),
                        button("Exported")
                            .action(move || live.set(false))
                            .id(day_core::id!(board::exported)),
                    ))
                    .spacing(8.0),
                ))
                .spacing(4.0)
            })
            .shot("default")
            .drive(move |d: Drive| {
                let samples = samples.clone();
                async move {
                    d.assert_text("board::state", "ready").await?;
                    for exported in [false, true] {
                        if exported {
                            d.tap("board::exported").await?;
                            d.shot("exported").await?;
                        }
                        let points = samples
                            .iter()
                            .map(|(x, y, c)| (x / BOARD.width, y / BOARD.height, c.clone()))
                            .collect();
                        d.sample_pixels("board::shown", points, 28).await?;
                    }
                    Ok(())
                }
            })
    }

    /// One drawing of the operations toolkits have disagreed on: a styled stroke in a stamp, a
    /// dashed gradient stroke, gradient and translucent stamps, an arc in a wide rectangle, the
    /// default butt cap, a filled arc, a corner radius past half the height, a line break in a
    /// line of text, and a faded emoji.
    #[day_macros::test(day_core)]
    fn canvas_same_picture_everywhere() -> Case {
        use day_spec::{Angle, LineCap, LinearGradient, Point, Rect, StrokeStyle, UnitPoint};
        const INK: &str = "#2463eb";
        const PAPER: &str = "#ffffff";
        const RED: &str = "#ff0000";
        const BLUE: &str = "#0000ff";
        let drawing = |d: &mut Draw, _: Option<&day_core::Bitmap>| {
            let ink = Color::hex(0x0024_63eb);
            let halves = || {
                let (red, blue) = (Color::hex(0x00ff_0000), Color::hex(0x0000_00ff));
                LinearGradient::new(
                    UnitPoint::LEADING,
                    UnitPoint::TRAILING,
                    [(0.0, red), (0.5, red), (0.5, blue), (1.0, blue)],
                )
            };
            let at = |y: f64, step: f64| -> Vec<Point> {
                (0..3)
                    .map(|i| Point::new(30.0 + f64::from(i) * step, y))
                    .collect()
            };
            d.fill(Shape::Rect(Rect::from_size(BOARD)), Color::WHITE);
            // Three round-capped slashes.
            d.stamp_styled(
                Shape::Line(Point::new(-12.0, 12.0), Point::new(12.0, -12.0)),
                at(22.0, 60.0),
                ink,
                StrokeStyle::round(12.0),
            );
            // Dots along a line, the gradient running over the whole of it.
            d.stroke_styled(
                Shape::Line(Point::new(10.0, 60.0), Point::new(230.0, 60.0)),
                halves(),
                StrokeStyle {
                    width: 16.0,
                    cap: LineCap::Round,
                    dash: vec![1.0, 29.0],
                    ..Default::default()
                },
            );
            // Three squares, the gradient whole in each.
            d.stamp(
                Shape::Rect(Rect::new(-20.0, -15.0, 40.0, 30.0)),
                at(95.0, 60.0),
                halves(),
            );
            // The upper half of a wide ellipse.
            d.stroke(
                Shape::Arc {
                    rect: Rect::new(10.0, 130.0, 220.0, 40.0),
                    start: Angle::HALF,
                    sweep: Angle::HALF,
                },
                ink,
                6.0,
            );
            // Butt caps: neither the line nor the arc reaches past its ends.
            d.stroke(
                Shape::Line(Point::new(30.0, 200.0), Point::new(90.0, 200.0)),
                ink,
                20.0,
            );
            d.stroke(
                Shape::Arc {
                    rect: Rect::new(140.0, 185.0, 40.0, 40.0),
                    start: Angle::HALF,
                    sweep: Angle::HALF,
                },
                ink,
                16.0,
            );
            // Three translucent squares, darker where two of them meet.
            d.stamp(
                Shape::Rect(Rect::new(-15.0, -15.0, 30.0, 30.0)),
                at(250.0, 20.0),
                Color::BLACK.with_alpha(0.5),
            );
            // Too large a radius rounds the ends, and leaves the long sides straight.
            d.fill(
                Shape::RoundedRect(Rect::new(200.0, 80.0, 36.0, 108.0), 90.0),
                ink,
            );
            // The break is a space, so the block is on the first line.
            d.text(
                "I\n\u{2588}",
                Point::new(200.0, 196.0),
                TextStyle {
                    size: 16.0,
                    color: ink.into(),
                    ..Default::default()
                },
            );
            // An emoji fades with its text, here to almost nothing.
            d.text(
                "\u{1f600}",
                Point::new(215.0, 250.0),
                TextStyle {
                    size: 32.0,
                    color: ink.with_alpha(0.02).into(),
                    anchor: day_spec::TextAnchor::CENTERED,
                    ..Default::default()
                },
            );
            // A filled arc is the piece its chord cuts off.
            d.fill(
                Shape::Arc {
                    rect: Rect::new(150.0, 230.0, 40.0, 40.0),
                    start: Angle::ZERO,
                    sweep: Angle::HALF,
                },
                ink,
            );
        };
        let samples = [
            (150.0, 22.0, INK),
            (30.0, 22.0, INK),
            // Inside the round end of the last slash, past where a butt end would stop.
            (164.5, 7.5, INK),
            (40.5, 60.0, RED),
            (25.5, 60.0, PAPER),
            (220.5, 60.0, BLUE),
            (80.0, 95.0, RED),
            (100.0, 95.0, BLUE),
            (140.0, 95.0, RED),
            (160.0, 95.0, BLUE),
            (120.0, 130.0, INK),
            (42.2, 135.9, INK),
            (197.8, 135.9, INK),
            (120.0, 170.0, PAPER),
            (86.0, 200.0, INK),
            (95.0, 200.0, PAPER),
            (25.0, 200.0, PAPER),
            (160.0, 185.0, INK),
            (140.0, 209.0, PAPER),
            (180.0, 209.0, PAPER),
            (20.0, 250.0, "#808080"),
            (40.0, 250.0, "#404040"),
            (80.0, 250.0, "#808080"),
            (170.0, 262.0, INK),
            (170.0, 238.0, PAPER),
            (202.0, 101.0, INK),
            (201.5, 82.5, PAPER),
            (206.0, 226.0, PAPER),
            (215.0, 250.0, PAPER),
        ];
        board(
            drawing,
            samples.map(|(x, y, c)| (x, y, c.to_owned())).to_vec(),
        )
    }

    /// The mode that stands in for `mode` on this device (docs/canvas.md "Toolkit support"):
    /// Android has the last six from API 29.
    fn stand_in(mode: day_spec::BlendMode) -> day_spec::BlendMode {
        use day_spec::BlendMode as B;
        static API: std::sync::OnceLock<Option<u32>> = std::sync::OnceLock::new();
        let api = API.get_or_init(|| {
            if !cfg!(target_os = "android") {
                return None;
            }
            let sdk = std::process::Command::new("/system/bin/getprop")
                .arg("ro.build.version.sdk")
                .output()
                .ok()?;
            String::from_utf8(sdk.stdout).ok()?.trim().parse().ok()
        });
        if api.is_none_or(|api| api >= 29) {
            return mode;
        }
        match mode {
            B::ColorDodge => B::Add,
            B::ColorBurn => B::Darken,
            B::HardLight | B::SoftLight => B::Overlay,
            B::Difference | B::Exclusion => B::Normal,
            _ => mode,
        }
    }

    /// The W3C formula of a separable blend mode, for opaque colors.
    fn blended(mode: day_spec::BlendMode, under: [f64; 3], over: [f64; 3]) -> [f64; 3] {
        use day_spec::BlendMode as B;
        let hard = |b: f64, s: f64| {
            if s <= 0.5 {
                2.0 * b * s
            } else {
                1.0 - 2.0 * (1.0 - b) * (1.0 - s)
            }
        };
        std::array::from_fn(|i| {
            let (b, s) = (under[i], over[i]);
            match mode {
                B::ColorDodge => (b / (1.0 - s)).min(1.0),
                B::ColorBurn => 1.0 - ((1.0 - b) / s).min(1.0),
                B::HardLight => hard(b, s),
                B::Overlay => hard(s, b),
                B::SoftLight if s <= 0.5 => b - (1.0 - 2.0 * s) * b * (1.0 - b),
                B::SoftLight => {
                    let d = if b <= 0.25 {
                        ((16.0 * b - 12.0) * b + 4.0) * b
                    } else {
                        b.sqrt()
                    };
                    b + (2.0 * s - 1.0) * (d - b)
                }
                B::Difference => (b - s).abs(),
                B::Exclusion => b + s - 2.0 * b * s,
                B::Multiply => b * s,
                B::Screen => b + s - b * s,
                B::Darken => b.min(s),
                B::Lighten => b.max(s),
                B::Add => (b + s).min(1.0),
                B::Normal | B::Erase => s,
            }
        })
    }

    /// Layers (faded, masked, recolored, blurred, casting a shadow), a clip turned inside out, a
    /// tiled image, and every blend mode that has a formula.
    #[day_macros::test(day_core)]
    fn canvas_layers_filters_and_modes() -> Case {
        use day_spec::{
            BlendMode, ColorMatrix, LayerStyle, LinearGradient, Rect, Shadow, UnitPoint,
        };
        const UNDER: [f64; 3] = [0.6, 0.4, 0.2];
        const OVER: [f64; 3] = [0.4, 0.6, 0.8];
        let modes = || {
            BlendMode::ALL
                .into_iter()
                .filter(|m| *m != BlendMode::Erase)
                .enumerate()
                .map(|(i, m)| {
                    let (col, row) = ((i % 7) as f64, (i / 7) as f64);
                    (
                        m,
                        Rect::new(8.0 + col * 32.0, 200.0 + row * 34.0, 28.0, 30.0),
                    )
                })
        };
        let drawing = move |d: &mut Draw, tile: Option<&day_core::Bitmap>| {
            let rect = |x, y, w, h| Shape::Rect(Rect::new(x, y, w, h));
            let green = Color::hex(0x0000_ff00);
            d.fill(Shape::Rect(Rect::from_size(BOARD)), Color::WHITE);
            // Two overlapping squares fade as one.
            d.layer(LayerStyle::opacity(0.5), |d| {
                d.fill(rect(8.0, 8.0, 30.0, 30.0), Color::BLACK);
                d.fill(rect(22.0, 8.0, 30.0, 30.0), Color::BLACK);
            });
            // A mask, solid on the left and clear on the right; the white behind stays.
            let solid_left = LinearGradient::new(
                UnitPoint::LEADING,
                UnitPoint::TRAILING,
                [
                    (0.0, Color::BLACK),
                    (0.5, Color::BLACK),
                    (0.5, Color::CLEAR),
                    (1.0, Color::CLEAR),
                ],
            );
            d.masked(
                |m| m.fill(rect(60.0, 8.0, 40.0, 30.0), solid_left),
                |d| d.fill(rect(60.0, 4.0, 40.0, 38.0), green),
            );
            // Everything but the disc.
            d.save();
            d.clip_out(&Shape::Ellipse(Rect::new(118.0, 13.0, 20.0, 20.0)));
            d.fill(rect(108.0, 8.0, 40.0, 30.0), Color::hex(0x00ff_0000));
            d.restore();
            // A layer's colors turned to their negative, and to gray.
            d.layer(LayerStyle::colors(ColorMatrix::INVERT), |d| {
                d.fill(rect(156.0, 8.0, 32.0, 30.0), Color::hex(0x00ff_ff00));
            });
            d.layer(LayerStyle::colors(ColorMatrix::grayscale()), |d| {
                d.fill(rect(196.0, 8.0, 32.0, 30.0), green);
            });
            // A blurred bar: half as dark at its old edge, gone three deviations out.
            d.layer(LayerStyle::blur(8.0), |d| {
                d.fill(rect(40.0, 60.0, 160.0, 30.0), Color::BLACK);
            });
            // The blur is in canvas points whatever the transform.
            d.transformed(day_spec::Affine::scale(4.0, 4.0), |d| {
                d.layer(LayerStyle::blur(8.0), |d| {
                    d.fill(rect(10.0, 27.0, 40.0, 7.5), Color::BLACK);
                });
            });
            // A layer casts one shadow, of everything in it.
            d.shadowed(Shadow::new(Color::BLACK, 0.0).offset(0.0, 16.0), |d| {
                d.layer(LayerStyle::default(), |d| {
                    d.fill(rect(8.0, 152.0, 24.0, 12.0), green);
                    d.fill(rect(26.0, 152.0, 24.0, 12.0), green);
                });
            });
            // Three copies across and two down, cut off by the rectangle's edges.
            if let Some(tile) = tile {
                d.image_tiled(
                    tile,
                    Rect::new(100.0, 152.0, 50.0, 30.0),
                    day_spec::Size::new(20.0, 20.0),
                );
            }
            for (mode, r) in modes() {
                d.fill(Shape::Rect(r), Color::rgb(UNDER[0], UNDER[1], UNDER[2]));
                d.blended(mode, |d| {
                    d.fill(Shape::Rect(r), Color::rgb(OVER[0], OVER[1], OVER[2]));
                });
            }
        };
        let mut samples: Samples = [
            (15.0, 23.0, "#808080"),
            (30.0, 23.0, "#808080"),
            (70.0, 23.0, "#00ff00"),
            (90.0, 23.0, "#ffffff"),
            (70.0, 6.0, "#ffffff"),
            (112.0, 12.0, "#ff0000"),
            (128.0, 23.0, "#ffffff"),
            (172.0, 23.0, "#0000ff"),
            (212.0, 23.0, "#b6b6b6"),
            (120.0, 75.0, "#000000"),
            (40.0, 75.0, "#808080"),
            (24.0, 75.0, "#ffffff"),
            (120.0, 123.0, "#000000"),
            (40.0, 123.0, "#808080"),
            (24.0, 123.0, "#ffffff"),
            (29.0, 158.0, "#00ff00"),
            (12.0, 174.0, "#000000"),
            (29.0, 174.0, "#000000"),
            (60.0, 174.0, "#ffffff"),
            (104.0, 160.0, "#ff0000"),
            (116.0, 160.0, "#0000ff"),
            (124.0, 160.0, "#ff0000"),
            (144.0, 178.0, "#ff0000"),
            (156.0, 160.0, "#ffffff"),
            (124.0, 186.0, "#ffffff"),
        ]
        .map(|(x, y, c)| (x, y, c.to_owned()))
        .to_vec();
        samples.extend(modes().map(|(m, r)| {
            let color = blended(stand_in(m), UNDER, OVER);
            (r.center().x, r.center().y, hex(color))
        }));
        board(drawing, samples)
    }

    /// What a toolkit's shortcuts can get wrong: figures a cache could take for each other, a
    /// layer in a faded layer, shadows of things off the canvas, clips turned inside out over an
    /// overlap and at a tiny scale, clips to an arc and to a line, and gradients that repeat with
    /// room at their ends.
    #[day_macros::test(day_core)]
    fn canvas_clips_and_nested_layers() -> Case {
        use day_spec::{
            Affine, Angle, ColorMatrix, ConicGradient, LayerStyle, LinearGradient, Path, Point,
            Rect, Shadow, UnitPoint,
        };
        const PAPER: &str = "#ffffff";
        const RED: &str = "#ff0000";
        const BLUE: &str = "#0000ff";
        const GRAY: &str = "#808080";
        let rect = |x, y, w, h| Shape::Rect(Rect::new(x, y, w, h));
        let square = |x: f64, y: f64| {
            let at = |dx, dy| Point::new(x + dx, y + dy);
            Shape::Polygon(vec![
                at(0.0, 0.0),
                at(20.0, 0.0),
                at(20.0, 20.0),
                at(0.0, 20.0),
            ])
        };
        // Two squares picked for their keys, which a painter that kept them in single precision
        // would find equal.
        let twins = [square(100.375, 8.0), square(181.375, 10.0)];
        let keys = twins.each_ref().map(day_spec::geometry_key);
        assert_ne!(keys[0].to_bits(), keys[1].to_bits());
        assert_eq!((keys[0] as f32).to_bits(), (keys[1] as f32).to_bits());
        let drawing = move |d: &mut Draw, _: Option<&day_core::Bitmap>| {
            let (red, blue) = (Color::hex(0x00ff_0000), Color::hex(0x0000_00ff));
            let [first, second] = &twins;
            d.fill(Shape::Rect(Rect::from_size(BOARD)), Color::WHITE);
            d.fill(first.clone(), red);
            d.fill(second.clone(), blue);
            d.transformed(Affine::translate(0.0, 28.0), |d| {
                d.clipped(first.clone(), |d| d.fill(rect(0.0, 0.0, 240.0, 40.0), red));
                d.clipped(second.clone(), |d| {
                    d.fill(rect(0.0, 0.0, 240.0, 40.0), blue);
                });
            });
            // A layer that does nothing, in one that fades: still one fade for both squares.
            d.layer(LayerStyle::opacity(0.5), |d| {
                d.layer(LayerStyle::default(), |d| {
                    d.fill(rect(8.0, 8.0, 30.0, 24.0), Color::BLACK);
                    d.fill(rect(28.0, 8.0, 30.0, 24.0), Color::BLACK);
                });
            });
            // Off the canvas, and seen only by the shadow, and by the shadow of a shadow.
            let shadow = |dx, dy| Shadow::new(blue, 0.0).offset(dx, dy);
            d.shadowed(shadow(40.0, 0.0), |d| {
                d.fill(rect(-30.0, 270.0, 10.0, 10.0), red);
            });
            d.shadowed(shadow(40.0, 0.0), |d| {
                d.layer(LayerStyle::default(), |d| {
                    d.shadow(shadow(10.0, 0.0));
                    d.fill(rect(-35.0, 64.0, 10.0, 10.0), red);
                });
            });
            // The same through a filter that changes nothing, from three sides.
            for (dx, dy, x, y) in [
                (40.0, 0.0, -30.0, 80.0),
                (-40.0, 0.0, 260.0, 80.0),
                (0.0, 110.0, 100.0, -30.0),
            ] {
                d.shadowed(shadow(dx, dy), |d| {
                    d.layer(LayerStyle::colors(ColorMatrix::IDENTITY), |d| {
                        d.fill(rect(x, y, 10.0, 10.0), red);
                    });
                });
            }
            // Everything but two squares that overlap, in units of a thousandth of a point.
            d.transformed(Affine::scale(0.001, 0.001), |d| {
                let (a, b) = (
                    rect(20.0e3, 100.0e3, 24.0e3, 24.0e3),
                    rect(32.0e3, 108.0e3, 24.0e3, 24.0e3),
                );
                d.clip_out(&Shape::Path(Path {
                    segs: [a.to_path().segs, b.to_path().segs].concat(),
                    rule: day_spec::FillRule::NonZero,
                }));
                d.fill(rect(4.0e3, 96.0e3, 232.0e3, 40.0e3), red);
            });
            // The lower half of an ellipse, an arc with nothing in it, and the box of a line.
            let arc = |x, w, sweep| Shape::Arc {
                rect: Rect::new(x, 142.0, w, 40.0),
                start: Angle::ZERO,
                sweep,
            };
            let line = Shape::Line(Point::new(170.0, 142.0), Point::new(230.0, 182.0));
            for clip in [
                arc(10.0, 80.0, Angle::HALF),
                arc(110.0, 40.0, Angle::ZERO),
                line,
            ] {
                d.clipped(clip, |d| d.fill(rect(0.0, 138.0, 240.0, 48.0), blue));
            }
            // Twice over, each run flat for a quarter of its length at both ends.
            let stops = [(0.25, red), (0.75, blue)];
            let ramp = LinearGradient::new(UnitPoint::LEADING, UnitPoint::TRAILING, stops);
            d.fill(rect(8.0, 190.0, 160.0, 20.0), ramp.clone().repeated(2));
            d.fill(rect(8.0, 214.0, 160.0, 20.0), ramp.mirrored(2));
            d.fill(
                Shape::Ellipse(Rect::new(184.0, 190.0, 48.0, 48.0)),
                ConicGradient::centered(Angle::ZERO, stops).repeated(2),
            );
            // No height, no text.
            let style = TextStyle {
                size: 32.0,
                ..Default::default()
            };
            d.text_in("\u{2588}\u{2588}", Rect::new(10.0, 244.0, 80.0, 0.0), style);
        };
        let samples = [
            (110.4, 18.0, RED),
            (191.4, 20.0, BLUE),
            (110.4, 46.0, RED),
            (191.4, 48.0, BLUE),
            (150.0, 48.0, PAPER),
            (16.0, 20.0, GRAY),
            (33.0, 20.0, GRAY),
            (50.0, 20.0, GRAY),
            (10.0, 69.0, BLUE),
            (20.0, 69.0, BLUE),
            (32.0, 69.0, PAPER),
            (15.0, 275.0, BLUE),
            (15.0, 85.0, BLUE),
            (225.0, 85.0, BLUE),
            (105.0, 85.0, BLUE),
            (60.0, 85.0, PAPER),
            (24.0, 104.0, PAPER),
            (38.0, 116.0, PAPER),
            (52.0, 128.0, PAPER),
            (10.0, 116.0, RED),
            (62.0, 104.0, RED),
            (200.0, 116.0, RED),
            (50.0, 172.0, BLUE),
            (50.0, 152.0, PAPER),
            (13.0, 179.0, PAPER),
            (130.0, 162.0, PAPER),
            (112.0, 145.0, PAPER),
            (180.0, 176.0, BLUE),
            (165.0, 160.0, PAPER),
            (13.0, 200.0, RED),
            (80.0, 200.0, BLUE),
            (96.0, 200.0, RED),
            (160.0, 200.0, BLUE),
            (13.0, 224.0, RED),
            (80.0, 224.0, BLUE),
            (96.0, 224.0, BLUE),
            (160.0, 224.0, RED),
            // At 20, 160, 200 and 340 degrees.
            (224.9, 220.2, RED),
            (191.1, 220.2, BLUE),
            (191.1, 207.8, RED),
            (224.9, 207.8, BLUE),
            (18.0, 262.0, PAPER),
        ];
        board(
            drawing,
            samples.map(|(x, y, c)| (x, y, c.to_owned())).to_vec(),
        )
    }

    /// Curved/path clips must retain their geometry and the transform at clipping time.
    /// The PNG round trip must preserve transparent pixels outside that geometry too.
    #[day_macros::test(day_core)]
    fn canvas_clip_transform_png() -> Case {
        fn swatch(d: &mut Draw, _: day_spec::Size) {
            use day_spec::{Point, Rect};
            // An empty data series must leave the transparent corners untouched.
            d.stamp(
                Shape::Rect(Rect::new(0.0, 0.0, 120.0, 100.0)),
                vec![],
                Color::BLACK,
            );
            d.transformed(day_geometry::Affine::translate(20.0, 10.0), |d| {
                d.clipped(Shape::Ellipse(Rect::new(0.0, 0.0, 80.0, 80.0)), |d| {
                    d.fill(
                        Shape::Rect(Rect::new(-20.0, -10.0, 160.0, 120.0)),
                        Color::hex(0x00ff_0000),
                    );
                    let triangle = PathBuilder::new()
                        .move_to(Point::new(40.0, 0.0))
                        .line_to(Point::new(80.0, 80.0))
                        .line_to(Point::new(0.0, 80.0))
                        .close()
                        .build();
                    d.clipped(triangle, |d| {
                        d.transformed(day_geometry::Affine::translate(-20.0, -10.0), |d| {
                            d.fill(
                                Shape::Rect(Rect::new(0.0, 0.0, 120.0, 100.0)),
                                Color::hex(0x0000_00ff),
                            );
                        });
                    });
                });
            });
            // Restoring must remove both clips and transforms.
            d.fill(
                Shape::Rect(day_spec::Rect::new(0.0, 90.0, 120.0, 10.0)),
                Color::hex(0x0000_ff00),
            );
        }
        Case::new()
            .proves(kinds::CANVAS)
            .proves_cap(Cap::ImageEncode)
            .requires(Cap::CanvasBitmap)
            .requires(Cap::ImageEncode)
            .requires(Cap::Snapshot)
            .page(|| {
                let decoded = Signal::new(None::<day_core::Bitmap>);
                let status = Signal::new("rendering".to_string());
                day_core::task(async move {
                    let result = Drawing::record(day_spec::Size::new(120.0, 100.0), swatch)
                        .to_png(2.0)
                        .await;
                    match result {
                        Ok(bytes) => match day_core::decode_image(std::sync::Arc::new(bytes)).await
                        {
                            Ok(bitmap) => {
                                decoded.set(Some(bitmap));
                                status.set("ready".into());
                            }
                            Err(e) => status.set(format!("decode: {e}")),
                        },
                        Err(e) => status.set(format!("export: {e}")),
                    }
                });
                column((
                    canvas(swatch)
                        .frame(120.0, 100.0)
                        .id(day_core::id!(clip_png::live)),
                    keyed(
                        move || decoded.get(),
                        |bitmap| {
                            image(bitmap)
                                .stretch()
                                .frame(120.0, 100.0)
                                .id(day_core::id!(clip_png::decoded))
                        },
                    ),
                    label(move || status.get()).id(day_core::id!(clip_png::state)),
                ))
                .background(Color::WHITE)
            })
            .drive(|d: Drive| async move {
                d.assert_text("clip_png::state", "ready").await?;
                for id in ["clip_png::live", "clip_png::decoded"] {
                    d.sample_pixel(id, 0.2, 0.14, "#ffffff").await?;
                    d.sample_pixel(id, 0.24, 0.5, "#ff0000").await?;
                    d.sample_pixel(id, 0.5, 0.6, "#0000ff").await?;
                    d.sample_pixel(id, 0.1, 0.95, "#00ff00").await?;
                }
                Ok(())
            })
    }

    /// A PDF where the platform has a writer, and `Unsupported` where it has none: the bytes are
    /// a PDF file, and a toolkit without the cap never pretends otherwise.
    #[day_macros::test(day_core)]
    fn canvas_pdf_document() -> Case {
        Case::headless().run(|t: Drive| async move {
            let page = |w, h| Drawing::record(day_spec::Size::new(w, h), export_swatch);
            let result = PdfDocument::new()
                .title("Conformance")
                .author("Day")
                .page(page(612.0, 792.0))
                .page(page(300.0, 200.0))
                .render()
                .await;
            if !canvas_exports().pdf {
                return t.check_eq(result.err(), Some(day_spec::ExportError::Unsupported));
            }
            let pdf = match result {
                Ok(pdf) => pdf,
                Err(e) => return t.check(false, &format!("the PDF did not render: {e}")),
            };
            t.check(
                pdf.starts_with(b"%PDF-"),
                "the bytes do not start with %PDF-",
            )?;
            let tail = String::from_utf8_lossy(&pdf[pdf.len().saturating_sub(64)..]).to_string();
            t.check(tail.contains("%%EOF"), "the PDF has no %%EOF trailer")?;
            // An empty document is not a PDF of two pages: each page carries its own content.
            t.check(
                pdf.len() > 400,
                &format!("a {} byte PDF is too small", pdf.len()),
            )
        })
    }

    /// A rendered bitmap is a `Bitmap` like any decode: it reports the export scale and the
    /// rounded-up pixel size, and encodes to PNG where the toolkit encodes PNG.
    #[day_macros::test(day_core)]
    fn canvas_export_scale_and_png() -> Case {
        Case::headless().run(|t: Drive| async move {
            let drawing = Drawing::record(day_spec::Size::new(50.5, 20.0), export_swatch);
            let result = drawing.to_bitmap(3.0).await;
            if !canvas_exports().bitmap {
                return t.check_eq(result.err(), Some(day_spec::ExportError::Unsupported));
            }
            let bitmap = match result {
                Ok(b) => b,
                Err(e) => return t.check(false, &format!("the bitmap did not render: {e}")),
            };
            let info = bitmap.info();
            t.check_eq(info.pixels, day_spec::Size::new(152.0, 60.0))?;
            t.check_eq(info.scale, 3.0)?;
            if !canvas_exports().png() {
                return Ok(());
            }
            match drawing.to_png(1.0).await {
                Ok(png) => t.check_eq(
                    day_spec::ImageFormat::sniff(&png),
                    Some(day_spec::ImageFormat::Png),
                ),
                Err(e) => t.check(false, &format!("the PNG did not encode: {e}")),
            }
        })
    }
}

#[cfg(test)]
mod arc_tests {
    use super::PathBuilder;
    use day_spec::{PathSeg, Point};

    /// Walk a built path, sampling every cubic densely, and hand back the points.
    fn sample(segs: &[PathSeg], per_seg: usize) -> Vec<Point> {
        let mut out = Vec::new();
        let mut cur = Point::ZERO;
        for seg in segs {
            match seg {
                PathSeg::Move(p) | PathSeg::Line(p) => {
                    cur = *p;
                    out.push(cur);
                }
                PathSeg::Cubic(c1, c2, p) => {
                    for i in 1..=per_seg {
                        let t = i as f64 / per_seg as f64;
                        let u = 1.0 - t;
                        // de Casteljau, written out: the cubic Bernstein basis.
                        out.push(Point::new(
                            u * u * u * cur.x
                                + 3.0 * u * u * t * c1.x
                                + 3.0 * u * t * t * c2.x
                                + t * t * t * p.x,
                            u * u * u * cur.y
                                + 3.0 * u * u * t * c1.y
                                + 3.0 * u * t * t * c2.y
                                + t * t * t * p.y,
                        ));
                    }
                    cur = *p;
                }
                PathSeg::Quad(..) | PathSeg::Close => {}
            }
        }
        out
    }

    /// The property that matters: every point of the emitted curve is on the circle. Pinning the
    /// control points instead would pin the construction rather than the result, and it is the
    /// result a rasterizer draws.
    #[test]
    fn an_arc_stays_on_its_circle() {
        let c = Point::new(100.0, 50.0);
        let r = 40.0;
        for sweep in [15.0_f64, 90.0, 180.0, 359.0, -90.0, -270.0] {
            let path = PathBuilder::new()
                .arc_to(
                    c,
                    r,
                    day_spec::Angle::deg(30.0),
                    day_spec::Angle::deg(sweep),
                )
                .build();
            let day_spec::Shape::Path(p) = path else {
                panic!("arc_to builds a path")
            };
            let worst = sample(&p.segs, 24)
                .iter()
                .map(|q| ((q.x - c.x).powi(2) + (q.y - c.y).powi(2)).sqrt() - r)
                .fold(0.0f64, |m, e| m.max(e.abs()));
            // The known peak for a cubic quarter-circle, with a little headroom. The assertion
            // uses the real figure rather than a loose one so that a future change that split the
            // sweep differently or got a handle length wrong is noticed here.
            assert!(worst < r * 2.8e-4, "sweep {sweep}: off by {worst}");
            // ...and it is that good rather than accidentally better: a construction that
            // silently started flattening to line segments would pass a one-sided bound.
            if sweep.abs() >= 90.0 {
                assert!(
                    worst > r * 1e-6,
                    "sweep {sweep}: suspiciously exact ({worst})"
                );
            }
        }
    }

    /// Degrees, 0 = +x, positive clockwise, the same convention `Shape::Arc` and `circle` use.
    /// A wrong sign here is the kind of thing that only shows up as a donut drawn inside out.
    #[test]
    fn arc_endpoints_follow_the_clockwise_degree_convention() {
        let c = Point::new(0.0, 0.0);
        let near = |a: Point, b: Point| (a.x - b.x).abs() < 1e-9 && (a.y - b.y).abs() < 1e-9;
        let ends = |start: f64, sweep: f64| {
            let day_spec::Shape::Path(p) = PathBuilder::new()
                .arc_to(
                    c,
                    10.0,
                    day_spec::Angle::deg(start),
                    day_spec::Angle::deg(sweep),
                )
                .build()
            else {
                panic!()
            };
            let pts = sample(&p.segs, 1);
            (*pts.first().unwrap(), *pts.last().unwrap())
        };
        // 0° is +x; a quarter turn clockwise lands on +y, which is down in canvas space.
        let (a, b) = ends(0.0, 90.0);
        assert!(near(a, Point::new(10.0, 0.0)), "{a:?}");
        assert!(near(b, Point::new(0.0, 10.0)), "{b:?}");
        // …and the same quarter counter-clockwise lands on -y.
        let (_, b) = ends(0.0, -90.0);
        assert!(near(b, Point::new(0.0, -10.0)), "{b:?}");
    }

    /// A rounded rectangle is a contour of its own: a frame with a rounded hole is two of them,
    /// the inner one cut out by the even-odd rule.
    #[test]
    fn a_rounded_rect_contour_opens_and_closes_its_own_subpath() {
        use day_spec::{CornerRadii, FillRule, Rect};
        let day_spec::Shape::Path(p) = PathBuilder::new()
            .rule(FillRule::EvenOdd)
            .rounded_rect(Rect::new(0.0, 0.0, 40.0, 40.0), CornerRadii::uniform(8.0))
            .rounded_rect(Rect::new(10.0, 10.0, 20.0, 20.0), CornerRadii::top(4.0))
            .build()
        else {
            panic!("a path")
        };
        let moves = p
            .segs
            .iter()
            .filter(|s| matches!(s, PathSeg::Move(_)))
            .count();
        let closes = p
            .segs
            .iter()
            .filter(|s| matches!(s, PathSeg::Close))
            .count();
        assert_eq!((moves, closes), (2, 2));
        assert_eq!(p.rule, FillRule::EvenOdd);
    }

    /// An arc joins what came before, which is why it is a segment and not a shape.
    #[test]
    fn an_arc_joins_the_current_subpath_but_starts_a_fresh_one_after_close() {
        let c = Point::new(0.0, 0.0);
        let segs = |b: PathBuilder| {
            let day_spec::Shape::Path(p) = b.build() else {
                panic!()
            };
            p.segs
        };
        // Nothing before it: the arc opens the subpath.
        let s = segs(PathBuilder::new().arc_to(
            c,
            5.0,
            day_spec::Angle::deg(0.0),
            day_spec::Angle::deg(90.0),
        ));
        std::assert_matches!(s[0], PathSeg::Move(_), "{:?}", s[0]);
        // Something before it: the arc is reached by a line, so the figure is one contour.
        let s = segs(PathBuilder::new().move_to(Point::new(9.0, 9.0)).arc_to(
            c,
            5.0,
            day_spec::Angle::deg(0.0),
            day_spec::Angle::deg(90.0),
        ));
        std::assert_matches!(s[1], PathSeg::Line(_), "{:?}", s[1]);
        // After a close there is no current point, so it opens a new subpath rather than drawing
        // a stray line back from wherever the last contour ended.
        let s = segs(
            PathBuilder::new()
                .move_to(Point::new(9.0, 9.0))
                .line_to(Point::new(1.0, 1.0))
                .close()
                .arc_to(
                    c,
                    5.0,
                    day_spec::Angle::deg(0.0),
                    day_spec::Angle::deg(90.0),
                ),
        );
        std::assert_matches!(s[3], PathSeg::Move(_), "{:?}", s[3]);
        // A degenerate arc still reaches its start point and emits no curve.
        let s = segs(PathBuilder::new().arc_to(
            c,
            5.0,
            day_spec::Angle::deg(0.0),
            day_spec::Angle::deg(0.0),
        ));
        assert_eq!(s.len(), 1);
        let s = segs(PathBuilder::new().arc_to(
            c,
            0.0,
            day_spec::Angle::deg(0.0),
            day_spec::Angle::deg(90.0),
        ));
        assert_eq!(s.len(), 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every character one unit wide.
    fn lines(text: &str, width: usize, most: usize) -> Vec<String> {
        wrap(text, width as f64, most, |s| s.chars().count() as f64)
    }

    #[test]
    fn text_breaks_between_words_and_at_line_breaks() {
        assert_eq!(
            lines("the quick brown fox", 10, 9),
            ["the quick", "brown fox"]
        );
        assert_eq!(lines("one\ntwo\n\nfour", 10, 9), ["one", "two", "", "four"]);
        assert_eq!(lines("well-known", 6, 9), ["well-", "known"]);
        assert_eq!(lines("", 10, 9), [""]);
    }

    #[test]
    fn long_words_and_ideographs_break_inside() {
        assert_eq!(lines("abcdefgh ij", 3, 9), ["abc", "def", "gh", "ij"]);
        assert_eq!(
            lines("日本語のテキスト", 3, 9),
            ["日本語", "のテキ", "スト"]
        );
        // A box narrower than a character still makes progress.
        assert_eq!(lines("abc", 0, 9), ["a", "b", "c"]);
        // A joined emoji stays whole.
        assert_eq!(lines("👩\u{200D}🚀x", 1, 9), ["👩\u{200D}🚀", "x"]);
    }

    #[test]
    fn text_that_does_not_fit_ends_in_an_ellipsis() {
        assert_eq!(lines("the quick brown fox", 10, 1), ["the quick…"]);
        assert_eq!(lines("the quick brown fox", 9, 1), ["the quic…"]);
        assert_eq!(lines("one\ntwo\nthree", 10, 2), ["one", "two…"]);
        assert_eq!(lines("the quick", 10, 1), ["the quick"]);
        assert_eq!(lines("the quick", 0, 1), ["…"]);
        assert_eq!(lines("\n\n", 10, 1), ["…"]);
    }

    #[test]
    fn an_ellipsis_never_takes_a_character_apart() {
        // A family of three, a flag, a flag spelled with tags, a skin tone and an accent, each
        // one character to the reader and several in the string.
        for whole in [
            "👩\u{200D}👩\u{200D}👧",
            "🇳🇱",
            "🏴\u{E0067}\u{E0062}\u{E0073}\u{E0063}\u{E0074}\u{E007F}",
            "👋\u{1F3FD}",
            "e\u{301}",
        ] {
            let text = format!("a{whole}{whole} b");
            let room = |n| 1 + n * whole.chars().count();
            assert_eq!(lines(&text, room(2) + 1, 1), [format!("a{whole}{whole}…")]);
            for width in room(1) + 1..=room(2) {
                assert_eq!(lines(&text, width, 1), [format!("a{whole}…")]);
            }
            for width in 2..=room(1) {
                assert_eq!(lines(&text, width, 1), ["a…"]);
            }
        }
    }

    #[test]
    fn clip_out_knows_the_transform_in_force() {
        let hole = Shape::Rect(Rect::new(0.0, 0.0, 1.0, 1.0));
        let (small, moved) = (
            day_geometry::Affine::scale(0.001, 0.001),
            day_geometry::Affine::translate(5.0, 0.0),
        );
        let mut d = Draw::new();
        d.transformed(small, |d| {
            d.layer(LayerStyle::default(), |d| {
                d.concat(moved);
                d.clip_out(&hole);
            });
            d.clip_out(&hole);
        });
        d.clip_out(&hole);
        // One restore too many changes nothing.
        d.restore();
        d.clip_out(&hole);
        let clips: Vec<&Shape> = (d.ops().iter())
            .filter_map(|op| match op {
                DrawOp::Clip(shape) => Some(shape),
                _ => None,
            })
            .collect();
        assert_eq!(
            clips,
            [
                &hole.outside_under(&moved.then(small)),
                &hole.outside_under(&small),
                &hole.outside(),
                &hole.outside(),
            ]
        );
        assert!(clips[1].contains(Point::new(900_000.0, 900_000.0)));
    }

    #[test]
    fn a_mask_is_a_layer_within_the_layer_it_masks() {
        let mut d = Draw::new();
        let shape = || Shape::Rect(Rect::new(0.0, 0.0, 1.0, 1.0));
        d.masked(
            |m| m.fill(shape(), day_spec::Color::BLACK),
            |d| d.fill(shape(), day_spec::Color::WHITE),
        );
        let kinds: Vec<bool> = d
            .ops()
            .iter()
            .filter_map(|op| match op {
                DrawOp::Layer(style) => Some(style.mask),
                _ => None,
            })
            .collect();
        assert_eq!(kinds, [false, true]);
        assert_eq!(
            d.ops().iter().filter(|op| **op == DrawOp::Restore).count(),
            2
        );
    }
}
