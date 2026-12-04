// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

//! day-geometry: plain `Copy` value types shared by layout, canvas, and the toolkit spec.
//! Everything is in points (density-independent); backends convert to device pixels (§7.9).

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

impl Point {
    pub const ZERO: Point = Point { x: 0.0, y: 0.0 };
    #[inline]
    pub const fn new(x: f64, y: f64) -> Self {
        Point { x, y }
    }
    #[inline]
    #[must_use]
    pub fn offset(self, dx: f64, dy: f64) -> Self {
        Point::new(self.x + dx, self.y + dy)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Size {
    pub width: f64,
    pub height: f64,
}

impl Size {
    pub const ZERO: Size = Size {
        width: 0.0,
        height: 0.0,
    };
    #[inline]
    pub const fn new(width: f64, height: f64) -> Self {
        Size { width, height }
    }
    #[inline]
    #[must_use]
    pub fn max(self, other: Size) -> Size {
        Size::new(self.width.max(other.width), self.height.max(other.height))
    }
    /// Approximate equality on the half-pixel epsilon used by frame diffing (§7.9).
    #[inline]
    #[must_use]
    pub fn approx_eq(self, other: Size, eps: f64) -> bool {
        (self.width - other.width).abs() <= eps && (self.height - other.height).abs() <= eps
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub origin: Point,
    pub size: Size,
}

impl Rect {
    pub const ZERO: Rect = Rect {
        origin: Point::ZERO,
        size: Size::ZERO,
    };
    #[inline]
    pub const fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        Rect {
            origin: Point::new(x, y),
            size: Size::new(width, height),
        }
    }
    #[inline]
    pub fn from_size(size: Size) -> Self {
        Rect {
            origin: Point::ZERO,
            size,
        }
    }
    #[inline]
    #[must_use]
    pub fn min_x(&self) -> f64 {
        self.origin.x
    }
    #[inline]
    #[must_use]
    pub fn min_y(&self) -> f64 {
        self.origin.y
    }
    #[inline]
    #[must_use]
    pub fn max_x(&self) -> f64 {
        self.origin.x + self.size.width
    }
    #[inline]
    #[must_use]
    pub fn max_y(&self) -> f64 {
        self.origin.y + self.size.height
    }
    #[inline]
    pub fn center(&self) -> Point {
        Point::new(
            self.origin.x + self.size.width / 2.0,
            self.origin.y + self.size.height / 2.0,
        )
    }
    #[inline]
    #[must_use]
    pub fn inset(&self, d: f64) -> Rect {
        self.inset_by(Insets::all(d))
    }
    #[must_use]
    pub fn inset_by(&self, i: Insets) -> Rect {
        Rect::new(
            self.origin.x + i.leading,
            self.origin.y + i.top,
            (self.size.width - i.leading - i.trailing).max(0.0),
            (self.size.height - i.top - i.bottom).max(0.0),
        )
    }
    #[must_use]
    pub fn intersects(&self, other: &Rect) -> bool {
        self.min_x() < other.max_x()
            && other.min_x() < self.max_x()
            && self.min_y() < other.max_y()
            && other.min_y() < self.max_y()
    }
    /// Approximate equality on the half-pixel epsilon used by frame diffing (§7.9).
    #[must_use]
    pub fn approx_eq(&self, other: &Rect, eps: f64) -> bool {
        (self.origin.x - other.origin.x).abs() <= eps
            && (self.origin.y - other.origin.y).abs() <= eps
            && self.size.approx_eq(other.size, eps)
    }
}

/// A 2-D affine transform (CoreGraphics row-vector convention): a point `p` maps to
/// `(a·p.x + c·p.y + tx, b·p.x + d·p.y + ty)`. Used by canvas transform ops for shape
/// rotate/scale/offset; every native 2-D context concatenates it onto its CTM identically.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Affine {
    pub a: f64,
    pub b: f64,
    pub c: f64,
    pub d: f64,
    pub tx: f64,
    pub ty: f64,
}

impl Affine {
    pub const IDENTITY: Affine = Affine {
        a: 1.0,
        b: 0.0,
        c: 0.0,
        d: 1.0,
        tx: 0.0,
        ty: 0.0,
    };

    #[inline]
    pub const fn translate(x: f64, y: f64) -> Affine {
        Affine {
            a: 1.0,
            b: 0.0,
            c: 0.0,
            d: 1.0,
            tx: x,
            ty: y,
        }
    }
    #[inline]
    pub const fn scale(sx: f64, sy: f64) -> Affine {
        Affine {
            a: sx,
            b: 0.0,
            c: 0.0,
            d: sy,
            tx: 0.0,
            ty: 0.0,
        }
    }
    /// Rotation by `angle` (counter-clockwise in a y-up space; clockwise on y-down screens).
    #[inline]
    pub fn rotate(angle: Angle) -> Affine {
        let (s, cos) = angle.radians().sin_cos();
        Affine {
            a: cos,
            b: s,
            c: -s,
            d: cos,
            tx: 0.0,
            ty: 0.0,
        }
    }
    /// `self` applied first, then `other` (row-vector product `self · other`).
    #[inline]
    #[must_use]
    pub fn then(self, o: Affine) -> Affine {
        Affine {
            a: self.a * o.a + self.b * o.c,
            b: self.a * o.b + self.b * o.d,
            c: self.c * o.a + self.d * o.c,
            d: self.c * o.b + self.d * o.d,
            tx: self.tx * o.a + self.ty * o.c + o.tx,
            ty: self.tx * o.b + self.ty * o.d + o.ty,
        }
    }
    #[inline]
    pub fn apply(&self, p: Point) -> Point {
        Point::new(
            self.a * p.x + self.c * p.y + self.tx,
            self.b * p.x + self.d * p.y + self.ty,
        )
    }
    /// Map a point back through the inverse (for hit-testing a transformed shape). None if singular.
    #[must_use]
    pub fn invert_apply(&self, p: Point) -> Option<Point> {
        let det = self.a * self.d - self.b * self.c;
        if det.abs() < 1e-12 {
            return None;
        }
        let inv = 1.0 / det;
        let x = p.x - self.tx;
        let y = p.y - self.ty;
        Some(Point::new(
            (x * self.d - y * self.c) * inv,
            (y * self.a - x * self.b) * inv,
        ))
    }
    #[inline]
    #[must_use]
    pub fn is_identity(&self) -> bool {
        *self == Affine::IDENTITY
    }
    #[inline]
    #[must_use]
    pub fn as_array(&self) -> [f64; 6] {
        [self.a, self.b, self.c, self.d, self.tx, self.ty]
    }
    #[inline]
    pub fn from_array(m: [f64; 6]) -> Affine {
        Affine {
            a: m[0],
            b: m[1],
            c: m[2],
            d: m[3],
            tx: m[4],
            ty: m[5],
        }
    }
}

/// Logical insets: `leading`/`trailing` resolve against the layout direction at place time (§7.8).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Insets {
    pub top: f64,
    pub leading: f64,
    pub bottom: f64,
    pub trailing: f64,
}

