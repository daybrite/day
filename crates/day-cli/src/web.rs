// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

//! web-dom build + launch (DESIGN.md §9, docs/web.md). Build compiles the app's lib crate as a
//! wasm32 cdylib and assembles a self-contained `dist/`: host page + shim + stylesheet
//! (embedded from `resources/web/` at CLI compile time), the wasm module, bundled
//! images, and fonts with a `fonts.json` manifest the shim pre-loads. Launch serves `dist/`
//! over loopback (browsers won't instantiate wasm from `file:`) and opens the default browser.

use std::fmt::Write as _;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::cli::Profile;
use crate::meta::Project;
use crate::ops::{BuildOutcome, LaunchSpec, apply_app_identity, feature_selection, status};
use crate::targets::Target;

// The host page trio, embedded so an installed CLI needs no source checkout. They live inside
// this crate (not next to `crates/day-toolkit-dom`, whose `extern "C"` block shim.js implements)
// because `include_str!` may not reach outside the package: `cargo package` copies only this
// directory, so a path into the workspace vanishes on crates.io and `cargo install day-cli`
// fails to compile, which is exactly what shipped in 0.0.15. Editing shim.js means rebuilding
// the CLI, and `day-toolkit-dom`'s crate docs point here.
const HOST_INDEX: &str = include_str!("../resources/web/index.html");
const HOST_SHIM: &str = include_str!("../resources/web/shim.js");
const HOST_CSS: &str = include_str!("../resources/web/day.css");
// The DAY_WEB_DRIVER page-driver (`day web driver`, docs/web.md): the Playwright browser
// day-cli spawns for scripted web runs. Embedded like the shim, so the driver protocol
// (screenshot + quit on the control port) always matches the CLI that speaks it. CI installs
// playwright, asks `day web driver` for this script's path, and sets DAY_WEB_DRIVER to it.
const WEB_DRIVER: &str = include_str!("../resources/web/webdom-driver.mjs");

