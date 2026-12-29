// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

//! The parts of the canvas vocabulary that are arithmetic rather than drawing (docs/canvas.md):
//! layers and their color matrix, tiled images, repeated gradients, hit testing, and leaving out
//! what cannot be seen. Everything here runs once, in shared code, so every toolkit agrees on it.

use crate::{
    Angle, BitmapId, Color, ConicGradient, DrawOp, FillRule, Ink, LinearGradient, Path, PathSeg,
    Point, RadialGradient, Rect, Shape, Size, StrokeStyle, arc_cubics,
};
use day_geometry::Affine;

// --- Layers ---------------------------------------------------------------------------------

/// How a group of drawing calls comes together with the canvas ([`DrawOp::Layer`],
/// docs/canvas.md "Layers"): what is drawn in the layer is composed on its own first, and the
/// result is filtered, faded and drawn as one picture.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LayerStyle {
    /// Multiplies the finished layer's alpha, `0.0..=1.0`.
    pub opacity: f64,
    /// Blurs the finished layer. The measure is [`crate::Shadow::blur`]'s: the width of the soft
    /// edge in points, twice the Gaussian's standard deviation, not scaled by the transform.
    pub blur: f64,
    /// Recolors the finished layer, before the blur.
    pub colors: Option<ColorMatrix>,
    /// Draws nothing of its own and instead keeps what is already on the canvas (or in the layer
    /// around this one) only where this layer is opaque, by its alpha. Everything the layer leaves
    /// empty is cleared, out to the clip. The blend mode and the shadow in force do not apply.
    pub mask: bool,
}

impl Default for LayerStyle {
    fn default() -> Self {
        LayerStyle {
            opacity: 1.0,
            blur: 0.0,
            colors: None,
            mask: false,
        }
    }
}

impl LayerStyle {
    /// A layer that only fades.
    #[must_use]
    pub fn opacity(opacity: f64) -> Self {
        LayerStyle {
            opacity: opacity.clamp(0.0, 1.0),
            ..Default::default()
        }
    }
    /// A layer that only blurs, over `blur` points.
    #[must_use]
    pub fn blur(blur: f64) -> Self {
        LayerStyle {
            blur: blur.max(0.0),
            ..Default::default()
        }
    }
    /// A layer that only recolors.
    #[must_use]
    pub fn colors(colors: ColorMatrix) -> Self {
        LayerStyle {
            colors: Some(colors),
            ..Default::default()
        }
    }
    /// A layer that masks what is under it.
    #[must_use]
    pub fn mask() -> Self {
        LayerStyle {
            mask: true,
            ..Default::default()
        }
    }
    /// Whether the finished layer's pixels have to be worked on, which most 2-D contexts leave
    /// to the painter: true for a blur or a color matrix.
    #[must_use]
    pub fn filters(&self) -> bool {
        self.blur > 0.0 || self.colors.is_some()
    }
}

/// A conic gradient's stops as a full turn: offsets clamped to `0..=1` and ascending, with the
/// first color held back to `0` and the last out to `1`, which is how
/// [`ConicGradient::color_at`](crate::ConicGradient::color_at) reads stops that do not span the
/// turn. For a native gradient that would leave the rest of the turn empty.
#[must_use]
pub fn full_turn(stops: &[(f64, Color)]) -> Vec<(f64, Color)> {
    let mut out: Vec<(f64, Color)> = Vec::with_capacity(stops.len() + 2);
    let (Some(first), Some(last)) = (stops.first(), stops.last()) else {
        return out;
    };
    if first.0 > 0.0 {
        out.push((0.0, first.1));
    }
    let mut at = 0.0_f64;
    for (offset, color) in stops {
        at = offset.clamp(at, 1.0);
        out.push((at, *color));
    }
    if last.0 < 1.0 {
        out.push((1.0, last.1));
    }
    out
}

/// A linear change of color: each output channel is a weighted sum of the four input channels
/// plus a constant (docs/canvas.md "Layers"). Channels run `0.0..=1.0`, are not premultiplied by
/// alpha, and are clamped afterwards.
///
/// The twenty numbers are four rows of five: red, green, blue and alpha out, each from red,
/// green, blue, alpha and one. That is the layout SVG's `feColorMatrix`, Android's `ColorMatrix`
/// and `Win2D` share.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColorMatrix(pub [f64; 20]);

impl ColorMatrix {
    pub const IDENTITY: ColorMatrix = ColorMatrix([
        1.0, 0.0, 0.0, 0.0, 0.0, //
        0.0, 1.0, 0.0, 0.0, 0.0, //
        0.0, 0.0, 1.0, 0.0, 0.0, //
        0.0, 0.0, 0.0, 1.0, 0.0,
    ]);
    /// The photographic negative; alpha is kept.
    pub const INVERT: ColorMatrix = ColorMatrix([
        -1.0, 0.0, 0.0, 0.0, 1.0, //
        0.0, -1.0, 0.0, 0.0, 1.0, //
        0.0, 0.0, -1.0, 0.0, 1.0, //
        0.0, 0.0, 0.0, 1.0, 0.0,
    ]);

    /// Every output channel's row, from its three color weights: how the filters below, which
    /// leave alpha alone, are written.
    fn rgb(m: [[f64; 3]; 3], add: f64) -> Self {
        let mut out = ColorMatrix::IDENTITY.0;
        for (row, weights) in m.iter().enumerate() {
            out[row * 5..row * 5 + 3].copy_from_slice(weights);
            out[row * 5 + 4] = add;
        }
        ColorMatrix(out)
    }

    /// Saturation: `0.0` is gray, `1.0` changes nothing, more is more vivid. The luminance
    /// weights are the ones SVG, CSS and Core Image use.
    #[must_use]
    pub fn saturation(s: f64) -> Self {
        const L: [f64; 3] = [0.213, 0.715, 0.072];
        let mut m = [[0.0; 3]; 3];
        for (row, weights) in m.iter_mut().enumerate() {
            for (col, w) in weights.iter_mut().enumerate() {
                *w = L[col] * (1.0 - s) + if row == col { s } else { 0.0 };
            }
        }
        Self::rgb(m, 0.0)
    }
    /// Shades of gray by luminance.
    #[must_use]
    pub fn grayscale() -> Self {
        Self::saturation(0.0)
    }
    /// Add `amount` to every color channel: `0.0` changes nothing, `-1.0` is black, `1.0` white.
    #[must_use]
    pub fn brightness(amount: f64) -> Self {
        Self::rgb([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], amount)
    }
    /// Spread colors away from middle gray by `amount`: `0.0` is gray, `1.0` changes nothing.
    #[must_use]
    pub fn contrast(amount: f64) -> Self {
        Self::rgb(
            [[amount, 0.0, 0.0], [0.0, amount, 0.0], [0.0, 0.0, amount]],
            0.5 - 0.5 * amount,
        )
    }
    /// Turn every hue by `angle` round the color wheel, keeping luminance.
    #[must_use]
    pub fn hue_rotation(angle: Angle) -> Self {
        let (s, c) = angle.sin_cos();
        // SVG's `hueRotate` matrix, which CSS and Core Image share.
        Self::rgb(
            [
                [
                    0.213 + c * 0.787 - s * 0.213,
                    0.715 - c * 0.715 - s * 0.715,
                    0.072 - c * 0.072 + s * 0.928,
                ],
                [
                    0.213 - c * 0.213 + s * 0.143,
                    0.715 + c * 0.285 + s * 0.140,
                    0.072 - c * 0.072 - s * 0.283,
                ],
                [
                    0.213 - c * 0.213 - s * 0.787,
                    0.715 - c * 0.715 + s * 0.715,
                    0.072 + c * 0.928 + s * 0.072,
                ],
            ],
            0.0,
        )
    }

