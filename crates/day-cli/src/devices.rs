// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

//! `day devices`: what a mobile target can be launched onto right now (docs/cli.md).
//!
//! The launch paths have always been able to enumerate simulators, phones and emulators, but only
//! ever privately: `--ios-simulator`, `--android-device` and `--ohos-device` name a device the user
//! already knew about, and the error for getting it wrong was the only listing on offer. This
//! command turns that into an answer, for a person at a terminal and for the editors that drive
//! the CLI (day-vscode fills its device picker from `--json`).
//!
//! The JSON envelope follows `day metadata`'s contract: versioned and grow-only, so add keys freely
//! and never repurpose an existing one. Two shapes in it carry weight:
//!
//!   * each device names the **flag** that selects it. iOS alone needs two different flags
//!     depending on whether the pick is a simulator or a physical phone, and keeping that mapping
//!     here rather than in every editor means a new device class costs no editor release. The
//!     `bootable` half carries it too, for the same reason and one more: an editor that shows a
//!     row for a device while it boots has to record how that device will be selected before it
//!     exists, and deriving it from the target there would put the mapping back in the editor.
//!   * a target that cannot be enumerated reports `available: false` with a `note` rather than an
//!     empty list, so a caller can say why there is nothing to choose. One missing toolchain must
//!     never blank out the other two; `day metadata` degrades instead of failing for the same
//!     reason.
//!
//! Enumerating Android starts an `adb` server daemon that outlives the command; that is adb's
//! design, not ours, but it is why this is a command a caller runs explicitly rather than
//! something the CLI does on the side.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::cli::CliError;
use crate::simulator::Driver;
use crate::targets::{Target, TargetKind};

/// The mobile targets this command reports on, in the order a listing shows them.
const MOBILE: [&str; 3] = ["ios-uikit", "android-material", "harmony-arkui"];

/// One target's enumeration: what can be launched onto, and what could be started first.
struct Report {
    available: bool,
    note: Option<String>,
    devices: Vec<Value>,
    bootable: Vec<Value>,
}

impl Report {
    fn unavailable(note: impl Into<String>) -> Self {
        Report {
            available: false,
            note: Some(note.into()),
            devices: Vec::new(),
            bootable: Vec::new(),
        }
    }
}

/// `day devices list`: enumerate every mobile target, or just `only` when one was named.
pub fn list(only: Option<&str>, json: bool) -> Result<i32, CliError> {
    if let Some(name) = only
        && !MOBILE.contains(&name)
    {
        return Err(CliError::usage(format!(
            "`day devices` covers the mobile targets ({}); {name} has no device to choose",
            MOBILE.join(", ")
        )));
    }
    let wanted: Vec<&'static Target> = MOBILE
        .iter()
        .filter(|n| only.is_none_or(|o| o == **n))
        .filter_map(|n| crate::targets::find(n))
        .collect();

    // Enumerated concurrently: each target shells out to a different tool and they wait on
    // unrelated things. `devicectl` scanning for paired phones and `hdc` probing a connect key
    // are about a second each, and running them one after another made the editor's device picker
    // wait for the sum rather than the slowest.
    let reports: Vec<(&'static Target, Report)> = std::thread::scope(|scope| {
        let running: Vec<_> = wanted
            .iter()
            .map(|t| (*t, scope.spawn(move || enumerate(t))))
            .collect();
        running
            .into_iter()
            .map(|(t, h)| {
                let report = h
                    .join()
                    .unwrap_or_else(|_| Report::unavailable("enumerating this target panicked"));
                (t, report)
            })
            .collect()
    });

    if json {
        let targets: Vec<Value> = reports
            .iter()
            .map(|(t, r)| {
                json!({
                    "target": t.name,
                    "kind": kind_str(t.kind),
                    "available": r.available,
                    "note": r.note,
                    "devices": r.devices,
                    "bootable": r.bootable,
                })
            })
            .collect();
        let doc = json!({
            "schema": 1,
            "host": { "os": crate::targets::host_os() },
            "targets": targets,
        });
        let s = serde_json::to_string_pretty(&doc).map_err(|e| CliError::failure(e.to_string()))?;
        println!("{s}");
        return Ok(0);
    }

    for (t, r) in &reports {
        const SHOWN: usize = 6;
        println!("{}", t.name);
        if !r.available {
            println!(
                "  unavailable — {}",
                r.note.as_deref().unwrap_or("no reason given")
            );
            continue;
        }
        if r.devices.is_empty() && r.bootable.is_empty() {
            println!("  nothing connected");
        }
        for d in &r.devices {
            println!(
                "  {:<38} {:<10} {}",
                str_of(d, "name"),
                str_of(d, "state"),
                str_of(d, "id")
            );
        }
        // Bootable devices are summarized rather than listed: a stock Xcode carries dozens of
        // shut-down simulators, and burying two connected phones under forty of them helps no
        // one. `--json` still carries every one, which is what a picker needs.
        for b in r.bootable.iter().take(SHOWN) {
            println!(
                "  {:<38} {:<10} {}",
                str_of(b, "name"),
                "shutdown",
                str_of(b, "id")
            );
        }
        if r.bootable.len() > SHOWN {
            println!(
                "  … and {} more not booted (`--json` lists them all)",
                r.bootable.len() - SHOWN
            );
        }
    }
    Ok(0)
}

/// `day devices boot`: start a simulator, an AVD, or the OpenHarmony emulator, so a picker's
/// "nothing is running" is one action away from a device rather than a dead end.
///
/// iOS is the case that forces this: `simctl install` cannot reach a shut-down simulator, so
/// selecting one has always meant leaving the editor to run `xcrun simctl boot` by hand.
/// Put a booted simulator into `portrait` or `landscape` (docs/screenshots.md).
///
/// `devicectl device orientation set` is the actuator: absolute rather than a relative rotate,
/// and it works with no Simulator.app and no GUI session, which is what it is here for: the
/// route it replaced (clicking Simulator.app's `Device ▸ Orientation` through `AppleScript`) failed
/// outright on a CI runner. `simctl` has never had a rotate command, and the
/// `SimulatorWindowOrientation` preference describes the app's window rather than the device: set
/// before a headless boot it leaves the framebuffer in portrait. Both were measured.
///
/// Read back with `orientation get` rather than by measuring a screenshot, which is a trap worth
/// recording: an iPhone's SpringBoard does not rotate, so a correctly-turned iPhone still
/// screenshots portrait at the home screen. Checking pixels there reports a working rotation as
/// broken. `deviceOrientationNonFlat` is the device's own answer and is exact, so it also tells
/// `portrait` from `portraitUpsideDown`, which an aspect-ratio check never could.
fn set_orientation(udid: &str, orientation: &str) -> Result<(), CliError> {
    let want = match orientation.trim().to_ascii_lowercase().as_str() {
        "portrait" => "portrait",
        "portrait-upside-down" => "portraitUpsideDown",
        "landscape" | "landscape-left" => "landscapeLeft",
        "landscape-right" => "landscapeRight",
        other => {
            return Err(CliError::usage(format!(
                "unknown orientation {other:?} — portrait, landscape, landscape-right, \
                 portrait-upside-down"
            )));
        }
    };
    // When the device already faces that way, nothing needs actuating. A simulator boots in
    // portrait, so that is the one orientation worth asking about: it keeps the usual CI job
    // off devicectl's write path entirely. Landscape is never where a fresh boot stands, and the
    // question is not free: on GitHub's xcode-27 image `orientation get` sat in CoreDevice
    // discovery for three minutes before answering (2026-09-24), while `set` took seconds.
    if want == "portrait" && device_orientation(udid).as_deref() == Some(want) {
        return Ok(());
    }
    crate::ops::status("Orienting", orientation);
    match rotate(udid, want, orientation) {
        Ok(()) => Ok(()),
        // A failed rotation to portrait leaves the device where it already was: portrait is where
        // a simulator boots, so the requested state holds and the captures are labeled correctly.
        // Warn and carry on rather than failing a build over a rotation that changes nothing.
        //
        // Landscape gets the opposite treatment: there the device is still in portrait, and
        // publishing those captures under a landscape device name would be a lie that nobody
        // downstream could detect.
        Err(e) if want == "portrait" => {
            let why = e.to_string();
            let why = why.lines().next().unwrap_or_default().trim();
            crate::ops::status(
                "Warning",
                &format!(
                    "could not turn the simulator to portrait ({why}) — but that is where it \
                     boots, so continuing"
                ),
            );
            Ok(())
        }
        Err(e) => Err(e),
    }
}

/// How long one `devicectl` call may take, in seconds. devicectl waits on CoreDevice discovery
/// with no limit of its own; a call past this is a device it will not find.
const DEVICECTL_TIMEOUT: &str = "30";

/// The wall-clock limit on one `devicectl` or `simctl` call made while orienting a simulator.
///
/// `--timeout` is devicectl's own promise, and it does not always keep it: on hosted runners
/// `orientation set` has sat for the whole of a job's remaining time without returning
/// (2026-11-17, in several apps' tablet jobs), which no retry here could ever see. Killing the
/// call a little past its stated timeout turns that into the "stuck" case the retries exist for.
const ORIENT_CALL_LIMIT: std::time::Duration = std::time::Duration::from_secs(45);

/// What gates simulator orientation, spelled out wherever it is reported.
///
/// The Xcode version, not the macOS version. That is worth writing down because the two look
/// interchangeable from one machine. Xcode's `devicectl` is a short shell wrapper that `exec`s
/// `/Library/Developer/PrivateFrameworks/CoreDevice.framework/…/devicectl`, which is easy to read
/// as "a system framework, so macOS owns it". It is not: Xcode installs that framework, and the
/// wrapper runs `xcodebuild -runFirstLaunch` when the installed version differs from the one its
/// Xcode ships. Xcode 26.6 carries CoreDevice 518.33, which cannot see a simulator at all; Xcode
/// 27 carries 642.15, which turns them.
///
/// Necessary is not sufficient, though, and that is worth writing down too: GitHub's `xcode-27`
/// image runs Xcode 27 and its devicectl still lists no simulators, so a machine can have the
/// right Xcode and still be unable to turn one.
const CORE_DEVICE_FLOOR: &str = "Turning a simulator needs Xcode 27 or newer — its CoreDevice, \
     not the macOS version: Xcode installs the framework its `devicectl` execs, so an Xcode 26.6 \
     machine cannot see simulators at all. Select a newer Xcode with `xcode-select -s`, or drop \
     `--orientation`.";

/// How many times `orientation set` is asked for before a stuck devicectl is given up on.
///
/// Three, because the stuck case is CoreDevice discovery on a freshly booted runner, not the
/// device: on 2026-11-07 the xcode-27 image sat six minutes in one `set` and then reported its
/// own 30-second command timeout, in a job whose every earlier run had turned the same iPad in
/// under a second. A second ask finds the discovery the first one warmed.
const ROTATE_ROUNDS: u32 = 3;

/// How devicectl answered one `orientation set`.
enum Request {
    /// It exited cleanly: the request reached CoreDevice.
    Accepted,
    /// It gave up on itself (`Command timeout of … exceeded. Assuming command got stuck`): the
    /// request may or may not have gone through before it hung, so the screen decides.
    Stuck(String),
}

/// Ask devicectl to turn the device once. Any failure other than devicectl's own stuck-command
/// timeout is final, since those name a CoreDevice that cannot see the simulator at all.
fn request_orientation(udid: &str, want: &str, orientation: &str) -> Result<Request, CliError> {
    let mut set = Command::new("xcrun");
    set.args([
        "devicectl",
        "device",
        "orientation",
        "set",
        "--device",
        udid,
        want,
        "--quiet",
        "--timeout",
        DEVICECTL_TIMEOUT,
    ]);
    // Killed at the limit: a devicectl that ignores its own `--timeout` is stuck all the same.
    let Some(out) = crate::ops::output_within(&mut set, ORIENT_CALL_LIMIT) else {
        return Ok(Request::Stuck(format!(
            "`devicectl device orientation set` did not return within {}s",
            ORIENT_CALL_LIMIT.as_secs()
        )));
    };
    if out.status.success() {
        return Ok(Request::Accepted);
    }
    let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
    if err.contains("Command timeout of") {
        return Ok(Request::Stuck(err));
    }
    Err(CliError::failure(format!(
        "devicectl could not set the orientation to {orientation}: {err}\n{CORE_DEVICE_FLOOR}"
    )))
}

/// Turn the device, and confirm it by the shape of a capture.
///
/// The confirmation does not ask devicectl whether it worked. That was circular: on a runner
/// whose CoreDevice cannot see simulators, `orientation get` reports nothing, and reading nothing
/// as "not turned" is indistinguishable from reading it as "cannot tell". A screenshot is ground
/// truth and needs nothing from CoreDevice: an iPad's SpringBoard rotates with the device, so a
/// landscape display captures wider than it is tall.
///
/// (An iPhone's SpringBoard does not rotate, which is why the aspect check only decides for a
/// device whose home screen follows the display; `orientation get` is still consulted first, and
/// believed when it answers.)
///
/// A devicectl that reports itself stuck is asked again, up to [`ROTATE_ROUNDS`] times, and each
/// round still checks the screen first: a request that went through before devicectl hung on its
/// reply has already turned the device.
fn rotate(udid: &str, want: &str, orientation: &str) -> Result<(), CliError> {
    if Driver::host() == Driver::X86Sim {
        // x86Sim answers with the orientation the device ended up in, so there is no request to
        // take on trust.
        let mut turn = crate::simulator::x86sim_orientation(udid, Some(want));
        let out = crate::ops::output_within(&mut turn, ORIENT_CALL_LIMIT);
        let reached = out.as_ref().map(|out| orientation_line(&out.stdout));
        if reached.as_deref() == Some(want) {
            return Ok(());
        }
        let why = out.map(|out| String::from_utf8_lossy(&out.stderr).trim().to_string());
        return Err(CliError::failure(format!(
            "x86sim could not set the orientation to {orientation}: the device reports {:?} {}",
            reached.unwrap_or_default(),
            why.unwrap_or_default()
        )));
    }
    let want_landscape = want.starts_with("landscape");
    for round in 1..=ROTATE_ROUNDS {
        let request = request_orientation(udid, want, orientation)?;
        for _ in 1..=8 {
            std::thread::sleep(std::time::Duration::from_millis(700));
            // Pixels first, and they are believed over devicectl: devicectl reports the orientation
            // it was asked for as soon as it accepts the request, which on a simulator still
            // settling is true of the request and false of the screen.
            if simulator_is_landscape(udid) == Some(want_landscape) {
                return Ok(());
            }
        }
        // An iPhone's SpringBoard does not rotate, so its home screen captures portrait however
        // the device is turned: the pixels can never agree there, and devicectl's answer is the
        // only one available. Taken only after the retries, so a display that was going to catch
        // up has had its chance.
        if device_orientation(udid).as_deref() == Some(want) {
            return Ok(());
        }
        match request {
            Request::Stuck(err) if round < ROTATE_ROUNDS => {
                let why = err.lines().next().unwrap_or_default().trim();
                crate::ops::status(
                    "Retrying",
                    &format!("`orientation set {want}` ({round} of {ROTATE_ROUNDS}): {why}"),
                );
            }
            Request::Stuck(err) => {
                return Err(CliError::failure(format!(
                    "devicectl got stuck setting the orientation to {orientation}, \
                     {ROTATE_ROUNDS} times: {err}\n{CORE_DEVICE_FLOOR}"
                )));
            }
            Request::Accepted => {
                return Err(CliError::failure(format!(
                    "devicectl accepted `orientation set {want}` but the device did not turn: it \
                     reports {:?} and captures {}.\n{}",
                    device_orientation(udid).unwrap_or_else(|| "nothing".into()),
                    match simulator_is_landscape(udid) {
                        Some(true) => "landscape",
                        Some(false) => "portrait",
                        None => "nothing",
                    },
                    CORE_DEVICE_FLOOR
                )));
            }
        }
    }
    Err(CliError::failure(format!(
        "devicectl could not set the orientation to {orientation}\n{CORE_DEVICE_FLOOR}"
    )))
}

/// Whether a screenshot of this simulator comes out wider than tall. `None` when it cannot be
/// captured or read.
///
/// Captured to a temp file, not to stdout: `simctl io screenshot` has no stdout mode, and a `-`
/// there is taken as a file name. The capture landed in the CLI's working directory (a 5 MB `-`
/// in the user's project, one per attempt) while this read got nothing back and every orientation
/// check silently answered `None`.
fn simulator_is_landscape(udid: &str) -> Option<bool> {
    let shot = std::env::temp_dir().join(format!("day-orient-{}.png", std::process::id()));
    // The shared capture, which also knows a simulator with two displays.
    if crate::mobile::simulator_screenshot(udid, &shot).is_err() {
        let _ = std::fs::remove_file(&shot);
        return None;
    }
    let png = std::fs::read(&shot).ok()?;
    let _ = std::fs::remove_file(&shot);
    // A PNG's IHDR puts width and height at bytes 16..24, big-endian; reading them is cheaper
    // than decoding it.
    let dims = png.get(16..24)?;
    let w = u32::from_be_bytes(dims[0..4].try_into().ok()?);
    let h = u32::from_be_bytes(dims[4..8].try_into().ok()?);
    (w > 0 && h > 0).then_some(w > h)
}

/// The device's own current orientation (`portrait`, `landscapeLeft`, …), ignoring face-up and
/// face-down. `None` when devicectl cannot answer.
pub(crate) fn device_orientation(udid: &str) -> Option<String> {
    if Driver::host() == Driver::X86Sim {
        let mut get = crate::simulator::x86sim_orientation(udid, None);
        let out = crate::ops::output_within(&mut get, ORIENT_CALL_LIMIT)?;
        return out.status.success().then(|| orientation_line(&out.stdout));
    }
    // Bounded: an answer that takes longer than this is CoreDevice not finding the device,
    // and `None` is the honest reading of that.
    let mut get = Command::new("xcrun");
    get.args([
        "devicectl",
        "device",
        "orientation",
        "get",
        "--device",
        udid,
        "-j",
        "-",
        "--quiet",
        "--timeout",
        DEVICECTL_TIMEOUT,
    ]);
    let out = crate::ops::output_within(&mut get, ORIENT_CALL_LIMIT)?;
    if !out.status.success() {
        return None;
    }
    let doc: Value = serde_json::from_slice(&out.stdout).ok()?;
    doc.get("result")?
        .get("deviceOrientationNonFlat")?
        .as_str()
        .map(str::to_string)
}

