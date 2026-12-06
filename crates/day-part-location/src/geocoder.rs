// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

//! Forward and reverse geocoding using the platform's address service. Queries may go online.

/// One geocoded place. Optional fields depend on the provider and the address.
#[derive(Clone, Debug, PartialEq, serde::Deserialize)]
pub struct Place {
    /// Latitude in degrees north.
    pub latitude: f64,
    /// Longitude in degrees east.
    pub longitude: f64,
    /// Name of the feature or street address.
    pub name: Option<String>,
    /// Provider-formatted postal address.
    pub address: Option<String>,
    /// City or town.
    pub locality: Option<String>,
    /// State, province, or equivalent administrative division.
    pub administrative_area: Option<String>,
    /// Localized country or territory name.
    pub country: Option<String>,
    /// Two-letter country or territory identifier when supplied.
    pub country_code: Option<String>,
}

/// A failed lookup. A successful lookup with no matches returns an empty list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// An empty address or coordinates outside the valid range.
    InvalidInput,
    /// The device has no available geocoder.
    Unavailable,
    /// The service could not complete this lookup (including network or rate limits).
    Service,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::InvalidInput => "invalid geocoding query",
            Self::Unavailable => "geocoding unavailable",
            Self::Service => "geocoding service failed",
        })
    }
}
impl std::error::Error for Error {}

/// Find places matching an address. The one-shot callback may run on any thread.
pub fn forward(address: &str, done: impl FnOnce(Result<Vec<Place>, Error>) + Send + 'static) {
    let address = address.trim();
    if address.is_empty() || address.contains('\0') {
        done(Err(Error::InvalidInput));
        return;
    }
    start(Some(address), 0.0, 0.0, done);
}

/// Look up a supplied coordinate. This does not request access to the device's location.
pub fn reverse(
    latitude: f64,
    longitude: f64,
    done: impl FnOnce(Result<Vec<Place>, Error>) + Send + 'static,
) {
    if !(-90.0..=90.0).contains(&latitude) || !(-180.0..=180.0).contains(&longitude) {
        done(Err(Error::InvalidInput));
        return;
    }
    start(None, latitude, longitude, done);
}

#[cfg(any(target_os = "android", target_os = "ios", target_os = "macos"))]
use native::start;
#[cfg(not(any(target_os = "android", target_os = "ios", target_os = "macos")))]
fn start(_: Option<&str>, _: f64, _: f64, done: impl FnOnce(Result<Vec<Place>, Error>)) {
    done(Err(Error::Unavailable));
}

#[cfg(any(target_os = "android", target_os = "ios", target_os = "macos"))]
pub(crate) mod native {
    use super::{Error, Place};
    use std::collections::HashMap;
    use std::sync::{
        LazyLock, Mutex,
        atomic::{AtomicI64, Ordering},
    };
    type Callback = Box<dyn FnOnce(Result<Vec<Place>, Error>) + Send>;
    static PENDING: LazyLock<Mutex<HashMap<i64, Callback>>> = LazyLock::new(Mutex::default);
    pub(super) fn start(
        address: Option<&str>,
        lat: f64,
        lon: f64,
        done: impl FnOnce(Result<Vec<Place>, Error>) + Send + 'static,
    ) {
        static NEXT: AtomicI64 = AtomicI64::new(1);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        crate::lock(&PENDING).insert(id, Box::new(done));
        #[cfg(target_os = "android")]
        crate::imp::geocode(id, address, lat, lon);
        #[cfg(any(target_os = "ios", target_os = "macos"))]
        apple(id, address, lat, lon);
    }
    pub(crate) fn finish(id: i64, status: i32, json: &str) {
        let done = crate::lock(&PENDING).remove(&id);
        if let Some(done) = done {
            done(match status {
                0 => serde_json::from_str(json).map_err(|_| Error::Service),
                1 => Err(Error::Unavailable),
                _ => Err(Error::Service),
            });
        }
    }
    #[cfg(any(target_os = "ios", target_os = "macos"))]
    fn apple(id: i64, address: Option<&str>, lat: f64, lon: f64) {
        use std::ffi::{CStr, CString, c_char};
        unsafe extern "C" {
            fn day_geocode(
                id: i64,
                address: *const c_char,
                lat: f64,
                lon: f64,
                done: extern "C" fn(i64, i32, *const c_char),
            );
        }
        extern "C" fn done(id: i64, status: i32, json: *const c_char) {
            // SAFETY: The native callback supplies a non-null UTF-8 buffer for this call.
            finish(
                id,
                status,
                unsafe { CStr::from_ptr(json) }.to_str().unwrap_or_default(),
            );
        }
        let address = address.map(|a| CString::new(a).expect("validated address"));
        // SAFETY: The shim copies the optional string before returning and retains only the callback and ID.
        unsafe {
            day_geocode(
                id,
                address.as_ref().map_or(std::ptr::null(), |s| s.as_ptr()),
                lat,
                lon,
                done,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_input_completes_without_contacting_a_provider() {
        for address in ["  ", "bad\0address"] {
            forward(address, |result| {
                assert_eq!(result, Err(Error::InvalidInput));
            });
        }
        for (lat, lon) in [(f64::NAN, 0.0), (90.1, 0.0), (0.0, -181.0)] {
            reverse(lat, lon, |result| {
                assert_eq!(result, Err(Error::InvalidInput));
            });
        }
    }

    #[test]
    fn sparse_native_place_retains_missing_address_fields() {
        // Synthetic native response, deliberately missing all optional address fields.
        let places: Vec<Place> =
            serde_json::from_str(r#"[{"latitude":1.5,"longitude":2.0}]"#).unwrap();
        assert_eq!(places[0].address, None);
        assert_eq!(places[0].country_code, None);
    }
}
