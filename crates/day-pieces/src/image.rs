// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

//! The `image` piece: loads a named asset (resolved from the dev asset root, the app bundle, or
//! Android's `AssetManager`) with content-mode and aspect-ratio fitting.

use day_core::*;
use day_spec::kinds;

use crate::Decorated;
use day_spec::props::*;

// ---------------------------------------------------------------------------
// Image (§18.2, MVP): sources resolve via DAY_ASSET_ROOT (desktop dev), the app
// bundle (ios), or AssetManager (android).
// ---------------------------------------------------------------------------

/// An image: a bundled asset resolved by name through the backend's native image pipeline
/// (§18.3), encoded bytes the app already holds, or an image decoded once and shared
/// (docs/images.md). Scales with [`ContentMode::Fit`] by default (never stretches); tune with
/// `.content_mode()` / `.fill()` / `.stretch()`, and optionally constrain the frame with
/// `.aspect_ratio(w/h)`.
#[must_use]
pub struct Image {
    source: crate::Reactive<day_spec::ImageSource>,
    symbol_font: Option<day_spec::Font>,
    content_mode: ContentMode,
    aspect_ratio: Option<f64>,
    resizable: bool,
    decorative: bool,
    template: bool,
    /// The tint the view is REALIZED with (`sidebar_image`'s rows): a patch sent before the node
    /// has a native view is dropped, so a row built in a not-yet-realized cell would otherwise
    /// come up in the template default until its tint next changed.
    tint: Option<crate::Reactive<day_spec::Ink>>,
}

/// Draw an image from any [`ImageSource`](day_spec::ImageSource): a staged asset name, encoded
/// bytes, or a decoded [`Bitmap`](day_core::Bitmap).
///
/// ```ignore
/// image(res::images::cover)                 // a staged asset, as it always was
/// image(png_bytes)                          // Vec<u8> / Arc<Vec<u8>> the app fetched or picked
/// image(&bitmap)                            // one decode, shared by several nodes
/// image(move || shot.get())                 // reactive: swapping the source patches in place
/// ```
///
/// Bytes and decoded sources need [`Cap::ImageDecode`](day_spec::Cap::ImageDecode); a backend
/// without it draws nothing rather than guessing. A name still resolves the way it always has,
/// on every backend.
pub fn image<M>(source: impl IntoImageSource<M>) -> Image {
    Image {
        source: source.into_image_source(),
        content_mode: ContentMode::default(),
        aspect_ratio: None,
        resizable: false,
        decorative: false,
        template: false,
        symbol_font: None,
        tint: None,
    }
}

/// Disjoint-marker conversion into an image source (the same shape as
/// [`IntoText`](crate::IntoText), and for the same coherence reason): a staged name, a byte
/// buffer, a decoded [`Bitmap`](day_core::Bitmap), a `Signal`, or a closure all convert, each
/// under its own marker.
///
/// A blanket `impl<S: Into<ImageSource>>` over the existing
/// [`IntoReactive`](crate::IntoReactive) would be ambiguous for `ImageSource` itself (the
/// static blanket and the converting one would both apply and leave the marker unconstrained),
/// so the conversions are spelled per concrete type instead.
pub trait IntoImageSource<M> {
    fn into_image_source(self) -> crate::Reactive<day_spec::ImageSource>;
}

/// Marker for the by-value conversions (a name, bytes, a bitmap, a source).
pub struct ImageValueMark;
/// Marker for `Signal<ImageSource>`.
pub struct ImageSignalMark;
/// Marker for `Fn() -> ImageSource`.
pub struct ImageFnMark;

macro_rules! image_source_from_value {
    ($($t:ty),* $(,)?) => {
        $(impl IntoImageSource<ImageValueMark> for $t {
            fn into_image_source(self) -> crate::Reactive<day_spec::ImageSource> {
                crate::Reactive::Const(self.into())
            }
        })*
    };
}

