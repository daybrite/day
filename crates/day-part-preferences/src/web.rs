// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

//! The browser arm: `localStorage` through the day-toolkit-dom shim's `day_dom_pref_*` imports
//! (`crates/day-cli/resources/web/shim.js`, `day.pref.` key namespace), and the launch variables
//! through its `day_dom_env`. Persistence is an OS concern,
//! and on the web the OS is the browser: values survive reloads and browser restarts, scoped
//! per origin. Using this crate on wasm outside a day-toolkit-dom host page fails at instantiation
//! (the imports are unresolved); the web target is `web-dom` (docs/web.md).

#[link(wasm_import_module = "env")]
unsafe extern "C" {
    fn day_dom_pref_set(k: *const u8, kl: usize, v: *const u8, vl: usize) -> u32;
    /// Returns the value's full byte length (shim writes at most `cap` bytes), -1 if absent.
    fn day_dom_pref_get(k: *const u8, kl: usize, out: *mut u8, cap: usize) -> i32;
    fn day_dom_pref_remove(k: *const u8, kl: usize) -> u32;
    fn day_dom_pref_has(k: *const u8, kl: usize) -> u32;
    /// Writes at most `cap` bytes of the value and returns how many it wrote.
    fn day_dom_env(k: *const u8, kl: usize, out: *mut u8, cap: usize) -> usize;
}

pub fn set(key: &str, value: &str) -> bool {
    // SAFETY: both pointer/length pairs name live UTF-8 strs; the shim copies them during the call.
    unsafe { day_dom_pref_set(key.as_ptr(), key.len(), value.as_ptr(), value.len()) != 0 }
}

pub fn get(key: &str) -> Option<String> {
    let mut buf = vec![0u8; 256];
    loop {
        // SAFETY: `key` is a live str the shim copies; it writes at most `buf.len()` bytes into
        // `buf`, which outlives the synchronous call.
        let n = unsafe { day_dom_pref_get(key.as_ptr(), key.len(), buf.as_mut_ptr(), buf.len()) };
        if n < 0 {
            return None;
        }
        let n = n as usize;
        if n <= buf.len() {
            buf.truncate(n);
            return Some(String::from_utf8_lossy(&buf).into_owned());
        }
        buf = vec![0u8; n]; // larger than the guess: retry with the exact size
    }
}

pub fn remove(key: &str) -> bool {
    // SAFETY: `key` is a live str of `key.len()` bytes; the shim copies it during the call.
    unsafe { day_dom_pref_remove(key.as_ptr(), key.len()) != 0 }
}

pub fn contains(key: &str) -> bool {
    // SAFETY: `key` is a live str of `key.len()` bytes; the shim copies it during the call.
    unsafe { day_dom_pref_has(key.as_ptr(), key.len()) != 0 }
}

/// Whether the page's environment has a value for `key`. A browser has no process environment,
/// so `day launch` puts each variable in the page URL, and the shim answers from there
/// (docs/web.md).
pub fn env_set(key: &str) -> bool {
    let mut first = 0u8;
    // SAFETY: `key` is a live str the shim copies; it writes at most one byte at `first`, which
    // outlives the synchronous call.
    unsafe { day_dom_env(key.as_ptr(), key.len(), &raw mut first, 1) != 0 }
}