/// Write the bundled `DAY_WEB_DRIVER` script to a version-stamped temp location and return its
/// path (`day web driver`). Idempotent: same version, same path, rewritten only on drift.
pub fn materialize_driver() -> Result<std::path::PathBuf, String> {
    let dir = std::env::temp_dir().join(format!("day-webdriver-{}", env!("CARGO_PKG_VERSION")));
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let path = dir.join("webdom-driver.mjs");
    let fresh = std::fs::read_to_string(&path).is_ok_and(|s| s == WEB_DRIVER);
    if !fresh {
        std::fs::write(&path, WEB_DRIVER).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    Ok(path)
}

pub fn build_web(
    project: &Project,
    target: &'static Target,
    profile: Profile,
    start: std::time::Instant,
) -> Result<BuildOutcome, String> {
    let name = &project.manifest.app.name;
    let features = feature_selection(project, target.toolkit);
    let cargo_dir = crate::ops::cargo_dir(project, target, profile);
    crate::ops::ensure_rust_targets(&["wasm32-unknown-unknown"])?;

    let mut cmd = Command::new("cargo");
    crate::patch::configure_cargo(&mut cmd, &project.root)?;
    cmd.current_dir(&project.root)
        .env("CARGO_TARGET_DIR", &cargo_dir)
        // The app's lib as a cdylib (the same shape as Android/HarmonyOS): `day_start_web!` exports
        // `day_dom_main`, which the host page calls after instantiation.
        .args(["rustc", "-p", name, "--lib", "--no-default-features"])
        .args(["--features", &features])
        .args(["--target", "wasm32-unknown-unknown"]);
    apply_app_identity(&mut cmd, project, target.name);
    crate::bridge::apply_staged(&mut cmd, project, "web-dom");
    if profile == Profile::Release {
        cmd.arg("--release");
    }
    cmd.args(["--crate-type", "cdylib"]);
    // An app with day-persistence compiles the bundled SQLite through cc-rs, whose default `clang`
    // cannot emit wasm on a Mac (Apple's has no wasm32 backend). Resolve a capable compiler
    // the same way doctor reports it and export it; a set CC variable is cc-rs's to honor,
    // and a Missing resolution is not an error here: a UI-only app compiles no C at all.
    if let day_toolchain::WasmCc::Fallback(cc) = day_toolchain::wasm_cc() {
        status("Using", &format!("{} (wasm32 C compiler)", cc.display()));
        cmd.env("CC_wasm32_unknown_unknown", &cc);
    }
    // Route entropy to day-toolkit-dom's getrandom bridge (docs/web.md): the raw-wasm pipeline has no
    // wasm-bindgen runtime, so getrandom v0.3's own `wasm_js` backend cannot work here; the
    // `custom` backend cfg points it at `__getrandom_v03_custom`, which day-toolkit-dom answers from
    // the shim's `crypto.getRandomValues`. Appended to an inherited RUSTFLAGS (CI sets one);
    // inert for app graphs that never pull getrandom.
    let mut rustflags = std::env::var("RUSTFLAGS").unwrap_or_default();
    if !rustflags.is_empty() {
        rustflags.push(' ');
    }
    rustflags.push_str("--cfg getrandom_backend=\"custom\"");
    cmd.env("RUSTFLAGS", rustflags);
    if profile == Profile::Release {
        // Debug symbols are most of a release wasm's bytes and no browser tool reads them
        // from a stripped build; keep the shipped module small. Debug info goes here; the
        // symbols go below once the build knows whether wasm-bindgen runs, because that strip
        // also takes the `target_features` section wasm-bindgen reads.
        cmd.args(["--", "-Cstrip=debuginfo"]);
    } else {
        // Debug keeps the `name` section (browser backtraces read it) but drops DWARF, which
        // no browser reads and which multiplies the module several times over; the page and
        // day-sqlite-worker's day-sql worker each decode this module, so its size is boot
        // time twice.
        //
        // Known limit: a debug persistence app can die opening its store on WebKit only, with
        // "RangeError: Maximum call stack size exceeded" from the day-sql worker. Unoptimized
        // SQLite open recurses deeper than WebKit's machine stack allows for wasm frames (a
        // VM budget `-zstack-size` cannot raise; Chromium copes, release fits everywhere).
        // Scripted WebKit runs should build `--profile release`, as CI does.
        cmd.args(["--", "-Cstrip=debuginfo"]);
    }
    crate::web_tests::configure(&mut cmd, &project.root)?;
    // Assemble dist/. The wasm artifact is named after the lib target: `dayapp.wasm` for a
    // scaffolded app, whose `[lib] name` is pinned to that constant (DESIGN.md §17.5). Deriving
    // it from the package name is what broke this build when the pin landed.
    let wasm = cargo_dir
        .join("wasm32-unknown-unknown")
        .join(profile.as_str())
        .join(format!("{}.wasm", project.lib_name()));
    let dist = cargo_dir.join("dist");
    std::fs::create_dir_all(&dist).map_err(|e| format!("dist dir: {e}"))?;
    if dist.join("assets").exists() {
        std::fs::remove_dir_all(dist.join("assets")).map_err(|e| format!("assets: {e}"))?;
    }
    std::fs::write(dist.join("shim.js"), HOST_SHIM).map_err(|e| format!("shim: {e}"))?;
    // Web modules (docs/web.md): the ES modules the shim imports and merges into the wasm imports
    // before instantiation. daybridge generates one per bridged crate (docs/bridge.md); a crate
    // with a hand-written browser half declares its own in `[package.metadata.day.web]`.
    let mut modules =
        crate::bridge::write_js(&dist, &crate::bridge::stage(project, "web", &["dom"]))?;
    let (crate_modules, bindgen) = stage_web_modules(project, &dist)?;
    modules.extend(crate_modules);
    // A crate that needs wasm-bindgen (docs/extending.md "wasm-bindgen") gets the matching CLI now,
    // before the long compile, so a missing tool fails fast.
    let bindgen = match bindgen {
        Some(b) => Some((wasm_bindgen_tool(&b)?, b)),
        None => None,
    };
    // The later `-C` wins. With wasm-bindgen, its `--remove-name-section` drops the symbols.
    if profile == Profile::Release && bindgen.is_none() {
        cmd.arg("-Cstrip=symbols");
    }
    let mut css = HOST_CSS.to_string();
    if let Some(tint) = project.manifest.resolve(target.name).tint {
        css.push_str(&tint_css(tint));
    }
    std::fs::write(dist.join("day.css"), css).map_err(|e| format!("css: {e}"))?;

    // Vector glyphs (docs/vectors.md): the SVG is what day-toolkit-dom asks for and what the browser
    // renders at display size, so only the raster fallbacks land beside the images: art the
    // vector pipeline could not express. Every browser that can run a wasm app renders SVG, so
    // a second PNG copy of a convertible glyph is weight that would also hide a broken vector
    // path behind art that still looks right. The page learns which names are vectors via
    // `window.__DAY_VECTORS` (injected into index.html below), read back through the shim's
    // `vector:` env keys.
    let mut vector_names: Vec<String> = Vec::new();
    let vectors_cache = crate::resources::vector_fallback_dir(project, target.toolkit);
    if vectors_cache.is_dir() {
        let images = dist.join("assets/images");
        std::fs::create_dir_all(&images).map_err(|e| format!("images dir: {e}"))?;
        for entry in std::fs::read_dir(&vectors_cache)
            .map_err(|e| e.to_string())?
            .flatten()
        {
            let p = entry.path();
            if p.extension().and_then(|x| x.to_str()) == Some("png")
                && let Some(name) = p.file_name()
            {
                std::fs::copy(&p, images.join(name)).map_err(|e| format!("vector copy: {e}"))?;
            }
        }
    }
    let svg_cache = crate::resources::vector_svg_dir(project);
    if svg_cache.is_dir() {
        let images = dist.join("assets/images");
        std::fs::create_dir_all(&images).map_err(|e| format!("images dir: {e}"))?;
        for entry in std::fs::read_dir(&svg_cache)
            .map_err(|e| e.to_string())?
            .flatten()
        {
            let p = entry.path();
            if p.extension().and_then(|x| x.to_str()) == Some("svg")
                && let (Some(name), Some(stem)) =
                    (p.file_name(), p.file_stem().and_then(|s| s.to_str()))
            {
                std::fs::copy(&p, images.join(name)).map_err(|e| format!("vector copy: {e}"))?;
                vector_names.push(stem.to_string());
            }
        }
        vector_names.sort();
    }
    // Resource names are `[a-z0-9_]` (day-build enforces this), so plain quoting is JS-safe.
    let vectors_json = vector_names
        .iter()
        .map(|n| format!("\"{n}\""))
        .collect::<Vec<_>>()
        .join(",");
    let modules_json = modules
        .iter()
        .map(|m| format!("\"{m}\""))
        .collect::<Vec<_>>()
        .join(",");
    // The home-screen set (docs/web.md "Home screen and offline"): the icons the manifest
    // names, the manifest itself, and the head tags that point at both.
    let home = home_screen(project);
    let icons = stage_home_icons(project, &dist)?;
    std::fs::write(
        dist.join("manifest.webmanifest"),
        serde_json::to_string_pretty(&crate::shortcuts::web_manifest(
            crate::url_handlers::web(
                crate::documents::web_manifest(
                    serde_json::from_str(&manifest_json(&home, &icons))
                        .map_err(|e| e.to_string())?,
                    &project.manifest.file_types,
                ),
                &project.manifest.url_schemes,
            ),
            &crate::shortcuts::resolved(project)?,
        ))
        .map_err(|e| e.to_string())?,
    )
    .map_err(|e| format!("manifest: {e}"))?;
    let before_start = if project.manifest.web.cross_origin_isolation {
        "import { prepareIsolation } from './isolation.js';\n    if (await prepareIsolation()) "
    } else {
        ""
    };
    std::fs::write(
        dist.join("index.html"),
        HOST_INDEX
            .replace("/*day:startup*/", before_start)
            .replacen(
                "lang=\"en\"",
                &format!("lang=\"{}\"", attr_escape(&home.lang)),
                1,
            )
            .replace("<!--day:head-->", &head_tags(&home, &icons))
            .replace("[/*day:vectors*/]", &format!("[{vectors_json}]"))
            .replace("[/*day:modules*/]", &format!("[{modules_json}]")),
    )
    .map_err(|e| format!("index: {e}"))?;
    let isolation = dist.join("isolation.js");
    if project.manifest.web.cross_origin_isolation {
        std::fs::write(&isolation, include_str!("../resources/web/isolation.js"))
            .map_err(|e| format!("isolation.js: {e}"))?;
    } else if isolation.exists() {
        std::fs::remove_file(&isolation).map_err(|e| format!("isolation.js: {e}"))?;
    }
    // Bundled images, flat under assets/images/, the paths day-toolkit-dom writes into `src` attrs.
    let images_src = project.resource_root().join("images");
    if images_src.is_dir() {
        let images = dist.join("assets/images");
        std::fs::create_dir_all(&images).map_err(|e| format!("images dir: {e}"))?;
        for f in std::fs::read_dir(&images_src)
            .map_err(|e| format!("images: {e}"))?
            .flatten()
        {
            if f.path().is_file() {
                std::fs::copy(f.path(), images.join(f.file_name()))
                    .map_err(|e| format!("{}: {e}", f.path().display()))?;
            }
        }
    }

    // Bundled data assets, the whole tree (§18.5), under assets/data/: same-origin URLs for
    // anything that browses them (the inline web view's `assets/data/<site>/…` base above all).
    let data_src = project.resource_root().join("assets");
    if data_src.is_dir() {
        crate::pack::copy_tree(&data_src, &dist.join("assets/data"))?;
    }
    // And the assets pieces ship, under `<crate-name>/` (docs/extending.md): the same names the
    // native stores resolve, so a piece addresses its files identically on every target.
    crate::resources::stage_piece_assets(project, "dom", &dist.join("assets/data"))?;

    // Bundled fonts + the fonts.json manifest (family name from the font's own name table, the
    // same resolution day-build codegen uses); the shim registers each FontFace before the
    // first layout so custom families measure correctly.
    let fonts = crate::resources::scan_fonts(project)?;
    if !fonts.is_empty() {
        let dir = dist.join("assets/fonts");
        std::fs::create_dir_all(&dir).map_err(|e| format!("fonts dir: {e}"))?;
        let mut manifest = String::from("[");
        for (i, f) in fonts.iter().enumerate() {
            let staged = f.staged_name();
            std::fs::copy(&f.path, dir.join(&staged))
                .map_err(|e| format!("{}: {e}", f.path.display()))?;
            if i > 0 {
                manifest.push(',');
            }
            let _ = write!(
                manifest,
                "{{\"family\":\"{}\",\"url\":\"assets/fonts/{staged}\"}}",
                f.family.replace('"', "\\\"")
            );
        }
        manifest.push(']');
        std::fs::write(dir.join("fonts.json"), manifest).map_err(|e| format!("fonts.json: {e}"))?;
    }

    // day-build embeds the final, platform-prepared assets in the application's Wasm.
    cmd.env("DAY_WEB_RESOURCE_DIR", dist.join("assets"));
    cmd.env("DAY_WEB_APP_PACKAGE", name);
    status("Building", &format!("{} ({profile})", target.name));
    let out = cmd.status().map_err(|e| format!("cargo: {e}"))?;
    if !out.success() {
        return Err(format!(
            "cargo build failed for {} — see the cargo output above; `day doctor --toolkit dom` \
             checks the toolchain (the wasm32-unknown-unknown rustup target; with \
             day-persistence, a wasm-capable clang)",
            target.name
        ));
    }

    let bindgen_js = dist.join(BINDGEN_JS);
    if let Some((tool, b)) = &bindgen {
        status(
            "Binding",
            &format!(
                "wasm-bindgen {} (for {})",
                b.version,
                b.requested_by.join(", ")
            ),
        );
        run_wasm_bindgen(
            tool,
            &wasm,
            &cargo_dir.join("wasm-bindgen"),
            &dist,
            profile == Profile::Release,
        )?;
    } else {
        std::fs::copy(&wasm, dist.join("app.wasm"))
            .map_err(|e| format!("{}: {e}", wasm.display()))?;
        if bindgen_js.exists() {
            std::fs::remove_file(&bindgen_js).map_err(|e| format!("{BINDGEN_JS}: {e}"))?;
        }
    }

    // Bind browser-document URLs to the module that owns their bytes, including across tabs.
    let module_bytes = std::fs::read(dist.join("app.wasm")).map_err(|e| e.to_string())?;
    let bundle = day_process::sha256::Sha256::digest(&module_bytes)
        .iter()
        .fold(String::new(), |mut out, byte| {
            let _ = write!(out, "{byte:02x}");
            out
        });
    let index = std::fs::read_to_string(dist.join("index.html")).map_err(|e| e.to_string())?;
    let bindgen_url = if bindgen.is_some() {
        format!("\"./{BINDGEN_JS}\"")
    } else {
        "null".to_string()
    };
    std::fs::write(
        dist.join("index.html"),
        index
            .replace("/*day:bundle*/ \"\"", &format!("{bundle:?}"))
            .replace("/*day:bindgen*/ null", &bindgen_url),
    )
    .map_err(|e| e.to_string())?;

    // Last, once every file is in place: the service worker's precache list is the dist's
    // file list, and its cache version is a digest of their bytes, so a rebuild with any
    // change installs a fresh cache and drops the old one.
    let files = dist_files(&dist)?;
    std::fs::write(
        dist.join("sw.js"),
        service_worker(&files, project.manifest.web.cross_origin_isolation),
    )
    .map_err(|e| format!("sw.js: {e}"))?;

    Ok(BuildOutcome {
        target: target.name,
        artifact: dist,
        seconds: start.elapsed().as_secs_f64(),
    })
}

// ---------------------------------------------------------------------------
// Home screen and offline (docs/web.md): the web app manifest, the icon set, the head tags,
// and the service worker, what makes "Add to Home Screen" install a real app: its own name
// and icon, no browser chrome, and a launch that works with the network away.
// ---------------------------------------------------------------------------

/// The texts and colors the manifest and the head carry. Assembled from the store listing
/// (the same name and short description the stores show), `[app]`, and `[web]`.
#[derive(Debug, Clone, PartialEq)]
pub struct HomeScreen {
    pub name: String,
    pub short_name: String,
    pub description: Option<String>,
    pub lang: String,
    pub theme_color: String,
    pub theme_color_dark: String,
    pub background_color: String,
    pub display: crate::meta::WebDisplay,
}

/// The icon sizes the dist ships under `icons/icon-<px>.png`, from the png family `day icon build`
/// renders: 64 for the tab favicon, 192 and 512 for the manifest (the sizes Chrome requires
/// for an install), 192 doubling as the apple-touch-icon (iOS scales it).
const HOME_ICON_SIZES: [u32; 3] = [64, 192, 512];

/// The default light and dark chrome colors, where `[web]` names none.
const DEFAULT_THEME_LIGHT: &str = "#ffffff";
const DEFAULT_THEME_DARK: &str = "#000000";

/// Read the home-screen texts and colors for `project`.
pub fn home_screen(project: &Project) -> HomeScreen {
    let app = &project.manifest.app;
    let web = &project.manifest.web;
    let lang = crate::store::default_locale(&crate::store::app_locales(project))
        .unwrap_or_else(|| "en".to_string());
    let listing = match crate::store::read(project) {
        Ok(l) => l,
        Err(e) => {
            status(
                "Warning",
                &format!("store listing not read ({e}); the web manifest takes [app] title"),
            );
            crate::store::Listing::default()
        }
    };
    // The web target's own text in the default locale, resolved the way a store's is.
    let fields = listing.app.metadata("web-dom", "", &lang);
    let field = |f: crate::store::Field| -> Option<String> {
        fields
            .get(&f)
            .map(|t| t.value.trim().to_string())
            .filter(|t| !t.is_empty())
    };
    let name = field(crate::store::Field::Name)
        .or_else(|| app.title.clone())
        .unwrap_or_else(|| app.name.clone());
    let short_name = web
        .short_name
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| short_name_of(&name));
    let description =
        field(crate::store::Field::Short).or_else(|| field(crate::store::Field::Subtitle));
    let color = |v: &Option<String>, default: &str| -> String {
        match v.as_deref().map(str::trim) {
            Some(c) if is_hex_color(c) => c.to_ascii_lowercase(),
            Some(c) => {
                status(
                    "Warning",
                    &format!("[web] color {c:?} is not #rrggbb; using {default}"),
                );
                default.to_string()
            }
            None => default.to_string(),
        }
    };
    let theme_color = color(&web.theme_color, DEFAULT_THEME_LIGHT);
    let theme_color_dark = color(&web.theme_color_dark, DEFAULT_THEME_DARK);
    let background_color = color(&web.background_color, &theme_color);
    HomeScreen {
        name,
        short_name,
        description,
        lang,
        theme_color,
        theme_color_dark,
        background_color,
        display: web.display,
    }
}