image_source_from_value!(
    day_spec::ImageSource,
    day_spec::ImageName,
    day_spec::VectorName,
    day_spec::BitmapId,
    // An owned string is a runtime-computed name (`ImageName::dynamic`'s spelling), never bytes.
    // `&str` is absent so that `image("typo")` still fails to compile.
    String,
    Vec<u8>,
    std::sync::Arc<Vec<u8>>,
);

/// A decoded image draws by id, so several nodes (and the canvas) share one decode.
/// A decoded handle. The piece keeps a clone alive for the node's life: the closure below owns
/// it, the binding owns the closure, and the node's scope owns the binding, so the toolkit's
/// image outlives the view that shows it however the app juggles its own handle. Without this an
/// `image(&bitmap)` would carry only the id, and on the web the `<img>` would point at an object
/// URL that `release_image` had already revoked.
impl IntoImageSource<ImageValueMark> for &day_core::Bitmap {
    fn into_image_source(self) -> crate::Reactive<day_spec::ImageSource> {
        let keep = self.clone();
        crate::Reactive::Dyn(std::rc::Rc::new(move || {
            day_spec::ImageSource::Decoded(keep.id())
        }))
    }
}

impl IntoImageSource<ImageSignalMark> for day_reactive::Signal<day_spec::ImageSource> {
    fn into_image_source(self) -> crate::Reactive<day_spec::ImageSource> {
        crate::Reactive::Dyn(std::rc::Rc::new(move || self.get()))
    }
}

impl<F: Fn() -> day_spec::ImageSource + 'static> IntoImageSource<ImageFnMark> for F {
    fn into_image_source(self) -> crate::Reactive<day_spec::ImageSource> {
        crate::Reactive::Dyn(std::rc::Rc::new(self))
    }
}

#[day_macros::builder(ImageBuilder)]
impl Image {
    /// Match a system symbol to a text style. UIKit follows Dynamic Type for semantic
    /// styles. Toolkits without typographic symbols keep their standard icon size.
    pub fn symbol_font(mut self, font: day_spec::Font) -> Self {
        self.symbol_font = Some(font);
        self
    }

    /// How the image scales within its frame (default [`ContentMode::Fit`]).
    pub fn content_mode(mut self, m: ContentMode) -> Self {
        self.content_mode = m;
        self
    }
    /// Scale to fit entirely inside the frame, preserving aspect ratio (the default).
    pub fn fit(self) -> Self {
        self.content_mode(ContentMode::Fit)
    }
    /// Scale to fill the frame, preserving aspect ratio and cropping the overflow.
    pub fn fill(self) -> Self {
        self.content_mode(ContentMode::Fill)
    }
    /// Stretch to fill the frame exactly, ignoring aspect ratio.
    pub fn stretch(self) -> Self {
        self.content_mode(ContentMode::Stretch)
    }
    /// Let the parent's proposal size the image without consulting the bitmap.
    /// An unbounded axis takes zero space. Supply a height in a vertical scroll
    /// view or a width in a horizontal one. An explicit aspect ratio takes priority.
    pub fn resizable(mut self) -> Self {
        self.resizable = true;
        self
    }
    /// Constrain the view to a `width / height` ratio (e.g. `16.0 / 9.0`).
    pub fn aspect_ratio(mut self, ratio: f64) -> Self {
        if ratio > 0.0 {
            self.aspect_ratio = Some(ratio);
        }
        self
    }
    /// Mark the image decorative (hidden from accessibility).
    pub fn decorative(mut self) -> Self {
        self.decorative = true;
        self
    }
    /// Draw a monochrome glyph as a template (docs/vectors.md "Template"): in the foreground
    /// of the surface it sits on, following the theme, rather than in its authored colors.
    /// What a row icon in a sidebar wants; a photo does not.
    pub fn template(mut self) -> Self {
        self.template = true;
        self
    }
    /// Recolor the image to `color`, keeping only its alpha: every pixel becomes `color` at
    /// the opacity the image had there (docs/images.md "Tinting"). What turns a white-on-clear
    /// logo or a scanned signature into the theme's ink; on a photo with no transparency it is
    /// a flat block of color.
    pub fn tint(mut self, color: impl Into<day_spec::Ink>) -> Self {
        self.tint = Some(crate::Reactive::Const(color.into()));
        self
    }
    pub(crate) fn reactive_tint(mut self, tint: Option<crate::Reactive<day_spec::Ink>>) -> Self {
        self.tint = tint;
        self
    }
    /// The tint to realize with; later changes go through `ImagePatch::Tint` (docs/vectors.md).
    pub(crate) fn initial_tint(mut self, tint: Option<day_spec::Ink>) -> Self {
        self.tint = tint.map(crate::Reactive::Const);
        self
    }
}