impl Insets {
    pub const ZERO: Insets = Insets {
        top: 0.0,
        leading: 0.0,
        bottom: 0.0,
        trailing: 0.0,
    };
    /// Four explicit edges, in the order they are named.
    #[inline]
    #[must_use]
    pub const fn new(top: f64, leading: f64, bottom: f64, trailing: f64) -> Self {
        Insets {
            top,
            leading,
            bottom,
            trailing,
        }
    }
    #[inline]
    #[must_use]
    pub const fn all(d: f64) -> Self {
        Insets {
            top: d,
            leading: d,
            bottom: d,
            trailing: d,
        }
    }
    #[inline]
    #[must_use]
    pub const fn symmetric(horizontal: f64, vertical: f64) -> Self {
        Insets {
            top: vertical,
            leading: horizontal,
            bottom: vertical,
            trailing: horizontal,
        }
    }
    /// `d` on the leading and trailing edges, nothing above or below.
    #[inline]
    #[must_use]
    pub const fn horizontal(d: f64) -> Self {
        Insets::symmetric(d, 0.0)
    }
    /// `d` above and below, nothing on the sides.
    #[inline]
    #[must_use]
    pub const fn vertical(d: f64) -> Self {
        Insets::symmetric(0.0, d)
    }
    /// `d` above, nothing elsewhere.
    #[inline]
    #[must_use]
    pub const fn top(d: f64) -> Self {
        Insets {
            top: d,
            ..Insets::ZERO
        }
    }
    /// `d` below, nothing elsewhere.
    #[inline]
    #[must_use]
    pub const fn bottom(d: f64) -> Self {
        Insets {
            bottom: d,
            ..Insets::ZERO
        }
    }
    /// `d` on the leading edge, nothing elsewhere.
    #[inline]
    #[must_use]
    pub const fn leading(d: f64) -> Self {
        Insets {
            leading: d,
            ..Insets::ZERO
        }
    }
    /// `d` on the trailing edge, nothing elsewhere.
    #[inline]
    #[must_use]
    pub const fn trailing(d: f64) -> Self {
        Insets {
            trailing: d,
            ..Insets::ZERO
        }
    }
    /// The width the insets take: leading plus trailing.
    #[inline]
    #[must_use]
    pub fn horizontal_total(&self) -> f64 {
        self.leading + self.trailing
    }
    /// The height the insets take: top plus bottom.
    #[inline]
    #[must_use]
    pub fn vertical_total(&self) -> f64 {
        self.top + self.bottom
    }
}

/// The same inset on all four sides: what a bare number means wherever insets are taken
/// (`.padding(8.0)`).
impl From<f64> for Insets {
    fn from(d: f64) -> Self {
        Insets::all(d)
    }
}

/// sRGB color, 0.0–1.0 components. Semantic theme tokens (§6.3) resolve to these in the backend.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Color {
    pub r: f64,
    pub g: f64,
    pub b: f64,
    pub a: f64,
}

impl Color {
    pub const fn rgba(r: f64, g: f64, b: f64, a: f64) -> Self {
        Color { r, g, b, a }
    }
    pub const fn rgb(r: f64, g: f64, b: f64) -> Self {
        Color::rgba(r, g, b, 1.0)
    }
    pub const BLACK: Color = Color::rgb(0.0, 0.0, 0.0);
    pub const WHITE: Color = Color::rgb(1.0, 1.0, 1.0);
    pub const CLEAR: Color = Color::rgba(0.0, 0.0, 0.0, 0.0);
    /// 0xRRGGBB
    pub const fn hex(v: u32) -> Self {
        Color::rgb(
            ((v >> 16) & 0xff) as f64 / 255.0,
            ((v >> 8) & 0xff) as f64 / 255.0,
            (v & 0xff) as f64 / 255.0,
        )
    }

    /// From HSL: `h` in degrees (wraps mod 360), `s`/`l` in `0.0..=1.0`. `Color` is the one color
    /// type every parameter accepts, so this makes HSL usable everywhere a color is.
    pub fn hsl(h: f64, s: f64, l: f64) -> Self {
        Color::hsla(h, s, l, 1.0)
    }
    pub fn hsla(h: f64, s: f64, l: f64, a: f64) -> Self {
        let (s, l) = (s.clamp(0.0, 1.0), l.clamp(0.0, 1.0));
        if s == 0.0 {
            return Color::rgba(l, l, l, a);
        }
        let hk = h.rem_euclid(360.0) / 360.0;
        let q = if l < 0.5 {
            l * (1.0 + s)
        } else {
            l + s - l * s
        };
        let p = 2.0 * l - q;
        Color::rgba(
            hue2rgb(p, q, hk + 1.0 / 3.0),
            hue2rgb(p, q, hk),
            hue2rgb(p, q, hk - 1.0 / 3.0),
            a,
        )
    }