    /// This matrix, then `next`: one matrix that does both.
    #[must_use]
    pub fn then(self, next: ColorMatrix) -> Self {
        let (a, b) = (&self.0, &next.0);
        let mut out = [0.0; 20];
        for row in 0..4 {
            for col in 0..5 {
                let sum: f64 = (0..4).map(|k| b[row * 5 + k] * a[k * 5 + col]).sum();
                out[row * 5 + col] = sum + if col == 4 { b[row * 5 + 4] } else { 0.0 };
            }
        }
        ColorMatrix(out)
    }

    /// The matrix applied to one straight-alpha color, clamped: the definition the toolkits'
    /// own filters are tested against.
    #[must_use]
    pub fn apply(&self, rgba: [f64; 4]) -> [f64; 4] {
        std::array::from_fn(|row| {
            let w = &self.0[row * 5..row * 5 + 5];
            (w[0] * rgba[0] + w[1] * rgba[1] + w[2] * rgba[2] + w[3] * rgba[3] + w[4])
                .clamp(0.0, 1.0)
        })
    }

    /// Recolor premultiplied 8-bit pixels in place, four bytes each with red, green, blue and
    /// alpha at `order`'s offsets: for a painter whose 2-D context has no color filter.
    pub fn apply_premultiplied(&self, pixels: &mut [u8], order: [usize; 4]) {
        let m = self.0.map(|v| v as f32);
        for px in pixels.as_chunks_mut::<4>().0 {
            let a = f32::from(px[order[3]]);
            // Nothing drawn here, and nothing the matrix can add without alpha of its own.
            if a == 0.0 && m[19] <= 0.0 {
                continue;
            }
            let c = |i: usize| {
                if a == 0.0 {
                    0.0
                } else {
                    f32::from(px[order[i]]) / a
                }
            };
            let v = [c(0), c(1), c(2), a / 255.0, 1.0];
            let out: [f32; 4] = std::array::from_fn(|row| {
                (0..5)
                    .map(|k| m[row * 5 + k] * v[k])
                    .sum::<f32>()
                    .clamp(0.0, 1.0)
            });
            px[order[3]] = (out[3] * 255.0).round() as u8;
            for i in 0..3 {
                px[order[i]] = (out[i] * out[3] * 255.0).round() as u8;
            }
        }
    }
}

/// Blur premultiplied 8-bit pixels in place: three box passes along each axis, which is within
/// three percent of a Gaussian of standard deviation `sigma` pixels. For a painter whose 2-D
/// context has no blur; the edges fade into transparency, as every native filter's do.
pub fn blur_premultiplied(
    pixels: &mut [u8],
    width: usize,
    height: usize,
    stride: usize,
    sigma: f64,
) {
    if sigma <= 0.05 || width == 0 || height == 0 || stride < width * 4 {
        return;
    }
    // The box widths whose three passes add up to the Gaussian's variance (Kovesi, "Fast almost
    // Gaussian filtering").
    let ideal = (4.0 * sigma * sigma + 1.0).sqrt();
    let low = {
        let w = ideal.floor() as usize;
        if w.is_multiple_of(2) { w.max(2) - 1 } else { w }
    };
    let l = low as f64;
    let small = ((12.0 * sigma * sigma - 3.0 * l * l - 12.0 * l - 9.0) / (-4.0 * l - 4.0)).round();
    let radii: [usize; 3] = std::array::from_fn(|i| {
        if (i as f64) < small {
            low / 2
        } else {
            low / 2 + 1
        }
    });
    let row = width * 4;
    let mut other = vec![0u8; row * height];
    let mut sums = vec![0u32; row];
    for r in radii.into_iter().filter(|r| *r > 0) {
        // Dividing by the window, rounded, as a multiplication: a sum is at most 255 windows, so
        // the product stays inside 32 bits.
        let share = (1u32 << 24) / (2 * r + 1) as u32;
        let mean = |sum: u32| ((sum * share + (1 << 23)) >> 24) as u8;
        for (from, to) in pixels.chunks(stride).zip(other.chunks_exact_mut(row)) {
            let from = from[..row].as_chunks::<4>().0;
            let mut sum = [0u32; 4];
            let add = |sum: &mut [u32; 4], px: &[u8; 4]| {
                for (s, v) in sum.iter_mut().zip(px) {
                    *s += u32::from(*v);
                }
            };
            for px in from.iter().take(r + 1) {
                add(&mut sum, px);
            }
            for (x, to) in to.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                *to = sum.map(mean);
                if let Some(px) = from.get(x + r + 1) {
                    add(&mut sum, px);
                }
                if x >= r {
                    for (s, v) in sum.iter_mut().zip(&from[x - r]) {
                        *s -= u32::from(*v);
                    }
                }
            }
        }
        // Down the columns with one running sum for each byte of a row, so that memory is read
        // in order.
        sums.fill(0);
        for from in other.chunks_exact(row).take(r + 1) {
            for (s, v) in sums.iter_mut().zip(from) {
                *s += u32::from(*v);
            }
        }
        for (y, to) in pixels.chunks_mut(stride).take(height).enumerate() {
            for (to, s) in to.iter_mut().zip(&sums) {
                *to = mean(*s);
            }
            if y + r + 1 < height {
                for (s, v) in sums.iter_mut().zip(&other[(y + r + 1) * row..][..row]) {
                    *s += u32::from(*v);
                }
            }
            if y >= r {
                for (s, v) in sums.iter_mut().zip(&other[(y - r) * row..][..row]) {
                    *s -= u32::from(*v);
                }
            }
        }
    }
}

/// The payload of [`DrawOp::Tile`]: an image repeated over a rectangle (docs/images.md).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ImageTile {
    pub image: BitmapId,
    /// The area to cover. The first tile's corner is at its top left.
    pub rect: Rect,
    /// The size one copy is drawn at, in points.
    pub tile: Size,
}

// --- Repeated gradients ---------------------------------------------------------------------

/// `stops` run `times` over between the same two ends, every other run backwards when `mirror`.
fn repeat_stops(stops: &[(f64, Ink)], times: u32, mirror: bool) -> Vec<(f64, Ink)> {
    // A ramp narrower than this is one flat color on any screen; the cap keeps a wild count
    // from building a list no gradient object takes.
    let times = times.clamp(1, 256);
    let n = f64::from(times);
    let mut run = stops.to_vec();
    if times > 1 {
        // Outside its stops a ramp keeps their colors, and every run has that outside of its own:
        // without a stop at each end, one run would shade into the next.
        if let Some((at, c)) = stops.first()
            && *at > 0.0
        {
            run.insert(0, (0.0, *c));
        }
        if let Some((at, c)) = stops.last()
            && *at < 1.0
        {
            run.push((1.0, *c));
        }
    }
    let mut out = Vec::with_capacity(run.len() * times as usize);
    for i in 0..times {
        let base = f64::from(i);
        if mirror && i % 2 == 1 {
            out.extend(run.iter().rev().map(|(at, c)| ((base + 1.0 - at) / n, *c)));
        } else {
            out.extend(run.iter().map(|(at, c)| ((base + at) / n, *c)));
        }
    }
    out
}

macro_rules! repeats {
    ($($gradient:ty),*) => {$(
        impl $gradient {
            /// The ramp run `times` over in the same span, starting again at each end: stripes.
            #[must_use]
            pub fn repeated(mut self, times: u32) -> Self {
                self.stops = repeat_stops(&self.stops, times, false);
                self
            }
            /// The ramp run `times` over in the same span, there and back: waves.
            #[must_use]
            pub fn mirrored(mut self, times: u32) -> Self {
                self.stops = repeat_stops(&self.stops, times, true);
                self
            }
        }
    )*};
}
repeats!(LinearGradient, RadialGradient, ConicGradient);

// --- Paths and hit testing ------------------------------------------------------------------