/// A `#rrggbb` color.
fn is_hex_color(s: &str) -> bool {
    s.len() == 7 && s.starts_with('#') && s[1..].chars().all(|c| c.is_ascii_hexdigit())
}

/// The name under a home-screen icon: the whole name when it fits twelve characters (the
/// width launchers show before clipping), else its leading words that do, else its first
/// twelve characters.
pub fn short_name_of(name: &str) -> String {
    const MAX: usize = 12;
    let name = name.trim();
    if name.chars().count() <= MAX {
        return name.to_string();
    }
    let mut out = String::new();
    for word in name.split_whitespace() {
        let next = if out.is_empty() {
            word.to_string()
        } else {
            format!("{out} {word}")
        };
        if next.chars().count() > MAX {
            break;
        }
        out = next;
    }
    if out.is_empty() {
        out = name.chars().take(MAX).collect();
    }
    out
}

/// Copy the manifest's icon sizes from the rendered png family into `dist/icons/`, rendering
/// the family first when a size is missing (an older lock predates 192). Returns the sizes
/// staged; a project without an icon master stages none and the manifest lists none.
fn stage_home_icons(project: &Project, dist: &Path) -> Result<Vec<u32>, String> {
    let png = |px: u32| {
        project
            .root
            .join(crate::icon::HOST_DIR)
            .join("png")
            .join(format!("day-icon-{px}.png"))
    };
    if HOME_ICON_SIZES.iter().any(|&px| !png(px).is_file()) {
        let opts = crate::icon::IconOptions {
            master: None,
            check: false,
            platforms: vec!["web-dom".to_string()],
        };
        // No master is the one legitimate miss (ensure() said so once already); anything
        // else is a real error.
        match crate::icon::run(project, &opts) {
            Ok(_) => {}
            Err(crate::icon::IconError::Other(e)) if e.contains("master") => {}
            Err(crate::icon::IconError::Other(e)) => return Err(format!("icons: {e}")),
            Err(crate::icon::IconError::Drift(lines)) => {
                return Err(format!("icons: {}", lines.join("; ")));
            }
        }
    }
    let mut staged = Vec::new();
    let dir = dist.join("icons");
    for px in HOME_ICON_SIZES {
        let src = png(px);
        if !src.is_file() {
            continue;
        }
        std::fs::create_dir_all(&dir).map_err(|e| format!("icons dir: {e}"))?;
        std::fs::copy(&src, dir.join(format!("icon-{px}.png")))
            .map_err(|e| format!("{}: {e}", src.display()))?;
        staged.push(px);
    }
    Ok(staged)
}

/// The web app manifest (W3C Web Application Manifest) for the dist. Every URL is relative
/// to the manifest's own location, so the same file serves from a Pages root, a project
/// subpath, or a site's `webapp/` directory; `id` is left to its default (the resolved
/// `start_url`), which is what a hosting site's own manifest points back at.
pub fn manifest_json(home: &HomeScreen, icons: &[u32]) -> String {
    let mut icon_list: Vec<serde_json::Value> = icons
        .iter()
        .map(|px| {
            serde_json::json!({
                "src": format!("icons/icon-{px}.png"),
                "sizes": format!("{px}x{px}"),
                "type": "image/png",
                "purpose": "any",
            })
        })
        .collect();
    // The master's background layer fills the whole square (docs/icons.md), so the same
    // render is a valid maskable icon: launchers may crop it to any shape.
    if icons.contains(&512) {
        icon_list.push(serde_json::json!({
            "src": "icons/icon-512.png",
            "sizes": "512x512",
            "type": "image/png",
            "purpose": "maskable",
        }));
    }
    let mut m = serde_json::Map::new();
    m.insert("name".into(), home.name.clone().into());
    m.insert("short_name".into(), home.short_name.clone().into());
    if let Some(d) = &home.description {
        m.insert("description".into(), d.clone().into());
    }
    m.insert("lang".into(), home.lang.clone().into());
    m.insert("dir".into(), "auto".into());
    m.insert("start_url".into(), "./".into());
    m.insert("scope".into(), "./".into());
    m.insert("display".into(), home.display.as_str().into());
    // Lets an installed desktop Chromium app trade its title bar for the window-controls
    // overlay, which `WindowChrome::Overlay` draws under (docs/window-chrome.md). The window
    // still opens with its title bar; the overlay comes only when the user picks it from the
    // bar's toggle. Standalone only: `display_override` outranks `display`, so it would turn a
    // minimal-ui, browser or fullscreen app into an overlay app.
    if home.display == crate::meta::WebDisplay::Standalone {
        m.insert(
            "display_override".into(),
            serde_json::json!(["window-controls-overlay"]),
        );
    }
    m.insert(
        "background_color".into(),
        home.background_color.clone().into(),
    );
    m.insert("theme_color".into(), home.theme_color.clone().into());
    m.insert("icons".into(), serde_json::Value::Array(icon_list));
    let mut out = serde_json::to_string_pretty(&serde_json::Value::Object(m))
        .unwrap_or_else(|_| "{}".to_string());
    out.push('\n');
    out
}

/// The `<head>` lines that make the page installable and name it: the title, the manifest
/// link, the theme colors (one per appearance), the icons, and the iOS home-screen metas that
/// predate the manifest and are still what Safari reads for the status bar and the title.
pub fn head_tags(home: &HomeScreen, icons: &[u32]) -> String {
    let mut h = String::new();
    let line = |h: &mut String, l: &str| {
        h.push_str(l);
        h.push('\n');
        h.push_str("  ");
    };
    line(
        &mut h,
        &format!("<title>{}</title>", text_escape(&home.name)),
    );
    if let Some(d) = &home.description {
        line(
            &mut h,
            &format!("<meta name=\"description\" content=\"{}\">", attr_escape(d)),
        );
    }
    line(
        &mut h,
        &format!(
            "<meta name=\"application-name\" content=\"{}\">",
            attr_escape(&home.short_name)
        ),
    );
    line(
        &mut h,
        "<link rel=\"manifest\" href=\"manifest.webmanifest\">",
    );
    line(
        &mut h,
        &format!(
            "<meta name=\"theme-color\" media=\"(prefers-color-scheme: light)\" content=\"{}\">",
            home.theme_color
        ),
    );
    line(
        &mut h,
        &format!(
            "<meta name=\"theme-color\" media=\"(prefers-color-scheme: dark)\" content=\"{}\">",
            home.theme_color_dark
        ),
    );
    if icons.contains(&64) {
        line(
            &mut h,
            "<link rel=\"icon\" type=\"image/png\" sizes=\"64x64\" href=\"icons/icon-64.png\">",
        );
    }
    if icons.contains(&192) {
        line(
            &mut h,
            "<link rel=\"apple-touch-icon\" href=\"icons/icon-192.png\">",
        );
    }
    line(
        &mut h,
        "<meta name=\"mobile-web-app-capable\" content=\"yes\">",
    );
    line(
        &mut h,
        "<meta name=\"apple-mobile-web-app-capable\" content=\"yes\">",
    );
    line(
        &mut h,
        "<meta name=\"apple-mobile-web-app-status-bar-style\" content=\"default\">",
    );
    line(
        &mut h,
        &format!(
            "<meta name=\"apple-mobile-web-app-title\" content=\"{}\">",
            attr_escape(&home.short_name)
        ),
    );
    h.trim_end().to_string()
}

