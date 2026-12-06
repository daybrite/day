// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

use super::Signals;

#[cfg(any(target_os = "macos", target_os = "ios"))]
pub(super) fn snapshot() -> Signals {
    use std::ffi::{CStr, c_char, c_void};
    unsafe extern "C" {
        fn day_country_signals(
            context: *mut c_void,
            read: extern "C" fn(*mut c_void, *const c_char),
        );
    }
    extern "C" fn read(context: *mut c_void, text: *const c_char) {
        // SAFETY: The shim calls back synchronously with our exclusive pointer and a live UTF-8 string.
        unsafe {
            *context.cast::<Signals>() = Signals::parse(&CStr::from_ptr(text).to_string_lossy());
        }
    }
    let mut signals = Signals::default();
    // SAFETY: Neither pointer is retained by the shim.
    unsafe {
        day_country_signals((&raw mut signals).cast(), read);
    }
    signals
}

#[cfg(target_os = "android")]
pub(super) fn snapshot() -> Signals {
    Signals::parse(&crate::imp::country_signals())
}

#[cfg(target_arch = "wasm32")]
pub(super) fn snapshot() -> Signals {
    #[link(wasm_import_module = "env")]
    unsafe extern "C" {
        fn day_dom_env(key: *const u8, len: usize, out: *mut u8, capacity: usize) -> usize;
    }
    fn read(key: &str) -> String {
        let mut bytes = [0; 2048];
        // SAFETY: The Day DOM host writes at most the provided capacity and retains no pointers.
        let n = unsafe { day_dom_env(key.as_ptr(), key.len(), bytes.as_mut_ptr(), bytes.len()) };
        String::from_utf8_lossy(&bytes[..n.min(bytes.len())]).into_owned()
    }
    Signals {
        zone: read("tz"),
        locales: read("locales").split(',').map(str::to_owned).collect(),
        ..Signals::default()
    }
}

#[cfg(not(any(
    target_os = "ios",
    target_os = "macos",
    target_os = "android",
    target_arch = "wasm32"
)))]
pub(super) fn snapshot() -> Signals {
    let zone = std::env::var("TZ")
        .ok()
        .or_else(|| {
            let file = std::fs::read_link("/etc/localtime").ok()?;
            Some(file.to_str()?.split_once("zoneinfo/")?.1.to_owned())
        })
        .unwrap_or_default();
    let locales = ["LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .filter_map(|k| std::env::var(k).ok())
        .find(|v| !v.is_empty())
        .map(|v| v.split(['.', '@']).next().unwrap_or_default().to_owned())
        .into_iter()
        .collect();
    Signals {
        zone,
        locales,
        ..Signals::default()
    }
}
