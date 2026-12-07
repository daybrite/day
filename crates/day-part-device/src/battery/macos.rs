// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

// macOS: IOKit's IOPowerSources API. IOPSCopyPowerSourcesInfo() returns an opaque blob;
// IOPSCopyPowerSourcesList(blob) is an array of power sources; IOPSGetPowerSourceDescription(blob, ps)
// is a CFDictionary with the keys we read ("Current Capacity", "Max Capacity", "Is Charging",
// "Power Source State"). The six CoreFoundation calls that read it are declared here; both
// frameworks are linked below.

use super::{BatteryState, BatteryStatus};
use objc2_foundation::NSString;
use std::os::raw::{c_char, c_void};

/// Any CoreFoundation object. The array, dictionary, number and string references below are
/// the same pointer, named for what the API documents at that position.
type CFTypeRef = *const c_void;
type CFArrayRef = *const c_void;
type CFDictionaryRef = *const c_void;
type CFNumberRef = *const c_void;
type CFStringRef = *const c_void;
/// `CFIndex`: a signed word.
type CFIndex = isize;

/// `kCFNumberSInt64Type`.
const NUMBER_SINT64: CFIndex = 4;
/// `kCFStringEncodingUTF8`.
const ENCODING_UTF8: u32 = 0x0800_0100;

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(object: CFTypeRef);
    fn CFArrayGetCount(array: CFArrayRef) -> CFIndex;
    fn CFArrayGetValueAtIndex(array: CFArrayRef, index: CFIndex) -> CFTypeRef;
    fn CFDictionaryGetValueIfPresent(
        dict: CFDictionaryRef,
        key: CFTypeRef,
        value: *mut CFTypeRef,
    ) -> u8;
    fn CFNumberGetValue(number: CFNumberRef, kind: CFIndex, out: *mut c_void) -> u8;
    fn CFStringGetCString(
        string: CFStringRef,
        buffer: *mut c_char,
        size: CFIndex,
        encoding: u32,
    ) -> u8;
}

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOPSCopyPowerSourcesInfo() -> CFTypeRef;
    fn IOPSCopyPowerSourcesList(blob: CFTypeRef) -> CFArrayRef;
    fn IOPSGetPowerSourceDescription(blob: CFTypeRef, ps: CFTypeRef) -> CFDictionaryRef;
}

/// Look up `key` in `dict`, returning the borrowed value (Get-rule) if present.
unsafe fn value(dict: CFDictionaryRef, key: &str) -> Option<CFTypeRef> {
    // An NSString is a CFString (toll-free bridged), and this one is released when `k` drops.
    let k = NSString::from_str(key);
    let mut out: CFTypeRef = std::ptr::null();
    // SAFETY: the caller passes a live dictionary; `k` lives for the call and `out` is a local.
    let present = unsafe {
        CFDictionaryGetValueIfPresent(dict, (&raw const *k).cast::<c_void>(), &raw mut out)
    };
    (present != 0 && !out.is_null()).then_some(out)
}

unsafe fn i64_value(dict: CFDictionaryRef, key: &str) -> Option<i64> {
    // SAFETY: the caller passes a live dictionary.
    let v = unsafe { value(dict, key)? };
    let mut n: i64 = 0;
    // SAFETY: the integer keys read here are CFNumbers in IOKit's power-source description (not
    // type-checked), borrowed from the live `dict`; `n` is an i64 matching kCFNumberSInt64Type.
    let ok = unsafe { CFNumberGetValue(v, NUMBER_SINT64, (&raw mut n).cast::<c_void>()) };
    (ok != 0).then_some(n)
}

unsafe fn string_value(dict: CFDictionaryRef, key: &str) -> Option<String> {
    // SAFETY: the caller passes a live dictionary.
    let v = unsafe { value(dict, key)? };
    let mut buf: [c_char; 128] = [0; 128];
    // SAFETY: "Power Source State" is a CFString per IOKit (not type-checked), borrowed from the
    // live `dict`; the call writes at most `buf.len()` bytes including the NUL.
    let ok =
        unsafe { CFStringGetCString(v, buf.as_mut_ptr(), buf.len() as CFIndex, ENCODING_UTF8) };
    if ok == 0 {
        return None;
    }
    // SAFETY: CFStringGetCString succeeded, so `buf` holds a NUL-terminated string.
    let cstr = unsafe { std::ffi::CStr::from_ptr(buf.as_ptr()) };
    Some(cstr.to_string_lossy().into_owned())
}

pub fn status() -> Option<BatteryStatus> {
    // SAFETY: `blob` and `list` are +1 Copy references, null-checked and released once; `ps` and
    // `desc` are Get-rule borrows used only while `blob` and `list` are alive.
    unsafe {
        let blob = IOPSCopyPowerSourcesInfo();
        if blob.is_null() {
            return None;
        }
        let result = (|| {
            let list = IOPSCopyPowerSourcesList(blob);
            if list.is_null() {
                return None;
            }
            let count = CFArrayGetCount(list);
            let mut out = None;
            for i in 0..count {
                let ps = CFArrayGetValueAtIndex(list, i);
                let desc = IOPSGetPowerSourceDescription(blob, ps);
                if desc.is_null() {
                    continue;
                }
                let cur = i64_value(desc, "Current Capacity");
                let max = i64_value(desc, "Max Capacity");
                let level = match (cur, max) {
                    (Some(c), Some(m)) if m > 0 => Some((c as f32 / m as f32).clamp(0.0, 1.0)),
                    _ => None,
                };
                let charging = i64_value(desc, "Is Charging").map(|b| b != 0);
                let ps_state = string_value(desc, "Power Source State").unwrap_or_default();
                let state = match charging {
                    Some(true) => BatteryState::Charging,
                    Some(false) if ps_state == "AC Power" => match (cur, max) {
                        (Some(c), Some(m)) if c >= m => BatteryState::Full,
                        _ => BatteryState::NotCharging,
                    },
                    Some(false) => BatteryState::Discharging,
                    None => BatteryState::Unknown,
                };
                out = Some(BatteryStatus { level, state });
                break;
            }
            CFRelease(list);
            out
        })();
        CFRelease(blob);
        result
    }
}