fn text_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn attr_escape(s: &str) -> String {
    text_escape(s).replace('"', "&quot;")
}

/// Stage every crate's `[package.metadata.day.web]` files under `dist/modules/<crate>/`, flat,
/// and return the module URLs for the shim to import (docs/web.md "Web modules"). One
/// directory per crate is what lets a module name a sibling relative to itself, and keeps two
/// crates' files apart. A crate that stops contributing loses its directory on the next build.
/// Stage the crates' browser halves under `dist/modules/`, returning the module URLs the page
/// imports and the wasm-bindgen run the build needs, if any crate asks for one.
fn stage_web_modules(
    project: &Project,
    dist: &Path,
) -> Result<(Vec<String>, Option<crate::pieces::WasmBindgen>), String> {
    let root = dist.join("modules");
    // The SQL worker used to be a host file at the dist root; day-sqlite-worker ships it now.
    let _ = std::fs::remove_file(dist.join("day-sql-worker.js"));
    let plan = crate::pieces::contributed_web(project)?;
    let contributions = plan.crates;
    if contributions.is_empty() {
        let _ = std::fs::remove_dir_all(&root);
        return Ok((Vec::new(), plan.wasm_bindgen));
    }
    let mut expected = std::collections::HashSet::new();
    let mut urls = Vec::new();
    for c in &contributions {
        let dir = root.join(&c.krate);
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        for (src, is_module) in c
            .modules
            .iter()
            .map(|m| (m, true))
            .chain(c.files.iter().map(|f| (f, false)))
        {
            // `contributed_web` only returns paths that are files, so each has a name.
            let name = src.file_name().unwrap_or_default();
            let dest = dir.join(name);
            crate::pieces::copy_if_changed(src, &dest)?;
            if is_module {
                urls.push(format!("./modules/{}/{}", c.krate, name.to_string_lossy()));
            }
            expected.insert(dest);
        }
    }
    crate::pieces::prune_except(&root, &expected);
    Ok((urls, plan.wasm_bindgen))
}

// ---------------------------------------------------------------------------
// wasm-bindgen (docs/extending.md "wasm-bindgen"): for an app with a crate that reaches the browser
// through wasm-bindgen, such as wgpu's WebGPU backend. The CLI binds the app's module, and the
// shim loads the generated JavaScript beside its own imports, so Day's `env` imports and
// wasm-bindgen's coexist in one module.
// ---------------------------------------------------------------------------

/// The generated JavaScript's name in `dist/`.
const BINDGEN_JS: &str = "bindgen.js";

/// The `wasm-bindgen` CLI for `b.version`: one on `PATH` of exactly that version, else Day's
/// cached copy, installed there with `cargo install` the first time a version is needed. The
/// CLI and the crate must match exactly; they agree on a private format.
fn wasm_bindgen_tool(b: &crate::pieces::WasmBindgen) -> Result<PathBuf, String> {
    let wanted = format!("wasm-bindgen {}", b.version);
    let version_of = |tool: &Path| {
        Command::new(tool)
            .arg("--version")
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
    };
    if version_of(Path::new("wasm-bindgen")).as_deref() == Some(wanted.as_str()) {
        return Ok(PathBuf::from("wasm-bindgen"));
    }
    let root = crate::git::cache_dir()?
        .join("tools")
        .join(format!("wasm-bindgen-{}", b.version));
    let tool = root
        .join("bin")
        .join(format!("wasm-bindgen{}", std::env::consts::EXE_SUFFIX));
    if version_of(&tool).as_deref() == Some(wanted.as_str()) {
        return Ok(tool);
    }
    status(
        "Installing",
        &format!(
            "wasm-bindgen-cli {} into {} (once per version; {} needs it)",
            b.version,
            root.display(),
            b.requested_by.join(", ")
        ),
    );
    let ok = Command::new("cargo")
        .args(["install", "wasm-bindgen-cli", "--locked", "--version"])
        .arg(format!("={}", b.version))
        .arg("--root")
        .arg(&root)
        .status()
        .map_err(|e| format!("cargo install wasm-bindgen-cli: {e}"))?
        .success();
    if !ok || version_of(&tool).as_deref() != Some(wanted.as_str()) {
        return Err(format!(
            "could not install wasm-bindgen-cli {}, which {} needs; install it yourself with \
             `cargo install wasm-bindgen-cli --locked --version ={}` so that `wasm-bindgen` on \
             PATH reports that version",
            b.version,
            b.requested_by.join(", "),
            b.version
        ));
    }
    Ok(tool)
}

/// Bind `wasm` into `dist/app.wasm` and `dist/bindgen.js`, through `work` for wasm-bindgen's
/// own output. A release build loses the name section, as the build without wasm-bindgen does.
fn run_wasm_bindgen(
    tool: &Path,
    wasm: &Path,
    work: &Path,
    dist: &Path,
    release: bool,
) -> Result<(), String> {
    if work.exists() {
        std::fs::remove_dir_all(work).map_err(|e| format!("{}: {e}", work.display()))?;
    }
    let mut cmd = Command::new(tool);
    cmd.arg(wasm).arg("--out-dir").arg(work).args([
        "--target",
        "web",
        "--no-typescript",
        "--out-name",
        "app",
    ]);
    if release {
        cmd.arg("--remove-name-section");
    }
    let ok = cmd
        .status()
        .map_err(|e| format!("{}: {e}", tool.display()))?
        .success();
    if !ok {
        return Err("wasm-bindgen failed — see its output above".to_string());
    }
    let js = std::fs::read_to_string(work.join("app.js")).map_err(|e| format!("app.js: {e}"))?;
    std::fs::write(dist.join(BINDGEN_JS), adapt_bindgen_js(&js)?)
        .map_err(|e| format!("{BINDGEN_JS}: {e}"))?;
    std::fs::copy(work.join("app_bg.wasm"), dist.join("app.wasm"))
        .map_err(|e| format!("app_bg.wasm: {e}"))?;
    Ok(())
}

/// Shape wasm-bindgen's `--target web` JavaScript for the shim, which instantiates the module
/// itself. The generated file imports the module's `env` imports as an ES module named `env`,
/// which no browser can resolve; the shim supplies `env`, so those imports and the entries that
/// name them go. The shim also needs the two functions the generated loader uses internally:
/// the import object, and the step that binds the instance and runs wasm-bindgen's start.
fn adapt_bindgen_js(js: &str) -> Result<String, String> {
    let mut out = String::with_capacity(js.len());
    for line in js.split_inclusive('\n') {
        let t = line.trim();
        let env_import = t.starts_with("import * as ")
            && (t.ends_with("from \"env\"") || t.ends_with("from \"env\";"));
        let env_entry = t.starts_with("\"env\": import") && t.ends_with(',');
        if !env_import && !env_entry {
            out.push_str(line);
        }
    }
    for needed in [
        "function __wbg_get_imports(",
        "function __wbg_finalize_init(",
    ] {
        if !out.contains(needed) {
            return Err(format!(
                "this wasm-bindgen's JavaScript has no `{needed}…)`; the web build knows the \
                 loader of wasm-bindgen 0.2.130 and its neighbors"
            ));
        }
    }
    if out.contains("from \"env\"") || out.contains("from 'env'") {
        return Err(
            "wasm-bindgen's JavaScript still imports `env` in a form the web build does \
                    not recognize"
                .to_string(),
        );
    }
    out.push_str("\n// Added by day build: the shim instantiates the module itself.\n");
    out.push_str("export { __wbg_get_imports, __wbg_finalize_init };\n");
    Ok(out)
}

/// Every file under `dist` as `(relative path with '/' separators, bytes)`, sorted by path:
/// the service worker's precache list and the input to its cache version. `sw.js` itself is
/// left out: a worker never caches its own script.
fn dist_files(dist: &Path) -> Result<Vec<(String, Vec<u8>)>, String> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<(String, Vec<u8>)>) -> Result<(), String> {
        for entry in std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))? {
            let entry = entry.map_err(|e| e.to_string())?;
            let path = entry.path();
            if path.is_dir() {
                walk(root, &path, out)?;
                continue;
            }
            let rel = path
                .strip_prefix(root)
                .map_err(|e| e.to_string())?
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/");
            if rel == "sw.js" {
                continue;
            }
            let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            out.push((rel, bytes));
        }
        Ok(())
    }
    let mut out = Vec::new();
    walk(dist, dist, &mut out)?;
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(out)
}

