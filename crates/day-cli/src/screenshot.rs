// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

//! Screenshot gallery indexing (`day screenshot index`, DESIGN.md §16.5; dayscript metadata,
//! §14.7).
//!
//! Two layers produce the published index:
//!
//! - The dayscript runner (script.rs) records every capture it saves into
//!   `build/day/screenshots/<target>/gallery.json` (one file per target, upserted across
//!   runs and variants), carrying the `screenshot:` step's localized `title:` / `caption:`
//!   metadata plus the file facts (dimensions, byte size, sha-256). The metadata lives on the
//!   step because that is where the capture is declared; the runner strips it before the step
//!   reaches the engine, so apps need nothing new.
//!
//! - `day screenshot index` merges the per-target files (backfilling bare entries for files no
//!   index describes), resolves the published host from `website/site.toml`, and writes the
//!   unified `gallery.json` that site builds parse and app sites publish at
//!   `<host>/gallery/gallery.json`.
//!
//! A shot with a `title:` is gallery-curated; untitled captures stay in the index for
//! machines but a gallery page shows the curated set when one exists. `day lint`
//! cross-references the metadata's locale keys against the app's translation locales.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::meta::Project;
use crate::term::BOLD;

/// Development stand-ins are excluded unless the website explicitly includes them.
/// Tool droppings (`_drive`) are always excluded.
const SKIP_DIRS: &[&str] = &["_drive", "macos-gtk", "macos-qt", "android-widget"];

// ---------------------------------------------------------------------------
// Localized text
// ---------------------------------------------------------------------------

/// A localized text from dayscript metadata: a plain string, or a locale-keyed map
/// (`title: { en: "Home", fr: "Accueil" }`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Text {
    Plain(String),
    ByLocale(BTreeMap<String, String>),
}

impl Text {
    /// Resolve for `locale`: the exact tag, then any tag with the same primary language
    /// (`fr` ↔ `fr-FR`), then English (`en` or any `en-*`), then any value at all.
    pub fn resolve(&self, locale: &str) -> Option<&str> {
        match self {
            Text::Plain(s) => Some(s),
            Text::ByLocale(map) => {
                if let Some(s) = map.get(locale) {
                    return Some(s);
                }
                let lang = primary_language(locale);
                if let Some((_, s)) = map.iter().find(|(k, _)| primary_language(k) == lang) {
                    return Some(s);
                }
                if let Some((_, s)) = map.iter().find(|(k, _)| primary_language(k) == "en") {
                    return Some(s);
                }
                map.values().next().map(String::as_str)
            }
        }
    }

    /// The locale tags this text is authored in (empty for a plain string).
    pub fn locales(&self) -> Vec<&str> {
        match self {
            Text::Plain(_) => Vec::new(),
            Text::ByLocale(map) => map.keys().map(String::as_str).collect(),
        }
    }

    /// Normalize to a locale-keyed map: a plain string becomes `{ default_locale: s }`.
    fn to_map(&self, default_locale: &str) -> BTreeMap<String, String> {
        match self {
            Text::Plain(s) => BTreeMap::from([(default_locale.to_string(), s.clone())]),
            Text::ByLocale(map) => map.clone(),
        }
    }
}

/// The primary language subtag: `zh-CN` → `zh`.
pub(crate) fn primary_language(tag: &str) -> &str {
    tag.split(['-', '_']).next().unwrap_or(tag)
}

/// True when a variant segment reads as a language tag (`fr`, `zh-CN`). Variant names are
/// data and anything may appear (a local run leaves `ipad` or `uicheck` behind); the index
/// only claims a locale for one shaped like a locale.
fn is_locale_like(s: &str) -> bool {
    let mut parts = s.split('-');
    let Some(lang) = parts.next() else {
        return false;
    };
    ((2..=3).contains(&lang.len()) && lang.chars().all(|c| c.is_ascii_lowercase()))
        && parts.all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_alphanumeric()))
}

/// The locale an index entry is filed under: the one recorded at capture, else the one its
/// variant names, else the project's default when the variant names a theme (a themed capture
/// is a real run in the default locale); a bare capture has none.
fn entry_locale(e: &TargetEntry, fallback_locale: &str) -> Option<String> {
    let (theme, vlocale) = parse_variant(&e.variant);
    e.locale
        .clone()
        .or_else(|| vlocale.map(str::to_string))
        .or_else(|| theme.is_some().then(|| fallback_locale.to_string()))
}

/// `light-fr` → (Some("light"), Some("fr")); `fr` → (None, Some("fr")); `default` → (None,
/// None). Mirrors the capture matrix's `--variant` naming (script.rs).
fn parse_variant(name: &str) -> (Option<&str>, Option<&str>) {
    if name == "default" {
        return (None, None);
    }
    for theme in ["light", "dark"] {
        if name == theme {
            return (Some(theme), None);
        }
        if let Some(rest) = name.strip_prefix(theme).and_then(|r| r.strip_prefix('-')) {
            return (Some(theme), is_locale_like(rest).then_some(rest));
        }
    }
    (None, is_locale_like(name).then_some(name))
}

// ---------------------------------------------------------------------------
// File facts
// ---------------------------------------------------------------------------

/// Width/height straight out of the PNG IHDR; no image library for 8 fixed bytes.
pub(crate) fn png_dims(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 24 || &bytes[12..16] != b"IHDR" {
        return None;
    }
    let be = |o: usize| u32::from_be_bytes([bytes[o], bytes[o + 1], bytes[o + 2], bytes[o + 3]]);
    Some((be(16), be(20)))
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut h = day_process::sha256::Sha256::new();
    h.update(bytes);
    h.finalize().iter().fold(String::new(), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

/// `home` → `Home`, `list-item-100` → `List Item 100`: the label for a shot no metadata
/// titles (mirrors daysite's `shotLabel`).
fn derived_label(id: &str) -> String {
    let mut out = String::with_capacity(id.len());
    let mut start = true;
    for c in id.chars() {
        if c == '-' || c == '_' {
            out.push(' ');
            start = true;
        } else if start {
            out.extend(c.to_uppercase());
            start = false;
        } else {
            out.push(c);
        }
    }
    out
}

/// Now as `2026-08-13T21:04:05Z`. Hand-rolled (day-cli carries no time-format dependency);
/// the civil-from-days algorithm is Howard Hinnant's.
fn iso_utc_now() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let (days, rem) = (secs / 86_400, secs % 86_400);
    let (h, m, s) = (rem / 3600, (rem % 3600) / 60, rem % 60);
    let z = days as i64 + 719_468;
    let era = z / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if mo <= 2 { y + 1 } else { y };
    format!("{y:04}-{mo:02}-{d:02}T{h:02}:{m:02}:{s:02}Z")
}

// ---------------------------------------------------------------------------
// The per-target index (written by the dayscript runner)
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// Capture size (website docs "dayscript", "Capture size")
// ---------------------------------------------------------------------------

/// What a scripted run captures a desktop-class target at: a pixel size and the scale it is
/// rendered at. The window that produces it is `width / scale` by `height / scale` points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CaptureSize {
    /// Capture width in pixels.
    pub width: u32,
    /// Capture height in pixels.
    pub height: u32,
    /// Pixels per point.
    pub scale: f64,
}

impl CaptureSize {
    /// The window (capture region) size in points.
    pub fn points(&self) -> (u32, u32) {
        (
            (f64::from(self.width) / self.scale).round() as u32,
            (f64::from(self.height) / self.scale).round() as u32,
        )
    }
}

/// Parse `"<width>x<height>"` or `"<width>x<height>@<scale>"` (pixels). `"window"` is `None`:
/// capture at the app's own `[window]` size and the host display's scale.
pub fn parse_capture_size(text: &str, default_scale: f64) -> Result<Option<CaptureSize>, String> {
    let text = text.trim();
    if text.eq_ignore_ascii_case("window") {
        return Ok(None);
    }
    let bad = || {
        format!(
            "capture size {text:?}: expected <width>x<height> in pixels, optionally @<scale> \
             (2560x1600, 2880x1800@2), or \"window\""
        )
    };
    let (dims, scale) = match text.split_once('@') {
        Some((d, s)) => (d, s.trim().parse::<f64>().map_err(|_| bad())?),
        None => (text, default_scale),
    };
    let (w, h) = dims.split_once(['x', 'X', '×']).ok_or_else(bad)?;
    let width = w.trim().parse::<u32>().map_err(|_| bad())?;
    let height = h.trim().parse::<u32>().map_err(|_| bad())?;
    if width == 0 || height == 0 || !(scale.is_finite() && (0.5..=4.0).contains(&scale)) {
        return Err(bad());
    }
    // A window is a whole number of points; a size the scale does not divide would come back a
    // pixel off, which is exactly what a store's size check refuses.
    let whole = |px: u32| (f64::from(px) / scale).fract().abs() < 1e-9;
    if !whole(width) || !whole(height) {
        return Err(format!(
            "capture size {text:?}: {width}x{height} pixels is not a whole number of points at \
             scale {scale}"
        ));
    }
    Ok(Some(CaptureSize {
        width,
        height,
        scale,
    }))
}

/// The capture size a scripted run uses: `--capture-size`, else the `DAY_CAPTURE_SIZE`
/// environment variable (what a CI workflow sets without touching the command line), else
/// Day.toml `[screenshots]`, whose default is 2560x1600 at 2x.
pub fn capture_size(project: &Project, flag: Option<&str>) -> Result<Option<CaptureSize>, String> {
    let shots = &project.manifest.screenshots;
    let from_env = std::env::var("DAY_CAPTURE_SIZE")
        .ok()
        .filter(|v| !v.trim().is_empty());
    match flag.map(str::to_string).or(from_env) {
        Some(text) => parse_capture_size(&text, shots.desktop_scale),
        None => parse_capture_size(&shots.desktop_size, shots.desktop_scale)
            .map_err(|e| format!("Day.toml [screenshots]: {e}")),
    }
}

/// Whether a target's captures follow the capture size: the desktop toolkits and the web build.
/// A phone or tablet captures its device's own panel.
pub fn is_desktop_class(target: &crate::targets::Target) -> bool {
    matches!(
        target.kind,
        crate::targets::TargetKind::Desktop | crate::targets::TargetKind::Web
    )
}

/// The variables that carry a capture size to the app: `DAY_WINDOW` (the window, in points) and
/// `DAY_CAPTURE_SCALE` (what a backend that renders its own snapshot renders it at). A variable
/// the caller already set, through `--env` or the environment `day` runs in, is left alone, so
/// a responsive-layout run with `DAY_WINDOW=500x640` keeps its narrow window.
pub fn capture_envs(size: CaptureSize, given: &[(String, String)]) -> Vec<(String, String)> {
    let (w, h) = size.points();
    let mut out = Vec::new();
    let mut put = |key: &str, value: String| {
        let taken = given.iter().any(|(k, _)| k == key) || std::env::var_os(key).is_some();
        if !taken {
            out.push((key.to_string(), value));
        }
    };
    put("DAY_WINDOW", format!("{w}x{h}"));
    put("DAY_CAPTURE_SCALE", format!("{}", size.scale));
    out
}

/// The capture-display helper (resources/macos/capture-display.m, which says why it exists).
#[cfg(target_os = "macos")]
const CAPTURE_DISPLAY_M: &str = include_str!("../resources/macos/capture-display.m");

/// The running helper and the display id it answered with. Held for the life of this process:
/// the helper exits, and its display with it, when the pipe in here closes.
#[cfg(target_os = "macos")]
static CAPTURE_DISPLAY: std::sync::Mutex<Option<(std::process::Child, Option<String>)>> =
    std::sync::Mutex::new(None);

/// A display that composites at the capture's scale, for a macos-appkit scripted run: the
/// `CGDirectDisplayID` to hand the app as `DAY_WINDOW_SCREEN`, or `None` when a display the
/// host already has will do (or no virtual one could be made, which is reported and leaves the
/// run capturing at the display's own scale). Started once per `day` process and shared by
/// every run of a capture matrix.
///
/// `DAY_CAPTURE_DISPLAY=native` turns this off; `=virtual` makes the display even on a host
/// that does not need one, which is how the path is exercised on a HiDPI Mac.
///
/// `force` makes the virtual display whatever the attached ones are, as `=virtual` does: a
/// recorded run (`--video`) wants the app on a display of its own, not on the person's screen.
#[cfg(target_os = "macos")]
pub fn capture_display(size: CaptureSize, force: bool) -> Option<String> {
    use std::io::BufRead as _;
    let mode = std::env::var("DAY_CAPTURE_DISPLAY").unwrap_or_default();
    if mode == "native" {
        return None;
    }
    let mut slot = CAPTURE_DISPLAY.lock().ok()?;
    if let Some((_, id)) = slot.as_ref() {
        return id.clone();
    }
    let note = |why: &str| {
        let (w, h) = size.points();
        crate::ops::status(
            "Warning",
            &format!(
                "no {}x capture display ({why}); macos-appkit captures at this display's own \
                 scale, {w}x{h} pixels on a 1x display, and smaller where macOS shrinks the \
                 window to fit a smaller display",
                size.scale
            ),
        );
    };
    let helper = match materialize_capture_display() {
        Ok(path) => path,
        Err(e) => {
            note(&e);
            return None;
        }
    };
    let (w, h) = size.points();
    let mut command = std::process::Command::new(&helper);
    command
        .args([w.to_string(), h.to_string(), size.scale.to_string()])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped());
    if mode == "virtual" || force {
        command.arg("force");
    }
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(e) => {
            note(&format!("{}: {e}", helper.display()));
            return None;
        }
    };
    let mut line = String::new();
    if let Some(out) = child.stdout.take() {
        let _ = std::io::BufReader::new(out).read_line(&mut line);
    }
    let id = match line.trim().split_once(' ') {
        Some(("display", rest)) => {
            // `<id> <scale>`: the helper falls back to a 1x display where the window server never
            // brings one up at 2x, which still holds the whole window.
            let (id, got) = match rest.split_once(' ') {
                Some((id, got)) => (id, got.parse::<f64>().unwrap_or(size.scale)),
                None => (rest, size.scale),
            };
            if got < size.scale {
                let (w, h) = size.points();
                crate::ops::status(
                    "Warning",
                    &format!(
                        "virtual display {id} came up at {got}x, not {}x; macos-appkit captures \
                         {w}x{h} pixels",
                        size.scale
                    ),
                );
            } else {
                crate::ops::status(
                    "Capture",
                    &format!(
                        "virtual {}x display {id} ({})",
                        size.scale,
                        if mode == "virtual" {
                            "DAY_CAPTURE_DISPLAY=virtual"
                        } else if force {
                            "--video records it"
                        } else {
                            "no attached display has the scale"
                        }
                    ),
                );
            }
            crate::signals::register_child(child.id());
            Some(id.to_string())
        }
        Some(("unavailable", why)) => {
            note(why);
            None
        }
        _ => None, // "native": an attached display already has the scale
    };
    *slot = Some((child, id.clone()));
    id
}

/// Compile the capture-display helper with the host's clang into a version-stamped temp
/// location, once. Xcode's command-line tools are already a macos-appkit prerequisite, so this
/// adds none.
#[cfg(target_os = "macos")]
fn materialize_capture_display() -> Result<PathBuf, String> {
    materialize_helper("day-capture-display", CAPTURE_DISPLAY_M, &["Cocoa"])
}

/// Compile one of the embedded Objective-C helpers (`resources/macos/*.m`) as `name`, linked
/// against `frameworks`, into a temp directory stamped with the CLI version and the source's
/// digest, so an edited helper is rebuilt and an unchanged one is not.
#[cfg(target_os = "macos")]
fn materialize_helper(name: &str, source: &str, frameworks: &[&str]) -> Result<PathBuf, String> {
    let digest = &sha256_hex(source.as_bytes())[..12];
    let dir = std::env::temp_dir().join(format!("{name}-{}-{digest}", env!("CARGO_PKG_VERSION")));
    let bin = dir.join(name);
    if bin.exists() {
        return Ok(bin);
    }
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let src = dir.join(format!("{name}.m"));
    std::fs::write(&src, source).map_err(|e| format!("{}: {e}", src.display()))?;
    // Built beside its final name and renamed, so a concurrent `day` never runs half a binary.
    let staged = dir.join(format!("{name}.{}", std::process::id()));
    let mut command = std::process::Command::new("xcrun");
    command.args(["clang", "-fobjc-arc", "-O1"]);
    for framework in frameworks {
        command.args(["-framework", framework]);
    }
    let out = command
        .arg(&src)
        .arg("-o")
        .arg(&staged)
        .output()
        .map_err(|e| format!("xcrun clang: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "compiling {name} failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    std::fs::rename(&staged, &bin).map_err(|e| format!("{}: {e}", bin.display()))?;
    Ok(bin)
}

/// The recorder for `day launch --video` on macos-appkit (resources/macos/record-display.m).
#[cfg(target_os = "macos")]
const RECORD_DISPLAY_M: &str = include_str!("../resources/macos/record-display.m");

/// The capture display `capture_display` made, if it made one.
#[cfg(target_os = "macos")]
fn active_capture_display() -> Option<String> {
    CAPTURE_DISPLAY
        .lock()
        .ok()?
        .as_ref()
        .and_then(|(_, id)| id.clone())
}

/// No capture display off macOS: the other desktop backends render their own snapshot at the
/// stated scale, or (XAML) read back a display this tool cannot stand in for.
#[cfg(not(target_os = "macos"))]
pub fn capture_display(_size: CaptureSize, _force: bool) -> Option<String> {
    None
}

/// One capture in a target's `gallery.json` (`build/day/screenshots/<target>/gallery.json`).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TargetEntry {
    pub file: String,
    pub variant: String,
    /// The `--device` slug this capture was taken on, when the run named one: the extra path
    /// level under the target (docs/screenshots.md). `None` for a single-device project, which
    /// keeps the index of every app that does not use device profiles byte-identical.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
    pub shot: String,
    /// The locale the capture was taken in: the run's `--locale`, else the app's default
    /// locale, stamped by the runner so no reader has to decode the variant name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub locale: Option<String>,
    /// The theme the capture was taken in (`light`, `dark`), when the run set one; stamped by
    /// the runner for the same reason.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub theme: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<Text>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub caption: Option<Text>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub bytes: u64,
    pub sha256: String,
}

#[derive(Default, Serialize, Deserialize)]
struct TargetIndex {
    generator: String,
    target: String,
    screenshots: Vec<TargetEntry>,
}

/// Build a [`TargetEntry`] for a capture the runner just saved.
pub fn target_entry(
    path: &Path,
    variant: &str,
    device: Option<&str>,
    shot: &str,
    locale: Option<&str>,
    meta: Option<&ShotMeta>,
) -> Option<TargetEntry> {
    let bytes = std::fs::read(path).ok()?;
    let dims = png_dims(&bytes);
    Some(TargetEntry {
        file: path.file_name()?.to_string_lossy().into_owned(),
        variant: variant.to_string(),
        device: device.map(str::to_string),
        shot: shot.to_string(),
        locale: locale.map(str::to_string),
        theme: parse_variant(variant).0.map(str::to_string),
        title: meta.and_then(|m| m.title.clone()),
        caption: meta.and_then(|m| m.caption.clone()),
        source: meta.and_then(|m| m.source.clone()),
        width: dims.map(|d| d.0),
        height: dims.map(|d| d.1),
        bytes: bytes.len() as u64,
        sha256: sha256_hex(&bytes),
    })
}

/// Upsert `entries` into `<screenshots_root>/<target>/gallery.json`, keyed by
/// (device, variant, file). Entries whose files no longer exist are dropped, so a trimmed
/// walkthrough trims the index.
///
/// The index stays one file per target even when captures come from several devices: a device is
/// a dimension of a capture, like its theme and its locale, not a separate target.
pub fn record_target_entries(screenshots_root: &Path, target: &str, entries: Vec<TargetEntry>) {
    if entries.is_empty() {
        return;
    }
    let target_dir = screenshots_root.join(target);
    // A device profile's captures get their own index, `<target>/<device>/gallery.json`. Two
    // profiles of one target run on two CI runners and upload two artifacts, and when both
    // carried `<target>/gallery.json` the two files collided on merge: `download-artifact`
    // extracts artifacts concurrently, so the survivor was garbled, and every capture of the
    // target lost its metadata (Day-Showcase, 2026-09-24). `index` reads both layouts.
    let device = entries
        .iter()
        .map(|e| e.device.clone())
        .reduce(|a, b| if a == b { a } else { None })
        .flatten();
    let path = match &device {
        Some(d) => target_dir.join(d).join("gallery.json"),
        None => target_dir.join("gallery.json"),
    };
    let mut index: TargetIndex = std::fs::read_to_string(&path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    index.generator = "day launch --script".into();
    index.target = target.into();
    // A target-level index from before the per-device layout may still describe this device;
    // its entries would shadow the fresh ones, so they leave that file now.
    if let Some(d) = &device {
        let shared = target_dir.join("gallery.json");
        if let Some(mut old) = std::fs::read_to_string(&shared)
            .ok()
            .and_then(|t| serde_json::from_str::<TargetIndex>(&t).ok())
            && old
                .screenshots
                .iter()
                .any(|e| e.device.as_deref() == Some(d))
        {
            old.screenshots.retain(|e| e.device.as_deref() != Some(d));
            if let Ok(json) = serde_json::to_string_pretty(&old) {
                let _ = std::fs::write(&shared, json + "\n");
            }
        }
    }
    for e in entries {
        if let Some(slot) = index
            .screenshots
            .iter_mut()
            .find(|s| s.device == e.device && s.variant == e.variant && s.file == e.file)
        {
            *slot = e;
        } else {
            index.screenshots.push(e);
        }
    }
    index.screenshots.retain(|e| {
        let mut p = target_dir.clone();
        if let Some(d) = &e.device {
            p = p.join(d);
        }
        p.join(&e.variant).join(&e.file).exists()
    });
    if let Ok(json) = serde_json::to_string_pretty(&index) {
        let _ = std::fs::write(&path, json + "\n");
    }
}

// ---------------------------------------------------------------------------
// dayscript metadata (shared with script.rs and lint.rs)
// ---------------------------------------------------------------------------

/// The gallery metadata a `screenshot:` step may carry (§14.7). Runner-side only: the runner
/// strips these keys before the step reaches the engine, so they are invisible to apps.
#[derive(Clone, Debug, Default)]
pub struct ShotMeta {
    pub title: Option<Text>,
    pub caption: Option<Text>,
    pub source: Option<String>,
    /// The step carried `store:`, the key that once marked a capture for the store listing. The
    /// listing is declared in `store/storefront.toml` `[screenshots]` now (§14.7); the key is stripped
    /// and the runner says so once.
    pub legacy_store: bool,
}

/// Take the metadata out of a runner step object (leaving the step engine-clean).
pub fn extract_meta(step: &mut serde_json::Map<String, serde_json::Value>) -> ShotMeta {
    let text = |v: serde_json::Value| serde_json::from_value::<Text>(v).ok();
    ShotMeta {
        title: step.remove("title").and_then(text),
        caption: step.remove("caption").and_then(text),
        source: step
            .remove("source")
            .and_then(|v| v.as_str().map(str::to_string)),
        legacy_store: step.remove("store").is_some(),
    }
}

/// Every `screenshot:` step's (name, metadata) in a dayscript file: `day lint`'s view.
pub fn script_screenshot_meta(path: &Path) -> Vec<(String, ShotMeta)> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let Ok(script) = day_script_protocol::Script::from_yaml(&text) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in script.steps {
        if let day_script_protocol::Step::Screenshot { name, .. } = entry.step {
            let mut annotations = entry.annotations;
            out.push((name, extract_meta(&mut annotations)));
        }
    }
    out
}

// ---------------------------------------------------------------------------
// `day screenshot index`: the merger
// ---------------------------------------------------------------------------

/// `website/site.toml`, for the published host and base path. Absent is fine; the index
/// carries paths only.
fn site_host(project_root: &Path) -> Option<(String, String)> {
    #[derive(Deserialize)]
    struct SiteToml {
        host: Option<String>,
    }
    let text = std::fs::read_to_string(project_root.join("website/site.toml")).ok()?;
    let site: SiteToml = toml::from_str(&text).ok()?;
    let host = site.host?;
    // `host` may carry a base path (a github.io project page); split origin from base so
    // published URLs come out right either way.
    let rest = host.split_once("://")?;
    let (origin, base) = match rest.1.split_once('/') {
        Some((h, path)) => (
            format!("{}://{h}", rest.0),
            format!("/{}", path.trim_end_matches('/')),
        ),
        None => (host.clone(), String::new()),
    };
    Some((origin, base))
}

/// A comparison gallery may deliberately publish a development toolkit on its host OS.
/// Keep the usual publication defaults for every site that does not opt in.
fn gallery_included_targets(project_root: &Path) -> Result<Vec<String>, String> {
    #[derive(Default, Deserialize)]
    struct Gallery {
        #[serde(default, rename = "include-targets")]
        include_targets: Vec<String>,
    }
    #[derive(Deserialize)]
    struct Site {
        #[serde(default)]
        gallery: Gallery,
    }
    let path = project_root.join("website/site.toml");
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(format!("{}: {error}", path.display())),
    };
    let site: Site = toml::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    for target in &site.gallery.include_targets {
        if crate::targets::find(target).is_none() {
            return Err(format!(
                "{}: gallery.include-targets contains unknown target {target:?}",
                path.display()
            ));
        }
    }
    Ok(site.gallery.include_targets)
}

