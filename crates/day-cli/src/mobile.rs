// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

//! Mobile pipelines (DESIGN.md §16.5, §17.4): ios-uikit via xcodebuild + simctl (the Xcode
//! project's script phase calls back into `day xcode-backend build` for the Rust staticlib);
//! android-material via gradle + adb (the gradle scaffold calls `day gradle-backend build`).

use std::fmt::Write as _;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::cli::{CliError, Profile};
use crate::meta::{Project, find_project};
use crate::ops::{
    BuildOutcome, INSTALL_TIMEOUT, LAUNCH_TIMEOUT, LaunchSpec, LogStream, emit_log, status,
};
use crate::simulator::{Driver, Toolchain};
use crate::targets::Target;

/// The name the app's Rust staticlib is staged under, inside `$(BUILT_PRODUCTS_DIR)/day`.
///
/// A constant, not the crate's `lib<name>.a`: the Xcode project has to name this file in
/// its linker flags and in the build phase's declared outputs, and a name derived from the
/// crate would put the crate's name in the project file, where renaming the app means editing
/// Xcode settings, and where a rename that misses one of them fails at link time. Day owns this
/// directory, so the name is Day's to fix.
pub(crate) const STAGED_STATICLIB: &str = "libdayapp.a";

pub(crate) fn rustup_cargo() -> Result<(PathBuf, PathBuf), String> {
    // Shared lookup: honors RUSTUP_HOME and prefers a stable-* toolchain (docs/environment.md).
    day_toolchain::rustup_cargo()
}

/// Run an install/launch step without letting the tool narrate, bounded by `limit`.
///
/// `adb`, `devicectl` and friends each describe the same three operations in their own voice
/// ("Performing Streamed Install", "App installed: • bundleID: …", "Starting: Intent { … }"), on
/// the same stream the app's output arrives on. Day already says what is happening through
/// [`status`], in one format for every target, so the tool's version is captured and shown only
/// when the step fails, where it is the diagnostic. Build output still streams: there the tool's
/// narration is the content. The deadline exists because the same tools wait forever for a
/// device that stopped answering (ops.rs `INSTALL_TIMEOUT/LAUNCH_TIMEOUT`).
pub(crate) fn run_quiet(cmd: &mut Command, what: &str, limit: Duration) -> Result<(), String> {
    run_quiet_watched(cmd, what, limit, None)
}