/// The four cubics of an ellipse inscribed in `r`, or the part of one that `sweep` covers.
fn ellipse_segs(r: Rect, start: Angle, sweep: Angle, close: bool) -> Vec<PathSeg> {
    let (rx, ry) = (r.size.width / 2.0, r.size.height / 2.0);
    let (cx, cy) = (r.origin.x + rx, r.origin.y + ry);
    let at = |p: Point| Point::new(cx + p.x * rx, cy + p.y * ry);
    let (sin, cos) = start.sin_cos();
    let mut segs = vec![PathSeg::Move(at(Point::new(cos, sin)))];
    // A unit circle's arcs, stretched: an affine map of a bezier is the bezier of the mapped
    // points, so the ellipse is as exact as the circle.
    for seg in arc_cubics(Point::ZERO, 1.0, start, sweep) {
        if let PathSeg::Cubic(a, b, p) = seg {
            segs.push(PathSeg::Cubic(at(a), at(b), at(p)));
        }
    }
    if close {
        segs.push(PathSeg::Close);
    }
    segs
}

impl Shape {
    /// The same figure as a [`Path`]: what a painter without an operation for the shape draws,
    /// and what hit testing walks. An arc is the open curve along its rectangle's inscribed
    /// ellipse.
    #[must_use]
    pub fn to_path(&self) -> Path {
        let full = Angle::deg(360.0);
        let segs = match self {
            Shape::Path(p) => return p.clone(),
            Shape::Rect(r) => crate::rounded_rect_segs(*r, crate::CornerRadii::default()),
            Shape::RoundedRect(r, rad) => {
                crate::rounded_rect_segs(*r, crate::CornerRadii::uniform(*rad))
            }
            Shape::Ellipse(r) => ellipse_segs(*r, Angle::ZERO, full, true),
            Shape::Arc { rect, start, sweep } => ellipse_segs(*rect, *start, *sweep, false),
            Shape::Line(a, b) => vec![PathSeg::Move(*a), PathSeg::Line(*b)],
            Shape::Polygon(pts) => {
                let mut segs = Vec::with_capacity(pts.len() + 1);
                for (i, p) in pts.iter().enumerate() {
                    segs.push(if i == 0 {
                        PathSeg::Move(*p)
                    } else {
                        PathSeg::Line(*p)
                    });
                }
                segs.push(PathSeg::Close);
                segs
            }
        };
        Path {
            segs,
            rule: FillRule::NonZero,
        }
    }

    /// Everything outside this shape, as a shape: what [`DrawOp::Clip`] takes to draw around
    /// something rather than in it. It holds while no transform is in force;
    /// [`Shape::outside_under`] takes the one that is.
    #[must_use]
    pub fn outside(&self) -> Shape {
        self.outside_under(&Affine::IDENTITY)
    }

    /// [`Shape::outside`] for drawing under the transform `ctm`, which the shape's coordinates
    /// still have to go through to reach the canvas.
    ///
    /// The figure is the shape cut out of a rectangle far larger than any canvas, by the even-odd
    /// rule. A shape that covers part of itself more than once under the non-zero rule is
    /// replaced by the outline of all it covers, so none of it counts as outside.
    #[must_use]
    pub fn outside_under(&self, ctm: &Affine) -> Shape {
        const FAR: f64 = 100_000.0;
        // Far out on the canvas, however large or small the drawing's own unit is there. Under a
        // transform with no way back nothing shows, and any rectangle will do.
        let corners = [(-FAR, -FAR), (FAR, -FAR), (FAR, FAR), (-FAR, FAR)].map(|(x, y)| {
            let p = Point::new(x, y);
            ctm.invert_apply(p)
                .filter(|p| p.x.is_finite() && p.y.is_finite())
                .unwrap_or(p)
        });
        let mut segs = Shape::Polygon(corners.to_vec()).to_path().segs;
        let figure = self.to_path();
        let overlaps = match self {
            Shape::Path(p) => p.rule == FillRule::NonZero,
            Shape::Polygon(points) => points.len() > 3,
            Shape::Arc { sweep, .. } => sweep.degrees().abs() > 360.0,
            _ => false,
        };
        let stretch = ctm.a.hypot(ctm.b).max(ctm.c.hypot(ctm.d));
        // A fiftieth of a point on the canvas, in the shape's coordinates.
        let flat = if stretch > 0.0 && stretch.is_finite() {
            0.02 / stretch
        } else {
            0.02
        };
        let merged = overlaps.then(|| figure.merged(flat)).flatten();
        segs.extend(merged.unwrap_or(figure.segs));
        Shape::Path(Path {
            segs,
            rule: FillRule::EvenOdd,
        })
    }

    /// The shape as a clip: itself, except that a line clips to its bounds. A line has no inside,
    /// and an empty clip would blank everything after it. An arc clips to what filling it paints,
    /// the area between the curve and its chord.
    #[must_use]
    pub fn as_clip(&self) -> std::borrow::Cow<'_, Shape> {
        use std::borrow::Cow;
        match self {
            Shape::Line(..) => Cow::Owned(Shape::Rect(self.bounds())),
            _ => Cow::Borrowed(self),
        }
    }

    /// Whether `p` is inside the shape, as filling it would show: the test a tap on a drawn
    /// figure needs. A point on the edge counts as inside for the shapes with a formula and may
    /// fall either way for a curve. A line has no inside; use [`Shape::outline_contains`].
    #[must_use]
    pub fn contains(&self, p: Point) -> bool {
        let in_rect =
            |r: &Rect| p.x >= r.min_x() && p.x <= r.max_x() && p.y >= r.min_y() && p.y <= r.max_y();
        let in_ellipse = |r: &Rect| {
            let (rx, ry) = (r.size.width / 2.0, r.size.height / 2.0);
            let (dx, dy) = (p.x - r.origin.x - rx, p.y - r.origin.y - ry);
            rx > 0.0 && ry > 0.0 && (dx / rx).powi(2) + (dy / ry).powi(2) <= 1.0
        };
        match self {
            Shape::Rect(r) => in_rect(r),
            Shape::Ellipse(r) => in_ellipse(r),
            Shape::Line(..) => false,
            Shape::RoundedRect(r, _) if !in_rect(r) => false,
            _ => self.to_path().contains(p),
        }
    }

    /// Whether `p` is within half of `width` of the shape's outline: hit testing for a stroke.
    /// A `width` wider than the stroke drawn makes a thin line easier to touch. Caps, miters and
    /// dashes are left out of the test.
    #[must_use]
    pub fn outline_contains(&self, p: Point, width: f64) -> bool {
        self.to_path().outline_contains(p, width)
    }
}

/// How far a flattened curve may stray from the real one, in points, for hit testing.
const FLAT: f64 = 0.1;

/// The closed contours that `walls` make when each end leads on to the one it is `joined` to.
fn trace(edges: &[Edge], walls: &[Wall], joined: &[usize]) -> Vec<PathSeg> {
    let point = |end: usize| {
        let wall = &walls[end / 2];
        edges[wall.edge].at(wall.y[end % 2])
    };
    let mut out = Vec::new();
    let mut seen = vec![false; walls.len()];
    for start in 0..walls.len() {
        if seen[start] {
            continue;
        }
        let first = point(start * 2);
        out.push(PathSeg::Move(first));
        let (mut end, mut at, mut along) = (start * 2, first, None);
        // Every end is joined to exactly one other, so this comes back to where it began.
        while !std::mem::replace(&mut seen[end / 2], true) {
            let (from, to, edge) = (point(end), point(end ^ 1), walls[end / 2].edge);
            if from != at {
                out.push(PathSeg::Line(from));
            } else if along == Some(edge) {
                // Further along the same edge: one line, not two.
                out.pop();
            }
            out.push(PathSeg::Line(to));
            (at, along) = (to, Some(edge));
            end = joined[end ^ 1];
        }
        out.push(PathSeg::Close);
    }
    out
}

/// A piece of an outline that is not level, from its upper end to its lower one.
struct Edge {
    top: Point,
    bottom: Point,
    /// 1 where the outline runs down it, -1 where it runs up.
    winding: i32,
}