    /// From HSV/HSB: `h` degrees (wraps), `s`/`v` in `0.0..=1.0`.
    pub fn hsv(h: f64, s: f64, v: f64) -> Self {
        Color::hsva(h, s, v, 1.0)
    }
    pub fn hsva(h: f64, s: f64, v: f64, a: f64) -> Self {
        let (s, v) = (s.clamp(0.0, 1.0), v.clamp(0.0, 1.0));
        let hh = h.rem_euclid(360.0) / 60.0;
        let c = v * s;
        let x = c * (1.0 - (hh % 2.0 - 1.0).abs());
        let m = v - c;
        let (r, g, b) = match hh as i32 {
            0 => (c, x, 0.0),
            1 => (x, c, 0.0),
            2 => (0.0, c, x),
            3 => (0.0, x, c),
            4 => (x, 0.0, c),
            _ => (c, 0.0, x),
        };
        Color::rgba(r + m, g + m, b + m, a)
    }

    /// Decompose to `(hue°, saturation, lightness)` (HSL). Hue is `0.0` for grays.
    #[must_use]
    #[expect(
        clippy::float_cmp,
        reason = "`max` is a copy of one of the three channels, so equality is exact"
    )]
    pub fn to_hsl(&self) -> (f64, f64, f64) {
        let (r, g, b) = (self.r, self.g, self.b);
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        let l = f64::midpoint(max, min);
        let d = max - min;
        if d.abs() < 1e-9 {
            return (0.0, 0.0, l);
        }
        let s = d / (1.0 - (2.0 * l - 1.0).abs());
        let h = if max == r {
            60.0 * (((g - b) / d).rem_euclid(6.0))
        } else if max == g {
            60.0 * ((b - r) / d + 2.0)
        } else {
            60.0 * ((r - g) / d + 4.0)
        };
        (h.rem_euclid(360.0), s.clamp(0.0, 1.0), l)
    }

    /// Decompose to `(hue°, saturation, value)` (HSV/HSB), the model every native color picker's
    /// spectrum tab is built on, so this is what a renderer seeds its sliders from. Hue is `0.0`
    /// for grays. Inverse of [`Color::hsv`].
    #[must_use]
    #[expect(
        clippy::float_cmp,
        reason = "`max` is a copy of one of the three channels, so equality is exact"
    )]
    pub fn to_hsv(&self) -> (f64, f64, f64) {
        let (r, g, b) = (self.r, self.g, self.b);
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        let d = max - min;
        if d.abs() < 1e-9 {
            return (0.0, 0.0, max);
        }
        let h = if max == r {
            60.0 * (((g - b) / d).rem_euclid(6.0))
        } else if max == g {
            60.0 * ((b - r) / d + 2.0)
        } else {
            60.0 * ((r - g) / d + 4.0)
        };
        (h.rem_euclid(360.0), d / max, max)
    }

    /// The same color at a different opacity: what a picker's alpha slider produces, and what
    /// tinting a surface down to a wash needs (`palette.with_alpha(0.14)`).
    #[must_use]
    pub fn with_alpha(self, a: f64) -> Color {
        Color { a, ..self }
    }

    /// `#rrggbb`, or `#rrggbbaa` when the color is not fully opaque. The 8-bit form every
    /// platform's own color field speaks, and what [`Color::parse`] round-trips.
    #[must_use]
    pub fn to_hex_string(&self) -> String {
        let q = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        if self.a >= 1.0 {
            format!("#{:02x}{:02x}{:02x}", q(self.r), q(self.g), q(self.b))
        } else {
            format!(
                "#{:02x}{:02x}{:02x}{:02x}",
                q(self.r),
                q(self.g),
                q(self.b),
                q(self.a)
            )
        }
    }

    /// Parse a color from either interchange form:
    ///
    /// - **hex**: `#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa` (the leading `#` optional). What a
    ///   person types, and what an 8-bit platform field (`<input type="color">`, `Windows.UI.Color`,
    ///   `android.graphics.Color`) hands back.
    /// - **components**: 3 or 4 space-separated floats in `0.0..=1.0`, `"r g b"` / `"r g b a"`.
    ///   The lossless form, for the toolkits whose picker really is float-precision (`NSColor`,
    ///   `GdkRGBA`, `QColor::getRgbF`).
    ///
    /// `None` on anything else. See [docs/color.md](https://daybrite.dev/docs/reference/color) for
    /// why the currency stays sRGB for now and what a wider one would carry.
    #[must_use]
    pub fn parse(s: &str) -> Option<Color> {
        let s = s.trim();
        let hex = s.strip_prefix('#').unwrap_or(s);
        if !hex.is_empty() && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            let nib = |i: usize| u8::from_str_radix(&hex[i..=i], 16).ok().map(f64::from);
            let byte = |i: usize| {
                u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16)
                    .ok()
                    .map(f64::from)
            };
            return match hex.len() {
                3 | 4 => Some(Color::rgba(
                    nib(0)? / 15.0,
                    nib(1)? / 15.0,
                    nib(2)? / 15.0,
                    if hex.len() == 4 { nib(3)? / 15.0 } else { 1.0 },
                )),
                6 | 8 => Some(Color::rgba(
                    byte(0)? / 255.0,
                    byte(1)? / 255.0,
                    byte(2)? / 255.0,
                    if hex.len() == 8 {
                        byte(3)? / 255.0
                    } else {
                        1.0
                    },
                )),
                _ => None,
            };
        }
        let mut it = s.split_whitespace();
        let (r, g, b) = (
            it.next()?.parse::<f64>().ok()?,
            it.next()?.parse::<f64>().ok()?,
            it.next()?.parse::<f64>().ok()?,
        );
        let a = match it.next() {
            Some(a) => a.parse::<f64>().ok()?,
            None => 1.0,
        };
        if it.next().is_some() {
            return None;
        }
        Some(Color::rgba(
            r.clamp(0.0, 1.0),
            g.clamp(0.0, 1.0),
            b.clamp(0.0, 1.0),
            a.clamp(0.0, 1.0),
        ))
    }

    /// Interpolate toward `to` in HSL space, taking the shortest hue arc (`t` in `0.0..=1.0`). A
    /// hue-space blend (red→green sweeps through yellow) rather than the muddy RGB straight line,
    /// used by the canvas / self-driven animation path (native widget color animation interpolates
    /// in the toolkit's own space).
    #[must_use]
    pub fn lerp_hsl(self, to: Color, t: f64) -> Color {
        let (h0, s0, l0) = self.to_hsl();
        let (h1, s1, l1) = to.to_hsl();
        let mut dh = (h1 - h0).rem_euclid(360.0);
        if dh > 180.0 {
            dh -= 360.0;
        }
        let lerp = |a: f64, b: f64| a + (b - a) * t;
        Color::hsla(h0 + dh * t, lerp(s0, s1), lerp(l0, l1), lerp(self.a, to.a))
    }
}