/// The orientation `x86sim orientation` printed: its last line.
fn orientation_line(stdout: &[u8]) -> String {
    let text = String::from_utf8_lossy(stdout);
    text.lines().last().unwrap_or_default().trim().to_string()
}

/// What `day devices boot` was asked for: an explicit id, or a device to resolve.
pub struct BootSpec<'a> {
    pub id: Option<&'a str>,
    pub device: Option<&'a str>,
    pub os: Option<&'a str>,
    pub wait: bool,
    pub orientation: Option<&'a str>,
    /// Boot with no window (CI).
    ///
    /// Starts the Android emulator without one. On iOS it stops the boot from opening the
    /// simulator's UI app, which is what a runner wants: there is no display to put it on, and
    /// asking for one is how "Unable to find application named 'Simulator'" got into CI logs.
    /// On OpenHarmony it selects QEMU's headless mode.
    pub headless: bool,
}

/// What `day devices setup` builds: one AVD, described the way a device profile describes it.
pub struct SetupSpec<'a> {
    /// AVD name. Defaults to one derived from the device and API level.
    pub name: Option<&'a str>,
    /// A device profile id from `avdmanager list device` (`pixel_7`, `Nexus 7 2013`).
    pub device: &'a str,
    /// API level, spelled `36`, `API 36` or `android-36`.
    pub os: &'a str,
    /// ABI: `x86_64` on a CI runner, `arm64-v8a` on Apple Silicon. Defaults to the host's.
    pub arch: Option<&'a str>,
    /// System-image tag: `google_apis` by default, which is what an app needs and what every
    /// API level publishes for both ABIs.
    pub tag: Option<&'a str>,
    pub orientation: Option<&'a str>,
    /// Guest RAM in MB, overriding the profile's; see [`wanted_guest_ram`] for the default.
    pub ram: Option<u32>,
    /// Panel density in dpi, overriding the profile's. The pixel panel is untouched, so a
    /// screenshot keeps its size while the layout gets more points; see [`set_panel_density`].
    pub density: Option<u32>,
}

/// One simulator, as the matcher needs it: display name, UDID, and a runtime spelled "iOS 26.5".
type Sim = (String, String, String);

/// Every available iOS simulator, from `simctl`, the same enumeration `day devices list` runs.
///
/// `simctl` and not `devicectl`. CoreDevice's list looked like the better source for its schema
/// (a plain "26.5" for the OS, `hardware.reality` to tell a simulator from a phone), but it is
/// not a list of what the machine has: it names the simulators CoreDevice has already been
/// introduced to (ones that booted, or that xcodebuild targeted) and nothing else. Measured on
/// the `xcode-27` runner image, which installs eleven iOS 27 simulators: devicectl reported one,
/// the iPhone the build step had just used, so `--device "iPad Pro 13-inch"` failed with "This
/// machine has: iPhone 17 Pro" while the iPad sat one `simctl list` away. A developer Mac showed
/// the same shape at a larger scale, 77 devices against simctl's 217. simctl reads `CoreSimulator`'s
/// device set, which is exactly the set `simctl boot` can act on, so it is the authority here.
fn simulators() -> Result<Vec<Sim>, CliError> {
    let driver = Driver::host();
    let tool = driver.tool();
    let out = driver
        .list("available", true)
        .output()
        .map_err(|e| CliError::failure(format!("could not run {tool} to list devices: {e}")))?;
    if !out.status.success() {
        return Err(CliError::failure(format!(
            "listing devices with {tool} failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    let parsed: Value = serde_json::from_slice(&out.stdout)
        .map_err(|e| CliError::failure(format!("{tool} listed devices in bad JSON: {e}")))?;
    Ok(sims_from_simctl(&parsed))
}

/// The iOS simulators in a `simctl list devices --json` payload, keyed there by runtime
/// identifier ("com.apple.CoreSimulator.SimRuntime.iOS-26-5"), which becomes the "iOS 26.5" the
/// matcher compares against `--os`.
fn sims_from_simctl(parsed: &Value) -> Vec<Sim> {
    let mut sims = Vec::new();
    for (runtime_key, list) in parsed["devices"].as_object().into_iter().flatten() {
        // iOS runtimes only. `simctl list` reports every installed platform, and an ios-uikit app
        // cannot be installed onto an Apple Watch.
        if !runtime_key.contains("SimRuntime.iOS-") {
            continue;
        }
        let runtime = runtime_label(runtime_key);
        for d in list.as_array().into_iter().flatten() {
            let (name, udid) = (str_of(d, "name"), str_of(d, "udid"));
            if !name.is_empty() && !udid.is_empty() {
                sims.push((name, udid, runtime.clone()));
            }
        }
    }
    sims
}

/// Resolve `--device`/`--os` to a simulator UDID.
///
/// `device` matches as a name prefix and `os` as a major version taking the newest point release
/// installed, because runner images rotate both: an exact "iPhone 15" on "iOS 26.2" starts failing
/// the day the image moves, and the failure looks like a broken app rather than a stale pin. A
/// `*` in the prefix stands for any run of characters, so `iPhone * Pro Max` names the largest
/// iPhone the image carries whatever its model year; among several matches on the same runtime
/// the highest model number wins. An unmatched request is an error listing what the machine
/// does have, because silently taking some other device would capture the wrong form factor under
/// this profile's name.
fn resolve_simulator(device: &str, os: Option<&str>) -> Result<(String, String, String), CliError> {
    let sims = simulators()?;
    let best = pick_simulator(&sims, device, os)
        .map(|(name, udid, runtime)| (udid.clone(), name.clone(), runtime.clone()));
    best.ok_or_else(|| {
        // List the devices of the OS family that was asked for. Naming every simulator on the
        // machine buries an iOS request under a page of watchOS and tvOS devices, which makes the
        // list unreadable exactly when someone is reading it to find the right name.
        let family = os
            .and_then(|o| o.split_whitespace().next())
            .unwrap_or("iOS")
            .to_ascii_lowercase();
        let have: Vec<String> = sims
            .iter()
            .map(|(name, _, runtime)| format!("{name} ({runtime})"))
            .collect();
        let mut listed: Vec<String> = have
            .iter()
            .filter(|d| d.to_ascii_lowercase().contains(&family))
            .cloned()
            .collect();
        if listed.is_empty() {
            listed = have;
        }
        listed.sort();
        listed.dedup();
        let want = match os {
            Some(o) => format!("no simulator named \"{device}…\" on {o} is available"),
            None => format!("no simulator named \"{device}…\" is available"),
        };
        CliError::failure(format!(
            "{want}. This machine has:\n  {}",
            listed.join("\n  ")
        ))
    })
}

/// The simulator a `--device`/`--os` request names among `sims` ([`resolve_simulator`]).
///
/// The newest runtime wins, so `os=iOS 26` lands on the highest 26.x present; on one runtime, the
/// newest model. Runtimes are compared as versions. Compared as text, the build of a release
/// that one device carries ("iOS 27.2.iPhone19.4", the iPhone Duo's) read as newer than the
/// release itself, and a plain `iPhone` profile moved to the Duo, a device with two displays,
/// on the day a runner image added it (2026-11-27). Asking for `iPhone Duo` still finds it.
fn pick_simulator<'a>(sims: &'a [Sim], device: &str, os: Option<&str>) -> Option<&'a Sim> {
    let mut best: Option<&Sim> = None;
    for sim in sims {
        let (name, _, runtime) = sim;
        if !device_matches(device, name) {
            continue;
        }
        if let Some(want) = os
            && !runtime_matches(runtime, want)
        {
            continue;
        }
        let better = best.is_none_or(|(n, _, r)| {
            let (new, old) = (runtime_version(runtime), runtime_version(r));
            new > old || (new == old && model_number(name) > model_number(n))
        });
        if better {
            best = Some(sim);
        }
    }
    best
}

/// The version in a runtime label, as numbers: "iOS 27.2" is `[27, 2]`. Reading stops at the
/// first part that is not a number, so a device's own build of a release
/// ("iOS 27.2.iPhone19.4") is that release.
fn runtime_version(label: &str) -> Vec<u32> {
    let version = label.split_whitespace().nth(1).unwrap_or(label);
    version
        .split('.')
        .map_while(|part| part.parse().ok())
        .collect()
}

/// Does simulator `name` match the profile `pattern`: a prefix whose `*` segments stand for any
/// run of characters (`iPhone * Pro Max` matches "iPhone 17 Pro Max", `iPad Pro` matches
/// "iPad Pro 13-inch (M4)")?
fn device_matches(pattern: &str, name: &str) -> bool {
    let mut parts = pattern.split('*');
    let Some(first) = parts.next() else {
        return true;
    };
    let Some(mut rest) = name.strip_prefix(first) else {
        return false;
    };
    for part in parts {
        let Some(at) = rest.find(part) else {
            return false;
        };
        rest = &rest[at + part.len()..];
    }
    true
}

/// The first number in a simulator name ("iPhone 17 Pro Max" → 17), the model generation the
/// tie-break between two matches on one runtime prefers; a name without one sorts first.
fn model_number(name: &str) -> u32 {
    name.split(|c: char| !c.is_ascii_digit())
        .find(|s| !s.is_empty())
        .and_then(|s| s.parse().ok())
        .unwrap_or(0)
}

/// Does runtime `have` ("iOS 26.5") satisfy `want` ("iOS 26", "iOS 26.5", "26")? Compared by
/// dotted components, so a request with fewer of them is a prefix match on the version.
fn runtime_matches(have: &str, want: &str) -> bool {
    let split = |s: &str| {
        let s = s.trim();
        match s.split_once(char::is_whitespace) {
            Some((name, ver)) => (name.to_ascii_lowercase(), ver.trim().to_string()),
            None => (String::new(), s.to_string()),
        }
    };
    let (hn, hv) = split(have);
    let (wn, wv) = split(want);
    if !wn.is_empty() && wn != hn {
        return false;
    }
    let hp: Vec<&str> = hv.split('.').collect();
    let wp: Vec<&str> = wv.split('.').collect();
    wp.len() <= hp.len() && wp.iter().zip(&hp).all(|(w, h)| w == h)
}

/// The app that puts a booted simulator on screen, which differs by Xcode version.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum SimulatorUi {
    /// Xcode 26 and earlier: `Simulator.app`, which shows whatever is booted when opened.
    Simulator(PathBuf),
    /// Xcode 27 and later: Device Hub, which shows one device named through its URL scheme.
    DeviceHub(PathBuf),
}

/// Which UI a developer directory ships, preferring Device Hub where both exist.
///
/// Split from [`simulator_ui`] so the lookup can be tested without an Xcode on the machine.
fn simulator_ui_in(developer_dir: &Path) -> Option<SimulatorUi> {
    // Device Hub sits beside `Developer` in the bundle rather than inside it.
    let hub = developer_dir.join("../Applications/DeviceHub.app");
    if hub.is_dir() {
        return Some(SimulatorUi::DeviceHub(hub));
    }
    let app = developer_dir.join("Applications/Simulator.app");
    app.is_dir().then_some(SimulatorUi::Simulator(app))
}

/// The app that shows a simulator, for the Xcode this build is using.
///
/// Xcode 27 removed `Simulator.app` and moved the job to **Device Hub**, which takes the device
/// through its own URL scheme (`devices://manage/select?id=<udid>`) rather than showing whatever
/// happens to be booted. Opening it with no route leaves it running with no window, which is why
/// this hands it one. Xcode 26 and earlier ship `Simulator.app` and are opened directly.
pub(crate) fn simulator_ui() -> Option<SimulatorUi> {
    // `DEVELOPER_DIR` wins the same way it does for every `xcrun` this crate runs, so a caller
    // pointing at another Xcode gets that Xcode's answer.
    if let Ok(dir) = std::env::var("DEVELOPER_DIR")
        && let Some(ui) = simulator_ui_in(Path::new(&dir))
    {
        return Some(ui);
    }
    let selected = Command::new("xcode-select").arg("-p").output().ok()?;
    if !selected.status.success() {
        return None;
    }
    let dir = String::from_utf8_lossy(&selected.stdout).trim().to_string();
    simulator_ui_in(Path::new(&dir))
}

/// Put `udid` on screen, best-effort: a window is a convenience, and failing to get one is never
/// a failed boot.
pub(crate) fn show_simulator(udid: &str) {
    if Driver::host() == Driver::X86Sim {
        crate::ops::status(
            "Headless",
            &format!("the simulator runs without a window; `x86sim open {udid}` shows it"),
        );
        return;
    }
    match simulator_ui() {
        Some(SimulatorUi::Simulator(app)) => {
            let _ = Command::new("open").arg(&app).status();
        }
        // Device Hub opens windowless without a route, so the device is named in the URL.
        Some(SimulatorUi::DeviceHub(app)) => {
            if let Some(runtime) = device_hub_touchless(udid) {
                crate::ops::status(
                    "Warning",
                    &format!(
                        "Device Hub shows this {runtime} simulator but cannot send it touches or \
                     keys; to interact with the app, use a simulator on iOS 18 or newer"
                    ),
                );
            }
            let _ = Command::new("open")
                .arg("-a")
                .arg(&app)
                .arg(format!("devices://manage/select?id={udid}"))
                .status();
        }
        None => crate::ops::status(
            "Headless",
            "This Xcode ships neither Simulator.app nor Device Hub, so the simulator runs \
             without a window. Builds, launches and dayscript captures are unaffected",
        ),
    }
}

/// The runtime of `udid` when Device Hub cannot drive it. Its input channel needs a runtime's
/// HID service that iOS 17 and older lack: Xcode 27's Device Hub shows such a simulator, logs
/// "No synthetic touch processor found … touch event dropped" for every click, and says
/// nothing on screen, so the app looks frozen.
fn device_hub_touchless(udid: &str) -> Option<String> {
    let sims = simulators().ok()?;
    let (_, _, runtime) = sims.iter().find(|(_, u, _)| u == udid)?;
    let major: u32 = runtime
        .strip_prefix("iOS ")?
        .split('.')
        .next()?
        .parse()
        .ok()?;
    (major < 18).then(|| runtime.clone())
}

/// Whether the simulator `id` (a UDID or a name) is running.
fn is_booted(id: &str) -> bool {
    let Ok(out) = Driver::host().list("available", true).output() else {
        return false;
    };
    let parsed: Value = serde_json::from_slice(&out.stdout).unwrap_or_default();
    parsed["devices"]
        .as_object()
        .into_iter()
        .flat_map(|runtimes| runtimes.values())
        .flat_map(|list| list.as_array().into_iter().flatten())
        .any(|d| {
            str_of(d, "state") == "Booted"
                && (str_of(d, "udid").eq_ignore_ascii_case(id) || str_of(d, "name") == id)
        })
}

/// How long one `simctl boot` may take. It answers within seconds on a developer's Mac. On
/// GitHub's xcode-27 image a cold boot was measured at 72 s for an iPhone and 127 s for an iPad
/// Pro 13-inch, so this is about twice the slowest boot that worked.
///
/// The limit exists because `simctl boot` has none: on 2026-11-27 it stopped answering for that
/// iPad on a newer build of the same image. Three runs in a row it printed nothing for nine
/// minutes, until the job around it was cancelled, which left a log with no reason in it.
const SIM_BOOT_LIMIT: std::time::Duration = std::time::Duration::from_secs(240);

/// How long `simctl bootstatus -b` may take to see a booting device through. A first boot
/// migrates the device's data, which takes minutes on a hosted runner, never ten.
const SIM_SETTLE_LIMIT: std::time::Duration = std::time::Duration::from_mins(10);

pub fn boot(target: &str, spec: &BootSpec<'_>) -> Result<i32, CliError> {
    let t = crate::targets::find(target)
        .ok_or_else(|| CliError::usage(format!("unknown target {target}")))?;
    match t.kind {
        TargetKind::IosSim => {
            let (udid, name) = match (spec.id, spec.device) {
                (Some(id), _) => (id.to_string(), id.to_string()),
                (None, Some(device)) => {
                    let (udid, name, runtime) = resolve_simulator(device, spec.os)?;
                    crate::ops::status("Device", &format!("{name} ({runtime}) — {udid}"));
                    (udid, name)
                }
                (None, None) => {
                    return Err(CliError::usage(
                        "name a device: an id, or --device \"iPad Pro\"".to_string(),
                    ));
                }
            };
            let driver = Driver::host();
            // `x86sim start` on a running device starts it over, taking its apps down; simctl
            // refuses, which is handled below.
            if driver == Driver::X86Sim && is_booted(&udid) {
                crate::ops::status("Booted", &format!("simulator {name} is already running"));
            } else {
                crate::ops::status("Booting", &format!("simulator {name}"));
                let mut boot = driver.boot(&udid);
                let out =
                    crate::ops::output_within(&mut boot, SIM_BOOT_LIMIT).ok_or_else(|| {
                        CliError::failure(format!(
                            "{name} did not boot: {} had not returned after {}s",
                            driver.tool(),
                            SIM_BOOT_LIMIT.as_secs()
                        ))
                    })?;
                let err = String::from_utf8_lossy(&out.stderr);
                // Already booted is the success this command means: the caller wanted a device it
                // can install onto, and there is one.
                if !out.status.success() && !err.contains("Unable to boot device in current state")
                {
                    return Err(CliError::failure(format!(
                        "{} boot failed: {}",
                        driver.tool(),
                        err.trim()
                    )));
                }
            }
            // An orientation implies the wait even when the caller did not ask for one: turning
            // a simulator that is still booting was measured being accepted by devicectl and then
            // not happening; it reported the new orientation while the display stayed portrait.
            //
            // So does a window. Device Hub shows nothing for a device that is still coming up, and
            // it does not correct itself later: the route is handled once, and a run that fired it
            // early left Device Hub running with no window while the simulator finished booting.
            // Only the first two make the wait part of what the caller asked for; a window is a
            // convenience, so waiting for one must never turn a boot the caller did not ask to
            // wait for into a failure. A wait that does not settle costs the window, nothing else.
            let required = spec.wait || spec.orientation.is_some();
            let settled = if required || !spec.headless {
                let mut status = driver.wait_booted(&udid);
                // Under a limit, like the boot itself: `bootstatus` waits for as long as the
                // device takes, and a device that never finishes would hold the caller for good.
                match crate::ops::status_within(&mut status, SIM_SETTLE_LIMIT) {
                    Some(st) if st.success() => true,
                    Some(_) if required => {
                        return Err(CliError::failure(format!("{name} never finished booting")));
                    }
                    None if required => {
                        return Err(CliError::failure(format!(
                            "{name} did not finish booting: {} was still waiting after {}s",
                            driver.tool(),
                            SIM_SETTLE_LIMIT.as_secs()
                        )));
                    }
                    _ => false,
                }
            } else {
                false
            };
            // The device is up, so the window can be asked for. Best-effort throughout: not
            // getting one is never a failed boot.
            if !spec.headless && settled {
                show_simulator(&udid);
            }
            // Turning happens after the boot, and it is never gated on devicectl agreeing that
            // the simulator exists. Asking first looked like a cheap way to fail fast, and it cost
            // the whole feature: a CI runner whose CoreDevice lists no simulators skipped the
            // rotation entirely and published portrait captures under a landscape profile, which
            // is worse than the slow failure the gate was avoiding.
            if let Some(o) = spec.orientation {
                set_orientation(&udid, o)?;
            }
            Ok(0)
        }
        TargetKind::Android => {
            // An AVD by exact name, or `--device` as a name prefix the way the simulator side
            // resolves, so one profile string ("pixel_tablet") works whether the AVD is called
            // that or `pixel_tablet_api36`.
            let avd = match (spec.id, spec.device) {
                (Some(id), _) => id.to_string(),
                (None, Some(want)) => {
                    let have = avd_names();
                    let found = have
                        .iter()
                        .find(|n| n.as_str() == want)
                        .or_else(|| have.iter().find(|n| n.starts_with(want)))
                        .cloned();
                    match found {
                        Some(name) => name,
                        // Nothing enumerated at all is "this machine could not be asked", not
                        // "there is no such AVD", and the two deserve opposite treatment. A CI
                        // runner that had just created one successfully listed none, and refusing
                        // there turned a working setup into a failed build with an error naming
                        // nothing. Take the caller at their word and let the emulator answer,
                        // which it does by name and with its own diagnosis.
                        None if have.is_empty() => {
                            crate::ops::status(
                                "Warning",
                                &format!(
                                    "no AVD could be enumerated on this machine; trying {want} \
                                     anyway — `day devices list -t android-material` shows what the \
                                     tools report"
                                ),
                            );
                            want.to_string()
                        }
                        None => {
                            return Err(CliError::failure(format!(
                                "no AVD named \"{want}…\". This machine has:\n  {}\n\
                                 Create one with `day devices setup`.",
                                have.join("\n  ")
                            )));
                        }
                    }
                }
                (None, None) => {
                    return Err(CliError::usage(
                        "name an AVD: `day devices boot -t android-material <AVD>`, or --device"
                            .to_string(),
                    ));
                }
            };
            enable_hw_keyboard(&avd);
            size_display(&avd, spec.headless);
            // When the AVD is already running, this command means "make sure it is up and facing
            // this way", not "start another one". Without this, a re-run (a retried CI step, a
            // developer running the same line twice) starts a second emulator on the next free
            // port, and the two then fight over the app, the screenshots and the adb default
            // device. Held only for the wait below: dropping it does not stop the emulator.
            let mut started: Option<std::process::Child> = None;
            let serials = android_serials()?;
            let serial = if let Some(s) = running_avd(&serials, &avd)? {
                crate::ops::status("Found", &format!("emulator {avd} already up as {s}"));
                s
            } else {
                // A fixed console port, so the serial is known before the emulator exists.
                // Discovering it afterwards means diffing `adb devices`, which races every
                // other emulator on the machine, and a developer's Mac usually has one.
                let port = free_emulator_port(&serials);
                let serial = format!("emulator-{port}");
                crate::ops::status("Booting", &format!("emulator {avd} as {serial}"));
                started = Some(spawn_emulator(&avd, port, spec.headless, false)?);
                serial
            };
            // Turning needs a booted device, so an orientation implies the wait even when the
            // caller did not ask for one. The alternative is rotating a device that is not there
            // and reporting a race as a failure.
            if spec.wait || spec.orientation.is_some() {
                wait_for_android_boot(
                    &day_toolchain::adb_bin(),
                    &serial,
                    ANDROID_BOOT_TIMEOUT,
                    &avd,
                    started.as_mut(),
                )?;
                // Straight after boot, before anything is installed: the minutes that follow are
                // when SystemUI misses its deadlines, and a dialog raised then stays on screen
                // (mobile.rs `quiet_system_dialogs`).
                crate::mobile::quiet_system_dialogs(&serial);
            }
            if let Some(o) = spec.orientation {
                rotate_android(&serial, o)?;
            }
            // The serial on stdout (status lines go to stderr), so a workflow can capture it:
            //   SERIAL=$(day devices boot -t android-material --device pixel_tablet --wait)
            println!("{serial}");
            Ok(0)
        }
        TargetKind::HarmonyOs => {
            let opts = harmony_boot_options(spec)?;
            // Oniro has one configured image; the launcher always waits for boot readiness.
            crate::ohos::emulator_launch(opts.headless, opts.panel)
                .map(|()| 0)
                .map_err(CliError::script)
        }
        _ => Err(CliError::usage(format!(
            "{target} has no device to boot — `day devices` covers {}",
            MOBILE.join(", ")
        ))),
    }
}

/// What a harmony-arkui boot runs: headless or windowed, on a panel of this size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HarmonyBoot {
    pub headless: bool,
    /// The guest display in pixels, width by height.
    pub panel: (u32, u32),
}