/// The app's default locale for normalizing plain-string titles: `en` when the app has it,
/// else its first translation locale, else `en`.
fn default_locale(project_root: &Path) -> String {
    let fluent = crate::localize::survey(project_root).fluent;
    if fluent.iter().any(|l| l == "en") || fluent.is_empty() {
        "en".into()
    } else {
        fluent[0].clone()
    }
}

pub struct IndexOptions {
    /// Capture trees (`<target>/<variant>/<shot>.png`). Empty = `build/day/screenshots`.
    pub screenshot_paths: Vec<PathBuf>,
    /// Output file. Default: `gallery.json` in the first tree.
    pub out: Option<PathBuf>,
}

/// A capture's path under its target directory, with the device level when it has one.
fn capture_path(tdir: &Path, device: Option<&str>, variant: &str, file: &str) -> PathBuf {
    let mut p = tdir.to_path_buf();
    if let Some(d) = device {
        p = p.join(d);
    }
    p.join(variant).join(file)
}

/// Every `(device, variant, dir)` under a target directory, sorted.
///
/// Distinguishes a device level from a variant level by content: a directory whose children are
/// all directories is a device holding variants; one that holds files is a variant holding
/// captures. A device's own `gallery.json` (the index the runner writes beside its variants)
/// does not make it a variant. An empty directory counts as a variant, which contributes
/// nothing either way.
fn variant_dirs(tdir: &Path) -> Vec<(Option<String>, String, PathBuf)> {
    fn subdirs(p: &Path) -> Vec<(String, PathBuf)> {
        let mut v: Vec<(String, PathBuf)> = std::fs::read_dir(p).map_or_default(|rd| {
            rd.flatten()
                .filter(|e| e.path().is_dir())
                .filter_map(|e| e.file_name().to_str().map(|n| (n.to_string(), e.path())))
                .collect()
        });
        v.sort();
        v
    }
    fn holds_only_dirs(p: &Path) -> bool {
        let mut any = false;
        let Ok(rd) = std::fs::read_dir(p) else {
            return false;
        };
        for e in rd.flatten() {
            if e.file_name() == "gallery.json" {
                continue;
            }
            any = true;
            if !e.path().is_dir() {
                return false;
            }
        }
        any
    }
    let mut out = Vec::new();
    for (name, dir) in subdirs(tdir) {
        if holds_only_dirs(&dir) {
            for (vname, vdir) in subdirs(&dir) {
                out.push((Some(name.clone()), vname, vdir));
            }
        } else {
            out.push((None, name, dir));
        }
    }
    out
}

/// Merge capture trees into the unified `gallery.json` (the file app sites publish at
/// `<host>/gallery/gallery.json` and site builds parse). Returns the path written.
pub fn index(project: &Project, opts: &IndexOptions) -> Result<PathBuf, String> {
    let roots = if opts.screenshot_paths.is_empty() {
        vec![crate::ops::staged_root(project).join("screenshots")]
    } else {
        opts.screenshot_paths.clone()
    };
    let out = opts
        .out
        .clone()
        .unwrap_or_else(|| roots[0].join("gallery.json"));
    let host = site_host(&project.root);
    let included_targets = gallery_included_targets(&project.root)?;
    let fallback_locale = default_locale(&project.root);

    // Collect per target, first tree wins on a (target, variant, file) collision.
    let mut by_target: BTreeMap<String, Vec<TargetEntry>> = BTreeMap::new();
    // Targets whose entries came from a per-target index, which preserves the dayscript's
    // declaration order; bare directory scans only offer alphabetical order.
    let mut script_ordered: Vec<String> = Vec::new();
    for root in &roots {
        let Ok(targets) = std::fs::read_dir(root) else {
            continue;
        };
        for t in targets.flatten() {
            let tdir = t.path();
            let Some(target) = t.file_name().to_str().map(str::to_string) else {
                continue;
            };
            if !tdir.is_dir()
                || target == "_drive"
                || (SKIP_DIRS.contains(&target.as_str()) && !included_targets.contains(&target))
            {
                continue;
            }
            // The target's index, and each device profile's own (`<target>/<device>/
            // gallery.json`, which is how the runner writes a device's captures so two
            // profiles' artifacts never collide on one file).
            let mut known: TargetIndex = std::fs::read_to_string(tdir.join("gallery.json"))
                .ok()
                .and_then(|s| serde_json::from_str(&s).ok())
                .unwrap_or_default();
            for (device, _, _) in variant_dirs(&tdir) {
                let Some(device) = device else {
                    continue;
                };
                let per_device = tdir.join(&device).join("gallery.json");
                if known
                    .screenshots
                    .iter()
                    .any(|e| e.device.as_deref() == Some(device.as_str()))
                    && !per_device.exists()
                {
                    continue;
                }
                if let Some(more) = std::fs::read_to_string(&per_device)
                    .ok()
                    .and_then(|s| serde_json::from_str::<TargetIndex>(&s).ok())
                {
                    known.screenshots.extend(more.screenshots);
                }
            }
            if !known.screenshots.is_empty() && !script_ordered.contains(&target) {
                script_ordered.push(target.clone());
            }
            let list = by_target.entry(target).or_default();
            // The per-target index leads, in its order, which is the dayscript's declaration
            // order. Files stay the truth: an entry whose file is gone contributes nothing.
            for e in &known.screenshots {
                if capture_path(&tdir, e.device.as_deref(), &e.variant, &e.file).exists()
                    && !list
                        .iter()
                        .any(|x| x.device == e.device && x.variant == e.variant && x.file == e.file)
                {
                    list.push(e.clone());
                }
            }
            // Then the tree walk backfills captures no index describes (bare, derived facts).
            //
            // A target's children are either variant directories (`dark-fr/`) or device
            // directories that each hold variants (`ipad/dark-fr/`, docs/screenshots.md). The
            // two are told apart by what is inside: a directory holding only directories is a
            // device level. Guessing from the name would be worse: a device slug and a variant
            // name are both free-form, and `ipad` reads exactly like a variant.
            for (device, vname, vdir) in variant_dirs(&tdir) {
                let Ok(files) = std::fs::read_dir(&vdir) else {
                    continue;
                };
                let mut fnames: Vec<String> = files
                    .flatten()
                    .filter_map(|f| f.file_name().to_str().map(str::to_string))
                    .filter(|f| f.to_lowercase().ends_with(".png"))
                    .collect();
                fnames.sort();
                for fname in fnames {
                    if list.iter().any(|e| {
                        e.device.as_deref() == device.as_deref()
                            && e.variant == vname
                            && e.file == fname
                    }) {
                        continue; // an earlier tree already provided it
                    }
                    let shot = fname.trim_end_matches(".png").to_string();
                    if let Some(e) = target_entry(
                        &vdir.join(&fname),
                        &vname,
                        device.as_deref(),
                        &shot,
                        None,
                        None,
                    ) {
                        list.push(e);
                    }
                }
            }
        }
    }

    // Platform order: the target vocabulary's presentation order, unknowns appended.
    let mut platforms: Vec<String> = crate::targets::TARGETS
        .iter()
        .map(|t| t.name.to_string())
        .filter(|n| by_target.contains_key(n))
        .collect();
    for t in by_target.keys() {
        if !platforms.contains(t) {
            platforms.push(t.clone());
        }
    }

    // Shot order: first appearance, from the script-ordered targets first (their per-target
    // index preserves the dayscript's declaration order), then any bare-scanned stragglers
    // (alphabetical is all a directory walk can offer).
    let mut order_walk: Vec<&String> = platforms
        .iter()
        .filter(|p| script_ordered.contains(p))
        .collect();
    order_walk.extend(platforms.iter().filter(|p| !script_ordered.contains(p)));
    let mut shot_order: Vec<String> = Vec::new();
    let mut shot_meta: BTreeMap<String, ShotMeta> = BTreeMap::new();
    for platform in order_walk {
        for e in &by_target[platform] {
            if !shot_order.contains(&e.shot) {
                shot_order.push(e.shot.clone());
            }
            let m = shot_meta.entry(e.shot.clone()).or_default();
            if m.title.is_none() {
                m.title.clone_from(&e.title);
            }
            if m.caption.is_none() {
                m.caption.clone_from(&e.caption);
            }
            if m.source.is_none() {
                m.source.clone_from(&e.source);
            }
        }
    }

    let mut themes: Vec<String> = Vec::new();
    let mut locales: Vec<String> = Vec::new();
    let mut screenshots = Vec::new();
    for platform in &platforms {
        let (os, toolkit) = crate::targets::TARGETS
            .iter()
            .find(|t| t.name == *platform)
            .map_or_else(
                || {
                    let (os, tk) = platform.split_once('-').unwrap_or((platform, ""));
                    (os.to_string(), tk.to_string())
                },
                |t| (t.os.to_string(), t.toolkit.to_string()),
            );
        let mut entries: Vec<&TargetEntry> = by_target[platform].iter().collect();
        entries.sort_by(|a, b| {
            let ra = shot_order.iter().position(|s| *s == a.shot);
            let rb = shot_order.iter().position(|s| *s == b.shot);
            ra.cmp(&rb).then_with(|| a.variant.cmp(&b.variant))
        });
        for e in entries {
            let theme = e.theme.as_deref().or_else(|| parse_variant(&e.variant).0);
            let locale = entry_locale(e, &fallback_locale);
            if let Some(t) = theme
                && !themes.iter().any(|x| x == t)
            {
                themes.push(t.to_string());
            }
            if let Some(l) = &locale
                && !locales.contains(l)
            {
                locales.push(l.clone());
            }
            let meta = shot_meta.get(&e.shot);
            let for_locale = locale.as_deref().unwrap_or(&fallback_locale);
            let title = meta
                .and_then(|m| m.title.as_ref())
                .and_then(|t| t.resolve(for_locale))
                .map_or_else(|| derived_label(&e.shot), str::to_string);
            let caption = meta
                .and_then(|m| m.caption.as_ref())
                .and_then(|c| c.resolve(for_locale))
                .map(str::to_string);
            // The device level, where the capture has one, is part of the published path as well
            // as its own field: a consumer that only reads `path` still resolves the right image,
            // and one that groups by device does not have to parse it back out
            // (docs/screenshots.md).
            let path = match &e.device {
                Some(d) => format!("gallery/{platform}/{d}/{}/{}", e.variant, e.file),
                None => format!("gallery/{platform}/{}/{}", e.variant, e.file),
            };
            screenshots.push(serde_json::json!({
                "file": e.file,
                "path": path,
                "url": host.as_ref().map(|(o, b)| format!("{o}{b}/{path}")),
                "shot": e.shot,
                "title": title,
                "caption": caption,
                "platform": platform,
                "device": e.device,
                "os": os,
                "toolkit": toolkit,
                "variant": e.variant,
                "theme": theme,
                "locale": locale,
                "width": e.width,
                "height": e.height,
                "bytes": e.bytes,
                "sha256": e.sha256,
            }));
        }
    }

    let shots: Vec<serde_json::Value> = shot_order
        .iter()
        .map(|id| {
            let m = shot_meta.get(id).cloned().unwrap_or_default();
            serde_json::json!({
                "id": id,
                "title": m.title.map(|t| t.to_map(&fallback_locale)),
                "caption": m.caption.map(|c| c.to_map(&fallback_locale)),
                "source": m.source,
            })
        })
        .collect();

    // The listings (§14.7): `store/storefront.toml` `[storefront.<target>…screenshots]` resolved for
    // every captured target, so a consumer selects on the index alone. Per target: `website`,
    // one list per device kind and locale the target captured, for its page's rows, and
    // `stores`, the same per store it declares. Each item is a shot id and the theme to take.
    let declared = crate::store::read(project).map_or_default(|l| l.app);
    // The stores' rules, for the store each target publishes through: its list is written
    // whether or not the declaration names the store.
    let loaded_rules = crate::store::StoreRules::load(project, None).ok();
    let store_rules: &crate::store::StoreRules = match &loaded_rules {
        Some(r) => r,
        None => crate::store::StoreRules::builtin(),
    };
    let mut listings = serde_json::Map::new();
    for platform in &platforms {
        // Only a target with screenshot lists gets a listing: a target table holding submission
        // info alone would resolve to empty lists, and a consumer reads an empty list as "show
        // nothing" (Day-Rise's iOS page showed no captures while its gallery had 16, 2026-09-24).
        if !declared.declares_screenshots(platform) {
            continue;
        }
        let target = crate::targets::find(platform);
        let mut kinds: BTreeSet<String> = by_target[platform]
            .iter()
            .map(|e| match target {
                Some(t) => crate::store::capture_kind(t, e.device.as_deref()),
                None => e.device.clone().unwrap_or_else(|| "default".to_string()),
            })
            .collect();
        // Every list is resolved per locale the target captured, keyed as the entries above
        // are (a capture with no locale at all files under `default`), so a consumer matching
        // a capture's kind and locale finds its list without knowing the fallback rules.
        let mut per_locale: BTreeSet<String> = by_target[platform]
            .iter()
            .map(|e| entry_locale(e, &fallback_locale).unwrap_or_else(|| "default".to_string()))
            .collect();
        let mut stores = serde_json::Map::new();
        // Every store the declaration names, and the store the rules stage for the target
        // whether the declaration names it or not: a target-level list serves the store's
        // listing as well as the website's (docs/store.md), and the stager and the App Fair's
        // queue read a store's captures from this block alone. Games-Fair declared
        // `[storefront.android-material.screenshots]` and nothing per store, its release's index
        // carried an empty `stores`, and the queue refused the submission as "declares none"
        // (v2.1.9, 2026-09-25).
        let mut store_names: BTreeSet<String> = declared.stores(platform).into_iter().collect();
        if let Some((key, _)) = store_rules.store_for(platform) {
            store_names.insert(key.to_string());
        }
        for store in store_names {
            kinds.extend(declared.declared_kinds(platform, &store));
            per_locale.extend(declared.declared_locales(platform, &store));
            // A store's block carries the kinds its rules list (phone and tablet for Play,
            // iPhone and iPad for the App Store) and any the declaration names for it; a
            // capture on some other profile — the optional API-floor row a CI matrix adds,
            // say — belongs to the website's rows, not to a listing the store would refuse it
            // from. A store the rules know by name only keeps every captured kind.
            let rule_kinds: Vec<String> = store_rules
                .store_for(platform)
                .filter(|(key, _)| *key == store)
                .map_or_default(|(_, r)| {
                    r.kinds().into_iter().map(|(k, _)| k.to_string()).collect()
                });
            let named: BTreeSet<String> = declared
                .declared_kinds(platform, &store)
                .into_iter()
                .collect();
            let store_kinds: Vec<&String> = kinds
                .iter()
                .filter(|k| rule_kinds.is_empty() || rule_kinds.contains(k) || named.contains(*k))
                .collect();
            let mut per_kind = serde_json::Map::new();
            for kind in store_kinds {
                let mut lists = serde_json::Map::new();
                for locale in &per_locale {
                    lists.insert(
                        locale.clone(),
                        serde_json::to_value(declared.store_kind(platform, &store, kind, locale))
                            .unwrap_or_default(),
                    );
                }
                per_kind.insert(kind.clone(), serde_json::Value::Object(lists));
            }
            stores.insert(store, serde_json::Value::Object(per_kind));
        }
        // The website's rows: one list per device kind the target captured, per locale.
        kinds.extend(declared.declared_kinds(platform, ""));
        per_locale.extend(declared.declared_locales(platform, ""));
        let mut website = serde_json::Map::new();
        for kind in &kinds {
            let mut lists = serde_json::Map::new();
            for locale in &per_locale {
                lists.insert(
                    locale.clone(),
                    serde_json::to_value(declared.website(platform, kind, locale))
                        .unwrap_or_default(),
                );
            }
            website.insert(kind.clone(), serde_json::Value::Object(lists));
        }
        listings.insert(
            platform.clone(),
            serde_json::json!({
                "website": website,
                "stores": stores,
            }),
        );
    }

    let doc = serde_json::json!({
        "generator": "day screenshot index",
        "generated": iso_utc_now(),
        "site": host.as_ref().map(|(o, b)| format!("{o}{b}")),
        "themes": themes,
        "locales": locales,
        "platforms": platforms,
        "shots": shots,
        "screenshots": screenshots,
        "listings": listings,
    });
    if let Some(parent) = out.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::write(
        &out,
        serde_json::to_string_pretty(&doc).map_err(|e| e.to_string())? + "\n",
    )
    .map_err(|e| e.to_string())?;
    eprintln!(
        "{BOLD}      Index{BOLD:#} {} shot(s), {} capture(s) on {} target(s) → {}",
        shot_order.len(),
        screenshots.len(),
        platforms.len(),
        out.display()
    );
    Ok(out)
}