/// [`run_quiet`] that also feeds the progress panel ([`crate::progress`]) when `watch` is given.
pub(crate) fn run_quiet_watched(
    cmd: &mut Command,
    what: &str,
    limit: Duration,
    watch: Option<crate::progress::Watch>,
) -> Result<(), String> {
    let out = crate::ops::run_capture_watched(cmd, what, Some(limit), watch)?;
    if out.status.success() {
        return Ok(());
    }
    if crate::ops::verbose() {
        // `--verbose` already streamed the tool's output live; don't echo the wall of text again.
        return Err(format!("{what} failed"));
    }
    Err(format!(
        "{what} failed:\n{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    ))
}

pub(crate) fn run_logged(cmd: &mut Command, what: &str) -> Result<(), String> {
    let out = cmd.status().map_err(|e| format!("{what}: {e}"))?;
    if out.success() {
        Ok(())
    } else {
        Err(format!("{what} failed"))
    }
}

/// [`run_logged`] with a deadline, for the device calls whose tools have none of their own.
pub(crate) fn run_logged_within(
    cmd: &mut Command,
    what: &str,
    limit: Duration,
) -> Result<(), String> {
    match crate::ops::status_within(cmd, limit) {
        Some(out) if out.success() => Ok(()),
        Some(_) => Err(format!("{what} failed")),
        None => Err(crate::ops::timeout_message(what, limit)),
    }
}

/// Make a path absolute without requiring it to exist yet (build-output dirs often don't).
/// Build-tool arguments such as xcodebuild's `SYMROOT` must be absolute: a relative one is
/// resolved per-target against each target's working directory, so an app target and its
/// SwiftPM package dependencies scatter their products into different trees.
fn absolute(path: &Path) -> Result<PathBuf, String> {
    if path.is_absolute() {
        Ok(path.to_path_buf())
    } else {
        Ok(std::env::current_dir()
            .map_err(|e| e.to_string())?
            .join(path))
    }
}

/// True when a failed xcodebuild is the "a package resource bundle isn't where the app target
/// expected it" class, a stale or split build tree. Worth one clean retry (see [`build_ios`]).
fn is_stale_bundle_failure(out: &std::process::Output) -> bool {
    let all = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
    .to_lowercase();
    all.contains(".bundle") && all.contains("no such file")
}

/// Distill a failed xcodebuild run into something readable. Raw xcodebuild output is mostly a
/// wall of `export FOO=bar` lines; the actionable content is the `error:` lines. Surface those
/// first (from both streams), fall back to a non-`export` tail, and add a targeted hint for the
/// resource-bundle "no such file" failure class (a stale/split build tree).
fn diagnose_xcodebuild(out: &std::process::Output) -> String {
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    let mut errors: Vec<String> = stdout
        .lines()
        .chain(stderr.lines())
        .map(str::trim)
        .filter(|l| l.starts_with("error:") || l.contains(": error:"))
        .map(str::to_string)
        .collect();
    errors.dedup();

    let mut msg = if errors.is_empty() {
        let tail: Vec<&str> = stdout
            .lines()
            .filter(|l| !l.trim_start().starts_with("export "))
            .rev()
            .take(20)
            .collect();
        tail.into_iter().rev().collect::<Vec<_>>().join("\n")
    } else {
        errors.join("\n")
    };

    let lower = format!("{stdout}{stderr}").to_lowercase();
    if lower.contains(".bundle") && lower.contains("no such file") {
        msg.push_str(
            "\n\nhint: a SwiftPM package resource bundle wasn't where the app target expected it. \
             This is usually a stale or split build tree — remove build/day/ios-uikit and retry \
             (day launch does this automatically on a resource-bundle failure).",
        );
    }
    msg
}

// ---------------------------------------------------------------------------
// xcode-backend: invoked BY the Xcode script phase with Xcode's env (§17.4)
// ---------------------------------------------------------------------------

/// The cargo half of an Apple build: one `cargo rustc --crate-type staticlib` per triple into
/// `build/day/cargo/<target_dir_name>/<profile>/`, returning the per-arch archives in `triples`
/// order. `run` executes each cargo command (the two callers want different stream handling).
///
/// Runs twice per `day build`. The porcelain runs it before xcodebuild, with the output on its
/// own terminal: xcodebuild holds a script phase's stdout and stderr until the phase ends
/// (measured with and without `-verbose`: a 44-second compile surfaces as one burst), so a
/// compile that only ever happened inside the phase read as a hung build from an editor. The
/// `xcode-backend build` phase then runs it again and finds every crate fresh, which is also the
/// only run an Xcode ⌘R build makes. One function, so the two cannot disagree on flags.
pub(crate) fn cargo_apple_staticlibs(
    project: &Project,
    profile: Profile,
    triples: &[&str],
    toolkit_feature: &str,
    target_dir_name: &str,
    run: &dyn Fn(&mut Command, &str) -> Result<(), String>,
) -> Result<Vec<PathBuf>, String> {
    // Reject the unsupported policy before compiling two large engine archives.
    if triples.len() > 1 {
        let platform = if toolkit_feature == "appkit" {
            "macos"
        } else {
            "ios"
        };
        if crate::pieces::apple_selective_archive_loading(project, toolkit_feature, platform)? {
            validate_selective_architectures(triples.len())?;
        }
    }
    let (cargo, bin) = rustup_cargo()?;
    crate::ops::ensure_rust_targets(triples)?;
    let name = project.manifest.app.name.clone();
    let target_dir = crate::ops::build_root(project)
        .join("cargo")
        .join(target_dir_name)
        .join(profile.as_str());
    // One `cargo rustc` per requested arch (macOS universal Release builds ask for two).
    let mut arch_libs: Vec<PathBuf> = Vec::new();
    for triple in triples {
        let mut cmd = Command::new(&cargo);
        // `--day-src` reaches this process through DAY_SRC_DIR, set as an xcodebuild build
        // setting by the porcelain, the same route DAY_BIN takes to get here.
        crate::patch::configure_cargo(&mut cmd, &project.root)?;
        // Sanitize Xcode's script-phase env: SDKROOT points at the build SDK (poisoning
        // host compiles of proc-macro build scripts), and Xcode's PATH resolves `cc` to the raw
        // toolchain clang, which, unlike the /usr/bin/cc xcrun shim, does not auto-select an
        // SDK (ld: library 'System' not found). Reset both; rustc finds per-target SDKs via
        // xcrun, and `x86sim_env` below stands in for that on Linux.
        for var in [
            "SDKROOT",
            "LIBRARY_PATH",
            "CPATH",
            "IPHONEOS_DEPLOYMENT_TARGET",
            "MACOSX_DEPLOYMENT_TARGET",
        ] {
            cmd.env_remove(var);
        }
        // Then the deployment target the project declares, for the C and C++ objects the
        // dependency graph compiles (`cc`-driven crates: a bundled SQLite, a TLS library's
        // sources): without it they take the SDK's own version, and the Xcode link prints
        // "object file … was built for newer macOS version than being linked" per object,
        // one flood per build. Outside Xcode the porcelain's run had no value at all; inside,
        // Xcode's value was the right one but left with the rest of the phase env above.
        let platform = if triple.contains("-apple-ios") {
            "ios"
        } else {
            "macos"
        };
        if let Some(floor) = crate::xcconfig::deployment_target(project, platform) {
            let var = if platform == "macos" {
                "MACOSX_DEPLOYMENT_TARGET"
            } else {
                "IPHONEOS_DEPLOYMENT_TARGET"
            };
            cmd.env(var, floor);
        }
        let home = std::env::var("HOME").unwrap_or_default();
        let mut tool_dirs = std::env::var_os("DAY_BUILD_TOOL_PATH");
        if Driver::host() == Driver::X86Sim {
            tool_dirs = Some(x86sim_env(&mut cmd, triple, tool_dirs)?);
        }
        cmd.current_dir(&project.root)
            .env("PATH", apple_build_path(&bin, &home, tool_dirs.as_deref()))
            .env("CARGO_TARGET_DIR", &target_dir);
        crate::ops::apply_app_identity(&mut cmd, project, target_dir_name);
        // The DayPieces package staged before this build carries every bridged crate's Swift arm,
        // so the cfg that switches those arms on rides the same cargo run (docs/bridge.md).
        crate::bridge::apply_staged(&mut cmd, project, target_dir_name);
        cmd
            // `rustc --crate-type staticlib` so the app lib's manifest can stay rlib-only (see
            // the `[lib]` note in the app Cargo.toml); produces the same `lib<name>.a` this
            // expects. `--features` = the toolkit + every standalone piece's `<pkg>/<toolkit>`
            // renderer feature (Tier A.2), so the app needn't re-list per-piece features in its
            // own Cargo.toml.
            .args([
                "rustc",
                "-p",
                &name,
                "--lib",
                "--crate-type",
                "staticlib",
                "--no-default-features",
                "--features",
                &crate::ops::feature_selection(project, toolkit_feature),
            ])
            .args(["--target", triple]);
        if profile == Profile::Release {
            cmd.arg("--release");
        }
        run(&mut cmd, "cargo")?;
        // Cargo names the archive after the lib target, which `lib_name` reads: `libdayapp.a`
        // for a scaffolded app (its `[lib] name` is pinned to that constant), `lib<package>.a`
        // for one from before the pin.
        arch_libs.push(
            target_dir
                .join(triple)
                .join(profile.as_str())
                .join(format!("lib{}.a", project.lib_name())),
        );
    }
    Ok(arch_libs)
}

/// Point one cargo run at x86Sim's toolchain, for an iOS triple on Linux, and return the tool
/// directories for its `PATH`: `extra`, then the toolchain's. A variable the caller has set
/// is left alone, as `cc` and cargo would read it.
fn x86sim_env(
    cmd: &mut Command,
    triple: &str,
    extra: Option<std::ffi::OsString>,
) -> Result<std::ffi::OsString, String> {
    let tools = Toolchain::require()?;
    let sdk = tools
        .sdk(triple)
        .ok_or("x86Sim has no iOS SDK yet: `x86sim dev setup sdk --xip Xcode.xip`")?;
    for (key, value) in tools.cargo_env(triple, &sdk) {
        if std::env::var_os(&key).is_none() {
            cmd.env(key, value);
        }
    }
    // `cc` rebuilds when these change, and only the script phase of the two runs has them.
    cmd.env_remove("DEVELOPER_DIR").env_remove("TOOLCHAINS");
    let extra = extra.unwrap_or_default();
    std::env::join_paths(
        std::env::split_paths(&extra).chain(tools.path().map(std::path::Path::to_path_buf)),
    )
    .map_err(|e| e.to_string())
}

pub fn xcode_backend_build() -> Result<(), CliError> {
    let get = |k: &str| std::env::var(k).ok();
    let configuration = get("CONFIGURATION").unwrap_or_else(|| "Debug".into());
    let built_products = match get("BUILT_PRODUCTS_DIR") {
        Some(v) => PathBuf::from(v),
        None => {
            return Err(CliError::usage(
                "day xcode-backend: must run inside an Xcode build (BUILT_PRODUCTS_DIR unset)",
            ));
        }
    };
    let platform = get("PLATFORM_NAME").unwrap_or_else(|| "iphonesimulator".into());
    let project_dir = get("PROJECT_DIR").map_or_default(PathBuf::from);

    // Generated hosts export the app root; persistent hosts live two levels below it.
    let root = get("DAY_PROJECT_ROOT").map_or_else(|| project_dir.join("../.."), PathBuf::from);
    let project = find_project(Some(&root))
        .map_err(|e| CliError::usage(format!("day xcode-backend: {e}")))?;
    let profile = if configuration.to_lowercase().contains("release") {
        Profile::Release
    } else {
        Profile::Debug
    };
    // The asset catalog this build compiles is generated under build/day/host (docs/icons.md).
    // This phase runs before "Resources", so a GUI build never compiles a stale or missing one.
    let host_target = if platform.contains("macos") {
        "macos-appkit"
    } else {
        "ios-uikit"
    };
    crate::icon::ensure(&project, &[host_target])
        .map_err(|e| CliError::build(format!("day xcode-backend: prepare: {e}")))?;
    // Freshness (§17.5): Xcode resolved the generated xcconfig before this phase ran, so if
    // Day.toml changed since it was last written, the bundle this build is assembling
    // carries stale identity. Refresh the file and fail with the designed message; the
    // retry is clean. A missing file (first build after a clone) is not drift: Xcode used
    // the committed DayApp.xcconfig fallbacks, and the next build picks up the values.
    let xc_platform = if platform.contains("macos") {
        "macos"
    } else {
        "ios"
    };
    let xc_path = project
        .root
        .join("build/day/xcconfig")
        .join(format!("{xc_platform}.xcconfig"));
    let xc_before = std::fs::read_to_string(&xc_path).ok();
    crate::xcconfig::write_generated(&project, xc_platform)
        .map_err(|e| CliError::usage(format!("day xcode-backend: {e}")))?;
    if let Some(before) = xc_before
        && std::fs::read_to_string(&xc_path).ok().as_deref() != Some(before.as_str())
    {
        return Err(CliError::env(
            "day xcode-backend: app metadata changed since Xcode read it (Day.toml id/version/\
             build) — build again to pick up the refreshed values",
        ));
    }
    // macOS builds honor Xcode's ARCHS (host arch under ONLY_ACTIVE_ARCH; both for a
    // universal Release), lipo'd below when there is more than one.
    let (triples, toolkit_feature, target_dir_name): (Vec<&str>, &str, &str) =
        match platform.as_str() {
            "iphonesimulator" => (vec!["aarch64-apple-ios-sim"], "uikit", "ios-uikit"),
            "iphoneos" => (vec!["aarch64-apple-ios"], "uikit", "ios-uikit"),
            "macosx" => {
                let archs = get("ARCHS").unwrap_or_else(|| "arm64".into());
                let mut t = Vec::new();
                for arch in archs.split_whitespace() {
                    match arch {
                        "arm64" => t.push("aarch64-apple-darwin"),
                        "x86_64" => t.push("x86_64-apple-darwin"),
                        other => {
                            return Err(CliError::usage(format!(
                                "day xcode-backend: unsupported ARCHS entry {other:?}"
                            )));
                        }
                    }
                }
                (t, "appkit", "macos-appkit")
            }
            other => {
                return Err(CliError::usage(format!(
                    "day xcode-backend: unsupported PLATFORM_NAME {other:?}"
                )));
            }
        };
    // Inherited streams: xcodebuild captures the phase's output and its log carries them. When
    // `day build` is the caller, the porcelain has already run this same step with the output
    // on the terminal, and this pass finds everything fresh.
    let arch_libs = cargo_apple_staticlibs(
        &project,
        profile,
        &triples,
        toolkit_feature,
        target_dir_name,
        &run_logged,
    )
    .map_err(CliError::build)?;
    let out_dir = built_products.join("day"); // staged archive and linker response file
    if std::fs::create_dir_all(&out_dir).is_err() {
        return Err(CliError::build(format!(
            "day xcode-backend: cannot create {}",
            out_dir.display()
        )));
    }
    let dest = out_dir.join(STAGED_STATICLIB);
    let staged = if arch_libs.len() == 1 {
        std::fs::copy(&arch_libs[0], &dest)
            .map(|_| ())
            .map_err(|e| format!("copy {} → {}: {e}", arch_libs[0].display(), dest.display()))
    } else {
        // Universal: lipo the per-arch staticlibs into one (Xcode links a single file).
        let mut lipo = Command::new("lipo");
        lipo.arg("-create")
            .args(&arch_libs)
            .arg("-output")
            .arg(&dest);
        match lipo.status() {
            Ok(s) if s.success() => Ok(()),
            Ok(s) => Err(format!("lipo exited with {s}")),
            Err(e) => Err(format!("lipo: {e}")),
        }
    };
    staged.map_err(|e| CliError::build(format!("day xcode-backend: {e}")))?;
    let selective =
        crate::pieces::apple_selective_archive_loading(&project, toolkit_feature, xc_platform)
            .map_err(CliError::build)?;
    stage_apple_link_response(&dest, &arch_libs, selective).map_err(CliError::build)?;
    // Stage assets/ into the app bundle (§18.1's copy-phase mechanism). Recursive: assets are
    // a tree (§18.5), and `resource("web/minisite/index.html")` resolves the same relative
    // path inside the bundle.
    if let (Some(tbd), Some(res)) = (
        get("TARGET_BUILD_DIR"),
        get("UNLOCALIZED_RESOURCES_FOLDER_PATH"),
    ) {
        let src = project.resource_root().join("assets");
        let dst = PathBuf::from(tbd).join(res).join("assets");
        if src.exists() {
            let _ = std::fs::remove_dir_all(&dst);
            copy_tree_flat(&src, &dst)
                .map_err(|e| CliError::build(format!("day xcode-backend: stage assets: {e}")))?;
        }
        // Pieces that ship their own data assets stage beside the app's, under `<crate-name>/`
        // (docs/extending.md).
        crate::resources::stage_piece_assets(&project, "uikit", &dst)
            .map_err(|e| CliError::build(format!("day xcode-backend: stage piece assets: {e}")))?;
    }
    eprintln!("day xcode-backend: staged {}", dest.display());
    Ok(())
}

/// `day xcode-backend stage-resources` is the macOS host project's second script phase:
/// stage the project's images/assets/fonts and the vector trees into the bundle's
/// `Contents/Resources`, the exact layout the packed-app probes already resolve
/// (`../Resources/{images,assets,fonts,vectors/{svg,raster}}`; docs/vectors.md), so an
/// Xcode-built bundle needs no `DAY_*` environment at all. Runs the vector staging first,
/// so a build started from the Xcode IDE is self-contained.
pub fn xcode_backend_stage_resources() -> Result<(), CliError> {
    let get = |k: &str| std::env::var(k).ok();
    let (Some(tbd), Some(res)) = (
        get("TARGET_BUILD_DIR"),
        get("UNLOCALIZED_RESOURCES_FOLDER_PATH"),
    ) else {
        return Err(CliError::usage(
            "day xcode-backend: must run inside an Xcode build (TARGET_BUILD_DIR unset)",
        ));
    };
    let project_dir = get("PROJECT_DIR").map_or_default(PathBuf::from);
    // Generated hosts export the app root; persistent hosts live two levels below it.
    let root = get("DAY_PROJECT_ROOT").map_or_else(|| project_dir.join("../.."), PathBuf::from);
    let project = find_project(Some(&root))
        .map_err(|e| CliError::usage(format!("day xcode-backend: {e}")))?;
    // Refresh the vector caches (raster + glyph SVGs): cheap and idempotent, and an
    // IDE-initiated build has no earlier `day build` step to have done it.
    let vectors = crate::resources::prepare_vectors(&project, "appkit")
        .map_err(|e| CliError::build(format!("day xcode-backend: vectors: {e}")))?;
    // This host builds the appkit bundle, which renders the staged SVGs, so the raster tree it
    // carries is only whatever art could not be reduced to one (docs/vectors.md).
    crate::resources::write_vector_fallbacks(&project, "appkit", &vectors)
        .map_err(|e| CliError::build(format!("day xcode-backend: vectors: {e}")))?;
    let resources = PathBuf::from(tbd).join(res);
    let pairs: [(PathBuf, &str); 5] = [
        (project.resource_root().join("images"), "images"),
        (project.resource_root().join("assets"), "assets"),
        (project.resource_root().join("fonts"), "fonts"),
        (
            crate::resources::vector_fallback_dir(&project, "appkit"),
            "vectors/raster",
        ),
        (crate::resources::vector_svg_dir(&project), "vectors/svg"),
    ];
    for (src, sub) in pairs {
        let dst = resources.join(sub);
        // Clear-then-copy: these subtrees are wholly day-owned, so removed sources never
        // linger in the bundle across incremental builds.
        let _ = std::fs::remove_dir_all(&dst);
        if !src.is_dir() {
            continue;
        }
        copy_tree_flat(&src, &dst)
            .map_err(|e| CliError::build(format!("day xcode-backend: stage {sub}: {e}")))?;
    }
    // Piece-contributed assets, under `<crate-name>/` beside the app's own (docs/extending.md).
    crate::resources::stage_piece_assets(&project, "appkit", &resources.join("assets"))
        .map_err(|e| CliError::build(format!("day xcode-backend: stage piece assets: {e}")))?;
    eprintln!(
        "day xcode-backend: staged resources → {}",
        resources.display()
    );
    Ok(())
}

/// `day xcode-backend stage-strings` is the scaffold's `Stage Day Strings` script phase:
/// per-locale `InfoPlist.strings` for the `[[shortcuts]]` titles, written into the built
/// bundle before code signing seals it (docs/deep-links.md).
pub fn xcode_backend_stage_strings() -> Result<(), CliError> {
    let get = |k: &str| std::env::var(k).ok();
    let (Some(tbd), Some(res)) = (
        get("TARGET_BUILD_DIR"),
        get("UNLOCALIZED_RESOURCES_FOLDER_PATH"),
    ) else {
        return Err(CliError::usage(
            "day xcode-backend: must run inside an Xcode build (TARGET_BUILD_DIR unset)",
        ));
    };
    let project_dir = get("PROJECT_DIR").map_or_default(PathBuf::from);
    // Generated hosts export the app root; persistent hosts live two levels below it.
    let root = get("DAY_PROJECT_ROOT").map_or_else(|| project_dir.join("../.."), PathBuf::from);
    let project = find_project(Some(&root))
        .map_err(|e| CliError::usage(format!("day xcode-backend: {e}")))?;
    let bundle = PathBuf::from(tbd).join(res);
    crate::shortcuts::stage_ios_strings(&project, &bundle)
        .map_err(|e| CliError::build(format!("day xcode-backend: stage-strings: {e}")))?;
    Ok(())
}

/// Recursive copy (dirs created as needed); the resource trees are small and flat-ish.
fn copy_tree_flat(src: &Path, dst: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dst).map_err(|e| format!("mkdir {}: {e}", dst.display()))?;
    let rd = std::fs::read_dir(src).map_err(|e| format!("{}: {e}", src.display()))?;
    for entry in rd.flatten() {
        let from = entry.path();
        let to = dst.join(entry.file_name());
        if from.is_dir() {
            copy_tree_flat(&from, &to)?;
        } else {
            std::fs::copy(&from, &to).map_err(|e| format!("{}: {e}", from.display()))?;
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// macos-appkit via the Xcode host project (platform/macos/, §17.4)
// ---------------------------------------------------------------------------

/// The `OTHER_LDFLAGS` override that keeps a linked Mach-O reproducible across build directories
/// (DESIGN.md §20.3), the macOS counterpart of the `/Brepro` link argument the xaml build passes.
///
/// ld records an absolute path to every object file it consumed in the debug map: one `N_OSO`
/// stabs entry per `.o` and per archive member, pointing into SYMROOT and into cargo's output.
/// Those strings are the only thing that differs when the same commit is linked from two
/// directories, which is exactly what `day rebuild` compares: `build/.../Runner.build/.../main.o`
/// under one root versus another. `-oso_prefix` strips the leading root, leaving project-relative
/// paths that compare equal from anywhere. Stripping the binary would also remove them, but it
/// would take the symbols crash reports symbolicate with (§13), so the debug map stays, just
/// without the machine-specific prefix.
///
/// The prefix is canonicalized because ld writes the resolved path: on macOS `/tmp/...` reaches
/// the linker as `/private/tmp/...`, and a prefix that doesn't match byte-for-byte is silently
/// ignored. `$(inherited)` keeps whatever the Xcode project already sets; a command-line build setting
/// otherwise replaces it for every target in the project.
///
/// This covers every object the final link consumes, which is 12 of the 13 entries. The one it
/// cannot reach is the SwiftPM package target: Xcode merges `DayPieces`' objects with `ld -r` into
/// a relocatable `Release/DayPieces.o`, and that partial link writes the debug map naming
/// `_DayPieces.o`. The final link copies it through verbatim, so a flag given to the final link
/// arrives too late. Command-line build settings do not reach that step either (`PRELINK_FLAGS`
/// was measured and never appears on its command line), because a package target takes its link
/// settings from the generated Package.swift. Closing the last entry means putting the flag there
/// (day writes that manifest, so it can), which is tracked separately.
///
/// # `-objc_stubs_small`, and why a reproducibility fix rides along here
///
/// ld's default (`-objc_stubs_fast`) gives every `objc_msgSend$<selector>` stub a GOT slot of
/// its own for `_objc_msgSend`, so a binary carrying both kinds of call ends up with two slots
/// bound to that one symbol: one the ordinary `__stubs` entry reads, one the `__objc_stubs` entry
/// reads. The two are interchangeable (same symbol, same value), so nothing decides which
/// consumer gets which except ld's internal ordering, and that ordering follows a `.llvm.<N>`
/// local-symbol suffix LLVM derives from the build directory. Same commit, two directories, two
/// assignments: three bytes of `__TEXT` differ and `day rebuild` reports a payload mismatch with
/// no cause anyone can read off it. Measured on the `day new` scaffold: of 736 archive members
/// exactly one differed, and only in that suffix.
///
/// `-objc_stubs_small` emits one shared `_objc_msgSend` stub for the selector stubs to branch to,
/// so there is one slot and nothing left to order. It costs a branch per objc dispatch on a path
/// Day barely uses, and it buys a byte-identical relink from any directory.
///
/// The suffix itself is left alone: it names local symbols `strip -S` removes before the
/// comparison, so it never reaches the payload on its own, only through the tie-break this flag
/// deletes.
pub(crate) fn apple_linker_setting(project_root: &Path) -> String {
    let root = std::fs::canonicalize(project_root).unwrap_or_else(|_| project_root.to_path_buf());
    format!(
        "OTHER_LDFLAGS=$(inherited) {} -Wl,-objc_stubs_small",
        xcode_list_item(&format!("-Wl,-oso_prefix,{}/", root.display()))
    )
}

/// One element of an Xcode string-list build setting (`OTHER_LDFLAGS`, …), quoted so Xcode keeps
/// it whole. Xcode splits a list setting at whitespace, so a project under `Day Project Root/`
/// handed the linker `…/Day`, `Project` and `Root/…` as three arguments. Inside double quotes a
/// space is literal; a backslash or a quote in the path is escaped.
fn xcode_list_item(item: &str) -> String {
    let escaped = item.replace('\\', "\\\\").replace('"', "\\\"");
    format!("\"{escaped}\"")
}

/// The product bundle to install. A rename leaves the previous `PRODUCT_NAME.app` sitting in
/// the same products directory, and taking whichever `.app` the directory happens to yield
/// first installs the stale one, which then fails to launch with a bare "failed to open",
/// because launch opens the id from Day.toml and the installed bundle carries the old one.
/// Pick the bundle whose `CFBundleIdentifier` is that id; fall back to the sole candidate when
/// the identifier cannot be read, and name the candidates when none matches.
fn product_bundle(products: &Path, want_id: &str) -> Result<PathBuf, String> {
    let mut apps: Vec<PathBuf> = std::fs::read_dir(products)
        .map_err(|e| format!("reading {}: {e}", products.display()))?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|x| x.to_str()) == Some("app"))
        .collect();
    apps.sort();
    if let Some(hit) = apps
        .iter()
        .find(|p| bundle_id_of(p).as_deref() == Some(want_id))
    {
        return Ok(hit.clone());
    }
    match apps.as_slice() {
        [only] => Ok(only.clone()),
        [] => Err(format!("no .app bundle in {}", products.display())),
        many => {
            let names: Vec<String> = many
                .iter()
                .filter_map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
                .collect();
            Err(format!(
                "no .app in {} carries the app id {want_id} (found {}). A stale product from a \
                 rename is the usual cause — delete it, or `day clean`, and build again.",
                products.display(),
                names.join(", ")
            ))
        }
    }
}

/// A built bundle's `CFBundleIdentifier`. Built `Info.plist`s are binary, so ask the system
/// rather than parsing (this path is macOS-only; it exists to serve xcodebuild).
fn bundle_id_of(app: &Path) -> Option<String> {
    let out = Command::new("/usr/libexec/PlistBuddy")
        .args(["-c", "Print :CFBundleIdentifier"])
        .arg(app.join("Info.plist"))
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Build macos-appkit through the Xcode host project, the only macos-appkit build since the
/// bare-cargo path retired (2026-08). Mirrors [`build_ios_for`]: stage the `DayPieces` package
/// the Xcode project references (empty is fine; the reference must resolve), run xcodebuild with
/// an absolute SYMROOT, and hand back the built `.app` bundle as the artifact (launch execs
/// its inner binary; the bundle carries identity, icon, and resources).
/// [`cargo_apple_staticlibs`] as `day build` runs it ahead of xcodebuild: output live under
/// `--verbose` (forwarded by `run_capture`), captured and shown on failure otherwise.
fn cargo_ahead_of_xcodebuild(
    project: &Project,
    profile: Profile,
    triples: &[&str],
    toolkit_feature: &str,
    target_dir_name: &str,
) -> Result<(), String> {
    status(
        "Compiling",
        &format!("{target_dir_name} (cargo, {})", triples.join(" + ")),
    );
    // The longest quiet stretch of a first build: the progress panel counts cargo's units.
    let task = crate::progress::task(crate::progress::Step::Compile);
    let watch = task.watch();
    let run = |cmd: &mut Command, what: &str| {
        run_quiet_watched(cmd, what, crate::ops::BUILD_TIMEOUT, watch)
    };
    cargo_apple_staticlibs(
        project,
        profile,
        triples,
        toolkit_feature,
        target_dir_name,
        &run,
    )
    .map(|_| ())
}

/// Retain registration sections and Rust-exported FFI entry points, without force-loading
/// bundled C archives (which may contain alternative definitions of the same library).
fn apple_link_root(rust_object: bool, section: &str, symbol: &str) -> bool {
    (section.starts_with("__linkm") || section == "__mod_init_func")
        || (rust_object && !symbol.starts_with("__R") && !symbol.starts_with("__ZN"))
}

fn validate_selective_architectures(count: usize) -> Result<(), String> {
    if count != 1 {
        return Err(
            "experimental selective Apple archive loading requires a single architecture; \
             universal builds need architecture-specific symbol roots, which are not yet supported. \
             Build one architecture at a time or disable the package feature that opts into \
             selective-archive-loading"
                .into(),
        );
    }
    Ok(())
}
/// The archive's path as the clang response file carries it: quoted, with the backslashes
/// and quotes that quoting makes special escaped. A Windows path's separators are escaped
/// too, so the staging function and its tests share this one spelling.
fn apple_response_quoted(archive: &Path) -> String {
    let path = archive
        .to_string_lossy()
        .replace('\\', "\\\\")
        .replace('"', "\\\"");
    format!("\"{path}\"")
}
fn stage_apple_link_response(
    archive: &Path,
    inputs: &[PathBuf],
    selective: bool,
) -> Result<(), String> {
    use object::{Object, ObjectSection, ObjectSymbol};
    // Response-file quoting protects spaces, quotes, and backslashes in the app's path.
    let quoted = apple_response_quoted(archive);
    let response = archive.with_file_name("dayapp-link.rsp");
    if !selective {
        // Preserve the established policy without inspecting symbols. Separate -Xlinker
        // arguments also preserve commas in paths, which -Wl,-force_load,<path> cannot.
        return std::fs::write(
            response,
            format!("-Xlinker -force_load -Xlinker {quoted}\n"),
        )
        .map_err(|e| e.to_string());
    }
    validate_selective_architectures(inputs.len())?;
    eprintln!("day: experimental selective Apple archive loading enabled by package metadata");
    let mut roots = std::collections::BTreeSet::new();
    for input in inputs {
        let file = std::fs::File::open(input).map_err(|e| e.to_string())?;
        let cache = object::read::ReadCache::new(file);
        let ar = object::read::archive::ArchiveFile::parse(&cache).map_err(|e| e.to_string())?;
        for member in ar.members() {
            let member = member.map_err(|e| e.to_string())?;
            let (offset, size) = member.file_range();
            // compiler_builtins can include LLVM bitcode, which contains no AppKit registration.
            let Ok(obj) = object::File::parse(cache.range(offset, size)) else {
                continue;
            };
            let rust_object = member.name().ends_with(b".rcgu.o");
            for symbol in obj.symbols().filter(|s| s.is_global() && !s.is_undefined()) {
                let Ok(name) = symbol.name() else {
                    continue;
                };
                let section = symbol
                    .section_index()
                    .and_then(|i| obj.section_by_index(i).ok());
                let section = section.as_ref().and_then(|s| s.name().ok()).unwrap_or("");
                if apple_link_root(rust_object, section, name) {
                    roots.insert(name.to_owned());
                }
            }
        }
    }
    let mut args = roots.into_iter().fold(String::new(), |mut out, s| {
        let _ = writeln!(out, "-Wl,-u,{s}");
        out
    });
    let _ = writeln!(args, "{quoted}");
    std::fs::write(response, args).map_err(|e| e.to_string())
}

/// Optional dependency tool directories precede system tools without inheriting Xcode's PATH.
fn apple_build_path(
    bin: &std::path::Path,
    home: &str,
    extra: Option<&std::ffi::OsStr>,
) -> std::ffi::OsString {
    let mut paths = vec![
        bin.to_path_buf(),
        std::path::PathBuf::from(home).join(".cargo/bin"),
    ];
    if let Some(extra) = extra {
        paths.extend(std::env::split_paths(extra));
    }
    paths.extend(["/usr/bin", "/bin", "/usr/sbin", "/sbin"].map(std::path::PathBuf::from));
    std::env::join_paths(paths).unwrap_or_else(|_| "/usr/bin:/bin:/usr/sbin:/sbin".into())
}

pub fn build_macos_xcode(
    project: &Project,
    target: &'static Target,
    profile: Profile,
    start: std::time::Instant,
) -> Result<BuildOutcome, String> {
    let configuration = match profile {
        Profile::Release => "Release",
        Profile::Debug => "Debug",
    };
    // Absolute for the same reason as iOS (see build_ios_for): SwiftPM package products
    // must land in the same tree as the app target's.
    let symroot = absolute(&crate::ops::build_root(project).join("macos-appkit"))?;
    let day_bin = std::env::current_exe().map_err(|e| e.to_string())?;
    // The xcconfig split (§17.4), same order rationale as prepare_ios.
    crate::xcconfig::write_generated(project, "macos")?;
    crate::pieces::write_macos_pieces(project)?;
    let xcodeproj = crate::xcode::ensure(project, "macos")?;
    // The arch decision below feeds cargo first, then xcodebuild; the phase's own cargo run
    // finds it fresh (cargo_apple_staticlibs).
    let universal = std::env::var("DAY_MACOS_UNIVERSAL").is_ok_and(|v| v == "1");
    let triples: Vec<&str> = if universal {
        vec!["aarch64-apple-darwin", "x86_64-apple-darwin"]
    } else if std::env::consts::ARCH == "aarch64" {
        vec!["aarch64-apple-darwin"]
    } else {
        vec!["x86_64-apple-darwin"]
    };
    cargo_ahead_of_xcodebuild(project, profile, &triples, "appkit", "macos-appkit")?;
    status(
        "Building",
        &format!("{} (xcodebuild {configuration}, macosx)", target.name),
    );
    // App extensions keep their own floor, entitlements and sandbox (extensions::cli_setting).
    let has_extensions =
        !crate::extensions::resolve(project, crate::extensions::Os::Macos)?.is_empty();
    let per_target =
        |setting: &str, value: &str| crate::extensions::cli_setting(setting, value, has_extensions);
    let mut cmd = Command::new("xcodebuild");
    if let Some(path) = std::env::var_os("DAY_BUILD_TOOL_PATH") {
        cmd.arg(format!("DAY_BUILD_TOOL_PATH={}", path.to_string_lossy()));
    }
    if let Some(floor) = crate::flavor::inputs().env.get("MACOSX_DEPLOYMENT_TARGET") {
        cmd.arg(per_target("MACOSX_DEPLOYMENT_TARGET", floor));
    }
    crate::ops::apply_determinism(&mut cmd);
    crate::ops::apply_xcode_hygiene(&mut cmd);
    cmd.current_dir(project.root.join("platform/macos"))
        .arg("-project")
        .arg(&xcodeproj)
        .args(["-target", "Runner"])
        .args(["-configuration", configuration, "-sdk", "macosx"]);
    if universal {
        // Universal (arm64 + x86_64): opt-in, because the cargo half needs both Rust
        // stdlibs installed (`rustup target add x86_64-apple-darwin` on Apple silicon),
        // a requirement most dev machines and single-target CI legs don't meet.
    } else {
        // Legacy `-target` builds have no run destination, so ONLY_ACTIVE_ARCH cannot
        // resolve an active arch and Xcode builds universal: twice the disk and time, and
        // a missing cross stdlib fails the build outright (rustc E0463). Pin the arch the
        // running day binary was built for: it always has a matching stdlib installed.
        let arch = match std::env::consts::ARCH {
            "aarch64" => "arm64",
            other => other,
        };
        cmd.args(["-arch", arch]);
    }
    cmd.arg(format!("SYMROOT={}", symroot.display()))
        .arg(format!("DAY_BIN={}", day_bin.display()))
        .arg(apple_linker_setting(&project.root));
    // Day.toml is authoritative even if an older project has target-level signing settings.
    if let Some(path) = crate::sandbox::entitlements(project, profile)? {
        cmd.arg(per_target(
            "CODE_SIGN_ENTITLEMENTS",
            &path.display().to_string(),
        ))
        .arg("CODE_SIGNING_ALLOWED=YES");
    } else if project.manifest.sandbox.macos_appkit.is_some() {
        cmd.arg(per_target("CODE_SIGN_ENTITLEMENTS", ""));
    }
    if let Some(config) = &project.manifest.sandbox.macos_appkit {
        cmd.arg(per_target(
            "ENABLE_APP_SANDBOX",
            if config.enabled { "YES" } else { "NO" },
        ));
    }
    if profile == Profile::Release
        && project
            .manifest
            .sandbox
            .macos_appkit
            .as_ref()
            .is_some_and(|s| s.enabled)
    {
        cmd.arg("CODE_SIGN_INJECT_BASE_ENTITLEMENTS=NO");
    }
    // Carries `--day-src` across to the `day xcode-backend build` script phase, which runs the
    // cargo half in its own process and would otherwise resolve the app's declared day.
    if let Some(setting) = crate::patch::day_src_setting() {
        cmd.arg(setting);
    }
    // And the build flavor (§16.6), for the same reason: the backend process resolves the app's
    // identity again, and would write the base app's into a flavored bundle.
    if let Some(setting) = crate::flavor::setting() {
        cmd.arg(setting);
    }
    cmd.arg("build");
    let out =
        crate::progress::task(crate::progress::Step::Xcode).capture(&mut cmd, "xcodebuild")?;
    if !out.status.success() {
        return Err(format!("xcodebuild failed:\n{}", diagnose_xcodebuild(&out)));
    }
    // macosx products land under `<configuration>/` (no SDK suffix, unlike iOS).
    let products = symroot.join(configuration);
    let app = product_bundle(&products, &apple_app_id(project, target.name))?;
    crate::sandbox::verify(project, &app, profile)?;
    refresh_bundle_date(&app);
    Ok(BuildOutcome {
        target: target.name,
        artifact: app,
        seconds: start.elapsed().as_secs_f64(),
    })
}

/// Bump a rebuilt bundle directory's modification date. Finder and the Dock cache a bundle's
/// icon against that date, and xcodebuild rewrites the bundle's contents (a recompiled asset
/// catalog among them) without touching the directory itself, so a new icon kept showing as
/// the old one until something else touched the `.app`. Best effort: a failure here changes
/// nothing about the build. A Dock tile of an app that is already running still shows the
/// icon it launched with until the app is relaunched.
fn refresh_bundle_date(app: &Path) {
    if let Ok(dir) = std::fs::File::open(app) {
        let _ = dir.set_modified(std::time::SystemTime::now());
    }
}

// ---------------------------------------------------------------------------
// ios-uikit build + launch (porcelain side)
// ---------------------------------------------------------------------------

/// The app-owned plist for Day's iOS Runner host.
pub(crate) fn ios_info_plist(project: &Project) -> Option<PathBuf> {
    let path = project.root.join("platform/ios/Runner/Info.plist");
    path.is_file().then_some(path)
}

/// Keep `UIAppFonts` in sync with the fonts staged in the `DayPieces` resource bundle.
/// The managed key is rewritten or removed only when its value changes.
pub(crate) fn sync_uiappfonts(project: &Project) -> Result<(), String> {
    let Some(plist) = ios_info_plist(project) else {
        return Ok(());
    };
    let fonts = crate::resources::scan_fonts(project)?;
    let paths: Vec<String> = fonts
        .iter()
        .filter_map(|f| f.path.file_name().and_then(|n| n.to_str()))
        .map(|n| format!("DayPieces_DayPieces.bundle/fonts/{n}"))
        .collect();
    // Written through the same editor as the permission keys, not `plutil -replace`. plutil
    // reserializes the document and moves the key it rewrites to the end, so while these were two
    // different writers they swapped each other's entries around on every build and the checked-in
    // plist never stopped churning.
    let before =
        std::fs::read_to_string(&plist).map_err(|e| format!("{}: {e}", plist.display()))?;
    let values = if paths.is_empty() {
        None
    } else {
        Some(paths.as_slice())
    };
    let after = crate::plist::apply_array_key(&before, "UIAppFonts", values)
        .map_err(|e| format!("{}: {e}", plist.display()))?;
    if after != before {
        std::fs::write(&plist, after).map_err(|e| format!("{}: {e}", plist.display()))?;
    }
    Ok(())
}

/// Write the `NS…UsageDescription` keys for the app's declared permissions (docs/permissions.md).
///
/// iOS reads these at prompt time, and an app that touches a gated API without the matching key is
/// terminated by TCC, so this is what stands between `[permissions]` in Day.toml and a crash on a
/// device.
fn sync_ios_usage_descriptions(project: &Project) -> Result<(), String> {
    let Some(plist) = ios_info_plist(project) else {
        return Ok(());
    };
    sync_apple_usage_descriptions(project, &plist, false)
}

/// The app-owned plist for Day's macOS Runner host.
pub(crate) fn macos_info_plist(project: &Project) -> Option<PathBuf> {
    let path = project.root.join("platform/macos/Runner/Info.plist");
    path.is_file().then_some(path)
}

/// The macOS half of [`sync_ios_usage_descriptions`]: the same keys, from the macOS column of the
/// declaration table, into `platform/macos/Runner/Info.plist`. TCC on macOS enforces them the same
/// way, sandboxed or not, and App Review rejects a Mac App Store build whose entitlements ask for
/// the camera or location without one.
pub(crate) fn sync_macos_usage_descriptions(project: &Project) -> Result<(), String> {
    let Some(plist) = macos_info_plist(project) else {
        return Ok(());
    };
    sync_apple_usage_descriptions(project, &plist, true)
}

/// Write one Apple plist's usage descriptions, and the string catalog beside it.
///
/// The managed set is derived from the declaration table plus the app's `[permissions.raw]` keys
/// for the platform, never from a state file: on a fresh clone the table alone still knows which
/// keys are Day's to write and to remove. A key outside that set (one a developer added by hand)
/// is never touched, which is the escape hatch for anything Day doesn't model yet.
fn sync_apple_usage_descriptions(
    project: &Project,
    plist: &Path,
    macos: bool,
) -> Result<(), String> {
    let (platform, toolkit) = if macos {
        ("macos", "appkit")
    } else {
        ("ios", "uikit")
    };
    let contributed = crate::pieces::contributed_permissions(project, &[toolkit]);
    let plan = crate::permissions::resolve_project(project, platform, &contributed)
        .map_err(|e| format!("Day.toml: {e}"))?;

    let want = crate::permissions::apple_keys(&plan, macos);
    let mut managed = crate::permissions::apple_managed_keys(macos);
    managed.extend(plan.raw_apple.keys().cloned());
    let remove: std::collections::BTreeSet<String> = managed
        .difference(&want.keys().cloned().collect())
        .cloned()
        .collect();

    let before = std::fs::read_to_string(plist).map_err(|e| format!("{}: {e}", plist.display()))?;
    let after = crate::plist::apply_string_keys(&before, &want, &remove)
        .map_err(|e| format!("{}: {e}", plist.display()))?;
    if after != before {
        // Touch only when changed, which keeps Xcode's incremental build warm.
        std::fs::write(plist, &after).map_err(|e| format!("{}: {e}", plist.display()))?;

        // Apple's own parser gets the last word. macOS-only, so elsewhere this costs checking,
        // not correctness; on failure the original file is restored rather than left corrupt.
        if cfg!(target_os = "macos")
            && let Ok(out) = Command::new("plutil").arg("-lint").arg(plist).output()
            && !out.status.success()
        {
            let _ = std::fs::write(plist, &before);
            return Err(format!(
                "generated Info.plist failed `plutil -lint` and was restored: {}",
                String::from_utf8_lossy(&out.stdout).trim()
            ));
        }
    }

    // The translations beside the plist (docs/permissions.md, "Localized reasons").
    sync_info_plist_strings(
        plist,
        &plan.default_locale,
        &crate::permissions::apple_keys_localized(&plan, macos),
    )
}

/// The string catalog beside the plist: `InfoPlist.xcstrings`, where Xcode 15+ reads the
/// localized values of `Info.plist` keys. Written from the same plan as the plist, every
/// locale the catalogs translate, byte-stable across builds. A single-locale app that has no
/// catalog file yet gets none (materializing one would dirty a tree the app never asked to
/// localize), but a file that exists (every scaffold since 2026-09 ships one) is always kept
/// current. Native projects reference the catalog through their resource entries.
pub(crate) fn sync_info_plist_strings(
    plist: &Path,
    default_locale: &str,
    keys: &std::collections::BTreeMap<String, std::collections::BTreeMap<String, String>>,
) -> Result<(), String> {
    let path = plist.with_file_name(INFO_PLIST_STRINGS);
    let translated = crate::permissions::has_translations(keys, default_locale);
    if !translated && !path.exists() {
        return Ok(());
    }
    let want = crate::permissions::xcstrings_json(default_locale, keys);
    let have = std::fs::read_to_string(&path).unwrap_or_default();
    if have != want {
        std::fs::write(&path, &want).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    Ok(())
}

/// The string catalog's file name.
pub(crate) const INFO_PLIST_STRINGS: &str = "InfoPlist.xcstrings";

/// The iPad orientation set, in the iOS `Info.plist` (docs/size-classes.md).
///
/// iPadOS 26 warns that "support for all orientations will soon be required": an iPad window is
/// resizable and freely rotatable, so an app that pins orientations is refusing sizes the system
/// will hand it anyway. Written only when the app declares no set of its own (a developer who
/// pinned orientations keeps them), and only once, since it is a constant rather than a value
/// derived from Day.toml.
///
/// The window minimum does not come through here. It rides the generated xcconfig
/// as `DAY_WINDOW_MIN_WIDTH`/`_HEIGHT`, which the checked-in plist references with `$(…)` the way
/// it already references `$(DAY_URL_SCHEME)`; see `xcconfig::write_generated`. Writing a
/// Day.toml-derived value into this tracked file made every `[window]` edit dirty the working
/// tree, and a build that dirties the tree is one CI will not pack from.
pub(crate) fn sync_window_keys(project: &Project) -> Result<(), String> {
    let Some(plist) = ios_info_plist(project) else {
        return Ok(());
    };
    let before =
        std::fs::read_to_string(&plist).map_err(|e| format!("{}: {e}", plist.display()))?;

    // All four iPad orientations, unless the app already named its own set.
    let after = if before.contains("UISupportedInterfaceOrientations~ipad") {
        before.clone()
    } else {
        let all = [
            "UIInterfaceOrientationPortrait".to_string(),
            "UIInterfaceOrientationPortraitUpsideDown".to_string(),
            "UIInterfaceOrientationLandscapeLeft".to_string(),
            "UIInterfaceOrientationLandscapeRight".to_string(),
        ];
        crate::plist::apply_array_key(&before, "UISupportedInterfaceOrientations~ipad", Some(&all))
            .map_err(|e| format!("{}: {e}", plist.display()))?
    };

    if after == before {
        return Ok(()); // touch only when changed, which keeps Xcode's incremental build warm
    }
    std::fs::write(&plist, &after).map_err(|e| format!("{}: {e}", plist.display()))?;
    Ok(())
}

/// An installed provisioning profile that covers a given app id.
pub(crate) struct InstalledProfile {
    pub name: String,
    pub path: PathBuf,
}

/// An installed App Store distribution profile that covers a given app id: what a manual
/// `-exportArchive` names, with the certificate it lists (`pack/ios.rs`).
pub(crate) struct InstalledStoreProfile {
    pub name: String,
    pub uuid: String,
    /// SHA-1 fingerprint of the profile's first certificate: the `signingCertificate` an
    /// `ExportOptions` plist takes, which picks that one identity out of a keychain holding several.
    pub cert_sha1: String,
    /// The installed `.mobileprovision`, for `day sign apply` to embed.
    pub path: PathBuf,
}

/// The installed development profile whose app id matches `app_id`. Profiles are CMS signed, so
/// `security cms -D` does the decoding rather than a plist parse. An App Store profile for the
/// same id is skipped: it provisions no devices, so a device build signed with it will not
/// install (`installed_store_profile` is where a pack finds it).
pub(crate) fn installed_profile(app_id: &str) -> Option<InstalledProfile> {
    let profiles: Vec<(PathBuf, String, bool)> = decoded_profiles(app_id)
        .into_iter()
        .filter(|(_, text, _)| !is_store_profile(text))
        .collect();
    // A profile made for this app id first; a wildcard development profile (Xcode's "iOS Team
    // Provisioning Profile: *") covers any id that needs no capability, which is what a
    // development flavor with an id of its own usually is.
    profiles
        .iter()
        .find(|(_, _, wildcard)| !wildcard)
        .or_else(|| profiles.first())
        .map(|(path, text, _)| InstalledProfile {
            name: profile_string(text, "Name"),
            path: path.clone(),
        })
}

/// The installed App Store profile whose app id matches `app_id`, with its signing certificate's
/// fingerprint (`None` when the fingerprint cannot be read; the export then stays automatic).
pub(crate) fn installed_store_profile(app_id: &str) -> Option<InstalledStoreProfile> {
    let (path, text, _) = decoded_profiles(app_id)
        .into_iter()
        .find(|(_, text, wildcard)| !wildcard && is_store_profile(text))?;
    let cert_sha1 = profile_cert_sha1(&path)?;
    Some(InstalledStoreProfile {
        name: profile_string(&text, "Name"),
        uuid: profile_string(&text, "UUID"),
        cert_sha1,
        path,
    })
}

/// Where profiles are installed: Xcode 16 and later keep them under its `UserData` folder, earlier
/// releases (and a double-clicked profile on an older macOS) under `MobileDevice`.
fn profile_dirs() -> Vec<PathBuf> {
    let Some(home) = dirs_home() else {
        return Vec::new();
    };
    vec![
        home.join("Library/Developer/Xcode/UserData/Provisioning Profiles"),
        home.join("Library/MobileDevice/Provisioning Profiles"),
    ]
}

/// Whether a profile's `application-identifier` value (`TEAMID.app.bundle.id`) covers `app_id`,
/// and whether it does so through a wildcard (`TEAMID.*`, `TEAMID.org.example.*`).
pub(crate) fn profile_covers(value: &str, app_id: &str) -> Option<bool> {
    let (_, id) = value.trim().split_once('.')?;
    if id == app_id {
        return Some(false);
    }
    let prefix = id.strip_suffix('*')?;
    app_id.starts_with(prefix).then_some(true)
}

/// Every installed profile whose `application-identifier` covers `app_id`, decoded, with whether
/// it covers it through a wildcard.
fn decoded_profiles(app_id: &str) -> Vec<(PathBuf, String, bool)> {
    let mut found = Vec::new();
    let entries = profile_dirs()
        .into_iter()
        .filter_map(|dir| std::fs::read_dir(dir).ok())
        .flat_map(std::iter::Iterator::flatten);
    for entry in entries {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("mobileprovision") {
            continue;
        }
        let Ok(out) = Command::new("security")
            .args(["cms", "-D", "-i"])
            .arg(&path)
            .output()
        else {
            continue;
        };
        if !out.status.success() {
            continue;
        }
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        // `<key>application-identifier</key><string>TEAMID.app.bundle.id</string>`
        let Some(value) = text
            .split("application-identifier")
            .nth(1)
            .and_then(|a| a.split("<string>").nth(1))
            .and_then(|v| v.split("</string>").next())
        else {
            continue;
        };
        if let Some(wildcard) = profile_covers(value, app_id) {
            found.push((path, text, wildcard));
        }
    }
    found
}

/// The SHA-1 fingerprint (uppercase hex) of a base64 DER certificate.
fn certificate_sha1(b64_path: &Path, der: &Path) -> Result<String, String> {
    let b64 = std::fs::read_to_string(b64_path).map_err(|e| e.to_string())?;
    let decoded = Command::new("base64")
        .args(["-d"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .and_then(|mut c| {
            use std::io::Write;
            if let Some(mut stdin) = c.stdin.take() {
                stdin.write_all(b64.as_bytes())?;
            }
            c.wait_with_output()
        })
        .map_err(|e| format!("base64: {e}"))?;
    std::fs::write(der, &decoded.stdout).map_err(|e| e.to_string())?;
    let fp = Command::new("openssl")
        .args(["x509", "-inform", "DER", "-in"])
        .arg(der)
        .args(["-noout", "-fingerprint", "-sha1"])
        .output()
        .map_err(|e| format!("openssl: {e}"))?;
    String::from_utf8_lossy(&fp.stdout)
        .split('=')
        .nth(1)
        .map(|v| v.trim().replace(':', "").to_uppercase())
        .ok_or_else(|| "could not read the signing certificate's fingerprint".to_string())
}

#[cfg(test)]
mod profile_match_tests {
    use super::profile_covers;

    #[test]
    fn exact_and_wildcard_profiles_cover_an_app_id() {
        assert_eq!(
            profile_covers("TEAM.org.example.app", "org.example.app"),
            Some(false)
        );
        assert_eq!(profile_covers("TEAM.*", "org.example.app.dev"), Some(true));
        assert_eq!(
            profile_covers("TEAM.org.example.*", "org.example.app"),
            Some(true)
        );
        assert_eq!(profile_covers("TEAM.org.other.*", "org.example.app"), None);
        assert_eq!(
            profile_covers("TEAM.org.example.app", "org.example.app.dev"),
            None
        );
        assert_eq!(profile_covers("nodot", "org.example.app"), None);
    }
}

/// An App Store profile provisions no devices and is not an enterprise (all-devices) profile.
fn is_store_profile(text: &str) -> bool {
    !text.contains("<key>ProvisionedDevices</key>")
        && !text.contains("<key>ProvisionsAllDevices</key>")
}

/// The string value of a top-level `key` in a decoded profile plist.
fn profile_string(text: &str, key: &str) -> String {
    text.split(&format!("<key>{key}</key>"))
        .nth(1)
        .and_then(|v| v.split("<string>").nth(1))
        .and_then(|v| v.split("</string>").next())
        .unwrap_or_default()
        .trim()
        .to_string()
}

/// SHA-1 fingerprint of a profile's first developer certificate, via the same decode the device
/// signing path uses (`security cms` → `plutil` → `openssl x509`).
fn profile_cert_sha1(profile: &Path) -> Option<String> {
    let tmp = std::env::temp_dir().join("day-ios-export");
    std::fs::create_dir_all(&tmp).ok()?;
    let plist = tmp.join("profile.plist");
    let ok = Command::new("security")
        .args(["cms", "-D", "-i"])
        .arg(profile)
        .arg("-o")
        .arg(&plist)
        .status()
        .ok()?
        .success();
    if !ok {
        return None;
    }
    let b64 = Command::new("plutil")
        .args(["-extract", "DeveloperCertificates.0", "raw", "-o", "-"])
        .arg(&plist)
        .output()
        .ok()?;
    if !b64.status.success() {
        return None;
    }
    let der = tmp.join("signer.der");
    let decoded = Command::new("base64")
        .arg("-d")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .and_then(|mut c| {
            use std::io::Write;
            if let Some(mut stdin) = c.stdin.take() {
                stdin.write_all(&b64.stdout)?;
            }
            c.wait_with_output()
        })
        .ok()?;
    std::fs::write(&der, &decoded.stdout).ok()?;
    let fp = Command::new("openssl")
        .args(["x509", "-inform", "DER", "-in"])
        .arg(&der)
        .args(["-noout", "-fingerprint", "-sha1"])
        .output()
        .ok()?;
    String::from_utf8_lossy(&fp.stdout)
        .split('=')
        .nth(1)
        .map(|v| v.trim().replace(':', ""))
        .filter(|v| !v.is_empty())
}

fn dirs_home() -> Option<std::path::PathBuf> {
    std::env::var_os("HOME").map(std::path::PathBuf::from)
}

/// Whether the app asks for push. `notifications = true` in Day.toml is the app saying it wants
/// them; on Apple platforms that requires `aps-environment`, which only a provisioning profile can
/// grant. Used to check the two agree before signing rather than after the app fails to register.
pub(crate) fn ios_wants_push(project: &Project) -> Result<bool, String> {
    let contributed = crate::pieces::contributed_permissions(project, &["uikit"]);
    let plan = crate::permissions::resolve_project(project, "ios", &contributed)
        .map_err(|e| format!("Day.toml: {e}"))?;
    Ok(plan.resolved.iter().any(|r| r.spec.name == "notifications"))
}

/// Everything the iOS build stages before xcodebuild runs.
///
/// One function, three call sites (`build_ios`, and both `pack::ios` paths), because they had
/// already drifted: the signed-archive path never synced `UIAppFonts`, so a released `.ipa` could
/// ship a stale font list.
/// Returns the `IPHONEOS_DEPLOYMENT_TARGET` override (docs/swiftui.md): `Some(floor)` when a
/// piece's `platform` metadata exceeds the scaffold Xcode project's checked-in value. Every xcodebuild
/// invocation downstream must pass it: a command-line setting reaches the app and the SwiftPM
/// package targets, which is the only way to raise both without editing the scaffold.
pub(crate) fn prepare_ios(project: &Project) -> Result<Option<String>, String> {
    // `day pack` of a fresh copy comes here first. Xcode waits for the script phase that also does
    // this; x86Sim's asset compiler reads the catalog while it plans the build.
    crate::icon::ensure(project, &["ios-uikit"])?;
    // Refresh the Day.toml-derived settings before building the native host.
    crate::xcconfig::write_generated(project, "ios")?;
    // The resource caches the DayPieces catalog is generated from (docs/vectors.md): the glyph
    // SVGs and the uikit raster fallbacks under build/day/vectors/. Staged here, not only in
    // `ops::build`, because `day pack` reaches this function without a build, and a catalog
    // written from whatever an earlier command left under build/ is not reproducible: a pack
    // after `day prepare` carried the glyphs the HarmonyOS staging had cached, a pack of a fresh
    // copy carried none, and the scaffold rebuild check failed on the two disagreeing (2026-09).
    // A hard failure, unlike the build's best-effort staging: nothing here needs a native tool,
    // and an iOS app packed without its glyphs is the bug this exists to end.
    let target = crate::external::find_target(project, "ios-uikit")?;
    crate::resources::stage(project, target)?;
    let floor = crate::pieces::write_ios_pieces(project)?;
    sync_uiappfonts(project)?;
    sync_ios_usage_descriptions(project)?;
    // Day.toml [window] → the minimum-size keys day-toolkit-uikit reads back, and the iPad orientation
    // set iPadOS 26 wants declared (docs/size-classes.md).
    sync_window_keys(project)?;
    // A widget extension with Live Activities needs the app to declare them
    // (docs/app-extensions.md).
    if let Some(plist) = ios_info_plist(project) {
        crate::extensions::sync_host_info_plist(project, crate::extensions::Os::Ios, &plist)?;
    }
    // Day.toml [[shortcuts]] → UIApplicationShortcutItems, through the same plist editor as
    // the keys above; localized titles are staged into the bundle by the `stage-strings`
    // script phase in the native host.
    if let Some(plist) = ios_info_plist(project) {
        crate::shortcuts::sync_ios(project, &plist)?;
        crate::documents::sync_apple(project, &plist, true)?;
    }
    crate::shortcuts::ensure_ios_strings_phase(project)?;
    if let Some(f) = &floor {
        status(
            "Raising",
            &format!(
                "iOS deployment target to {f} (a piece requires it; raise it in \
                 platform/ios/DayApp.xcodeproj for Xcode-IDE builds)"
            ),
        );
    }
    Ok(floor)
}

pub fn build_ios(
    project: &Project,
    target: &'static Target,
    profile: Profile,
    start: std::time::Instant,
) -> Result<BuildOutcome, String> {
    build_ios_for(project, target, profile, start, false)
}

/// `physical` swaps the simulator SDK for the device one and turns signing on. A simulator build
/// is unsigned by construction; a device refuses anything that is not signed by a certificate it
/// trusts, listed in a profile that names the device. Everything below the SDK switch is that.
pub fn build_ios_for(
    project: &Project,
    target: &'static Target,
    profile: Profile,
    start: std::time::Instant,
    physical: bool,
) -> Result<BuildOutcome, String> {
    let configuration = match profile {
        Profile::Release => "Release",
        Profile::Debug => "Debug",
    };
    // SYMROOT must be absolute: xcodebuild resolves a relative build path against each target's own
    // working directory, so the Runner app target and its SwiftPM package dependencies (e.g. Lottie,
    // whose resource bundle the app copies) would land their products in different trees and the copy
    // would fail with "no such file … .bundle". `project.root` is absolute (see meta::find_project),
    // but absolutize here too so this invariant is enforced at the one place that actually matters.
    let symroot = absolute(&crate::ops::build_root(project).join("ios-uikit"))?;
    let sdk = if physical {
        "iphoneos"
    } else {
        "iphonesimulator"
    };
    let day_bin = std::env::current_exe().map_err(|e| e.to_string())?;
    // Stage everything xcodebuild needs: the local DayPieces SwiftPM package the .xcodeproj links,
    // the UIAppFonts array, and the permission usage descriptions (docs/permissions.md).
    let floor = prepare_ios(project)?;
    let xcodeproj = crate::xcode::ensure(project, "ios")?;
    let prov = if physical {
        installed_profile(&apple_app_id(project, "ios-uikit"))
    } else {
        None
    };
    // Cargo first, on the terminal; the phase's own run then finds it fresh (see
    // cargo_apple_staticlibs). The triple mirrors the phase's PLATFORM_NAME mapping.
    let triple = if physical {
        "aarch64-apple-ios"
    } else {
        "aarch64-apple-ios-sim"
    };
    cargo_ahead_of_xcodebuild(project, profile, &[triple], "uikit", "ios-uikit")?;
    status(
        "Building",
        &format!("{} (xcodebuild {configuration}, {sdk})", target.name),
    );
    let has_extensions =
        !crate::extensions::resolve(project, crate::extensions::Os::Ios)?.is_empty();
    let xcodebuild = || {
        let (mut cmd, runner) = crate::simulator::xcodebuild_runner()?;
        crate::ops::apply_determinism(&mut cmd);
        crate::ops::apply_xcode_hygiene(&mut cmd);
        cmd.current_dir(project.root.join("platform/ios"))
            .arg("-project")
            .arg(&xcodeproj)
            .args(runner)
            .args([
                "-configuration",
                configuration,
                "-sdk",
                sdk,
                "-arch",
                "arm64",
            ])
            .arg(format!("SYMROOT={}", symroot.display()))
            .arg(format!("DAY_BIN={}", day_bin.display()))
            .arg(apple_linker_setting(&project.root));
        // As on macOS: the cargo half runs in the xcode-backend process, which reads this.
        if let Some(setting) = crate::patch::day_src_setting() {
            cmd.arg(setting);
        }
        if let Some(setting) = crate::flavor::setting() {
            cmd.arg(setting);
        }
        if let Some(f) = &floor {
            // App extensions keep their own deployment target (extensions::cli_setting).
            cmd.arg(crate::extensions::cli_setting(
                "IPHONEOS_DEPLOYMENT_TARGET",
                f,
                has_extensions,
            ));
        }
        if physical {
            // Build unsigned and sign the bundle ourselves below. Letting xcodebuild sign means
            // choosing between two failures: `Automatic` mints its own "iOS Team Provisioning
            // Profile: *" wildcard, which carries neither this app's certificate nor its push
            // capability; `Manual` names our profile, but command-line settings reach every
            // target, and the SwiftPM package targets (Lottie, DayPieces) refuse a profile at all
            // ("does not support provisioning profiles"). Signing afterwards sidesteps both, and
            // takes the identity from the profile and the entitlements from the app within what
            // the profile grants, so the three can't disagree.
            cmd.arg("CODE_SIGNING_ALLOWED=NO")
                .arg("CODE_SIGNING_REQUIRED=NO");
        }
        cmd.arg("build");
        // Capture for the stale-bundle retry + failure distillation below; `run_capture` also
        // forwards the raw build log live under `--verbose`.
        crate::progress::task(crate::progress::Step::Xcode).capture(&mut cmd, "xcodebuild")
    };
    let mut out = xcodebuild()?;
    if !out.status.success() && is_stale_bundle_failure(&out) {
        // A SwiftPM package resource bundle landed in the wrong tree (stale/split build products).
        // Clear this target's build tree and retry once from clean; that heals the common case.
        status("Rebuilding", "ios-uikit (clearing stale build tree)");
        let _ = std::fs::remove_dir_all(&symroot);
        out = xcodebuild()?;
    }
    if !out.status.success() {
        // A device build that fails in the signing phase still leaves the assembled (unsigned)
        // bundle behind, and xcodebuild treats it as up to date next time, so the retry that
        // would have worked silently produces an unsigned app instead. Drop the product.
        if physical {
            let _ = std::fs::remove_dir_all(symroot.join(format!("{configuration}-{sdk}")));
        }
        return Err(format!("xcodebuild failed:\n{}", diagnose_xcodebuild(&out)));
    }
    // The Runner target's product bundle is named after the app's PRODUCT_NAME (per app), so locate
    // the single `.app` in the products dir rather than assuming a fixed name.
    let products = symroot.join(format!("{configuration}-{sdk}"));
    let app = product_bundle(&products, &apple_app_id(project, target.name))?;
    if physical {
        let p = prov.ok_or_else(|| {
            format!(
                "no installed provisioning profile covers {}. Create a development profile for \
                 that app id and install it (double-click the .mobileprovision), then retry.",
                apple_app_id(project, "ios-uikit")
            )
        })?;
        sign_ios_bundle(project, &app, &p, configuration)?;
    }
    Ok(BuildOutcome {
        target: target.name,
        artifact: app,
        seconds: start.elapsed().as_secs_f64(),
    })
}

/// Sign a device bundle against the profile that provisions it.
///
/// The signing identity is the certificate the profile lists (matched by SHA-1, so a machine
/// holding several development certificates picks the right one). The entitlements are the app's
/// own when it names a file, as Xcode would sign them, cut down to what the profile grants (a
/// signature can only claim those); with no file, the profile's own set.
fn sign_ios_bundle(
    project: &Project,
    app: &Path,
    prof: &InstalledProfile,
    configuration: &str,
) -> Result<(), String> {
    let tmp = std::env::temp_dir().join("day-ios-sign");
    let _ = std::fs::create_dir_all(&tmp);
    let plist = tmp.join("profile.plist");
    let out = Command::new("security")
        .args(["cms", "-D", "-i"])
        .arg(&prof.path)
        .arg("-o")
        .arg(&plist)
        .output()
        .map_err(|e| format!("security cms: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "could not decode {}: {}",
            prof.path.display(),
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }

    // The entitlements the signature will claim: the app's own file (`[signing.ios]
    // entitlements`, else the xcconfig's `CODE_SIGN_ENTITLEMENTS`) within what the profile
    // grants, or the profile's own set when the app names none (docs/packaging.md "iOS
    // entitlements").
    let ents = tmp.join("signing.entitlements");
    let granted = crate::sign::decoded_profile_entitlements(&plist)?;
    let app_ents = crate::sign::ios_app_entitlements(project, configuration)?;
    let signed = crate::sign::write_ios_signing_entitlements(
        &granted,
        app_ents.as_ref(),
        &apple_app_id(project, "ios-uikit"),
        &prof.name,
        &ents,
    )?;

    // What the app declares and what the profile grants have to agree. Catching it here beats
    // shipping an app to the device that silently cannot register for push.
    if ios_wants_push(project)? && !signed.contains_key("aps-environment") {
        return Err(match &app_ents {
            Some(a) if granted.contains_key("aps-environment") => format!(
                "Day.toml declares `notifications`, but {} does not claim aps-environment. Add \
                 `<key>aps-environment</key><string>$(DAY_APNS_ENVIRONMENT)</string>` to it.",
                a.path.display()
            ),
            _ => format!(
                "Day.toml declares `notifications`, but the profile {:?} does not grant \
                 aps-environment. Enable Push Notifications on the App ID for {} and regenerate \
                 the profile.",
                prof.name,
                apple_app_id(project, "ios-uikit")
            ),
        });
    }

    // The certificate to sign with: the first one the profile lists whose private key is in
    // this Mac's keychain. A team profile lists every member's certificates, most of them from
    // other machines, so the first entry is often one this Mac cannot sign with.
    let identities = Command::new("security")
        .args(["find-identity", "-v", "-p", "codesigning"])
        .output()
        .map_or_default(|o| String::from_utf8_lossy(&o.stdout).to_uppercase());
    let mut sha1 = None;
    for index in 0.. {
        let b64_path = tmp.join("signer.b64");
        let extracted = Command::new("plutil")
            .args([
                "-extract",
                &format!("DeveloperCertificates.{index}"),
                "raw",
                "-o",
            ])
            .arg(&b64_path)
            .arg(&plist)
            .output()
            .map_err(|e| format!("plutil: {e}"))?;
        if !extracted.status.success() {
            break;
        }
        let fingerprint = certificate_sha1(&b64_path, &tmp.join("signer.der"))?;
        if identities.contains(&fingerprint) {
            sha1 = Some(fingerprint);
            break;
        }
    }
    let sha1 = sha1.ok_or_else(|| {
        format!(
            "none of the certificates in the profile {:?} has its signing identity in this \
             Mac's keychain",
            prof.name
        )
    })?;

    std::fs::copy(&prof.path, app.join("embedded.mobileprovision"))
        .map_err(|e| format!("embedding the profile: {e}"))?;

    // App extensions first: each is its own signed bundle, with its own provisioning profile
    // and entitlements (docs/app-extensions.md, "Signing").
    sign_ios_extensions(project, app, &sha1, configuration, &tmp)?;

    // Inside-out: nested code must be signed before the bundle that contains it (§16.5).
    let mut nested: Vec<PathBuf> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(app.join("Frameworks")) {
        nested.extend(rd.flatten().map(|e| e.path()));
    }
    if let Ok(rd) = std::fs::read_dir(app) {
        nested.extend(
            rd.flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().and_then(|x| x.to_str()) == Some("bundle")),
        );
    }
    nested.sort();
    for item in &nested {
        run_logged(
            Command::new("codesign")
                .args(["--force", "--timestamp=none", "--sign", &sha1])
                .arg(item),
            &format!(
                "codesign {}",
                item.file_name().unwrap_or_default().to_string_lossy()
            ),
        )?;
    }
    status(
        "Signing",
        &format!(
            "{} ({})",
            app.file_name().unwrap_or_default().to_string_lossy(),
            prof.name
        ),
    );
    run_logged(
        Command::new("codesign")
            .args([
                "--force",
                "--timestamp=none",
                "--sign",
                &sha1,
                "--entitlements",
            ])
            .arg(&ents)
            .arg(app),
        "codesign (app)",
    )?;
    Ok(())
}

/// Sign every app extension embedded in a device build: its frameworks, then the extension with
/// the installed development profile that covers its bundle id and the entitlements Day staged
/// for it (cut down to what that profile grants). Signed with the app's identity: a device
/// accepts an extension only when it is signed by the same team as the app around it.
fn sign_ios_extensions(
    project: &Project,
    app: &Path,
    sha1: &str,
    configuration: &str,
    tmp: &Path,
) -> Result<(), String> {
    let exts = crate::extensions::resolve(project, crate::extensions::Os::Ios)?;
    for appex in crate::extensions::embedded(app) {
        let file = appex
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let bundle_id = crate::extensions::bundle_id_of(&appex)
            .ok_or_else(|| format!("{file} has no CFBundleIdentifier"))?;
        let prof = installed_profile(&bundle_id).ok_or_else(|| {
            format!(
                "no installed provisioning profile covers the app extension {bundle_id} \
                 ({file}). Register that app id, create a development profile for it, and \
                 install it (double-click the .mobileprovision), then retry."
            )
        })?;
        std::fs::copy(&prof.path, appex.join("embedded.mobileprovision"))
            .map_err(|e| format!("embedding the profile in {file}: {e}"))?;
        let decoded = tmp.join(format!("{file}.profile.plist"));
        let out = Command::new("security")
            .args(["cms", "-D", "-i"])
            .arg(&prof.path)
            .arg("-o")
            .arg(&decoded)
            .output()
            .map_err(|e| format!("security cms: {e}"))?;
        if !out.status.success() {
            return Err(format!(
                "could not decode {}: {}",
                prof.path.display(),
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
        let granted = crate::sign::decoded_profile_entitlements(&decoded)?;
        let own = crate::extensions::for_bundle(&exts, &appex).map(|r| {
            let settings = crate::sign::ios_app_entitlements(project, configuration)
                .ok()
                .flatten()
                .map_or_default(|e| e.settings);
            crate::sign::AppEntitlements {
                path: project.root.join(r.staged_entitlements()),
                settings,
            }
        });
        let ents = tmp.join(format!("{file}.entitlements"));
        crate::sign::write_ios_signing_entitlements(
            &granted,
            own.as_ref().filter(|e| e.path.is_file()),
            &bundle_id,
            &prof.name,
            &ents,
        )?;
        if let Ok(rd) = std::fs::read_dir(appex.join("Frameworks")) {
            let mut frameworks: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
            frameworks.sort();
            for item in frameworks {
                run_logged(
                    Command::new("codesign")
                        .args(["--force", "--timestamp=none", "--sign", sha1])
                        .arg(&item),
                    &format!(
                        "codesign {}",
                        item.file_name().unwrap_or_default().to_string_lossy()
                    ),
                )?;
            }
        }
        status("Signing", &format!("{file} ({})", prof.name));
        run_logged(
            Command::new("codesign")
                .args([
                    "--force",
                    "--timestamp=none",
                    "--sign",
                    sha1,
                    "--entitlements",
                ])
                .arg(&ents)
                .arg(&appex),
            &format!("codesign {file}"),
        )?;
    }
    Ok(())
}

/// Whether `artifact` still has to be installed on the simulator `udid`: true the first time
/// this process meets the pair, or when the artifact has been rebuilt since (its modification
/// time moved). Everything else is a relaunch of what is already there; see the caller for
/// why a reinstall is not free.
fn simulator_needs_install(udid: &str, artifact: &Path) -> bool {
    /// (simulator udid, artifact path, the artifact's modification time when installed).
    type Installed = (String, PathBuf, Option<std::time::SystemTime>);
    static INSTALLED: std::sync::OnceLock<std::sync::Mutex<Vec<Installed>>> =
        std::sync::OnceLock::new();
    let stamp = std::fs::metadata(artifact).and_then(|m| m.modified()).ok();
    let key = (udid.to_string(), artifact.to_path_buf(), stamp);
    let installed = INSTALLED.get_or_init(|| std::sync::Mutex::new(Vec::new()));
    let Ok(mut seen) = installed.lock() else {
        return true;
    };
    if seen.contains(&key) {
        return false;
    }
    seen.retain(|(u, a, _)| !(u == udid && a == artifact));
    seen.push(key);
    true
}

/// UDIDs of every currently-booted iOS simulator (`simctl list devices booted`). All simulators on
/// a given host share the host arch, so the one `aarch64-apple-ios-sim` build runs on each.
pub(crate) fn booted_sims() -> Vec<String> {
    let out = match Driver::host().list("booted", false).output() {
        Ok(o) if o.status.success() => o,
        _ => return Vec::new(),
    };
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter(|l| l.contains("(Booted)"))
        .filter_map(|l| {
            // The UDID is the parenthesized 36-char group before "(Booted)".
            l.split(['(', ')'])
                .map(str::trim)
                .find(|t| t.len() == 36 && t.split('-').count() == 5)
                .map(str::to_string)
        })
        .collect()
}

/// The booted simulator a call means when no launch named one.
pub(crate) fn current_sim() -> Option<String> {
    crate::ops::selected_ios_simulator()
        .map(str::to_string)
        .or_else(|| booted_sims().into_iter().next())
}

/// [`current_sim`] as a device argument. simctl has its own word for the booted simulator and
/// resolves it itself; x86Sim needs the device.
pub(crate) fn booted_for_driver() -> String {
    match Driver::host() {
        Driver::Simctl => "booted".into(),
        Driver::X86Sim => current_sim().unwrap_or_else(|| "booted".into()),
    }
}

/// How long one `simctl io … screenshot` may take. It answers in under a second; a simulator
/// that has stopped answering would otherwise hold a run for good.
const SIM_CAPTURE_LIMIT: Duration = Duration::from_mins(1);

fn simulator_capture_output(
    cmd: &mut Command,
    limit: Duration,
) -> Result<std::process::Output, String> {
    let mut run = || crate::ops::try_output_within(cmd, limit).map_err(|e| e.to_string());
    if let Some(out) = run()? {
        return Ok(out);
    }
    eprintln!("    (simctl screenshot timed out; retrying the current screen once)");
    run()?.ok_or_else(|| format!("no answer within {}s on either attempt", limit.as_secs()))
}

/// Capture a simulator's screen to `path` as a PNG.
///
/// A simulator with two displays (iPhone Duo: the cover display, and the one inside the fold)
/// makes `simctl` refuse the plain command: "Cannot choose between 2 displays. Specify one with
/// --display", followed by the list. The capture is then taken from the display it marks
/// `(primary)`, which is the cover display, the one a closed device shows. A simulator boots
/// closed and nothing scriptable opens it, so that is the display a headless run uses.
pub(crate) fn simulator_screenshot(udid: &str, path: &Path) -> Result<(), String> {
    let driver = Driver::host();
    driver.settle(udid, path);
    let capture = |display: Option<&str>| -> Result<(), String> {
        let mut cmd = driver.screenshot(udid, display, path);
        let out = simulator_capture_output(&mut cmd, SIM_CAPTURE_LIMIT)?;
        if out.status.success() {
            return Ok(());
        }
        Err(String::from_utf8_lossy(&out.stderr).into_owned())
    };
    let Err(refusal) = capture(None) else {
        return Ok(());
    };
    let again = match primary_display(&refusal) {
        Some(display) => capture(Some(&display)),
        None => Err(refusal),
    };
    // All of what `simctl` said, on one line: its output is captured here, and its reason is
    // what someone reading the log needs.
    again.map_err(|why| {
        let said: Vec<&str> = why.split_whitespace().collect();
        format!("{} screenshot failed: {}", driver.tool(), said.join(" "))
    })
}

/// The display to capture when `simctl` will not choose between several: the one its list marks
/// `(primary)`, in lines that read `--display=1  LCD (primary) 1398x2034`. `None` for any other
/// failure.
fn primary_display(stderr: &str) -> Option<String> {
    stderr.lines().find_map(|line| {
        let rest = line.trim().strip_prefix("--display=")?;
        let id = rest.split_whitespace().next()?;
        rest.contains("(primary)").then(|| id.to_string())
    })
}

/// Resolve `--ios-simulator` (a UDID or a device name) against the booted simulators.
///
/// Matching is restricted to booted devices: a name that exists but is shut down is a
/// clearer error than silently booting something the caller did not ask for, and booting is the
/// caller's decision (it takes tens of seconds and changes the state of their machine).
fn select_sim(booted: &[String], want: &str) -> Result<Vec<String>, String> {
    if booted.iter().any(|u| u.eq_ignore_ascii_case(want)) {
        return Ok(vec![want.to_string()]);
    }
    // Not a booted UDID; try it as a device name, which is what a human passes.
    let listing = Driver::host()
        .list("booted", false)
        .output()
        .map_err(|e| format!("simctl list: {e}"))?;
    let named: Vec<String> = String::from_utf8_lossy(&listing.stdout)
        .lines()
        .filter(|l| l.contains("(Booted)"))
        .filter(|l| {
            l.split_once('(')
                .is_some_and(|(name, _)| name.trim().eq_ignore_ascii_case(want))
        })
        .filter_map(|l| {
            l.split(['(', ')'])
                .map(str::trim)
                .find(|t| t.len() == 36 && t.split('-').count() == 5)
                .map(str::to_string)
        })
        .collect();
    if named.is_empty() {
        return Err(format!(
            "{want:?} is not a booted iOS simulator (booted: {}). Boot it first: \
             `day devices boot -t ios-uikit --device {want:?}`; a physical iPhone or iPad takes \
             --ios-device",
            if booted.is_empty() {
                "none".to_string()
            } else {
                booted.join(", ")
            }
        ));
    }
    Ok(named)
}

/// Physical iOS devices, from `devicectl`. A real device's UDID is 25 characters; simulators
/// report a 36-character GUID through the same list, which is the trap this filter exists for.
pub(crate) fn physical_ios_devices() -> Vec<(String, String)> {
    if Driver::host() == Driver::X86Sim {
        return Vec::new();
    }
    let tmp = std::env::temp_dir().join("day-devicectl-devices.json");
    let ok = Command::new("xcrun")
        .args(["devicectl", "list", "devices", "--json-output"])
        .arg(&tmp)
        .output()
        .is_ok_and(|o| o.status.success());
    if !ok {
        return Vec::new();
    }
    let Ok(text) = std::fs::read_to_string(&tmp) else {
        return Vec::new();
    };
    let Ok(json) = serde_json::from_str::<serde_json::Value>(&text) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for d in json["result"]["devices"].as_array().into_iter().flatten() {
        let udid = d["hardwareProperties"]["udid"].as_str().unwrap_or_default();
        let platform = d["hardwareProperties"]["platform"]
            .as_str()
            .unwrap_or_default();
        let name = d["deviceProperties"]["name"].as_str().unwrap_or_default();
        if platform == "iOS" && udid.len() == 25 {
            out.push((udid.to_string(), name.to_string()));
        }
    }
    out
}

/// Install and run on a physical device via `devicectl`. Logs are the device's, so unlike the
/// simulator path there is no stdout to pipe: the app is launched with its console attached.
fn launch_ios_device(
    project: &Project,
    outcome: &BuildOutcome,
    spec: &LaunchSpec,
) -> Result<std::thread::JoinHandle<i32>, String> {
    let bundle_id = apple_app_id(project, outcome.target);
    let devices = physical_ios_devices();
    if devices.is_empty() {
        return Err(
            "no physical iOS device is paired and reachable. Connect it (or bring it onto \
                    the same network for a wireless pair) and check `xcrun devicectl list devices`."
                .to_string(),
        );
    }
    // `--ios-device` may name either the UDID or the device name shown in Xcode.
    let (udid, name) = match spec.ios_device.as_deref() {
        None if devices.len() == 1 => devices[0].clone(),
        None => {
            return Err(format!(
                "several iOS devices are available — name one with --ios-device: {}",
                devices
                    .iter()
                    .map(|(_, n)| n.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        Some(want) => devices
            .iter()
            .find(|(u, n)| u.eq_ignore_ascii_case(want) || n.eq_ignore_ascii_case(want))
            .cloned()
            .ok_or_else(|| {
                format!(
                    "--ios-device {want:?} is not a paired iOS device (available: {})",
                    devices
                        .iter()
                        .map(|(_, n)| n.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            })?,
    };

    status("Installing", &format!("{} on {name}", outcome.target));
    // Captured, not streamed: devicectl narrates the install in a bullet list (bundleID,
    // installationURL, databaseUUID …) that says nothing a reader needs and looks nothing like
    // any other target's output. The status lines above and below say the same thing in Day's
    // voice; the detail is kept only to be shown if it fails.
    run_quiet(
        Command::new("xcrun")
            .args(["devicectl", "device", "install", "app", "--device", &udid])
            .arg(&outcome.artifact),
        &format!("devicectl install ({name})"),
        INSTALL_TIMEOUT,
    )?;

    status(
        "Launching",
        &format!("{} ({bundle_id}) on device {name}", outcome.target),
    );
    let mut launch = Command::new("xcrun");
    launch.args(devicectl_launch_args(&udid, &bundle_id, spec));
    if !spec.attached {
        run_logged_within(
            &mut launch,
            &format!("devicectl launch ({name})"),
            LAUNCH_TIMEOUT,
        )?;
        return Ok(std::thread::spawn(|| 0));
    }

    launch
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    let mut child = launch
        .spawn()
        .map_err(|e| format!("devicectl launch: {e}"))?;
    crate::signals::register_child(child.id());
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let label = outcome.target.to_string();
    Ok(std::thread::spawn(move || {
        let l2 = label.clone();
        let t1 = stdout.map(|s| stream_devicectl(label, LogStream::Out, s));
        let t2 = stderr.map(|s| stream_devicectl(l2, LogStream::Err, s));
        let code = child.wait().map_or(1, crate::ops::exit_code_of);
        if let Some(t) = t1 {
            let _ = t.join();
        }
        if let Some(t) = t2 {
            let _ = t.join();
        }
        code
    }))
}

/// [`stream_logs_labeled`] with devicectl's narration filtered out, so what reaches the
/// terminal is the app's output under the same `[target]` prefix every other platform uses.
/// devicectl interleaves its progress on the same stream as the app it launched, and those lines
/// are about devicectl, not about the app.
/// The argument vector for `xcrun devicectl device process launch`.
///
/// Split out so the order is testable: devicectl's grammar ends in a variadic
/// `[<command-line-arguments> ...]`, so every option must precede the bundle id. Placing them
/// after handed `--console` and the whole environment to the app as argv instead, which is why a
/// device launch printed nothing while the same app on a simulator streamed its logs fine.
fn devicectl_launch_args(udid: &str, bundle_id: &str, spec: &LaunchSpec) -> Vec<String> {
    let mut args: Vec<String> = ["devicectl", "device", "process", "launch", "--device", udid]
        .iter()
        .map(|s| (*s).to_string())
        .collect();
    if spec.attached {
        // Streams the app's own stdout/stderr back, the way `simctl launch --console` does.
        args.push("--console".into());
        // `--console` connects the standard streams only when the app is not already running, so
        // relaunching a live app would come back silent. The simulator path terminates first for
        // exactly this reason.
        args.push("--terminate-existing".into());
    }
    // One dictionary, not one flag per pair: `--environment-variables` takes a single JSON object
    // and a repeated option keeps only the last, which would drop every variable but one. Built
    // through serde rather than formatted by hand, so a value containing a quote stays valid JSON.
    let mut env = serde_json::Map::new();
    for (k, v) in &spec.envs {
        env.insert(k.clone(), serde_json::Value::String(v.clone()));
    }
    if let Some(loc) = &spec.locale {
        env.insert("DAY_LOCALE".into(), serde_json::Value::String(loc.clone()));
    }
    if !env.is_empty() {
        args.push("--environment-variables".into());
        args.push(serde_json::Value::Object(env).to_string());
    }
    args.push(bundle_id.to_string());
    args
}

fn stream_devicectl(
    label: String,
    stream: LogStream,
    src: impl std::io::Read + Send + 'static,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let mut failure: Vec<String> = Vec::new();
        for line in BufReader::new(src).lines().map_while(Result::ok) {
            let t = line.trim().to_string();
            // devicectl reports a failed launch as a nested tree of error domains, a dozen lines
            // whose useful content is one sentence. Buffer from the first ERROR: to the end of the
            // stream (devicectl exits after it) and summarize once, rather than relaying the tree.
            if !failure.is_empty() || t.starts_with("ERROR:") {
                failure.push(t);
                continue;
            }
            let noise = t.is_empty()
                || t.starts_with("Launched application with")
                || t.starts_with("Waiting for the application to terminate")
                || t.starts_with("App installed:")
                || t.starts_with('•')
                || t.starts_with("The app is now running")
                || t.starts_with("Application terminated");
            if !noise {
                emit_log(&label, stream, &line);
            }
        }
        if !failure.is_empty() {
            emit_log(
                &label,
                LogStream::Err,
                &summarize_devicectl_failure(&failure),
            );
        }
    })
}

/// One line for a devicectl failure tree. The locked screen is called out by name because it is
/// the common one and the remedy is not obvious from Apple's wording ("`RequestDenied`").
fn summarize_devicectl_failure(lines: &[String]) -> String {
    let joined = lines.join(" ");
    if joined.contains("could not be, unlocked")
        || joined.contains("BSErrorCodeDescription = Locked")
    {
        return "the device is locked — unlock it and run again (iOS will not launch an app onto \
                a locked screen)"
            .to_string();
    }
    // Otherwise Apple's own reason, which is the only line in the tree written for a human.
    for l in lines {
        if let Some(reason) = l.strip_prefix("NSLocalizedFailureReason = ") {
            return format!("launch failed: {}", reason.trim());
        }
    }
    lines.first().map_or_else(
        || "launch failed".to_string(),
        |l| l.trim_start_matches("ERROR: ").to_string(),
    )
}

// Build, profile selection and launch must use the same target-resolved identity.
fn apple_app_id(project: &Project, target: &str) -> String {
    project.manifest.resolve(target).id
}

pub fn launch_ios(
    project: &Project,
    outcome: &BuildOutcome,
    spec: &LaunchSpec,
) -> Result<std::thread::JoinHandle<i32>, String> {
    if spec.wants_ios_device() {
        return launch_ios_device(project, outcome, spec);
    }
    let bundle_id = apple_app_id(project, outcome.target);
    let driver = Driver::host();
    let sims = booted_sims();
    if sims.is_empty() {
        return Err(
            "no booted iOS simulator: `day devices list -t ios-uikit` names them, and \
             `day devices boot -t ios-uikit <id> --wait` starts one; a physical iPhone or iPad \
             takes --ios-device"
                .into(),
        );
    }
    // `--ios-simulator` narrows to one; without it every booted simulator gets the app.
    let sims = match spec.ios_simulator.as_deref() {
        Some(want) => select_sim(&sims, want)?,
        None => sims,
    };
    // Remember the resolved udid while we have it: the screenshot path runs later with no spec in
    // hand, and used to photograph whichever simulator booted first (crate::ops::selected_*).
    if let [only] = sims.as_slice() {
        crate::ops::remember_ios_simulator(only.clone());
        // Put the device on screen, so a launch onto an already-booted simulator is something you
        // can watch rather than something you have to go and find. One simulator only: a capture
        // sweep drives several at once and wants no windows opening over each other.
        crate::devices::show_simulator(only);
    }
    let multi = sims.len() > 1;
    let mut log_threads = Vec::new();
    for udid in &sims {
        // Install once per artifact per simulator for the life of this process. The capture
        // matrix launches one build several times over, and `simctl install` of an app that is
        // already installed migrates its data container, which rereads NSUserDefaults from
        // disk and drops whatever cfprefsd had not written out yet. `synchronize` does not make
        // the daemon write on the simulator (measured: three chip-mode writes in a scripted
        // run, the plist held the first; a relaunch without reinstall showed the last, and only
        // then did the plist follow). So a setting written late in one variant was gone by the
        // next (Day-Trader's iOS matrix, where the symbol one run removed was back for the
        // next). A plain terminate + launch keeps the container and the daemon's cache, and the
        // app reads what it last wrote.
        if simulator_needs_install(udid, &outcome.artifact) {
            run_logged_within(
                &mut driver.install(udid, &outcome.artifact),
                &format!("{} install ({udid})", driver.tool()),
                INSTALL_TIMEOUT,
            )?;
        } else {
            crate::ops::status(
                "Installed",
                &format!("already on {udid} from this run — relaunching without a reinstall"),
            );
        }
        // `--grant`: the simulator's TCC record for this bundle, set while the app is down
        // (`simctl privacy` kills a running app whose record it changes). Checked against the
        // service table before the build, so every grant here has a service.
        for g in &spec.grants {
            let Some(service) = crate::grant::simctl_service(g) else {
                continue;
            };
            status(
                "Granting",
                &format!("{} ({service}) to {bundle_id} on simulator {udid}", g.name),
            );
            run_quiet(
                &mut driver.grant(udid, service, &bundle_id),
                &format!("{} privacy grant {service} ({udid})", driver.tool()),
                LAUNCH_TIMEOUT,
            )?;
        }
        let _ = driver.terminate(udid, &bundle_id).status();
        let mut cmd = driver.launch(udid, &bundle_id, spec.attached);
        for (k, v) in &spec.envs {
            cmd.env(format!("SIMCTL_CHILD_{k}"), v);
        }
        if let Some(locale) = &spec.locale {
            cmd.env("SIMCTL_CHILD_DAY_LOCALE", locale);
        }
        status(
            "Launching",
            &format!("ios-uikit ({bundle_id}) on simulator {udid}"),
        );
        if spec.attached {
            cmd.stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped());
            let mut child = cmd
                .spawn()
                .map_err(|e| format!("{} launch: {e}", driver.tool()))?;
            crate::signals::register_child(child.id());
            if driver == Driver::X86Sim {
                // Ending x86Sim's console leaves the app running, so Ctrl-C has to stop the app
                // itself, as on a phone.
                let stop = driver.terminate(udid, &bundle_id);
                crate::signals::register_remote_stop(
                    std::iter::once(stop.get_program())
                        .chain(stop.get_args())
                        .map(|arg| arg.to_string_lossy().into_owned())
                        .collect(),
                );
            }
            let stdout = child.stdout.take();
            let stderr = child.stderr.take();
            // Multi-sim runs tag each stream with the UDID so the interleaved logs read apart.
            let (out_label, err_label) = if multi {
                (
                    format!("{}:{}", outcome.target, udid),
                    format!("{}:{}", outcome.target, udid),
                )
            } else {
                (outcome.target.to_string(), outcome.target.to_string())
            };
            log_threads.push(std::thread::spawn(move || {
                let t1 = stdout.map(|s| stream_logs_labeled(out_label, LogStream::Out, s));
                let t2 = stderr.map(|s| stream_logs_labeled(err_label, LogStream::Err, s));
                let code = child.wait().map_or(1, crate::ops::exit_code_of);
                if let Some(t) = t1 {
                    let _ = t.join();
                }
                if let Some(t) = t2 {
                    let _ = t.join();
                }
                code
            }));
        } else {
            run_logged_within(
                &mut cmd,
                &format!("{} launch ({udid})", driver.tool()),
                LAUNCH_TIMEOUT,
            )?;
        }
    }
    Ok(std::thread::spawn(move || {
        let mut code = 0;
        for t in log_threads {
            if let Ok(c) = t.join()
                && c != 0
                && code == 0
            {
                code = c;
            }
        }
        code
    }))
}

/// Like `ops::stream_logs` but with an owned label (so per-device threads can carry a serial/UDID).
fn stream_logs_labeled(
    label: String,
    stream: LogStream,
    src: impl std::io::Read + Send + 'static,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        for line in BufReader::new(src).lines().map_while(Result::ok) {
            emit_log(&label, stream, &line);
        }
    })
}

// ---------------------------------------------------------------------------
// android-material (gradle + adb): scaffold lands next; see gradle_backend_build
// ---------------------------------------------------------------------------

pub fn gradle_backend_build() -> Result<(), CliError> {
    // Invoked by the gradle scaffold with DAY_PROJECT_ROOT + DAY_PROFILE + DAY_OUT set.
    let root = match std::env::var("DAY_PROJECT_ROOT") {
        Ok(v) => PathBuf::from(v),
        Err(_) => {
            return Err(CliError::usage(
                "day gradle-backend: DAY_PROJECT_ROOT unset (run via the gradle scaffold)",
            ));
        }
    };
    let profile = match std::env::var("DAY_PROFILE").as_deref() {
        Ok("release") => Profile::Release,
        _ => Profile::Debug,
    };
    let out =
        std::env::var("DAY_OUT").map_or_else(|_| root.join("build/day/jniLibs"), PathBuf::from);
    let project = find_project(Some(&root))
        .map_err(|e| CliError::usage(format!("day gradle-backend: {e}")))?;
    build_android_so(&project, profile, &out, &android_build_abis()).map_err(CliError::build)
}

/// A connected Android device or emulator, with the ABI it runs (queried, not guessed:
/// an emulator matches the host arch, a phone is usually arm64, so we ask each one).
pub(crate) struct AndroidDevice {
    pub serial: String,
    pub abi: String,
}

/// `adb` with an optional device nav host (`-s <serial>`). Multi-device installs/launches must
/// pin the serial, or adb errors ("more than one device/emulator").
fn adb(serial: Option<&str>) -> Command {
    let mut c = Command::new(day_toolchain::adb_bin());
    if let Some(s) = serial {
        c.args(["-s", s]);
    }
    c
}

/// The device's API level (`ro.build.version.sdk`), or `None` when it cannot be read, which
/// the grant filter treats as "assume every entry applies".
fn android_sdk_level(serial: &str) -> Option<u32> {
    let out = adb(Some(serial))
        .args(["shell", "getprop", "ro.build.version.sdk"])
        .output()
        .ok()?;
    String::from_utf8_lossy(&out.stdout).trim().parse().ok()
}

/// Window titles AOSP gives the system dialogs a capture must never show: the ANR dialog
/// (`AppNotRespondingDialog`), the crash dialog (`AppErrorDialog`), and the "Viewing full screen"
/// hint a device shows the first time an app hides the system bars.
const ANR_DIALOG: &str = "Application Not Responding: ";
const CRASH_DIALOG: &str = "Application Error: ";
const FULL_SCREEN_HINT: &str = "ImmersiveModeConfirmation";

/// How long an ANR dialog gets to dismiss itself before [`clear_system_dialogs`] closes it.
const ANR_GRACE: Duration = Duration::from_secs(5);
/// The longest [`clear_system_dialogs`] waits before refusing a device capture.
const CLEAR_LIMIT: Duration = Duration::from_secs(30);
/// One `adb shell` probe's deadline, so a wedged emulator cannot hang a capture.
const PROBE_TIMEOUT: Duration = Duration::from_secs(20);

/// One `adb -s <serial> shell <command>`, trimmed. `None` when the command fails or times out.
fn adb_shell_text(serial: &str, command: &str) -> Option<String> {
    let out = crate::ops::run_capture_within(
        adb(Some(serial)).args(["shell", command]),
        &format!("adb shell {command} ({serial})"),
        PROBE_TIMEOUT,
    )
    .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// The window titles in `dumpsys window windows` lines such as
/// `  Window #8 Window{b2b653c u0 dev.daybrite.games/dev.daybrite.day.bridge.DayActivity}:`.
fn parse_window_titles(dump: &str) -> Vec<String> {
    dump.lines()
        .filter(|line| line.trim_start().starts_with("Window #"))
        .filter_map(|line| {
            let inner = line.split_once("Window{")?.1.rsplit_once('}')?.0;
            // `<hash> u<user> <title>`, and a dialog's title has spaces of its own.
            inner.splitn(3, ' ').nth(2).map(str::to_string)
        })
        .collect()
}

/// The titles in `titles` that belong to a system dialog.
fn system_dialogs(titles: &[String]) -> Vec<&str> {
    titles
        .iter()
        .map(String::as_str)
        .filter(|t| {
            t.starts_with(ANR_DIALOG) || t.starts_with(CRASH_DIALOG) || *t == FULL_SCREEN_HINT
        })
        .collect()
}

/// Every window the emulator lists, top first. `None` when adb could not ask.
fn android_window_titles(serial: &str) -> Option<Vec<String>> {
    // Filtered on the device: the full dump runs to hundreds of lines, and `--verbose` echoes
    // whatever comes back.
    adb_shell_text(serial, "dumpsys window windows | grep 'Window #'").and_then(|dump| {
        let titles = parse_window_titles(&dump);
        (!titles.is_empty()).then_some(titles)
    })
}

/// EMULATORS ONLY: the settings that keep system dialogs off an emulator's screen.
///
/// `hide_error_dialogs` is the standard test-device setting. A loaded host makes an emulated main
/// thread miss Android's hardcoded 5 s input-dispatch deadline, and the resulting "isn't
/// responding" dialog overlays the app, obscuring screenshots and blocking taps mid-walkthrough.
/// With the setting on, the system ends an unresponsive process without asking; the ANR itself
/// still lands in logcat. `immersive_mode_confirmations=confirmed` is what tapping "Got it" on the
/// "Viewing full screen" hint stores. A fresh AVD has never had that tap, so every page that hides
/// the system bars (Games Fair's boards) was captured under the hint. `WindowManager` observes both
/// settings, so a write takes effect at once and also removes a hint already on screen.
///
/// Never touched on a physical device (global, persistent settings); best-effort.
pub(crate) fn quiet_system_dialogs(serial: &str) {
    if !serial.starts_with("emulator-") {
        return;
    }
    let _ = adb_shell_text(serial, "settings put global hide_error_dialogs 1");
    let _ = adb_shell_text(
        serial,
        "settings put secure immersive_mode_confirmations confirmed",
    );
}

/// Verify the screen is free of system dialogs; on emulators, try dismissing them first.
/// Physical devices are inspected without changing settings or dismissing their dialogs.
/// Failed probes and cleanup timeouts refuse capture rather than accepting unknown pixels.
///
/// [`quiet_system_dialogs`] stops new dialogs; this handles one raised before those settings
/// landed. CI boots an emulator and installs onto it under the heaviest load of the run, and an
/// ANR dialog raised then stays over whatever comes to the front until its process recovers or
/// something closes it. A clear screen costs one filtered window listing.
///
/// Writing the settings removes the full-screen hint. The error dialogs close on the
/// `CLOSE_SYSTEM_DIALOGS` broadcast, which the shell may send, and closing an ANR dialog ends its
/// process (the dialog's own "Close app"; measured on an API 36 emulator). An ANR dialog also
/// dismisses itself once its process handles input again, so it gets [`ANR_GRACE`] to do that
/// first; a process still stuck after that is one `hide_error_dialogs` would have ended anyway.
/// When the process was SystemUI, the wait goes on until a new SystemUI has its status bar window
/// back, so the capture keeps the system bars.
pub(crate) fn clear_system_dialogs(serial: &str) -> Result<(), String> {
    let titles = android_window_titles(serial)
        .ok_or_else(|| format!("cannot verify system windows on {serial}"))?;
    let found = system_dialogs(&titles).join(", ");
    if found.is_empty() {
        return Ok(());
    }
    if !serial.starts_with("emulator-") {
        return Err(format!("system dialog on {serial}: {found}"));
    }
    quiet_system_dialogs(serial);
    let systemui = || adb_shell_text(serial, "pidof com.android.systemui");
    let systemui_before = system_dialogs(&titles)
        .iter()
        .any(|t| t.strip_prefix(ANR_DIALOG) == Some("com.android.systemui"))
        .then(systemui)
        .flatten();
    let started = Instant::now();
    let mut last_close: Option<Instant> = None;
    loop {
        std::thread::sleep(Duration::from_millis(250));
        let titles = android_window_titles(serial)
            .ok_or_else(|| format!("cannot verify system windows on {serial}"))?;
        let left = system_dialogs(&titles);
        let systemui_restarting = last_close.is_some()
            && systemui_before.as_deref().is_some_and(|before| {
                systemui().as_deref().is_none_or(|now| now == before)
                    || !titles.iter().any(|t| t == "StatusBar")
            });
        if left.is_empty() && !systemui_restarting {
            break;
        }
        let close_due = left.iter().any(|t| {
            t.starts_with(CRASH_DIALOG)
                || (t.starts_with(ANR_DIALOG) && started.elapsed() >= ANR_GRACE)
        });
        if close_due && last_close.is_none_or(|at| at.elapsed() >= ANR_GRACE) {
            let _ = adb_shell_text(
                serial,
                "am broadcast -a android.intent.action.CLOSE_SYSTEM_DIALOGS",
            );
            last_close = Some(Instant::now());
        }
        if started.elapsed() >= CLEAR_LIMIT {
            let what = if left.is_empty() {
                "SystemUI has not restarted".to_string()
            } else {
                format!("still showing {}", left.join(", "))
            };
            return Err(format!("{serial} {what} after {}s", CLEAR_LIMIT.as_secs()));
        }
    }
    status("Dismissed", &format!("{found} on {serial}"));
    Ok(())
}

/// A second check after screencap: never save a frame taken while a dialog appeared.
pub(crate) fn verify_android_capture(serial: &str) -> Result<(), String> {
    let titles = android_window_titles(serial)
        .ok_or_else(|| format!("cannot verify system windows after capture on {serial}"))?;
    let dialogs = system_dialogs(&titles);
    if dialogs.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "system dialog appeared during capture on {serial}: {}",
            dialogs.join(", ")
        ))
    }
}

/// Every device in `adb devices` in the `device` state, paired with its primary ABI
/// (`ro.product.cpu.abi`). `DAY_ANDROID_ABI`, when set, overrides the queried ABI for every device
/// (CI's KVM emulator leg pins `x86_64`); when it holds a list, the first entry is the per-device
/// override (a device runs one primary ABI; the full list matters to [`android_build_abis`]).
/// Empty when nothing is connected.
///
/// `--android-device`, else `ANDROID_SERIAL` (adb's device-selection variable), narrows the
/// list to that one device, so launches, installs, and dayscript sessions target it exclusively
/// when several are attached (the default remains all connected devices).
/// The simulator a launch names, when it names one, checked against the booted simulators.
pub(crate) fn check_ios_simulator(spec: &LaunchSpec) -> Result<(), String> {
    match spec.ios_simulator.as_deref() {
        Some(want) if !spec.wants_ios_device() => select_sim(&booted_sims(), want).map(|_| ()),
        _ => Ok(()),
    }
}

/// Every device `adb devices` lists, with its state (`device`, `unauthorized`, `offline`, …).
fn adb_device_states() -> Vec<(String, String)> {
    let Ok(out) = Command::new(day_toolchain::adb_bin())
        .arg("devices")
        .output()
    else {
        return Vec::new();
    };
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .skip(1) // "List of devices attached"
        .filter_map(|l| {
            let mut it = l.split_whitespace();
            Some((it.next()?.to_string(), it.next()?.to_string()))
        })
        .collect()
}

/// The serial a launch asks for: `--device` / `--android-device`, else `ANDROID_SERIAL`.
pub(crate) fn requested_android_serial(spec: &LaunchSpec) -> Option<String> {
    spec.android_device.clone().or_else(|| {
        std::env::var("ANDROID_SERIAL")
            .ok()
            .filter(|s| !s.is_empty())
    })
}

/// Why the Android device `serial` cannot be launched on, or `None` when it is connected and
/// ready. A device adb sees but cannot use is told apart from one it does not see at all,
/// because the fixes differ: accept a prompt on the phone, or connect it.
///
/// An emulator adb lists as `offline` gets the recovery an unanswering one gets before an install
/// ([`ensure_device_answers`]): a frozen guest drops to `offline` once adb gives up on it, and
/// refusing it here would turn the one restart that brings it back into a failed run.
pub(crate) fn android_device_problem(serial: &str) -> Option<String> {
    let states = adb_device_states();
    let problem = device_problem(serial, &states)?;
    let offline_emulator = serial.starts_with("emulator-")
        && states
            .iter()
            .any(|(s, state)| s == serial && state == "offline");
    if offline_emulator {
        return ensure_device_answers(serial).err();
    }
    Some(problem)
}

/// [`android_device_problem`] against a given `adb devices` listing.
fn device_problem(serial: &str, states: &[(String, String)]) -> Option<String> {
    match states.iter().find(|(s, _)| s == serial) {
        Some((_, state)) if state == "device" => None,
        Some((_, state)) => Some(format!(
            "Android device {serial:?} is connected but {state}: {}",
            match state.as_str() {
                "unauthorized" => "accept the USB debugging prompt on the device",
                "offline" => "reconnect it, or restart adb with `adb kill-server`",
                _ => "check `adb devices`",
            }
        )),
        None => {
            let ready: Vec<&str> = states
                .iter()
                .filter(|(_, state)| state == "device")
                .map(|(s, _)| s.as_str())
                .collect();
            Some(format!(
                "Android device {serial:?} is not connected (connected: {}; check `adb devices`)",
                if ready.is_empty() {
                    "none".to_string()
                } else {
                    ready.join(", ")
                }
            ))
        }
    }
}

pub(crate) fn android_devices() -> Vec<AndroidDevice> {
    // Narrowed to the device this run launched on, when it named one: the callers that take no
    // argument are the ones that run after the launch (dayscript forwarding, screenshots), and
    // an unnarrowed list there is how a forward reached a bystander phone.
    android_devices_for(crate::ops::selected_android_serial())
}

pub(crate) fn android_devices_for(want: Option<&str>) -> Vec<AndroidDevice> {
    let forced = std::env::var("DAY_ANDROID_ABI")
        .ok()
        .and_then(|v| parse_abi_list(&v).into_iter().next());
    let only = want.map(str::to_string).or_else(|| {
        std::env::var("ANDROID_SERIAL")
            .ok()
            .filter(|s| !s.is_empty())
    });
    let out = match Command::new(day_toolchain::adb_bin())
        .arg("devices")
        .output()
    {
        Ok(o) if o.status.success() => o,
        _ => return Vec::new(),
    };
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .skip(1) // "List of devices attached"
        .filter_map(|l| {
            let mut it = l.split_whitespace();
            let serial = it.next()?;
            if it.next() != Some("device") {
                return None; // skip offline/unauthorized
            }
            if let Some(want) = &only
                && serial != want
            {
                return None;
            }
            // Bounded: `adb devices` lists a frozen guest as `device`, and asking it anything
            // waits forever. An emulator that cannot say runs the host's architecture, which is
            // the guess that installs; the frozen guest is then met by the install's own probe.
            let abi = forced.clone().unwrap_or_else(|| {
                crate::ops::output_within(
                    Command::new(day_toolchain::adb_bin()).args([
                        "-s",
                        serial,
                        "shell",
                        "getprop",
                        "ro.product.cpu.abi",
                    ]),
                    Duration::from_secs(20),
                )
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| {
                    if serial.starts_with("emulator-") && cfg!(target_arch = "x86_64") {
                        "x86_64".into()
                    } else {
                        "arm64-v8a".into()
                    }
                })
            });
            Some(AndroidDevice {
                serial: serial.to_string(),
                abi,
            })
        })
        .collect()
}

/// The set of ABIs to build for. `DAY_ANDROID_ABI`, when set to a non-empty list, is
/// **authoritative**: exactly those ABIs are built, regardless of any connected device, so a
/// distribution `day pack` carries `lib/<abi>/` for every listed ABI (`arm64-v8a,x86_64`) even
/// while an emulator is attached (each ABI needs its rustup target, e.g.
/// `rustup target add x86_64-linux-android`). Otherwise the ABIs are the distinct ABIs of the
/// connected devices, or, with nothing connected (e.g. `day build` before the emulator boots),
/// the `arm64-v8a` default, so packaging still succeeds.
pub(crate) fn android_build_abis() -> Vec<String> {
    // An explicit `DAY_ANDROID_ABI` wins over device detection: setting it produces exactly that
    // ABI set (e.g. a dual-ABI pack) even when an emulator/device of a different ABI is connected.
    if let Ok(v) = std::env::var("DAY_ANDROID_ABI") {
        let mut abis = parse_abi_list(&v);
        abis.sort();
        abis.dedup();
        if !abis.is_empty() {
            return abis;
        }
    }
    let mut abis: Vec<String> = android_devices().into_iter().map(|d| d.abi).collect();
    abis.sort();
    abis.dedup();
    if abis.is_empty() {
        abis.push("arm64-v8a".into());
    }
    abis
}

/// Split a `DAY_ANDROID_ABI` value into ABIs: comma- and/or whitespace-separated, empties dropped
/// The Rust target an Android ABI compiles for, as cargo-ndk maps it; `None` for an ABI
/// neither knows.
fn android_abi_triple(abi: &str) -> Option<&'static str> {
    match abi {
        "arm64-v8a" => Some("aarch64-linux-android"),
        "armeabi-v7a" => Some("armv7-linux-androideabi"),
        "x86_64" => Some("x86_64-linux-android"),
        "x86" => Some("i686-linux-android"),
        _ => None,
    }
}

/// (`"arm64-v8a,x86_64"` and `"arm64-v8a x86_64"` both parse to two).
fn parse_abi_list(v: &str) -> Vec<String> {
    v.split([',', ' ', '\t'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

/// The Android API level the `.so` links against: the scaffold's `minSdk`, which the shared
/// Gradle plugin sets (`DayAndroidPlugin.MIN_SDK`, crates/day-toolkit-material/gradle-plugin). cargo-ndk
/// would otherwise link against its own default, API 21, three levels below the floor the APK
/// declares, so symbols the floor guarantees would still go through the older stubs.
pub(crate) const ANDROID_MIN_SDK: &str = "24";

/// Cross-compile the app cdylib for every ABI in `abis` into `out/<abi>/lib<name>.so` (one
/// `cargo ndk -t <abi> …` invocation covering them all).
fn build_android_so(
    project: &Project,
    profile: Profile,
    out: &Path,
    abis: &[String],
) -> Result<(), String> {
    let (cargo, bin) = rustup_cargo()?;
    // The std for every ABI cargo-ndk is about to build, added when missing.
    let triples: Vec<&str> = abis.iter().filter_map(|a| android_abi_triple(a)).collect();
    crate::ops::ensure_rust_targets(&triples)?;
    let name = project.manifest.app.name.clone();
    let ndk_home = find_ndk()?;
    let target_dir = crate::ops::build_root(project)
        .join("cargo/android-material")
        .join(profile.as_str());
    let mut cmd = Command::new(&cargo);
    cmd.current_dir(&project.root)
        .env(
            "PATH",
            format!(
                "{}:{}/.cargo/bin:{}",
                bin.display(),
                std::env::var("HOME").unwrap_or_default(),
                std::env::var("PATH").unwrap_or_default()
            ),
        )
        .env("CARGO_TARGET_DIR", &target_dir)
        .env("ANDROID_NDK_HOME", &ndk_home);
    crate::ops::apply_app_identity(&mut cmd, project, "android-material");
    crate::bridge::apply_staged(&mut cmd, project, "android-material");
    cmd.args(["ndk", "--platform", ANDROID_MIN_SDK]);
    for abi in abis {
        cmd.args(["-t", abi]);
    }
    // Stage the selected archive ourselves below. The cargo-ndk output path retained a
    // newer native archive when switching back to a cached Servo flavor.
    cmd
        // `rustc --crate-type cdylib` so the app lib's manifest can stay rlib-only (see the
        // `[lib]` note in the app Cargo.toml); produces the same `lib<name>.so` this expects.
        // `--features` = `material` + every standalone piece's `<pkg>/material` renderer feature (Tier
        // A.2), so the app needn't re-list per-piece features in its own Cargo.toml.
        .arg("rustc")
        .args([
            "-p",
            &name,
            "--lib",
            "--crate-type",
            "cdylib",
            "--no-default-features",
            "--features",
            &crate::ops::feature_selection(project, "material"),
        ]);
    // cargo-ndk starts another cargo process. Only arguments after the ndk
    // options reach cargo rustc, including the one-off --config patch.
    crate::patch::configure_cargo(&mut cmd, &project.root)?;
    if profile == Profile::Release {
        cmd.arg("--release");
    }
    run_logged(&mut cmd, "cargo ndk")?;

    // Drop any other `lib*.so` left in the ABI directories. Gradle packages this tree whole, so
    // a library from a previous name (the app's, before a rename or before its `[lib] name` was
    // pinned to `dayapp`) would keep riding along in every APK, ten megabytes of a library
    // nothing loads. Only same-named files are replaced by the build; the rest need clearing.
    //
    // Pruning by name rather than emptying the directory: an app built against an arm64 phone
    // and an x86 emulator accumulates one ABI per run, and those must survive each other.
    let built = format!("lib{}.so", project.lib_name());
    for abi in abis {
        let triple =
            android_abi_triple(abi).ok_or_else(|| format!("unsupported Android ABI {abi}"))?;
        let source = target_dir.join(triple).join(profile.as_str()).join(&built);
        stage_android_app_lib(&source, &out.join(abi).join(&built))?;
        let Ok(entries) = std::fs::read_dir(out.join(abi)) else {
            continue;
        };
        for path in entries.flatten().map(|e| e.path()) {
            #[expect(
                clippy::case_sensitive_file_extension_comparisons,
                reason = "Android loads native libraries by their exact lowercase `lib*.so` names"
            )]
            let is_other_lib = path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("lib") && n.ends_with(".so") && n != built);
            if is_other_lib {
                let _ = std::fs::remove_file(&path);
            }
        }
        stage_android_cxx(&ndk_home, out, abi, &built)?;
    }
    Ok(())
}

/// The selected flavor/profile is authoritative even when its cached artifact is older
/// than the file staged by the previous build. Never use destination freshness to choose it.
fn stage_android_app_lib(source: &Path, destination: &Path) -> Result<(), String> {
    let parent = destination
        .parent()
        .ok_or("Android staging path has no parent")?;
    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    std::fs::copy(source, destination).map_err(|e| format!("stage {}: {e}", source.display()))?;
    Ok(())
}

/// Copy the NDK C++ runtime only when the final app actually links it. Bundled C++ engines
/// can request the shared runtime without passing cargo-ndk's --link-libcxx-shared flag.
fn stage_android_cxx(ndk: &Path, out: &Path, abi: &str, built: &str) -> Result<(), String> {
    let app = std::fs::File::open(out.join(abi).join(built)).map_err(|e| e.to_string())?;
    let cache = object::read::ReadCache::new(app);
    let needs = match object::File::parse(&cache).map_err(|e| e.to_string())? {
        object::File::Elf32(file) => elf_needs_cxx(&file),
        object::File::Elf64(file) => elf_needs_cxx(&file),
        _ => return Err("Android app library is not ELF".into()),
    }
    .map_err(|e| e.clone())?;
    if !needs {
        return Ok(());
    }
    let triple = match abi {
        "arm64-v8a" => "aarch64-linux-android",
        "armeabi-v7a" => "arm-linux-androideabi",
        "x86" => "i686-linux-android",
        "x86_64" => "x86_64-linux-android",
        _ => return Err(format!("unsupported Android ABI {abi}")),
    };
    let prebuilt = ndk.join("toolchains/llvm/prebuilt");
    let runtime = std::fs::read_dir(&prebuilt)
        .map_err(|e| format!("{}: {e}", prebuilt.display()))?
        .filter_map(Result::ok)
        .map(|entry| {
            entry
                .path()
                .join("sysroot/usr/lib")
                .join(triple)
                .join("libc++_shared.so")
        })
        .find(|path| path.is_file())
        .ok_or_else(|| {
            format!(
                "app needs libc++_shared.so but it is missing in {} for {abi}",
                ndk.display()
            )
        })?;
    std::fs::copy(runtime, out.join(abi).join("libc++_shared.so"))
        .map_err(|e| format!("stage Android C++ runtime: {e}"))?;
    Ok(())
}

fn elf_needs_cxx<'data, Elf, R>(
    file: &object::read::elf::ElfFile<'data, Elf, R>,
) -> Result<bool, String>
where
    Elf: object::read::elf::FileHeader,
    R: object::read::ReadRef<'data>,
{
    use object::read::elf::Dyn;
    let endian = file.endian();
    let sections = file.elf_section_table();
    let Some((entries, strings_index)) = sections
        .dynamic(endian, file.data())
        .map_err(|e| e.to_string())?
    else {
        return Ok(false);
    };
    let strings = sections
        .strings(endian, file.data(), strings_index)
        .map_err(|e| e.to_string())?;
    for entry in entries {
        if entry.d_tag(endian) == object::elf::DT_NEEDED
            && let Some(index) = entry.val32(endian)
            && strings
                .get(index)
                .map_err(|()| "invalid ELF dynamic string")?
                == b"libc++_shared.so"
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The Android SDK root: `ANDROID_HOME`, else `ANDROID_SDK_ROOT`, else the platform default,
/// else the location Android Studio's settings record ([`day_toolchain::android_sdk_dir`]).
/// Shared with `day doctor` so its diagnosis matches what the build actually probes.
pub(crate) fn android_sdk_dir() -> PathBuf {
    // Shared lookup: ANDROID_HOME / ANDROID_SDK_ROOT, then the per-OS default install location
    // (docs/environment.md).
    day_toolchain::android_sdk_dir()
}

pub(crate) fn find_ndk() -> Result<PathBuf, String> {
    if let Ok(v) = std::env::var("ANDROID_NDK_HOME") {
        return Ok(PathBuf::from(v));
    }
    let sdk = android_sdk_dir();
    let ndk_dir = sdk.join("ndk");
    let mut versions: Vec<_> = std::fs::read_dir(&ndk_dir)
        .map_err(|_| "no Android NDK found (set ANDROID_NDK_HOME)")?
        .flatten()
        .map(|e| e.path())
        .collect();
    versions.sort();
    versions.pop().ok_or_else(|| "empty ndk dir".into())
}

pub fn build_android(
    project: &Project,
    target: &'static Target,
    profile: Profile,
    start: std::time::Instant,
) -> Result<BuildOutcome, String> {
    // 1) Rust .so, one per connected device's ABI (so an app built with an arm64 phone and an
    //    x86_64 emulator attached carries both). Also invoked by gradle's callback; building here
    //    keeps `day build` primary.
    let jni_out = project.root.join("build/day/jniLibs");
    let abis = android_build_abis();
    status(
        "Building",
        &format!("{} (cargo-ndk {})", target.name, abis.join(" ")),
    );
    build_android_so(project, profile, &jni_out, &abis)?;

    // Convey Day.toml identity/version to the Gradle scaffold (§17.5) on every build, so
    // applicationId/versionCode/versionName never go stale in the checked-in scaffold.
    crate::pack::android::write_app_properties(project)?;

    // 2) Discover standalone-piece Android contributions (own Java / Gradle deps) and stage them
    //    for the Gradle build to pick up; a piece ships its backend without editing Day.
    crate::pieces::write_android_manifest(project)?;

    // 3) Gradle assemble.
    let task = match profile {
        Profile::Release => "assembleRelease",
        Profile::Debug => "assembleDebug",
    };
    status("Building", &format!("{} (gradle {task})", target.name));
    let day_bin = std::env::current_exe().map_err(|e| e.to_string())?;
    let android_dir = crate::native_host::ensure_android(project)?;
    let mut cmd = Command::new(crate::pack::android::gradle_program(&android_dir));
    cmd.current_dir(&android_dir)
        .env("DAY_BIN", &day_bin)
        .env("DAY_PROJECT_ROOT", &project.root)
        .env("DAY_PROFILE", profile.as_str())
        .args([task, "--console=plain"]);
    // Gradle's own callbacks into `day` inherit this, the same way they inherit DAY_BIN.
    if let Some(dir) = crate::patch::day_src_dir() {
        cmd.env(crate::patch::DAY_SRC_DIR_ENV, dir);
    }
    crate::flavor::apply_env(&mut cmd);
    // Day narrates the phase and surfaces gradle's tail on failure, so gradle runs quiet by default.
    // `--verbose` drops `-q` so it emits its full build log, forwarded live by `run_capture`.
    if !crate::ops::verbose() {
        cmd.arg("-q");
    }
    // AGP 9's minimum is JDK 17, and Gradle 9.6 runs on 17…26 (the scaffold builds on all of them).
    // Respect the caller's JAVA_HOME (CI pins one via setup-java); default to a discovered 17+ JDK
    // when unset.
    if std::env::var_os("JAVA_HOME").is_none()
        && let Some(jdk) = day_toolchain::jdk_home()
    {
        cmd.env("JAVA_HOME", jdk);
    }
    // AGP finds the SDK through ANDROID_HOME or a `local.properties` only; it has no default. So
    // an SDK Day found by itself (the platform default, or where Android Studio's settings put
    // it) is invisible to Gradle unless it is passed on: the build stops with "SDK location not
    // found" after every native step already succeeded against that same SDK.
    if std::env::var_os("ANDROID_HOME").is_none() && std::env::var_os("ANDROID_SDK_ROOT").is_none()
    {
        cmd.env("ANDROID_HOME", android_sdk_dir());
    }
    // Bounded: a wedged gradle daemon (or a device query inside the build) must not hold the
    // job past the build ceiling.
    let mut attempt = 1;
    let out = loop {
        let out = crate::ops::run_capture_watched(
            &mut cmd,
            "gradle",
            Some(crate::ops::BUILD_TIMEOUT),
            crate::progress::task(crate::progress::Step::Gradle).watch(),
        )?;
        let failed_fetching = !out.status.success()
            && gradle_repository_hiccup(&format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            ));
        if !failed_fetching || attempt == GRADLE_FETCH_ATTEMPTS {
            break out;
        }
        // A repository that throttles or drops a download says nothing about the project.
        // Gradle keeps what it already fetched, so the next attempt asks only for the rest.
        let wait = std::time::Duration::from_secs(20 * u64::from(attempt));
        crate::ops::status(
            "Retrying",
            &format!(
                "gradle in {}s: a dependency download was refused or dropped (attempt {} of \
                 {GRADLE_FETCH_ATTEMPTS})",
                wait.as_secs(),
                attempt + 1
            ),
        );
        std::thread::sleep(wait);
        attempt += 1;
    };
    if !out.status.success() {
        if crate::ops::verbose() {
            // Full log already streamed live.
            return Err("gradle failed".into());
        }
        let text = String::from_utf8_lossy(&out.stderr);
        let tail: Vec<&str> = text.lines().rev().take(30).collect();
        return Err(format!(
            "gradle failed:\n{}",
            tail.into_iter().rev().collect::<Vec<_>>().join("\n")
        ));
    }
    let apk_name = match profile {
        Profile::Release => "app-release.apk",
        Profile::Debug => "app-debug.apk",
    };
    let apk_dir = android_dir
        .join("app/build/outputs/apk")
        .join(profile.as_str());
    // An unsigned release build is emitted as `app-release-unsigned.apk`; fall back to whatever
    // single .apk the build produced rather than assuming the signed name.
    let conventional = apk_dir.join(apk_name);
    let apk = if conventional.exists() {
        conventional
    } else {
        std::fs::read_dir(&apk_dir)
            .ok()
            .and_then(|entries| {
                entries
                    .flatten()
                    .map(|e| e.path())
                    .find(|p| p.extension().and_then(|x| x.to_str()) == Some("apk"))
            })
            .unwrap_or(conventional)
    };
    Ok(BuildOutcome {
        target: target.name,
        artifact: apk,
        seconds: start.elapsed().as_secs_f64(),
    })
}

pub fn launch_android(
    project: &Project,
    outcome: &BuildOutcome,
    spec: &LaunchSpec,
) -> Result<std::thread::JoinHandle<i32>, String> {
    // Match the identity written to Gradle, including platform/target overrides in a flavor.
    let app_id = project.manifest.resolve(outcome.target).id;
    // Checked again here, not only before the build: a phone can be unplugged in between.
    if let Some(problem) = requested_android_serial(spec)
        .as_deref()
        .and_then(android_device_problem)
    {
        return Err(problem);
    }
    let devices = android_devices_for(spec.android_device.as_deref());
    if devices.is_empty() {
        return Err("no Android device/emulator connected (check `adb devices`)".into());
    }
    // Same reason as the iOS arm above: pin what the later dayscript and capture steps address.
    if let [only] = devices.as_slice() {
        crate::ops::remember_android_serial(only.serial.clone());
    }
    // Install + launch on every connected device; the one APK already carries each device's ABI.
    let apk = crate::sign::android_launch_apk(&outcome.artifact)?;
    let mut log_threads = Vec::new();
    for dev in &devices {
        // Before the install, the heaviest step a loaded emulator sees (quiet_system_dialogs).
        quiet_system_dialogs(&dev.serial);
        ensure_device_answers(&dev.serial)?;
        status(
            "Installing",
            &format!("{} on {}", outcome.target, dev.serial),
        );
        install_apk(&dev.serial, &apk)?;
        // `--grant`: mark the runtime permissions on the freshly installed package. After the
        // install, since `pm grant` wants the package present, and before the start, so the
        // app's first `status` already reads granted. `-r` installs keep the marks, so a later
        // relaunch of the same build does not prompt either.
        if !spec.grants.is_empty() {
            let sdk = android_sdk_level(&dev.serial);
            for g in &spec.grants {
                for name in crate::grant::android_permissions(g, sdk) {
                    status(
                        "Granting",
                        &format!("{} ({name}) to {app_id} on {}", g.name, dev.serial),
                    );
                    run_quiet(
                        adb(Some(&dev.serial)).args(["shell", "pm", "grant", &app_id, name]),
                        &format!("pm grant {name} ({})", dev.serial),
                        LAUNCH_TIMEOUT,
                    )?;
                }
            }
        }
        // A still-running instance would just be foregrounded by `am start`, keeping the old
        // run's engine port, theme, and locale (its views were created under the previous
        // configuration). Force-stop first so every launch is a fresh process reading this run's
        // extras, mirroring the OHOS launcher.
        run_quiet(
            adb(Some(&dev.serial)).args(["shell", "am", "force-stop", &app_id]),
            &format!("am force-stop ({})", dev.serial),
            LAUNCH_TIMEOUT,
        )?;
        // A dialog raised before those settings landed (during boot or the install) would
        // otherwise sit over the app for the whole run.
        if let Err(error) = clear_system_dialogs(&dev.serial) {
            status("Warning", &error);
        }
        // DAY_THEME must be in effect before the activity inflates: the manifest handles the
        // uiMode config change itself (no recreation), so an in-app UiModeManager flip leaves the
        // already-resolved window theme in the old scheme. Setting the device night mode first
        // (exactly what the system dark-mode toggle does) lets Material DayNight resolve the
        // whole theme coherently from the first frame.
        if let Some(theme) = spec
            .envs
            .iter()
            .find(|(k, _)| k == "DAY_THEME")
            .map(|(_, v)| v)
        {
            let night = match theme.as_str() {
                "dark" => Some("yes"),
                "light" => Some("no"),
                _ => None,
            };
            if let Some(night) = night {
                // Only set on an actual change, and give the system a moment to finish: the
                // config-change ripple is asynchronous, so an immediate `am start` can still
                // inflate the window under the old mode (views built moments later then resolve
                // in the new one: a half-themed screen).
                let cur = adb(Some(&dev.serial))
                    .args(["shell", "cmd", "uimode", "night"])
                    .output()
                    .ok()
                    .map_or_default(|o| String::from_utf8_lossy(&o.stdout).to_lowercase());
                if !cur.contains(&format!(": {night}")) {
                    run_logged_within(
                        adb(Some(&dev.serial)).args(["shell", "cmd", "uimode", "night", night]),
                        &format!("uimode night {night} ({})", dev.serial),
                        LAUNCH_TIMEOUT,
                    )?;
                    std::thread::sleep(std::time::Duration::from_millis(1500));
                }
            }
        }
        // adb shell joins args into one device-shell command line, so extras must be shell-quoted.
        let mut cmd = adb(Some(&dev.serial));
        cmd.args([
            "shell",
            "am",
            "start",
            "-n",
            &format!("{app_id}/dev.daybrite.day.bridge.DayActivity"),
        ]);
        for (k, v) in &spec.envs {
            let quoted = format!("'{}'", v.replace('\'', ""));
            if k == "AUTODRIVE" {
                cmd.args(["--es", "day.autodrive", &quoted]);
            } else {
                cmd.args(["--es", &format!("day.env.{k}"), &quoted]);
            }
        }
        if let Some(locale) = &spec.locale {
            cmd.args(["--es", "day.locale", &format!("'{locale}'")]);
        }
        status(
            "Launching",
            &format!(
                "android-material ({app_id}) on {} ({})",
                dev.serial, dev.abi
            ),
        );
        run_quiet(
            &mut cmd,
            &format!("am start ({})", dev.serial),
            LAUNCH_TIMEOUT,
        )?;
        if spec.attached {
            // Ctrl-C must take the app on the device down with it, the way it takes a desktop
            // app down. Nothing else can: the app is not a child of this process, so the signal
            // handler's pid kills reach only the log pump.
            //
            // Attached only. `--detach` means `day` exits and the app carries on, so registering
            // a stop there would be arming a teardown against the very thing the flag asks for.
            crate::signals::register_remote_stop(
                [
                    day_toolchain::adb_bin(),
                    "-s".into(),
                    dev.serial.clone(),
                    "shell".into(),
                    "am".into(),
                    "force-stop".into(),
                    app_id.clone(),
                ]
                .to_vec(),
            );
            // One-device runs keep the bare `[android-material]` prefix; multi-device runs append
            // the serial so the interleaved log streams read apart.
            let label = if devices.len() > 1 {
                format!("{}:{}", outcome.target, dev.serial)
            } else {
                outcome.target.to_string()
            };
            log_threads.push(stream_logcat(dev.serial.clone(), app_id.clone(), label));
        }
    }
    // The returned handle joins every device's log pump; its exit code is the first non-zero.
    Ok(std::thread::spawn(move || {
        let mut code = 0;
        for t in log_threads {
            if let Ok(c) = t.join()
                && c != 0
                && code == 0
            {
                code = c;
            }
        }
        code
    }))
}

/// The `adb logcat` clients streaming an app's output.
///
/// A pump never ends on its own: `logcat --pid` keeps reading after the pid it filters has
/// died, and the interrupt path was the only thing that killed it. So a matrix run
/// (`--locales`/`--themes`) carried the previous variant's reader across the next variant's
/// install and launch, until that launch's `logcat -c` kicked it off logd: the kicked reader
/// prints `read: unexpected EOF!`, the clear reports `failed to clear the 'main' log`, and the
/// first lines of the new run can be lost. Whoever ends the app ends its pump
/// ([`stop_logcat_pumps`]), which is what the runner's between-variant terminate does, so the
/// next install meets adbd with no stale session of ours open.
static LOGCAT_PUMPS: std::sync::Mutex<Vec<u32>> = std::sync::Mutex::new(Vec::new());

/// End every running logcat pump: the apps they followed are being stopped, and the next
/// launch starts its own.
pub(crate) fn stop_logcat_pumps() {
    let pumps = LOGCAT_PUMPS
        .lock()
        .map_or_default(|mut p| std::mem::take(&mut *p));
    for pid in pumps {
        crate::signals::kill_child(pid);
    }
}

/// A device that answers a trivial shell command within a few seconds, after one reconnect if
/// it must, and for an emulator `day devices boot` started, after a restart if even that fails.
/// An `adb install` against an adbd that has stopped answering blocks for its whole budget and
/// prints nothing; minutes of silence in CI are a worse failure than one sentence now, and a
/// reconnect is the fix the sentence would suggest anyway.
fn ensure_device_answers(serial: &str) -> Result<(), String> {
    const PROBE: Duration = Duration::from_secs(20);
    let probe = || {
        run_quiet(
            adb(Some(serial)).args(["shell", "echo", "day"]),
            &format!("adb probe ({serial})"),
            PROBE,
        )
    };
    if probe().is_ok() {
        return Ok(());
    }
    status(
        "Warning",
        &format!("{serial} is not answering adb; reconnecting before the install"),
    );
    let _ = run_quiet(
        adb(Some(serial)).args(["reconnect"]),
        "adb reconnect",
        PROBE,
    );
    let _ = run_quiet(
        adb(Some(serial)).args(["wait-for-device"]),
        "adb wait-for-device",
        Duration::from_secs(60),
    );
    let silent = match probe() {
        Ok(()) => return Ok(()),
        Err(e) => e,
    };
    // Still silent after the reconnect: the guest itself has stopped, which nothing on the adb
    // side undoes. One a run booted comes back from a restart, as a person would restart it; the
    // run then carries on from this install instead of losing every variant still to come.
    let restarted = crate::devices::restart_emulator(serial);
    if restarted.is_ok() && probe().is_ok() {
        return Ok(());
    }
    let after = match restarted {
        Ok(()) => " even after a restart".to_string(),
        Err(why) => format!(", and it was not restarted: {why}"),
    };
    Err(format!(
        "Android device {serial:?} is not answering adb ({}){after} — restart adb \
         (`adb kill-server`) or the emulator, then run again",
        silent.trim_end()
    ))
}

/// One `adb install` attempt's budget. An install of the showcase takes seven seconds on a CI
/// emulator, and the failure this guards against is not a slow install but one that never
/// returns: the API 24 emulator job hung here on a run's third to sixteenth install, with the
/// client printing nothing until killed. Short enough that the retry below still fits inside
/// what one [`INSTALL_TIMEOUT`] used to spend on a single silent wait.
const INSTALL_ATTEMPT: Duration = Duration::from_secs(180);

/// The API level whose streamed install is not used at all. Every hang [`INSTALL_ATTEMPT`]
/// records came from the API 24 emulator, and in one CI run 21 of its 22 reinstalls spent the
/// whole budget before the retry: 63 minutes, which ran the job out of its time. An install that
/// pushes the APK first has finished in a few seconds on that image every time, on the first
/// attempt and on the retry alike. Later levels stream reliably and skip the second copy.
const PUSH_INSTALL_API: u32 = 24;

/// Whether a device at this API level gets the APK pushed before the package manager runs,
/// from the first attempt. An unreadable level streams, as every other level does.
fn installs_by_push(sdk: Option<u32>) -> bool {
    sdk == Some(PUSH_INSTALL_API)
}

/// Install the APK, once more without streaming after a reconnect if the first attempt hung.
///
/// A wedged attempt is told from a failed one by its error: the deadline message names the
/// timeout, and only that case gets the reconnect and the retry — a real `pm install` failure
/// (a signature mismatch, say) is reported as it always was. A responsive shell does not
/// prove the streaming package-install channel is healthy: API 24 has hung on both attempts
/// even after `echo` succeeded. The retry pushes the APK before invoking the package manager,
/// and so does the first attempt on [`PUSH_INSTALL_API`].
fn install_apk(serial: &str, apk: &Path) -> Result<(), String> {
    let push = installs_by_push(android_sdk_level(serial));
    let attempt = |no_streaming| {
        run_quiet(
            &mut apk_install_command(serial, apk, push || no_streaming),
            &format!("adb install ({serial})"),
            INSTALL_ATTEMPT,
        )
    };
    install_apk_with(serial, attempt, || {
        let _ = run_quiet(
            adb(Some(serial)).args(["reconnect"]),
            "adb reconnect",
            Duration::from_secs(20),
        );
        ensure_device_answers(serial)
    })
}

fn install_apk_with(
    serial: &str,
    mut attempt: impl FnMut(bool) -> Result<(), String>,
    reconnect: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    let Err(first) = attempt(false) else {
        return Ok(());
    };
    if !crate::ops::is_timeout_message(&first) {
        return Err(first);
    }
    status(
        "Warning",
        &format!("{first}; reconnecting {serial} and installing once more without streaming"),
    );
    reconnect()?;
    attempt(true)
}

fn apk_install_command(serial: &str, apk: &Path, no_streaming: bool) -> Command {
    let mut cmd = adb(Some(serial));
    cmd.args(["install", "-r"]);
    if no_streaming {
        cmd.arg("--no-streaming");
    }
    cmd.arg(apk);
    cmd
}

/// Stream one device's app logs (day-toolkit-material's `redirect_stdio_to_logcat` routes the app's
/// stdout/stderr into logcat under tag `Day`). `-v tag` prefixes each line with `<prio>/Day:`;
/// map the priority to a stream (I→stdout/blue, E/W/F→stderr/yellow) and re-prefix with `label`.
///
/// Both spellings of the tag are allowed through because logcat tag filters are case-sensitive.
/// day-toolkit-material logged under `day` until it was renamed `Day` for branding, and this filter kept
/// asking for `day`, which silenced every app line on Android while every other platform kept
/// streaming. Accepting both means neither a stale installed app nor another rename can take the
/// console away again.
fn stream_logcat(serial: String, app_id: String, label: String) -> std::thread::JoinHandle<i32> {
    std::thread::spawn(move || {
        let pid = (0..20)
            .find_map(|_| {
                let p = adb(Some(&serial))
                    .args(["shell", "pidof", "-s", &app_id])
                    .output()
                    .ok()
                    .map_or_default(|o| String::from_utf8_lossy(&o.stdout).trim().to_string());
                if p.is_empty() {
                    std::thread::sleep(std::time::Duration::from_millis(250));
                    None
                } else {
                    Some(p)
                }
            })
            .unwrap_or_default();
        if pid.is_empty() {
            emit_log(
                &label,
                LogStream::Err,
                "app pid not found; logs unavailable",
            );
            return 1;
        }
        // Clear this device's backlog so we only stream this run's output.
        let _ = adb(Some(&serial)).args(["logcat", "-c"]).status();
        let mut child = match adb(Some(&serial))
            .args([
                "logcat", "--pid", &pid, "-v", "tag", "Day:V", "day:V", "*:S",
            ])
            .stdout(Stdio::piped())
            .spawn()
        {
            Ok(c) => c,
            Err(e) => {
                emit_log(&label, LogStream::Err, &format!("adb logcat: {e}"));
                return 1;
            }
        };
        crate::signals::register_child(child.id());
        if let Ok(mut pumps) = LOGCAT_PUMPS.lock() {
            pumps.push(child.id());
        }
        if let Some(out) = child.stdout.take() {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                let (prio, msg) = match line.split_once(':') {
                    Some((head, rest)) => {
                        (head.trim().chars().next().unwrap_or('I'), rest.trim_start())
                    }
                    None => ('I', line.as_str()),
                };
                let stream = if prio == 'E' || prio == 'F' || prio == 'W' {
                    LogStream::Err
                } else {
                    LogStream::Out
                };
                emit_log(&label, stream, msg);
            }
        }
        let code = child.wait().map_or(0, crate::ops::exit_code_of);
        if let Ok(mut pumps) = LOGCAT_PUMPS.lock() {
            pumps.retain(|pid| *pid != child.id());
        }
        crate::signals::forget_child(child.id());
        code
    })
}

#[cfg(all(test, unix))]
mod logcat_pump_tests {
    use super::*;

    /// Stopping the pumps ends the clients and empties the registry, so the next launch's
    /// `logcat -c` and install meet an adbd with no stale sessions.
    #[test]
    fn stopping_the_pumps_kills_their_clients() {
        let mut child = Command::new("sleep")
            .arg("60")
            .spawn()
            .expect("spawn sleep");
        crate::signals::register_child(child.id());
        LOGCAT_PUMPS.lock().unwrap().push(child.id());
        stop_logcat_pumps();
        assert!(LOGCAT_PUMPS.lock().unwrap().is_empty());
        let status = child.wait().expect("wait");
        assert!(!status.success(), "the client should have been signaled");
    }
}

#[cfg(test)]
mod abi_tests {
    use super::{android_build_abis, device_problem, devicectl_launch_args, parse_abi_list};
    use crate::ops::LaunchSpec;
    use std::sync::Mutex;

    #[test]
    fn apk_install_timeout_retries_without_streaming_after_reconnect() {
        let calls = std::cell::RefCell::new(Vec::new());
        super::install_apk_with(
            "emulator-test",
            |no_streaming| {
                calls
                    .borrow_mut()
                    .push(if no_streaming { "push" } else { "default" });
                if no_streaming {
                    Ok(())
                } else {
                    Err("adb install did not finish within 180s and was killed".into())
                }
            },
            || {
                calls.borrow_mut().push("reconnect");
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(*calls.borrow(), ["default", "reconnect", "push"]);
    }

    #[test]
    fn api_24_pushes_the_apk_from_the_first_attempt() {
        assert!(super::installs_by_push(Some(24)));
        assert!(!super::installs_by_push(Some(25)));
        assert!(!super::installs_by_push(Some(36)));
        assert!(!super::installs_by_push(None));
        let args = |no_streaming| {
            super::apk_install_command("emulator-test", std::path::Path::new("a.apk"), no_streaming)
                .get_args()
                .map(|a| a.to_string_lossy().into_owned())
                .collect::<Vec<_>>()
        };
        assert!(args(true).iter().any(|a| a == "--no-streaming"));
        assert!(!args(false).iter().any(|a| a == "--no-streaming"));
    }

    #[test]
    fn apk_install_preserves_package_errors_without_retry() {
        let mut attempts = 0;
        let error = super::install_apk_with(
            "emulator-test",
            |_| {
                attempts += 1;
                Err("INSTALL_FAILED_UPDATE_INCOMPATIBLE".into())
            },
            || panic!("a package error must not reconnect"),
        )
        .unwrap_err();
        assert_eq!(attempts, 1);
        assert_eq!(error, "INSTALL_FAILED_UPDATE_INCOMPATIBLE");
    }

    #[test]
    fn apple_launch_uses_the_platform_override() {
        let manifest = crate::meta::parse_manifest(
            r#"schema = 1
[app]
id = "org.example.default"
targets = ["ios-uikit", "macos-appkit"]
[app.ios]
id = "org.example.Legacy-iOS"
[app.macos]
id = "org.example.Legacy-Mac"
"#,
            "[package]\nname='demo'\nversion='1.0.0'\n",
            None,
        )
        .unwrap();
        let project = crate::meta::Project {
            root: std::env::temp_dir(),
            manifest,
        };
        let spec = LaunchSpec {
            locale: None,
            envs: vec![],
            attached: true,
            ios_device: None,
            ios_simulator: None,
            android_device: None,
            ohos_device: None,
            grants: Vec::new(),
        };
        let ios = super::apple_app_id(&project, "ios-uikit");
        assert_eq!(ios, "org.example.Legacy-iOS");
        assert_eq!(
            super::apple_app_id(&project, "macos-appkit"),
            "org.example.Legacy-Mac"
        );
        let args = devicectl_launch_args("device", &ios, &spec);
        assert_eq!(args.last().unwrap(), "org.example.Legacy-iOS");
        assert!(!args.iter().any(|a| a == "org.example.default"));
    }

    /// Every devicectl option must precede the bundle id.
    ///
    /// devicectl's usage ends in `[<command-line-arguments> ...]`, so the first positional closes
    /// the option list and everything after it becomes argv for the app. That silently swallowed
    /// `--console`: the app launched, devicectl returned immediately, and a device run printed
    /// nothing while the same app on a simulator streamed normally.
    #[test]
    fn devicectl_options_precede_the_bundle_id() {
        let spec = LaunchSpec {
            locale: Some("fr".into()),
            envs: vec![
                ("DAY_LOG".into(), "trace".into()),
                ("WITH_QUOTE".into(), "a\"b".into()),
            ],
            attached: true,
            ios_device: None,
            ios_simulator: None,
            android_device: None,
            ohos_device: None,
            grants: Vec::new(),
        };
        let args = devicectl_launch_args("UDID-1", "dev.daybrite.app", &spec);

        let bundle = args
            .iter()
            .position(|a| a == "dev.daybrite.app")
            .expect("bundle id");
        assert_eq!(
            bundle,
            args.len() - 1,
            "the bundle id must be LAST: {args:?}"
        );
        for opt in [
            "--console",
            "--terminate-existing",
            "--environment-variables",
        ] {
            let at = args
                .iter()
                .position(|a| a == opt)
                .unwrap_or_else(|| panic!("{opt} missing"));
            assert!(at < bundle, "{opt} must precede the bundle id: {args:?}");
        }

        // One dictionary carrying every variable; a repeated option would keep only the last.
        assert_eq!(
            args.iter()
                .filter(|a| *a == "--environment-variables")
                .count(),
            1,
            "environment must be one JSON object: {args:?}"
        );
        let json: serde_json::Value =
            serde_json::from_str(&args[args.len() - 2]).expect("valid JSON");
        assert_eq!(json["DAY_LOG"], "trace");
        assert_eq!(json["DAY_LOCALE"], "fr");
        assert_eq!(
            json["WITH_QUOTE"], "a\"b",
            "values are escaped, not hand-formatted"
        );
    }

    /// A detached launch has nothing to stream to, so it neither attaches nor kills a live app.
    #[test]
    fn a_detached_device_launch_does_not_take_the_console() {
        let spec = LaunchSpec {
            locale: None,
            envs: Vec::new(),
            attached: false,
            ios_device: None,
            ios_simulator: None,
            android_device: None,
            ohos_device: None,
            grants: Vec::new(),
        };
        let args = devicectl_launch_args("UDID-1", "dev.daybrite.app", &spec);
        assert!(!args.iter().any(|a| a == "--console"), "{args:?}");
        assert!(
            !args.iter().any(|a| a == "--terminate-existing"),
            "{args:?}"
        );
        assert_eq!(args.last().unwrap(), "dev.daybrite.app");
    }

    /// Serialize `DAY_ANDROID_ABI` mutation (`set_var` is unsafe under concurrency in edition 2024).
    static ENV_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn abi_list_parses_commas_spaces_and_empties() {
        assert_eq!(parse_abi_list("arm64-v8a"), vec!["arm64-v8a"]);
        assert_eq!(
            parse_abi_list("arm64-v8a,x86_64"),
            vec!["arm64-v8a", "x86_64"]
        );
        assert_eq!(
            parse_abi_list("arm64-v8a x86_64"),
            vec!["arm64-v8a", "x86_64"]
        );
        assert_eq!(
            parse_abi_list(" arm64-v8a , x86_64 "),
            vec!["arm64-v8a", "x86_64"]
        );
        assert_eq!(parse_abi_list(""), [] as [std::string::String; 0]);
        assert_eq!(parse_abi_list(" , "), [] as [std::string::String; 0]);
    }

    #[test]
    fn a_named_android_device_must_be_connected_and_ready() {
        let states = [
            ("emulator-5556".to_string(), "device".to_string()),
            ("R5CT".to_string(), "unauthorized".to_string()),
            ("0A1B".to_string(), "offline".to_string()),
        ];
        assert_eq!(device_problem("emulator-5556", &states), None);
        let missing = device_problem("19091FDF600BAY", &states).unwrap();
        assert!(missing.contains("not connected"), "{missing}");
        assert!(missing.contains("connected: emulator-5556;"), "{missing}");
        let prompt = device_problem("R5CT", &states).unwrap();
        assert!(
            prompt.contains("unauthorized") && prompt.contains("USB debugging"),
            "{prompt}"
        );
        let offline = device_problem("0A1B", &states).unwrap();
        assert!(offline.contains("offline"), "{offline}");
        let none = device_problem("x", &[]).unwrap();
        assert!(none.contains("connected: none;"), "{none}");
    }

    #[test]
    fn day_mdc_abi_overrides_connected_devices() {
        let _g = ENV_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // When set, the override is authoritative and short-circuits device detection (so this
        // test never touches adb): exactly the listed ABIs are built, deduped and sorted.
        // SAFETY: env access is serialized by ENV_LOCK and the var is restored before returning.
        unsafe { std::env::set_var("DAY_ANDROID_ABI", "x86_64,arm64-v8a,x86_64") };
        assert_eq!(android_build_abis(), vec!["arm64-v8a", "x86_64"]);
        // SAFETY: as above; ENV_LOCK is still held.
        unsafe { std::env::set_var("DAY_ANDROID_ABI", "x86_64") };
        assert_eq!(android_build_abis(), vec!["x86_64"]);
        // SAFETY: as above; ENV_LOCK is still held.
        unsafe { std::env::remove_var("DAY_ANDROID_ABI") };
    }
}

#[cfg(test)]
mod simulator_capture_tests {
    use super::primary_display;

    #[cfg(unix)]
    #[test]
    fn a_stalled_capture_retries_the_same_command_once() {
        use std::{fs, process::Command, time::Duration};

        let marker = std::env::temp_dir().join(format!("day-sim-capture-{}", std::process::id()));
        let run = |script: &str| {
            fs::write(&marker, "").unwrap();
            let mut cmd = Command::new("sh");
            cmd.args(["-c", script, "capture"]).arg(&marker);
            super::simulator_capture_output(&mut cmd, Duration::from_millis(500))
        };
        let recovered = run("if [ ! -s \"$1\" ]; then echo 1 >> \"$1\"; exec sleep 10; fi; echo 2 >> \"$1\"; echo image").unwrap();
        assert!(recovered.status.success());
        assert_eq!(recovered.stdout, b"image\n");
        assert_eq!(fs::read_to_string(&marker).unwrap(), "1\n2\n");
        assert!(run("echo x >> \"$1\"; exec sleep 10").is_err());
        assert_eq!(fs::read_to_string(&marker).unwrap(), "x\nx\n");
        assert!(!run("echo x >> \"$1\"; exit 2").unwrap().status.success());
        assert_eq!(fs::read_to_string(&marker).unwrap(), "x\n");
        fs::remove_file(marker).unwrap();
    }

    #[test]
    fn the_primary_display_is_read_from_the_refusal() {
        // What `simctl io … screenshot` printed for an iPhone Duo on a hosted runner (2026-11-28).
        let refusal = "An error was encountered processing the command \
(domain=NSPOSIXErrorDomain, code=22):
Cannot choose between 2 displays. Specify one with --display:
    --display=3  LCD-1 (primary-1) 2007x2853
    --display=1  LCD (primary) 1398x2034
Invalid argument
";
        assert_eq!(primary_display(refusal).as_deref(), Some("1"));
        assert_eq!(primary_display("Invalid device: 0000"), None);
        assert_eq!(primary_display(""), None);
    }
}

#[cfg(test)]
mod system_dialog_tests {
    use super::{parse_window_titles, system_dialogs};

    /// The listing's shape as an API 36 emulator printed it with an ANR dialog up: property lines
    /// in between, and titles that carry spaces of their own.
    #[test]
    fn finds_system_dialogs_in_the_window_listing() {
        let dump = [
            "  Window #0 Window{25d9ae6 u0 ScreenDecorOverlayBottom}:",
            "    mViewVisibility=0x4 mHaveFrame=true mObscured=false",
            "  Window #1 Window{7d0c1e2 u0 Application Not Responding: com.android.systemui}:",
            "    isVisible=true",
            "  Window #2 Window{ff64abb u0 StatusBar}:",
            "  Window #3 Window{1a2b3c4 u10 Application Error: dev.daybrite.games}:",
            "  Window #4 Window{5e6f708 u0 ImmersiveModeConfirmation}:",
            "  Window #5 Window{b2b653c u0 dev.daybrite.games/dev.daybrite.day.bridge.DayActivity}:",
            "  Window #6 Window{9a8b7c6 u0 dev.example/dev.example.ImmersiveModeConfirmationActivity}:",
        ]
        .join("\n");
        let titles = parse_window_titles(&dump);
        assert_eq!(
            titles,
            [
                "ScreenDecorOverlayBottom",
                "Application Not Responding: com.android.systemui",
                "StatusBar",
                "Application Error: dev.daybrite.games",
                "ImmersiveModeConfirmation",
                "dev.daybrite.games/dev.daybrite.day.bridge.DayActivity",
                "dev.example/dev.example.ImmersiveModeConfirmationActivity",
            ]
        );
        assert_eq!(
            system_dialogs(&titles),
            [
                "Application Not Responding: com.android.systemui",
                "Application Error: dev.daybrite.games",
                "ImmersiveModeConfirmation",
            ]
        );
        assert_eq!(system_dialogs(&parse_window_titles("")), [] as [&str; 0]);
    }
}

#[cfg(test)]
mod xcode_setting_tests {
    use super::{apple_linker_setting, xcode_list_item};

    /// Xcode splits a list setting at whitespace, so the linker's `-oso_prefix` path has to be one
    /// quoted element, or a project under `Day Project Root/` hands the linker three arguments.
    #[test]
    fn a_project_path_with_spaces_is_one_quoted_linker_argument() {
        let dir = std::env::temp_dir().join(format!("day xcode setting {}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let root = std::fs::canonicalize(&dir).expect("canonical path");
        assert!(root.display().to_string().contains(' '));

        let setting = apple_linker_setting(&dir);
        let quoted = xcode_list_item(&format!("-Wl,-oso_prefix,{}/", root.display()));
        assert_eq!(
            setting,
            format!("OTHER_LDFLAGS=$(inherited) {quoted} -Wl,-objc_stubs_small")
        );
        assert!(quoted.starts_with('"') && quoted.ends_with('"'), "{quoted}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn list_items_escape_quotes_and_backslashes() {
        assert_eq!(xcode_list_item("plain"), "\"plain\"");
        assert_eq!(xcode_list_item("a \"b\" c\\d"), "\"a \\\"b\\\" c\\\\d\"");
    }
}

#[cfg(test)]
mod prepare_ios_tests {
    use super::prepare_ios;
    use crate::meta::Project;

    #[test]
    fn plist_lookup_uses_only_the_current_runner_layout() {
        let root = std::env::temp_dir().join(format!("day-ios-plist-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let project = Project {
            root: root.clone(),
            manifest: crate::meta::parse_manifest(
                "schema = 1\n[app]\nid = 'dev.test.plist'\n",
                "[package]\nname = 'plist'\nversion = '0.1.0'\n",
                None,
            )
            .unwrap(),
        };
        let old = root.join("platform/ios/DayApp/Info.plist");
        std::fs::create_dir_all(old.parent().unwrap()).unwrap();
        std::fs::write(old, "synthetic obsolete plist fixture").unwrap();
        assert!(super::ios_info_plist(&project).is_none());
        let current = root.join("platform/ios/Runner/Info.plist");
        std::fs::create_dir_all(current.parent().unwrap()).unwrap();
        std::fs::write(&current, "synthetic Runner plist fixture").unwrap();
        assert_eq!(super::ios_info_plist(&project), Some(current));
        std::fs::remove_dir_all(root).unwrap();
    }

    /// The iOS staging step stages the glyph catalog's inputs itself, from a tree nothing has
    /// built yet. `day pack` reaches `prepare_ios` without `ops::build`, so a catalog written
    /// from a vector cache only a build had left behind shipped an app with its glyphs, or
    /// without them, depending on what had run in the tree before (2026-09).
    #[test]
    fn stages_the_vector_glyphs_it_catalogs_without_a_prior_build() {
        let root = std::env::temp_dir().join(format!("day-prepare-ios-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let manifest = crate::meta::parse_manifest(
            r#"schema = 1
[app]
id = "dev.test.glyphs"
title = "Glyphs"
targets = ["ios-uikit"]
"#,
            "[package]\nname = 'glyphs'\nversion = '0.1.0'\n",
            None,
        )
        .expect("manifest");
        let project = Project {
            root: root.clone(),
            manifest,
        };
        let write = |rel: &str, text: &str| {
            let path = root.join(rel);
            std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
            std::fs::write(&path, text).expect("write");
        };
        write(
            "Cargo.toml",
            "[package]\nname = 'glyphs'\nversion = '0.1.0'\n[features]\nuikit = []\n",
        );
        write("src/lib.rs", "");
        write(
            "resource/vectors/tab_home.svg",
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M4 4h16v16H4z"/></svg>"#,
        );

        prepare_ios(&project).expect("prepare_ios");

        let catalog = root.join("build/day/ios/DayPieces/Sources/DayPieces/Media.xcassets");
        assert!(
            catalog.join("tab_home.imageset/tab_home.svg").is_file(),
            "the glyph is not in the catalog: {}",
            catalog.display()
        );
        assert!(
            crate::resources::vector_fallback_dir(&project, "uikit").is_dir(),
            "the uikit fallback root was not staged"
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}

#[cfg(all(test, unix))]
mod apple_build_tool_tests {
    use super::apple_build_path;
    use std::{ffi::OsStr, path::Path};
    #[test]
    fn dependency_tools_are_explicit_and_keep_rust_first() {
        let actual = apple_build_path(
            Path::new("/fixture/rust/bin"),
            "/fixture/home",
            Some(OsStr::new("/fixture/python/bin:/fixture/llvm/bin")),
        );
        let paths: Vec<_> = std::env::split_paths(&actual).collect();
        assert_eq!(
            paths,
            [
                "/fixture/rust/bin",
                "/fixture/home/.cargo/bin",
                "/fixture/python/bin",
                "/fixture/llvm/bin",
                "/usr/bin",
                "/bin",
                "/usr/sbin",
                "/sbin"
            ]
            .map(std::path::PathBuf::from)
        );
        let default = apple_build_path(Path::new("/fixture/rust/bin"), "/fixture/home", None);
        assert!(!default.to_string_lossy().contains("python"));
    }
}

#[cfg(test)]
mod apple_link_root_tests {
    use super::{apple_link_root, apple_response_quoted, stage_apple_link_response};
    #[test]
    fn selective_loading_rejects_universal_inputs_before_scanning_or_writing() {
        // Synthetic paths need not exist: validation must precede archive scanning and IO.
        let inputs = ["fixture-arm64.a".into(), "fixture-x86_64.a".into()];
        let error = stage_apple_link_response(std::path::Path::new("fixture.a"), &inputs, true)
            .unwrap_err();
        assert!(error.contains("single architecture"));
        assert!(error.contains("architecture-specific symbol roots"));
    }
    #[test]
    fn default_loading_replaces_stale_selective_flags_without_scanning_symbols() {
        let root = std::env::temp_dir().join(format!("day archive,policy {}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let archive = root.join("libdayapp.a");
        let response = root.join("dayapp-link.rsp");
        // Synthetic invalid archive proves the default path does not use symbol heuristics.
        std::fs::write(&archive, b"fixture, not a Mach-O archive").unwrap();
        std::fs::write(&response, "-Wl,-u,_stale_fixture\n").unwrap();
        stage_apple_link_response(&archive, std::slice::from_ref(&archive), false).unwrap();
        let args = std::fs::read_to_string(&response).unwrap();
        // The expected spelling escapes a Windows temp path's separators, as the file does.
        assert_eq!(
            args,
            format!(
                "-Xlinker -force_load -Xlinker {}\n",
                apple_response_quoted(&archive)
            )
        );
        // Default loading must remain available for universal archives too.
        stage_apple_link_response(&archive, &[archive.clone(), archive.clone()], false).unwrap();
        assert_eq!(std::fs::read_to_string(&response).unwrap(), args);
        assert!(stage_apple_link_response(&archive, std::slice::from_ref(&archive), true).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn keeps_registrations_and_ffi_without_forcing_bundled_c_objects() {
        assert!(apple_link_root(true, "__linkme123", "__Rrenderer"));
        assert!(apple_link_root(true, "__linkm2123", "__Rdupcheck"));
        assert!(apple_link_root(true, "__mod_init_func", "__Rresource_ctor"));
        assert!(apple_link_root(true, "__text", "_day_main"));
        assert!(apple_link_root(true, "__text", "_DayView_fixture"));
        assert!(!apple_link_root(true, "__text", "__Rordinary_rust"));
        assert!(!apple_link_root(false, "__text", "_LZ4_compress"));
    }
}

#[cfg(test)]
mod android_cxx_tests {
    use super::*;

    // Minimal synthetic ELF64: null, dynamic, and string-table sections. The runtime name
    // exists even in the no-dependency fixture, so a raw byte search would fail this test.
    fn fixture(needs_runtime: bool) -> Vec<u8> {
        let mut bytes = vec![0; 64 + 3 * 64 + 32];
        let strings = b"\0libc++_shared.so\0";
        bytes.extend(strings);
        bytes[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
        let put16 =
            |b: &mut Vec<u8>, at, value: u16| b[at..at + 2].copy_from_slice(&value.to_le_bytes());
        let put32 =
            |b: &mut Vec<u8>, at, value: u32| b[at..at + 4].copy_from_slice(&value.to_le_bytes());
        let put64 =
            |b: &mut Vec<u8>, at, value: u64| b[at..at + 8].copy_from_slice(&value.to_le_bytes());
        put16(&mut bytes, 16, 3); // ET_DYN
        put16(&mut bytes, 18, 183); // AArch64
        put32(&mut bytes, 20, 1);
        put64(&mut bytes, 40, 64); // section table
        put16(&mut bytes, 52, 64);
        put16(&mut bytes, 58, 64);
        put16(&mut bytes, 60, 3);
        put16(&mut bytes, 62, 2);
        put32(&mut bytes, 128 + 4, object::elf::SHT_DYNAMIC.0);
        put64(&mut bytes, 128 + 24, 256);
        put64(&mut bytes, 128 + 32, 32);
        put32(&mut bytes, 128 + 40, 2);
        put64(&mut bytes, 128 + 56, 16);
        put32(&mut bytes, 192 + 4, object::elf::SHT_STRTAB.0);
        put64(&mut bytes, 192 + 24, 288);
        put64(&mut bytes, 192 + 32, strings.len() as u64);
        put64(
            &mut bytes,
            256,
            if needs_runtime {
                object::elf::DT_NEEDED.0 as u64
            } else {
                object::elf::DT_SONAME.0 as u64
            },
        );
        put64(&mut bytes, 264, 1);
        bytes
    }

    #[test]
    fn switching_flavors_replaces_a_newer_staged_library_with_the_selected_cached_one() {
        let root = std::env::temp_dir().join(format!("day-material-flavor-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let selected = root.join("cached-servo.so");
        let staged = root.join("jni/libapp.so");
        std::fs::write(&selected, fixture(true)).unwrap();
        let old = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1);
        std::fs::File::options()
            .write(true)
            .open(&selected)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(old))
            .unwrap();
        std::fs::create_dir_all(staged.parent().unwrap()).unwrap();
        std::fs::write(&staged, fixture(false)).unwrap();
        assert!(std::fs::metadata(&staged).unwrap().modified().unwrap() > old);
        stage_android_app_lib(&selected, &staged).unwrap();
        let bytes = std::fs::read(staged).unwrap();
        let file =
            object::read::elf::ElfFile64::<object::Endianness>::parse(bytes.as_slice()).unwrap();
        assert!(
            elf_needs_cxx(&file).unwrap(),
            "staging retained the native flavor instead of Servo"
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn stages_only_an_actual_dynamic_cxx_dependency_and_requires_the_runtime() {
        let root = std::env::temp_dir().join(format!("day-material-cxx-{}", std::process::id()));
        let ndk = root.join("ndk");
        let out = root.join("out");
        let lib = out.join("arm64-v8a/libfixture.so");
        let runtime = ndk.join("toolchains/llvm/prebuilt/fixture/sysroot/usr/lib/aarch64-linux-android/libc++_shared.so");
        std::fs::create_dir_all(lib.parent().unwrap()).unwrap();
        std::fs::create_dir_all(runtime.parent().unwrap()).unwrap();
        std::fs::write(&lib, fixture(false)).unwrap();
        stage_android_cxx(&ndk, &out, "arm64-v8a", "libfixture.so").unwrap();
        assert!(!out.join("arm64-v8a/libc++_shared.so").exists());
        std::fs::write(&lib, fixture(true)).unwrap();
        assert!(stage_android_cxx(&ndk, &out, "arm64-v8a", "libfixture.so").is_err());
        std::fs::write(&runtime, b"synthetic runtime bytes").unwrap();
        stage_android_cxx(&ndk, &out, "arm64-v8a", "libfixture.so").unwrap();
        assert_eq!(
            std::fs::read(out.join("arm64-v8a/libc++_shared.so")).unwrap(),
            b"synthetic runtime bytes"
        );
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[cfg(test)]
mod macos_usage_tests {
    use super::*;

    #[test]
    fn the_macos_host_gets_the_macos_columns_keys() {
        let root = std::env::temp_dir().join(format!("day-macos-usage-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("platform/macos/Runner")).unwrap();
        std::fs::write(
            root.join("Day.toml"),
            "schema = 1\n[app]\nid = \"dev.example.app\"\ntargets = [\"macos-appkit\"]\n\
             [permissions]\ncamera = \"Take a photo.\"\nlocation-when-in-use = \"Show where you \
             are.\"\nmotion = \"Count steps.\"\n",
        )
        .unwrap();
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"app\"\nversion = \"1.0.0\"\n",
        )
        .unwrap();
        let plist = root.join("platform/macos/Runner/Info.plist");
        std::fs::write(
            &plist,
            include_str!("../templates/app/platform/macos/Runner/Info.plist"),
        )
        .unwrap();
        let project = crate::meta::find_project(Some(&root)).unwrap();
        sync_macos_usage_descriptions(&project).unwrap();
        let keys = crate::plist::read_string_keys(&std::fs::read_to_string(&plist).unwrap());
        assert_eq!(
            keys.get("NSCameraUsageDescription").map(String::as_str),
            Some("Take a photo.")
        );
        // macOS reads the older location key too.
        assert!(keys.contains_key("NSLocationUsageDescription"));
        assert!(keys.contains_key("NSLocationWhenInUseUsageDescription"));
        // CoreMotion is iOS-only, so the motion reason has no macOS key.
        assert!(!keys.contains_key("NSMotionUsageDescription"));
        // A second sync changes nothing, which keeps Xcode's incremental build warm.
        let before = std::fs::read_to_string(&plist).unwrap();
        sync_macos_usage_descriptions(&project).unwrap();
        assert_eq!(std::fs::read_to_string(&plist).unwrap(), before);
        std::fs::remove_dir_all(root).unwrap();
    }
}

/// How many times a Gradle build is started when a dependency download fails for a reason that
/// is the repository's, not the project's.
const GRADLE_FETCH_ATTEMPTS: u32 = 3;

/// Whether a failed Gradle run stopped on a repository throttling or dropping a download: Maven
/// Central answers hosted runners with 429 in bursts, and a 5xx or a reset is the same story.
/// A missing artifact (404) or a version that does not exist is the project's own mistake and is
/// not retried.
fn gradle_repository_hiccup(output: &str) -> bool {
    let output = output.to_ascii_lowercase();
    [
        "received status code 429",
        "received status code 500",
        "received status code 502",
        "received status code 503",
        "received status code 504",
        "read timed out",
        "connect timed out",
        "connection reset",
        "remote host terminated the handshake",
    ]
    .iter()
    .any(|reason| output.contains(reason))
}

#[cfg(test)]
mod gradle_retry_tests {
    use super::gradle_repository_hiccup;

    #[test]
    fn a_throttled_or_dropped_download_is_retried() {
        for output in [
            "> Could not GET 'https://repo.maven.apache.org/maven2/com/airbnb/android/lottie/6.6.0/lottie-6.6.0.aar'. Received status code 429 from server: Too Many Requests",
            "Could not GET 'https://dl.google.com/x.pom'. Received status code 503 from server: Service Unavailable",
            "> Read timed out",
            "java.net.SocketException: Connection reset",
        ] {
            assert!(gradle_repository_hiccup(output), "{output}");
        }
    }

    #[test]
    fn a_missing_artifact_or_a_compile_error_is_not() {
        for output in [
            "Could not GET 'https://repo.maven.apache.org/maven2/a/b/1.0/b-1.0.pom'. Received status code 404 from server: Not Found",
            "> Could not find com.example:missing:9.9.9.",
            "e: file:///src/Main.kt:3:5 Unresolved reference: nope",
        ] {
            assert!(!gradle_repository_hiccup(output), "{output}");
        }
    }
}
