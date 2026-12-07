// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

//! One opt-in XCTest runner per booted simulator, shared by the commands inside
//! `day screenshot ios-session`. The app under test owns neither the runner nor its lifetime.

use std::ffi::OsString;
use std::fs::{self, File};
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

use crate::cli::CliError;
use crate::ops;

const RUNNER: &str = "dev.daybrite.uitest.capture.xctrunner";
const MAILBOX: &str = "DAY_IOS_CAPTURE_DIR";
const DEVICE: &str = "DAY_IOS_CAPTURE_UDID";
const STARTUP: Duration = Duration::from_secs(150);
const FRAME: Duration = Duration::from_secs(5);

pub fn run(simulator: Option<&str>, argv: &[OsString]) -> Result<i32, CliError> {
    let devices = crate::mobile::booted_sims();
    let udid = match (simulator, devices.as_slice()) {
        (Some(id), _) => devices
            .iter()
            .find(|d| d.eq_ignore_ascii_case(id))
            .ok_or_else(|| CliError::usage(format!("simulator {id} is not booted")))?,
        (None, [id]) => id,
        _ => {
            return Err(CliError::usage(
                "boot one simulator or select its UDID with --ios-simulator",
            ));
        }
    };
    let mut cmd = Command::new(&argv[0]);
    cmd.args(&argv[1..]).env_remove(MAILBOX).env_remove(DEVICE);
    let session = match Session::start(udid) {
        Ok(session) => {
            ops::status("Capture", &format!("XCTest session ready on {udid}"));
            cmd.env(MAILBOX, &session.mailbox).env(DEVICE, udid);
            Some(session)
        }
        Err(why) => {
            eprintln!("warning: XCTest capture unavailable ({why}); using simctl");
            None
        }
    };
    crate::signals::install();
    let mut child = cmd
        .spawn()
        .map_err(|e| CliError::failure(format!("starting {cmd:?}: {e}")))?;
    crate::signals::register_child(child.id());
    let mut heartbeat = Instant::now();
    loop {
        if let Some(status) = child
            .try_wait()
            .map_err(|e| CliError::failure(e.to_string()))?
        {
            crate::signals::forget_child(child.id());
            return Ok(status
                .code()
                .unwrap_or_else(|| 128 + status.signal().unwrap_or(1)));
        }
        if let Some(s) = &session
            && heartbeat.elapsed() >= Duration::from_secs(5)
        {
            // Do not recreate a mailbox after XCTest exits.
            if let Ok(f) = File::options()
                .write(true)
                .open(s.mailbox.join("heartbeat"))
            {
                let _ = f.set_modified(std::time::SystemTime::now());
            }
            heartbeat = Instant::now();
        }
        sleep(Duration::from_millis(100));
    }
}

/// A directory made under `parent` with a name nothing else has, and removed with everything
/// in it when dropped.
pub(crate) struct ScratchDir(PathBuf);

impl ScratchDir {
    /// Make `<parent>/<prefix><sixteen hex digits>`.
    pub(crate) fn create(parent: &Path, prefix: &str) -> std::io::Result<Self> {
        use std::hash::{BuildHasher as _, Hasher as _};
        let mut exists = std::io::Error::from(std::io::ErrorKind::AlreadyExists);
        for _ in 0..8 {
            // Each `RandomState` carries fresh keys seeded from the system's random source, so
            // the name cannot be guessed; `create_dir` refuses a name that is taken, and then
            // another is drawn.
            let unique = std::collections::hash_map::RandomState::new()
                .build_hasher()
                .finish();
            let path = parent.join(format!("{prefix}{unique:016x}"));
            match fs::create_dir(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => exists = e,
                Err(e) => return Err(e),
            }
        }
        Err(exists)
    }