// ---------------------------------------------------------------------------
// The screenshot bundle (`day screenshot pack` / `unpack`)
// ---------------------------------------------------------------------------
//
// A run's captures are near-copies of each other: one page in eight variants, forty pages
// sharing a sidebar. PNG compresses each file alone and sees none of that; an xz window of
// hundreds of megabytes sees all of it, as long as the PNG data inside the archive is not
// compressed first. So the bundle is a plain `.tar.xz` of PNG files written with stored deflate
// blocks and no row filter (`stored_png`), which any tar reads back as ordinary PNG files, and
// which xz compresses across captures. Measured on Day-Showcase v0.4.25's iPad captures (392
// files, 2752×2064): 191 MB as compressed PNG files, 120 MB as their `.tar.gz`, 20.6 MB here.
//
// The layout, which docs/screenshot-archive.md states for other tools:
//
// - The tar's first entry is `SHA256SUMS`, in `sha256sum -c` form, naming every other entry;
//   `unpack` checks each entry against it as it streams by, and so can `sha256sum`. A merged
//   bundle's `gallery.json` follows it, then the captures.
// - The captures of one tree are ordered by shot, then variant, so a page's variants sit
//   next to each other inside the window.
// - The file is a concatenation of xz streams, which xz and every tar read as one: a header
//   stream (`SHA256SUMS`, and the index when there is one), one body stream per capture tree
//   (its entries, with no end-of-archive marker), and a trailer stream (the marker). A
//   per-tree bundle is that tree's body between its own header and the same trailer, so the
//   merged bundle and the per-tree ones share their compressed bodies and are assembled by
//   concatenation; compressing a tree happens once.

/// The `archive.format` this CLI writes and reads.
pub const ARCHIVE_FORMAT: &str = "tar.xz";
/// The checksum list every bundle opens with.
const SUMS_FILE: &str = "SHA256SUMS";
/// The xz dictionary never exceeds this: a decoder allocates the dictionary, and an encoder
/// about ten times it. 256 MiB spans fifteen iPad captures, which is more than a shot's
/// variants; 1 GiB wrote a file 2% smaller for four times the memory.
const MAX_DICT: u64 = 256 << 20;
/// A tar header or data block.
const BLOCK: usize = 512;

/// Options for [`pack`].
pub struct PackOptions {
    /// The capture trees to bundle, in order. Each becomes one body stream.
    pub roots: Vec<PathBuf>,
    /// The bundle to write: every tree, and the index when there is one.
    pub out: PathBuf,
    /// A merged index (`day screenshot index`) describing the trees' captures. Written into the
    /// bundle as `gallery.json`, with each capture's archived size and sha-256, in place of any
    /// `gallery.json` at a tree's root.
    pub index: Option<PathBuf>,
    /// Where the index is written with an `archive` block describing the finished bundle.
    pub index_out: Option<PathBuf>,
    /// A directory to write one bundle per tree into, named after the tree's directory
    /// (`screenshots-ios-uikit-ipad` → `screenshots-ios-uikit-ipad.tar.xz`).
    pub each: Option<PathBuf>,
}

/// Options for [`unpack`].
pub struct UnpackOptions {
    /// The bundle.
    pub archive: PathBuf,
    /// The directory to write the tree into. `None` checks the bundle and writes nothing.
    pub out: Option<PathBuf>,
}

/// One file of a tree as it goes into a bundle.
struct Entry {
    /// The tar path, `/`-separated, relative to the tree.
    path: String,
    /// The file on disk.
    source: PathBuf,
    /// Size and sha-256 as archived: of the stored PNG for a capture, of the file otherwise.
    bytes: u64,
    sha256: String,
}

/// Write a PNG's pixels as a PNG with stored deflate blocks and no row filter: the same image,
/// with its rows readable to the compressor around it.
fn stored_png(path: &Path) -> Result<Vec<u8>, String> {
    let (width, height, pixels, bytes) = decode_png(path)?;
    let mut out = Vec::with_capacity(bytes.len() + bytes.len() / 1000 + 1024);
    let mut encoder = png::Encoder::new(&mut out, width, height);
    encoder.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
    encoder.set_color(if pixels == "rgba" {
        png::ColorType::Rgba
    } else {
        png::ColorType::Rgb
    });
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::NoCompression);
    encoder.set_filter(png::Filter::NoFilter);
    let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
    writer.write_image_data(&bytes).map_err(|e| e.to_string())?;
    writer.finish().map_err(|e| e.to_string())?;
    Ok(out)
}

fn is_png(path: &str) -> bool {
    path.to_ascii_lowercase().ends_with(".png")
}

/// The files of a tree in bundle order, split into its root-level files (a run's `index.html`
/// page, a root `gallery.json`), which go into the tree's own header stream, and the rest, its
/// body: the indexes under the targets first, then the captures by their group, shot and
/// variant, so one shot's variants are adjacent. The sizes and hashes are of the files as they
/// will be archived.
fn tree_entries(root: &Path, skip_root_index: bool) -> Result<(Vec<Entry>, Vec<Entry>), String> {
    let mut files: Vec<(String, PathBuf)> = Vec::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(dir) = pending.pop() {
        let listing = std::fs::read_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        for entry in listing {
            let entry = entry.map_err(|e| e.to_string())?;
            let path = entry.path();
            if path.is_dir() {
                pending.push(path);
            } else if path.is_file() {
                let rel = path
                    .strip_prefix(root)
                    .map_err(|e| e.to_string())?
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
                    .join("/");
                if rel == SUMS_FILE || (skip_root_index && rel == "gallery.json") {
                    continue;
                }
                files.push((rel, path));
            }
        }
    }
    // (captures last, their group, their shot, their variant); others by path.
    let key = |rel: &str| -> (bool, String, String, String) {
        if !is_png(rel) {
            return (false, rel.to_string(), String::new(), String::new());
        }
        let mut parts: Vec<&str> = rel.split('/').collect();
        let file = parts.pop().unwrap_or_default().to_string();
        let variant = parts.pop().unwrap_or_default().to_string();
        (true, parts.join("/"), file, variant)
    };
    files.sort_by_cached_key(|(rel, _)| key(rel));
    let jobs: Vec<(bool, PathBuf)> = files
        .iter()
        .map(|(rel, path)| (is_png(rel), path.clone()))
        .collect();
    let decoded = decode_ahead(jobs.into_iter().map(|(png, path)| {
        move || -> Result<Vec<u8>, String> {
            if png {
                stored_png(&path)
            } else {
                std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))
            }
        }
    }));
    let mut head = Vec::new();
    let mut body = Vec::with_capacity(files.len());
    for ((rel, path), bytes) in files.into_iter().zip(decoded) {
        let bytes = bytes?;
        let entry = Entry {
            path: rel,
            source: path,
            bytes: bytes.len() as u64,
            sha256: sha256_hex(&bytes),
        };
        if entry.path.contains('/') {
            body.push(entry);
        } else {
            head.push(entry);
        }
    }
    Ok((head, body))
}

/// Run `jobs` on worker threads and hand back their results in order, a few ahead of the
/// consumer at most: a stored iPad capture is 17 MB.
fn decode_ahead<T: Send + 'static>(
    jobs: impl Iterator<Item = impl FnOnce() -> Result<T, String> + Send + 'static>,
) -> impl Iterator<Item = Result<T, String>> {
    let ahead = worker_count().clamp(1, 6);
    let mut pending: std::collections::VecDeque<std::thread::JoinHandle<Result<T, String>>> =
        std::collections::VecDeque::new();
    let mut jobs = jobs.fuse();
    std::iter::from_fn(move || {
        while pending.len() < ahead {
            let Some(job) = jobs.next() else { break };
            pending.push_back(std::thread::spawn(job));
        }
        let handle = pending.pop_front()?;
        Some(
            handle
                .join()
                .unwrap_or_else(|_| Err("a worker thread panicked".into())),
        )
    })
}

fn worker_count() -> usize {
    std::thread::available_parallelism().map_or(2, std::num::NonZero::get)
}

/// The `SHA256SUMS` text for `entries`: one line per path. Two trees may carry one path (an
/// index of a target two device profiles share) as long as the bytes agree; a path with two
/// contents would unpack to one of them, so it is refused.
fn sums_text(entries: &[&Entry]) -> Result<String, String> {
    let mut seen: BTreeMap<&str, &str> = BTreeMap::new();
    let mut text = String::new();
    for e in entries {
        match seen.get(e.path.as_str()) {
            Some(sum) if *sum == e.sha256 => {}
            Some(_) => {
                return Err(format!(
                    "{}: two trees carry this path with different contents",
                    e.path
                ));
            }
            None => {
                seen.insert(&e.path, &e.sha256);
                let _ = writeln!(text, "{}  {}", e.sha256, e.path);
            }
        }
    }
    Ok(text)
}

// ---- tar ----------------------------------------------------------------------------------

/// A ustar header for a regular file. Owner, group and time are zero, so two bundles of the
/// same files are the same bytes.
fn tar_header(path: &str, size: u64) -> Result<[u8; BLOCK], String> {
    let (prefix, name) = if path.len() <= 100 {
        ("", path)
    } else {
        // ustar splits a long path at a `/` into a 155-byte prefix and a 100-byte name.
        let cut = path[..path.len().min(156)]
            .rfind('/')
            .filter(|&i| path.len() - i - 1 <= 100)
            .ok_or_else(|| format!("{path}: too long for a tar entry"))?;
        (&path[..cut], &path[cut + 1..])
    };
    let mut h = [0u8; BLOCK];
    let put = |h: &mut [u8; BLOCK], at: usize, text: &str| {
        h[at..at + text.len()].copy_from_slice(text.as_bytes());
    };
    put(&mut h, 0, name);
    put(&mut h, 100, "0000644\0");
    put(&mut h, 108, "0000000\0");
    put(&mut h, 116, "0000000\0");
    put(&mut h, 124, &format!("{size:011o}\0"));
    put(&mut h, 136, "00000000000\0");
    h[156] = b'0';
    put(&mut h, 257, "ustar\0");
    put(&mut h, 263, "00");
    put(&mut h, 345, prefix);
    // The checksum is computed with its own field as spaces.
    h[148..156].fill(b' ');
    let sum: u32 = h.iter().map(|&b| u32::from(b)).sum();
    put(&mut h, 148, &format!("{sum:06o}\0 "));
    Ok(h)
}

fn tar_entry<W: std::io::Write + ?Sized>(w: &mut W, path: &str, data: &[u8]) -> Result<(), String> {
    let io = |e: std::io::Error| e.to_string();
    w.write_all(&tar_header(path, data.len() as u64)?)
        .map_err(io)?;
    w.write_all(data).map_err(io)?;
    let pad = (BLOCK - data.len() % BLOCK) % BLOCK;
    w.write_all(&[0u8; BLOCK][..pad]).map_err(io)
}

/// The next tar entry's path and size, or `None` at the end-of-archive marker.
fn tar_next(r: &mut impl std::io::Read) -> Result<Option<(String, u64)>, String> {
    use std::io::Read as _;
    let mut h = [0u8; BLOCK];
    match r.read_exact(&mut h) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e.to_string()),
    }
    if h.iter().all(|&b| b == 0) {
        return Ok(None);
    }
    let text = |from: usize, len: usize| -> String {
        let field = &h[from..from + len];
        let end = field.iter().position(|&b| b == 0).unwrap_or(len);
        String::from_utf8_lossy(&field[..end]).into_owned()
    };
    let name = text(0, 100);
    let prefix = if &h[257..262] == b"ustar" {
        text(345, 155)
    } else {
        String::new()
    };
    let path = if prefix.is_empty() {
        name
    } else {
        format!("{prefix}/{name}")
    };
    let size = u64::from_str_radix(text(124, 12).trim(), 8)
        .map_err(|_| format!("{path}: a tar size that is not octal"))?;
    match h[156] {
        b'0' | 0 => Ok(Some((path, size))),
        // A directory or another kind of entry: skip its data and move on.
        _ => {
            let mut rest = r.by_ref().take(size.div_ceil(BLOCK as u64) * BLOCK as u64);
            std::io::copy(&mut rest, &mut std::io::sink()).map_err(|e| e.to_string())?;
            tar_next(r)
        }
    }
}

// ---- xz -----------------------------------------------------------------------------------

/// The dictionary for a stream of `uncompressed` bytes: the smallest power of two that holds
/// it, between 1 MiB and [`MAX_DICT`].
fn dictionary_for(uncompressed: u64) -> u32 {
    uncompressed
        .max(1)
        .next_power_of_two()
        .clamp(1 << 20, MAX_DICT) as u32
}

/// An xz encoder with a dictionary of `dict` bytes (preset 6 otherwise, CRC64 check).
fn xz_encoder<W: std::io::Write>(w: W, dict: u32) -> Result<liblzma::write::XzEncoder<W>, String> {
    let mut opts = liblzma::stream::LzmaOptions::new_preset(6).map_err(|e| e.to_string())?;
    opts.dict_size(dict);
    let mut filters = liblzma::stream::Filters::new();
    filters.lzma2(&opts);
    let stream =
        liblzma::stream::Stream::new_stream_encoder(&filters, liblzma::stream::Check::Crc64)
            .map_err(|e| e.to_string())?;
    Ok(liblzma::write::XzEncoder::new_stream(w, stream))
}

/// Compress `write` into one xz stream appended to `out`.
fn xz_stream(
    out: &mut impl std::io::Write,
    dict: u32,
    write: impl FnOnce(&mut dyn std::io::Write) -> Result<(), String>,
) -> Result<(), String> {
    let mut encoder = xz_encoder(out, dict)?;
    write(&mut encoder)?;
    encoder.finish().map_err(|e| e.to_string())?;
    Ok(())
}

/// Counts and hashes everything written through it, so a bundle's size and sha-256 come from
/// the bytes as they are written.
struct HashingWriter<W: std::io::Write> {
    inner: W,
    hash: day_process::sha256::Sha256,
    written: u64,
}

impl<W: std::io::Write> std::io::Write for HashingWriter<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let n = self.inner.write(buf)?;
        self.hash.update(&buf[..n]);
        self.written += n as u64;
        Ok(n)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

fn hex(digest: impl AsRef<[u8]>) -> String {
    digest.as_ref().iter().fold(String::new(), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

// ---- pack ---------------------------------------------------------------------------------

fn read_index(path: &Path) -> Result<serde_json::Value, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let doc: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    if !doc["screenshots"].is_array() {
        return Err(format!(
            "{} is not a gallery index: it has no `screenshots` list (`day screenshot index` writes one)",
            path.display()
        ));
    }
    Ok(doc)
}

fn write_index(path: &Path, doc: &serde_json::Value) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let json = serde_json::to_string_pretty(doc).map_err(|e| e.to_string())?;
    std::fs::write(path, json + "\n").map_err(|e| format!("{}: {e}", path.display()))
}

/// The tar path an index entry's published `path` names: `gallery/<platform>/…` without the
/// leading `gallery/`. A path that would leave the tree is refused, since an index can come
/// from a download.
fn tree_path(entry: &serde_json::Value) -> Result<String, String> {
    let path = entry["path"]
        .as_str()
        .ok_or("an index entry has no `path`")?;
    let rel = path.strip_prefix("gallery/").unwrap_or(path);
    if rel.is_empty()
        || rel.starts_with('/')
        || rel
            .split('/')
            .any(|c| c.is_empty() || c == "." || c == "..")
    {
        return Err(format!("the index path `{path}` leaves the capture tree"));
    }
    Ok(rel.to_string())
}

fn human_bytes(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.1} MB", n as f64 / 1e6)
    } else {
        format!("{:.1} kB", n as f64 / 1e3)
    }
}