/// The service worker for a dist: a cache named by a digest of every file, filled with its
/// shell files at install, and served network-first: the network's answer when there is one,
/// the installed snapshot's when there is not, `index.html` for any
/// navigation neither can answer. Same-origin GETs inside the worker's scope only; the
/// dayscript socket and every other origin pass through untouched. A rebuild changes the
/// digest, so the next visit installs a fresh cache and the activation drops the old one.
fn service_worker(files: &[(String, Vec<u8>)], isolate: bool) -> String {
    let mut hasher = day_process::sha256::Sha256::new();
    for (rel, bytes) in files {
        hasher.update(rel.as_bytes());
        hasher.update([0u8]);
        hasher.update(bytes);
        hasher.update([0u8]);
    }
    let digest = hasher.finalize();
    let version: String = digest.iter().take(8).fold(String::new(), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    });
    let list = files
        .iter()
        // Resource bytes already live in app.wasm. Browser sites populate their own cache
        // directly from those bytes; never download a second copy during worker installation.
        .filter(|(rel, _)| !rel.starts_with("assets/"))
        .map(|(rel, _)| serde_json::Value::String(rel.clone()))
        .collect::<Vec<_>>();
    let precache =
        serde_json::to_string(&serde_json::Value::Array(list)).unwrap_or_else(|_| "[]".into());
    include_str!("../resources/web/service-worker.js")
        .replace(
            "/*day:isolation*/ false",
            if isolate { "true" } else { "false" },
        )
        .replace("/*day:cache*/ \"\"", &format!("\"day-{version}\""))
        .replace("/*day:precache*/ []", &precache)
}

/// Percent-encode a query key/value: keep unreserved characters (RFC 3986), escape the rest.
/// `URLSearchParams` on the page decodes them back.
fn query_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            _ => {
                let _ = write!(out, "%{b:02X}");
            }
        }
    }
    out
}

/// Serve the assembled `dist/` on a loopback port and open a browser at it. The returned
/// handle runs the accept loop; `day launch` stays in the foreground (Ctrl-C stops the
/// server). `--locale` and a `DAY_THEME` env ride as query parameters (`?locale=`,
/// `?theme=`), and every other `--env` pair as `?<key>=<value>` for `day::env` to read back;
/// the session's dayscript invitation rides as `?dayscript=<token>`, and the
/// server bridges the page's `/dayscript` WebSocket to the plain TCP protocol the runner
/// speaks on `DAYSCRIPT_PORT`, so `--script` and `day drive` work unchanged (docs/web.md).
pub fn launch_web(
    project: &Project,
    outcome: &BuildOutcome,
    spec: &LaunchSpec,
) -> Result<std::thread::JoinHandle<i32>, String> {
    let dist = outcome.artifact.clone();
    let listener = TcpListener::bind(("127.0.0.1", 0)).map_err(|e| format!("bind: {e}"))?;
    let port = listener
        .local_addr()
        .map_err(|e| format!("addr: {e}"))?
        .port();
    let env_of = |key: &str| {
        spec.envs
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.clone())
    };
    let mut params: Vec<String> = Vec::new();
    if let Some(locale) = &spec.locale {
        params.push(format!("locale={locale}"));
    }
    if let Some(theme) = env_of("DAY_THEME") {
        params.push(format!("theme={theme}"));
    }
    if let Some(token) = env_of("DAYSCRIPT_TOKEN") {
        params.push(format!("dayscript={token}"));
    }
    // Every other `--env` pair travels as its own query parameter: a browser sandbox has no
    // process environment, so the page URL is the delivery channel and `day::env` reads it
    // back through the shim's `day_dom_env` (docs/web.md). DAYSCRIPT_PORT stays host-side,
    // and DAYSCRIPT_TOKEN/DAY_THEME already travel under their reserved names above.
    for (k, v) in &spec.envs {
        // The capture size is the driver's business (its viewport), not the page's.
        if k == "DAYSCRIPT_PORT"
            || k == "DAYSCRIPT_TOKEN"
            || k == "DAY_THEME"
            || k == "DAY_WINDOW"
            || k == "DAY_CAPTURE_SCALE"
        {
            continue;
        }
        params.push(format!("{}={}", query_escape(k), query_escape(v)));
    }
    let mut url = format!("http://127.0.0.1:{port}/");
    if !params.is_empty() {
        url.push('?');
        url.push_str(&params.join("&"));
    }
    status("Serving", &format!("{} → {url}", dist.display()));
    let _ = &project.root; // identity/env vars are baked into the wasm at build time
    if let Some(script_port) = env_of("DAYSCRIPT_PORT").and_then(|p| p.parse::<u16>().ok()) {
        start_runner_bridge(script_port)?;
    }
    // Drop the previous launch's bridge endpoints before opening this page (capture matrix:
    // several launches share one process and one bridge). The old page's socket is closed but
    // still writable (TCP buffers the first write after a peer close and errors only on the
    // next), so a stale PAGE_WS swallows the new run's first step whole: forwarded
    // "successfully", no reply ever, the runner burns its whole window and reports the engine
    // lost. Cleared slots make forward_to_page wait for this page's registration instead.
    {
        *PAGE_WS.lock().expect("page slot") = None;
        *RUNNER.lock().expect("runner slot") = None;
    }
    // A scripted run's capture size (screenshot.rs `capture_envs`) is the driver browser's
    // viewport and device scale factor.
    let viewport = env_of("DAY_WINDOW").map(|points| {
        let scale = env_of("DAY_CAPTURE_SCALE").unwrap_or_else(|| "2".to_string());
        format!("{points}@{scale}")
    });
    open_page(&url, viewport.as_deref())?;
    let handle = std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let dist = dist.clone();
            std::thread::spawn(move || serve_one(stream, &dist));
        }
        0
    });
    Ok(handle)
}

/// Open the page: through the `DAY_WEB_DRIVER` command when set (a scripted/CI browser that
/// also answers screenshot requests; see [`driver_screenshot`]), else the default browser.
/// The driver is spawned as `<cmd…> <url> <control-port>` and serves `GET /screenshot` (PNG)
/// and `GET /quit` on the control port.
///
/// `viewport` (`<width>x<height>@<scale>`, in points) reaches the driver as
/// `DAY_WEB_DRIVER_VIEWPORT`; without it the driver keeps its own default.
fn open_page(url: &str, viewport: Option<&str>) -> Result<(), String> {
    let Ok(driver) = std::env::var("DAY_WEB_DRIVER") else {
        open_in_browser(url);
        return Ok(());
    };
    // Reserve a loopback port for the driver's control server (bind-then-drop; the driver
    // rebinds it immediately).
    let control = TcpListener::bind(("127.0.0.1", 0))
        .and_then(|l| l.local_addr())
        .map_err(|e| format!("driver control port: {e}"))?
        .port();
    let mut words = driver.split_whitespace();
    let program = words.next().ok_or("DAY_WEB_DRIVER is empty")?;
    // A previous variant's browser (capture matrix) shows the old page: retire it first, or
    // its control port would keep answering screenshot requests with stale pixels.
    stop_driver();
    let mut command = Command::new(program);
    command.args(words).arg(url).arg(control.to_string());
    if let Some(viewport) = viewport {
        command.env("DAY_WEB_DRIVER_VIEWPORT", viewport);
    }
    let child = command
        .spawn()
        .map_err(|e| format!("DAY_WEB_DRIVER {driver:?}: {e}"))?;
    crate::signals::register_child(child.id());
    *DRIVER.lock().expect("driver slot") = Some((control, child));
    status("Driver", &format!("{driver} (control port {control})"));
    Ok(())
}

fn open_in_browser(url: &str) {
    #[cfg(target_os = "macos")]
    let opener = Command::new("open").arg(url).status();
    #[cfg(target_os = "linux")]
    let opener = Command::new("xdg-open").arg(url).status();
    #[cfg(target_os = "windows")]
    let opener = Command::new("cmd").args(["/C", "start", "", url]).status();
    if opener.is_err() {
        status("Open", url);
    }
}