    pub(crate) fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for ScratchDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct Session {
    project: ScratchDir,
    _lock: File,
    test: Child,
    mailbox: PathBuf,
}

impl Session {
    fn start(udid: &str) -> Result<Self, String> {
        let dir = ScratchDir::create(&std::env::temp_dir(), "day-ios-capture-")
            .map_err(|e| e.to_string())?;
        let id = dir.path().file_name().unwrap().to_string_lossy();
        // XCTest admits one UI test per simulator. Another wrapper can still use simctl.
        let lock = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(std::env::temp_dir().join(format!("day-ios-capture-{udid}.lock")))
            .map_err(|e| e.to_string())?;
        lock.try_lock()
            .map_err(|e| format!("simulator capture is already in use: {e}"))?;
        for (relative, bytes) in crate::template::IOS_CAPTURE {
            let path = dir.path().join(relative);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            fs::write(path, bytes).map_err(|e| e.to_string())?;
        }
        let orientation = crate::devices::device_orientation(udid)
            .filter(|o| {
                matches!(
                    o.as_str(),
                    "portrait" | "portraitUpsideDown" | "landscapeLeft" | "landscapeRight"
                )
            })
            .ok_or("cannot establish the simulator's initial orientation")?;
        let log = File::create(dir.path().join("xcodebuild.log")).map_err(|e| e.to_string())?;
        let test = Command::new("xcodebuild")
            .args([
                "-project",
                "DayCapture.xcodeproj",
                "-scheme",
                "DayCapture",
                "-derivedDataPath",
                "Derived",
                "-destination",
                &format!("platform=iOS Simulator,id={udid}"),
                "-parallel-testing-enabled",
                "NO",
                "-test-timeouts-enabled",
                "NO",
                "test",
            ])
            .env("TEST_RUNNER_DAY_CAPTURE_ID", id.as_ref())
            .env("TEST_RUNNER_DAY_CAPTURE_ORIENTATION", orientation)
            .current_dir(dir.path())
            .stdin(Stdio::null())
            .stderr(log.try_clone().map_err(|e| e.to_string())?)
            .stdout(log)
            .spawn()
            .map_err(|e| format!("xcodebuild: {e}"))?;
        crate::signals::install();
        crate::signals::register_child(test.id());
        let mut session = Self {
            _lock: lock,
            test,
            mailbox: PathBuf::new(),
            project: dir,
        };
        session.wait_ready(udid)?;
        Ok(session)
    }

