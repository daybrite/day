---
title: "Images"
description: "Raster images from bytes: decoding a PNG or JPEG the app already holds into the platform's own image type, drawing it, reading what it is, and writing it back out."
---

<!-- Copyright © The Daybrite Project
     SPDX-License-Identifier: CC-BY-SA-4.0 -->

# Images

Images show visual content such as photographs, previews, and illustrations. An app may display a
bundled image or load one from a file, a download, or content supplied by the person using it.

[`ImageSource`] is what the [`image`](https://docs.rs/day-pieces/latest/day_pieces/fn.image.html) piece takes:

```rust
image(res::images::logo)        // Named  — the staged asset, resolved per backend
image(bytes)                    // Bytes  — an encoded PNG/JPEG the app holds
image(&bitmap)                  // Decoded — a handle from `day::decode_image`
```

`Named` uses [bundled resources](resources.md). The following sections cover encoded bytes
and decoded bitmaps.

## Decoding

```rust
day::task(async move {
    match day::decode_image(bytes).await {
        Ok(bitmap) => shown.set(Some(bitmap)),
        Err(e) => log::warn!("not an image: {e}"),
    }
});
```

For previews, [`decode_image_sized`](https://docs.rs/day-app/latest/day/fn.decode_image_sized.html)
limits the longest edge in pixels. It preserves aspect ratio. Apple platforms use
ImageIO and Android Material uses ImageDecoder from API 28. Other hosts can
decode the full image and then scale through an offscreen drawing, so their peak
memory can still depend on the original size. To request the native encoded
preview directly on a blocking worker, use
[`subsample_image`](https://docs.rs/day-app/latest/day/fn.subsample_image.html).
This reports unsupported hosts and needs no photo library access.

[`decode_image`](https://docs.rs/day-app/latest/day/fn.decode_image.html) takes an `Arc<Vec<u8>>` and answers a `Bitmap`. It is **asynchronous** because one
toolkit genuinely is: a browser decodes through `createImageBitmap`, which resolves on a later
turn. Every other toolkit answers inline, and the future completes without ever yielding.

`Bitmap` is a **handle, not the pixels**. The decoded image lives in the toolkit — an [`NSImage`](https://developer.apple.com/documentation/appkit/nsimage), a
[`GdkTexture`](https://docs.gtk.org/gdk4/class.Texture.html), a [`QImage`](https://doc.qt.io/qt-6/qimage.html), an [`android.graphics.Bitmap`](https://developer.android.com/reference/android/graphics/Bitmap) — and the handle releases it when the last
clone drops. Cloning is cheap; copy it into as many pieces as you like.

```rust
let info = bitmap.info();       // pixel size, scale, format, alpha
bitmap.id()                     // what `ImageSource::Decoded` carries
```

Two failures are worth telling apart, and the error says which: `ImageError::Unsupported` means the
toolkit has no byte decoder at all (probe [`Cap::ImageDecode`] first), while `ImageError::Decode`
means it has one and these bytes are not an image it reads.

## Drawing on a canvas

```rust
let photo = day::decode_image(bytes).await?;          // once
canvas(move |d, size| d.image(&photo, Rect::from_size(size)))
```

[`Draw::image`](https://docs.rs/day-pieces/latest/day_pieces/struct.Draw.html#method.image) takes the **handle**, never bytes. A canvas re-records on every tracked read, so a
buffer in the op would hand the toolkit a megabyte to compare — and re-decode — on every frame. The
app decodes once and draws a number. [`Draw::image_with_opacity`](https://docs.rs/day-pieces/latest/day_pieces/struct.Draw.html#method.image_with_opacity) multiplies the image's own alpha.
Images follow the canvas's top-left origin and current affine transform, including rotation and
zoom. AppKit respects its flipped canvas context, keeping image rows upright.

[`Draw::image_region`](https://docs.rs/day-pieces/latest/day_pieces/struct.Draw.html#method.image_region) draws one region of the bitmap, a sprite sheet's cell, scaled into the rect the
same way:

```rust
let sheet = day::decode_image(sprites).await?;        // one decode for every icon
canvas(move |d, _| d.image_region(&sheet, Rect::new(64.0, 0.0, 32.0, 32.0), Rect::new(10.0, 10.0, 16.0, 16.0)))
```

The region is in the bitmap's own **pixels**, not points: a sheet lays its cells out in pixels, and
[`info().scale`](https://docs.rs/day-core/latest/day_core/image/struct.Bitmap.html#method.info) says how many of them make a point. A region reaching outside the bitmap is
clamped, never an error: the part inside draws where the mapping into the rect puts it, and an
empty intersection draws nothing. [`Draw::image_region_with_opacity`](https://docs.rs/day-pieces/latest/day_pieces/struct.Draw.html#method.image_region_with_opacity) adds the alpha multiplier.

### Tiling

[`Draw::image_tiled`](https://docs.rs/day-pieces/latest/day_pieces/struct.Draw.html#method.image_tiled) covers a
rectangle with copies of a bitmap: a paper texture, a checkerboard behind a transparent picture, a
map's hatching.

```rust
canvas(move |d, size| d.image_tiled(&linen, Rect::from_size(size), Size::new(32.0, 32.0)))
```

The last argument is the size of one copy in points. The first copy sits at the rectangle's top left
corner, and copies at the far edges are cut off. One operation covers the area however many copies
it takes.

A released bitmap draws nothing rather than a placeholder: a handle can be dropped between the
record and the replay, and a frame that flashes a grey box is worse than one that omits the image.

## Reading what it is

[`Bitmap::info()`](https://docs.rs/day-core/latest/day_core/image/struct.Bitmap.html#method.info) answers from the decode, synchronously:

| field | meaning |
| --- | --- |
| `pixels` | the real pixel size — not points. A 144-DPI photo reports its pixels, not its print size |
| `scale` | pixels per point. Always `1.0` for decoded bytes; a staged `@2x` asset is the other path |
| `format` | the container the bytes came in, by magic number |
| `has_alpha` | whether the image carries an alpha channel |

[`Bitmap::properties()`](https://docs.rs/day-core/latest/day_core/image/struct.Bitmap.html#method.properties) goes further — EXIF orientation, DPI, capture timestamp, and whatever else
the platform's own reader names — but only where [`Cap::ImageProperties`] says so. A toolkit with
no metadata reader answers `None` to the whole call rather than an empty struct, because "this file
records nothing" and "nobody looked" are different answers.

## Writing it back out

```rust
let png = bitmap.encode(EncodeSpec::default()).await?;                 // PNG
let jpeg = bitmap.encode(EncodeSpec {
    format: ImageFormat::Jpeg,
    quality: Some(0.8),
    fit: Some(Size::new(1024.0, 1024.0)),
    ..Default::default()
}).await?;
```

`fit` scales the longest side down first, preserving aspect. A box **larger** than the original is
ignored: upscaling on an export path inflates the bytes without adding detail.

**Ask before you offer.** Every platform here reads more formats than it writes, and the asymmetry
is the platform's own — which is why [`image_encode_formats()`](https://docs.rs/day-core/latest/day_core/image/fn.image_encode_formats.html) exists rather than a constant list:

```rust
if day::image_encode_formats().contains(&ImageFormat::Jpeg) { … }
```

## Rendering a drawing into one

A canvas drawing rendered offscreen is a third source of a `Bitmap`, beside staged assets and
decoded bytes: [`Drawing::record`](https://docs.rs/day-pieces/latest/day_pieces/struct.Drawing.html#method.record)`(size, draw)`[`.to_bitmap`](https://docs.rs/day-pieces/latest/day_pieces/struct.Drawing.html#method.to_bitmap)`(scale)` replays the drawing through the
toolkit's own canvas painter and returns a handle in the same table, so everything on this page
applies to it, encoding included ([canvas](canvas.md#exporting)).

## Toolkit support

Platform guidance: [Apple: images](https://developer.apple.com/design/human-interface-guidelines/images); [Android: drawables](https://developer.android.com/develop/ui/views/graphics/drawables).

Everything above works on every toolkit except where noted.

| Toolkit | Decodes | Writes | Notes |
| --- | --- | --- | --- |
| **[macos-appkit](https://daybrite.dev/docs/reference/platforms/macos-appkit "toolkit:macos-appkit")** | everything ImageIO reads | PNG, JPEG, TIFF, BMP, GIF | The only toolkit that answers [`properties()`](https://docs.rs/day-core/latest/day_core/image/struct.Bitmap.html#method.properties): [`NSBitmapImageRep`](https://developer.apple.com/documentation/appkit/nsbitmapimagerep) carries the container's own metadata dictionary |
| **[ios-uikit](https://daybrite.dev/docs/reference/platforms/ios-uikit "toolkit:ios-uikit")** | everything ImageIO reads | PNG, JPEG | [`UIImage`](https://developer.apple.com/documentation/uikit/uiimage) writes nothing else. `has_alpha` is derived from the container, not measured — asking [UIKit](https://daybrite.dev/docs/reference/platforms/ios-uikit "toolkit:ios-uikit") would mean reaching through [`CGImage`](https://developer.apple.com/documentation/coregraphics/cgimage) for an alpha flag |
| **[macos-gtk](https://daybrite.dev/docs/reference/platforms "toolkit:macos-gtk")**, **[linux-gtk](https://daybrite.dev/docs/reference/platforms/linux-gtk "toolkit:linux-gtk")** | whatever gdk-pixbuf's loaders read | PNG, JPEG, TIFF, BMP | PNG and TIFF come from the texture's own writers; the rest through gdk-pixbuf |
| **[macos-qt](https://daybrite.dev/docs/reference/platforms "toolkit:macos-qt")**, **[linux-qt](https://daybrite.dev/docs/reference/platforms/linux-qt "toolkit:linux-qt")** | whatever [Qt](https://daybrite.dev/docs/reference/platforms/linux-qt "toolkit:linux-qt")'s image plugins read | PNG, JPEG, TIFF, BMP | |
| **[android-material](https://daybrite.dev/docs/reference/platforms/android-material "toolkit:android-material")** | everything `BitmapFactory` reads | PNG, JPEG | The only toolkit that **reads** `has_alpha` rather than inferring it. WebP decodes but is not offered for encode: `WEBP_LOSSY` is API 30 and the scaffold's `minSdk` is 24 |
| **[web-dom](https://daybrite.dev/docs/reference/platforms/web-dom "toolkit:web-dom")** | whatever the engine reads | PNG, JPEG, and WebP where the engine writes it | The one toolkit where decoding **and** encoding are asynchronous. [`image_encode_formats()`](https://docs.rs/day-core/latest/day_core/image/fn.image_encode_formats.html) asks the engine — Chromium writes WebP, WebKit does not — and an encode the engine would quietly turn into PNG is refused instead. `has_alpha` is derived from the container: an `ImageBitmap` exposes no way to ask |
| **[harmony-arkui](https://daybrite.dev/docs/reference/platforms/harmony-arkui "toolkit:harmony-arkui")** | whatever the image framework reads | PNG, JPEG | `EncodeSpec::fit` is ignored: `OH_PixelmapNative_Scale` rescales in place, and fitting would resize the very bitmap every later draw shares |
| **[windows-winui](https://daybrite.dev/docs/reference/platforms/windows-winui "toolkit:windows-winui")** | whatever WIC reads | PNG | Win2D canvas bitmaps and WIC PNG encoding, with transparency and optional fit/downscaling. Image dimensions are read from the container header |
| **mock** | a synthetic answer per format | PNG, JPEG | Deterministic sizes a test can predict, in the spirit of its synthetic text metrics |

`Cap::ImageProperties` is Native on [macos-appkit](https://daybrite.dev/docs/reference/platforms/macos-appkit "toolkit:macos-appkit") alone. Everywhere else [`properties()`](https://docs.rs/day-core/latest/day_core/image/struct.Bitmap.html#method.properties) answers
`None` — including toolkits whose platform *could* report metadata ([ArkUI](https://daybrite.dev/docs/reference/platforms/harmony-arkui "toolkit:harmony-arkui") exposes
`OH_ImageSourceNative_GetImageProperty`) but where nothing reads it yet.

## Showing one in a piece

An [`image()`](https://docs.rs/day-pieces/latest/day_pieces/fn.image.html) piece takes any of the three sources, and a source **swap repaints the same view**
rather than rebuilding the subtree — so an [`image()`](https://docs.rs/day-pieces/latest/day_pieces/fn.image.html) bound to a signal shows new pixels without
disturbing anything around it:

```rust
let shown: Signal<Option<day::Bitmap>> = Signal::new(None);
image(move || match shown.get() {
    Some(b) => ImageSource::from(b.id()),
    None => ImageSource::Named(String::new()),
})
```

### Size from the parent

Use [`.resizable()`](https://docs.rs/day-pieces/latest/day_pieces/struct.Image.html#method.resizable)
for a banner whose size comes from its container. The image below measures 302 by 180 points
inside a 334-point column with 16 points of padding on each side. The fill mode crops the
bitmap inside those bounds.

```rust
image(res::images::cover)
    .resizable()
    .fill()
    .height(180.)
    .grow(Dimension::Width)
    .padding(Insets::symmetric(16., 0.))
```

An unconstrained axis measures zero. Give the image a height in a vertical scroll view
or a width in a horizontal one. An explicit aspect ratio takes precedence. Omit the
modifier to retain the image's intrinsic size.

### Tinting

Pass an
[app-defined symbol](/docs/reference/vectors#app-defined-symbols) to `image` to draw a system icon.
[`.symbol_font(font)`](https://docs.rs/day-pieces/latest/day_pieces/trait.ImageBuilder.html#tymethod.symbol_font)
matches its size to a semantic text style on iOS. The symbol follows Dynamic Type
alongside the label. Other toolkits keep their default icon size. Explicit point
sizes, custom fonts and ordinary images keep their existing image dimensions.

```rust
image(res::vectors::star_fill.symbol())
    .symbol_font(Font::Body)
    .tint(SystemColor::Favorite)
    .decorative()
```

[`image(source).tint(color)`](https://docs.rs/day-pieces/latest/day_pieces/trait.ImageBuilder.html#tymethod.tint) recolors a raster image to `color`, keeping only its alpha: every
pixel becomes `color` at the opacity the image had there. It is what turns a white-on-clear logo
or a scanned signature into the theme's ink. On a photo with no transparency the result is a
flat block of color.

```rust
image(res::images::logo_mark).tint(SystemColor::Text)
```

The tint applies to every source: a staged name, encoded bytes and a decoded bitmap. For
bundled monochrome glyphs prefer [`vector()`](./vectors.md), whose tint is reactive and whose
art scales.

On Apple and Android the tint is the platform's template rendering. GTK and Qt recolor the
pixels into a new image when the tint or the source changes, the web paints the tint through
a CSS mask, ArkUI recolors a raster through a color filter and composites a color over an
SVG, and WinUI renders a recolored bitmap
(remote images are shown untinted there). GTK and the web ignore the tint's own
alpha.

For asynchronously loaded images in recycled rows, bind the source to a bundled placeholder
until the current item's image is ready; see [list](./list.md#asynchronous-row-images).
UIKit and Android also treat the default source (`ImageSource::Named(String::new())`) as an
explicit clear when patching an existing image view. An unresolved nonempty name or a source
the toolkit cannot decode retains the preceding image, so it is not a loading placeholder.

## Reactive images with placeholders

[`async_image`](https://docs.rs/day-pieces/latest/day_pieces/async_image/fn.async_image.html) accepts a
`Signal<Option<Arc<Vec<u8>>>>`. It uses the core decoder and canvas, with no HTTP dependency.
`None`, a pending decode, and an invalid image show the placeholder. A new source cancels the
previous decode and clears its picture; a disposed scope cancels the task. Completed bitmap
handles remain alive while the drawing uses them.

```rust
let bytes = Signal::new(None);
async_image(bytes).circle().frame(48.0, 48.0)
```

The view grows in both axes. Constrain avatars and thumbnails with [`.frame(width, height)`](https://docs.rs/day-pieces/latest/day_pieces/trait.Decorate.html#method.frame).
Its default scaling is `ContentMode::Fill`; choose `Fit` to preserve the whole picture or
`Stretch` to fill without preserving its proportions. [`.placeholder_color(color)`](https://docs.rs/day-pieces/latest/day_pieces/async_image/trait.AsyncImageBuilder.html#tymethod.placeholder_color) changes
the empty surface. [`.rounded(radius)`](https://docs.rs/day-pieces/latest/day_pieces/async_image/trait.AsyncImageBuilder.html#tymethod.rounded) clips the image and placeholder to a rounded rectangle;
[`.circle()`](https://docs.rs/day-pieces/latest/day_pieces/async_image/trait.AsyncImageBuilder.html#tymethod.circle) uses a centered circle whose diameter is the shorter side, including after resize.

For a URL, enable `day`'s optional `http-image` feature and call
[`day::http_image(url)`](https://docs.rs/day-app/latest/day/fn.http_image.html). The helper uses the
[HTTP service](/docs/reference/http), accepts only successful HTTP responses, and cancels the
request when the owning scope is disposed. Transport failure leaves the placeholder.
This is a convenience for one request, with no shared response cache or retry policy.

The ordinary [`image`](https://docs.rs/day-pieces/latest/day_pieces/fn.image.html) API retains the
previous picture on an invalid replacement. Choose it when that behavior fits the app; use
`async_image` when an explicit loading or empty state is required.

## Lifetime

A `Bitmap` releases its pixels when the last clone drops, through [`Toolkit::release_image`](https://docs.rs/day-spec/latest/day_spec/trait.Toolkit.html#method.release_image). The
release waits for a safe point when it has to: a handle can die inside the tree's own borrow (a
removed node's handler owning the last clone), and the release then runs at the next pump rather
than re-entering the tree.

Who keeps a decode alive:

- [`image(&bitmap)`](https://docs.rs/day-pieces/latest/day_pieces/fn.image.html) — the piece does. It holds a clone for the node's life, so the app may drop
  its own handle the moment the piece is built.
- [`Draw::image(&bitmap, …)`](https://docs.rs/day-pieces/latest/day_pieces/struct.Draw.html#method.image) and a `Signal<ImageSource>` carrying `ImageSource::Decoded(id)` —
  the app does. Both name the handle without owning it; keep the `Bitmap` alive as long as
  anything draws it. On the web the `<img>` behind a released id points at an object URL that no
  longer exists.
- [`bitmap.encode(…)`](https://docs.rs/day-core/latest/day_core/image/struct.Bitmap.html#method.encode) — the future does, for its whole life, so dropping the handle after asking
  for an export is fine.
- A `DecodeFuture` dropped before its answer — nobody, and that is handled: a decode that
  completes with no owner left releases itself rather than leaking.

A handle that outlives its tree releases nothing, because there is no toolkit left to tell. That
only arises when a tree is torn down while bitmaps are still alive — [`uninstall_tree`](https://docs.rs/day-core/latest/day_core/fn.uninstall_tree.html) in tests,
not an app, which exits the process instead.