/// The `phone` panel: the 360×720 every Oniro run captured on before panels were selectable.
pub(crate) const HARMONY_PHONE_PANEL: (u32, u32) = (360, 720);
/// The `tablet` panel: 1280×800, the size the Android tablet row captures at, so a walkthrough
/// written against that layout sees the same points here.
pub(crate) const HARMONY_TABLET_PANEL: (u32, u32) = (1280, 800);

/// Oniro is one image, and its screen is whatever QEMU's virtio-gpu is told (docs/harmonyos.md),
/// so a device profile on this target is a PANEL: `phone`, `tablet`, or a literal `WxH`.
/// `--orientation` turns the named panel, which is the whole of what orientation means on a
/// guest that has no sensor to turn it by. An ID and `--os` have nothing to select.
fn harmony_boot_options(spec: &BootSpec<'_>) -> Result<HarmonyBoot, CliError> {
    for (option, value) in [("ID", spec.id), ("--os", spec.os)] {
        if value.is_some() {
            return Err(CliError::usage(format!(
                "{option} is not supported for harmony-arkui: Oniro uses one configured emulator \
                 image; --device names its panel (phone, tablet, or WxH)"
            )));
        }
    }
    Ok(HarmonyBoot {
        headless: spec.headless,
        panel: harmony_panel(spec.device, spec.orientation)?,
    })
}

/// Resolve a harmony-arkui `--device` and `--orientation` to a panel in pixels.
fn harmony_panel(device: Option<&str>, orientation: Option<&str>) -> Result<(u32, u32), CliError> {
    let name = device.map_or("phone", str::trim);
    let (mut w, mut h) = match name.to_ascii_lowercase().as_str() {
        "" | "phone" => HARMONY_PHONE_PANEL,
        "tablet" => HARMONY_TABLET_PANEL,
        lower => {
            let literal = lower
                .split_once(['x', '×'])
                .and_then(|(w, h)| {
                    Some((w.trim().parse::<u32>().ok()?, h.trim().parse::<u32>().ok()?))
                })
                .filter(|(w, h)| *w > 0 && *h > 0);
            literal.ok_or_else(|| {
                CliError::usage(format!(
                    "--device {name:?} is not a harmony-arkui panel: use phone (360x720), tablet \
                     (1280x800), or a size such as 1200x1920"
                ))
            })?
        }
    };
    match orientation
        .map(|o| o.trim().to_ascii_lowercase())
        .as_deref()
    {
        Some("portrait") if w > h => std::mem::swap(&mut w, &mut h),
        Some("landscape") if h > w => std::mem::swap(&mut w, &mut h),
        None | Some("portrait" | "landscape") => {}
        Some(other) => {
            return Err(CliError::usage(format!(
                "--orientation {other:?}: use portrait or landscape"
            )));
        }
    }
    Ok((w, h))
}

/// `day devices shutdown`: stop a running simulator or emulator, the other half of `boot`.
///
/// The pair exists because a mobile device is a resource as well as a destination: a booted
/// simulator holds a gigabyte of memory and an emulator holds several, and an editor that can
/// start one without being able to stop it leaves the machine's state to be cleaned up somewhere
/// else. Everything the CLI already knew about identifying these devices lives here, so day-vscode
/// can offer Stop on a row without learning `simctl` and `adb` for itself.
///
/// Stopping is idempotent in the same sense `boot` is: asking to stop something that is already
/// stopped is the state the caller wanted, not a failure.
///
/// Physical phones are refused rather than acted on. `adb -s <serial> emu kill` reaches only an
/// emulator console, and the plausible-looking alternatives for a real device (`adb reboot -p`)
/// power off hardware someone is holding, a very different thing from closing a window.
pub fn shutdown(target: &str, id: &str) -> Result<i32, CliError> {
    let t = crate::targets::find(target)
        .ok_or_else(|| CliError::usage(format!("unknown target {target}")))?;
    match t.kind {
        TargetKind::IosSim => {
            // `simctl` resolves a name as readily as a UDID, so whatever `devices list` reported
            // and whatever a person typed both land here unchanged.
            crate::ops::status("Stopping", &format!("simulator {id}"));
            let driver = Driver::host();
            let out = driver
                .shutdown(id)
                .output()
                .map_err(|e| CliError::failure(format!("{}: {e}", driver.tool())))?;
            let err = String::from_utf8_lossy(&out.stderr);
            // Already shut down is the success this command means: the caller wanted the
            // simulator not running, and it is not running.
            if !out.status.success() && !err.contains("Unable to shutdown device in current state")
            {
                return Err(CliError::failure(format!(
                    "{} shutdown failed: {}",
                    driver.tool(),
                    err.trim()
                )));
            }
            Ok(0)
        }
        TargetKind::Android => {
            // Either spelling of the same emulator: the adb serial `devices list` reports, or the
            // AVD name `boot` takes. An editor holds a serial (that is what `--android-device`
            // selects) while a person at a terminal thinks in AVD names, and a serial is not even
            // stable across boots, since the console port slides when one is taken.
            let serials = android_serials()?;
            let serial = if serials.iter().any(|s| s == id) {
                id.to_string()
            } else if let Some(s) = running_avd(&serials, id)? {
                s
            } else {
                // Nothing running under either name is the state that was asked for.
                crate::ops::status("Found", &format!("no running emulator for {id}"));
                return Ok(0);
            };
            if !serial.starts_with("emulator-") {
                return Err(CliError::usage(format!(
                    "{serial} is a connected device, not an emulator — unplug it rather than \
                     stopping it from here"
                )));
            }
            crate::ops::status("Stopping", &format!("emulator {serial}"));
            let out = Command::new(day_toolchain::adb_bin())
                .args(["-s", &serial, "emu", "kill"])
                .output()
                .map_err(|e| CliError::failure(format!("adb: {e}")))?;
            if !out.status.success() {
                return Err(CliError::failure(format!(
                    "`adb -s {serial} emu kill` failed: {}",
                    String::from_utf8_lossy(&out.stderr).trim()
                )));
            }
            // `emu kill` returns as soon as the console accepts it, and QEMU takes a moment to go.
            // Waiting means the listing a caller reads next describes the machine it will act on,
            // rather than an emulator that is on its way out; the same reason `boot --wait`
            // exists, at a scale that costs seconds rather than minutes.
            for _ in 0..40 {
                // A listing that fails once says nothing about the emulator: ask again.
                if android_serials().is_ok_and(|serials| !serials.contains(&serial)) {
                    return Ok(0);
                }
                std::thread::sleep(std::time::Duration::from_millis(500));
            }
            Err(CliError::failure(format!(
                "{serial} still answers adb 20s after `emu kill` — it may be wedged; end its \
                 process to be sure"
            )))
        }
        // No stop to offer: the OpenHarmony emulator is a detached `qemu-system-x86_64` this
        // command line spawned and never recorded, so there is nothing here to address it by.
        // Saying so is better than killing every QEMU on the machine, which is the only thing a
        // by-name match could do.
        TargetKind::HarmonyOs => Err(CliError::usage(
            "the OpenHarmony emulator has no stop command — close its window, or end its \
             `qemu-system-x86_64` process"
                .to_string(),
        )),
        _ => Err(CliError::usage(format!(
            "{target} has no device to stop — `day devices` covers {}",
            MOBILE.join(", ")
        ))),
    }
}

/// Run an SDK tool, forwarding everything it prints to stderr, optionally feeding it `stdin`.
///
/// The SDK tools print progress on stdout, and this command's stdout carries a machine-readable
/// value a caller captures. Left alone they mix: a CI run did `AVD="$(day devices setup …)"` and
/// captured three minutes of download bars along with the name, then handed the whole blob to
/// `--device`. Forwarding byte-for-byte rather than line-by-line keeps the progress bars live,
/// since they redraw with carriage returns and never emit a newline until the end.
fn run_sdk_tool(cmd: &mut Command, what: &str, feed: Option<&[u8]>) -> Result<(), CliError> {
    fn tee(mut out: impl Read) -> Vec<u8> {
        const TAIL: usize = 16 * 1024;
        let mut tail = Vec::new();
        let mut buf = [0u8; 4096];
        while let Ok(n) = out.read(&mut buf) {
            if n == 0 {
                break;
            }
            let mut err = std::io::stderr().lock();
            let _ = err.write_all(&buf[..n]);
            let _ = err.flush();
            tail.extend_from_slice(&buf[..n]);
            if tail.len() > TAIL {
                tail.drain(..tail.len() - TAIL);
            }
        }
        tail
    }
    use std::io::{Read, Write};
    cmd.stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .stdin(if feed.is_some() {
            std::process::Stdio::piped()
        } else {
            std::process::Stdio::null()
        });
    let mut child = cmd
        .spawn()
        .map_err(|e| CliError::failure(format!("could not run {what} ({e})")))?;
    if let (Some(bytes), Some(mut si)) = (feed, child.stdin.take()) {
        let _ = si.write_all(bytes);
        // Dropped now so the tool sees EOF; it waits for that before deciding the answer is final.
        drop(si);
    }
    // Drain both streams concurrently, retaining a bounded diagnostic tail for install
    // retries. Errors such as a corrupt download can be printed on either stream.
    let out = child.stdout.take().expect("stdout was piped");
    let err = child.stderr.take().expect("stderr was piped");
    let reader = std::thread::spawn(move || tee(out));
    let stderr = tee(err);
    let stdout = reader.join().unwrap_or_default();
    let st = child
        .wait()
        .map_err(|e| CliError::failure(format!("{what}: {e}")))?;
    if !st.success() {
        return Err(CliError::failure(format!(
            "{what} failed ({st})\n{}{}",
            String::from_utf8_lossy(&stdout),
            String::from_utf8_lossy(&stderr),
        )));
    }
    Ok(())
}

fn retryable_sdk_download(error: &str) -> bool {
    let error = error.to_ascii_lowercase();
    if [
        "no space left on device",
        "permission denied",
        "licenses have not been accepted",
    ]
    .iter()
    .any(|reason| error.contains(reason))
    {
        return false;
    }
    [
        "error on zipfile",
        // The same damaged archive as sdkmanager's newer zip reader words it (2026-11: every
        // Android job that fetched the emulator on one evening failed on its first attempt).
        "error reading zip content",
        "zip end header not found",
        "not in gzip format",
        "unexpected end of zlib",
        "connection reset",
        "read timed out",
        "failed to download package",
    ]
    .iter()
    .any(|reason| error.contains(reason))
}

fn install_sdk_package_with(
    package: &str,
    mut install: impl FnMut() -> Result<(), CliError>,
    mut wait: impl FnMut(std::time::Duration),
) -> Result<(), CliError> {
    for attempt in 1..=3 {
        match install() {
            Ok(()) => return Ok(()),
            Err(error) if attempt < 3 && retryable_sdk_download(&error.to_string()) => {
                crate::ops::status(
                    "Retrying",
                    &format!(
                        "SDK package {package} after a download/archive error (attempt {}/3)",
                        attempt + 1
                    ),
                );
                wait(std::time::Duration::from_secs(2 * attempt));
            }
            Err(error) => {
                return Err(CliError::failure(format!(
                    "could not install SDK package {package} (attempt {attempt}/3): {error}"
                )));
            }
        }
    }
    unreachable!("the final attempt returns its result")
}

fn install_sdk_package(package: &str) -> Result<(), CliError> {
    // sdkmanager verifies a previous download's checksum before reusing it. A corrupt
    // archive is downloaded again; leave its managed staging data and other packages alone.
    // Pin the SDK root even when sdkmanager comes from PATH: its default can otherwise
    // differ from the SDK used by the cache, installed-package checks, and emulator.
    install_sdk_package_with(
        package,
        || {
            run_sdk_tool(
                Command::new(cmdline_tool("sdkmanager"))
                    .arg(format!(
                        "--sdk_root={}",
                        day_toolchain::android_sdk_dir().display()
                    ))
                    .arg(package),
                "sdkmanager",
                Some(&b"y\n".repeat(32)),
            )
        },
        std::thread::sleep,
    )
}