/// Answer one HTTP request: static GETs resolved strictly inside `dist`, plus the two dynamic
/// paths, the `/dayscript` WebSocket and the `/day-http-ok` echo endpoint.
fn serve_one(mut stream: TcpStream, dist: &Path) {
    let mut buf = [0u8; 4096];
    // TCP may split the Range header across reads. Do not answer until all headers
    // arrive; cap both size and wait time for this loopback development server.
    let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(5)));
    let mut n = 0;
    loop {
        match stream.read(&mut buf[n..]) {
            Ok(0) | Err(_) => return,
            Ok(count) => n += count,
        }
        if buf[..n].windows(4).any(|bytes| bytes == b"\r\n\r\n") {
            break;
        }
        if n == buf.len() {
            return;
        }
    }
    let _ = stream.set_read_timeout(None);
    let head = String::from_utf8_lossy(&buf[..n]).into_owned();
    let path = head
        .split_whitespace()
        .nth(1)
        .unwrap_or("/")
        .split('?')
        .next()
        .unwrap_or("/");
    if path == "/dayscript" {
        // The page's dayscript WebSocket (docs/web.md); this thread becomes its pump.
        serve_dayscript_ws(stream, &buf[..n]);
        return;
    }
    if path == "/day-http-ok" {
        // day-part-http's same-origin demo endpoint (docs/web.md): a browser tab can host no
        // loopback listener, so apps whose HTTP demo would spin one (the showcase's Platform
        // services page) fetch this path instead. Same bodies as that native one-shot server
        // (GET answers `day-http-ok`, any other method echoes `day-http-ok:<METHOD>`), so
        // walkthrough asserts are byte-identical on web.
        let method = head.split_whitespace().next().unwrap_or("GET");
        let body = if method == "GET" {
            "day-http-ok".to_string()
        } else {
            format!("day-http-ok:{method}")
        };
        let _ = stream.write_all(
            format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .as_bytes(),
        );
        return;
    }
    match resolve(dist, path).and_then(|p| std::fs::read(&p).ok().map(|b| (p, b))) {
        Some((p, body)) => {
            let mime = mime_of(&p);
            let method = head.split_whitespace().next().unwrap_or("GET");
            let header = |name: &str| {
                head.lines()
                    .skip(1)
                    .filter_map(|line| line.split_once(':'))
                    .find(|(key, _)| key.eq_ignore_ascii_case(name))
                    .map(|(_, value)| value.trim())
            };
            // We send no validators, so an If-Range condition cannot match. HEAD and
            // unsupported/malformed range forms get the complete representation's headers.
            let range = if method == "GET" && header("If-Range").is_none() {
                header("Range").and_then(|value| byte_range(value, body.len()))
            } else {
                None
            };
            let (status, content_range, selected) = match range {
                Some(Ok(range)) => (
                    "206 Partial Content",
                    format!(
                        "Content-Range: bytes {}-{}/{}\r\n",
                        range.start,
                        range.end - 1,
                        body.len()
                    ),
                    &body[range],
                ),
                Some(Err(())) => (
                    "416 Range Not Satisfiable",
                    format!("Content-Range: bytes */{}\r\n", body.len()),
                    &body[..0],
                ),
                None => ("200 OK", String::new(), body.as_slice()),
            };
            let _ = stream.write_all(
                format!(
                    "HTTP/1.1 {status}\r\nContent-Type: {mime}\r\nContent-Length: {}\r\nAccept-Ranges: bytes\r\n{content_range}Cache-Control: no-store\r\nCross-Origin-Opener-Policy: same-origin\r\nCross-Origin-Embedder-Policy: require-corp\r\nConnection: close\r\n\r\n",
                    selected.len()
                )
                .as_bytes(),
            );
            if method != "HEAD" {
                let _ = stream.write_all(selected);
            }
        }
        None => {
            let _ = stream.write_all(
                b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            );
        }
    }
}

/// Single byte range for browser media seeks (RFC 9110 §14). None means ignore the
/// header; Err means a valid but unsatisfiable range. Multipart ranges are not served.
fn byte_range(value: &str, len: usize) -> Option<Result<std::ops::Range<usize>, ()>> {
    let (unit, spec) = value.split_once('=')?;
    if !unit.eq_ignore_ascii_case("bytes") || spec.contains(',') {
        return None;
    }
    let number = |text: &str| {
        (!text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()))
            .then(|| text.parse::<usize>().ok())
            .flatten()
    };
    let (first, last) = spec.split_once('-')?;
    if first.is_empty() {
        let suffix = number(last)?;
        return Some(if suffix == 0 || len == 0 {
            Err(())
        } else {
            Ok(len.saturating_sub(suffix)..len)
        });
    }
    let start = number(first)?;
    let end = if last.is_empty() {
        len
    } else {
        let last = number(last)?;
        if last < start {
            return None;
        }
        last.saturating_add(1).min(len)
    };
    Some(if start >= len {
        Err(())
    } else {
        Ok(start..end)
    })
}

/// Map a request path to a file inside `dist`, rejecting anything that could escape it.
fn resolve(dist: &Path, path: &str) -> Option<PathBuf> {
    let rel = path.trim_start_matches('/');
    let rel = if rel.is_empty() { "index.html" } else { rel };
    if rel
        .split('/')
        .any(|seg| seg.is_empty() || seg == "." || seg == "..")
    {
        return None;
    }
    let p = dist.join(rel);
    p.is_file().then_some(p)
}

fn mime_of(p: &Path) -> &'static str {
    match p.extension().and_then(|e| e.to_str()).unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        // Required exactly: `WebAssembly.instantiateStreaming` refuses other types.
        "wasm" => "application/wasm",
        "json" => "application/json",
        "webmanifest" => "application/manifest+json",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "svg" => "image/svg+xml",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        _ => "application/octet-stream",
    }
}

// ---------------------------------------------------------------------------
// dayscript bridge (docs/web.md, §14.5): the runner speaks its usual newline-JSON TCP
// protocol to DAYSCRIPT_PORT; the page speaks WebSocket to `/dayscript` on the dev server;
// this bridge pipes lines between the two. The engine in the wasm validates the token, so
// the bridge itself is a dumb pipe.
// ---------------------------------------------------------------------------

/// The page half of the bridge: the accepted `/dayscript` WebSocket (write side).
static PAGE_WS: std::sync::Mutex<Option<TcpStream>> = std::sync::Mutex::new(None);
/// The runner half: the accepted `DAYSCRIPT_PORT` connection (write side, for replies).
static RUNNER: std::sync::Mutex<Option<TcpStream>> = std::sync::Mutex::new(None);
/// The `DAY_WEB_DRIVER` control port + child of the current launch. A `Mutex<Option<…>>`, not a
/// `OnceLock`: a capture-matrix launch (`--themes`/`--locales`) opens the page once per variant
/// in one process, and a once-only slot would leave every later screenshot request talking to
/// the first variant's browser, silently capturing the wrong theme and locale.
#[allow(clippy::type_complexity)]
static DRIVER: std::sync::Mutex<Option<(u16, std::process::Child)>> = std::sync::Mutex::new(None);

/// Ports this process already runs a dayscript bridge on. The bridge listener is a forever
/// thread; a second launch on the same port in the same process (again: the capture matrix)
/// must reuse it (rebinding is EADDRINUSE), and the accept loop already hands each new runner
/// connection and page WebSocket to the current slots.
static BRIDGED: std::sync::Mutex<Option<std::collections::HashSet<u16>>> =
    std::sync::Mutex::new(None);

/// Accept runner connections on the dayscript port and forward each request line to the
/// page's WebSocket (waiting for the page to connect; it is still loading when the runner's
/// first step arrives).
fn start_runner_bridge(port: u16) -> Result<(), String> {
    {
        let mut bridged = BRIDGED.lock().expect("bridged ports");
        let set = bridged.get_or_insert_with(std::collections::HashSet::new);
        if !set.insert(port) {
            // Already ours: the listener thread below is still accepting, and the next runner
            // connection and page WebSocket will replace the RUNNER/PAGE_WS slots.
            return Ok(());
        }
    }
    let listener =
        TcpListener::bind(("127.0.0.1", port)).map_err(|e| format!("dayscript bridge: {e}"))?;
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            *RUNNER.lock().expect("runner slot") = stream.try_clone().ok();
            let mut reader = std::io::BufReader::new(stream);
            let mut line = String::new();
            loop {
                line.clear();
                match std::io::BufRead::read_line(&mut reader, &mut line) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                }
                if !forward_to_page(line.trim_end()) {
                    // The page never connected (or died): answer for it so the runner fails
                    // with a diagnosis instead of a timeout.
                    let reply = "{\"ok\":false,\"error\":\"web page not connected (dayscript bridge)\",\"retryable\":false}\n";
                    if let Some(r) = RUNNER.lock().expect("runner slot").as_mut() {
                        let _ = r.write_all(reply.as_bytes());
                    }
                }
            }
        }
    });
    Ok(())
}