/// Bundle capture trees into `out` (and, with `each`, one bundle per tree). Returns the
/// bundle's path.
pub fn pack(opts: &PackOptions) -> Result<PathBuf, String> {
    use std::io::Write as _;

    if opts.roots.is_empty() {
        return Err("no capture tree to pack: name one with --root".into());
    }
    let mut index = match &opts.index {
        Some(p) => Some(read_index(p)?),
        None => None,
    };

    // Pass one: every tree's files, as they will be archived, hashed.
    let mut trees: Vec<(String, Vec<Entry>, Vec<Entry>)> = Vec::new();
    for root in &opts.roots {
        let name = root
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .filter(|n| !n.is_empty())
            .ok_or_else(|| format!("{}: a tree needs a directory name", root.display()))?;
        let (head, body) = tree_entries(root, index.is_some())?;
        if body.is_empty() {
            return Err(format!("{}: no files to pack", root.display()));
        }
        trees.push((name, head, body));
    }
    let captures = trees
        .iter()
        .flat_map(|(_, _, body)| body.iter())
        .filter(|e| is_png(&e.path))
        .count();
    // A capture's embedded color profile does not survive the stored rewrite, and a profile
    // other than sRGB changes what the samples mean (the runner's captures are sRGB).
    for (name, _, entries) in &trees {
        let profiled = entries
            .iter()
            .filter(|e| is_png(&e.path) && embeds_icc_profile(&e.source))
            .count();
        if profiled > 0 {
            eprintln!(
                "warning: {profiled} capture(s) under {name} embed an ICC color profile other than sRGB, which the bundle does not carry: they unpack with the same samples tagged sRGB, so their colors shift"
            );
        }
    }

    // The merged index names each capture's archived bytes, so a tool holding the index alone
    // can verify what it extracts.
    let mut index_bytes: Option<Vec<u8>> = None;
    if let Some(doc) = index.as_mut() {
        let archived: BTreeMap<&str, &Entry> = trees
            .iter()
            .flat_map(|(_, _, body)| body.iter())
            .map(|e| (e.path.as_str(), e))
            .collect();
        let list = doc["screenshots"].as_array_mut().ok_or("no screenshots")?;
        for e in list.iter_mut() {
            let rel = tree_path(e)?;
            let Some(a) = archived.get(rel.as_str()) else {
                return Err(format!("the index names {rel}, which no --root tree holds"));
            };
            e["archived"] = serde_json::json!({ "bytes": a.bytes, "sha256": a.sha256 });
        }
        doc["archive"] = serde_json::json!({
            "format": ARCHIVE_FORMAT,
            "file": opts.out.file_name().map(|n| n.to_string_lossy().into_owned()),
        });
        let text = serde_json::to_string_pretty(doc).map_err(|e| e.to_string())? + "\n";
        index_bytes = Some(text.into_bytes());
    }

    // Pass two: each tree's body stream, to a part file beside the bundle.
    if let Some(parent) = opts.out.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let io = |e: std::io::Error| e.to_string();
    let mut parts: Vec<PathBuf> = Vec::new();
    let mut dictionary = 0u32;
    for (i, (_, _, entries)) in trees.iter().enumerate() {
        let part = opts.out.with_extension(format!("part{i}"));
        let raw: u64 = entries
            .iter()
            .map(|e| e.bytes.div_ceil(BLOCK as u64) * BLOCK as u64 + BLOCK as u64)
            .sum();
        let dict = dictionary_for(raw);
        dictionary = dictionary.max(dict);
        let mut file = std::io::BufWriter::new(std::fs::File::create(&part).map_err(io)?);
        xz_stream(&mut file, dict, |w| {
            let data = decode_ahead(entries.iter().map(|e| {
                let (source, png) = (e.source.clone(), is_png(&e.path));
                move || {
                    if png {
                        stored_png(&source)
                    } else {
                        std::fs::read(&source).map_err(|e| format!("{}: {e}", source.display()))
                    }
                }
            }));
            for (e, bytes) in entries.iter().zip(data) {
                let bytes = bytes?;
                if bytes.len() as u64 != e.bytes || sha256_hex(&bytes) != e.sha256 {
                    return Err(format!("{}: changed while packing", e.source.display()));
                }
                tar_entry(w, &e.path, &bytes)?;
            }
            Ok(())
        })?;
        file.flush().map_err(io)?;
        parts.push(part);
    }

    // The header stream (the checksum list, and the index) and the trailer stream (the tar's
    // end-of-archive marker) are small; the bodies are copied in between.
    // `own` is the one tree whose root-level files this bundle carries; the merged bundle
    // carries none of them, since a run's root `index.html` page differs per tree.
    let assemble = |out: &Path,
                    trees_in: &[usize],
                    own: Option<usize>,
                    index_bytes: Option<&[u8]>|
     -> Result<(u64, String), String> {
        let mut listed: Vec<&Entry> = Vec::new();
        let index_entry;
        if let Some(bytes) = index_bytes {
            index_entry = Entry {
                path: "gallery.json".into(),
                source: PathBuf::new(),
                bytes: bytes.len() as u64,
                sha256: sha256_hex(bytes),
            };
            listed.push(&index_entry);
        }
        let head: &[Entry] = own.map_or(&[], |i| &trees[i].1);
        listed.extend(head.iter());
        for &i in trees_in {
            listed.extend(trees[i].2.iter());
        }
        let sums = sums_text(&listed)?;
        let head_bytes: u64 = head.iter().map(|e| e.bytes).sum();
        let dict = dictionary_for(
            sums.len() as u64 + index_bytes.map_or(0, |b| b.len() as u64) + head_bytes,
        );
        let mut file = HashingWriter {
            inner: std::io::BufWriter::new(std::fs::File::create(out).map_err(io)?),
            hash: day_process::sha256::Sha256::new(),
            written: 0,
        };
        xz_stream(&mut file, dict, |w| {
            tar_entry(w, SUMS_FILE, sums.as_bytes())?;
            if let Some(bytes) = index_bytes {
                tar_entry(w, "gallery.json", bytes)?;
            }
            for e in head {
                let bytes = std::fs::read(&e.source)
                    .map_err(|err| format!("{}: {err}", e.source.display()))?;
                if sha256_hex(&bytes) != e.sha256 {
                    return Err(format!("{}: changed while packing", e.source.display()));
                }
                tar_entry(w, &e.path, &bytes)?;
            }
            Ok(())
        })?;
        for &i in trees_in {
            let mut part = std::fs::File::open(&parts[i]).map_err(io)?;
            std::io::copy(&mut part, &mut file).map_err(io)?;
        }
        xz_stream(&mut file, 1 << 20, |w| {
            w.write_all(&[0u8; 2 * BLOCK]).map_err(|e| e.to_string())
        })?;
        file.flush().map_err(io)?;
        Ok((file.written, hex(file.hash.finalize())))
    };

    let mut part_facts = Vec::new();
    if let Some(dir) = &opts.each {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        for (i, (name, _, _)) in trees.iter().enumerate() {
            let path = dir.join(format!("{name}.tar.xz"));
            let (bytes, sha256) = assemble(&path, &[i], Some(i), None)?;
            eprintln!(
                "{BOLD}       Pack{BOLD:#} {} → {} ({})",
                opts.roots[i].display(),
                path.display(),
                human_bytes(bytes)
            );
            part_facts.push(serde_json::json!({
                "file": format!("{name}.tar.xz"),
                "tree": name,
                "bytes": bytes,
                "sha256": sha256,
            }));
        }
    }
    let all: Vec<usize> = (0..trees.len()).collect();
    let (bytes, sha256) = assemble(&opts.out, &all, None, index_bytes.as_deref())?;
    for part in &parts {
        let _ = std::fs::remove_file(part);
    }

    if let Some(doc) = index.as_mut() {
        doc["archive"] = serde_json::json!({
            "format": ARCHIVE_FORMAT,
            "file": opts.out.file_name().map(|n| n.to_string_lossy().into_owned()),
            "bytes": bytes,
            "sha256": sha256,
            "dictionary": dictionary,
            "parts": part_facts,
        });
        let index_out = opts
            .index_out
            .clone()
            .or_else(|| opts.index.clone())
            .ok_or("no index to write")?;
        write_index(&index_out, doc)?;
    }
    let png_total: u64 = trees
        .iter()
        .flat_map(|(_, _, body)| body.iter())
        .filter(|e| is_png(&e.path))
        .map(|e| std::fs::metadata(&e.source).map_or(0, |m| m.len()))
        .sum();
    eprintln!(
        "{BOLD}       Pack{BOLD:#} {captures} capture(s) in {} tree(s), {} of PNG → {} ({})",
        trees.len(),
        human_bytes(png_total),
        opts.out.display(),
        human_bytes(bytes)
    );
    Ok(opts.out.clone())
}

// ---- unpack -------------------------------------------------------------------------------

/// Check a bundle against its `SHA256SUMS` and, with `out`, write its tree: every capture as
/// a compressed PNG of the same pixels, every other file as it is, and a root `gallery.json`
/// updated to the files written.
pub fn unpack(opts: &UnpackOptions) -> Result<(), String> {
    type Job = (String, Vec<u8>);
    use std::io::Read as _;

    let io = |e: std::io::Error| format!("{}: {e}", opts.archive.display());
    let file = std::fs::File::open(&opts.archive).map_err(io)?;
    let stream =
        liblzma::stream::Stream::new_stream_decoder(MAX_DICT * 2, liblzma::stream::CONCATENATED)
            .map_err(|e| e.to_string())?;
    let mut tar = liblzma::read::XzDecoder::new_stream(std::io::BufReader::new(file), stream);

    // The checksum list leads, so every later entry is checked as it streams by.
    let Some((first, size)) = tar_next(&mut tar)? else {
        return Err(format!("{}: an empty archive", opts.archive.display()));
    };
    if first != SUMS_FILE {
        return Err(format!(
            "{}: not a screenshot bundle: its first entry is `{first}`, and `{SUMS_FILE}` leads one",
            opts.archive.display()
        ));
    }
    let mut sums_text = String::new();
    (&mut tar)
        .take(size)
        .read_to_string(&mut sums_text)
        .map_err(io)?;
    skip_padding(&mut tar, size).map_err(io)?;
    let mut expected: BTreeMap<String, String> = BTreeMap::new();
    for line in sums_text.lines() {
        let Some((sum, path)) = line.split_once("  ") else {
            return Err(format!(
                "{SUMS_FILE}: a line that is not `<sha-256>  <path>`: {line}"
            ));
        };
        expected.insert(path.trim_start_matches('*').to_string(), sum.to_string());
    }

    // Writing a compressed PNG costs far more than reading the archive, so captures fan out
    // to worker threads; the bounded channel keeps a few in memory, not a tree.
    let workers = worker_count().clamp(1, 8);
    let (job_tx, job_rx) = std::sync::mpsc::sync_channel::<Job>(workers);
    let job_rx = std::sync::Mutex::new(job_rx);
    let (done_tx, done_rx) = std::sync::mpsc::channel::<Result<(String, u64, String), String>>();
    let out_dir = opts.out.as_deref();
    let outcome: Result<Vec<(String, u64, String)>, String> = std::thread::scope(|scope| {
        for _ in 0..workers {
            let (job_rx, done_tx) = (&job_rx, done_tx.clone());
            scope.spawn(move || {
                loop {
                    // The lock is held for the receive alone, never across an encode.
                    let job = match job_rx.lock() {
                        Ok(rx) => rx.recv(),
                        Err(_) => return,
                    };
                    let Ok((path, bytes)) = job else {
                        return;
                    };
                    let result = (|| {
                        let Some(out_dir) = out_dir else {
                            return Ok((path, 0, String::new()));
                        };
                        let target = out_dir.join(path.split('/').collect::<PathBuf>());
                        if let Some(parent) = target.parent() {
                            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
                        }
                        let written = if is_png(&path) {
                            let (w, h, pixels, raw) = decode_png_bytes(&bytes, &path)?;
                            encode_png(w, h, pixels, &raw)?
                        } else {
                            bytes
                        };
                        std::fs::write(&target, &written)
                            .map_err(|e| format!("{}: {e}", target.display()))?;
                        Ok((path, written.len() as u64, sha256_hex(&written)))
                    })();
                    if done_tx.send(result).is_err() {
                        return;
                    }
                }
            });
        }
        drop(done_tx);

        let feed = (|| -> Result<(), String> {
            let mut seen: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
            while let Some((path, size)) = tar_next(&mut tar)? {
                if path.starts_with('/')
                    || path
                        .split('/')
                        .any(|c| c.is_empty() || c == "." || c == "..")
                {
                    return Err(format!(
                        "{path}: a tar path that leaves the output directory"
                    ));
                }
                let Some(want) = expected.get(&path) else {
                    return Err(format!("{path}: not listed in {SUMS_FILE}"));
                };
                let len = usize::try_from(size).map_err(|e| e.to_string())?;
                let mut bytes = vec![0u8; len];
                tar.read_exact(&mut bytes)
                    .map_err(|e| format!("{path}: {e}"))?;
                skip_padding(&mut tar, size).map_err(io)?;
                let got = sha256_hex(&bytes);
                if got != *want {
                    return Err(format!(
                        "{path}: hashes to {got}, and {SUMS_FILE} expects {want}"
                    ));
                }
                seen.insert(path.clone());
                job_tx
                    .send((path, bytes))
                    .map_err(|_| "the writers stopped".to_string())?;
            }
            if seen.len() != expected.len() {
                return Err(format!(
                    "{SUMS_FILE} lists {} file(s), and the archive holds {}",
                    expected.len(),
                    seen.len()
                ));
            }
            Ok(())
        })();
        drop(job_tx);
        let mut written = Vec::new();
        let mut failure = feed.err();
        for result in done_rx {
            match result {
                Ok(w) => written.push(w),
                Err(e) => failure = failure.or(Some(e)),
            }
        }
        match failure {
            Some(e) => Err(e),
            None => Ok(written),
        }
    });
    let written = outcome?;
    let captures = written.iter().filter(|(p, ..)| is_png(p)).count();

    let Some(out_dir) = out_dir else {
        eprintln!(
            "{BOLD}    Checked{BOLD:#} {captures} capture(s) in {}: every checksum matches",
            opts.archive.display()
        );
        return Ok(());
    };
    // The root index, when the bundle carries one, now describes the files written.
    let index_path = out_dir.join("gallery.json");
    if let Ok(mut doc) = read_index(&index_path) {
        let facts: BTreeMap<&str, (u64, &str)> = written
            .iter()
            .map(|(p, b, s)| (p.as_str(), (*b, s.as_str())))
            .collect();
        if let Some(list) = doc["screenshots"].as_array_mut() {
            for e in list.iter_mut() {
                let Ok(rel) = tree_path(e) else { continue };
                if let (Some((bytes, sha256)), Some(obj)) =
                    (facts.get(rel.as_str()), e.as_object_mut())
                {
                    obj.remove("archived");
                    obj.insert("bytes".into(), (*bytes).into());
                    obj.insert("sha256".into(), (*sha256).into());
                }
            }
        }
        if let Some(d) = doc.as_object_mut() {
            d.remove("archive");
        }
        write_index(&index_path, &doc)?;
    }
    eprintln!(
        "{BOLD}     Unpack{BOLD:#} {captures} capture(s) from {} → {}",
        opts.archive.display(),
        out_dir.display()
    );
    Ok(())
}

/// Skip the zero padding after a tar entry's data.
fn skip_padding(r: &mut impl std::io::Read, size: u64) -> std::io::Result<()> {
    use std::io::Read as _;
    let pad = (BLOCK as u64 - size % BLOCK as u64) % BLOCK as u64;
    let mut rest = r.by_ref().take(pad);
    std::io::copy(&mut rest, &mut std::io::sink()).map(|_| ())
}

// ---- captures as files --------------------------------------------------------------------

/// Decode a PNG file to its pixels: `(width, height, "rgb24" | "rgba", bytes)`.
fn decode_png(path: &Path) -> Result<(u32, u32, &'static str, Vec<u8>), String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    decode_png_bytes(&bytes, &path.display().to_string())
}

/// Decode a PNG's bytes to its pixels: `(width, height, "rgb24" | "rgba", bytes)`. 8-bit
/// RGB when every pixel is opaque, RGBA otherwise; grayscale and palettes expand.
fn decode_png_bytes(
    png_bytes: &[u8],
    name: &str,
) -> Result<(u32, u32, &'static str, Vec<u8>), String> {
    let at = |e: &dyn std::fmt::Display| format!("{name}: {e}");
    let mut decoder = png::Decoder::new(std::io::Cursor::new(png_bytes));
    // Palettes, low bit depths and tRNS become plain 8-bit samples.
    decoder.set_transformations(png::Transformations::EXPAND);
    let mut reader = decoder.read_info().map_err(|e| at(&e))?;
    let size = reader
        .output_buffer_size()
        .ok_or_else(|| at(&"the image is too large to decode"))?;
    let mut buf = vec![0; size];
    let info = reader.next_frame(&mut buf).map_err(|e| at(&e))?;
    buf.truncate(info.buffer_size());
    if info.bit_depth != png::BitDepth::Eight {
        return Err(at(&"16-bit captures are not supported"));
    }
    let (pixels, bytes): (&'static str, Vec<u8>) = match info.color_type {
        png::ColorType::Rgb => ("rgb24", buf),
        png::ColorType::Grayscale => ("rgb24", buf.iter().flat_map(|&g| [g, g, g]).collect()),
        // An opaque capture drops its alpha: the pixels are the same and a quarter smaller.
        png::ColorType::Rgba => {
            let (px, _) = buf.as_chunks::<4>();
            if px.iter().all(|p| p[3] == 255) {
                (
                    "rgb24",
                    px.iter().flat_map(|p| [p[0], p[1], p[2]]).collect(),
                )
            } else {
                ("rgba", buf)
            }
        }
        png::ColorType::GrayscaleAlpha => {
            let (px, _) = buf.as_chunks::<2>();
            if px.iter().all(|p| p[1] == 255) {
                (
                    "rgb24",
                    px.iter().flat_map(|p| [p[0], p[0], p[0]]).collect(),
                )
            } else {
                (
                    "rgba",
                    px.iter().flat_map(|p| [p[0], p[0], p[0], p[1]]).collect(),
                )
            }
        }
        png::ColorType::Indexed => return Err(at(&"the palette did not expand")),
    };
    Ok((info.width, info.height, pixels, bytes))
}

/// Encode archive pixels as a PNG file's bytes: the normalized form [`normalize_capture`]
/// describes.
fn encode_png(width: u32, height: u32, pixels: &str, bytes: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, width, height);
    encoder.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
    encoder.set_color(if pixels == "rgba" {
        png::ColorType::Rgba
    } else {
        png::ColorType::Rgb
    });
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
    writer.write_image_data(bytes).map_err(|e| e.to_string())?;
    writer.finish().map_err(|e| e.to_string())?;
    Ok(out)
}

/// Rewrite a capture the runner just saved as a normalized PNG, so every target's files have
/// one shape whatever tool took them: 8-bit samples, RGB when every pixel is opaque and RGBA
/// otherwise, an `sRGB` chunk and no other ancillary chunk, one encoder setting.
///
/// The targets hand back different files for the same kind of image (Day-Showcase v0.4.25):
/// RGBA with an opaque alpha channel everywhere but web-dom, `eXIf` on Apple's, `sBIT` on
/// Android's, `gAMA` and `pHYs` on Windows', three zlib settings. The pixels are kept exactly.
///
/// A capture is left as saved, with `Ok(false)`, when rewriting would change what it shows: a
/// 16-bit image, or one embedding an ICC profile other than sRGB, whose samples are not sRGB.
pub fn normalize_capture(path: &Path) -> Result<bool, String> {
    if !can_normalize(path)? {
        return Ok(false);
    }
    let (width, height, pixels, bytes) = decode_png(path)?;
    let png = encode_png(width, height, pixels, &bytes)?;
    std::fs::write(path, png).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(true)
}

fn can_normalize(path: &Path) -> Result<bool, String> {
    let profile = std::fs::File::open(path)
        .ok()
        .and_then(|f| {
            png::Decoder::new(std::io::BufReader::new(f))
                .read_info()
                .ok()
        })
        .map(|r| {
            let info = r.info();
            (
                info.bit_depth == png::BitDepth::Sixteen,
                info.icc_profile.as_ref().map(|p| is_srgb_profile(p)),
            )
        });
    match profile {
        None => Err(format!("{} is not a PNG", path.display())),
        Some((true, _) | (_, Some(false))) => Ok(false),
        Some(_) => Ok(true),
    }
}

/// XCTest supplies panel-native pixels, including on a rotated simulator. Apply the
/// framebuffer orientation before the usual single PNG encoding and gallery hash.
#[cfg(target_os = "macos")]
pub(super) fn save_simulator_frame(
    src: &Path,
    dst: &Path,
    rotation: crate::ios_capture::Rotation,
    panel: (u32, u32),
) -> Result<(), String> {
    use crate::ios_capture::Rotation;
    if !can_normalize(src)? {
        return Err("unsupported XCTest color profile or bit depth".into());
    }
    let (w, h, kind, bytes) = decode_png(src)?;
    if (w, h) != panel {
        return Err(format!(
            "XCTest frame {w}x{h} differs from the primary panel {panel:?}"
        ));
    }
    let png = if rotation == Rotation::Up {
        encode_png(w, h, kind, &bytes)?
    } else {
        let (width, height) = (w as usize, h as usize);
        let channels = if kind == "rgba" { 4 } else { 3 };
        let mut rotated = vec![0; bytes.len()];
        for (y, row) in bytes.chunks_exact(width * channels).enumerate() {
            for (x, pixel) in row.chunks_exact(channels).enumerate() {
                let j = match rotation {
                    Rotation::Left => (width - 1 - x) * height + y,
                    Rotation::Right => x * height + (height - 1 - y),
                    Rotation::Down => (height - 1 - y) * width + (width - 1 - x),
                    Rotation::Up => unreachable!(),
                } * channels;
                rotated[j..j + channels].copy_from_slice(pixel);
            }
        }
        let (ow, oh) = if rotation == Rotation::Down {
            (w, h)
        } else {
            (h, w)
        };
        encode_png(ow, oh, kind, &rotated)?
    };
    std::fs::write(dst, png).map_err(|e| format!("{}: {e}", dst.display()))
}

/// Whether an ICC profile is an sRGB one, by its description: `sRGB IEC61966-2.1` is what
/// AppKit and ImageIO embed for the sRGB color space.
fn is_srgb_profile(profile: &[u8]) -> bool {
    // The tag table: a count at byte 128, then (signature, offset, size) triples.
    let u32_at = |o: usize| {
        profile
            .get(o..o + 4)
            .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize)
    };
    let Some(count) = u32_at(128) else {
        return false;
    };
    (0..count.min(256)).any(|i| {
        let entry = 132 + 12 * i;
        if profile.get(entry..entry + 4) != Some(b"desc".as_slice()) {
            return false;
        }
        let (Some(offset), Some(size)) = (u32_at(entry + 4), u32_at(entry + 8)) else {
            return false;
        };
        let Some(tag) = profile.get(offset..offset.saturating_add(size)) else {
            return false;
        };
        // `desc` holds ASCII and `mluc` UTF-16BE; dropping the zero bytes reads both.
        let text: Vec<u8> = tag.iter().copied().filter(|&b| b != 0).collect();
        text.windows(4).any(|w| w == b"sRGB")
    })
}

/// Whether a PNG embeds an ICC profile (`iCCP`) other than sRGB: its samples are in that
/// profile's color space, which the archive does not carry.
fn embeds_icc_profile(path: &Path) -> bool {
    std::fs::File::open(path)
        .ok()
        .and_then(|f| {
            png::Decoder::new(std::io::BufReader::new(f))
                .read_info()
                .ok()
        })
        .is_some_and(|r| {
            r.info()
                .icc_profile
                .as_ref()
                .is_some_and(|p| !is_srgb_profile(p))
        })
}

// ---------------------------------------------------------------------------
// Video recording (`day launch --script … --video`, DESIGN.md §16.5)
// ---------------------------------------------------------------------------