struct ProposedImage;

impl Layout for ProposedImage {
    fn measure(&self, _: &mut dyn LayoutOps, _: &[RNode], p: day_spec::Proposal) -> day_spec::Size {
        day_spec::Size::new(p.width.unwrap_or_default(), p.height.unwrap_or_default())
    }
    fn place(&self, _: &mut dyn LayoutOps, _: &[RNode], _: day_spec::Rect) {}
}

impl Piece for Image {
    fn build(self, cx: &mut BuildCx) -> day_core::RNode {
        let source = self.source;
        let seed = source.get_untracked();
        let props = ImageProps {
            source: seed.clone(),
            symbol_font: self.symbol_font,
            decorative: self.decorative,
            content_mode: self.content_mode,
            aspect_ratio: self.aspect_ratio,
            tint: self.tint.as_ref().map(crate::Reactive::get_untracked),
            template: self.template,
        };
        let node = match self.aspect_ratio {
            Some(ratio) => cx.native(
                kinds::IMAGE,
                &props,
                std::rc::Rc::new(AspectRatioLayout {
                    ratio: std::cell::Cell::new(ratio),
                }),
                Flex::default(),
                day_core::Boundary::No,
            ),
            None if self.resizable => cx.native(
                kinds::IMAGE,
                &props,
                std::rc::Rc::new(ProposedImage),
                Flex::default(),
                day_core::Boundary::No,
            ),
            None => cx.leaf(kinds::IMAGE, &props, Flex::default()),
        };
        bind_tint(node, self.tint, props.tint);
        // A constant source reads the same value forever, so this seeds once and never patches;
        // a signal or closure replaces the pixels in the view that is already on screen rather
        // than realizing a second one, which would flash (docs/images.md).
        day_reactive::bind_seeded(
            seed,
            move || source.get(),
            move |s: &day_spec::ImageSource| {
                day_core::with_tree(|t| {
                    t.patch(node, Box::new(ImagePatch::Source(s.clone())), true);
                });
            },
        );
        node
    }
}

// ---------------------------------------------------------------------------
// Vector (docs/vectors.md): a bundled vector glyph from `resource/vectors/`.
// ---------------------------------------------------------------------------

/// A bundled vector glyph, resolved by name through whatever form the backend loads natively
/// (§18.3: a `VectorDrawable` on Android, a catalog entry on Apple, an SVG on the web, a
/// build-rasterized PNG where the toolkit has no vector path). Distinct from [`image()`] on
/// purpose: only a typed [`VectorName`](day_spec::VectorName) is accepted, and the modifiers
/// are the vector-appropriate ones: [`tint`](Vector::tint) recolors a monochrome glyph where
/// the backend can (template rendering on Apple, drawable tint on Android, pixel recolor on
/// GTK; backends without a tint path draw the authored colors).
#[must_use]
pub struct Vector {
    source: crate::Reactive<day_spec::VectorName>,
    tint: Option<crate::Reactive<day_spec::Ink>>,
    weight: VectorWeight,
    decorative: bool,
    template: bool,
}

/// A vector glyph's stroke weight (docs/vectors.md). Template-form sources (SF template SVGs,
/// `.symbolset` bundles) carry true per-weight art; plain SVGs alias every weight to the same
/// glyph, so `.weight(…)` degrades to Regular rather than to a missing asset.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum VectorWeight {
    Light,
    #[default]
    Regular,
    Bold,
}