fn emulator_package_installed(sdk: &std::path::Path) -> bool {
    let package = sdk.join("emulator");
    package.join("package.xml").is_file()
        && package
            .join(format!("emulator{}", std::env::consts::EXE_SUFFIX))
            .is_file()
}

/// `day devices setup`: create (or refresh) one AVD from a device profile.
///
/// AVD creation is knowledge the CLI already had scattered across a workflow and a README: which
/// system image an API level needs, that `avdmanager` writes `hw.keyboard=no`, that a capture run
/// wants a fixed orientation. Putting it behind a command means CI and a developer set a device up
/// the same way, and that the workflow holds no Android SDK trivia.
///
/// Idempotent: an AVD of that name is left in place and only its config is brought up to date, so
/// a cached system image plus a re-run costs seconds.
pub fn setup(target: &str, spec: &SetupSpec<'_>) -> Result<i32, CliError> {
    let t = crate::targets::find(target)
        .ok_or_else(|| CliError::usage(format!("unknown target {target}")))?;
    if t.kind != TargetKind::Android {
        return Err(CliError::usage(format!(
            "`day devices setup` creates Android AVDs; {target} has nothing to create — \
             iOS simulators come with Xcode, and the OpenHarmony emulator with its SDK"
        )));
    }
    // "36", "API 36", "android-36": a profile is written by a person, and all three spellings
    // turn up in one workflow file.
    let api: u32 = spec
        .os
        .trim()
        .trim_start_matches("android-")
        .trim_start_matches("API")
        .trim_start_matches("api")
        .trim()
        .parse()
        .map_err(|_| {
            CliError::usage(format!(
                "could not read an API level from {:?} — write `36`, `API 36` or `android-36`",
                spec.os
            ))
        })?;
    // The host's ABI by default: an emulator only runs a system image its CPU can execute, and
    // the two hosts that matter here are an x86_64 CI runner and an Apple Silicon Mac.
    let arch = spec.arch.unwrap_or(match std::env::consts::ARCH {
        "aarch64" => "arm64-v8a",
        _ => "x86_64",
    });
    let tag = spec.tag.unwrap_or("google_apis");
    let name = spec
        .name
        .map_or_else(|| format!("day_{}_api{api}", spec.device), str::to_string);
    let pkg = format!("system-images;android-{api};{tag};{arch}");

    // The image is a directory in the SDK, which is what makes it cacheable in CI: restore the
    // directory and this step finds it installed and downloads nothing.
    let image_dir = day_toolchain::android_sdk_dir()
        .join("system-images")
        .join(format!("android-{api}"))
        .join(tag)
        .join(arch);
    if image_dir.is_dir() {
        crate::ops::status("Found", &format!("system image {pkg}"));
    } else {
        crate::ops::status("Installing", &format!("system image {pkg}"));
        install_sdk_package(&pkg)?;
    }

    // avdmanager takes its SDK root from where the tool lives (`-Dcom.android.sdkmanager.toolsdir`
    // in its launcher), not from `ANDROID_HOME` and with no flag to override it. So a copy found on
    // PATH (a Homebrew install outside the SDK) creates AVDs against its root, referencing images
    // the emulator in `android_sdk_dir()` cannot resolve. Installing the SDK's own cmdline-tools
    // makes the two agree, which is the layout a CI image already has, so this is a no-op there.
    let sdk = day_toolchain::android_sdk_dir();
    if !std::path::Path::new(&cmdline_tool("avdmanager")).starts_with(&sdk) {
        crate::ops::status(
            "Installing",
            "cmdline-tools into the SDK — avdmanager reads its SDK root from its own location, \
             and the copy on PATH points at a different one",
        );
        install_sdk_package("cmdline-tools;latest")?;
    }

    // The `emulator` package, which `avdmanager create avd` refuses to run without: it checks the
    // SDK's installed packages and stops with `Error: "emulator" package must be installed!`
    // before it looks at the device profile at all. A runner image that ships the SDK need not
    // ship the emulator — GitHub's ubuntu image does not — and the failure then reads as a bad
    // `--device`, because that is the only thing avdmanager's exit code can be attributed to
    // from the outside. Installing it here keeps the knowledge in the CLI, where a developer
    // standing up their first AVD gets it too; it is a no-op wherever the package is present.
    if !emulator_package_installed(&sdk) {
        crate::ops::status(
            "Installing",
            "the emulator package — avdmanager will not create an AVD without it",
        );
        install_sdk_package("emulator")?;
    }

    let existing = avd_names().iter().any(|a| a == &name);
    if existing {
        crate::ops::status("Found", &format!("AVD {name}"));
    } else {
        crate::ops::status(
            "Creating",
            &format!("AVD {name} ({} on {pkg})", spec.device),
        );
        // It asks whether to start from a custom hardware profile; the device profile named with
        // `-d` already is the answer.
        run_sdk_tool(
            // Same reason as the `--sdk_root` above, by the route avdmanager takes: it resolves
            // the system image through the SDK root it reads from the environment.
            with_avd_home(&mut Command::new(cmdline_tool("avdmanager")))
                .env("ANDROID_HOME", day_toolchain::android_sdk_dir())
                .env("ANDROID_SDK_ROOT", day_toolchain::android_sdk_dir())
                .args(["create", "avd", "-n", &name, "-k", &pkg, "-d", spec.device]),
            "avdmanager",
            Some(b"no\n"),
        )
        .map_err(|e| {
            // Only blame the profile when the profile is in fact unknown. avdmanager exits
            // non-zero for reasons that have nothing to do with `--device` — a missing emulator
            // package is one, and it stops before reading the profile at all — and a message that
            // asks "is X a device profile?" under a list CONTAINING X sends the reader looking in
            // the wrong place. Measured: that cost a CI round trip and a wrong diagnosis.
            let have = device_profiles();
            if have.iter().any(|p| p == spec.device) {
                return CliError::failure(format!(
                    "{e} — could not create {name}; {:?} is a known device profile, so the cause \
                     is above (avdmanager prints its own reason)",
                    spec.device
                ));
            }
            // Name the profiles this machine has. The catalog ships inside the command-line
            // tools, and a CI image carries an older set than a desktop Android Studio (12.0
            // against 23.0 on the runners this was written for, 66 profiles against 96), so a
            // profile that exists on a laptop can be missing on the runner. Without the list,
            // that costs a round trip through CI to discover.
            let listed = if have.is_empty() {
                String::new()
            } else {
                format!("\nThis machine has:\n  {}", have.join("\n  "))
            };
            CliError::failure(format!(
                "{e} — could not create {name}; is {:?} a device profile?{listed}",
                spec.device
            ))
        })?;
    }

    // Config last, and on every run: it is the part that has to be true whether the AVD was just
    // created or restored from a cache, and it is cheap.
    enable_hw_keyboard(&name);
    size_guest_memory(&name, spec.ram);
    if let Some(dpi) = spec.density {
        set_panel_density(&name, dpi);
    }
    if let Some(o) = spec.orientation {
        let value = match o.trim().to_ascii_lowercase().as_str() {
            "portrait" | "portrait-upside-down" => "portrait",
            "landscape" | "landscape-left" | "landscape-right" => "landscape",
            other => {
                return Err(CliError::usage(format!(
                    "unknown orientation {other:?} — portrait or landscape"
                )));
            }
        };
        // A starting orientation, not the authority: `day devices boot --orientation` sets the
        // display afterwards and verifies it. This only saves the emulator from booting one way
        // and being turned the other, which a capture run would otherwise photograph mid-turn.
        set_avd_config(&name, "hw.initialOrientation", value);
    }
    println!("{name}");
    Ok(0)
}

/// Re-read the profile's pixel panel at `dpi`, which changes the size in points and nothing else.
///
/// A store and a layout want different things from a tablet panel, and density is the only dial
/// that serves both. Google Play takes a screenshot with at least 1080 px on its short side, and
/// every stock Android tablet profile that clears that bar does it at 320 dpi: `Nexus 7 2013` is
/// 1920×1200, which is 960×600 points. That is a short landscape screen: Day-Showcase's Query
/// page collapses its list to nothing there, and its walkthrough fails three steps that pass on
/// a taller one. The same panel at 240 dpi is 1280×800 points, the layout the CI tablet had
/// before, while the capture stays 1920×1200 pixels and Play still takes it.
///
/// Pixels are what the emulator rasterizes, so this costs nothing at boot, unlike
/// [`headless_panel`], which cuts pixels (and density with them) to keep a huge panel responsive
/// and holds the point size fixed. This is the opposite lever: hold the pixels, move the points.
fn set_panel_density(avd: &str, dpi: u32) {
    set_avd_config(avd, "hw.lcd.density", &dpi.to_string());
    // A halved panel records what to restore; keep that in step so a windowed boot comes back at
    // the density that was asked for rather than the profile's.
    if avd_config_path(avd)
        .and_then(|c| std::fs::read_to_string(c).ok())
        .is_some_and(|t| t.lines().any(|l| l.starts_with("day.lcd.fullDensity=")))
    {
        set_avd_config(avd, "day.lcd.fullDensity", &dpi.to_string());
    }
    crate::ops::status("Sizing", &format!("{avd}: {dpi} dpi"));
}

/// Every device profile id `avdmanager` knows, from its own listing (`id: 7 or "pixel_7"`).
/// Empty when the tool cannot be run, which leaves the caller's message shorter but still true.
fn device_profiles() -> Vec<String> {
    let Ok(out) = with_avd_home(&mut Command::new(cmdline_tool("avdmanager")))
        .env("ANDROID_HOME", day_toolchain::android_sdk_dir())
        .env("ANDROID_SDK_ROOT", day_toolchain::android_sdk_dir())
        .args(["list", "device"])
        .output()
    else {
        return Vec::new();
    };
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| l.trim().strip_prefix("id: "))
        .filter_map(|l| l.split_once(" or "))
        .map(|(_, name)| name.trim().trim_matches('"').to_string())
        .filter(|n| !n.is_empty())
        .collect()
}

/// Set one key in an AVD's `config.ini`, adding it when absent. True when the file changed.
/// Give the guest the memory its display needs. `avdmanager` copies a profile's `hw.ramSize`
/// verbatim, and the profiles size it for a phone: `pixel_tablet` boots with the same 2 GB as
/// `pixel_5` behind a 2560×1600 panel that costs three and a half times the pixels per surface,
/// and a smaller app heap. Headless under software GL, that guest froze whole (adbd included)
/// partway through a `WebView` page on CI (Day-Showcase's `pixel_tablet` leg, three runs, at a text
/// input or a script result, never twice at the same step): the shape of a guest thrashing, not
/// of a crash. Starving the same profile locally reproduces it. So a display past three million
/// pixels gets 4 GB and a 512 MB app heap unless the profile already grants more; an explicit
/// `ram` wins outright and leaves the heap alone.
fn size_guest_memory(avd: &str, ram: Option<u32>) {
    let Some(cfg) = avd_config_path(avd) else {
        return;
    };
    let Ok(text) = std::fs::read_to_string(&cfg) else {
        return;
    };
    let value = |key: &str| {
        text.lines()
            .filter_map(|l| l.split_once('='))
            .find(|(k, _)| k.trim() == key)
            .map(|(_, v)| v.trim().to_string())
    };
    let px = |key: &str| value(key).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
    let pixels = px("hw.lcd.width") * px("hw.lcd.height");
    let current = value("hw.ramSize").and_then(|v| parse_mb(&v)).unwrap_or(0);
    let Some(want) = wanted_guest_ram(pixels, current, ram) else {
        return;
    };
    if set_avd_config(avd, "hw.ramSize", &want.to_string()) {
        crate::ops::status(
            "Sizing",
            &format!("{avd}: {want} MB of guest RAM (hw.ramSize) for a {pixels}-pixel display"),
        );
    }
    if ram.is_none() {
        let heap = value("vm.heapSize").and_then(|v| parse_mb(&v)).unwrap_or(0);
        if heap < 512 {
            set_avd_config(avd, "vm.heapSize", "512M");
        }
    }
}

/// The guest RAM an AVD should boot with, in MB, or `None` to leave the profile's value alone:
/// an explicit size always; otherwise 4 GB for a display past three million pixels (a tablet)
/// when the profile grants less.
fn wanted_guest_ram(pixels: u64, current_mb: u32, explicit: Option<u32>) -> Option<u32> {
    match explicit {
        Some(mb) => Some(mb),
        None if pixels >= 3_000_000 && current_mb < 4096 => Some(4096),
        None => None,
    }
}

/// A `config.ini` size (`2G`, `2048`, `2048M`, `192M`) in MB.
fn parse_mb(v: &str) -> Option<u32> {
    let v = v.trim();
    if let Some(g) = v.strip_suffix(['G', 'g']) {
        return g.trim().parse::<u32>().ok().map(|n| n * 1024);
    }
    v.strip_suffix(['M', 'm']).unwrap_or(v).trim().parse().ok()
}

/// Present a headless AVD's panel at a size a software renderer can drive, without changing the
/// layout the guest lays out.
///
/// A headless boot has no GPU: every pixel the guest paints is rasterized on the host by
/// `SwiftShader` (`spawn_emulator`), and that cost scales with the panel. `pixel_tablet`'s
/// 2560×1600 is four million of them, 62% more than `pixel_5`, behind a display that is also
/// three times wider in layout units, so far more of the app is on screen at once. Day-Showcase's
/// tablet leg froze the whole guest, adbd included, on its Web view page in ten runs out of ten:
/// the page loads a live site, which lays out for a 1100-point-wide viewport there and paints a
/// screenful of megapixel images through that host rasterizer. The same AVD, the same flags and
/// the same runner carry Day-Rise's tablet walkthrough green, and Day-Showcase's own `pixel_5` leg
/// renders that page eight times a run, so the emulator is not broken and the app is not
/// crashing; the panel is more than a software renderer keeps up with.
///
/// So a headless panel past three million pixels is halved on both axes and in density. Density
/// carries the pixels-per-point ratio, so halving all three keeps the size in points identical:
/// 2560×1600 at 320 dpi becomes 1280×800 at 160 dpi, still a 1280×800-point tablet with the same
/// `smallestScreenWidthDp`, the same resource qualifiers and the same layout, at a quarter of the
/// pixels to rasterize. Screenshots come back at that size, which is the trade: a legible tablet
/// capture the run finishes, rather than a sharper one it never reaches.
///
/// Three million is the same line [`wanted_guest_ram`] draws between a phone and a tablet, so the
/// two rules agree on which is which; `pixel_5` (1080×2340) is below it and is left alone.
///
/// Halving costs a store listing its screenshots, which is why the app CI profiles now stay under
/// the line by choice rather than by luck: Google Play wants at least 1080 px on a screenshot's
/// short side, and a halved 2560×1600 tablet comes back at 1280×800. The shipped pair is
/// `pixel_7` (1080×2424) and `Nexus 7 2013` (1920×1200, 2.30 Mpx), both captured whole.
///
/// A windowed boot puts the panel back, so a developer who boots the same AVD to look at it gets
/// the profile's display. The profile's values are recorded under `day.lcd.full*` the first time
/// this shrinks one; the emulator ignores keys it does not know, and without them a restore would
/// have to re-read the device profile the AVD was cut from.
fn size_display(avd: &str, headless: bool) {
    let Some(cfg) = avd_config_path(avd) else {
        return;
    };
    let Ok(text) = std::fs::read_to_string(&cfg) else {
        return;
    };
    let num = |key: &str| {
        text.lines()
            .filter_map(|l| l.split_once('='))
            .find(|(k, _)| k.trim() == key)
            .and_then(|(_, v)| v.trim().parse::<u32>().ok())
    };
    let (Some(w), Some(h), Some(d)) = (
        num("hw.lcd.width"),
        num("hw.lcd.height"),
        num("hw.lcd.density"),
    ) else {
        return;
    };
    // What the profile asks for: the recorded full panel when this AVD has been shrunk before,
    // otherwise whatever it carries now.
    let full = match (
        num("day.lcd.fullWidth"),
        num("day.lcd.fullHeight"),
        num("day.lcd.fullDensity"),
    ) {
        (Some(fw), Some(fh), Some(fd)) => (fw, fh, fd),
        _ => (w, h, d),
    };
    let want = if headless {
        headless_panel(full).unwrap_or(full)
    } else {
        full
    };
    if want == (w, h, d) {
        return;
    }
    if want != full {
        // Record before shrinking, so the windowed boot after this one has something to restore.
        set_avd_config(avd, "day.lcd.fullWidth", &full.0.to_string());
        set_avd_config(avd, "day.lcd.fullHeight", &full.1.to_string());
        set_avd_config(avd, "day.lcd.fullDensity", &full.2.to_string());
    }
    set_avd_config(avd, "hw.lcd.width", &want.0.to_string());
    set_avd_config(avd, "hw.lcd.height", &want.1.to_string());
    set_avd_config(avd, "hw.lcd.density", &want.2.to_string());
    let verb = if want == full { "Restoring" } else { "Sizing" };
    crate::ops::status(
        verb,
        &format!(
            "{avd}: {}x{} at {} dpi ({}x{} points)",
            want.0,
            want.1,
            want.2,
            want.0 * 160 / want.2,
            want.1 * 160 / want.2,
        ),
    );
}

/// The panel a headless boot should present, or `None` to keep the profile's: both axes and the
/// density halved while the display is past three million pixels, which holds the size in points.
///
/// An odd density cannot be halved without moving the point size, so such a panel is left alone
/// rather than laid out slightly differently from the device it names.
fn headless_panel((w, h, d): (u32, u32, u32)) -> Option<(u32, u32, u32)> {
    let (mut w, mut h, mut d) = (w, h, d);
    let mut cut = false;
    while u64::from(w) * u64::from(h) > 3_000_000
        && d >= 2
        && d % 2 == 0
        && w % 2 == 0
        && h % 2 == 0
    {
        (w, h, d) = (w / 2, h / 2, d / 2);
        cut = true;
    }
    cut.then_some((w, h, d))
}