/// How long a recorder may take to report its first frame before the run gives up on it.
const VIDEO_START_SECS: u64 = 30;
/// How long a recorder may take to finish its file after it is asked to stop.
const VIDEO_STOP_SECS: u64 = 30;

/// A screen recording of one scripted run (`day launch --video`): started once the app is
/// launched and before the first step, finished when the run ends.
///
/// Beside the video, `<video>.json` records when the recording began and ended on this
/// machine's clock, plus each script's step timings from its run report (`script_report.rs`),
/// so takes of the same script on different targets can be cut step by step onto one shared
/// timeline. The sidecar copies the timings rather than pointing at the report, because the
/// report lives in the build tree and the take usually outlives it.
pub struct VideoRecording {
    /// The recorder (scrcpy, ffmpeg), or the encoder the frame grabber feeds (ffmpeg); none
    /// when the grabber encodes in this process (Windows).
    child: Option<std::process::Child>,
    /// How the recording is ended.
    stop: Stop,
    path: PathBuf,
    target: &'static str,
    device: String,
    recorder: &'static str,
    started_at: u64,
    log: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
}

/// How a recording is ended, which differs per recorder.
enum Stop {
    /// An interrupt (scrcpy): it writes the container's index and exits.
    Interrupt,
    /// A frame grabber's stop flag and thread; the thread owns the encoder (or its stdin).
    Grabber(
        std::sync::Arc<std::sync::atomic::AtomicBool>,
        std::thread::JoinHandle<Result<u64, String>>,
    ),
    /// ffmpeg's own `q` on its stdin.
    Quit(std::process::ChildStdin),
    /// Closing the recorder's stdin, which is its signal to finish the file.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    Close(std::process::ChildStdin),
}

/// The frame rate of a recording made from grabbed frames.
const GRAB_FPS: u32 = 30;

/// ffmpeg's output options for a screen grab: 4:2:0 YUV converted with the BT.709 matrix (an
/// HD screen's, where ffmpeg would otherwise use BT.601) and tagged so, sRGB transfer, so that
/// every player and editor decodes the colors the screen showed.
const FFMPEG_BT709: [&str; 12] = [
    "-vf",
    "scale=out_color_matrix=bt709:out_range=tv",
    "-pix_fmt",
    "yuv420p",
    "-colorspace",
    "bt709",
    "-color_primaries",
    "bt709",
    "-color_trc",
    "iec61966-2-1",
    "-color_range",
    "tv",
];

fn unix_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

impl VideoRecording {
    /// Start recording `target`'s screen to `path`. Android records through scrcpy, which
    /// streams the device's own encoder output with its frame times, so the file has no
    /// length limit (unlike `adb shell screenrecord`) and no frame is retimed. The HarmonyOS
    /// emulator is read frame by frame from QEMU (`screendump` over its QMP socket) into ffmpeg.
    ///
    /// `app_id` is the app's bundle identifier, which picks its windows out on macOS.
    // Only the macOS recorder needs the app's identity.
    #[cfg_attr(not(target_os = "macos"), allow(unused_variables))]
    pub fn start(
        target: &'static crate::targets::Target,
        path: &Path,
        app_id: &str,
    ) -> Result<Self, String> {
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        if path.exists() {
            std::fs::remove_file(path).map_err(|e| format!("{}: {e}", path.display()))?;
        }
        match target.kind {
            crate::targets::TargetKind::Android => Self::scrcpy(target, path),
            crate::targets::TargetKind::HarmonyOs => Self::qemu_frames(target, path),
            crate::targets::TargetKind::IosSim => Self::simctl(target, path),
            crate::targets::TargetKind::Desktop if crate::targets::host_os() == "linux" => {
                Self::x11grab(target, path)
            }
            #[cfg(target_os = "macos")]
            crate::targets::TargetKind::Desktop if target.toolkit == "appkit" => {
                Self::appkit(target, path, app_id)
            }
            #[cfg(windows)]
            crate::targets::TargetKind::Desktop => Self::gdi_frames(target, path),
            _ => Err(format!(
                "--video does not record {} yet (Android, the iOS Simulator, the HarmonyOS \
                 emulator, macos-appkit, Windows desktops, and Linux desktops on an X display)",
                target.name
            )),
        }
    }

    fn scrcpy(target: &'static crate::targets::Target, path: &Path) -> Result<Self, String> {
        use std::io::BufRead as _;
        use std::process::{Command, Stdio};
        // The device the run launched on, as the screenshots pick it (script.rs).
        let serial = crate::ops::selected_android_serial()
            .map(str::to_string)
            .or_else(|| {
                std::env::var("ANDROID_SERIAL")
                    .ok()
                    .filter(|s| !s.is_empty())
            })
            .or_else(|| {
                crate::mobile::android_devices()
                    .into_iter()
                    .next()
                    .map(|dev| dev.serial)
            })
            .ok_or("no Android device to record")?;
        let mut command = Command::new("scrcpy");
        // scrcpy stops cleanly (writing the file's index) on an interrupt, which is how
        // `finish` ends it. A command started in the background by a non-interactive shell
        // inherits SIGINT ignored, and exec keeps that, so put the default action back.
        #[cfg(unix)]
        // SAFETY: signal(2) is async-signal-safe, so it may run between fork and exec.
        unsafe {
            std::os::unix::process::CommandExt::pre_exec(&mut command, || {
                libc::signal(libc::SIGINT, libc::SIG_DFL);
                Ok(())
            });
        }
        let mut child = command
            .args([
                "--serial",
                &serial,
                // No window, no input, no sound: the recording is the device's screen only,
                // and the script, not scrcpy, drives the app.
                "--no-window",
                "--no-control",
                "--no-audio",
                "--video-bit-rate=16M",
                "--max-fps=60",
            ])
            .arg(format!("--record={}", path.display()))
            // scrcpy finds adb through ADB; point it at the SDK's, the one the run uses.
            .env("ADB", day_toolchain::adb_bin())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("scrcpy: {e} (--video on Android needs scrcpy 2.0 or later)"))?;
        // Both streams are drained for the recorder's whole life, or a full pipe would stall
        // it; the lines are kept for the error when it fails.
        let log = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let drain = |stream: Box<dyn std::io::Read + Send>| {
            let log = log.clone();
            std::thread::spawn(move || {
                for line in std::io::BufReader::new(stream)
                    .lines()
                    .map_while(Result::ok)
                {
                    if let Ok(mut log) = log.lock() {
                        log.push(line);
                    }
                }
            });
        };
        if let Some(out) = child.stdout.take() {
            drain(Box::new(out));
        }
        if let Some(err) = child.stderr.take() {
            drain(Box::new(err));
        }
        // The recording's time zero is its first frame, so the clock is read when scrcpy
        // writes the file's header, which it does on the stream's first packet. Neither the
        // frames after it (the muxer buffers them, so a still screen can keep the file at its
        // header for seconds) nor the "Recording started" line (stdout, block-buffered into a
        // pipe until scrcpy exits) say so in time.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(VIDEO_START_SECS);
        let started_at = loop {
            if std::fs::metadata(path).is_ok_and(|m| m.len() > 0) {
                break unix_ms();
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
            let exited = child.try_wait().ok().flatten();
            if exited.is_some() || std::time::Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                let said = log.lock().map_or_default(|l| l.join("\n"));
                return Err(format!(
                    "scrcpy did not start recording {serial}{}:\n{said}",
                    match exited {
                        Some(status) => format!(" ({status})"),
                        None => format!(" within {VIDEO_START_SECS}s"),
                    }
                ));
            }
        };
        crate::ops::status(
            "Recording",
            &format!("{} → {}", target.name, path.display()),
        );
        Ok(Self {
            child: Some(child),
            stop: Stop::Interrupt,
            path: path.to_path_buf(),
            target: target.name,
            device: serial,
            recorder: "scrcpy",
            started_at,
            log,
        })
    }

    /// Record the iOS Simulator the run launched on with `simctl io recordVideo`, which says
    /// "Recording started" on stderr once its first frame is processed (that moment is time
    /// zero) and finishes the movie on an interrupt. The display's rounded corners and the
    /// camera cutout are recorded black (`--mask=black`): left to the framebuffer, the Dynamic
    /// Island is in some recordings and not others.
    fn simctl(target: &'static crate::targets::Target, path: &Path) -> Result<Self, String> {
        use std::io::BufRead as _;
        use std::process::{Command, Stdio};
        let udid = crate::ops::selected_ios_simulator()
            .map(str::to_string)
            .or_else(|| crate::mobile::booted_sims().into_iter().next())
            .ok_or("no booted iOS Simulator to record")?;
        let mut child = Command::new("xcrun")
            .args([
                "simctl",
                "io",
                &udid,
                "recordVideo",
                "--codec=hevc",
                "--mask=black",
            ])
            .arg("--force")
            .arg(path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("xcrun simctl: {e}"))?;
        let log = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let (started, wait) = std::sync::mpsc::channel::<u64>();
        if let Some(err) = child.stderr.take() {
            let log = log.clone();
            std::thread::spawn(move || {
                for line in std::io::BufReader::new(err).lines().map_while(Result::ok) {
                    if line.contains("Recording started") {
                        let _ = started.send(unix_ms());
                    }
                    if let Ok(mut log) = log.lock() {
                        log.push(line);
                    }
                }
            });
        }
        let Ok(started_at) = wait.recv_timeout(std::time::Duration::from_secs(VIDEO_START_SECS))
        else {
            let _ = child.kill();
            let _ = child.wait();
            let said = log.lock().map_or_default(|l| l.join("\n"));
            return Err(format!("simctl did not start recording {udid}:\n{said}"));
        };
        crate::ops::status(
            "Recording",
            &format!("{} ({udid}) → {}", target.name, path.display()),
        );
        Ok(Self {
            child: Some(child),
            stop: Stop::Interrupt,
            path: path.to_path_buf(),
            target: target.name,
            device: udid,
            recorder: "simctl",
            started_at,
            log,
        })
    }

    /// Record a macos-appkit app on the run's virtual capture display (`capture_display`, which
    /// a `--video` run always makes), through `ScreenCaptureKit` (resources/macos/record-display.m):
    /// the app's own windows only, cropped to its main window. The helper reports the first
    /// frame's host-clock time as the recording's time zero, and writes the file's end when its
    /// stdin closes.
    #[cfg(target_os = "macos")]
    fn appkit(
        target: &'static crate::targets::Target,
        path: &Path,
        app_id: &str,
    ) -> Result<Self, String> {
        use std::io::BufRead as _;
        use std::process::{Command, Stdio};
        let display = active_capture_display().ok_or(
            "--video on macos-appkit records the virtual capture display, and there is none \
             (DAY_CAPTURE_DISPLAY=native, or this Mac could not make one)",
        )?;
        let helper = materialize_helper(
            "day-record-display",
            RECORD_DISPLAY_M,
            &["Cocoa", "ScreenCaptureKit", "AVFoundation", "CoreMedia"],
        )?;
        let mut child = Command::new(&helper)
            .arg(&display)
            .arg(app_id)
            .arg(GRAB_FPS.to_string())
            .arg(path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("{}: {e}", helper.display()))?;
        let log = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let (started, wait) = std::sync::mpsc::channel::<Result<u64, String>>();
        if let Some(out) = child.stdout.take() {
            let log = log.clone();
            std::thread::spawn(move || {
                for line in std::io::BufReader::new(out).lines().map_while(Result::ok) {
                    if let Some(ms) = line.strip_prefix("started ") {
                        let _ = started.send(ms.trim().parse().map_err(|_| line.clone()));
                    } else if let Some(why) = line.strip_prefix("error ") {
                        let _ = started.send(Err(why.to_string()));
                    }
                    if let Ok(mut log) = log.lock() {
                        log.push(line);
                    }
                }
            });
        }
        if let Some(err) = child.stderr.take() {
            let log = log.clone();
            std::thread::spawn(move || {
                for line in std::io::BufReader::new(err).lines().map_while(Result::ok) {
                    if let Ok(mut log) = log.lock() {
                        log.push(line);
                    }
                }
            });
        }
        let started_at = match wait.recv_timeout(std::time::Duration::from_secs(VIDEO_START_SECS)) {
            Ok(Ok(at)) => at,
            outcome => {
                let _ = child.kill();
                let _ = child.wait();
                let why = match outcome {
                    Ok(Err(why)) => why,
                    _ => format!("no first frame within {VIDEO_START_SECS}s"),
                };
                return Err(format!(
                    "the macOS recorder did not start on display {display}: {why} (it needs the \
                     Screen Recording permission for this terminal)"
                ));
            }
        };
        let stdin = child.stdin.take().ok_or("the recorder has no stdin")?;
        crate::ops::status(
            "Recording",
            &format!("{} (display {display}) → {}", target.name, path.display()),
        );
        Ok(Self {
            child: Some(child),
            stop: Stop::Close(stdin),
            path: path.to_path_buf(),
            target: target.name,
            device: format!("display {display}"),
            recorder: "screencapturekit",
            started_at,
            log,
        })
    }

    /// Record a Linux desktop app's whole X screen (`DISPLAY`) with ffmpeg's x11grab: the
    /// screen rather than the window, so the secondary windows, dialogs and menus a script
    /// opens are in the video too. A dedicated display (Xvfb) is the intended one; the run's
    /// own `xvfb-run` cannot be used, since its display is not known until the app has it.
    ///
    /// x11grab stamps each frame with the wall clock and ffmpeg reports the first one as the
    /// input's `start:`, which is read off its log as the recording's time zero.
    fn x11grab(target: &'static crate::targets::Target, path: &Path) -> Result<Self, String> {
        use std::io::BufRead as _;
        use std::process::{Command, Stdio};
        let display = std::env::var("DISPLAY")
            .ok()
            .filter(|d| !d.is_empty())
            .ok_or_else(|| {
                format!(
                    "--video records {} from an X display, and DISPLAY is not set: start one \
                     (`Xvfb :77 -screen 0 1280x864x24 &`) and run with DISPLAY=:77",
                    target.name
                )
            })?;
        let mut child = Command::new("ffmpeg")
            .args(["-hide_banner", "-loglevel", "info", "-y", "-f", "x11grab"])
            .args([
                "-framerate",
                &GRAB_FPS.to_string(),
                "-draw_mouse",
                "0",
                "-i",
            ])
            .arg(&display)
            .args(["-c:v", "libx264", "-preset", "veryfast", "-crf", "16"])
            .args(FFMPEG_BT709)
            .args(["-movflags", "+faststart"])
            .arg(path)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("ffmpeg: {e} (--video on Linux records with ffmpeg)"))?;
        let log = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let (started, wait) = std::sync::mpsc::channel::<u64>();
        if let Some(err) = child.stderr.take() {
            let log = log.clone();
            std::thread::spawn(move || {
                // ffmpeg ends its progress lines with a carriage return, not a newline.
                let mut reader = std::io::BufReader::new(err);
                let mut buf = Vec::new();
                while reader.read_until(b'\r', &mut buf).is_ok_and(|n| n > 0) {
                    for line in String::from_utf8_lossy(&buf).lines() {
                        // "  Duration: N/A, start: 1793140000.123456, bitrate: N/A"
                        if let Some(at) = line
                            .split_once("start: ")
                            .and_then(|(_, rest)| rest.split(',').next())
                            .and_then(|secs| secs.trim().parse::<f64>().ok())
                        {
                            let _ = started.send((at * 1000.0) as u64);
                        }
                        if let Ok(mut log) = log.lock() {
                            log.push(line.to_string());
                        }
                    }
                    buf.clear();
                }
            });
        }
        let Ok(started_at) = wait.recv_timeout(std::time::Duration::from_secs(VIDEO_START_SECS))
        else {
            let _ = child.kill();
            let _ = child.wait();
            let said = log.lock().map_or_default(|l| l.join("\n"));
            return Err(format!("ffmpeg did not start recording {display}:\n{said}"));
        };
        let stdin = child.stdin.take().ok_or("ffmpeg has no stdin")?;
        crate::ops::status(
            "Recording",
            &format!("{} ({display}) → {}", target.name, path.display()),
        );
        Ok(Self {
            child: Some(child),
            stop: Stop::Quit(stdin),
            path: path.to_path_buf(),
            target: target.name,
            device: display,
            recorder: "ffmpeg-x11grab",
            started_at,
            log,
        })
    }

    /// Record the Oniro emulator `day devices boot` started: its QMP socket (ohos.rs
    /// `qmp_socket`) answers `screendump`, which this reads `GRAB_FPS` times a second and pipes
    /// to ffmpeg as raw frames. Frame n always stands for `n/GRAB_FPS` seconds after the first,
    /// and a grab that takes longer than a frame repeats the previous picture rather than
    /// losing the time, so the video's clock is the host's.
    #[cfg(unix)]
    fn qemu_frames(target: &'static crate::targets::Target, path: &Path) -> Result<Self, String> {
        use std::io::{BufRead as _, Write as _};
        use std::process::{Command, Stdio};
        use std::sync::atomic::{AtomicBool, Ordering};
        let key =
            crate::ops::selected_ohos_key().map_or_else(crate::ohos::ohos_target, str::to_string);
        let port: u16 = key
            .rsplit(':')
            .next()
            .and_then(|p| p.parse().ok())
            .ok_or_else(|| {
                format!("{key} is not an emulator's connect key; --video records the emulator only")
            })?;
        let socket = crate::ohos::qmp_socket(port);
        let mut qmp = Qmp::connect(&socket).map_err(|e| {
            format!(
                "{}: {e} (boot the emulator with `day devices boot -t harmony-arkui` from this \
                 day, which gives it the control socket --video reads)",
                socket.display()
            )
        })?;
        let dump = std::env::temp_dir().join(format!("day-ohos-{port}-frame.ppm"));
        let (width, height, first) = qmp.screendump(&dump)?;
        let t0 = std::time::Instant::now();
        let started_at = unix_ms();
        let mut child = Command::new("ffmpeg")
            .args([
                "-v", "error", "-y", "-f", "rawvideo", "-pix_fmt", "rgb24", "-s",
            ])
            .arg(format!("{width}x{height}"))
            .args(["-framerate", &GRAB_FPS.to_string(), "-i", "-"])
            .args(["-c:v", "libx264", "-preset", "veryfast", "-crf", "16"])
            .args(FFMPEG_BT709)
            .args(["-movflags", "+faststart"])
            .arg(path)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("ffmpeg: {e} (--video on HarmonyOS encodes with ffmpeg)"))?;
        let log = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        if let Some(err) = child.stderr.take() {
            let log = log.clone();
            std::thread::spawn(move || {
                for line in std::io::BufReader::new(err).lines().map_while(Result::ok) {
                    if let Ok(mut log) = log.lock() {
                        log.push(line);
                    }
                }
            });
        }
        let mut stdin = child.stdin.take().ok_or("ffmpeg has no stdin")?;
        let stop = std::sync::Arc::new(AtomicBool::new(false));
        let stopping = stop.clone();
        let worker = std::thread::spawn(move || -> Result<u64, String> {
            let period = std::time::Duration::from_secs_f64(1.0 / f64::from(GRAB_FPS));
            let mut frame = first;
            let mut n = 0u64;
            while !stopping.load(Ordering::Relaxed) {
                let due = t0 + period.mul_f64(n as f64);
                if let Some(wait) = due.checked_duration_since(std::time::Instant::now()) {
                    std::thread::sleep(wait);
                }
                stdin
                    .write_all(&frame)
                    .map_err(|e| format!("ffmpeg: {e}"))?;
                n += 1;
                // Grab the next picture only when it can be ready before its frame is due;
                // behind, the loop writes the same one again until it has caught up.
                if std::time::Instant::now() < t0 + period.mul_f64(n as f64) {
                    match qmp.screendump(&dump)? {
                        (w, h, pixels) if (w, h) == (width, height) => frame = pixels,
                        // The panel changed size mid-run; the encoder cannot follow, so the
                        // last picture of the old size stands.
                        _ => {}
                    }
                }
            }
            let _ = std::fs::remove_file(&dump);
            Ok(n)
        });
        crate::ops::status(
            "Recording",
            &format!("{} → {}", target.name, path.display()),
        );
        Ok(Self {
            child: Some(child),
            stop: Stop::Grabber(stop, worker),
            path: path.to_path_buf(),
            target: target.name,
            device: key,
            recorder: "qemu-screendump",
            started_at,
            log,
        })
    }

    #[cfg(not(unix))]
    fn qemu_frames(target: &'static crate::targets::Target, _path: &Path) -> Result<Self, String> {
        Err(format!(
            "--video records {} through QEMU's control socket, which this host cannot open",
            target.name
        ))
    }

    /// Record a Windows desktop app's whole primary screen: the screen rather than the
    /// window, as on Linux, so the secondary windows, dialogs and menus a script opens are in
    /// the video too. A thread copies the screen with GDI `GRAB_FPS` times a second and encodes
    /// it with Media Foundation's H.264 encoder (`gdi_video`), so nothing beyond Windows is
    /// needed. Each picture is stamped with the `1/GRAB_FPS` slot it was grabbed in and lasts
    /// until the next; when the encoder falls behind, slots are skipped (the frame rate drops
    /// for a while) rather than queued, so the video's clock stays the host's.
    ///
    /// The run must be in the signed-in desktop session: a process in session 0 (an SSH
    /// login) has no screen to copy and records black.
    #[cfg(windows)]
    fn gdi_frames(target: &'static crate::targets::Target, path: &Path) -> Result<Self, String> {
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stopping = stop.clone();
        let out = path.to_path_buf();
        let (ready, wait) = std::sync::mpsc::channel::<Result<(u64, String), String>>();
        let worker =
            std::thread::spawn(move || gdi_video::record(&out, GRAB_FPS, &stopping, &ready));
        let (started_at, screen) =
            match wait.recv_timeout(std::time::Duration::from_secs(VIDEO_START_SECS)) {
                Ok(Ok(started)) => started,
                outcome => {
                    stop.store(true, std::sync::atomic::Ordering::Relaxed);
                    let ended = worker.join();
                    let why = match (outcome, ended) {
                        (Ok(Err(why)), _) | (_, Ok(Err(why))) => why,
                        _ => format!("no first frame within {VIDEO_START_SECS}s"),
                    };
                    return Err(format!("the Windows recorder did not start: {why}"));
                }
            };
        crate::ops::status(
            "Recording",
            &format!("{} ({screen}) → {}", target.name, path.display()),
        );
        Ok(Self {
            child: None,
            stop: Stop::Grabber(stop, worker),
            path: path.to_path_buf(),
            target: target.name,
            device: screen,
            recorder: "gdi-mediafoundation",
            started_at,
            log: std::sync::Arc::default(),
        })
    }

    /// When the recording's first frame was taken, in Unix milliseconds on this host's clock.
    pub fn started_at(&self) -> u64 {
        self.started_at
    }

    /// Stop recording, let the recorder finish its file, and write the sidecar beside it
    /// with the step timings of `reports` (the run's report files, `script_report.rs`).
    pub fn finish(mut self, reports: &[PathBuf]) -> Result<PathBuf, String> {
        let stopped_at = unix_ms();
        match std::mem::replace(&mut self.stop, Stop::Interrupt) {
            Stop::Grabber(stop, worker) => {
                // The grabber owns the encoder's stdin, or the encoder; its end is the end of
                // the encoder's input.
                stop.store(true, std::sync::atomic::Ordering::Relaxed);
                let grabbed = worker
                    .join()
                    .unwrap_or_else(|_| Err("the frame grabber panicked".into()));
                if let Err(why) = grabbed {
                    if let Some(child) = self.child.as_mut() {
                        let _ = child.kill();
                        let _ = child.wait();
                    }
                    return Err(format!("{}: {why}", self.recorder));
                }
            }
            Stop::Quit(mut stdin) => {
                use std::io::Write as _;
                let _ = stdin.write_all(b"q");
            }
            Stop::Close(stdin) => drop(stdin),
            Stop::Interrupt => {
                // A kill would leave an MP4 without its index, unplayable.
                #[cfg(unix)]
                if let Some(child) = self.child.as_ref() {
                    // SAFETY: kill(2) on the pid of a child this struct owns and has not
                    // reaped yet.
                    unsafe {
                        libc::kill(child.id() as i32, libc::SIGINT);
                    }
                }
                #[cfg(not(unix))]
                if let Some(child) = self.child.as_mut() {
                    let _ = child.kill();
                }
            }
        }
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(VIDEO_STOP_SECS);
        let finished = match self.child.as_mut() {
            // The grabber encoded in this process and has joined: the file is complete.
            None => true,
            Some(child) => loop {
                match child.try_wait() {
                    Ok(Some(_)) => break true,
                    Ok(None) if std::time::Instant::now() < deadline => {
                        std::thread::sleep(std::time::Duration::from_millis(100));
                    }
                    _ => {
                        let _ = child.kill();
                        let _ = child.wait();
                        break false;
                    }
                }
            },
        };
        if !finished || !self.path.is_file() {
            let said = self.log.lock().map_or_default(|l| l.join("\n"));
            return Err(format!(
                "{} did not finish {}:\n{said}",
                self.recorder,
                self.path.display()
            ));
        }
        let scripts: Vec<serde_json::Value> = reports
            .iter()
            .filter_map(|path| std::fs::read_to_string(path).ok())
            .filter_map(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
            .map(|report| {
                let steps: Vec<serde_json::Value> = report["step_results"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|step| {
                        serde_json::json!({
                            "index": step["index"],
                            "op": step["op"],
                            "status": step["status"],
                            "started_at_unix_ms": step["started_at_unix_ms"],
                            "finished_at_unix_ms": step["finished_at_unix_ms"],
                        })
                    })
                    .collect();
                serde_json::json!({
                    "script": report["script"],
                    "status": report["status"],
                    "locale": report["locale"],
                    "variant": report["variant"],
                    "steps": steps,
                })
            })
            .collect();
        let sidecar = self.path.with_extension("json");
        let doc = serde_json::json!({
            "schema_version": 1,
            "video": self.path.file_name().map(|n| n.to_string_lossy().into_owned()),
            "target": self.target,
            "device": self.device,
            "recorder": self.recorder,
            "started_at_unix_ms": self.started_at,
            "stopped_at_unix_ms": stopped_at,
            "scripts": scripts,
        });
        let text = serde_json::to_string_pretty(&doc).map_err(|e| e.to_string())?;
        std::fs::write(&sidecar, text).map_err(|e| format!("{}: {e}", sidecar.display()))?;
        Ok(self.path.clone())
    }
}