// --- Perceptual color: OKLab, contrast, and the app tint ----------------------------------------

fn srgb_to_linear(c: f64) -> f64 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_to_srgb(c: f64) -> f64 {
    if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

/// OKLab to linear sRGB, unclamped: a component outside `0.0..=1.0` is a color sRGB cannot show.
fn oklab_to_linear([l, a, b]: [f64; 3]) -> [f64; 3] {
    let l_ = l + 0.396_337_777_4 * a + 0.215_803_757_3 * b;
    let m_ = l - 0.105_561_345_8 * a - 0.063_854_172_8 * b;
    let s_ = l - 0.089_484_177_5 * a - 1.291_485_548_0 * b;
    let (l3, m3, s3) = (l_ * l_ * l_, m_ * m_ * m_, s_ * s_ * s_);
    [
        4.076_741_662_1 * l3 - 3.307_711_591_3 * m3 + 0.230_969_929_2 * s3,
        -1.268_438_004_6 * l3 + 2.609_757_401_1 * m3 - 0.341_319_396_5 * s3,
        -0.004_196_086_3 * l3 - 0.703_418_614_7 * m3 + 1.707_614_701_0 * s3,
    ]
}

impl Color {
    /// This color in OKLab (Björn Ottosson's perceptual space) as `[L, a, b]`: lightness from
    /// 0 (black) to 1 (white), then the green-red and blue-yellow axes. Equal steps look equal,
    /// which is what blending two colors or deriving a lighter one needs. Alpha is not part of it.
    #[must_use]
    pub fn to_oklab(self) -> [f64; 3] {
        let (r, g, b) = (
            srgb_to_linear(self.r),
            srgb_to_linear(self.g),
            srgb_to_linear(self.b),
        );
        let l = (0.412_221_470_8 * r + 0.536_332_536_3 * g + 0.051_445_992_9 * b).cbrt();
        let m = (0.211_903_498_2 * r + 0.680_699_545_1 * g + 0.107_396_956_6 * b).cbrt();
        let s = (0.088_302_461_9 * r + 0.281_718_837_6 * g + 0.629_978_700_5 * b).cbrt();
        [
            0.210_454_255_3 * l + 0.793_617_785_0 * m - 0.004_072_046_8 * s,
            1.977_998_495_1 * l - 2.428_592_205_0 * m + 0.450_593_709_9 * s,
            0.025_904_037_1 * l + 0.782_771_766_2 * m - 0.808_675_766_0 * s,
        ]
    }

    /// The sRGB color of an OKLab `[L, a, b]`, each channel clamped into range, at `alpha`.
    #[must_use]
    pub fn from_oklab(lab: [f64; 3], alpha: f64) -> Color {
        let [r, g, b] = oklab_to_linear(lab);
        let ch = |v: f64| linear_to_srgb(v.max(0.0)).clamp(0.0, 1.0);
        Color::rgba(ch(r), ch(g), ch(b), alpha.clamp(0.0, 1.0))
    }

    /// This color as OKLCH `(lightness, chroma, hue in degrees)`: OKLab in polar form, where
    /// lightness and colorfulness change without the hue moving.
    #[must_use]
    pub fn to_oklch(self) -> (f64, f64, f64) {
        let [l, a, b] = self.to_oklab();
        (l, a.hypot(b), b.atan2(a).to_degrees().rem_euclid(360.0))
    }

    /// The opaque sRGB color at OKLCH `lightness` (0 to 1) and `hue` (degrees), as colorful as
    /// `chroma` asks for and sRGB can show: where the request is out of gamut the chroma is
    /// reduced until it fits, so the lightness and the hue are the ones asked for.
    #[must_use]
    pub fn oklch(lightness: f64, chroma: f64, hue: f64) -> Color {
        let l = lightness.clamp(0.0, 1.0);
        let (sin, cos) = hue.to_radians().sin_cos();
        let lab = |c: f64| [l, c * cos, c * sin];
        let fits = |c: f64| {
            oklab_to_linear(lab(c))
                .iter()
                .all(|v| (-1e-4..=1.0 + 1e-4).contains(v))
        };
        let wanted = chroma.max(0.0);
        if fits(wanted) {
            return Color::from_oklab(lab(wanted), 1.0);
        }
        // Zero chroma is a gray, which always fits; halve toward the largest chroma that does.
        let (mut low, mut high) = (0.0, wanted);
        for _ in 0..24 {
            let mid = f64::midpoint(low, high);
            if fits(mid) {
                low = mid;
            } else {
                high = mid;
            }
        }
        Color::from_oklab(lab(low), 1.0)
    }

    /// WCAG relative luminance: 0 for black, 1 for white, alpha ignored.
    #[must_use]
    pub fn luminance(self) -> f64 {
        let lin = |c: f64| srgb_to_linear(c.clamp(0.0, 1.0));
        0.2126 * lin(self.r) + 0.7152 * lin(self.g) + 0.0722 * lin(self.b)
    }

    /// The WCAG contrast ratio between this color and `other`, from 1 (the same luminance) to
    /// 21 (black on white). Text wants 4.5 against its ground; a control's outline wants 3.
    #[must_use]
    pub fn contrast(self, other: Color) -> f64 {
        let (a, b) = (self.luminance(), other.luminance());
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    /// This color where it already reads on `ground` (WCAG AA, 4.5:1), and otherwise the same
    /// hue and chroma moved away from the ground's lightness until it does: lighter on a dark
    /// ground, darker on a light one. What a tint needs before it colors a link or a glyph.
    #[must_use]
    pub fn legible_on(self, ground: Color) -> Color {
        const LEGIBLE: f64 = 4.5;
        let step = if ground.luminance() < 0.18 {
            0.01
        } else {
            -0.01
        };
        let (mut lightness, chroma, hue) = self.to_oklch();
        let mut color = self;
        while color.contrast(ground) < LEGIBLE && (0.0..=1.0).contains(&lightness) {
            lightness += step;
            color = Color::oklch(lightness, chroma, hue).with_alpha(self.a);
        }
        color
    }

    /// The color for text and glyphs drawn on this one as a fill: whichever of black or white
    /// contrasts better, by WCAG's ratio.
    ///
    /// Comparing the two ratios rather than thresholding the luminance is the difference
    /// between right and nearly right. A mid amber (`#F0A64C`) has a relative luminance of
    /// 0.44; under a "brighter than half" test it reads as dark and takes white text, at a
    /// hopeless 2.2:1. Its contrast against black is 9.7:1. The two ratios cross at a
    /// luminance of 0.179, not 0.5.
    #[must_use]
    pub fn on_fill(self) -> Color {
        if self.contrast(Color::BLACK) >= self.contrast(Color::WHITE) {
            Color::BLACK
        } else {
            Color::WHITE
        }
    }
}

/// The app's tint: the one color that marks what is selected, prominent or active, in each
/// appearance. An app declares it once, as `Day.toml [app] tint`, and every toolkit applies it
/// through its own theme (docs/color.md "The app tint"); [`SystemColor::Accent`] then answers
/// with it.
///
/// [`SystemColor::Accent`]: https://docs.rs/day-spec/latest/day_spec/ink/enum.SystemColor.html
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tint {
    /// The tint on a light ground.
    pub light: Color,
    /// The tint on a dark ground.
    pub dark: Color,
}

impl Tint {
    /// The dark ground a derived dark-appearance tint is measured against: close to every
    /// platform's own dark window color.
    pub const DARK_GROUND: Color = Color::hex(0x1C_1C_1E);

    /// One color for both appearances. The light appearance uses it as given. The dark one
    /// uses it too where it is legible on a dark ground, which the platforms' own mid-tone
    /// accents (`#0A84FF`, `#3584E4`) are; a deeper color keeps its hue and chroma and is
    /// lightened until it is ([`Color::legible_on`]).
    #[must_use]
    pub fn new(color: Color) -> Tint {
        let color = color.with_alpha(1.0);
        Tint {
            light: color,
            dark: color.legible_on(Self::DARK_GROUND),
        }
    }

    /// A color chosen for each appearance, used exactly as given. A tint is opaque: alpha is
    /// dropped.
    #[must_use]
    pub fn pair(light: Color, dark: Color) -> Tint {
        Tint {
            light: light.with_alpha(1.0),
            dark: dark.with_alpha(1.0),
        }
    }

    /// The tint for one appearance.
    #[must_use]
    pub fn of(&self, dark: bool) -> Color {
        if dark { self.dark } else { self.light }
    }

    /// Read the form [`Display`](std::fmt::Display) writes: `#rrggbb/#rrggbb`, light then dark.
    /// A single `#rrggbb` is [`Tint::new`] of that color. `None` for anything else.
    #[must_use]
    pub fn parse(s: &str) -> Option<Tint> {
        let hex = |part: &str| {
            let part = part.trim();
            // A tint is written as hex only, so a stray component list is not mistaken for one.
            part.starts_with('#').then(|| Color::parse(part))?
        };
        match s.split_once('/') {
            Some((light, dark)) => Some(Tint::pair(hex(light)?, hex(dark)?)),
            None => hex(s).map(Tint::new),
        }
    }
}

/// `#rrggbb/#rrggbb`, light then dark: the form the `DAY_APP_TINT` build variable carries and
/// [`Tint::parse`] reads back.
impl std::fmt::Display for Tint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{}/{}",
            self.light.to_hex_string(),
            self.dark.to_hex_string()
        )
    }
}