impl Edge {
    /// Where the edge is at the height `y`, the same number every time it is asked.
    fn at(&self, y: f64) -> Point {
        if y >= self.bottom.y {
            return Point::new(self.bottom.x, y);
        }
        let t = ((y - self.top.y) / (self.bottom.y - self.top.y)).max(0.0);
        Point::new(self.top.x + (self.bottom.x - self.top.x) * t, y)
    }
}

/// The part of an edge that borders the filled area, from one level of [`Path::merged`] to the
/// next. Its two ends are numbered twice its own number, and one more for the lower.
struct Wall {
    edge: usize,
    y: [f64; 2],
}

/// Every height at which one of `edges` (in order of their tops) ends or crosses another.
fn levels(edges: &[Edge]) -> Vec<f64> {
    let mut levels: Vec<f64> = edges.iter().flat_map(|e| [e.top.y, e.bottom.y]).collect();
    let mut open: Vec<&Edge> = Vec::new();
    for e in edges {
        open.retain(|o| o.bottom.y > e.top.y);
        for o in &open {
            let (y0, y1) = (e.top.y, e.bottom.y.min(o.bottom.y));
            let (d0, d1) = (e.at(y0).x - o.at(y0).x, e.at(y1).x - o.at(y1).x);
            if d0 * d1 < 0.0 {
                levels.push(y0 + (y1 - y0) * (d0 / (d0 - d1)));
            }
        }
        open.push(e);
    }
    levels.sort_by(f64::total_cmp);
    levels.dedup();
    levels
}

/// Join the wall ends that share a level, each `(x, edge, end)`, two by two from the left: what
/// lies between the two of a pair is filled on one side of the level only, so the outline runs
/// along it.
fn join(ends: &mut Vec<(f64, usize, usize)>, joined: &mut [usize]) {
    ends.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    for [a, b] in ends.as_chunks::<2>().0 {
        joined[a.2] = b.2;
        joined[b.2] = a.2;
    }
    ends.clear();
}

impl Path {
    /// The outline of what the non-zero rule fills, as contours that the even-odd rule fills the
    /// same. `None` where the two rules already agree on the path as it is, give or take `flat`,
    /// which is also how far the outline may stray from a curve.
    ///
    /// The path is cut into bands at every height where an edge ends or two of them cross. In a
    /// band no edge crosses another, so walking across it and adding up the windings gives the
    /// walls of the filled area, and joining the walls of neighboring bands gives the outline.
    fn merged(&self, flat: f64) -> Option<Vec<PathSeg>> {
        let mut edges: Vec<Edge> = Vec::new();
        let mut finite = true;
        self.each_line(flat, |a, b, _| {
            finite &= [a.x, a.y, b.x, b.y].into_iter().all(f64::is_finite);
            if a.y < b.y {
                edges.push(Edge {
                    top: a,
                    bottom: b,
                    winding: 1,
                });
            } else if a.y > b.y {
                edges.push(Edge {
                    top: b,
                    bottom: a,
                    winding: -1,
                });
            }
        });
        if !finite {
            return None;
        }
        edges.sort_by(|a, b| a.top.y.total_cmp(&b.top.y));

        let (mut walls, mut joined): (Vec<Wall>, Vec<usize>) = (Vec::new(), Vec::new());
        // The ends that meet at the current level, and the lower ends of the band under it.
        let (mut here, mut below) = (Vec::new(), Vec::new());
        // The edges that span the band, by where they cross its middle.
        let mut across: Vec<(f64, usize)> = Vec::new();
        let mut next = 0;
        // The area covered an even number of times, which the even-odd rule leaves out.
        let mut lost = 0.0;
        for band in levels(&edges).windows(2) {
            let (y0, y1) = (band[0], band[1]);
            while edges.get(next).is_some_and(|e| e.top.y <= y0) {
                across.push((0.0, next));
                next += 1;
            }
            across.retain(|(_, e)| edges[*e].bottom.y >= y1);
            for (x, e) in &mut across {
                *x = edges[*e].at(y0 + (y1 - y0) / 2.0).x;
            }
            across.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut winding = 0;
            let mut i = 0;
            while let Some(&(x, edge)) = across.get(i) {
                let was = winding;
                // Edges on top of each other are one wall, or none.
                while let Some((_, e)) = across.get(i).filter(|a| a.0 - x <= flat * 1e-3) {
                    winding += edges[*e].winding;
                    i += 1;
                }
                if (was == 0) != (winding == 0) {
                    let end = walls.len() * 2;
                    walls.push(Wall { edge, y: [y0, y1] });
                    joined.extend([end, end + 1]);
                    here.push((edges[edge].at(y0).x, edge, end));
                    below.push((edges[edge].at(y1).x, edge, end + 1));
                }
                if winding != 0 && winding % 2 == 0 {
                    let wide = across.get(i).map_or(0.0, |a| a.0 - x);
                    lost += if wide > flat { wide * (y1 - y0) } else { 0.0 };
                }
            }
            join(&mut here, &mut joined);
            std::mem::swap(&mut here, &mut below);
        }
        join(&mut here, &mut joined);
        (lost > flat * flat).then(|| trace(&edges, &walls, &joined))
    }

    /// Call `f` with the ends of every straight piece the path flattens to, contour by contour,
    /// none of them further than about `flat` from the curve. The last argument says the piece is
    /// the implied edge back to a contour's start, which a fill has and an open stroke does not.
    fn each_line(&self, flat: f64, mut f: impl FnMut(Point, Point, bool)) {
        let (mut start, mut at) = (Point::ZERO, Point::ZERO);
        // Enough equal steps that the curve's second derivative stays under the tolerance.
        let steps = |bend: f64| ((bend / (8.0 * flat)).sqrt().ceil()).clamp(1.0, 256.0) as u32;
        let far =
            |a: Point, b: Point, c: Point| (a.x - 2.0 * b.x + c.x).hypot(a.y - 2.0 * b.y + c.y);
        for seg in &self.segs {
            match *seg {
                PathSeg::Move(p) => {
                    f(at, start, true);
                    (start, at) = (p, p);
                }
                PathSeg::Line(p) => {
                    f(at, p, false);
                    at = p;
                }
                PathSeg::Quad(c, p) => {
                    let (from, n) = (at, steps(2.0 * far(at, c, p)));
                    for i in 1..=n {
                        let t = f64::from(i) / f64::from(n);
                        let (u, w) = (1.0 - t, [2.0 * (1.0 - t) * t, t * t]);
                        let q = Point::new(
                            u * u * from.x + w[0] * c.x + w[1] * p.x,
                            u * u * from.y + w[0] * c.y + w[1] * p.y,
                        );
                        f(at, q, false);
                        at = q;
                    }
                }
                PathSeg::Cubic(a, b, p) => {
                    let from = at;
                    let n = steps(6.0 * far(from, a, b).max(far(a, b, p)));
                    for i in 1..=n {
                        let t = f64::from(i) / f64::from(n);
                        let u = 1.0 - t;
                        let w = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
                        let q = Point::new(
                            w[0] * from.x + w[1] * a.x + w[2] * b.x + w[3] * p.x,
                            w[0] * from.y + w[1] * a.y + w[2] * b.y + w[3] * p.y,
                        );
                        f(at, q, false);
                        at = q;
                    }
                }
                PathSeg::Close => {
                    f(at, start, false);
                    at = start;
                }
            }
        }
        f(at, start, true);
    }

    /// Whether `p` is inside the filled path, by its [`FillRule`]. Open contours close, as they
    /// do when filled.
    #[must_use]
    pub fn contains(&self, p: Point) -> bool {
        let mut winding = 0i32;
        self.each_line(FLAT, |a, b, _| {
            // A ray to the right, counting the edges it crosses by the way they run. Taking one
            // end of each edge and not the other counts a shared vertex once.
            if (a.y <= p.y) != (b.y <= p.y) {
                let x = a.x + (p.y - a.y) / (b.y - a.y) * (b.x - a.x);
                if x > p.x {
                    winding += if b.y > a.y { 1 } else { -1 };
                }
            }
        });
        match self.rule {
            FillRule::NonZero => winding != 0,
            FillRule::EvenOdd => winding % 2 != 0,
        }
    }