/// The Windows screen recorder behind `VideoRecording::gdi_frames`: GDI copies of the primary
/// screen, encoded H.264 into an MP4 by a Media Foundation sink writer.
#[cfg(windows)]
mod gdi_video {
    use std::path::Path;
    use std::sync::atomic::{AtomicBool, Ordering};
    use windows::Win32::Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CAPTUREBLT, CreateCompatibleDC,
        CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, HBITMAP, HDC, ROP_CODE,
        ReleaseDC, SRCCOPY, SelectObject,
    };
    use windows::Win32::Media::MediaFoundation::{
        IMFSample, IMFSinkWriter, MF_MT_AVG_BITRATE, MF_MT_DEFAULT_STRIDE, MF_MT_FRAME_RATE,
        MF_MT_FRAME_SIZE, MF_MT_INTERLACE_MODE, MF_MT_MAJOR_TYPE, MF_MT_MPEG2_PROFILE,
        MF_MT_PIXEL_ASPECT_RATIO, MF_MT_SUBTYPE, MF_VERSION, MFCreateMediaType,
        MFCreateMemoryBuffer, MFCreateSample, MFCreateSinkWriterFromURL, MFMediaType_Video,
        MFSTARTUP_FULL, MFShutdown, MFStartup, MFVideoFormat_H264, MFVideoFormat_RGB32,
        MFVideoInterlace_Progressive, eAVEncH264VProfile_High,
    };
    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
    use windows::Win32::UI::HiDpi::{
        DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext,
    };
    use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN};
    use windows::core::HSTRING;

    /// Bits per second for the encoder: generous, since screen text is what the video shows.
    const BITRATE: u32 = 24_000_000;

    /// Record until `stop` is set, telling `ready` the first frame's Unix-ms time and the
    /// screen's size (or why it could not start). Returns the number of frames written.
    pub(super) fn record(
        path: &Path,
        fps: u32,
        stop: &AtomicBool,
        ready: &std::sync::mpsc::Sender<Result<(u64, String), String>>,
    ) -> Result<u64, String> {
        // SAFETY: COM and Media Foundation are set up and torn down on this thread only, in
        // matched pairs, around every call that uses them.
        unsafe {
            let com = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
            let outcome = match MFStartup(MF_VERSION, MFSTARTUP_FULL) {
                Ok(()) => {
                    let outcome = run(path, fps, stop, ready);
                    let _ = MFShutdown();
                    outcome
                }
                Err(e) => Err(format!("Media Foundation did not start: {e}")),
            };
            if com {
                CoUninitialize();
            }
            if let Err(why) = &outcome {
                // Before the first frame this is the start's failure; after it, nobody listens.
                let _ = ready.send(Err(why.clone()));
            }
            outcome
        }
    }

    /// The screen copied into a top-down 32-bit DIB.
    struct Grabber {
        screen: HDC,
        memory: HDC,
        bitmap: HBITMAP,
        bits: *const u8,
        width: i32,
        height: i32,
    }

    impl Grabber {
        /// SAFETY: call on one thread; the returned grabber owns its GDI objects.
        unsafe fn new() -> Result<Self, String> {
            // SAFETY: plain GDI calls on handles this function creates and checks.
            unsafe {
                // Physical pixels, whatever the screen's scale: the grab must not be scaled.
                SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
                // H.264 takes even sizes only.
                let width = GetSystemMetrics(SM_CXSCREEN) & !1;
                let height = GetSystemMetrics(SM_CYSCREEN) & !1;
                if width <= 0 || height <= 0 {
                    return Err("no screen to record (is this the desktop session?)".into());
                }
                let screen = GetDC(None);
                if screen.is_invalid() {
                    return Err("no screen to record (is this the desktop session?)".into());
                }
                let memory = CreateCompatibleDC(Some(screen));
                let info = BITMAPINFO {
                    bmiHeader: BITMAPINFOHEADER {
                        biSize: size_of::<BITMAPINFOHEADER>() as u32,
                        biWidth: width,
                        // Negative: rows top to bottom, as the encoder's input type says.
                        biHeight: -height,
                        biPlanes: 1,
                        biBitCount: 32,
                        biCompression: BI_RGB.0,
                        ..Default::default()
                    },
                    ..Default::default()
                };
                let mut bits = std::ptr::null_mut();
                let bitmap = match CreateDIBSection(
                    Some(memory),
                    &raw const info,
                    DIB_RGB_COLORS,
                    &raw mut bits,
                    None,
                    0,
                ) {
                    Ok(bitmap) if !bits.is_null() => bitmap,
                    outcome => {
                        let _ = DeleteDC(memory);
                        ReleaseDC(None, screen);
                        return Err(format!("CreateDIBSection: {:?}", outcome.err()));
                    }
                };
                SelectObject(memory, bitmap.into());
                Ok(Self {
                    screen,
                    memory,
                    bitmap,
                    bits: bits as *const u8,
                    width,
                    height,
                })
            }
        }

        fn len(&self) -> usize {
            self.width as usize * self.height as usize * 4
        }

        /// Copy the screen into the bitmap. CAPTUREBLT takes in the layered windows (menus,
        /// tooltips, popups) a plain copy leaves out.
        fn grab(&self) -> Result<(), String> {
            // SAFETY: both DCs belong to this grabber and the bitmap is selected into `memory`.
            unsafe {
                BitBlt(
                    self.memory,
                    0,
                    0,
                    self.width,
                    self.height,
                    Some(self.screen),
                    0,
                    0,
                    ROP_CODE(SRCCOPY.0 | CAPTUREBLT.0),
                )
            }
            .map_err(|e| format!("BitBlt: {e}"))
        }

        fn pixels(&self) -> &[u8] {
            // SAFETY: the DIB section holds width × height 32-bit pixels for as long as the
            // grabber lives, and only `grab` (taking &self, on this thread) writes it.
            unsafe { std::slice::from_raw_parts(self.bits, self.len()) }
        }
    }

    impl Drop for Grabber {
        fn drop(&mut self) {
            // SAFETY: the handles were created in `new` and are released exactly once here.
            unsafe {
                let _ = DeleteDC(self.memory);
                let _ = DeleteObject(self.bitmap.into());
                ReleaseDC(None, self.screen);
            }
        }
    }

    /// An H.264 MP4 writer taking the grabber's frames (RGB32, converted by the sink writer).
    unsafe fn writer(
        path: &Path,
        width: i32,
        height: i32,
        fps: u32,
    ) -> windows::core::Result<IMFSinkWriter> {
        // SAFETY: Media Foundation is started on this thread (`record`).
        unsafe {
            let writer = MFCreateSinkWriterFromURL(&HSTRING::from(path.as_os_str()), None, None)?;
            let size = ((width as u64) << 32) | height as u64;
            let rate = (u64::from(fps) << 32) | 1;
            let out = MFCreateMediaType()?;
            out.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            out.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264)?;
            out.SetUINT32(&MF_MT_AVG_BITRATE, BITRATE)?;
            out.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_High.0 as u32)?;
            out.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
            out.SetUINT64(&MF_MT_FRAME_SIZE, size)?;
            out.SetUINT64(&MF_MT_FRAME_RATE, rate)?;
            out.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, (1 << 32) | 1)?;
            let stream = writer.AddStream(&out)?;
            let input = MFCreateMediaType()?;
            input.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            input.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
            input.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
            // A positive stride: rows top to bottom (RGB is bottom-up unless it says so).
            input.SetUINT32(&MF_MT_DEFAULT_STRIDE, (width * 4) as u32)?;
            input.SetUINT64(&MF_MT_FRAME_SIZE, size)?;
            input.SetUINT64(&MF_MT_FRAME_RATE, rate)?;
            input.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, (1 << 32) | 1)?;
            writer.SetInputMediaType(stream, &input, None)?;
            debug_assert_eq!(stream, 0);
            writer.BeginWriting()?;
            Ok(writer)
        }
    }

    /// A sample holding `pixels`, shown from frame slot `n` (its duration is set when the
    /// next picture's slot is known).
    unsafe fn sample(pixels: &[u8], n: u64, fps: u32) -> windows::core::Result<IMFSample> {
        // SAFETY: the buffer is locked for exactly the copy and holds `pixels.len()` bytes.
        unsafe {
            let buffer = MFCreateMemoryBuffer(pixels.len() as u32)?;
            let mut data = std::ptr::null_mut();
            buffer.Lock(&raw mut data, None, None)?;
            std::ptr::copy_nonoverlapping(pixels.as_ptr(), data, pixels.len());
            buffer.Unlock()?;
            buffer.SetCurrentLength(pixels.len() as u32)?;
            let sample = MFCreateSample()?;
            sample.AddBuffer(&buffer)?;
            sample.SetSampleTime(slot_time(n, fps))?;
            Ok(sample)
        }
    }

    /// The start of frame slot `n`, in Media Foundation's 100-ns units.
    fn slot_time(n: u64, fps: u32) -> i64 {
        (n as i64 * 10_000_000) / i64::from(fps)
    }

    /// SAFETY: call on the thread that started COM and Media Foundation (`record`).
    unsafe fn run(
        path: &Path,
        fps: u32,
        stop: &AtomicBool,
        ready: &std::sync::mpsc::Sender<Result<(u64, String), String>>,
    ) -> Result<u64, String> {
        // SAFETY: as the function's own contract; every handle used is created here.
        unsafe {
            let grabber = Grabber::new()?;
            let writer = writer(path, grabber.width, grabber.height, fps)
                .map_err(|e| format!("the H.264 encoder: {e}"))?;
            grabber.grab()?;
            let t0 = std::time::Instant::now();
            let _ = ready.send(Ok((
                super::unix_ms(),
                format!("screen {}x{}", grabber.width, grabber.height),
            )));
            // Each picture goes in at the frame slot it was grabbed in, and lasts until the
            // next one's: when the encoder falls behind (the machine is busy), slots are
            // skipped rather than queued, so the video loses frame rate, never sync.
            let period = std::time::Duration::from_secs_f64(1.0 / f64::from(fps));
            let mut held = (
                0u64,
                sample(grabber.pixels(), 0, fps).map_err(|e| e.to_string())?,
            );
            let mut written = 0u64;
            loop {
                let due = t0 + period.mul_f64((held.0 + 1) as f64);
                std::thread::sleep(due.saturating_duration_since(std::time::Instant::now()));
                let stopping = stop.load(Ordering::Relaxed);
                let slot = ((t0.elapsed().as_secs_f64() * f64::from(fps)) as u64).max(held.0 + 1);
                if !stopping {
                    grabber.grab()?;
                }
                let (at, pending) = held;
                pending
                    .SetSampleDuration(slot_time(slot, fps) - slot_time(at, fps))
                    .and_then(|()| writer.WriteSample(0, &pending))
                    .map_err(|e| format!("encoding frame {at}: {e}"))?;
                written += 1;
                if stopping {
                    break;
                }
                held = (
                    slot,
                    sample(grabber.pixels(), slot, fps).map_err(|e| e.to_string())?,
                );
            }
            writer
                .Finalize()
                .map_err(|e| format!("finishing {}: {e}", path.display()))?;
            Ok(written)
        }
    }
}

/// A minimal QMP client: one command at a time, replies read line by line, asynchronous
/// events skipped. Enough for `screendump`.
#[cfg(unix)]
struct Qmp {
    stream: std::os::unix::net::UnixStream,
    reader: std::io::BufReader<std::os::unix::net::UnixStream>,
}

#[cfg(unix)]
impl Qmp {
    fn connect(socket: &Path) -> Result<Self, String> {
        let stream = std::os::unix::net::UnixStream::connect(socket).map_err(|e| e.to_string())?;
        let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(10)));
        let reader = std::io::BufReader::new(stream.try_clone().map_err(|e| e.to_string())?);
        let mut qmp = Self { stream, reader };
        // The greeting, then capabilities negotiation, before any command is accepted.
        qmp.line()?;
        qmp.execute(&serde_json::json!({"execute": "qmp_capabilities"}))?;
        Ok(qmp)
    }

    fn line(&mut self) -> Result<serde_json::Value, String> {
        use std::io::BufRead as _;
        let mut line = String::new();
        match self.reader.read_line(&mut line) {
            Ok(0) => Err("QEMU closed its control socket".into()),
            Ok(_) => serde_json::from_str(&line).map_err(|e| format!("QMP: {e}")),
            Err(e) => Err(format!("QMP: {e}")),
        }
    }

    fn execute(&mut self, command: &serde_json::Value) -> Result<serde_json::Value, String> {
        use std::io::Write as _;
        let mut text = command.to_string();
        text.push('\n');
        self.stream
            .write_all(text.as_bytes())
            .map_err(|e| format!("QMP: {e}"))?;
        loop {
            let reply = self.line()?;
            if let Some(value) = reply.get("return") {
                return Ok(value.clone());
            }
            if let Some(error) = reply.get("error") {
                return Err(format!("QMP {}: {error}", command["execute"]));
            }
        }
    }

    /// The panel as (width, height, RGB bytes), through a PPM file at `dump`.
    fn screendump(&mut self, dump: &Path) -> Result<(u32, u32, Vec<u8>), String> {
        self.execute(&serde_json::json!({
            "execute": "screendump",
            "arguments": {"filename": dump.to_string_lossy()},
        }))?;
        let bytes = std::fs::read(dump).map_err(|e| format!("{}: {e}", dump.display()))?;
        parse_ppm(&bytes).ok_or_else(|| format!("{}: not a P6 PPM", dump.display()))
    }
}