/// The lossless interchange form: four space-separated components, exactly what
/// [`Color::parse`] reads back. This is what crosses a JNI / C-ABI / JS boundary when a native
/// color picker reports a pick, so the float precision `NSColor` and `GdkRGBA` really carry is
/// not rounded to 8 bits on the way. For the form a person reads (and types into a dayscript
/// step) use [`Color::to_hex_string`].
impl std::fmt::Display for Color {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {} {} {}", self.r, self.g, self.b, self.a)
    }
}

/// HSL hue channel → RGB component (helper for [`Color::hsla`]).
fn hue2rgb(p: f64, q: f64, t: f64) -> f64 {
    let t = t.rem_euclid(1.0);
    if t < 1.0 / 6.0 {
        p + (q - p) * 6.0 * t
    } else if t < 1.0 / 2.0 {
        q
    } else if t < 2.0 / 3.0 {
        p + (q - p) * (2.0 / 3.0 - t) * 6.0
    } else {
        p
    }
}

/// An angle: one type for every rotation, arc, sweep and gradient start in Day, so a call site
/// says its unit (`Angle::deg(90.0)`, `Angle::rad(PI / 2.0)`) and no parameter can be read in
/// the wrong one. Nothing converts into an `Angle` implicitly.
///
/// Day's angles are screen angles: `0` points along +x and positive turns clockwise, because
/// y grows downward. The value is kept in degrees, so `Angle::deg(d).degrees()` returns `d`
/// exactly; [`Angle::radians`] converts.
#[derive(Clone, Copy, Debug, Default, PartialEq, PartialOrd)]
pub struct Angle(f64);

impl Angle {
    /// No rotation.
    pub const ZERO: Angle = Angle(0.0);
    /// A quarter turn, 90 degrees.
    pub const QUARTER: Angle = Angle(90.0);
    /// A half turn, 180 degrees.
    pub const HALF: Angle = Angle(180.0);
    /// A full turn, 360 degrees.
    pub const FULL: Angle = Angle(360.0);