    /// Whether `p` is within half of `width` of the path's line ([`Shape::outline_contains`]).
    #[must_use]
    pub fn outline_contains(&self, p: Point, width: f64) -> bool {
        let reach = (width / 2.0).max(0.0);
        let mut hit = false;
        self.each_line(FLAT, |a, b, implied| {
            if hit || implied {
                return;
            }
            let (dx, dy) = (b.x - a.x, b.y - a.y);
            let len = dx * dx + dy * dy;
            let t = if len > 0.0 {
                (((p.x - a.x) * dx + (p.y - a.y) * dy) / len).clamp(0.0, 1.0)
            } else {
                0.0
            };
            hit = (p.x - a.x - t * dx).hypot(p.y - a.y - t * dy) <= reach;
        });
        hit
    }
}

// --- Leaving out what cannot be seen --------------------------------------------------------

/// An axis-aligned box by its edges; empty when an edge has passed its opposite.
#[derive(Clone, Copy)]
struct Extent {
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
}

impl Extent {
    fn of(r: Rect) -> Self {
        // A negative size draws the same rectangle from its other corner.
        let (x, y) = (r.origin.x + r.size.width, r.origin.y + r.size.height);
        Extent {
            x0: r.origin.x.min(x),
            y0: r.origin.y.min(y),
            x1: r.origin.x.max(x),
            y1: r.origin.y.max(y),
        }
    }
    fn grown(self, by: f64) -> Self {
        Extent {
            x0: self.x0 - by,
            y0: self.y0 - by,
            x1: self.x1 + by,
            y1: self.y1 + by,
        }
    }
    fn through(self, m: &Affine) -> Self {
        if m.b == 0.0 && m.c == 0.0 && m.a > 0.0 && m.d > 0.0 {
            return Extent {
                x0: self.x0 * m.a + m.tx,
                y0: self.y0 * m.d + m.ty,
                x1: self.x1 * m.a + m.tx,
                y1: self.y1 * m.d + m.ty,
            };
        }
        let xs = [
            (self.x0, self.y0),
            (self.x1, self.y0),
            (self.x0, self.y1),
            (self.x1, self.y1),
        ]
        .map(|(x, y)| (m.a * x + m.c * y + m.tx, m.b * x + m.d * y + m.ty));
        let fold = |pick: fn(&(f64, f64)) -> f64, to: fn(f64, f64) -> f64| {
            xs.iter().map(pick).reduce(to).unwrap_or(f64::NAN)
        };
        Extent {
            x0: fold(|p| p.0, f64::min),
            y0: fold(|p| p.1, f64::min),
            x1: fold(|p| p.0, f64::max),
            y1: fold(|p| p.1, f64::max),
        }
    }
    fn meet(self, o: Extent) -> Self {
        Extent {
            x0: self.x0.max(o.x0),
            y0: self.y0.max(o.y0),
            x1: self.x1.min(o.x1),
            y1: self.y1.min(o.y1),
        }
    }
    /// Written so that a box with a NaN edge touches everything: an odd number must never make
    /// a drawing disappear.
    fn misses(self, o: Extent) -> bool {
        self.x1 < o.x0 || self.x0 > o.x1 || self.y1 < o.y0 || self.y0 > o.y1
    }
}

/// Which drawing operations can leave a mark on a canvas of a given size: walks a display list
/// in order and answers for each operation whether a painter may skip it.
///
/// A map panned to one city still records its whole country. Every rasterizer under Day clips
/// what misses the canvas, but only after building and flattening it, so a painter that asks
/// here first does none of that work ([`visible`] asks for a whole list). The answer is conservative: boxes, never outlines, with
/// room for strokes, miters, shadows and blurs, and text always counts as visible.
///
/// ```
/// use day_spec::{Color, DrawOp, Paint, Rect, Shape, Size, Visibility};
///
/// let square = |x| DrawOp::Fill(Shape::Rect(Rect::new(x, 0.0, 10.0, 10.0)), Color::BLACK.into());
/// let mut seen = Visibility::new(Size::new(100.0, 100.0));
/// assert!(seen.shows(&square(95.0)));
/// assert!(!seen.shows(&square(120.0)));
/// ```
pub struct Visibility {
    now: Reach,
    saved: Vec<Reach>,
}

#[derive(Clone, Copy)]
struct Reach {
    ctm: Affine,
    /// What the clips so far leave, in canvas points.
    clip: Extent,
    /// How far past its own outline a mark can reach through the layers around it, in canvas
    /// points: their blurs and the shadows they cast, which the transform does not scale.
    spread: f64,
    /// How much further the shadow in force takes it.
    shadow: f64,
}

impl Visibility {
    /// For a canvas of `size` points, before its first operation.
    #[must_use]
    pub fn new(size: Size) -> Self {
        Visibility {
            now: Reach {
                ctm: Affine::IDENTITY,
                clip: Extent::of(Rect::from_size(size)),
                spread: 0.0,
                shadow: 0.0,
            },
            saved: Vec::new(),
        }
    }

    /// Whether `op` can leave a mark, or changes the state later operations draw under. Must be
    /// given every operation in order.
    pub fn shows(&mut self, op: &DrawOp) -> bool {
        // Only operations that mark nothing change the clip.
        let clip = self.now.clip;
        self.any_mark(op, |mark| !mark.misses(clip)).unwrap_or(true)
    }

    /// Follow `op`, and where it draws say whether `test` holds for the box of anything it draws,
    /// in canvas points. `None` for a change of state, and for text, whose box is not known here.
    fn any_mark(&mut self, op: &DrawOp, test: impl Fn(Extent) -> bool) -> Option<bool> {
        match op {
            DrawOp::Save => self.saved.push(self.now),
            DrawOp::Restore => {
                if let Some(was) = self.saved.pop() {
                    self.now = was;
                }
            }
            DrawOp::Layer(style) => {
                self.saved.push(self.now);
                // The finished layer casts the shadow in force here, whatever shadows are set
                // inside, where drawing starts with none. A mask casts none.
                if !style.mask {
                    self.now.spread += self.now.shadow;
                }
                self.now.shadow = 0.0;
                // The Gaussian is over by three standard deviations, one and a half blurs.
                self.now.spread += style.blur.max(0.0) * 1.5;
            }
            DrawOp::Concat(m) => self.now.ctm = m.then(self.now.ctm),
            DrawOp::Clip(shape) => {
                let r = Extent::of(shape.bounds()).through(&self.now.ctm);
                // A clip to an odd number is no clip here, never an empty one.
                if !(r.x0.is_nan() || r.y0.is_nan() || r.x1.is_nan() || r.y1.is_nan()) {
                    self.now.clip = self.now.clip.meet(r);
                }
            }
            DrawOp::Shadow(s) => {
                self.now.shadow =
                    s.map_or(0.0, |s| s.blur.max(0.0) * 1.5 + s.dx.abs().max(s.dy.abs()));
            }
            DrawOp::Blend(_) | DrawOp::Text { .. } => {}
            DrawOp::Fill(shape, _) => return Some(test(self.mark(shape.bounds(), 0.0))),
            DrawOp::Stroke(shape, _, style) => {
                return Some(test(self.mark(shape.bounds(), pen(style))));
            }
            DrawOp::Image { rect, .. } => return Some(test(self.mark(*rect, 0.0))),
            DrawOp::Tile(t) => return Some(test(self.mark(t.rect, 0.0))),
            DrawOp::Stamp(st) => {
                let pad = st.stroke.as_ref().map_or(0.0, pen);
                let b = st.shape.bounds();
                // One pass over the points is cheap beside drawing them; the whole batch is
                // skipped or none of it.
                return Some(st.at.iter().any(|p| {
                    let at = Rect::new(
                        b.origin.x + p.x,
                        b.origin.y + p.y,
                        b.size.width,
                        b.size.height,
                    );
                    test(self.mark(at, pad))
                }));
            }
        }
        None
    }