fn set_avd_config(avd: &str, key: &str, value: &str) -> bool {
    let Some(cfg) = avd_config_path(avd) else {
        return false;
    };
    let Ok(text) = std::fs::read_to_string(&cfg) else {
        return false;
    };
    let mut seen = false;
    let mut out: Vec<String> = text
        .lines()
        .map(|line| match line.split_once('=') {
            Some((k, _)) if k.trim() == key => {
                seen = true;
                format!("{key}={value}")
            }
            _ => line.to_string(),
        })
        .collect();
    if !seen {
        out.push(format!("{key}={value}"));
    }
    let mut body = out.join("\n");
    body.push('\n');
    if body == text {
        return false;
    }
    std::fs::write(&cfg, body).is_ok()
}

/// Where an AVD keeps its `config.ini`, following the `.ini` pointer when there is one.
fn avd_config_path(avd: &str) -> Option<std::path::PathBuf> {
    for home in avd_homes() {
        // The `.ini` beside the directory is a pointer: it carries `path=`, and an AVD created
        // under a relocated home does not sit next to it.
        if let Ok(ini) = std::fs::read_to_string(home.join(format!("{avd}.ini")))
            && let Some(dir) = ini.lines().find_map(|l| {
                l.strip_prefix("path=")
                    .map(|p| std::path::PathBuf::from(p.trim()))
            })
        {
            return Some(dir.join("config.ini"));
        }
        let guess = home.join(format!("{avd}.avd")).join("config.ini");
        if guess.is_file() {
            return Some(guess);
        }
    }
    None
}

// ── Android emulator control ─────────────────────────────────────────────────────────────────

/// The SDK's `emulator` binary, or the bare name when the SDK layout does not have it.
fn emulator_bin() -> String {
    let exe = if cfg!(windows) {
        "emulator.exe"
    } else {
        "emulator"
    };
    let bin = day_toolchain::android_sdk_dir().join("emulator").join(exe);
    if bin.is_file() {
        bin.display().to_string()
    } else {
        exe.to_string()
    }
}

/// An SDK command-line tool (`avdmanager`, `sdkmanager`).
///
/// `cmdline-tools/latest` first, then any other versioned directory, then PATH: the three places
/// it lands across a CI image (which installs `latest`), a Homebrew install (PATH only), and an
/// Android Studio one (a versioned directory).
fn cmdline_tool(name: &str) -> String {
    let base = day_toolchain::android_sdk_dir().join("cmdline-tools");
    let exe = if cfg!(windows) {
        format!("{name}.bat")
    } else {
        name.to_string()
    };
    let latest = base.join("latest").join("bin").join(&exe);
    if latest.is_file() {
        return latest.display().to_string();
    }
    if let Ok(dirs) = std::fs::read_dir(&base) {
        let mut found: Vec<std::path::PathBuf> = dirs
            .flatten()
            .map(|e| e.path().join("bin").join(&exe))
            .filter(|p| p.is_file())
            .collect();
        found.sort();
        if let Some(p) = found.pop() {
            return p.display().to_string();
        }
    }
    exe
}

const ADB_PROBE_TIMEOUT: Duration = Duration::from_secs(5);
/// Starting the adb server, which the first adb call on a fresh machine (a new CI runner) has to
/// do, takes longer than a probe of a running one.
const ADB_SERVER_START_TIMEOUT: Duration = Duration::from_secs(30);
const ANDROID_BOOT_TIMEOUT: Duration = Duration::from_secs(600);

/// Read a short ADB reply. A successful empty property is distinct from a missing reply.
fn adb_query(cmd: &mut Command, what: &str, limit: Duration) -> Result<String, CliError> {
    if limit.is_zero() {
        return Err(CliError::failure(format!("{what}: deadline expired")));
    }
    let output = crate::ops::try_output_within(cmd, limit)
        .map_err(|e| {
            let hint = if e.kind() == std::io::ErrorKind::NotFound {
                ". Install Android SDK platform-tools or set ANDROID_HOME to their SDK"
            } else {
                ""
            };
            CliError::failure(format!(
                "{what} ({}): {e}{hint}",
                cmd.get_program().to_string_lossy()
            ))
        })?
        .ok_or_else(|| CliError::failure(format!("{what} timed out")))?;
    if !output.status.success() {
        return Err(CliError::failure(format!(
            "{what} failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

/// Serials from `adb devices`, including devices that are still offline.
fn listed_serials(output: &str) -> impl Iterator<Item = &str> {
    output
        .lines()
        .skip(1)
        .filter_map(|line| line.split_whitespace().next())
}

fn android_serials() -> Result<Vec<String>, CliError> {
    // Once per process, with its own deadline, so the probe below never pays for the start. A
    // failure here is left for `adb devices` to report in its own words.
    static SERVER: std::sync::Once = std::sync::Once::new();
    SERVER.call_once(|| {
        let _ = crate::ops::try_output_within(
            Command::new(day_toolchain::adb_bin()).arg("start-server"),
            ADB_SERVER_START_TIMEOUT,
        );
    });
    let output = adb_query(
        Command::new(day_toolchain::adb_bin()).arg("devices"),
        "adb devices",
        ADB_PROBE_TIMEOUT,
    )?;
    Ok(listed_serials(&output).map(str::to_owned).collect())
}

/// An emulator console port nothing is using, so the serial is known before the emulator starts.
///
/// Letting the emulator pick means discovering its serial afterwards by diffing `adb devices`,
/// which races every other emulator on the machine, and a developer's Mac usually has one. Ports
/// are even and start at 5554 (`emulator-5554`), the odd port beside each being the adb channel.
fn free_emulator_port(serials: &[String]) -> u16 {
    let busy: Vec<u16> = serials
        .iter()
        .filter_map(|s| s.strip_prefix("emulator-")?.parse().ok())
        .collect();
    (5554..=5584)
        .step_by(2)
        .find(|p| !busy.contains(p))
        .unwrap_or(5554)
}

/// Which AVD a running emulator is, via its console (`adb emu avd name`): `Some(name)` when the
/// console answers, `None` when nothing is listening behind the entry (adb exits at once with
/// "Connection refused", as for the stale `offline` entry an emulator that crashed leaves), and an
/// error when the console does not answer in time, which a frozen emulator does.
fn avd_of_serial(serial: &str) -> Result<Option<String>, CliError> {
    let what = format!("adb -s {serial} emu avd name");
    let output = crate::ops::try_output_within(
        Command::new(day_toolchain::adb_bin()).args(["-s", serial, "emu", "avd", "name"]),
        ADB_PROBE_TIMEOUT,
    )
    .map_err(|e| CliError::failure(format!("{what}: {e}")))?
    .ok_or_else(|| {
        CliError::failure(format!(
            "{what} timed out after {}s",
            ADB_PROBE_TIMEOUT.as_secs()
        ))
    })?;
    if !output.status.success() {
        return Ok(None);
    }
    // Two lines: the name, then "OK".
    Ok(String::from_utf8_lossy(&output.stdout)
        .lines()
        .next()
        .map(|line| line.trim().to_owned())
        .filter(|name| !name.is_empty()))
}

/// The serial of the emulator running `avd`, if one is. An emulator whose console does not
/// answer in time could be that AVD, so the lookup refuses rather than guess: guessing "not
/// running" starts a second copy, and the two then fight over the app, the screenshots and the
/// adb default device. Every other emulator is asked first, and an entry with nothing behind it
/// is skipped.
fn running_avd(serials: &[String], avd: &str) -> Result<Option<String>, CliError> {
    running_avd_with(serials, avd, avd_of_serial)
}

/// [`running_avd`] over the console lookup `avd_of`.
fn running_avd_with(
    serials: &[String],
    avd: &str,
    avd_of: impl Fn(&str) -> Result<Option<String>, CliError>,
) -> Result<Option<String>, CliError> {
    let mut unanswered = None;
    for serial in serials.iter().filter(|s| s.starts_with("emulator-")) {
        match avd_of(serial) {
            Ok(Some(name)) if name == avd => return Ok(Some(serial.clone())),
            Ok(_) => {}
            Err(e) => unanswered = Some((serial, e)),
        }
    }
    match unanswered {
        None => Ok(None),
        Some((serial, e)) => Err(CliError::failure(format!(
            "{e}. {serial} may be {avd} frozen, so day will not guess whether {avd} is running. \
             Stop it with `adb -s {serial} emu kill` (or end its emulator process if that \
             hangs too), then run this again"
        ))),
    }
}

/// Where an emulator's output is kept, so a boot that never completes can be explained.
fn emulator_log_path(avd: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!("day-emulator-{avd}.log"))
}

/// Start an emulator on a known console port, keeping its output.
///
/// The output used to go to `/dev/null`, which threw away the one thing that explains a boot that
/// never finishes ("no accelerator", a bad GPU mode, a corrupt AVD). It goes to a log file
/// instead, whose path is printed, and the child handle comes back so the wait can notice the
/// emulator exiting rather than sitting out its whole timeout waiting for a device that will
/// never appear.
/// The system image `avd` boots from, when its configuration names one that is not installed.
///
/// An AVD outlives its image: removing the image from Android Studio's SDK Manager, or moving
/// to a fresh SDK, leaves the AVD listed and bootable-looking. The emulator then exits at once
/// with `Cannot find AVD system path. Please define ANDROID_SDK_ROOT`, which blames the SDK
/// location for what is a missing package. Returns the `sdkmanager` package id to install.
fn missing_avd_image(avd: &str) -> Option<String> {
    let config = std::fs::read_to_string(avd_config_path(avd)?).ok()?;
    let sysdir = config.lines().find_map(|l| {
        let (k, v) = l.split_once('=')?;
        (k.trim() == "image.sysdir.1").then(|| v.trim().trim_end_matches(['/', '\\']).to_string())
    })?;
    if day_toolchain::android_sdk_dir().join(&sysdir).is_dir() {
        return None;
    }
    // `system-images/android-34/google_apis/x86_64` → `system-images;android-34;google_apis;x86_64`.
    Some(sysdir.replace(['/', '\\'], ";"))
}

/// The `-gpu` mode a headless emulator starts with: `DAY_EMULATOR_GPU` when it is set (one of
/// the emulator's own `-gpu` values, such as `swangle_indirect`), else `swiftshader_indirect`.
fn headless_gpu() -> String {
    std::env::var("DAY_EMULATOR_GPU")
        .ok()
        .map(|mode| mode.trim().to_owned())
        .filter(|mode| !mode.is_empty())
        .unwrap_or_else(|| "swiftshader_indirect".to_owned())
}

/// A `restart` appends to the log rather than replacing it: the first boot's record is the only
/// account of the run that froze, and a CI job uploads the one file.
fn spawn_emulator(
    avd: &str,
    port: u16,
    headless: bool,
    restart: bool,
) -> Result<std::process::Child, CliError> {
    if let Some(pkg) = missing_avd_image(avd) {
        let sdk = day_toolchain::android_sdk_dir();
        let install = match day_toolchain::android_sdkmanager() {
            Some(sm) => format!(
                "`{} --sdk_root={} --install \"{pkg}\"`",
                sm.display(),
                sdk.display()
            ),
            None => format!(
                "`sdkmanager --sdk_root={} --install \"{pkg}\"` (install the SDK's \
                 Command-line Tools first, from Android Studio's SDK Manager)",
                sdk.display()
            ),
        };
        return Err(CliError::failure(format!(
            "AVD {avd} boots from {pkg}, which is not installed in {}. Install it from Android \
             Studio (Settings ▸ Languages & Frameworks ▸ Android SDK ▸ SDK Platforms, with \
             \"Show Package Details\"), or run {install}",
            sdk.display()
        )));
    }
    let log = emulator_log_path(avd);
    let sink = if restart {
        use std::io::Write;
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log)
            .and_then(|mut f| {
                writeln!(
                    f,
                    "\n--- day restarted this emulator: its guest stopped answering adb ---"
                )
                .map(|()| f)
            })
    } else {
        std::fs::File::create(&log)
    }
    .map_err(|e| CliError::failure(format!("{}: {e}", log.display())))?;
    let errs = sink
        .try_clone()
        .map_err(|e| CliError::failure(format!("{}: {e}", log.display())))?;
    let mut cmd = Command::new(emulator_bin());
    with_avd_home(&mut cmd).args(["-avd", avd, "-port", &port.to_string()]);
    if headless {
        // `swiftshader_indirect` rather than the default `auto`: a runner has no GPU, and auto
        // picks host acceleration and then fails to initialize.
        //
        // Not `swangle_indirect`, which was tried here and reverted (2026-09-08). It does cure
        // the guest freeze it was brought in for (Day-Showcase's walkthrough drawing the
        // composed color picker on a 420 dpi panel, where the legacy translator this selects on
        // Linux hangs the whole guest, adbd included), but it costs more than it is worth: the
        // same eight walkthrough variants take 28.5 minutes through swangle against 13.8 through
        // this, on every Android leg of every app. Two times the wall clock also stretches the
        // gap a walkthrough leaves between a step and its assertion, which tipped a transport
        // race the Showcase's script already documents. The freeze belonged to one shape in
        // one panel and was fixed there instead (day-piece-colorpicker's strips).
        //
        // Vulkan off as well. With it on, the host renderer answers the guest's Vulkan through
        // SwiftShader too, and a WebView's GPU process probing it on a tablet-sized surface
        // (2560x1600) hung the whole guest, adbd included, every run of Day-Showcase's
        // pixel_tablet leg, at the first paint of the Web view page; the emulator's log ends at
        // "Created VkInstance". The phone leg survived on the same image because its WebView
        // stayed on the GL translator. Off, the guest answers `cpuvulkan` with nothing and every
        // renderer takes the GL path, which is what a headless screenshot run wants anyway.
        //
        // The guest's hardware video decoder off too. With `HardwareDecoder` on, the guest's
        // MediaCodec hands H.264/HEVC/VP9 to the host (`androidboot.qemu.hwcodec.*`), where
        // the emulator tries NVIDIA's cuvid, fails on a runner without a GPU, and falls back
        // to its bundled ffmpeg. With Vulkan already off, Day-Showcase's pixel_tablet leg still
        // hung the whole guest at the Web view page (the WebView's media pipeline probing the
        // decoders), and its emulator log ended in exactly that fallback ("dlopen libcuda.so
        // failed", then "[h264] no frame!"), twice in a row on the same page. Off, the guest
        // keeps its own software codecs and the host never sees a frame; a headless screenshot
        // run plays no video it needs decoded fast.
        //
        // `DAY_EMULATOR_GPU` picks another mode for one job, and the conformance leg uses it to
        // take `swangle_indirect`. That suite hit another failure in the legacy translator
        // (day CI runs 44922159705 and 44942300802, 2026-11-21): the pixel_5 leg's
        // emulator process exited, with nothing in its log and nothing in the guest's crash
        // buffer, at the same point of both runs, while the surface cases drew their gradient,
        // named-corner and shadow fills. The same suite passes on swangle, and it is short
        // enough that swangle's cost does not matter there; the walkthrough legs keep this one.
        let gpu = headless_gpu();
        if gpu != "swiftshader_indirect" {
            crate::ops::status("Rendering", &format!("with -gpu {gpu} (DAY_EMULATOR_GPU)"));
        }
        cmd.args([
            "-no-window",
            "-gpu",
            gpu.as_str(),
            "-feature",
            "-Vulkan",
            "-feature",
            "-HardwareDecoder",
            "-noaudio",
            "-no-boot-anim",
            "-no-snapshot",
        ]);
    }
    crate::ops::status("Logging", &format!("emulator output to {}", log.display()));
    // Detached from our stdio but not from us: the emulator outlives this command, which is what
    // `day launch` expects to find later, while the handle lets the wait below watch it.
    //
    // In a process group of its own as well. A restart is spawned from `day launch`, which a
    // developer ends with Ctrl-C, and the terminal delivers that to the whole foreground group:
    // the emulator would go down with the walkthrough it was restarted to serve.
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::from(sink))
        .stderr(std::process::Stdio::from(errs))
        .spawn()
        .map_err(|e| {
            CliError::failure(format!(
                "could not start the Android emulator ({e}) — is the SDK\'s emulator/ on PATH, or \
                 ANDROID_HOME set?"
            ))
        })
}

/// Restart an emulator that `day devices boot` started and whose guest has stopped answering.
///
/// A headless guest on a CI runner can freeze with nothing in the emulator's log: Day-Showcase's
/// `medium_tablet` leg passed every step of every variant up to the network script's third, then
/// adbd went silent at the next install and `adb reconnect` only took the device off the list
/// (2026-10-16). Nothing on the adb side brings such a guest back, so this does what a person
/// would: stop that emulator and boot the same AVD on the same console port, which keeps the
/// serial every later command was given. The orientation the AVD was set up with is applied
/// again, and the system dialogs quieted, as `day devices boot` does.
///
/// Only an emulator day booted is touched, recognized by the `-avd`/`-port` command line
/// [`spawn_emulator`] gives it and the log beside it. Anyone else's emulator is theirs to restart.
pub(crate) fn restart_emulator(serial: &str) -> Result<(), String> {
    let port: u16 = serial
        .strip_prefix("emulator-")
        .and_then(|p| p.parse().ok())
        .ok_or_else(|| format!("{serial} is not an emulator"))?;
    let ps = Command::new("ps")
        .args(["-ax", "-o", "pid=,command="])
        .output()
        .map_err(|e| format!("could not list processes ({e})"))?;
    let (avd, headless, pids) = emulator_processes(&String::from_utf8_lossy(&ps.stdout), port)
        .ok_or_else(|| format!("no emulator process holds console port {port}"))?;
    if !emulator_log_path(&avd).is_file() {
        return Err(format!(
            "{serial} ({avd}) was not started by `day devices boot`"
        ));
    }
    crate::ops::status(
        "Restarting",
        &format!("emulator {avd} as {serial}: its guest stopped answering adb"),
    );
    stop_processes(&pids);
    let mut child = spawn_emulator(&avd, port, headless, true).map_err(|e| e.to_string())?;
    wait_for_android_boot(
        &day_toolchain::adb_bin(),
        serial,
        ANDROID_BOOT_TIMEOUT,
        &avd,
        Some(&mut child),
    )
    .map_err(|e| e.to_string())?;
    crate::mobile::quiet_system_dialogs(serial);
    if let Some(orientation) = avd_config_value(&avd, "hw.initialOrientation") {
        rotate_android(serial, &orientation).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// The AVD, whether it runs headless, and every pid of the emulator on console `port`, from a
/// `ps -o pid=,command=` listing. Every pid, because the SDK's `emulator` launcher can stay
/// alive beside the `qemu-system-*` it started, with the same arguments; the crash handler and
/// netsimd it also starts carry no `-port` and are not matched.
fn emulator_processes(ps: &str, port: u16) -> Option<(String, bool, Vec<u32>)> {
    let port = port.to_string();
    let mut found: Option<(String, bool, Vec<u32>)> = None;
    for line in ps.lines() {
        let mut words = line.split_whitespace();
        let Some(pid) = words.next().and_then(|w| w.parse::<u32>().ok()) else {
            continue;
        };
        let args: Vec<&str> = words.collect();
        let after = |flag: &str| args.windows(2).find(|w| w[0] == flag).map(|w| w[1]);
        if after("-port") != Some(port.as_str()) {
            continue;
        }
        let Some(avd) = after("-avd") else {
            continue;
        };
        let entry = found
            .get_or_insert_with(|| (avd.to_string(), args.contains(&"-no-window"), Vec::new()));
        entry.2.push(pid);
    }
    found
}

/// Stop `pids`: a polite signal first, then, for a process still there after ten seconds, one
/// it cannot refuse. A frozen guest's host process usually still exits on the first.
fn stop_processes(pids: &[u32]) {
    let signal = |sig: &str| {
        let _ = Command::new("kill")
            .arg(sig)
            .args(pids.iter().map(u32::to_string))
            .stderr(std::process::Stdio::null())
            .status();
    };
    let alive = || {
        pids.iter().any(|pid| {
            Command::new("kill")
                .args(["-0", &pid.to_string()])
                .stderr(std::process::Stdio::null())
                .status()
                .is_ok_and(|s| s.success())
        })
    };
    signal("-TERM");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while alive() && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
    if alive() {
        signal("-KILL");
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
}

/// One `key=value` from an AVD's `config.ini`.
fn avd_config_value(avd: &str, key: &str) -> Option<String> {
    let text = std::fs::read_to_string(avd_config_path(avd)?).ok()?;
    text.lines().find_map(|line| {
        let (k, v) = line.split_once('=')?;
        (k.trim() == key)
            .then(|| v.trim().to_string())
            .filter(|v| !v.is_empty())
    })
}

/// The last few lines of an emulator log, for an error that has to say why.
fn emulator_log_tail(avd: &str, lines: usize) -> String {
    let path = emulator_log_path(avd);
    match std::fs::read_to_string(&path) {
        Ok(text) if !text.trim().is_empty() => {
            let tail: Vec<&str> = text.lines().rev().take(lines).collect();
            format!(
                "\n{} says:\n  {}",
                path.display(),
                tail.into_iter().rev().collect::<Vec<_>>().join("\n  ")
            )
        }
        _ => format!("\n({} is empty)", path.display()),
    }
}

/// The tail of every emulator log `day devices boot` has written on this machine, newest first,
/// as `(path, last lines)`, for a post-mortem that has to say what the emulator was doing.
///
/// Read from the host, never through adb: the case this serves is a device that stopped
/// answering, where every adb call costs its whole timeout and returns nothing. The emulator's
/// output is the one record that survives that: a wedged renderer, an exited QEMU, a host that ran
/// out of something all say so here and nowhere the guest can be asked.
/// Every emulator log on this host, newest first, as (path, opening, tail): the first `head`
/// lines that describe the boot (the RAM the emulator settled on, its cores, GPU mode and
/// feature overrides) and the last `tail` lines, which say what it was doing when it stopped.
/// Both, because a freeze that only the last lines describe is a freeze whose configuration
/// stays a guess.
pub(crate) fn emulator_log_excerpts(
    head: usize,
    tail: usize,
) -> Vec<(std::path::PathBuf, String, String)> {
    emulator_log_tails(tail)
        .into_iter()
        .map(|(path, t)| {
            let opening = std::fs::read_to_string(&path).map_or_default(|text| {
                text.lines()
                    .filter(|l| {
                        let l = l.to_ascii_lowercase();
                        l.contains("ram size")
                            || l.contains("ramsize")
                            || l.contains("core")
                            || l.contains("gpu")
                            || l.contains("gles_mode")
                            || l.contains("feature")
                            || l.contains("accel")
                            || l.contains("emulator version")
                    })
                    .take(head)
                    .collect::<Vec<_>>()
                    .join("\n")
            });
            (path, opening, t)
        })
        .collect()
}

pub(crate) fn emulator_log_tails(lines: usize) -> Vec<(std::path::PathBuf, String)> {
    let Ok(entries) = std::fs::read_dir(std::env::temp_dir()) else {
        return Vec::new();
    };
    #[expect(
        clippy::case_sensitive_file_extension_comparisons,
        reason = "matches the lowercase `day-emulator-*.log` names this CLI writes"
    )]
    let mut logs: Vec<(std::path::PathBuf, std::time::SystemTime)> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("day-emulator-") && n.ends_with(".log"))
        })
        .filter_map(|p| {
            let modified = std::fs::metadata(&p).and_then(|m| m.modified()).ok()?;
            Some((p, modified))
        })
        .collect();
    logs.sort_by_key(|(_, modified)| std::cmp::Reverse(*modified));
    logs.into_iter()
        .filter_map(|(path, _)| {
            let text = std::fs::read_to_string(&path).ok()?;
            let tail: Vec<&str> = text.lines().rev().take(lines).collect();
            let tail = tail.into_iter().rev().collect::<Vec<_>>().join("\n");
            (!tail.trim().is_empty()).then_some((path, tail))
        })
        .collect()
}