    fn wait_ready(&mut self, udid: &str) -> Result<(), String> {
        let start = Instant::now();
        while start.elapsed() < STARTUP {
            if let Some(status) = self.test.try_wait().map_err(|e| e.to_string())? {
                let log = fs::read_to_string(self.project.path().join("xcodebuild.log"))
                    .unwrap_or_default();
                let reason = log
                    .lines()
                    .rev()
                    .find(|l| l.contains("error:"))
                    .unwrap_or("runner did not start");
                return Err(format!("xcodebuild {status}: {reason}"));
            }
            if let Some(out) = ops::output_within(
                Command::new("xcrun").args(["simctl", "get_app_container", udid, RUNNER, "data"]),
                Duration::from_secs(3),
            ) && out.status.success()
            {
                let dir = Path::new(String::from_utf8_lossy(&out.stdout).trim())
                    .join("tmp")
                    .join(self.project.path().file_name().unwrap());
                if dir.join("ready").is_file() {
                    self.mailbox = dir;
                    return Ok(());
                }
            }
            sleep(Duration::from_millis(400));
        }
        Err("timed out starting XCTest".into())
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if !self.mailbox.as_os_str().is_empty() {
            let _ = fs::write(self.mailbox.join("stop"), []);
            let start = Instant::now();
            while start.elapsed() < Duration::from_secs(8)
                && matches!(self.test.try_wait(), Ok(None))
            {
                sleep(Duration::from_millis(100));
            }
        }
        let _ = self.test.kill();
        let _ = self.test.wait();
        crate::signals::forget_child(self.test.id());
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Rotation {
    Up,
    Left,
    Right,
    Down,
}

/// Read the primary framebuffer's UI orientation. Physical device orientation can differ
/// when the foreground app locks its interface to portrait.
fn display(info: &str) -> Option<(Rotation, u32, u32)> {
    let mut primary = false;
    let mut integrated_screen = false;
    let mut size = None;
    let mut result = None;
    let mut integrated = 0;
    for line in info.lines().map(str::trim) {
        if line.starts_with('(') || line == "Port:" {
            primary = false;
            integrated_screen = false;
            size = None;
        }
        if line == "Screen Type: Integrated" {
            integrated += 1;
            integrated_screen = true;
        }
        if line == "Device Name: primary" {
            primary = true;
        }
        if !primary {
            continue;
        }
        if let Some(dims) = line
            .strip_prefix("Pixel Size: {")
            .and_then(|s| s.strip_suffix('}'))
        {
            let (w, h) = dims.split_once(',')?;
            size = Some((w.trim().parse().ok()?, h.trim().parse().ok()?));
        }
        if let Some(o) = line.strip_prefix("UI Orientation: ") {
            if !integrated_screen || result.is_some() {
                return None;
            }
            let rotation = match o {
                "Portrait" => Rotation::Up,
                "Portrait Upside Down" => Rotation::Down,
                "Landscape Left" => Rotation::Right,
                "Landscape Right" => Rotation::Left,
                _ => return None,
            };
            let (w, h) = size?;
            result = Some((rotation, w, h));
        }
    }
    if integrated == 1 { result } else { None }
}

/// A true result denotes a normalized XCTest PNG. Keep the first capture of each
/// launch on simctl: SpringBoard can still be showing the launch transition when
/// the foreground app has already acknowledged its first render checkpoint.
pub fn capture(udid: &str, path: &Path, launch: u64) -> Result<bool, String> {
    let simctl = || crate::mobile::simulator_screenshot(udid, path).map(|()| false);
    if !std::env::var(DEVICE).is_ok_and(|id| id.eq_ignore_ascii_case(udid))
        || std::env::var_os("DAY_SCREENSHOT_RAW").is_some()
    {
        return simctl();
    }
    let Some(dir) = std::env::var_os(MAILBOX).map(PathBuf::from) else {
        return simctl();
    };
    capture_in_session(&dir, launch, simctl, || frame(&dir, udid, path))
}

fn capture_in_session(
    dir: &Path,
    launch: u64,
    simctl: impl Fn() -> Result<bool, String>,
    xctest: impl FnOnce() -> Result<(), String>,
) -> Result<bool, String> {
    if !dir.join("ready").is_file() || dir.join("disabled").exists() {
        return simctl();
    }
    let captured = dir.join("captured-launch");
    let launch = launch.to_string();
    if fs::read_to_string(&captured).as_deref().ok() != Some(launch.as_str()) {
        simctl()?;
        // Concurrent first captures can both use simctl. Enable XCTest only once a
        // full native frame for this launch has actually been saved.
        let _ = fs::write(captured, launch);
        return Ok(false);
    }
    match xctest() {
        Ok(()) => Ok(true),
        Err(why) => {
            let _ = fs::write(dir.join("disabled"), []);
            eprintln!(
                "warning: XCTest capture failed ({why}); using simctl for the remaining screenshots"
            );
            simctl()
        }
    }
}

fn frame(dir: &Path, udid: &str, path: &Path) -> Result<(), String> {
    let request = ScratchDir::create(dir, "request-").map_err(|e| e.to_string())?;
    let frame = request.path().join("frame.png");
    let start = Instant::now();
    let info = ops::output_within(
        Command::new("xcrun").args(["simctl", "io", udid, "enumerate"]),
        FRAME,
    )
    .filter(|o| o.status.success())
    .ok_or("display enumeration failed")?;
    let (rotation, w, h) = display(&String::from_utf8_lossy(&info.stdout))
        .ok_or("unknown primary display or orientation")?;
    while !frame.is_file() {
        if start.elapsed() >= FRAME || !dir.join("ready").exists() {
            return Err("no fresh XCTest frame".into());
        }
        sleep(Duration::from_millis(10));
    }
    crate::screenshot::save_simulator_frame(&frame, path, rotation, (w, h))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_launch_needs_a_full_native_frame_and_a_failed_helper_stays_disabled() {
        let dir = ScratchDir::create(&std::env::temp_dir(), "day-ios-capture-test-").unwrap();
        fs::write(dir.path().join("ready"), []).unwrap();
        let backend = |launch, native_ok, helper_ok| {
            capture_in_session(
                dir.path(),
                launch,
                || {
                    if native_ok {
                        Ok(false)
                    } else {
                        Err("native failed".into())
                    }
                },
                || {
                    if helper_ok {
                        Ok(())
                    } else {
                        Err("helper failed".into())
                    }
                },
            )
        };

        assert!(backend(1, false, true).is_err());
        assert_eq!(backend(1, true, false), Ok(false));
        assert_eq!(backend(1, false, true), Ok(true));
        assert_eq!(backend(2, true, false), Ok(false));
        assert_eq!(backend(2, false, true), Ok(true));
        assert_eq!(backend(2, true, false), Ok(false));
        assert_eq!(backend(2, true, true), Ok(false));
        assert!(backend(2, false, true).is_err());
    }

    #[test]
    fn selects_the_integrated_primary_screen() {
        let primary = "Port:\n(1) LCD:\n Device Name: primary\n Screen Type: Integrated\n Pixel Size: {4, 7}\n UI Orientation: Landscape Right";
        let tv = "(2) TVOut:\n Device Name: external\n Screen Type: External\n Pixel Size: {1, 2}\n UI Orientation: Ambiguous";
        assert_eq!(
            display(&format!("{primary}\n{tv}")),
            Some((Rotation::Left, 4, 7))
        );
        assert_eq!(
            display(&format!("{tv}\n{primary}")),
            Some((Rotation::Left, 4, 7))
        );
        for (name, rotation) in [
            ("Portrait", Rotation::Up),
            ("Landscape Left", Rotation::Right),
            ("Portrait Upside Down", Rotation::Down),
        ] {
            assert_eq!(
                display(&primary.replace("Landscape Right", name)),
                Some((rotation, 4, 7))
            );
        }
        for bad in [
            tv.to_owned(),
            format!(
                "{}\n{}",
                primary.replace("Integrated", "External"),
                tv.replace("External", "Integrated")
            ),
            primary.replace("Landscape Right", "Ambiguous"),
            primary.replace("{4, 7}", "unspecified"),
            format!("{primary}\n{primary}"),
        ] {
            assert_eq!(display(&bad), None);
        }
    }
}