    /// How far a mark in `r`, with `pad` around it, can reach on the canvas.
    fn mark(&self, r: Rect, pad: f64) -> Extent {
        let n = &self.now;
        // One point more for antialiasing and for a hairline's one-pixel width.
        let reach = n.spread + n.shadow + 1.0;
        Extent::of(r).grown(pad).through(&n.ctm).grown(reach)
    }
}

/// Whether everything `ops` draw under the transform `ctm` stays inside `area`, both to canvas
/// points: for a painter whose platform cuts a layer off at the clip, and with it the shadow
/// that what is past the clip would cast inside. When in doubt the answer is no.
#[must_use]
pub fn stays_inside(ops: &[DrawOp], ctm: Affine, area: Rect) -> bool {
    let area = Extent::of(area);
    let mut seen = Visibility::new(Size::ZERO);
    seen.now.ctm = ctm;
    let out =
        |e: Extent| !(e.x0 >= area.x0 && e.y0 >= area.y0 && e.x1 <= area.x1 && e.y1 <= area.y1);
    !ops.iter().any(|op| {
        if let DrawOp::Text { text, at, size, .. } = op {
            // Wherever its anchor puts it: hardly a glyph is wider than one and a half times
            // its size, or a line taller than twice that.
            let (w, h) = (size * 1.5 * text.chars().count() as f64, size * 2.0);
            return out(seen.mark(Rect::new(at.x - w, at.y - h, 2.0 * w, 2.0 * h), 0.0));
        }
        seen.any_mark(op, out).unwrap_or(false)
    })
}

/// `ops` without the ones that cannot leave a mark on a canvas of `size` points
/// ([`Visibility`]). A canvas with no size yet has not been laid out, and keeps everything.
#[must_use]
pub fn visible(mut ops: Vec<DrawOp>, size: Size) -> Vec<DrawOp> {
    if size.width > 0.0 && size.height > 0.0 {
        let mut seen = Visibility::new(size);
        ops.retain(|op| seen.shows(op));
    }
    ops
}

/// How far a stroke reaches past its outline: half its width, or the longest miter or square
/// cap that can stand out from it.
fn pen(style: &StrokeStyle) -> f64 {
    let miter = if style.join == crate::LineJoin::Miter {
        style.miter_limit.max(1.0)
    } else {
        1.0
    };
    style.width.max(0.0) / 2.0 * miter.max(std::f64::consts::SQRT_2)
}

/// `text` as canvas text draws and measures it: one line, with every line break and tab a space
/// (docs/canvas.md "Text"). Toolkits disagree on a line break inside a line, so none sees one.
#[must_use]
pub fn one_line(text: &str) -> std::borrow::Cow<'_, str> {
    let breaks = |c: char| matches!(c, '\t'..='\r' | '\u{85}' | '\u{2028}' | '\u{2029}');
    if text.contains(breaks) {
        text.replace("\r\n", " ").replace(breaks, " ").into()
    } else {
        text.into()
    }
}