/// One orientation query or settings change, trimmed. A stalled device also returns `None`.
fn adb_shell(serial: &str, args: &[&str]) -> Option<String> {
    adb_query(
        Command::new(day_toolchain::adb_bin())
            .args(["-s", serial, "shell"])
            .args(args),
        "adb shell",
        ADB_PROBE_TIMEOUT,
    )
    .ok()
}

/// Block until the emulator has finished booting or the shared probe deadline expires.
///
/// `sys.boot_completed` is the only property worth waiting on: `adb wait-for-device` returns as
/// soon as adbd answers, which is minutes before the launcher exists, and installing into that
/// window fails in ways that read as a broken app. `init.svc.bootanim` is checked too because a
/// device reports `boot_completed` while the boot animation still owns the screen, and a capture
/// taken then is of the animation.
///
/// The wait reports as it goes, because the silent version was unreadable where it mattered: a CI
/// job printed "Waiting …" and then nothing for ten minutes, and the log said nothing about
/// whether adb had ever seen the device, what the properties read, or whether the emulator was
/// still alive. Every 15s it prints one line (every poll under `--verbose`), and it watches the
/// emulator process itself: an emulator that has exited will never boot, so waiting out the
/// remaining timeout only delays a failure whose cause is already in the log.
fn wait_for_android_boot(
    adb: &str,
    serial: &str,
    timeout: Duration,
    avd: &str,
    mut child: Option<&mut std::process::Child>,
) -> Result<(), CliError> {
    let started = Instant::now();
    let deadline = started + timeout;
    let secs = timeout.as_secs();
    let budget = || {
        deadline
            .saturating_duration_since(Instant::now())
            .min(ADB_PROBE_TIMEOUT)
    };
    adb_query(Command::new(adb).arg("version"), "adb version", budget())?;
    let shell = |args: &[&str]| {
        adb_query(
            Command::new(adb).args(["-s", serial, "shell"]).args(args),
            "adb shell",
            budget(),
        )
        .ok()
    };
    crate::ops::status(
        "Waiting",
        &format!("{serial} to finish booting (up to {secs}s)"),
    );
    let mut last_report = started;
    let mut last_line = String::from("no boot observation");
    while Instant::now() < deadline {
        // If the emulator died, nothing else is worth waiting for.
        if let Some(c) = child.as_deref_mut()
            && let Ok(Some(status)) = c.try_wait()
        {
            return Err(CliError::failure(format!(
                "the emulator exited ({status}) after {}s without booting.{}",
                started.elapsed().as_secs(),
                emulator_log_tail(avd, 20)
            )));
        }
        let devices = adb_query(Command::new(adb).arg("devices"), "adb devices", budget());
        let listed = devices.as_deref().map_or("unavailable", |text| {
            if listed_serials(text).any(|s| s == serial) {
                "yes"
            } else {
                "no"
            }
        });
        let booted = shell(&["getprop", "sys.boot_completed"]);
        let anim = shell(&["getprop", "init.svc.bootanim"]);
        if booted.as_deref() == Some("1") && anim.as_deref().is_some_and(|v| v != "running") {
            crate::ops::status(
                "Booted",
                &format!("{serial} in {}s", started.elapsed().as_secs()),
            );
            // What the guest got: the facts a post-mortem needs and cannot ask a frozen guest
            // for later. A tablet AVD that boots with a phone's RAM behind a 2560×1600 panel
            // looks exactly like a healthy one until it stops answering.
            let mem = shell(&["grep", "MemTotal", "/proc/meminfo"])
                .unwrap_or_default()
                .split_whitespace()
                .nth(1)
                .and_then(|kb| kb.parse::<u64>().ok())
                .map_or_else(
                    || "RAM unknown".into(),
                    |kb| format!("{} MB RAM", kb / 1024),
                );
            let cpus = shell(&["nproc"]).unwrap_or_else(|| "unknown".into());
            let size = shell(&["wm", "size"]).unwrap_or_else(|| "screen size unknown".into());
            crate::ops::status(
                "Guest",
                &format!(
                    "{mem}, {} cpu(s), {}",
                    cpus.trim(),
                    size.trim()
                        .strip_prefix("Physical size: ")
                        .unwrap_or(size.trim())
                ),
            );
            return Ok(());
        }
        // One line per interval, and only when it says something new or the interval elapsed:
        // a wall of identical lines is as unreadable as silence.
        let property = |value: Option<String>| {
            value.map_or_else(|| "unavailable".into(), |s| format!("{s:?}"))
        };
        let line = format!(
            "adb sees it: {listed}, sys.boot_completed={}, bootanim={}",
            property(booted),
            property(anim)
        );
        // Every poll under `--verbose`; otherwise on a state change (which is the interesting
        // moment) or every 15s, so a long wait still shows it is alive.
        let due = last_report.elapsed() >= Duration::from_secs(15);
        if crate::ops::verbose() || due || line != last_line {
            crate::ops::status(
                "Booting",
                &format!("{}s elapsed — {line}", started.elapsed().as_secs()),
            );
            last_report = Instant::now();
            last_line = line;
        }
        std::thread::sleep(
            Duration::from_secs(2).min(deadline.saturating_duration_since(Instant::now())),
        );
    }
    Err(CliError::failure(format!(
        "{serial} did not finish booting within {secs}s. Last seen: {last_line}.{}",
        emulator_log_tail(avd, 20)
    )))
}

/// Turn an emulator's display to `orientation`, and confirm by the shape it ends up.
///
/// Two things here were each measured being wrong the obvious way.
///
/// `user_rotation` counts quarter-turns from the device's natural orientation, and that differs
/// per device: a phone is born portrait, a tablet landscape. On the `pixel_tablet` measured here
/// `user_rotation=0` is landscape (2560x1600) and `1` is portrait, the exact opposite of a phone.
/// So the target is derived from the natural size rather than assumed, and every check asks what
/// shape the display now is, never what number it holds.
///
/// And the window manager is asked, not the settings provider. Writing
/// `settings put system user_rotation` is only a request: the foreground app still decides, so on
/// a phone the portrait-locked launcher snapped straight back and the write reported success
/// against a display that had already reverted: a false pass, and the app kept portrait even
/// after it started. `cmd window fixed-to-user-rotation enabled` takes that decision away from the
/// app, and `cmd window user-rotation lock N` is absolute, so both form factors land where they
/// were told. The settings path stays as a fallback for an image whose `cmd window` predates
/// those subcommands.
fn rotate_android(serial: &str, orientation: &str) -> Result<(), CliError> {
    let want_landscape = match orientation.trim().to_ascii_lowercase().as_str() {
        "portrait" | "portrait-upside-down" => false,
        "landscape" | "landscape-left" | "landscape-right" => true,
        // Hand rotation back to the sensor: undo a pin a capture run left behind (it lives in
        // the AVD's data and survives a reboot), so turning the emulator turns the app.
        "auto" => {
            crate::ops::status("Orienting", &format!("{serial} to follow the device"));
            adb_shell(
                serial,
                &["cmd", "window", "fixed-to-user-rotation", "default"],
            );
            adb_shell(serial, &["cmd", "window", "user-rotation", "free"]);
            adb_shell(
                serial,
                &["settings", "put", "system", "accelerometer_rotation", "1"],
            );
            return Ok(());
        }
        other => {
            return Err(CliError::usage(format!(
                "unknown orientation {other:?} — portrait, landscape or auto"
            )));
        }
    };
    let natural_landscape = android_natural_landscape(serial).ok_or_else(|| {
        CliError::failure(format!(
            "could not read {serial}'s screen size (`adb -s {serial} shell wm size`)"
        ))
    })?;
    // Quarter-turns from natural. A device already the right shape at rest needs none.
    let want: u8 = u8::from(want_landscape != natural_landscape);
    crate::ops::status("Orienting", &format!("{serial} to {orientation}"));
    // Landscape when the display sits an even number of quarter-turns from a landscape natural
    // orientation, and so on: the shape, not the number.
    let facing = |r: u8| r.is_multiple_of(2) == natural_landscape;
    let mut stable = 0;
    for attempt in 1..=20 {
        adb_shell(
            serial,
            &["cmd", "window", "fixed-to-user-rotation", "enabled"],
        );
        let locked = adb_shell(
            serial,
            &["cmd", "window", "user-rotation", "lock", &want.to_string()],
        )
        .is_some_and(|o| !o.contains("Unknown command") && !o.contains("Error"));
        if !locked {
            // Older image: no `cmd window user-rotation`. Auto-rotate off first, or Android keeps
            // the sensor as the authority and offers a rotate button in the navigation bar, which
            // then sits in every capture.
            adb_shell(
                serial,
                &["settings", "put", "system", "accelerometer_rotation", "0"],
            );
            adb_shell(
                serial,
                &[
                    "settings",
                    "put",
                    "system",
                    "user_rotation",
                    &want.to_string(),
                ],
            );
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
        if android_rotation(serial).map(facing) == Some(want_landscape) {
            // Hold it before believing it: a device still finishing boot, or one whose launcher
            // is portrait-locked, agrees once and then reverts. Two agreements a second apart is
            // what tells a real turn from a bounce.
            stable += 1;
            if stable == 2 {
                return Ok(());
            }
            std::thread::sleep(std::time::Duration::from_secs(1));
            continue;
        }
        stable = 0;
        if attempt == 20 {
            return Err(CliError::failure(format!(
                "{serial} would not stay turned to {orientation}: it reports rotation {:?} \
                 against a natural orientation of {}",
                android_rotation(serial),
                if natural_landscape {
                    "landscape"
                } else {
                    "portrait"
                }
            )));
        }
    }
    Ok(())
}

/// Whether the device's natural (unrotated) screen is wider than it is tall.
///
/// `wm size` reports the physical panel, which does not move when the display rotates; that is
/// exactly why it is the right thing to compare a rotation against.
fn android_natural_landscape(serial: &str) -> Option<bool> {
    let out = adb_shell(serial, &["wm", "size"])?;
    let line = out.lines().find(|l| l.contains("Physical size:"))?;
    let (w, h) = line.rsplit_once(':')?.1.trim().split_once('x')?;
    Some(w.trim().parse::<u32>().ok()? > h.trim().parse::<u32>().ok()?)
}

/// The display's current rotation as 0/1/2/3, read from the window manager.
fn android_rotation(serial: &str) -> Option<u8> {
    let out = adb_shell(serial, &["dumpsys", "window", "displays"])?;
    let named = |v: &str| match v.trim_end_matches(',') {
        "ROTATION_0" | "0" => Some(0),
        "ROTATION_90" | "1" => Some(1),
        "ROTATION_180" | "2" => Some(2),
        "ROTATION_270" | "3" => Some(3),
        _ => None,
    };
    // `mCurrentRotation=ROTATION_90` on modern Android; older images spell it `rotation=1`.
    for line in out.lines() {
        if let Some(i) = line.find("mCurrentRotation=") {
            let v = line[i + "mCurrentRotation=".len()..]
                .split_whitespace()
                .next()
                .unwrap_or_default();
            return named(v);
        }
    }
    if let Some(r) = out
        .split_whitespace()
        .find_map(|w| named(w.strip_prefix("rotation=")?))
    {
        return Some(r);
    }
    // API 24 prints NEITHER: its `dumpsys window displays` carries no rotation at all, so the
    // orientation check could never be satisfied and `day devices boot --orientation portrait`
    // failed after twenty tries on a device that was already portrait. `dumpsys display` has it
    // there as `mCurrentOrientation=<n>` — the display's current rotation, which is the same
    // quantity under another name. Measured on a `system-images;android-24;google_apis` emulator.
    let out = adb_shell(serial, &["dumpsys", "display"])?;
    out.lines().find_map(|line| {
        let i = line.find("mCurrentOrientation=")?;
        named(
            line[i + "mCurrentOrientation=".len()..]
                .split_whitespace()
                .next()?,
        )
    })
}

/// Point an AVD at a hardware keyboard, so the keys typed on this machine reach the app.
///
/// A no-op when the AVD already says `hw.keyboard=yes` (every AVD Android Studio made) or when
/// its config cannot be found or rewritten; the emulator still boots either way, and a boot that
/// refused to start over a preferences file would be the worse trade. The value lives in the AVD,
/// so this is a one-time repair per AVD rather than something every boot pays for.
///
/// The AVD's directory comes from its `<name>.ini` (`path=`), which is where the SDK tools record
/// it: an AVD may live outside the AVD home, and `avdmanager --path` puts it wherever it is told.
fn enable_hw_keyboard(avd: &str) {
    if set_avd_config(avd, "hw.keyboard", "yes") {
        crate::ops::status(
            "Enabling",
            &format!("hardware keyboard for {avd} (hw.keyboard=yes) — typing reaches the app"),
        );
    }
}

fn str_of(v: &Value, key: &str) -> String {
    v.get(key).and_then(Value::as_str).unwrap_or("").to_string()
}

fn kind_str(k: TargetKind) -> &'static str {
    match k {
        TargetKind::Desktop => "desktop",
        TargetKind::IosSim => "iosSim",
        TargetKind::Android => "android",
        TargetKind::HarmonyOs => "harmonyOs",
        TargetKind::Web => "web",
    }
}