/// Send one request line to the page as a WebSocket text frame, waiting up to ~20 s for the
/// page to connect first. False when it never did or the write failed.
fn forward_to_page(line: &str) -> bool {
    for _ in 0..80 {
        {
            let mut slot = PAGE_WS.lock().expect("page slot");
            if let Some(ws) = slot.as_mut() {
                if ws_send_text(ws, line).is_ok() {
                    return true;
                }
                *slot = None; // page went away; wait for a reconnect
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
    false
}

/// Upgrade an accepted HTTP connection to the `/dayscript` WebSocket and pump its text
/// frames (engine reply lines) to the runner. `head` is the raw request bytes already read;
/// any bytes past the header end are the start of the frame stream.
fn serve_dayscript_ws(mut stream: TcpStream, head: &[u8]) {
    let text = String::from_utf8_lossy(head);
    let Some(key) = text.lines().find_map(|l| {
        l.split_once(':').and_then(|(name, v)| {
            name.eq_ignore_ascii_case("sec-websocket-key")
                .then(|| v.trim().to_string())
        })
    }) else {
        return;
    };
    let accept = crate::script::b64encode_public(&sha1(
        format!("{key}258EAFA5-E914-47DA-95CA-C5AB0DC85B11").as_bytes(),
    ));
    let resp = format!(
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
    );
    if stream.write_all(resp.as_bytes()).is_err() {
        return;
    }
    let leftover = head
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map_or_default(|i| head[i + 4..].to_vec());
    *PAGE_WS.lock().expect("page slot") = stream.try_clone().ok();
    ws_read_loop(stream, leftover);
}

/// Read client frames forever: text frames carry engine reply lines for the runner; ping is
/// answered; close (or a read error) ends the connection.
fn ws_read_loop(mut stream: TcpStream, mut pending: Vec<u8>) {
    let mut message: Vec<u8> = Vec::new();
    loop {
        let mut hdr = [0u8; 2];
        if ws_read_exact(&mut stream, &mut hdr, &mut pending).is_err() {
            return;
        }
        let fin = hdr[0] & 0x80 != 0;
        let opcode = hdr[0] & 0x0f;
        let masked = hdr[1] & 0x80 != 0;
        let mut len = u64::from(hdr[1] & 0x7f);
        if len == 126 {
            let mut ext = [0u8; 2];
            if ws_read_exact(&mut stream, &mut ext, &mut pending).is_err() {
                return;
            }
            len = u64::from(u16::from_be_bytes(ext));
        } else if len == 127 {
            let mut ext = [0u8; 8];
            if ws_read_exact(&mut stream, &mut ext, &mut pending).is_err() {
                return;
            }
            len = u64::from_be_bytes(ext);
        }
        if len > 16 * 1024 * 1024 {
            return; // a reply line should never be this large; refuse
        }
        let mut mask = [0u8; 4];
        if masked && ws_read_exact(&mut stream, &mut mask, &mut pending).is_err() {
            return;
        }
        let mut payload = vec![0u8; len as usize];
        if ws_read_exact(&mut stream, &mut payload, &mut pending).is_err() {
            return;
        }
        if masked {
            for (i, b) in payload.iter_mut().enumerate() {
                *b ^= mask[i % 4];
            }
        }
        match opcode {
            0x8 => return, // close
            0x9 => {
                // ping → pong (unfragmented control frame)
                let mut pong = vec![0x8a, payload.len() as u8];
                pong.extend_from_slice(&payload);
                if stream.write_all(&pong).is_err() {
                    return;
                }
            }
            0x1 | 0x0 => {
                message.extend_from_slice(&payload);
                if fin {
                    let line = String::from_utf8_lossy(&message).into_owned();
                    message.clear();
                    if let Some(r) = RUNNER.lock().expect("runner slot").as_mut() {
                        let mut out = line.trim_end().to_string();
                        out.push('\n');
                        let _ = r.write_all(out.as_bytes());
                    }
                }
            }
            _ => {} // pong / reserved: ignore
        }
    }
}

/// Fill `buf` from the handshake leftover first, then the socket.
fn ws_read_exact(
    stream: &mut TcpStream,
    buf: &mut [u8],
    pending: &mut Vec<u8>,
) -> std::io::Result<()> {
    let from_pending = pending.len().min(buf.len());
    buf[..from_pending].copy_from_slice(&pending[..from_pending]);
    pending.drain(..from_pending);
    if from_pending < buf.len() {
        std::io::Read::read_exact(stream, &mut buf[from_pending..])?;
    }
    Ok(())
}

/// Send one unmasked server→client text frame.
fn ws_send_text(stream: &mut TcpStream, text: &str) -> std::io::Result<()> {
    let payload = text.as_bytes();
    let mut frame = Vec::with_capacity(payload.len() + 10);
    frame.push(0x81);
    match payload.len() {
        n if n < 126 => frame.push(n as u8),
        n if n < 65536 => {
            frame.push(126);
            frame.extend_from_slice(&(n as u16).to_be_bytes());
        }
        n => {
            frame.push(127);
            frame.extend_from_slice(&(n as u64).to_be_bytes());
        }
    }
    frame.extend_from_slice(payload);
    stream.write_all(&frame)
}

/// SHA-1, for the WebSocket accept key only (RFC 6455 mandates it; this is not used for any
/// security purpose beyond the handshake's anti-cache echo).
fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h: [u32; 5] = [
        0x6745_2301,
        0xefcd_ab89,
        0x98ba_dcfe,
        0x1032_5476,
        0xc3d2_e1f0,
    ];
    let ml = (data.len() as u64) * 8;
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&ml.to_be_bytes());
    for chunk in msg.chunks(64) {
        let mut w = [0u32; 80];
        for (i, word) in chunk.chunks(4).enumerate() {
            w[i] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let (mut a, mut b, mut c, mut d, mut e) = (h[0], h[1], h[2], h[3], h[4]);
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5a82_7999),
                20..=39 => (b ^ c ^ d, 0x6ed9_eba1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8f1b_bcdc),
                _ => (b ^ c ^ d, 0xca62_c1d6),
            };
            let tmp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = tmp;
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
    }
    let mut out = [0u8; 20];
    for (i, word) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

// ---------------------------------------------------------------------------
// Driver control (script.rs): screenshots + teardown for the DAY_WEB_DRIVER browser.
// ---------------------------------------------------------------------------

/// Fetch a PNG of the page from the driver's control server and write it to `path`.
pub(crate) fn driver_screenshot(path: &Path) -> Result<(), String> {
    let port = match DRIVER.lock().expect("driver slot").as_ref() {
        Some((port, _)) => *port,
        None => {
            return Err("no web driver (set DAY_WEB_DRIVER to a browser driver command)".into());
        }
    };
    let body = control_get(port, "/screenshot")?;
    if body.is_empty() {
        return Err("web driver returned an empty screenshot".into());
    }
    std::fs::write(path, &body).map_err(|e| format!("{}: {e}", path.display()))
}

/// Stop the driver browser (end of a scripted run): ask it to quit, then reap the child.
pub(crate) fn stop_driver() {
    if let Some((port, mut child)) = DRIVER.lock().expect("driver slot").take() {
        let _ = control_get(port, "/quit");
        let _ = child.wait();
    }
}

/// Minimal HTTP GET against the driver's loopback control server (Connection: close).
fn control_get(port: u16, path: &str) -> Result<Vec<u8>, String> {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).map_err(|e| format!("driver: {e}"))?;
    stream
        .set_read_timeout(Some(std::time::Duration::from_secs(30)))
        .ok();
    stream
        .write_all(
            format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")
                .as_bytes(),
        )
        .map_err(|e| format!("driver: {e}"))?;
    let mut all = Vec::new();
    std::io::Read::read_to_end(&mut stream, &mut all).map_err(|e| format!("driver: {e}"))?;
    let split = all
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or("driver: malformed response")?;
    Ok(all[split + 4..].to_vec())
}

/// The rules that put the app's tint (`Day.toml [app] tint`) in place of the stylesheet's own
/// accent: the accent, the color drawn on it, and the two washes the stylesheet derives from it,
/// at the alphas it uses for each appearance. Appended to day.css, so the later rule wins.
fn tint_css(tint: day_geometry::Tint) -> String {
    let rule = |selector: &str, color: day_geometry::Color, row: f64, selection: f64| {
        let channel = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        let rgb = format!(
            "{}, {}, {}",
            channel(color.r),
            channel(color.g),
            channel(color.b)
        );
        format!(
            "{selector} {{\n  --day-accent: {};\n  --day-accent-fg: {};\n  \
             --day-selected-row: rgba({rgb}, {row});\n  --day-selection: rgba({rgb}, {selection});\n}}\n",
            color.to_hex_string(),
            color.on_fill().to_hex_string(),
        )
    };
    format!(
        "\n/* The app's tint (Day.toml [app] tint). */\n{}{}",
        rule(":root", tint.light, 0.14, 0.25),
        rule("html.dark", tint.dark, 0.3, 0.35)
    )
}

#[cfg(test)]
mod home_screen_tests {
    use super::*;

    #[test]
    fn tint_css_replaces_the_accent_in_both_appearances() {
        let css = tint_css(day_geometry::Tint::pair(
            day_geometry::Color::hex(0xB0_00_20),
            day_geometry::Color::hex(0xFF_D6_0A),
        ));
        assert!(css.contains(":root {\n  --day-accent: #b00020;\n  --day-accent-fg: #ffffff;"));
        assert!(css.contains("--day-selected-row: rgba(176, 0, 32, 0.14);"));
        // A light tint takes dark text, and the dark appearance's own alphas.
        assert!(css.contains("html.dark {\n  --day-accent: #ffd60a;\n  --day-accent-fg: #000000;"));
        assert!(css.contains("--day-selection: rgba(255, 214, 10, 0.35);"));
        // Every variable it sets is one the stylesheet defines.
        for name in [
            "--day-accent:",
            "--day-accent-fg:",
            "--day-selected-row:",
            "--day-selection:",
        ] {
            assert!(HOST_CSS.contains(name), "{name}");
        }
    }

    fn home() -> HomeScreen {
        HomeScreen {
            name: "Day \"Showcase\" <demo>".into(),
            short_name: "Day Showcase".into(),
            description: Some("A & B".into()),
            lang: "fr".into(),
            theme_color: "#123246".into(),
            theme_color_dark: "#000000".into(),
            background_color: "#123246".into(),
            display: crate::meta::WebDisplay::Standalone,
        }
    }