/// Whether `text` may hold an emoji, which brings its own colors: a toolkit whose text drawing
/// leaves those opaque has to fade such text as a picture. Answers `true` for some plain symbols
/// too.
#[must_use]
pub fn may_hold_emoji(text: &str) -> bool {
    text.chars().any(|c| {
        matches!(
            c,
            '\u{a9}' | '\u{ae}' | '\u{203c}'..='\u{2bff}' | '\u{3030}' | '\u{303d}' | '\u{3297}'
                | '\u{3299}' | '\u{fe0f}' | '\u{1f000}'..
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Color, LineJoin, Paint, Shadow, Stamp};

    fn fill(r: Rect) -> DrawOp {
        DrawOp::Fill(Shape::Rect(r), Paint::from(Color::BLACK))
    }

    #[test]
    fn canvas_text_is_one_line() {
        assert_eq!(one_line("a b"), "a b");
        assert_eq!(one_line("a\nb\r\nc\td\u{2028}e"), "a b c d e");
        assert!(may_hold_emoji("a 😀") && may_hold_emoji("☺\u{fe0f}"));
        assert!(!may_hold_emoji("Größe 漢字 – “x”"));
    }

    #[test]
    fn color_matrices_do_what_they_say() {
        let near = |a: [f64; 4], b: [f64; 4]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 2e-3);
        let c = [0.8, 0.4, 0.1, 0.5];
        assert!(near(ColorMatrix::IDENTITY.apply(c), c));
        assert!(near(ColorMatrix::INVERT.apply(c), [0.2, 0.6, 0.9, 0.5]));
        assert!(near(ColorMatrix::saturation(1.0).apply(c), c));
        let gray = ColorMatrix::grayscale().apply(c);
        assert!((gray[0] - gray[1]).abs() < 1e-9 && (gray[1] - gray[2]).abs() < 1e-9);
        assert!(near(
            ColorMatrix::brightness(0.1).apply(c),
            [0.9, 0.5, 0.2, 0.5]
        ));
        assert!(near(
            ColorMatrix::contrast(0.0).apply(c),
            [0.5, 0.5, 0.5, 0.5]
        ));
        assert!(near(ColorMatrix::hue_rotation(Angle::ZERO).apply(c), c));
        assert!(near(
            ColorMatrix::hue_rotation(Angle::deg(360.0)).apply(c),
            c
        ));
        // `then` is the first matrix followed by the second.
        let both = ColorMatrix::brightness(0.1).then(ColorMatrix::INVERT);
        assert!(near(
            both.apply(c),
            ColorMatrix::INVERT.apply(ColorMatrix::brightness(0.1).apply(c))
        ));
        // The 8-bit form agrees, through premultiplication and in a painter's own byte order.
        let mut bgra = [13u8, 51, 102, 128];
        ColorMatrix::INVERT.apply_premultiplied(&mut bgra, [2, 1, 0, 3]);
        assert_eq!(bgra[3], 128);
        assert!(
            bgra[0].abs_diff(115) <= 1 && bgra[1].abs_diff(77) <= 1 && bgra[2].abs_diff(26) <= 1
        );
    }

    #[test]
    fn a_blur_spreads_evenly_and_keeps_its_weight() {
        let (w, h) = (41, 41);
        let mut px = vec![0u8; w * h * 4];
        for y in 15..26 {
            for x in 15..26 {
                px[(y * w + x) * 4..][..4].copy_from_slice(&[200, 200, 200, 200]);
            }
        }
        let before: u32 = px.iter().map(|v| u32::from(*v)).sum();
        blur_premultiplied(&mut px, w, h, w * 4, 3.0);
        let after: u32 = px.iter().map(|v| u32::from(*v)).sum();
        assert!(after.abs_diff(before) < before / 20, "{before} {after}");
        let at = |x: usize, y: usize| px[(y * w + x) * 4];
        assert_eq!(at(20, 12), at(12, 20));
        assert_eq!(at(20, 12), at(20, 28));
        assert!(at(20, 20) > at(20, 14) && at(20, 14) > at(20, 11));
        assert!(at(20, 11) > 0 && at(0, 0) == 0);
    }

    #[test]
    fn gradients_repeat_and_mirror() {
        let g = LinearGradient::horizontal(Color::BLACK, Color::WHITE);
        let at = |g: &LinearGradient| g.stops.iter().map(|s| s.0).collect::<Vec<_>>();
        assert_eq!(at(&g.clone().repeated(2)), [0.0, 0.5, 0.5, 1.0]);
        let m = g.clone().mirrored(2);
        assert_eq!(at(&m), [0.0, 0.5, 0.5, 1.0]);
        assert_eq!(m.stops[2].1, m.stops[1].1);
        assert_eq!(m.stops[3].1, m.stops[0].1);
        assert_eq!(g.clone().repeated(0), g);
        // Stops short of the ends: every run keeps their colors out to its own ends.
        let mut inner = g;
        inner.stops = vec![(0.25, Color::BLACK.into()), (0.75, Color::WHITE.into())];
        assert_eq!(inner.clone().repeated(1), inner);
        let colors =
            |g: &LinearGradient| g.stops.iter().map(|s| s.1.resolved().r).collect::<Vec<_>>();
        let twice = inner.clone().repeated(2);
        assert_eq!(at(&twice), [0.0, 0.125, 0.375, 0.5, 0.5, 0.625, 0.875, 1.0]);
        assert_eq!(colors(&twice), [0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 1.0, 1.0]);
        let back = inner.mirrored(2);
        assert_eq!(at(&back), at(&twice));
        assert_eq!(colors(&back), [0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 0.0, 0.0]);
    }

    #[test]
    fn hit_testing_follows_the_drawing() {
        let r = Rect::new(10.0, 10.0, 40.0, 20.0);
        assert!(Shape::Rect(r).contains(Point::new(11.0, 11.0)));
        assert!(Shape::Ellipse(r).contains(Point::new(30.0, 11.0)));
        assert!(!Shape::Ellipse(r).contains(Point::new(12.0, 11.0)));
        assert!(!Shape::RoundedRect(r, 8.0).contains(Point::new(11.0, 11.0)));
        assert!(Shape::RoundedRect(r, 8.0).contains(Point::new(14.0, 14.0)));
        // A concave polygon: the notch is outside.
        let arrow = Shape::Polygon(vec![
            Point::new(0.0, 0.0),
            Point::new(20.0, 10.0),
            Point::new(0.0, 20.0),
            Point::new(8.0, 10.0),
        ]);
        assert!(arrow.contains(Point::new(12.0, 10.0)));
        assert!(!arrow.contains(Point::new(3.0, 10.0)));
        // Two circles the same way round: a hole under even-odd, solid under non-zero.
        let ring = |rule| {
            let mut p = Shape::Ellipse(Rect::new(0.0, 0.0, 40.0, 40.0)).to_path();
            p.segs.extend(
                Shape::Ellipse(Rect::new(10.0, 10.0, 20.0, 20.0))
                    .to_path()
                    .segs,
            );
            p.rule = rule;
            p
        };
        assert!(ring(FillRule::NonZero).contains(Point::new(20.0, 20.0)));
        assert!(!ring(FillRule::EvenOdd).contains(Point::new(20.0, 20.0)));
        assert!(ring(FillRule::EvenOdd).contains(Point::new(5.0, 20.0)));
    }

    #[test]
    fn outlines_hit_within_their_width() {
        let line = Shape::Line(Point::new(0.0, 0.0), Point::new(100.0, 0.0));
        assert!(!line.contains(Point::new(50.0, 0.0)));
        assert!(line.outline_contains(Point::new(50.0, 4.0), 10.0));
        assert!(!line.outline_contains(Point::new(50.0, 6.0), 10.0));
        assert!(!line.outline_contains(Point::new(110.0, 0.0), 10.0));
        // An arc along a wide ellipse, not a circle: its rightmost point is the box's edge.
        let arc = Shape::Arc {
            rect: Rect::new(0.0, 0.0, 200.0, 50.0),
            start: Angle::deg(-45.0),
            sweep: Angle::deg(90.0),
        };
        assert!(arc.outline_contains(Point::new(200.0, 25.0), 2.0));
        // The chord that would close it is not part of the line.
        assert!(!arc.outline_contains(Point::new(171.0, 25.0), 2.0));
    }

    #[test]
    fn outside_is_everything_else() {
        let hole = Shape::Ellipse(Rect::new(10.0, 10.0, 20.0, 20.0)).outside();
        assert!(!hole.contains(Point::new(20.0, 20.0)));
        assert!(hole.contains(Point::new(5.0, 5.0)));
    }

    /// Whether `shape` and its outside split the plane between them, asked on a grid, away
    /// from the outline.
    fn splits_the_plane(shape: &Shape, ctm: &Affine) {
        let outside = shape.outside_under(ctm);
        for i in 0..70 {
            for j in 0..70 {
                let p = Point::new(f64::from(i) + 0.37, f64::from(j) + 0.41);
                if !shape.outline_contains(p, 0.5) {
                    assert_ne!(shape.contains(p), outside.contains(p), "{p:?} of {shape:?}");
                }
            }
        }
    }

    #[test]
    fn outside_leaves_out_every_overlap() {
        let path = |shapes: &[Shape], rule| {
            Shape::Path(Path {
                segs: shapes.iter().flat_map(|s| s.to_path().segs).collect(),
                rule,
            })
        };
        let rect = |x, y, w, h| Shape::Rect(Rect::new(x, y, w, h));
        let round = |x, y, d| Shape::Ellipse(Rect::new(x, y, d, d));
        let star = Shape::Polygon(
            (0..5)
                .map(|i| {
                    let (sin, cos) = Angle::deg(f64::from(i) * 144.0 - 90.0).sin_cos();
                    Point::new(35.0 + 30.0 * cos, 35.0 + 30.0 * sin)
                })
                .collect(),
        );
        // The other way round, so that it cuts a hole.
        let hole = Shape::Polygon(vec![
            Point::new(20.0, 20.0),
            Point::new(20.0, 30.0),
            Point::new(30.0, 30.0),
            Point::new(30.0, 20.0),
        ]);
        let shapes = [
            path(
                &[rect(10.0, 10.0, 20.0, 20.0), rect(20.0, 20.0, 20.0, 20.0)],
                FillRule::NonZero,
            ),
            path(
                &[rect(10.0, 10.0, 20.0, 20.0), rect(20.0, 20.0, 20.0, 20.0)],
                FillRule::EvenOdd,
            ),
            // Side by side, one inside the other, one twice over, and a hole.
            path(
                &[rect(10.0, 10.0, 20.0, 20.0), rect(30.0, 10.0, 20.0, 20.0)],
                FillRule::NonZero,
            ),
            path(
                &[rect(10.0, 10.0, 40.0, 40.0), rect(20.0, 20.0, 10.0, 10.0)],
                FillRule::NonZero,
            ),
            path(
                &[rect(10.0, 10.0, 40.0, 40.0), rect(10.0, 10.0, 40.0, 40.0)],
                FillRule::NonZero,
            ),
            path(
                &[rect(10.0, 10.0, 40.0, 40.0), hole.clone()],
                FillRule::NonZero,
            ),
            path(
                &[round(5.0, 5.0, 40.0), round(25.0, 15.0, 40.0), hole],
                FillRule::NonZero,
            ),
            path(&[round(5.0, 5.0, 40.0), star.clone()], FillRule::NonZero),
            star,
            Shape::Arc {
                rect: Rect::new(5.0, 5.0, 50.0, 40.0),
                start: Angle::deg(20.0),
                sweep: Angle::deg(500.0),
            },
        ];
        for shape in &shapes {
            splits_the_plane(shape, &Affine::IDENTITY);
            splits_the_plane(shape, &Affine::scale(0.5, 0.5));
            splits_the_plane(
                shape,
                &Affine::rotate(Angle::deg(30.0)).then(Affine::scale(4.0, 4.0)),
            );
        }
        // Contours that do not overlap keep their curves.
        let apart = path(
            &[round(0.0, 0.0, 10.0), round(20.0, 0.0, 10.0)],
            FillRule::NonZero,
        );
        let Shape::Path(kept) = apart.outside() else {
            panic!("a path");
        };
        assert_eq!(
            kept.segs
                .iter()
                .filter(|s| matches!(s, PathSeg::Cubic(..)))
                .count(),
            8
        );
        // The outline of two overlapping squares, and nothing more: eight corners.
        let Shape::Path(merged) = shapes[0].outside() else {
            panic!("a path");
        };
        assert!(merged.segs.len() <= 5 + 11, "{:?}", merged.segs);
    }

    #[test]
    fn outside_reaches_past_the_canvas_under_any_transform() {
        let hole = Shape::Ellipse(Rect::new(10.0, 10.0, 20.0, 20.0));
        for m in [
            Affine::scale(0.001, 0.001),
            Affine::translate(3.0e6, -2.0e6),
            Affine::rotate(Angle::deg(40.0)).then(Affine::scale(0.01, 0.002)),
        ] {
            let outside = hole.outside_under(&m);
            // The corners of a large canvas, in the drawing's own coordinates.
            for (x, y) in [(0.0, 0.0), (5000.0, 0.0), (0.0, 5000.0), (5000.0, 5000.0)] {
                let p = m.invert_apply(Point::new(x, y)).unwrap();
                assert!(outside.contains(p), "{x}, {y} under {m:?}");
            }
        }
        let shrunk = hole.outside_under(&Affine::scale(0.001, 0.001));
        assert!(!shrunk.contains(Point::new(20.0, 20.0)));
    }

    #[test]
    fn operations_off_the_canvas_are_left_out() {
        let mut v = Visibility::new(Size::new(100.0, 100.0));
        assert!(v.shows(&fill(Rect::new(-5.0, 0.0, 10.0, 10.0))));
        assert!(!v.shows(&fill(Rect::new(-50.0, 0.0, 10.0, 10.0))));
        // Panned into view, and back out again after the restore.
        assert!(v.shows(&DrawOp::Save));
        assert!(v.shows(&DrawOp::Concat(Affine::translate(60.0, 0.0))));
        assert!(v.shows(&fill(Rect::new(-50.0, 0.0, 10.0, 10.0))));
        // A clip narrows what counts.
        assert!(v.shows(&DrawOp::Clip(Shape::Rect(Rect::new(0.0, 0.0, 10.0, 10.0)))));
        assert!(!v.shows(&fill(Rect::new(-50.0, 0.0, 10.0, 10.0))));
        assert!(v.shows(&DrawOp::Restore));
        assert!(!v.shows(&fill(Rect::new(-50.0, 0.0, 10.0, 10.0))));
    }

    #[test]
    fn strokes_shadows_and_blurs_reach_past_their_shape() {
        let edge = Shape::Rect(Rect::new(110.0, 10.0, 10.0, 10.0));
        let stroke = |width, join| {
            DrawOp::Stroke(
                edge.clone(),
                Color::BLACK.into(),
                StrokeStyle {
                    width,
                    join,
                    ..Default::default()
                },
            )
        };
        let mut v = Visibility::new(Size::new(100.0, 100.0));
        assert!(!v.shows(&stroke(4.0, LineJoin::Round)));
        assert!(v.shows(&stroke(4.0, LineJoin::Miter)));
        let square = fill(Rect::new(110.0, 10.0, 10.0, 10.0));
        assert!(!v.shows(&square));
        v.shows(&DrawOp::Save);
        v.shows(&DrawOp::Shadow(Some(Shadow::new(Color::BLACK, 10.0))));
        assert!(v.shows(&square));
        v.shows(&DrawOp::Restore);
        assert!(!v.shows(&square));
        v.shows(&DrawOp::Layer(Box::new(LayerStyle::blur(10.0))));
        assert!(v.shows(&square));
        v.shows(&DrawOp::Restore);
        assert!(!v.shows(&square));
    }

    #[test]
    fn a_layer_adds_its_own_shadow_to_those_inside_it() {
        let shadow = |dx| DrawOp::Shadow(Some(Shadow::new(Color::BLACK, 0.0).offset(dx, 0.0)));
        let square = fill(Rect::new(-35.0, 10.0, 10.0, 10.0));
        let mut v = Visibility::new(Size::new(100.0, 100.0));
        v.shows(&shadow(40.0));
        v.shows(&DrawOp::Layer(Box::default()));
        assert!(v.shows(&square));
        v.shows(&shadow(10.0));
        assert!(v.shows(&square));
        assert!(!v.shows(&fill(Rect::new(-70.0, 10.0, 10.0, 10.0))));
        v.shows(&DrawOp::Shadow(None));
        assert!(v.shows(&square));
        v.shows(&DrawOp::Restore);
        // The one outside is in force again, alone.
        assert!(v.shows(&square));
        assert!(!v.shows(&fill(Rect::new(-55.0, 10.0, 10.0, 10.0))));
        // A mask casts nothing.
        v.shows(&DrawOp::Layer(Box::new(LayerStyle::mask())));
        assert!(!v.shows(&square));
    }

    #[test]
    fn a_mark_near_the_edge_does_not_stay_inside() {
        let area = Rect::new(0.0, 0.0, 100.0, 100.0);
        let inside = |ops: &[DrawOp]| stays_inside(ops, Affine::IDENTITY, area);
        let square = |x| fill(Rect::new(x, 10.0, 10.0, 10.0));
        assert!(inside(&[square(40.0), square(80.0)]));
        assert!(!inside(&[square(40.0), square(95.0)]));
        assert!(!inside(&[square(f64::NAN)]));
        let moved = |x| DrawOp::Concat(Affine::translate(x, 0.0));
        assert!(!inside(&[moved(20.0), square(80.0)]));
        assert!(inside(&[
            DrawOp::Save,
            moved(90.0),
            DrawOp::Restore,
            square(80.0)
        ]));
        assert!(!stays_inside(
            &[square(40.0)],
            Affine::scale(4.0, 4.0),
            area
        ));
        // A shadow inside counts, and so does text by a guess at its size.
        let shadow = DrawOp::Shadow(Some(Shadow::new(Color::BLACK, 0.0).offset(20.0, 0.0)));
        assert!(!inside(&[shadow, square(75.0)]));
        let text = |x| DrawOp::Text {
            text: "ab".into(),
            at: Point::new(x, 50.0),
            size: 10.0,
            color: Color::BLACK,
            anchor: crate::TextAnchor::LEADING,
            font: crate::CanvasFont::default(),
        };
        assert!(inside(&[text(50.0)]));
        assert!(!inside(&[text(90.0)]));
    }

    #[test]
    fn a_batch_shows_when_any_copy_does() {
        let batch = |at| {
            DrawOp::Stamp(Box::new(Stamp {
                shape: Shape::Rect(Rect::new(-2.0, -2.0, 4.0, 4.0)),
                at,
                paint: Color::BLACK.into(),
                stroke: None,
            }))
        };
        let mut v = Visibility::new(Size::new(100.0, 100.0));
        assert!(!v.shows(&batch(vec![Point::new(200.0, 0.0), Point::new(-20.0, 0.0)])));
        assert!(v.shows(&batch(vec![Point::new(200.0, 0.0), Point::new(50.0, 50.0)])));
        // An odd number never hides anything.
        assert!(v.shows(&batch(vec![Point::new(f64::NAN, 0.0)])));
    }

    #[test]
    fn full_turn_spans_the_turn() {
        let red = Color::rgba(1.0, 0.0, 0.0, 1.0);
        let blue = Color::rgba(0.0, 0.0, 1.0, 1.0);
        assert_eq!(full_turn(&[]), []);
        assert_eq!(
            full_turn(&[(0.25, red), (0.75, blue)]),
            vec![(0.0, red), (0.25, red), (0.75, blue), (1.0, blue)]
        );
        assert_eq!(
            full_turn(&[(0.0, red), (1.0, blue)]),
            vec![(0.0, red), (1.0, blue)]
        );
        // Out-of-range and descending offsets are pulled into an ascending 0..=1 run.
        assert_eq!(
            full_turn(&[(-0.5, red), (0.5, blue), (0.2, red), (1.5, blue)]),
            vec![(0.0, red), (0.5, blue), (0.5, red), (1.0, blue)]
        );
    }
}
