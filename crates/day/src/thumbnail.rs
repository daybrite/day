// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

use crate::{Bitmap, ImageError};
use std::sync::Arc;

/// Produce aspect-fit encoded bytes on a blocking worker, applying orientation.
/// Uses ImageIO on Apple and `ImageDecoder` on Android 28+. The limit is in pixels.
/// No photo library or permission is involved.
///
/// # Errors
/// Returns an error on invalid input, an unavailable decoder or an unsupported host.
pub fn subsample_image(bytes: &[u8], max_side: u32) -> Result<Vec<u8>, ImageError> {
    if bytes.is_empty() || !(1..=16384).contains(&max_side) {
        return Err(ImageError::Decode);
    }
    native(bytes, max_side)
}

#[cfg(target_vendor = "apple")]
fn native(bytes: &[u8], side: u32) -> Result<Vec<u8>, ImageError> {
    unsafe extern "C" {
        fn day_subsample_image(
            bytes: *const u8,
            len: usize,
            side: i32,
            out: *mut std::ffi::c_void,
            cb: extern "C" fn(*mut std::ffi::c_void, *const u8, usize),
        );
    }
    extern "C" fn copy(out: *mut std::ffi::c_void, ptr: *const u8, len: usize) {
        // SAFETY: ImageIO owns the data for this synchronous callback. The
        // caller lends its exclusive vector until day_subsample_image returns.
        unsafe {
            (*out.cast::<Vec<u8>>()).extend_from_slice(std::slice::from_raw_parts(ptr, len));
        }
    }
    let mut out = Vec::<u8>::new();
    // SAFETY: lengths match both buffers and the helper retains neither.
    unsafe {
        day_subsample_image(
            bytes.as_ptr(),
            bytes.len(),
            side.cast_signed(),
            (&raw mut out).cast(),
            copy,
        );
    }
    if out.is_empty() {
        Err(ImageError::Decode)
    } else {
        Ok(out)
    }
}

#[cfg(all(target_os = "android", feature = "material"))]
fn native(bytes: &[u8], side: u32) -> Result<Vec<u8>, ImageError> {
    if day_platform_android::sdk_int() < 28 {
        return Err(ImageError::Unsupported);
    }
    day_platform_android::java(|env| {
        let input = env.byte_array_from_slice(bytes)?;
        let output = day_platform_android::DayRuntime::downsample(env, &input, side.cast_signed())?;
        env.convert_byte_array(&output)
    })
    .filter(|v| !v.is_empty())
    .ok_or(ImageError::Decode)
}

#[cfg(not(any(
    target_vendor = "apple",
    all(target_os = "android", feature = "material")
)))]
fn native(_bytes: &[u8], _side: u32) -> Result<Vec<u8>, ImageError> {
    Err(ImageError::Unsupported)
}

/// Decode into a bitmap bounded by the requested longest edge. On hosts
/// without native subsampling, scale with a canvas export after decoding.
///
/// # Errors
/// Fails if decoding or the required offscreen export is unsupported.
pub async fn decode_image_sized(bytes: Arc<Vec<u8>>, max_side: u32) -> Result<Bitmap, ImageError> {
    let input = bytes.clone();
    match crate::spawn_blocking(move || subsample_image(&input, max_side))
        .await
        .map_err(|_| ImageError::Decode)?
    {
        Ok(small) => crate::decode_image(Arc::new(small)).await,
        Err(ImageError::Unsupported) => {
            let full = crate::decode_image(bytes).await?;
            let pixels = full.info().pixels;
            let scale = f64::from(max_side) / pixels.width.max(pixels.height);
            if scale >= 1. {
                return Ok(full);
            }
            let size = day_spec::Size::new(
                (pixels.width * scale).round().max(1.),
                (pixels.height * scale).round().max(1.),
            );
            crate::Drawing::record(size, |d, s| d.image(&full, day_spec::Rect::from_size(s)))
                .to_bitmap(1.)
                .await
                .map_err(|_| ImageError::Unsupported)
        }
        Err(e) => Err(e),
    }
}