pub fn vector<M>(name: impl crate::IntoReactive<day_spec::VectorName, M>) -> Vector {
    Vector {
        source: name.into_reactive(),
        tint: None,
        weight: VectorWeight::Regular,
        decorative: false,
        template: false,
    }
}

#[day_macros::builder(VectorBuilder)]
impl Vector {
    /// Recolor the glyph (monochrome art) where the backend supports tinting.
    ///
    /// Takes a plain [`Color`](day_spec::Color) or anything reactive: a signal or closure repaints
    /// the realized glyph through [`ImagePatch::Tint`](day_spec::props::ImagePatch) instead of
    /// rebuilding it, so a glyph that follows the selection or the theme keeps its native view.
    pub fn tint<M>(mut self, color: impl crate::IntoReactive<day_spec::Ink, M>) -> Self {
        self.tint = Some(color.into_reactive());
        self
    }
    /// Select the glyph's weight (template-form sources render true weights; plain SVGs
    /// degrade to Regular; see [`VectorWeight`]).
    pub fn weight(mut self, w: VectorWeight) -> Self {
        self.weight = w;
        self
    }
    /// Mark the glyph decorative (hidden from accessibility).
    pub fn decorative(mut self) -> Self {
        self.decorative = true;
        self
    }
    /// Draw the glyph as a template (docs/vectors.md "Template"): untinted, it takes the
    /// foreground of the surface it sits on and follows the theme, instead of its authored
    /// colors. A `.tint(…)` still wins while it is set.
    pub fn template(mut self) -> Self {
        self.template = true;
        self
    }
}

impl Piece for Vector {
    fn build(self, cx: &mut BuildCx) -> day_core::RNode {
        // Weight variants stage under suffixed resolution names (docs/vectors.md).
        let weight = self.weight;
        let resolved = move |name: day_spec::VectorName| {
            let name = name.as_str();
            day_spec::ImageSource::Named(match weight {
                VectorWeight::Regular => name.to_owned(),
                VectorWeight::Light => format!("{name}__light"),
                VectorWeight::Bold => format!("{name}__bold"),
            })
        };
        let source = self.source;
        let source_seed = resolved(source.get_untracked());
        let tint = self.tint;
        let seed = tint.as_ref().map(super::canvas::Reactive::get_untracked);
        let props = ImageProps {
            source: source_seed.clone(),
            symbol_font: None,
            decorative: self.decorative,
            content_mode: ContentMode::Fit,
            aspect_ratio: None,
            tint: seed,
            template: self.template,
        };
        let node = cx.leaf(kinds::IMAGE, &props, Flex::default());
        // A reactive name swaps the glyph in the view already on screen, keeping its template
        // and tint (a recycled row's icon following its row), as `image` does.
        if let crate::Reactive::Dyn(_) = source {
            day_reactive::bind_seeded(
                source_seed,
                move || resolved(source.get()),
                move |s: &day_spec::ImageSource| {
                    day_core::with_tree(|t| {
                        t.patch(node, Box::new(ImagePatch::Source(s.clone())), true);
                    });
                },
            );
        }
        bind_tint(node, tint, seed);
        node
    }
}

// --- Typed builders, forwarded through `Decorated` (docs/api-style.md) ---

// ---------------------------------------------------------------------------
// Conformance cases (docs/testing.md)
// ---------------------------------------------------------------------------

/// The image piece's `#[day::test]` cases, next to its constructor.
#[cfg(feature = "conformance")]
pub(crate) mod conformance {
    use day_core::conformance::{Case, Drive};
    use day_spec::{Cap, kinds};

    use crate::*;