    /// An angle of `degrees` degrees.
    #[inline]
    #[must_use]
    pub const fn deg(degrees: f64) -> Angle {
        Angle(degrees)
    }
    /// An angle of `radians` radians.
    #[inline]
    #[must_use]
    pub const fn rad(radians: f64) -> Angle {
        Angle(radians * (180.0 / std::f64::consts::PI))
    }
    /// An angle of `turns` full turns: `0.25` is a quarter turn.
    #[inline]
    #[must_use]
    pub const fn turns(turns: f64) -> Angle {
        Angle(turns * 360.0)
    }
    /// The angle in degrees.
    #[inline]
    #[must_use]
    pub const fn degrees(self) -> f64 {
        self.0
    }
    /// The angle in radians.
    #[inline]
    #[must_use]
    pub const fn radians(self) -> f64 {
        self.0 * (std::f64::consts::PI / 180.0)
    }
    /// The same direction, normalized to `0..360` degrees.
    #[must_use]
    pub fn normalized(self) -> Angle {
        Angle(self.0.rem_euclid(360.0))
    }
    /// Sine and cosine of the angle.
    #[must_use]
    pub fn sin_cos(self) -> (f64, f64) {
        self.radians().sin_cos()
    }
}

impl std::ops::Add for Angle {
    type Output = Angle;
    fn add(self, rhs: Angle) -> Angle {
        Angle(self.0 + rhs.0)
    }
}
impl std::ops::Sub for Angle {
    type Output = Angle;
    fn sub(self, rhs: Angle) -> Angle {
        Angle(self.0 - rhs.0)
    }
}
impl std::ops::Neg for Angle {
    type Output = Angle;
    fn neg(self) -> Angle {
        Angle(-self.0)
    }
}
impl std::ops::Mul<f64> for Angle {
    type Output = Angle;
    fn mul(self, rhs: f64) -> Angle {
        Angle(self.0 * rhs)
    }
}
impl std::ops::Div<f64> for Angle {
    type Output = Angle;
    fn div(self, rhs: f64) -> Angle {
        Angle(self.0 / rhs)
    }
}
impl std::ops::AddAssign for Angle {
    fn add_assign(&mut self, rhs: Angle) {
        self.0 += rhs.0;
    }
}
impl std::ops::SubAssign for Angle {
    fn sub_assign(&mut self, rhs: Angle) {
        self.0 -= rhs.0;
    }
}

/// The layout proposal: `None` = unconstrained on that axis (§7.2).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Proposal {
    pub width: Option<f64>,
    pub height: Option<f64>,
}

impl Proposal {
    pub const UNCONSTRAINED: Proposal = Proposal {
        width: None,
        height: None,
    };
    #[inline]
    #[must_use]
    pub const fn new(width: Option<f64>, height: Option<f64>) -> Self {
        Proposal { width, height }
    }
    #[inline]
    #[must_use]
    pub const fn exact(size: Size) -> Self {
        Proposal {
            width: Some(size.width),
            height: Some(size.height),
        }
    }
    /// Quantized key for the measurement cache (§7.4): tenth-of-a-point buckets.
    #[must_use]
    pub fn cache_key(&self) -> (u64, u64) {
        #[inline]
        fn q(v: Option<f64>) -> u64 {
            match v {
                None => u64::MAX,
                Some(f) => (f * 10.0).round().max(0.0) as u64,
            }
        }
        (q(self.width), q(self.height))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LayoutDirection {
    #[default]
    Ltr,
    Rtl,
}

/// A cheap per-node visual transform (§8.4 animation): translation, uniform/non-uniform scale, and
/// rotation about a unit anchor (`0.0..1.0` within the node's bounds; default center). Distinct
/// from the layout frame: animating a `Transform` never triggers relayout, so it is the vehicle
/// for movement/scaling animation. Each backend composes it onto the node's laid-out frame via its
/// native transform channel (`CALayer/GskTransform/RenderTransform/NODE_TRANSFORM`/…).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transform {
    pub tx: f64,
    pub ty: f64,
    pub sx: f64,
    pub sy: f64,
    /// Rotation about the anchor, positive clockwise on screen.
    pub rotation: Angle,
    /// Anchor for scale/rotation as a unit fraction of the node's bounds (`0.5,0.5` = center).
    pub anchor_x: f64,
    pub anchor_y: f64,
}

impl Default for Transform {
    fn default() -> Self {
        Transform::IDENTITY
    }
}

impl Transform {
    pub const IDENTITY: Transform = Transform {
        tx: 0.0,
        ty: 0.0,
        sx: 1.0,
        sy: 1.0,
        rotation: Angle::ZERO,
        anchor_x: 0.5,
        anchor_y: 0.5,
    };