    #[test]
    fn short_name_keeps_whole_words_within_twelve_characters() {
        assert_eq!(short_name_of("Day Showcase"), "Day Showcase");
        assert_eq!(short_name_of("Day Showcase Deluxe Edition"), "Day Showcase");
        assert_eq!(short_name_of("Supercalifragilistic App"), "Supercalifra");
        assert_eq!(short_name_of("  Notes  "), "Notes");
    }

    #[test]
    fn manifest_is_relative_and_lists_the_staged_icons_only() {
        let json = manifest_json(&home(), &[64, 192, 512]);
        let v: serde_json::Value = serde_json::from_str(&json).expect("valid JSON");
        assert_eq!(v["start_url"], "./");
        assert_eq!(v["scope"], "./");
        assert_eq!(v["display"], "standalone");
        assert_eq!(
            v["display_override"],
            serde_json::json!(["window-controls-overlay"])
        );
        assert_eq!(v["lang"], "fr");
        assert_eq!(v["name"], "Day \"Showcase\" <demo>");
        assert!(
            v.get("id").is_none(),
            "id defaults to the resolved start_url"
        );
        let icons = v["icons"].as_array().expect("icons");
        assert_eq!(icons.len(), 4, "64, 192, 512 any + 512 maskable");
        assert_eq!(icons[3]["purpose"], "maskable");
        let none = manifest_json(&home(), &[]);
        let v: serde_json::Value = serde_json::from_str(&none).expect("valid JSON");
        assert_eq!(v["icons"].as_array().map(Vec::len), Some(0));
        let tab = HomeScreen {
            display: crate::meta::WebDisplay::Browser,
            ..home()
        };
        let v: serde_json::Value =
            serde_json::from_str(&manifest_json(&tab, &[])).expect("valid JSON");
        assert!(
            v.get("display_override").is_none(),
            "only a standalone app offers the overlay"
        );
    }

    #[test]
    fn head_escapes_text_and_names_both_appearances() {
        let head = head_tags(&home(), &[64, 192]);
        assert!(head.contains("<title>Day \"Showcase\" &lt;demo&gt;</title>"));
        assert!(head.contains("content=\"A &amp; B\""));
        assert!(head.contains("(prefers-color-scheme: light)\" content=\"#123246\""));
        assert!(head.contains("(prefers-color-scheme: dark)\" content=\"#000000\""));
        assert!(head.contains("rel=\"apple-touch-icon\" href=\"icons/icon-192.png\""));
        assert!(head.contains("rel=\"manifest\" href=\"manifest.webmanifest\""));
        let bare = head_tags(&home(), &[]);
        assert!(!bare.contains("rel=\"icon\""));
    }

    #[test]
    fn service_worker_precaches_shell_and_versions_by_content() {
        let a = vec![
            ("index.html".to_string(), b"<html>".to_vec()),
            ("app.wasm".to_string(), vec![0, 1]),
            ("assets/data/fixture.bin".to_string(), vec![2, 3]),
        ];
        let sw = service_worker(&a, false);
        assert!(sw.contains("const ISOLATE = false;"));
        assert!(service_worker(&a, true).contains("const ISOLATE = true;"));
        assert!(sw.contains("const PRECACHE = [\"index.html\",\"app.wasm\"];"));
        let mut b = a.clone();
        b[1].1.push(2);
        assert_ne!(
            service_worker(&a, false),
            service_worker(&b, false),
            "a changed byte changes the cache name"
        );
        assert_eq!(
            service_worker(&a, false),
            sw,
            "the same files give the same worker"
        );
    }

    #[test]
    fn dist_files_skips_the_worker_and_sorts() {
        let dir = std::env::temp_dir().join(format!("day-dist-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("assets/images")).expect("dir");
        std::fs::write(dir.join("sw.js"), "x").expect("sw");
        std::fs::write(dir.join("index.html"), "i").expect("index");
        std::fs::write(dir.join("assets/images/a.png"), "p").expect("png");
        let files = dist_files(&dir).expect("walk");
        let names: Vec<&str> = files.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["assets/images/a.png", "index.html"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn bindgen_js_loses_its_env_imports_and_exports_the_loader_steps() {
        // The shape wasm-bindgen 0.2.130 writes for a module with `env` imports.
        let js = "import * as import1 from \"env\"\nimport * as import2 from \"env\"\n\
                  function __wbg_get_imports() {\n    const import0 = {};\n    return {\n        \
                  __proto__: null,\n        \"./app_bg.js\": import0,\n        \
                  \"env\": import1,\n        \"env\": import2,\n    };\n}\n\
                  function __wbg_finalize_init(instance, module) {}\n\
                  export { initSync, __wbg_init as default };\n";
        let out = super::adapt_bindgen_js(js).unwrap();
        assert!(!out.contains("env"), "{out}");
        assert!(out.contains("\"./app_bg.js\": import0,"));
        assert!(out.ends_with("export { __wbg_get_imports, __wbg_finalize_init };\n"));

        // A loader without the steps the shim calls is refused, not shipped half-working.
        assert!(super::adapt_bindgen_js("export default 1;\n").is_err());
        // So is an `env` import in a form the adaptation does not know.
        let odd = format!("{js}import {{ x }} from 'env';\n");
        assert!(super::adapt_bindgen_js(&odd).is_err());
    }

    #[test]
    fn media_byte_ranges() {
        for (header, expected) in [
            ("bytes=2-5", Some(Ok(2..6))),
            ("bytes=2-", Some(Ok(2..10))),
            ("bytes=2-100", Some(Ok(2..10))),
            ("bytes=-3", Some(Ok(7..10))),
            ("bytes=-100", Some(Ok(0..10))),
            ("BYTES=0-0", Some(Ok(0..1))),
            ("bytes=10-", Some(Err(()))),
            ("bytes=-0", Some(Err(()))),
            ("bytes=5-2", None),
            ("bytes=0-1,4-5", None),
            ("items=0-1", None),
            ("bytes=+1-2", None),
            ("bytes=foo-", None),
            ("bytes=-", None),
        ] {
            assert_eq!(byte_range(header, 10), expected, "{header}");
        }
        assert_eq!(byte_range("bytes=0-", 0), Some(Err(())));
        assert_eq!(byte_range("bytes=-3", 0), Some(Err(())));
    }

    #[test]
    fn static_server_serves_media_ranges_and_head() {
        let dir = std::env::temp_dir().join(format!("day-web-ranges-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        // Synthetic asset bytes: inspect the actual response framing and selected bytes.
        std::fs::write(dir.join("sample.mp4"), b"0123456789").expect("fixture");
        let request = |method: &str, headers: &str| {
            let listener = TcpListener::bind(("127.0.0.1", 0)).expect("listen");
            let mut client = TcpStream::connect(listener.local_addr().unwrap()).expect("connect");
            client
                .set_read_timeout(Some(std::time::Duration::from_secs(5)))
                .unwrap();
            let root = dir.clone();
            let server = std::thread::spawn(move || {
                serve_one(listener.accept().unwrap().0, &root);
            });
            write!(
                client,
                "{method} /sample.mp4 HTTP/1.1\r\nHost: localhost\r\n{headers}\r\n"
            )
            .unwrap();
            let mut response = String::new();
            client.read_to_string(&mut response).unwrap();
            server.join().unwrap();
            response
        };
        for (headers, content_range, body) in [
            ("rAnGe: bytes=2-5\r\n", "2-5/10", "2345"),
            ("Range: bytes=7-\r\n", "7-9/10", "789"),
            ("Range: bytes=-3\r\n", "7-9/10", "789"),
        ] {
            let response = request("GET", headers);
            assert!(response.starts_with("HTTP/1.1 206 Partial Content\r\n"));
            assert!(response.contains(&format!("Content-Range: bytes {content_range}\r\n")));
            assert!(response.contains(&format!("Content-Length: {}\r\n", body.len())));
            assert!(response.contains("Accept-Ranges: bytes\r\n"));
            assert!(response.contains("Cross-Origin-Embedder-Policy: require-corp\r\n"));
            assert_eq!(response.split_once("\r\n\r\n").unwrap().1, body);
        }
        let response = request("GET", "Range: bytes=10-\r\n");
        assert!(response.starts_with("HTTP/1.1 416 Range Not Satisfiable\r\n"));
        assert!(response.contains("Content-Range: bytes */10\r\n"));
        assert!(response.ends_with("\r\n\r\n"));
        for headers in [
            "",
            "Range: bytes=0-1,4-5\r\n",
            "Range: bytes=2-5\r\nIf-Range: \"old\"\r\n",
        ] {
            let response = request("GET", headers);
            assert!(response.starts_with("HTTP/1.1 200 OK\r\n"));
            assert_eq!(response.split_once("\r\n\r\n").unwrap().1, "0123456789");
        }
        let response = request("HEAD", "Range: bytes=2-5\r\n");
        assert!(response.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(response.contains("Content-Length: 10\r\n"));
        assert!(response.ends_with("\r\n\r\n"));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