    /// A 4×2 PNG: the left half red, the right half blue. Encoded once by hand (zlib level 9),
    /// so the case needs no image resource and every toolkit decodes the same bytes.
    pub(crate) const RED_BLUE: [u8; 76] = [
        0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00, 0x02, 0x08, 0x02, 0x00, 0x00, 0x00, 0xf0,
        0xca, 0xea, 0x34, 0x00, 0x00, 0x00, 0x13, 0x49, 0x44, 0x41, 0x54, 0x78, 0xda, 0x63, 0xf8,
        0xcf, 0xc0, 0x00, 0x44, 0x60, 0xe2, 0x3f, 0x03, 0x32, 0x07, 0x00, 0x67, 0xb2, 0x07, 0xf9,
        0xf7, 0x92, 0x56, 0x82, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60,
        0x82,
    ];

    /// Encoded bytes decode natively and draw at the frame Day gives them, each half its color.
    #[day_macros::test(day_core)]
    fn image_bytes() -> Case {
        Case::new()
            .proves(kinds::IMAGE)
            .proves_cap(Cap::ImageDecode)
            .proves_modifier("frame")
            .page(|| {
                image(RED_BLUE.to_vec())
                    .stretch()
                    .id(day_core::id!(image))
                    .frame(120.0, 60.0)
            })
            .shot("default")
            .drive(|d: Drive| async move {
                d.assert_size("image", 120.0, 60.0).await?;
                d.sample_pixel("image", 0.2, 0.5, "#ff0000").await?;
                d.sample_pixel("image", 0.8, 0.5, "#0000ff").await
            })
    }

    /// A tinted raster image draws in the tint, not in its own colors.
    #[day_macros::test(day_core)]
    fn image_tint_recolors_raster() -> Case {
        Case::new()
            .proves(kinds::IMAGE)
            .requires(Cap::ImageDecode)
            .requires(Cap::Snapshot)
            .page(|| {
                image(RED_BLUE.to_vec())
                    .stretch()
                    .tint(day_spec::Color::rgb(0.0, 1.0, 0.0))
                    .id(day_core::id!(image))
                    .frame(120.0, 60.0)
            })
            .drive(|d: Drive| async move {
                d.sample_pixel("image", 0.2, 0.5, "#00ff00").await?;
                d.sample_pixel("image", 0.8, 0.5, "#00ff00").await
            })
    }

    /// Fit keeps the image's 2:1 shape inside a square frame: the middle row still shows both
    /// halves, in order.
    #[day_macros::test(day_core)]
    fn image_fit() -> Case {
        Case::new()
            .proves(kinds::IMAGE)
            .page(|| {
                image(RED_BLUE.to_vec())
                    .fit()
                    .id(day_core::id!(image))
                    .frame(100.0, 100.0)
            })
            .drive(|d: Drive| async move {
                d.assert_size("image", 100.0, 100.0).await?;
                d.sample_pixel("image", 0.25, 0.5, "#ff0000").await?;
                d.sample_pixel("image", 0.75, 0.5, "#0000ff").await
            })
    }

    /// A decorative image is hidden from assistive technology; a described one is announced.
    #[day_macros::test(day_core)]
    fn image_a11y() -> Case {
        Case::new()
            .proves(kinds::IMAGE)
            .page(|| {
                image(RED_BLUE.to_vec())
                    .a11y(|a| a.label("Red and blue"))
                    .id(day_core::id!(image))
                    .frame(40.0, 20.0)
            })
            .drive(|d: Drive| async move { d.a11y_audit(Some("image")).await })
    }
}

fn bind_tint(
    node: RNode,
    tint: Option<crate::Reactive<day_spec::Ink>>,
    seed: Option<day_spec::Ink>,
) {
    // A constant tint reads the same value forever, so this seeds once and never patches; a
    // signal or closure re-runs and repaints the realized glyph.
    if let Some(tint @ crate::Reactive::Dyn(_)) = tint
        && let Some(seed) = seed
    {
        day_reactive::bind_seeded(
            seed,
            move || tint.get(),
            move |c: &day_spec::Ink| {
                day_core::with_tree(|t| {
                    t.patch(
                        node,
                        Box::new(day_spec::props::ImagePatch::Tint(Some(*c))),
                        false,
                    );
                });
            },
        );
    }
}