fn enumerate(t: &'static Target) -> Report {
    match t.kind {
        TargetKind::IosSim => ios(),
        TargetKind::Android => android(),
        TargetKind::HarmonyOs => ohos(),
        // Unreachable through `list`, which only walks `MOBILE`, but a total match still gives
        // an answer if the roster grows.
        _ => Report::unavailable("this target has no device to choose"),
    }
}

// ── iOS ──────────────────────────────────────────────────────────────────────────────────────

/// Simulators from `simctl` plus physical devices from `devicectl`, which are different runtimes
/// selected by different flags: the one place a target's devices are not interchangeable.
///
/// On Linux, x86Sim's simulators alone: reaching a phone takes Xcode's `devicectl`.
fn ios() -> Report {
    let driver = Driver::host();
    if !cfg!(any(target_os = "macos", target_os = "linux")) {
        return Report::unavailable("iOS devices are only reachable from macOS");
    }
    if driver == Driver::X86Sim && crate::simulator::find_x86sim().is_none() {
        return Report::unavailable(crate::simulator::SETUP);
    }
    let Ok(out) = driver.list("available", true).output() else {
        return Report::unavailable("xcrun not found — install Xcode and its command-line tools");
    };
    if !out.status.success() {
        return Report::unavailable(format!(
            "listing devices with {} failed: {}",
            driver.tool(),
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    let parsed: Value = serde_json::from_slice(&out.stdout).unwrap_or_else(|_| json!({}));
    let mut devices = Vec::new();
    let mut bootable = Vec::new();
    if let Some(map) = parsed.get("devices").and_then(Value::as_object) {
        for (runtime_key, list) in map {
            // iOS runtimes only. `simctl list` reports every installed platform, and an
            // ios-uikit app cannot be installed onto an Apple Watch, so offering one is offering
            // a guaranteed failure.
            if !runtime_key.contains("SimRuntime.iOS-") {
                continue;
            }
            let runtime = runtime_label(runtime_key);
            for d in list.as_array().unwrap_or(&Vec::new()) {
                let name = str_of(d, "name");
                let udid = str_of(d, "udid");
                if name.is_empty() || udid.is_empty() {
                    continue;
                }
                // Booted-only is a constraint, not an oversight: `simctl install` cannot
                // reach a shut-down simulator, so the rest go to `bootable` for `devices boot`.
                if str_of(d, "state") == "Booted" {
                    devices.push(json!({
                        "id": udid, "name": name, "kind": "simulator", "state": "booted",
                        "runtime": runtime, "flag": "--ios-simulator",
                    }));
                } else {
                    bootable.push(json!({
                        "id": udid, "name": name, "runtime": runtime,
                        "kind": "simulator", "state": "shutdown",
                        "flag": "--ios-simulator",
                    }));
                }
            }
        }
    }
    for (udid, name) in crate::mobile::physical_ios_devices() {
        devices.push(json!({
            "id": udid, "name": name, "kind": "device", "state": "connected",
            "flag": "--ios-device",
        }));
    }
    devices.sort_by_key(|d| str_of(d, "name"));
    bootable.sort_by_key(|d| str_of(d, "name"));
    Report {
        available: true,
        note: None,
        devices,
        bootable,
    }
}

/// `com.apple.CoreSimulator.SimRuntime.iOS-18-2` → `iOS 18.2`, and anything unrecognized verbatim.
fn runtime_label(key: &str) -> String {
    let Some(tail) = key.rsplit('.').next() else {
        return key.to_string();
    };
    match tail.split_once('-') {
        Some((os, version)) => format!("{os} {}", version.replace('-', ".")),
        None => tail.to_string(),
    }
}

// ── Android ──────────────────────────────────────────────────────────────────────────────────

fn android() -> Report {
    let out = Command::new(day_toolchain::adb_bin())
        .arg("devices")
        .output();
    let Ok(out) = out else {
        return Report::unavailable(
            "adb not found — install the Android SDK platform-tools (looked in \
             $ANDROID_HOME/platform-tools and on PATH)",
        );
    };
    if !out.status.success() {
        return Report::unavailable(format!(
            "`adb devices` failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    // Straight from `adb devices` rather than through `mobile::android_devices`, which drops
    // everything that is not in the `device` state. An unauthorized phone is exactly what a
    // listing must show, because "it is plugged in but you have not tapped Allow" is the answer.
    let mut devices = Vec::new();
    let mut live_avds: Vec<String> = Vec::new();
    for line in String::from_utf8_lossy(&out.stdout).lines().skip(1) {
        let mut it = line.split_whitespace();
        let (Some(serial), Some(state)) = (it.next(), it.next()) else {
            continue;
        };
        let ready = state == "device";
        let emulator = serial.starts_with("emulator-");
        // Which AVD an emulator is running, asked over its console. A serial is not an identity
        // that survives a restart (the console port slides when one is taken), so it is the AVD
        // that ties a stopped device to the row it came from, and a caller that means to start
        // this one again needs the name to hand to `devices boot`.
        let avd = emulator
            .then(|| avd_of_serial(serial).ok().flatten())
            .flatten();
        if let Some(name) = &avd {
            live_avds.push(name.clone());
        }
        devices.push(json!({
            "id": serial,
            // Named by the AVD it is running where that could be asked: "Pixel_9_API_36" is what
            // someone chose it by, and "Emulator (emulator-5554)" names only a console port.
            "name": match (&avd, emulator) {
                (Some(avd), _) => format!("{avd} ({serial})"),
                (None, true) => format!("Emulator ({serial})"),
                (None, false) => serial.to_string(),
            },
            "kind": if emulator { "emulator" } else { "device" },
            "state": if ready { "connected" } else { state },
            "arch": ready.then(|| device_abi(serial)),
            "avd": avd,
            "flag": "--android-device",
        }));
    }
    Report {
        available: true,
        note: None,
        devices,
        bootable: avds(&live_avds),
    }
}

fn device_abi(serial: &str) -> String {
    Command::new(day_toolchain::adb_bin())
        .args(["-s", serial, "shell", "getprop", "ro.product.cpu.abi"])
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_default()
}

/// Every AVD this machine has defined, as `devices list` reports them.
///
/// `running` is left out rather than listed twice: an AVD that is already up appears in `devices`
/// under the adb serial a launch selects it by, and repeating it here as something to start reads,
/// in a picker, as a second device that does not exist.
fn avds(running: &[String]) -> Vec<Value> {
    avd_names()
        .into_iter()
        .filter(|name| !running.contains(name))
        .map(|name| {
            json!({
                "id": name.clone(), "name": name.clone(), "avd": name,
                "kind": "emulator", "state": "shutdown",
                "flag": "--android-device",
            })
        })
        .collect()
}

/// Every AVD name this machine has, from three sources unioned because none answers everywhere.
///
/// `avdmanager list avd -c` is the authoritative one: it is the tool that created the AVD, so it
/// knows where it put it whatever the environment says. `emulator -list-avds` is the documented
/// one but needs the emulator package installed and its own resolution to agree; on a CI runner
/// that had installed the emulator moments earlier it returned nothing. The directory scan is the
/// backstop for a machine whose cmdline-tools are missing or broken.
///
/// The directory has to be searched for as well as read: the SDK tools keep `.android` wherever
/// `ANDROID_USER_HOME` (or the older `ANDROID_SDK_HOME`) points, and a CI image sets one of those
/// away from `$HOME`. Scanning `~/.android/avd` alone was measured finding nothing on a runner
/// that had just created an AVD successfully, which turned into "no AVD named …" listing nothing
/// at all.
fn avd_names() -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    let mut take = |text: &str| {
        names.extend(
            text.lines()
                .map(str::trim)
                .filter(|l| !l.is_empty() && !l.contains(' '))
                .map(str::to_string),
        );
    };
    // 1. The tool that created it. `-c` prints bare names, one per line.
    if let Ok(out) = with_avd_home(&mut Command::new(cmdline_tool("avdmanager")))
        .args(["list", "avd", "-c"])
        .output()
        && out.status.success()
    {
        take(&String::from_utf8_lossy(&out.stdout));
    }
    // 2. The emulator's own view.
    if let Ok(out) = with_avd_home(&mut Command::new(emulator_bin()))
        .arg("-list-avds")
        .output()
        && out.status.success()
    {
        take(&String::from_utf8_lossy(&out.stdout));
    }
    // 3. Whatever is on disk, in every place the tools might have used.
    for home in avd_homes() {
        for entry in std::fs::read_dir(home).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.extension().is_some_and(|e| e == "ini")
                && let Some(stem) = path.file_stem().and_then(|s| s.to_str())
            {
                names.push(stem.to_string());
            }
        }
    }
    // Sorted and deduped here rather than at each caller: a union of three overlapping sources
    // names most AVDs more than once, and every caller wants each of them exactly one time.
    names.sort();
    names.dedup();
    names
}

/// Pin `ANDROID_AVD_HOME` so `avdmanager` and the `emulator` agree on where AVDs live.
///
/// They resolve that directory independently, from an overlapping set of variables
/// (`ANDROID_AVD_HOME`, `ANDROID_USER_HOME`, the older `ANDROID_SDK_HOME`, `$HOME`), and they do
/// not have to reach the same answer. A CI runner created an AVD successfully and then reported
/// having none, because the tool that made it and the tool that lists them were looking in
/// different places. Naming the directory for both ends the disagreement.
///
/// A caller who has already set `ANDROID_AVD_HOME` is left alone: that is them choosing, and the
/// two tools already agree because both read it first.
fn with_avd_home(cmd: &mut Command) -> &mut Command {
    if std::env::var_os("ANDROID_AVD_HOME").is_none()
        && let Some(home) = avd_homes().into_iter().next()
    {
        let _ = std::fs::create_dir_all(&home);
        cmd.env("ANDROID_AVD_HOME", home);
    }
    cmd
}

/// Every directory an AVD might live in, most specific first.
fn avd_homes() -> Vec<std::path::PathBuf> {
    let mut out: Vec<std::path::PathBuf> = Vec::new();
    let mut push = |p: std::path::PathBuf| {
        if !out.contains(&p) {
            out.push(p);
        }
    };
    if let Some(v) = std::env::var_os("ANDROID_AVD_HOME") {
        push(std::path::PathBuf::from(v));
    }
    // `ANDROID_USER_HOME` is the current name for what `ANDROID_SDK_HOME` used to mean; both
    // relocate `.android`, and an image may set either.
    if let Some(v) = std::env::var_os("ANDROID_USER_HOME") {
        push(std::path::PathBuf::from(v).join("avd"));
    }
    if let Some(v) = std::env::var_os("ANDROID_SDK_HOME") {
        push(std::path::PathBuf::from(v).join(".android").join("avd"));
    }
    if let Ok(home) = std::env::var("HOME") {
        push(std::path::PathBuf::from(home).join(".android").join("avd"));
    }
    out
}

// ── OpenHarmony ──────────────────────────────────────────────────────────────────────────────

fn ohos() -> Report {
    if !crate::ohos::hdc_available() {
        return Report::unavailable(
            "hdc not found — install the OpenHarmony command-line tools, or an SDK with its \
             toolchains component (`cargo ohos init sdk --components native,toolchains`, or \
             OHOS_SDK_NATIVE at one) so the sibling toolchains/ dir is found",
        );
    }
    let devices = crate::ohos::ohos_devices()
        .into_iter()
        .map(|d| {
            json!({
                "id": d.key,
                "name": d.key,
                "kind": if d.key.contains(':') { "emulator" } else { "device" },
                "state": "connected",
                "arch": d.abi,
                "flag": "--ohos-device",
            })
        })
        .collect();
    Report {
        available: true,
        note: None,
        devices,
        // The bundled Oniro emulator is started by `day devices boot -t harmony-arkui` rather than picked
        // from a list of images, so there is nothing to enumerate here yet.
        bootable: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    #[test]
    fn android_boot_bounds_stalled_properties_and_requires_an_animation_reply() {
        use std::os::unix::fs::PermissionsExt as _;
        use std::time::{Duration, Instant};

        // Synthetic adb: one guest hangs after the device listing, one cannot read
        // the animation property, and an older image returns a successful empty value.
        let dir = std::env::temp_dir().join(format!("day-boot-probes-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let adb = dir.join("adb");
        std::fs::write(
            &adb,
            r#"#!/bin/sh
echo "$*" >> "$0.calls"
case "$*" in
  devices) printf 'List of devices attached\nstalled\tdevice\npartial\tdevice\nready\tdevice\n' ;;
  '-s stalled shell getprop sys.boot_completed') exec sleep 8 ;;
  *'shell getprop sys.boot_completed') echo 1 ;;
  '-s partial shell getprop init.svc.bootanim') exit 1 ;;
esac
"#,
        )
        .unwrap();
        std::fs::set_permissions(&adb, std::fs::Permissions::from_mode(0o700)).unwrap();
        let wait = |serial, timeout| {
            super::wait_for_android_boot(adb.to_str().unwrap(), serial, timeout, "fixture", None)
        };
        let started = Instant::now();
        let error = wait("stalled", Duration::from_secs(1))
            .unwrap_err()
            .to_string();
        assert!(started.elapsed() < Duration::from_secs(4), "{error}");
        assert!(
            error.contains("adb sees it: yes, sys.boot_completed=unavailable"),
            "{error}"
        );
        let calls = std::fs::read_to_string(dir.join("adb.calls")).unwrap();
        assert_eq!(
            calls.lines().collect::<Vec<_>>(),
            [
                "version",
                "devices",
                "-s stalled shell getprop sys.boot_completed"
            ]
        );

        let error = wait("partial", Duration::from_secs(1))
            .unwrap_err()
            .to_string();
        assert!(
            error.contains(r#"sys.boot_completed="1", bootanim=unavailable"#),
            "{error}"
        );
        wait("ready", Duration::from_secs(5)).unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn listed_serials_skip_the_header_and_keep_offline_devices() {
        let listing = "List of devices attached\nemulator-5554\tdevice\nemulator-5556\toffline\n\
                       R5CT\tunauthorized\n\n";
        assert_eq!(
            super::listed_serials(listing).collect::<Vec<_>>(),
            ["emulator-5554", "emulator-5556", "R5CT"]
        );
        assert_eq!(
            super::listed_serials("List of devices attached\n").count(),
            0
        );
    }

    #[test]
    fn running_avd_skips_dead_consoles_and_refuses_on_a_frozen_one() {
        use super::{CliError, running_avd_with};
        let serials: Vec<String> = ["R5CT", "emulator-5554", "emulator-5556", "emulator-5558"]
            .map(String::from)
            .into();
        // 5554 is another AVD, 5556 has nothing behind it (a crashed emulator's stale entry),
        // 5558 is the one asked for.
        let lookup = |frozen: &'static str| {
            move |serial: &str| match serial {
                s if s == frozen => Err(CliError::failure(format!("{s} timed out"))),
                "emulator-5554" => Ok(Some("Pixel_9".to_owned())),
                "emulator-5556" => Ok(None),
                "emulator-5558" => Ok(Some("Tablet".to_owned())),
                other => panic!("asked a device that is not an emulator: {other}"),
            }
        };
        assert_eq!(
            running_avd_with(&serials, "Tablet", lookup("")).unwrap(),
            Some("emulator-5558".to_owned())
        );
        assert_eq!(
            running_avd_with(&serials, "Foldable", lookup("")).unwrap(),
            None
        );
        // A frozen console that might be the AVD blocks a "not running" answer, and says what to
        // do about it, but not a match found on another emulator.
        let error = running_avd_with(&serials, "Foldable", lookup("emulator-5554"))
            .unwrap_err()
            .to_string();
        assert!(error.contains("adb -s emulator-5554 emu kill"), "{error}");
        assert_eq!(
            running_avd_with(&serials, "Tablet", lookup("emulator-5554")).unwrap(),
            Some("emulator-5558".to_owned())
        );
    }

    #[cfg(unix)]
    #[test]
    fn sdk_install_recovers_from_corrupt_archive_on_either_stream() {
        for stream in ["stdout", "stderr"] {
            let marker =
                std::env::temp_dir().join(format!("day-sdk-retry-{}-{stream}", std::process::id()));
            let _ = std::fs::remove_file(&marker);
            let mut attempts = 0;
            let mut waits = Vec::new();
            super::install_sdk_package_with(
                "emulator",
                || {
                    attempts += 1;
                    super::run_sdk_tool(
                        std::process::Command::new("sh").args([
                            "-c",
                            r#"
                                read answer
                                test "$answer" = y || exit 2
                                test "$3" = emulator || exit 3
                                if test ! -f "$1"; then
                                    touch "$1"
                                    if test "$2" = stderr; then exec 1>&2; fi
                                    printf 'Warning: An error occurred while preparing SDK package Android Emulator: Error on ZipFile unknown archive.\n'
                                    exit 1
                                fi
                            "#,
                            "sdkmanager",
                            marker.to_str().unwrap(),
                            stream,
                            "emulator",
                        ]),
                        "sdkmanager",
                        Some(b"y\n"),
                    )
                },
                |delay| waits.push(delay.as_secs()),
            ).unwrap();
            assert_eq!(attempts, 2);
            assert_eq!(waits, [2]);
            std::fs::remove_file(marker).unwrap();
        }
    }

    #[test]
    fn sdk_install_stops_after_three_download_failures() {
        let mut attempts = 0;
        let mut waits = Vec::new();
        let error = super::install_sdk_package_with(
            "emulator",
            || {
                attempts += 1;
                Err(crate::cli::CliError::failure(
                    "Error on ZipFile unknown archive",
                ))
            },
            |delay| waits.push(delay.as_secs()),
        )
        .unwrap_err()
        .to_string();
        assert_eq!(attempts, 3);
        assert_eq!(waits, [2, 4]);
        assert!(error.contains("SDK package emulator (attempt 3/3)"));
        assert!(error.contains("Error on ZipFile unknown archive"));
    }

    /// Each wording sdkmanager has used for a damaged or truncated download is retried.
    #[test]
    fn sdk_install_retries_every_known_corrupt_download_message() {
        for reason in [
            "Warning: An error occurred while preparing SDK package Android Emulator: Error on ZipFile unknown archive.",
            "Warning: An error occurred while preparing SDK package Android Emulator: Error reading Zip content from a SeekableByteChannel.",
            "java.util.zip.ZipException: zip END header not found",
            "Connection reset",
        ] {
            let mut attempts = 0;
            super::install_sdk_package_with(
                "emulator",
                || {
                    attempts += 1;
                    if attempts == 1 {
                        Err(crate::cli::CliError::failure(format!(
                            "sdkmanager failed (exit status: 1)\n{reason}"
                        )))
                    } else {
                        Ok(())
                    }
                },
                |_| {},
            )
            .unwrap_or_else(|error| panic!("{reason:?} was not retried: {error}"));
            assert_eq!(attempts, 2, "{reason:?}");
        }
    }

    #[test]
    fn sdk_install_does_not_retry_configuration_or_disk_errors() {
        for reason in [
            "Failed to find package 'system-images;android-999;google_apis;x86_64'",
            "licenses have not been accepted",
            "Permission denied",
            "No space left on device",
            "could not run sdkmanager (No such file or directory)",
            "Failed to download package: No space left on device",
            "Error on ZipFile: Permission denied",
        ] {
            let mut attempts = 0;
            let error = super::install_sdk_package_with(
                "emulator",
                || {
                    attempts += 1;
                    Err(crate::cli::CliError::failure(reason))
                },
                |_| panic!("a permanent error must not retry"),
            )
            .unwrap_err();
            assert_eq!(attempts, 1);
            assert!(error.to_string().contains(reason));
        }
    }

    #[test]
    fn emulator_install_requires_metadata_and_binary() {
        let root =
            std::env::temp_dir().join(format!("day-emulator-package-{}", std::process::id()));
        let package = root.join("emulator");
        std::fs::create_dir_all(package.join(".installer")).unwrap();
        assert!(!super::emulator_package_installed(&root));
        std::fs::write(package.join("package.xml"), "metadata").unwrap();
        assert!(!super::emulator_package_installed(&root));
        std::fs::write(
            package.join(format!("emulator{}", std::env::consts::EXE_SUFFIX)),
            "binary",
        )
        .unwrap();
        assert!(super::emulator_package_installed(&root));
        std::fs::remove_file(package.join("package.xml")).unwrap();
        assert!(!super::emulator_package_installed(&root));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn harmony_boot_supports_headless_and_always_waits() {
        for headless in [false, true] {
            for wait in [false, true] {
                let spec = super::BootSpec {
                    id: None,
                    device: None,
                    os: None,
                    wait,
                    orientation: None,
                    headless,
                };
                assert_eq!(
                    super::harmony_boot_options(&spec).unwrap().headless,
                    headless
                );
            }
        }
    }

    #[test]
    fn harmony_boot_rejects_what_one_image_cannot_select() {
        for option in ["ID", "--os"] {
            let mut spec = super::BootSpec {
                id: None,
                device: None,
                os: None,
                wait: false,
                orientation: None,
                headless: true,
            };
            match option {
                "ID" => spec.id = Some("emulator"),
                "--os" => spec.os = Some("6"),
                _ => unreachable!(),
            }
            let error = super::boot("harmony-arkui", &spec).unwrap_err();
            assert_eq!(error.exit_code(), 2);
            assert!(error.to_string().contains(option));
            assert!(
                error
                    .to_string()
                    .contains("not supported for harmony-arkui")
            );
        }
    }

    /// `--device` and `--orientation` select the panel, resolved before anything boots.
    #[test]
    fn harmony_boot_takes_a_panel_and_turns_it() {
        let spec = super::BootSpec {
            id: None,
            device: Some("tablet"),
            os: None,
            wait: false,
            orientation: Some("landscape"),
            headless: true,
        };
        let opts = super::harmony_boot_options(&spec).unwrap();
        assert_eq!(opts.panel, super::HARMONY_TABLET_PANEL);
        assert!(opts.headless);
        let spec = super::BootSpec {
            device: Some("pixel_9"),
            ..spec
        };
        let error = super::boot("harmony-arkui", &spec).unwrap_err();
        assert_eq!(error.exit_code(), 2);
        assert!(error.to_string().contains("not a harmony-arkui panel"));
    }

    #[test]
    fn simulator_ui_follows_what_the_xcode_ships() {
        use super::{SimulatorUi, simulator_ui_in};
        use std::fs;

        let root = std::env::temp_dir().join(format!("day-simui-{}", std::process::id()));
        let developer = root.join("Contents/Developer");
        fs::create_dir_all(&developer).expect("temp developer dir");

        // An Xcode carrying neither: the boot says so rather than opening nothing.
        assert_eq!(simulator_ui_in(&developer), None);

        // Xcode 26 and earlier: the standalone app, opened directly.
        let app = developer.join("Applications/Simulator.app");
        fs::create_dir_all(&app).expect("temp Simulator.app");
        assert_eq!(
            simulator_ui_in(&developer),
            Some(SimulatorUi::Simulator(app))
        );

        // Xcode 27: Device Hub sits beside `Developer`, and wins where both are present.
        let hub = root.join("Contents/Applications/DeviceHub.app");
        fs::create_dir_all(&hub).expect("temp DeviceHub.app");
        assert_eq!(
            simulator_ui_in(&developer),
            Some(SimulatorUi::DeviceHub(
                developer.join("../Applications/DeviceHub.app")
            ))
        );

        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn device_pattern_prefix_and_wildcards() {
        use super::{device_matches, model_number};
        assert!(device_matches("iPhone", "iPhone 17 Pro"));
        assert!(device_matches("iPad Pro", "iPad Pro 13-inch (M4)"));
        assert!(device_matches("iPhone * Pro Max", "iPhone 17 Pro Max"));
        assert!(!device_matches("iPhone * Pro Max", "iPhone 17 Pro"));
        assert!(!device_matches("iPhone * Pro Max", "iPad Pro 13-inch (M4)"));
        assert!(device_matches("iPhone *", "iPhone 17"));
        assert_eq!(model_number("iPhone 17 Pro Max"), 17);
        assert_eq!(model_number("iPad Pro 13-inch (M4)"), 13);
        assert_eq!(model_number("iPhone SE"), 0);
    }

    #[test]
    fn a_devices_own_build_of_a_release_is_not_a_newer_runtime() {
        use super::{Sim, pick_simulator, runtime_version};
        let sim = |name: &str, udid: &str, runtime: &str| -> Sim {
            (name.to_string(), udid.to_string(), runtime.to_string())
        };
        // The iOS simulators of GitHub's xcode-27 image from 2026-11-23, in short.
        let sims = [
            sim("iPhone 17", "A", "iOS 27.2"),
            sim("iPhone Duo", "B", "iOS 27.2.iPhone19.4"),
            sim("iPhone 18 Pro", "C", "iOS 27.2"),
            sim("iPhone 18 Pro Max", "D", "iOS 26.5"),
        ];
        let picked = |device: &str, os: Option<&str>| {
            pick_simulator(&sims, device, os).map(|(_, udid, _)| udid.as_str())
        };
        assert_eq!(picked("iPhone", None), Some("C"));
        assert_eq!(picked("iPhone", Some("iOS 27")), Some("C"));
        assert_eq!(picked("iPhone Duo", None), Some("B"));
        assert_eq!(picked("iPhone * Pro Max", None), Some("D"));
        assert_eq!(picked("iPad", None), None);

        assert_eq!(runtime_version("iOS 27.2"), [27, 2]);
        assert_eq!(runtime_version("iOS 27.2.iPhone19.4"), [27, 2]);
        // Numbers, where text would put 27.2 above 27.10.
        assert!(runtime_version("iOS 27.10") > runtime_version("iOS 27.2"));
        assert!(runtime_version("iOS 27.2.1") > runtime_version("iOS 27.2"));
    }

    use super::*;
    use std::collections::BTreeMap;

    /// The runtime key is the only part of simctl's output this module reshapes, and a picker
    /// shows it beside every simulator name.
    #[test]
    fn simulator_runtimes_read_as_versions() {
        let cases = [
            ("com.apple.CoreSimulator.SimRuntime.iOS-18-2", "iOS 18.2"),
            (
                "com.apple.CoreSimulator.SimRuntime.watchOS-11-0",
                "watchOS 11.0",
            ),
            (
                "com.apple.CoreSimulator.SimRuntime.iOS-26-0-1",
                "iOS 26.0.1",
            ),
        ];
        for (key, want) in cases {
            assert_eq!(runtime_label(key), want, "for {key}");
        }
        // An unrecognized shape is passed through rather than mangled into something wrong.
        assert_eq!(runtime_label("something-else"), "something else");
    }

    /// The simctl payload is the one source of simulators, so the shape the matcher sees is
    /// decided here: a physical phone never appears (simctl lists simulators only), and a watch
    /// is dropped, because installing an ios-uikit app onto one is a guaranteed failure. The
    /// payload is simctl's shape, trimmed to the read keys.
    #[test]
    fn simctl_enumeration_describes_a_simulator_the_way_the_matcher_reads_it() {
        let simctl: Value = serde_json::from_str(
            r#"{ "devices": {
                "com.apple.CoreSimulator.SimRuntime.iOS-26-5": [
                    { "name": "iPad Pro 13-inch (M5)", "udid": "68932305-F238-4D37-A2E3-FD73FEA39CD8", "state": "Shutdown" }
                ],
                "com.apple.CoreSimulator.SimRuntime.watchOS-12-0": [
                    { "name": "Apple Watch Series 11", "udid": "A-WATCH", "state": "Shutdown" }
                ]
            } }"#,
        )
        .expect("fixture parses");

        let want = vec![(
            "iPad Pro 13-inch (M5)".to_string(),
            "68932305-F238-4D37-A2E3-FD73FEA39CD8".to_string(),
            "iOS 26.5".to_string(),
        )];
        assert_eq!(sims_from_simctl(&simctl), want);
    }

    /// The post-mortem reads emulator logs from the host's temp dir by name, so the name
    /// `spawn_emulator` writes and the name this scans for have to agree, and a log is
    /// reported by its last lines, newest file first.
    #[test]
    fn emulator_logs_are_found_by_name_and_read_from_the_tail() {
        let avd = format!("test-{}", std::process::id());
        let path = emulator_log_path(&avd);
        std::fs::write(&path, "first\nsecond\nthird\n").expect("temp dir is writable");
        let found = emulator_log_tails(2)
            .into_iter()
            .find(|(p, _)| *p == path)
            .map(|(_, tail)| tail);
        let _ = std::fs::remove_file(&path);
        assert_eq!(found.as_deref(), Some("second\nthird"));
    }

    /// A restart finds the frozen emulator by the arguments `spawn_emulator` gave it: every
    /// process on that console port (the launcher can outlive its exec into qemu), and nothing
    /// that merely mentions the AVD or sits on another port.
    #[test]
    fn emulator_processes_are_found_by_console_port() {
        let ps = "\
  101 /sdk/emulator/emulator -avd day-ci-medium-tablet -port 5554 -no-window -gpu swiftshader_indirect
  102 /sdk/emulator/qemu/linux-x86_64/qemu-system-x86_64-headless -avd day-ci-medium-tablet -port 5554 -no-window
  103 /sdk/emulator/crashpad_handler --monitor-pid=102 --annotation=avd=day-ci-medium-tablet
  104 /sdk/emulator/qemu/darwin-aarch64/qemu-system-aarch64 -avd Pixel_9_API_36 -port 5556
  105 /sdk/emulator/emulator -port 5554
";
        assert_eq!(
            emulator_processes(ps, 5554),
            Some(("day-ci-medium-tablet".to_string(), true, vec![101, 102]))
        );
        assert_eq!(
            emulator_processes(ps, 5556),
            Some(("Pixel_9_API_36".to_string(), false, vec![104]))
        );
        assert_eq!(emulator_processes(ps, 5558), None);
    }

    /// Every device a listing reports has to name the flag that selects it: that mapping is the
    /// contract editors depend on, and iOS is where it differs per device.
    #[test]
    fn kinds_map_to_the_documented_strings() {
        let mut seen = BTreeMap::new();
        for name in MOBILE {
            let t = crate::targets::find(name).expect("mobile target in the catalog");
            seen.insert(name, kind_str(t.kind));
        }
        assert_eq!(seen["ios-uikit"], "iosSim");
        assert_eq!(seen["android-material"], "android");
        assert_eq!(seen["harmony-arkui"], "harmonyOs");
    }
}

#[cfg(test)]
mod guest_sizing_tests {
    use super::{headless_panel, parse_mb, wanted_guest_ram};

    #[test]
    fn config_sizes_parse_in_every_spelling() {
        assert_eq!(parse_mb("2G"), Some(2048));
        assert_eq!(parse_mb("2048"), Some(2048));
        assert_eq!(parse_mb("2048M"), Some(2048));
        assert_eq!(parse_mb(" 192M "), Some(192));
        assert_eq!(parse_mb("lots"), None);
    }

    #[test]
    fn tablets_get_four_gigabytes_and_phones_keep_the_profile() {
        // pixel_tablet: 2560×1600 behind the profile's 2 GB.
        assert_eq!(wanted_guest_ram(2560 * 1600, 2048, None), Some(4096));
        // pixel_5: 1080×2340 keeps its 2 GB.
        assert_eq!(wanted_guest_ram(1080 * 2340, 2048, None), None);
        // A profile that already grants more is left alone.
        assert_eq!(wanted_guest_ram(2560 * 1600, 8192, None), None);
        // An explicit size wins, in both directions.
        assert_eq!(wanted_guest_ram(1080 * 2340, 2048, Some(3072)), Some(3072));
        assert_eq!(wanted_guest_ram(2560 * 1600, 8192, Some(2048)), Some(2048));
    }

    #[test]
    fn a_headless_tablet_panel_halves_and_keeps_its_point_size() {
        // pixel_tablet: 2560x1600 at 320 dpi is 1280x800 points. So is the panel it comes back as.
        assert_eq!(headless_panel((2560, 1600, 320)), Some((1280, 800, 160)));
        // pixel_5 is under the line and keeps the profile's panel.
        assert_eq!(headless_panel((1080, 2340, 440)), None);
        // Halved until it is under, not once: a hypothetical 5120x3200 takes two cuts.
        assert_eq!(headless_panel((5120, 3200, 640)), Some((1280, 800, 160)));
        // An odd density cannot halve without moving the point size, so the panel stands.
        assert_eq!(headless_panel((2560, 1600, 213)), None);
    }
}

#[cfg(test)]
mod harmony_panel_tests {
    use super::{HARMONY_PHONE_PANEL, HARMONY_TABLET_PANEL, harmony_panel};

    /// One Oniro image serves every form factor by panel size: the named profiles, a literal
    /// size, and an orientation that turns whichever was named.
    #[test]
    fn the_panel_is_named_sized_or_turned() {
        assert_eq!(harmony_panel(None, None).unwrap(), HARMONY_PHONE_PANEL);
        assert_eq!(harmony_panel(Some("phone"), None).unwrap(), (360, 720));
        assert_eq!(
            harmony_panel(Some("Tablet"), None).unwrap(),
            HARMONY_TABLET_PANEL
        );
        assert_eq!(
            harmony_panel(Some("1200x1920"), None).unwrap(),
            (1200, 1920)
        );
        assert_eq!(
            harmony_panel(Some("1200×1920"), Some("landscape")).unwrap(),
            (1920, 1200)
        );
        assert_eq!(
            harmony_panel(Some("tablet"), Some("portrait")).unwrap(),
            (800, 1280)
        );
        assert_eq!(
            harmony_panel(Some("tablet"), Some("landscape")).unwrap(),
            (1280, 800)
        );
        assert_eq!(
            harmony_panel(Some("phone"), Some("portrait")).unwrap(),
            (360, 720)
        );
    }

    #[test]
    fn a_panel_that_is_not_one_is_refused_by_name() {
        for bad in ["pixel_7", "0x720", "1280", "wide"] {
            let err = harmony_panel(Some(bad), None).unwrap_err().to_string();
            assert!(err.contains("not a harmony-arkui panel"), "{bad}: {err}");
        }
        let err = harmony_panel(Some("tablet"), Some("sideways"))
            .unwrap_err()
            .to_string();
        assert!(err.contains("portrait or landscape"), "{err}");
    }
}