    #[inline]
    #[must_use]
    pub const fn translate(tx: f64, ty: f64) -> Transform {
        Transform {
            tx,
            ty,
            ..Transform::IDENTITY
        }
    }
    #[inline]
    #[must_use]
    pub const fn scale(sx: f64, sy: f64) -> Transform {
        Transform {
            sx,
            sy,
            ..Transform::IDENTITY
        }
    }
    #[inline]
    #[must_use]
    pub const fn rotate(angle: Angle) -> Transform {
        Transform {
            rotation: angle,
            ..Transform::IDENTITY
        }
    }
    /// Whether this transform has no visual effect; backends skip applying it.
    #[inline]
    #[must_use]
    pub fn is_identity(&self) -> bool {
        *self == Transform::IDENTITY
    }
}

/// Linear interpolation of animatable values (`t` in `0.0..1.0`). This drives the **canvas /
/// self-driven** animation path (docs/shapes.md §5) and Qt's sampled spring; native-widget
/// animation does not use it; the toolkit interpolates on its own compositor.
pub trait Animatable: Copy {
    #[must_use]
    fn lerp(self, to: Self, t: f64) -> Self;
}

#[inline]
fn flerp(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

impl Animatable for f64 {
    #[inline]
    fn lerp(self, to: f64, t: f64) -> f64 {
        flerp(self, to, t)
    }
}
impl Animatable for Point {
    #[inline]
    fn lerp(self, to: Point, t: f64) -> Point {
        Point::new(flerp(self.x, to.x, t), flerp(self.y, to.y, t))
    }
}
impl Animatable for Size {
    #[inline]
    fn lerp(self, to: Size, t: f64) -> Size {
        Size::new(
            flerp(self.width, to.width, t),
            flerp(self.height, to.height, t),
        )
    }
}
impl Animatable for Rect {
    #[inline]
    fn lerp(self, to: Rect, t: f64) -> Rect {
        Rect {
            origin: self.origin.lerp(to.origin, t),
            size: self.size.lerp(to.size, t),
        }
    }
}
impl Animatable for Color {
    #[inline]
    fn lerp(self, to: Color, t: f64) -> Color {
        Color::rgba(
            flerp(self.r, to.r, t),
            flerp(self.g, to.g, t),
            flerp(self.b, to.b, t),
            flerp(self.a, to.a, t),
        )
    }
}
impl Animatable for Angle {
    #[inline]
    fn lerp(self, to: Angle, t: f64) -> Angle {
        Angle(flerp(self.0, to.0, t))
    }
}
impl Animatable for Transform {
    #[inline]
    fn lerp(self, to: Transform, t: f64) -> Transform {
        // Anchor snaps to the destination's (it's a coordinate frame, not a visual value).
        Transform {
            tx: flerp(self.tx, to.tx, t),
            ty: flerp(self.ty, to.ty, t),
            sx: flerp(self.sx, to.sx, t),
            sy: flerp(self.sy, to.sy, t),
            rotation: self.rotation.lerp(to.rotation, t),
            anchor_x: to.anchor_x,
            anchor_y: to.anchor_y,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oklab_round_trips_and_orders_lightness() {
        for hex in [0x00_00_00, 0xFF_FF_FF, 0x0A_66_FF, 0xF0_A6_4C, 0x67_50_A4] {
            let c = Color::hex(hex);
            let back = Color::from_oklab(c.to_oklab(), 1.0);
            assert_eq!(back.to_hex_string(), c.to_hex_string());
        }
        assert!(Color::WHITE.to_oklab()[0] > Color::hex(0x80_80_80).to_oklab()[0]);
        let (l, c, _) = Color::WHITE.to_oklch();
        assert!((l - 1.0).abs() < 1e-6 && c < 1e-6);
    }

    #[test]
    fn oklch_keeps_lightness_and_hue_when_chroma_does_not_fit() {
        let (_, chroma, hue) = Color::hex(0x00_7A_FF).to_oklch();
        // A blue this saturated does not exist at near-white lightness.
        let pale = Color::oklch(0.95, chroma, hue);
        let (l, c, h) = pale.to_oklch();
        assert!((l - 0.95).abs() < 0.01, "lightness {l}");
        assert!(c < chroma, "chroma was reduced, got {c}");
        assert!((h - hue).abs() < 2.0, "hue {h} vs {hue}");
        // One that fits comes back as itself.
        let same = Color::oklch(0.6, 0.1, 30.0).to_oklch();
        assert!((same.0 - 0.6).abs() < 1e-3 && (same.1 - 0.1).abs() < 1e-3);
    }

    #[test]
    fn contrast_and_the_color_drawn_on_a_fill() {
        assert!((Color::BLACK.contrast(Color::WHITE) - 21.0).abs() < 1e-9);
        assert!((Color::WHITE.contrast(Color::WHITE) - 1.0).abs() < 1e-9);
        assert_eq!(Color::hex(0x0A_2A_66).on_fill(), Color::WHITE);
        // A mid amber is brighter than it looks to a luminance threshold.
        assert_eq!(Color::hex(0xF0_A6_4C).on_fill(), Color::BLACK);
        assert_eq!(Color::hex(0xFF_D6_0A).on_fill(), Color::BLACK);
    }

    #[test]
    fn tint_from_one_color_lifts_only_a_dark_one() {
        // A mid-tone accent is its own dark variant.
        let blue = Tint::new(Color::hex(0x35_84_E4));
        assert_eq!(blue.light, blue.dark);
        // A deep navy keeps its hue and becomes legible on a dark ground.
        let navy = Tint::new(Color::hex(0x0A_2A_66));
        assert_eq!(navy.light, Color::hex(0x0A_2A_66));
        assert!(navy.dark.contrast(Color::hex(0x1C_1C_1E)) >= 4.5);
        let (hue_light, hue_dark) = (navy.light.to_oklch().2, navy.dark.to_oklch().2);
        assert!((hue_light - hue_dark).abs() < 3.0);
        assert_eq!(navy.of(false), navy.light);
        assert_eq!(navy.of(true), navy.dark);
    }

    #[test]
    fn legible_on_moves_away_from_the_ground_only_when_needed() {
        let yellow = Color::hex(0xFF_D6_0A);
        // Fine on a dark ground, unreadable on white, where it darkens and keeps its hue.
        assert_eq!(yellow.legible_on(Tint::DARK_GROUND), yellow);
        let on_white = yellow.legible_on(Color::WHITE);
        assert!(on_white.contrast(Color::WHITE) >= 4.5);
        assert!((on_white.to_oklch().2 - yellow.to_oklch().2).abs() < 12.0);
        assert_eq!(Color::BLACK.legible_on(Color::WHITE), Color::BLACK);
    }

    #[test]
    fn tint_wire_form_round_trips() {
        let tint = Tint::pair(Color::hex(0x0A_62_D0), Color::hex(0x5A_A9_FF));
        assert_eq!(tint.to_string(), "#0a62d0/#5aa9ff");
        assert_eq!(Tint::parse(&tint.to_string()), Some(tint));
        assert_eq!(
            Tint::parse("#0A84FF"),
            Some(Tint::new(Color::hex(0x0A_84_FF)))
        );
        // Alpha is dropped, and anything that is not hex is refused.
        assert_eq!(
            Tint::parse("#0a62d080/#5aa9ff"),
            Some(Tint::pair(Color::hex(0x0A_62_D0), Color::hex(0x5A_A9_FF)))
        );
        for bad in ["", "blue", "0.1 0.2 0.3", "#12", "#0a62d0/", "#0a62d0/red"] {
            assert_eq!(Tint::parse(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn rect_insets() {
        let r = Rect::new(10.0, 10.0, 100.0, 50.0).inset_by(Insets::symmetric(4.0, 2.0));
        assert_eq!(r, Rect::new(14.0, 12.0, 92.0, 46.0));
    }

    #[test]
    fn hsl_primaries_and_roundtrip() {
        let approx = |a: Color, b: Color| {
            (a.r - b.r).abs() < 1e-6 && (a.g - b.g).abs() < 1e-6 && (a.b - b.b).abs() < 1e-6
        };
        assert!(approx(Color::hsl(0.0, 1.0, 0.5), Color::rgb(1.0, 0.0, 0.0))); // red
        assert!(approx(
            Color::hsl(120.0, 1.0, 0.5),
            Color::rgb(0.0, 1.0, 0.0)
        )); // green
        assert!(approx(
            Color::hsl(240.0, 1.0, 0.5),
            Color::rgb(0.0, 0.0, 1.0)
        )); // blue
        assert!(approx(Color::hsl(0.0, 0.0, 0.5), Color::rgb(0.5, 0.5, 0.5))); // gray
        assert!(approx(Color::hsv(0.0, 1.0, 1.0), Color::rgb(1.0, 0.0, 0.0))); // hsv red
        // Hue wraps, and to_hsl inverts hsl.
        let (h, s, l) = Color::hsl(370.0, 0.6, 0.4).to_hsl();
        assert!((h - 10.0).abs() < 1e-3 && (s - 0.6).abs() < 1e-3 && (l - 0.4).abs() < 1e-3);
        // Shortest-arc hue lerp red→(hue 300, magenta) goes the short way (down through 330), not
        // through green; midpoint hue ≈ 330.
        let mid = Color::hsl(0.0, 1.0, 0.5).lerp_hsl(Color::hsl(300.0, 1.0, 0.5), 0.5);
        assert!((mid.to_hsl().0 - 330.0).abs() < 1.0);
    }

    #[test]
    fn hsv_roundtrip_and_gray_hue() {
        let c = Color::rgb(0.2, 0.7, 0.45);
        let (h, s, v) = c.to_hsv();
        let back = Color::hsv(h, s, v);
        assert!((back.r - c.r).abs() < 1e-6 && (back.g - c.g).abs() < 1e-6);
        assert!((back.b - c.b).abs() < 1e-6);
        // A gray has no hue to report; saturation 0 is what the sliders need to show.
        assert_eq!(Color::rgb(0.4, 0.4, 0.4).to_hsv(), (0.0, 0.0, 0.4));
    }

    #[test]
    fn color_hex_and_component_parsing() {
        // Every hex width, with and without the `#`.
        let coral = Color::hex(0x00E8_6A3C);
        for s in ["#e86a3c", "E86A3C", "#e86a3cff"] {
            let p = Color::parse(s).unwrap();
            assert!((p.r - coral.r).abs() < 1e-9, "{s}");
            assert!(
                (p.g - coral.g).abs() < 1e-9 && (p.b - coral.b).abs() < 1e-9,
                "{s}"
            );
            assert_eq!(p.a, 1.0, "{s}");
        }
        assert_eq!(Color::parse("#f00").unwrap(), Color::rgb(1.0, 0.0, 0.0));
        assert_eq!(
            Color::parse("#0000").unwrap(),
            Color::rgba(0.0, 0.0, 0.0, 0.0)
        );
        assert_eq!(Color::parse("#00000080").unwrap().a, 128.0 / 255.0);
        // The lossless component form, what a native pick crosses a boundary as.
        assert_eq!(Color::parse("1 0 0").unwrap(), Color::rgb(1.0, 0.0, 0.0));
        let c = Color::rgba(0.937_254_901, 0.4, 0.298, 0.6);
        assert_eq!(
            Color::parse(&c.to_string()).unwrap(),
            c,
            "Display round-trips"
        );
        // 8-bit round trip through the human form.
        assert_eq!(Color::parse(&coral.to_hex_string()).unwrap(), coral);
        assert_eq!(
            Color::rgba(0.0, 0.0, 0.0, 0.5).to_hex_string(),
            "#00000080",
            "alpha appears only when it is not opaque"
        );
        for bad in ["", "#12345", "not-a-color", "1 0", "1 0 0 0 0", "#gg0000"] {
            assert!(Color::parse(bad).is_none(), "{bad:?} rejected");
        }
    }

    #[test]
    fn angle_units_round_trip() {
        assert_eq!(Angle::deg(90.0).degrees(), 90.0);
        assert!((Angle::deg(90.0).radians() - std::f64::consts::FRAC_PI_2).abs() < 1e-12);
        assert!((Angle::rad(std::f64::consts::PI).degrees() - 180.0).abs() < 1e-12);
        assert_eq!(Angle::turns(0.25), Angle::QUARTER);
        assert_eq!(Angle::deg(30.0) + Angle::deg(60.0), Angle::QUARTER);
        assert_eq!(Angle::deg(-90.0).normalized(), Angle::deg(270.0));
        assert_eq!(
            (Angle::deg(10.0) * 3.0 - Angle::deg(30.0)) / 2.0,
            Angle::ZERO
        );
        let p = Affine::rotate(Angle::QUARTER).apply(Point::new(1.0, 0.0));
        assert!(
            p.x.abs() < 1e-12 && (p.y - 1.0).abs() < 1e-12,
            "clockwise on screen"
        );
    }

    #[test]
    fn proposal_cache_key_quantizes() {
        assert_eq!(
            Proposal::new(Some(100.02), None).cache_key(),
            Proposal::new(Some(100.04), None).cache_key()
        );
        assert_ne!(
            Proposal::new(Some(100.0), None).cache_key(),
            Proposal::UNCONSTRAINED.cache_key()
        );
    }
}