/// A binary PPM (`P6`, 8-bit) as (width, height, RGB bytes), the format `screendump` writes.
#[cfg(unix)]
fn parse_ppm(bytes: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let mut fields = Vec::new();
    let mut at = 0;
    // Four whitespace-separated header fields: magic, width, height, maxval.
    while fields.len() < 4 {
        while bytes.get(at)?.is_ascii_whitespace() {
            at += 1;
        }
        let start = at;
        while !bytes.get(at)?.is_ascii_whitespace() {
            at += 1;
        }
        fields.push(std::str::from_utf8(&bytes[start..at]).ok()?);
    }
    // Exactly one whitespace byte separates the header from the pixels.
    at += 1;
    let (width, height): (u32, u32) = (fields[1].parse().ok()?, fields[2].parse().ok()?);
    if fields[0] != "P6" || fields[3] != "255" {
        return None;
    }
    let len = width as usize * height as usize * 3;
    Some((width, height, bytes.get(at..at + len)?.to_vec()))
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    #[test]
    fn parses_the_ppm_screendump_writes() {
        let mut ppm = b"P6\n2 1\n255\n".to_vec();
        ppm.extend_from_slice(&[1, 2, 3, 4, 5, 6]);
        assert_eq!(super::parse_ppm(&ppm), Some((2, 1, vec![1, 2, 3, 4, 5, 6])));
        // Short pixel data or another format is refused, not padded.
        assert_eq!(super::parse_ppm(&ppm[..ppm.len() - 1]), None);
        assert_eq!(super::parse_ppm(b"P5\n1 1\n255\n\x00"), None);
    }

    use super::*;

    #[test]
    fn gallery_publishes_development_targets_only_when_explicitly_included() {
        let root = std::env::temp_dir().join(format!("day-gallery-opt-in-{}", std::process::id()));
        std::fs::create_dir_all(root.join("website")).unwrap();
        std::fs::write(
            root.join("Day.toml"),
            "schema = 1\n[app]\nid = 'dev.example.gallery'\ntargets = ['macos-appkit']\n",
        )
        .unwrap();
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = 'gallery-fixture'\nversion = '1.0.0'\n",
        )
        .unwrap();
        let project = crate::meta::find_project(Some(&root)).unwrap();
        let shots = root.join("shots");
        let png = encode_png(1, 1, "rgb", &[0, 0, 0]).unwrap();
        for target in ["macos-appkit", "macos-gtk", "macos-qt", "_drive"] {
            let variant = shots.join(target).join("default");
            std::fs::create_dir_all(&variant).unwrap();
            std::fs::write(variant.join("fixture.png"), &png).unwrap();
        }
        let out = root.join("gallery.json");
        let opts = IndexOptions {
            screenshot_paths: vec![shots],
            out: Some(out.clone()),
        };
        let indexed_targets = || {
            index(&project, &opts).unwrap();
            let doc: serde_json::Value =
                serde_json::from_str(&std::fs::read_to_string(&out).unwrap()).unwrap();
            doc["platforms"].clone()
        };
        assert_eq!(indexed_targets(), serde_json::json!(["macos-appkit"]));
        std::fs::write(
            root.join("website/site.toml"),
            "[gallery]\ninclude-targets = ['macos-gtk', 'macos-qt']\n",
        )
        .unwrap();
        let targets = indexed_targets();
        for target in ["macos-appkit", "macos-gtk", "macos-qt"] {
            assert!(
                targets
                    .as_array()
                    .unwrap()
                    .contains(&serde_json::json!(target))
            );
        }
        assert_eq!(targets.as_array().unwrap().len(), 3);
        std::fs::write(
            root.join("website/site.toml"),
            "[gallery]\ninclude-targets = ['_drive']\n",
        )
        .unwrap();
        assert!(
            index(&project, &opts)
                .unwrap_err()
                .contains("unknown target")
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn screenshot_lint_reads_shared_scalar_and_mapping_forms_with_bom() {
        // Synthetic author document, not an app-owned resource or UI translation.
        let path = std::env::temp_dir().join(format!(
            "day-shot-shared-format-{}.yaml",
            std::process::id()
        ));
        std::fs::write(&path, "\u{feff}flow:\n- screenshot: fixture-bare\n- screenshot: {name: fixture-full, title: 'Fixture title', source: src/fixture.rs, store: true}\n- resize: auto\n").unwrap();
        let shots = script_screenshot_meta(&path);
        assert_eq!(shots.len(), 2);
        assert_eq!(shots[0].0, "fixture-bare");
        assert!(shots[0].1.title.is_none());
        assert_eq!(shots[1].0, "fixture-full");
        assert!(shots[1].1.title.is_some());
        assert_eq!(shots[1].1.source.as_deref(), Some("src/fixture.rs"));
        assert!(shots[1].1.legacy_store);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn capture_size_parses_pixels_scale_and_the_window_opt_out() {
        let size = parse_capture_size("2560x1600", 2.0).unwrap().unwrap();
        assert_eq!((size.width, size.height, size.scale), (2560, 1600, 2.0));
        assert_eq!(size.points(), (1280, 800));
        // `@` names the scale, over the table's.
        let one = parse_capture_size(" 1440X900@1 ", 2.0).unwrap().unwrap();
        assert_eq!((one.points(), one.scale), ((1440, 900), 1.0));
        assert_eq!(parse_capture_size("window", 2.0).unwrap(), None);
        assert_eq!(parse_capture_size("Window", 2.0).unwrap(), None);
    }

    #[test]
    fn capture_size_refuses_what_no_window_can_produce() {
        for bad in [
            "",
            "2560",
            "2560x",
            "0x1600",
            "2560x1600@0",
            "2560x1600@9",
            "axb",
        ] {
            assert!(parse_capture_size(bad, 2.0).is_err(), "{bad:?} parsed");
        }
        // 2561 pixels at 2x is half a point: the capture would come back a pixel off.
        let e = parse_capture_size("2561x1600", 2.0).unwrap_err();
        assert!(e.contains("whole number of points"), "{e}");
    }

    #[test]
    fn the_default_capture_is_a_mac_app_store_size() {
        let shots = crate::meta::Screenshots::default();
        let size = parse_capture_size(&shots.desktop_size, shots.desktop_scale)
            .unwrap()
            .unwrap();
        // The four sizes App Store Connect takes for a Mac screenshot.
        let accepted = [(1280, 800), (1440, 900), (2560, 1600), (2880, 1800)];
        assert!(accepted.contains(&(size.width, size.height)));
        assert_eq!(size.points(), (1280, 800));
    }

    #[test]
    fn capture_envs_leave_a_variable_the_caller_set() {
        let size = parse_capture_size("2560x1600", 2.0).unwrap().unwrap();
        let given = vec![("DAY_WINDOW".to_string(), "500x640".to_string())];
        let envs = capture_envs(size, &given);
        assert!(!envs.iter().any(|(k, _)| k == "DAY_WINDOW"));
        // Only asserted when the test environment itself does not set it.
        if std::env::var_os("DAY_CAPTURE_SCALE").is_none() {
            assert!(envs.contains(&("DAY_CAPTURE_SCALE".to_string(), "2".to_string())));
        }
    }

    #[test]
    fn text_resolution_falls_back_language_then_english() {
        let map = Text::ByLocale(BTreeMap::from([
            ("en".into(), "Home".into()),
            ("fr-FR".into(), "Accueil".into()),
        ]));
        assert_eq!(map.resolve("fr-FR"), Some("Accueil"));
        assert_eq!(map.resolve("fr"), Some("Accueil")); // language match
        assert_eq!(map.resolve("zh-CN"), Some("Home")); // English fallback
        let no_en = Text::ByLocale(BTreeMap::from([("fr".into(), "Accueil".into())]));
        assert_eq!(no_en.resolve("de"), Some("Accueil")); // any value beats none
        assert_eq!(Text::Plain("X".into()).resolve("anything"), Some("X"));
    }

    #[test]
    fn variant_names_parse_to_theme_and_locale() {
        assert_eq!(parse_variant("default"), (None, None));
        assert_eq!(parse_variant("light"), (Some("light"), None));
        assert_eq!(parse_variant("dark-fr"), (Some("dark"), Some("fr")));
        assert_eq!(parse_variant("light-zh-CN"), (Some("light"), Some("zh-CN")));
        assert_eq!(parse_variant("fr"), (None, Some("fr")));
        // Not locale-shaped: a local capture's ad-hoc variant claims no locale.
        assert_eq!(parse_variant("uicheck"), (None, None));
        assert_eq!(parse_variant("light-uicheck"), (Some("light"), None));
    }

    #[test]
    fn derived_labels_title_case_ids() {
        assert_eq!(derived_label("home"), "Home");
        assert_eq!(derived_label("list-item-100"), "List Item 100");
    }

    #[test]
    fn iso_utc_now_is_shaped_like_iso8601() {
        let s = iso_utc_now();
        assert_eq!(s.len(), 20, "{s}");
        assert_eq!(&s[4..5], "-");
        assert!(s.ends_with('Z'));
        // The year is sane (catches an off-by-era in the civil arithmetic).
        let year: i32 = s[..4].parse().unwrap();
        assert!((2024..2100).contains(&year), "{s}");
    }

    #[test]
    fn extract_meta_strips_the_step() {
        let mut step = serde_json::from_str::<serde_json::Map<_, _>>(
            r#"{"op":"screenshot","name":"home","title":{"en":"Home","fr":"Accueil"},"caption":"The hub","source":"src/lib.rs","store":2}"#,
        )
        .unwrap();
        let meta = extract_meta(&mut step);
        assert!(
            !step.contains_key("title")
                && !step.contains_key("caption")
                && !step.contains_key("source")
                && !step.contains_key("store")
        );
        assert_eq!(meta.title.unwrap().resolve("fr"), Some("Accueil"));
        assert_eq!(meta.caption.unwrap().resolve("en"), Some("The hub"));
        assert_eq!(meta.source.as_deref(), Some("src/lib.rs"));
        // The retired `store:` key is stripped like the others and remembered, so the runner
        // can say once that the listing lives in store/storefront.toml now.
        assert!(meta.legacy_store);
        let mut step =
            serde_json::from_str::<serde_json::Map<_, _>>(r#"{"op":"screenshot","name":"x"}"#)
                .unwrap();
        assert!(!extract_meta(&mut step).legacy_store);
    }

    #[test]
    fn record_upserts_and_prunes() {
        let dir = std::env::temp_dir().join(format!("day-shot-index-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let vdir = dir.join("macos-appkit").join("light");
        std::fs::create_dir_all(&vdir).unwrap();
        // A tiny valid-enough PNG header (8 magic + IHDR chunk).
        let mut png = vec![
            0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 0x0d,
        ];
        png.extend(b"IHDR");
        png.extend(2u32.to_be_bytes());
        png.extend(3u32.to_be_bytes());
        std::fs::write(vdir.join("home.png"), &png).unwrap();
        let entry = target_entry(
            &vdir.join("home.png"),
            "light",
            None,
            "home",
            Some("en"),
            None,
        )
        .unwrap();
        assert_eq!((entry.width, entry.height), (Some(2), Some(3)));
        record_target_entries(&dir, "macos-appkit", vec![entry.clone()]);
        // Upsert replaces rather than duplicates; a vanished file is pruned.
        record_target_entries(&dir, "macos-appkit", vec![entry]);
        let idx: TargetIndex = serde_json::from_str(
            &std::fs::read_to_string(dir.join("macos-appkit/gallery.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(idx.screenshots.len(), 1);
        std::fs::remove_file(vdir.join("home.png")).unwrap();
        let ghost = TargetEntry {
            file: "gone.png".into(),
            variant: "light".into(),
            theme: Some("light".into()),
            device: None,
            shot: "gone".into(),
            locale: None,
            title: None,
            caption: None,
            source: None,
            width: None,
            height: None,
            bytes: 0,
            sha256: String::new(),
        };
        record_target_entries(&dir, "macos-appkit", vec![ghost]);
        let idx: TargetIndex = serde_json::from_str(
            &std::fs::read_to_string(dir.join("macos-appkit/gallery.json")).unwrap(),
        )
        .unwrap();
        assert!(idx.screenshots.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A list declared on the target alone serves the store the rules stage for it: the index's
    /// `stores` block carries the store's resolved list, which is the only place the stager and
    /// the App Fair's queue read a store's captures from (Games-Fair v2.1.9 shipped an index
    /// whose `stores` was empty, and the queue refused the submission as "declares none").
    #[test]
    fn a_target_level_list_serves_the_store_the_rules_stage_for_it() {
        let dir = std::env::temp_dir().join(format!("day-shots-store-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut png = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13];
        png.extend(b"IHDR");
        png.extend(2u32.to_be_bytes());
        png.extend(3u32.to_be_bytes());
        let project_dir = dir.join("project");
        std::fs::create_dir_all(project_dir.join("store")).unwrap();
        std::fs::write(
            project_dir.join("Day.toml"),
            "schema = 1\n[app]\nid = \"dev.example.app\"\ntargets = [\"android-material\"]\n",
        )
        .unwrap();
        std::fs::write(
            project_dir.join("Cargo.toml"),
            "[package]\nname = \"app\"\nversion = \"1.0.0\"\n",
        )
        .unwrap();
        std::fs::write(
            project_dir.join("store/storefront.toml"),
            "[storefront.android-material.screenshots]\ndefault = [\"home\"]\n",
        )
        .unwrap();
        let project = crate::meta::find_project(Some(&project_dir)).unwrap();
        // Two profiles: the phone, and the optional API-floor row a CI matrix adds under its own
        // slug, which Google Play has no slot for.
        let tree = dir.join("shots");
        let mut entries = Vec::new();
        for device in ["phone", "medium-phone-24"] {
            let vdir = tree.join("android-material").join(device).join("light");
            std::fs::create_dir_all(&vdir).unwrap();
            std::fs::write(vdir.join("home.png"), &png).unwrap();
            entries.push(
                target_entry(
                    &vdir.join("home.png"),
                    "light",
                    Some(device),
                    "home",
                    Some("en"),
                    None,
                )
                .unwrap(),
            );
        }
        record_target_entries(&tree, "android-material", entries);
        let out = dir.join("gallery.json");
        index(
            &project,
            &IndexOptions {
                screenshot_paths: vec![tree.clone()],
                out: Some(out.clone()),
            },
        )
        .unwrap();
        let doc: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&out).unwrap()).unwrap();
        let listings = &doc["listings"]["android-material"];
        let home = serde_json::json!([{ "shot": "home", "theme": "light" }]);
        assert_eq!(listings["website"]["phone"]["en"], home);
        assert_eq!(listings["website"]["medium-phone-24"]["en"], home);
        let play = &listings["stores"]["google-play-store"];
        assert_eq!(
            play["phone"]["en"], home,
            "the store the rules stage for android-material takes the target's list"
        );
        assert!(
            play.get("medium-phone-24").is_none(),
            "a profile the store has no slot for stays out of its block: {play}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Each device profile's captures go to their own index, `<target>/<device>/gallery.json`,
    /// and `index` reads those beside the target's own, so two profiles that ran on two
    /// machines never wrote the same file. Two artifacts from an older runner, each with its
    /// device in `<target>/gallery.json`, still merge whole when handed over as two roots.
    #[test]
    fn device_indexes_live_apart_and_merge_whole() {
        let dir = std::env::temp_dir().join(format!("day-shots-split-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut png = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13];
        png.extend(b"IHDR");
        png.extend(2u32.to_be_bytes());
        png.extend(3u32.to_be_bytes());
        // A project, for `index` to read its locale and site from.
        let project_dir = dir.join("project");
        std::fs::create_dir_all(&project_dir).unwrap();
        std::fs::write(
            project_dir.join("Day.toml"),
            "schema = 1\n[app]\nid = \"dev.example.app\"\ntargets = [\"ios-uikit\"]\n",
        )
        .unwrap();
        std::fs::write(
            project_dir.join("Cargo.toml"),
            "[package]\nname = \"app\"\nversion = \"1.0.0\"\n",
        )
        .unwrap();
        // The listings: the website's list, an iPhone list of its own, and the iPad falling
        // back to the target's default; a store the CLI does not know rides through.
        std::fs::create_dir_all(project_dir.join("store")).unwrap();
        std::fs::write(
            project_dir.join("store/storefront.toml"),
            "[storefront.ios-uikit.screenshots]\ndefault = [\"home\"]\n\
             [storefront.ios-uikit.screenshots.fr]\ndefault = [\"home\", \"home\", \"home\"]\n\
             [storefront.ios-uikit.apple-app-store.screenshots]\niphone = [{ name = \"home\", theme = \"dark\" }]\n\
             [storefront.ios-uikit.altstore.screenshots]\ndefault = [\"home\", \"home\"]\n",
        )
        .unwrap();
        let project = crate::meta::find_project(Some(&project_dir)).unwrap();
        let marked = |n: u32| ShotMeta {
            title: Some(Text::Plain("Home".into())),
            caption: Some(Text::Plain(format!("mark {n}"))),
            ..ShotMeta::default()
        };

        // One tree, two device profiles recorded one after the other, as a local run does.
        let tree = dir.join("one");
        for device in ["iphone", "ipad"] {
            let vdir = tree.join("ios-uikit").join(device).join("light");
            std::fs::create_dir_all(&vdir).unwrap();
            std::fs::write(vdir.join("home.png"), &png).unwrap();
            let entry = target_entry(
                &vdir.join("home.png"),
                "light",
                Some(device),
                "home",
                Some("en"),
                Some(&marked(1)),
            )
            .unwrap();
            record_target_entries(&tree, "ios-uikit", vec![entry]);
        }
        assert!(tree.join("ios-uikit/iphone/gallery.json").is_file());
        assert!(tree.join("ios-uikit/ipad/gallery.json").is_file());
        assert!(
            !tree.join("ios-uikit/gallery.json").exists(),
            "no shared file to collide on"
        );
        let out = dir.join("one.json");
        index(
            &project,
            &IndexOptions {
                screenshot_paths: vec![tree.clone()],
                out: Some(out.clone()),
            },
        )
        .unwrap();
        let doc: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&out).unwrap()).unwrap();
        let marked_devices = |doc: &serde_json::Value| -> Vec<String> {
            let mut v: Vec<String> = doc["screenshots"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|e| e["caption"].as_str() == Some("mark 1") && e["title"].is_string())
                .map(|e| e["device"].as_str().unwrap().to_string())
                .collect();
            v.sort();
            v
        };
        assert_eq!(marked_devices(&doc), ["ipad", "iphone"]);
        let listings = &doc["listings"]["ios-uikit"];
        assert_eq!(
            listings["website"]["iphone"]["en"],
            serde_json::json!([{ "shot": "home", "theme": "light" }])
        );
        assert_eq!(
            listings["website"]["ipad"]["en"],
            serde_json::json!([{ "shot": "home", "theme": "light" }])
        );
        assert_eq!(
            listings["website"]["ipad"]["fr"].as_array().map(Vec::len),
            Some(3),
            "a declared locale is resolved even when nothing was captured in it"
        );
        assert_eq!(
            listings["stores"]["apple-app-store"]["iphone"]["en"],
            serde_json::json!([{ "shot": "home", "theme": "dark" }])
        );
        assert_eq!(
            listings["stores"]["apple-app-store"]["ipad"]["en"],
            serde_json::json!([{ "shot": "home", "theme": "light" }]),
            "the iPad takes the target's default"
        );
        assert_eq!(
            listings["stores"]["apple-app-store"]["ipad"]["fr"]
                .as_array()
                .map(Vec::len),
            Some(3),
            "the store falls through to the target's French list"
        );
        assert_eq!(
            listings["stores"]["altstore"]["ipad"]["en"]
                .as_array()
                .map(Vec::len),
            Some(2)
        );
        assert!(
            doc["screenshots"][0].get("store").is_none(),
            "the per-capture mark is gone"
        );
        // A target table with submission info and no screenshot lists declares nothing about
        // screenshots: no listing, so a site falls back to showing every capture rather than
        // obeying an empty list.
        std::fs::write(
            project_dir.join("store/storefront.toml"),
            "[storefront.ios-uikit.apple-app-store.submission-info]\napple-category = \"GAMES\"\n",
        )
        .unwrap();
        std::fs::remove_file(project_dir.join("store/app.toml")).ok();
        let project = crate::meta::find_project(Some(&project_dir)).unwrap();
        let out = dir.join("stub.json");
        index(
            &project,
            &IndexOptions {
                screenshot_paths: vec![tree.clone()],
                out: Some(out.clone()),
            },
        )
        .unwrap();
        let doc: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&out).unwrap()).unwrap();
        assert!(
            doc["listings"].get("ios-uikit").is_none(),
            "no screenshot lists, no listing: {}",
            doc["listings"]
        );

        // Two artifacts of an older runner: each root has its device in
        // `ios-uikit/gallery.json`. Handed over as two roots, both keep their metadata.
        for device in ["iphone", "ipad"] {
            let root = dir.join("artifacts").join(format!("screenshots-{device}"));
            let vdir = root.join("ios-uikit").join(device).join("light");
            std::fs::create_dir_all(&vdir).unwrap();
            std::fs::write(vdir.join("home.png"), &png).unwrap();
            let entry = target_entry(
                &vdir.join("home.png"),
                "light",
                Some(device),
                "home",
                Some("en"),
                Some(&marked(1)),
            )
            .unwrap();
            let idx = TargetIndex {
                generator: "test".into(),
                target: "ios-uikit".into(),
                screenshots: vec![entry],
            };
            std::fs::write(
                root.join("ios-uikit/gallery.json"),
                serde_json::to_string(&idx).unwrap(),
            )
            .unwrap();
        }
        let out = dir.join("two.json");
        index(
            &project,
            &IndexOptions {
                screenshot_paths: vec![
                    dir.join("artifacts/screenshots-iphone"),
                    dir.join("artifacts/screenshots-ipad"),
                ],
                out: Some(out.clone()),
            },
        )
        .unwrap();
        let doc: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&out).unwrap()).unwrap();
        assert_eq!(marked_devices(&doc), ["ipad", "iphone"]);

        // A stale shared index from before the split gives up the device it re-records.
        let tree = dir.join("stale");
        let vdir = tree.join("ios-uikit/iphone/light");
        std::fs::create_dir_all(&vdir).unwrap();
        std::fs::write(vdir.join("home.png"), &png).unwrap();
        let old = target_entry(
            &vdir.join("home.png"),
            "light",
            Some("iphone"),
            "home",
            Some("en"),
            None,
        )
        .unwrap();
        std::fs::write(
            tree.join("ios-uikit/gallery.json"),
            serde_json::to_string(&TargetIndex {
                generator: "test".into(),
                target: "ios-uikit".into(),
                screenshots: vec![old],
            })
            .unwrap(),
        )
        .unwrap();
        let fresh = target_entry(
            &vdir.join("home.png"),
            "light",
            Some("iphone"),
            "home",
            Some("en"),
            Some(&marked(3)),
        )
        .unwrap();
        record_target_entries(&tree, "ios-uikit", vec![fresh]);
        let shared: TargetIndex = serde_json::from_str(
            &std::fs::read_to_string(tree.join("ios-uikit/gallery.json")).unwrap(),
        )
        .unwrap();
        assert!(
            shared.screenshots.is_empty(),
            "the shared file no longer describes the iphone"
        );
        let out = dir.join("stale.json");
        index(
            &project,
            &IndexOptions {
                screenshot_paths: vec![tree.clone()],
                out: Some(out.clone()),
            },
        )
        .unwrap();
        let doc: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&out).unwrap()).unwrap();
        assert_eq!(doc["screenshots"][0]["caption"].as_str(), Some("mark 3"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A device level and a device-less level coexist in one target's tree and one index.
    ///
    /// The tree walk tells them apart by content, not by name: `ipad/` holds directories, so it
    /// is a device; `light/` holds captures, so it is a variant. Getting that wrong either hides
    /// every device capture or invents a device called "light", and both look like an empty
    /// gallery column rather than an error.
    #[test]
    fn a_device_level_and_a_plain_variant_coexist() {
        let dir = std::env::temp_dir().join(format!("day-shots-dev-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let plain = dir.join("ios-uikit/light");
        let ipad = dir.join("ios-uikit/ipad/dark");
        std::fs::create_dir_all(&plain).unwrap();
        std::fs::create_dir_all(&ipad).unwrap();
        let mut png = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13];
        png.extend(b"IHDR");
        png.extend(2u32.to_be_bytes());
        png.extend(3u32.to_be_bytes());
        std::fs::write(plain.join("home.png"), &png).unwrap();
        std::fs::write(ipad.join("home.png"), &png).unwrap();

        let found = variant_dirs(&dir.join("ios-uikit"));
        assert!(
            found.contains(&(None, "light".to_string(), plain.clone())),
            "the plain variant was not seen as one: {found:?}"
        );
        assert!(
            found.contains(&(Some("ipad".to_string()), "dark".to_string(), ipad.clone())),
            "the device level was not seen as one: {found:?}"
        );

        // Both survive an upsert, because the key includes the device.
        let a = target_entry(&plain.join("home.png"), "light", None, "home", None, None).unwrap();
        let b = target_entry(
            &ipad.join("home.png"),
            "dark",
            Some("ipad"),
            "home",
            None,
            None,
        )
        .unwrap();
        record_target_entries(&dir, "ios-uikit", vec![a, b]);
        let idx: TargetIndex = serde_json::from_str(
            &std::fs::read_to_string(dir.join("ios-uikit/gallery.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(
            idx.screenshots.len(),
            2,
            "same shot, same file, different device — one must not evict the other"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A capture tree of generated PNG files with the layout a CI artifact has: two device
    /// profiles of one target, an opaque RGBA capture, a translucent one, a grayscale one, and
    /// the target's own index beside them.
    fn bundle_fixture(name: &str) -> (PathBuf, Vec<(String, Vec<u8>)>) {
        let dir = std::env::temp_dir().join(format!("day-shots-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let shade = |n: usize, seed: u8| -> Vec<u8> {
            (0..n).map(|i| (i as u8).wrapping_mul(31) ^ seed).collect()
        };
        let rgb = shade(6 * 4 * 3, 7);
        let opaque: Vec<u8> = rgb
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[1], p[2], 255])
            .collect();
        let shots = [
            (
                "tree/ios-uikit/ipad/light/home.png",
                6u32,
                4u32,
                png::ColorType::Rgba,
                opaque,
            ),
            (
                "tree/ios-uikit/ipad/dark/home.png",
                6,
                4,
                png::ColorType::Rgba,
                shade(6 * 4 * 4, 3),
            ),
            (
                "tree/ios-uikit/iphone/light/home.png",
                5,
                3,
                png::ColorType::Grayscale,
                shade(15, 9),
            ),
            (
                "tree/ios-uikit/iphone/light/about.png",
                5,
                3,
                png::ColorType::Rgb,
                shade(45, 5),
            ),
        ];
        let mut pixels = Vec::new();
        for (path, w, h, color, samples) in shots {
            let file = dir.join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            let mut bytes = Vec::new();
            let mut enc = png::Encoder::new(&mut bytes, w, h);
            enc.set_color(color);
            enc.set_depth(png::BitDepth::Eight);
            let mut wr = enc.write_header().unwrap();
            wr.write_image_data(&samples).unwrap();
            wr.finish().unwrap();
            std::fs::write(&file, &bytes).unwrap();
            let (_, _, _, decoded) = decode_png(&file).unwrap();
            pixels.push((path.trim_start_matches("tree/").to_string(), decoded));
        }
        std::fs::write(
            dir.join("tree/ios-uikit/ipad/gallery.json"),
            "{\"generator\": \"day launch --script\", \"target\": \"ios-uikit\", \"screenshots\": []}\n",
        )
        .unwrap();
        // A run's own gallery page at the tree's root: in the tree's bundle, not the merged one.
        std::fs::write(
            dir.join("tree/index.html"),
            "<!doctype html><title>day screenshots</title>\n",
        )
        .unwrap();
        (dir, pixels)
    }

    /// The paths of a bundle's tar entries, in order, through the CLI's own reader.
    fn bundle_paths(archive: &Path) -> Vec<String> {
        use std::io::Read as _;
        let file = std::fs::File::open(archive).unwrap();
        let stream =
            liblzma::stream::Stream::new_stream_decoder(u64::MAX, liblzma::stream::CONCATENATED)
                .unwrap();
        let mut tar = liblzma::read::XzDecoder::new_stream(std::io::BufReader::new(file), stream);
        let mut paths = Vec::new();
        while let Some((path, size)) = tar_next(&mut tar).unwrap() {
            let mut data = Vec::new();
            tar.by_ref().take(size).read_to_end(&mut data).unwrap();
            skip_padding(&mut tar, size).unwrap();
            paths.push(path);
        }
        paths
    }

    #[test]
    fn a_bundle_returns_the_pixels_it_was_given() {
        let (dir, pixels) = bundle_fixture("bundle");
        let index = serde_json::json!({
            "generator": "day screenshot index",
            "screenshots": pixels.iter().map(|(p, _)| serde_json::json!({ "path": format!("gallery/{p}") })).collect::<Vec<_>>(),
        });
        write_index(&dir.join("tree/gallery.json"), &index).unwrap();
        pack(&PackOptions {
            roots: vec![dir.join("tree")],
            out: dir.join("assets/screenshots.tar.xz"),
            index: Some(dir.join("tree/gallery.json")),
            index_out: Some(dir.join("assets/gallery.json")),
            each: Some(dir.join("assets")),
        })
        .unwrap();

        // The checksum list leads, the index follows, the captures come by shot then variant,
        // and the tree's root index gave way to the merged one.
        let paths = bundle_paths(&dir.join("assets/screenshots.tar.xz"));
        assert_eq!(
            paths,
            [
                "SHA256SUMS",
                "gallery.json",
                "ios-uikit/ipad/gallery.json",
                "ios-uikit/ipad/dark/home.png",
                "ios-uikit/ipad/light/home.png",
                "ios-uikit/iphone/light/about.png",
                "ios-uikit/iphone/light/home.png",
            ]
        );
        // The per-tree bundle is the same body under its own header.
        let own = bundle_paths(&dir.join("assets/tree.tar.xz"));
        assert_eq!(
            own,
            [
                "SHA256SUMS",
                "index.html",
                "ios-uikit/ipad/gallery.json",
                "ios-uikit/ipad/dark/home.png",
                "ios-uikit/ipad/light/home.png",
                "ios-uikit/iphone/light/about.png",
                "ios-uikit/iphone/light/home.png"
            ]
        );

        // The written index describes the bundle and each capture as archived.
        let doc = read_index(&dir.join("assets/gallery.json")).unwrap();
        assert_eq!(doc["archive"]["format"], ARCHIVE_FORMAT);
        assert_eq!(doc["archive"]["file"], "screenshots.tar.xz");
        assert_eq!(
            doc["archive"]["bytes"],
            std::fs::metadata(dir.join("assets/screenshots.tar.xz"))
                .unwrap()
                .len()
        );
        assert_eq!(doc["archive"]["parts"][0]["file"], "tree.tar.xz");
        assert_eq!(
            doc["screenshots"][0]["archived"]["sha256"]
                .as_str()
                .unwrap()
                .len(),
            64
        );

        // Both bundles check clean and unpack to the same pixels.
        for archive in ["assets/screenshots.tar.xz", "assets/tree.tar.xz"] {
            unpack(&UnpackOptions {
                archive: dir.join(archive),
                out: None,
            })
            .unwrap();
            let out = dir.join("out").join(archive.replace('/', "-"));
            unpack(&UnpackOptions {
                archive: dir.join(archive),
                out: Some(out.clone()),
            })
            .unwrap();
            for (path, want) in &pixels {
                let (_, _, _, got) = decode_png(&out.join(path)).unwrap();
                assert_eq!(&got, want, "{archive}: {path}");
            }
            assert!(out.join("ios-uikit/ipad/gallery.json").is_file());
            assert_eq!(
                out.join("index.html").is_file(),
                archive.ends_with("tree.tar.xz")
            );
        }
        // The unpacked merged index describes the files written and no archive.
        let unpacked = read_index(&dir.join("out/assets-screenshots.tar.xz/gallery.json")).unwrap();
        assert!(unpacked.get("archive").is_none());
        for (e, (path, _)) in unpacked["screenshots"]
            .as_array()
            .unwrap()
            .iter()
            .zip(&pixels)
        {
            let bytes =
                std::fs::read(dir.join("out/assets-screenshots.tar.xz").join(path)).unwrap();
            assert!(e.get("archived").is_none());
            assert_eq!(e["bytes"], bytes.len());
            assert_eq!(e["sha256"], sha256_hex(&bytes));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A bundle built by hand: the entries given, in a single xz stream.
    fn craft_bundle(path: &Path, entries: &[(&str, &[u8])]) {
        let mut file = std::fs::File::create(path).unwrap();
        xz_stream(&mut file, 1 << 20, |w| {
            for (name, data) in entries {
                tar_entry(w, name, data)?;
            }
            w.write_all(&[0u8; 2 * BLOCK]).map_err(|e| e.to_string())
        })
        .unwrap();
    }

    #[test]
    fn unpack_refuses_what_the_checksums_do_not_vouch_for() {
        let dir = std::env::temp_dir().join(format!("day-shots-refuse-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let data = b"not a capture, and that is fine for a checksum";
        let sum = sha256_hex(data);
        let check = |name: &str, entries: &[(&str, &[u8])]| -> String {
            let path = dir.join(name);
            craft_bundle(&path, entries);
            unpack(&UnpackOptions {
                archive: path,
                out: None,
            })
            .unwrap_err()
        };
        let good = format!("{sum}  a/b.txt\n");
        assert!(
            unpack(&UnpackOptions {
                archive: {
                    let p = dir.join("good.tar.xz");
                    craft_bundle(&p, &[("SHA256SUMS", good.as_bytes()), ("a/b.txt", data)]);
                    p
                },
                out: None
            })
            .is_ok()
        );
        // A changed file.
        let err = check(
            "changed.tar.xz",
            &[
                ("SHA256SUMS", good.as_bytes()),
                ("a/b.txt", b"something else"),
            ],
        );
        assert!(err.contains("hashes to"), "{err}");
        // A file the list does not name, and a listed file the archive lacks.
        let err = check(
            "extra.tar.xz",
            &[
                ("SHA256SUMS", good.as_bytes()),
                ("a/b.txt", data),
                ("c.txt", data),
            ],
        );
        assert!(err.contains("not listed"), "{err}");
        let err = check("short.tar.xz", &[("SHA256SUMS", good.as_bytes())]);
        assert!(
            err.contains("lists 1 file(s), and the archive holds 0"),
            "{err}"
        );
        // A path that climbs out, and an archive that does not lead with the list.
        let climb = format!("{sum}  ../escape.txt\n");
        let err = check(
            "climb.tar.xz",
            &[("SHA256SUMS", climb.as_bytes()), ("../escape.txt", data)],
        );
        assert!(err.contains("leaves the output directory"), "{err}");
        let err = check("bare.tar.xz", &[("a/b.txt", data)]);
        assert!(err.contains("not a screenshot bundle"), "{err}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn tar_headers_round_trip_long_paths() {
        let long = format!("{}/{}.png", "d".repeat(120), "f".repeat(60));
        let mut buf = Vec::new();
        tar_entry(&mut buf, &long, b"xyz").unwrap();
        tar_entry(&mut buf, "short.png", b"").unwrap();
        let mut r = std::io::Cursor::new(buf);
        assert_eq!(tar_next(&mut r).unwrap(), Some((long, 3)));
        skip_padding(&mut r, 3).unwrap();
        let mut data = [0u8; 3];
        std::io::Read::read_exact(&mut r, &mut data).unwrap();
        // The entry data sits after the header, then its padding.
        let mut rest = Vec::new();
        std::io::Read::read_to_end(&mut r, &mut rest).unwrap();
        assert_eq!(rest.len() % BLOCK, 0);
        assert!(tar_header(&"x".repeat(300), 0).is_err());
    }

    /// A minimal ICC profile whose only tag is a `desc` naming it.
    fn icc_named(name: &str) -> Vec<u8> {
        let mut tag = b"desc\0\0\0\0".to_vec();
        tag.extend((name.len() as u32 + 1).to_be_bytes());
        tag.extend(name.as_bytes());
        tag.push(0);
        let mut profile = vec![0u8; 128];
        profile.extend(1u32.to_be_bytes());
        profile.extend(b"desc");
        profile.extend(144u32.to_be_bytes());
        profile.extend((tag.len() as u32).to_be_bytes());
        profile.extend(tag);
        profile
    }

    /// The chunk names of a PNG file, `IDAT` once.
    fn chunk_names(bytes: &[u8]) -> Vec<String> {
        let mut names: Vec<String> = Vec::new();
        let mut at = 8;
        while at + 8 <= bytes.len() {
            let len = u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
            let name = String::from_utf8_lossy(&bytes[at + 4..at + 8]).into_owned();
            if names.last() != Some(&name) {
                names.push(name);
            }
            at += 12 + len;
        }
        names
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn simulator_frame_preserves_pixels_through_all_rotations() {
        use crate::ios_capture::Rotation::{Down, Left, Right, Up};
        let dir = crate::ios_capture::ScratchDir::create(&std::env::temp_dir(), "day-frame-test-")
            .unwrap();
        let src = dir.path().join("panel.png");
        let dst = dir.path().join("gallery.png");
        for (kind, channels) in [("rgb24", 3), ("rgba", 4)] {
            let colors = |order: &[u8]| -> Vec<u8> {
                order
                    .iter()
                    .flat_map(|&n| [n, 12 + n, 19 - n, 80 + n].into_iter().take(channels))
                    .collect()
            };
            std::fs::write(
                &src,
                encode_png(3, 2, kind, &colors(&[1, 2, 3, 4, 5, 6])).unwrap(),
            )
            .unwrap();
            for (rotation, w, h, order) in [
                (Up, 3, 2, [1, 2, 3, 4, 5, 6]),
                (Down, 3, 2, [6, 5, 4, 3, 2, 1]),
                (Left, 2, 3, [3, 6, 2, 5, 1, 4]),
                (Right, 2, 3, [4, 1, 5, 2, 6, 3]),
            ] {
                save_simulator_frame(&src, &dst, rotation, (3, 2)).unwrap();
                assert_eq!(decode_png(&dst).unwrap(), (w, h, kind, colors(&order)));
            }
        }
        std::fs::remove_file(&dst).unwrap();
        assert!(save_simulator_frame(&src, &dst, Up, (5, 3)).is_err());
        std::fs::write(&src, b"partial frame").unwrap();
        assert!(save_simulator_frame(&src, &dst, Up, (3, 2)).is_err());
        assert!(!dst.exists());
    }

    #[test]
    fn a_capture_is_normalized_to_one_file_shape() {
        let dir = std::env::temp_dir().join(format!("day-shots-normal-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let write = |name: &str, samples: &[u8], icc: Option<Vec<u8>>| {
            let mut info = png::Info::with_size(4, 2);
            info.color_type = png::ColorType::Rgba;
            info.bit_depth = png::BitDepth::Eight;
            info.icc_profile = icc.map(Into::into);
            info.pixel_dims = Some(png::PixelDimensions {
                xppu: 3779,
                yppu: 3779,
                unit: png::Unit::Meter,
            });
            let mut bytes = Vec::new();
            let mut enc = png::Encoder::with_info(&mut bytes, info).unwrap();
            enc.add_text_chunk("Software".into(), "a capture tool".into())
                .unwrap();
            let mut wr = enc.write_header().unwrap();
            wr.write_image_data(samples).unwrap();
            wr.finish().unwrap();
            let path = dir.join(name);
            std::fs::write(&path, &bytes).unwrap();
            path
        };
        let opaque: Vec<u8> = (0..8u8).flat_map(|i| [i * 9, 200 - i, i, 255]).collect();
        let mut rounded = opaque.clone();
        rounded[3] = 0; // one transparent corner pixel

        // Opaque RGBA with stray chunks becomes RGB with an sRGB tag and nothing else.
        let path = write("opaque.png", &opaque, None);
        assert!(normalize_capture(&path).unwrap());
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(chunk_names(&bytes), ["IHDR", "sRGB", "IDAT", "IEND"]);
        assert_eq!(bytes[25], 2, "color type RGB");
        let (w, h, pixels, rgb) = decode_png(&path).unwrap();
        assert_eq!((w, h, pixels), (4, 2, "rgb24"));
        let (px, _) = opaque.as_chunks::<4>();
        assert_eq!(
            rgb,
            px.iter()
                .flat_map(|p| [p[0], p[1], p[2]])
                .collect::<Vec<u8>>()
        );
        // A second pass writes the same bytes: the index's sha-256 is stable.
        assert!(normalize_capture(&path).unwrap());
        assert_eq!(std::fs::read(&path).unwrap(), bytes);

        // A translucent pixel keeps the alpha channel, sample for sample.
        let path = write("rounded.png", &rounded, None);
        assert!(normalize_capture(&path).unwrap());
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(chunk_names(&bytes), ["IHDR", "sRGB", "IDAT", "IEND"]);
        assert_eq!(decode_png(&path).unwrap(), (4, 2, "rgba", rounded));

        // An embedded sRGB profile is replaced by the tag; a display's profile stops the
        // rewrite, because its samples are not sRGB.
        let path = write("srgb.png", &opaque, Some(icc_named("sRGB IEC61966-2.1")));
        assert!(normalize_capture(&path).unwrap());
        assert_eq!(
            chunk_names(&std::fs::read(&path).unwrap()),
            ["IHDR", "sRGB", "IDAT", "IEND"]
        );
        let path = write("display.png", &opaque, Some(icc_named("Display")));
        let before = std::fs::read(&path).unwrap();
        assert!(!normalize_capture(&path).unwrap());
        assert_eq!(std::fs::read(&path).unwrap(), before);
        assert!(embeds_icc_profile(&path));

        std::fs::write(dir.join("text.png"), "not a png").unwrap();
        assert!(normalize_capture(&dir.join("text.png")).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
