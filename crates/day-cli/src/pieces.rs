// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

//! Standalone-piece backend discovery (docs/extending.md). External piece crates (e.g.
//! `day-piece-searchfield`) declare their per-toolkit backend contributions in `Cargo.toml` under
//! `[package.metadata.day.<toolkit>]`; the Day CLI reads them from `cargo metadata` and folds them
//! into the native build, so a piece carries both its front-end (Rust) and its backend (Java /
//! Gradle deps / …) without touching the core Day crates.
//!
//! Android contract (`[package.metadata.day.android]`):
//! ```toml
//! java = ["platform/android/java"]                 # dirs or single files (rel. to the crate) → Gradle java srcDirs
//! res = ["platform/android/res"]                   # dirs (rel. to the crate) → Gradle res srcDirs
//! gradle-dependencies = ["g:a:v", …]      # → the app module's dependencies { }
//! gradle-repositories = ["https://…", …]  # → extra Maven repos
//! permissions = ["android.permission.INTERNET", …]  # → <uses-permission>s merged into the manifest
//! proguard = ["platform/android/proguard-rules.pro"]  # → R8 keep rules for classes native code reaches by name
//! manifest-components = ["platform/android/components.xml"]  # → <receiver>/<service>/… merged into <application>
//! ```
//! A `java` entry naming one `.java` or `.kt` file (`src/DayFoo.java`, beside the crate's Rust) is
//! linked into `build/day/android/piece-java/<package path>/`, a generated source root that joins
//! the directories ([`link_java_files`]).
//! The resolved contributions are written to `build/day/android/day-pieces.json`, which Day's Gradle
//! plugin (`crates/day-toolkit-material/gradle-plugin`, staged into `build/day/android/gradle-plugin`) reads
//! generically (loops over the lists; no per-piece Gradle edits, ever).
//! Permissions additionally go into a generated manifest overlay (`day-pieces-manifest.xml`) that the
//! plugin registers with every app variant, so AGP merges them into the app manifest.
//!
//! iOS contract (`[package.metadata.day.ios]`):
//! ```toml
//! swift = ["platform/ios/swift"]                 # dirs (rel. to the crate) of Swift shim sources
//! swift-packages = [                    # SwiftPM package dependencies to link
//!   { url = "https://…", from = "1.0.0", products = ["Foo"] },
//! ]
//! ```
//! Xcode is not script-driven like Gradle, so instead the CLI generates a local SwiftPM package at
//! `build/day/ios/DayPieces`; its `Package.swift` lists every piece's `swift-packages` as
//! dependencies and compiles every piece's staged Swift shims. The app's checked-in `.xcodeproj`
//! depends on that one local package (the iOS analog of the Gradle scaffold), so adding an iOS piece
//! is pure `Cargo.toml` data; the `.xcodeproj` is never edited.
//!
//! HarmonyOS contract (`[package.metadata.day.ohos]`):
//! ```toml
//! ets = ["platform/harmony/ets"]                    # dirs (rel. to the crate) of ArkTS sources
//! ```
//! For components that exist only in ArkTS (the ArkUI C node API cannot construct a `Web` at all).
//! Hvigor compiles ArkTS only from inside the module, so these stage into the project itself
//! (`entry/src/main/ets/daypieces/<crate>/`, gitignored) beside a generated `DayPieces.ets` whose
//! `registerDayPieces(uiContext)` the checked-in host page calls once, so adding an ArkTS piece is
//! pure `Cargo.toml` data too. Each declared dir needs an `Index.ets` exporting a `DayPieceModule`.

use std::collections::HashSet;
use std::fmt::Write as _;
use std::path::Path;
use std::process::Command;

use serde::{Deserialize, Serialize};

use crate::meta::Project;

/// `[package.metadata.day.permissions]`: a library declaring which portable permissions it needs
/// (docs/permissions.md). Machine-facing only: a library cannot write the user-facing reason, which
/// is why that lives in the app's Day.toml and why a contribution without one is a build error on
/// the platforms that show it.
#[derive(Debug, Default, Deserialize)]
struct PermissionsMeta {
    #[serde(default)]
    uses: Vec<String>,
}

/// The build-side contribution list handed to Gradle (serialized to day-pieces.json).
#[derive(Debug, Default, Serialize)]
pub struct AndroidPieces {
    /// The day-toolkit-material framework Java shim (`DayActivity`, `DayBridge`, …), resolved from the
    /// `day-toolkit-material` crate the app depends on, wherever cargo has it (workspace path, git
    /// checkout, or registry source). Without this dir in the dex, the APK installs and then
    /// crashes with `ClassNotFoundException` at launch; the Gradle scaffold hard-fails instead.
    #[serde(rename = "dayJavaSrcDir")]
    pub day_java_src_dir: Option<String>,
    /// The Android runtime's shared R8/ProGuard keep rules (bridge classes + native methods),
    /// resolved from the day-platform-android crate. Applied to every release build so minification never
    /// renames the JNI-reached bridge (docs/extending.md).
    #[serde(rename = "dayProguardFile")]
    pub day_proguard_file: Option<String>,
    /// Day's Gradle plugins (`gradle-plugin/` beside the day-toolkit-material crate), which
    /// `write_android_manifest` stages into `build/day/android/gradle-plugin` for the app's
    /// `settings.gradle.kts` to include. Never written to day-pieces.json.
    #[serde(skip)]
    pub gradle_plugin_dir: Option<std::path::PathBuf>,
    /// Absolute Java/Kotlin source dirs to add as Gradle `java.srcDir`s.
    #[serde(rename = "javaSrcDirs")]
    pub java_src_dirs: Vec<String>,
    /// Absolute single Java/Kotlin files named by a `java` entry. Gradle compiles source roots, so
    /// `write_android_manifest` links these under one generated root ([`link_java_files`]) and adds
    /// that root to `java_src_dirs`; the list itself never reaches Gradle.
    #[serde(skip)]
    pub java_files: Vec<std::path::PathBuf>,
    /// Absolute Android resource dirs to add as Gradle `res.srcDir`s, so a piece can ship
    /// styles/drawables (e.g. a theme overlay its dialog needs) without touching the scaffold.
    #[serde(rename = "resSrcDirs")]
    pub res_src_dirs: Vec<String>,
    /// Gradle dependency coordinates (`group:artifact:version`).
    pub dependencies: Vec<String>,
    /// Extra Maven repository URLs.
    pub repositories: Vec<String>,
    /// Android `<uses-permission>` names to merge into the app manifest.
    pub permissions: Vec<String>,
    /// Absolute R8/ProGuard rule files: the keep rules `java_class!` bindings record in the app's
    /// native libraries (`day-jni-keep.pro`), and any file a component declares in
    /// `[package.metadata.day.android].proguard` for Java it reaches some other way (reflection,
    /// say). Folded into the release build's proguard configuration so those names survive
    /// minification.
    #[serde(rename = "proguardFiles")]
    pub proguard_files: Vec<String>,
    /// Absolute manifest-fragment files contributed by pieces/parts that need a `<receiver>`,
    /// `<service>`, or `<activity>` of their own (a scheduled-notification part cannot work
    /// without one, docs/notify.md). Their contents are inlined into the `<application>` of the
    /// generated overlay; the paths ride in day-pieces.json so Gradle can gate on them and so a
    /// build log shows which crate contributed what.
    #[serde(rename = "manifestComponents")]
    pub manifest_components: Vec<String>,
    /// An enabled engine requires untagged native heap pointers (Android 11+).
    #[serde(rename = "disableNativeHeapPointerTagging")]
    pub disable_native_heap_pointer_tagging: bool,
}

// --- `cargo metadata` JSON (only the fields we need) ---

#[derive(Deserialize)]
pub(crate) struct Metadata {
    pub(crate) packages: Vec<Package>,
    resolve: Option<Resolve>,
}
#[derive(Deserialize)]
pub(crate) struct Package {
    /// Cargo resolves dependency renames and workspace inheritance in this list.
    #[serde(default)]
    dependencies: Vec<PackageDependency>,
    id: String,
    pub(crate) name: String,
    /// The resolved version, as `cargo metadata` reports it.
    #[serde(default)]
    pub(crate) version: String,
    pub(crate) manifest_path: String,
    #[serde(default)]
    pub(crate) metadata: Option<serde_json::Value>,
}
#[derive(Deserialize)]
struct Resolve {
    root: Option<String>,
    nodes: Vec<Node>,
}
#[derive(Deserialize)]
struct Node {
    id: String,
    #[serde(default)]
    features: Vec<String>,
    #[serde(default)]
    deps: Vec<Dep>,
}
#[derive(Deserialize)]
struct Dep {
    pkg: String,
}

#[derive(Deserialize)]
struct PackageDependency {
    name: String,
}

/// The `[package.metadata.day.android]` table, as declared by a piece crate.
#[derive(Deserialize, Default)]
struct AndroidMeta {
    #[serde(default)]
    java: StringOrVec,
    #[serde(default)]
    res: StringOrVec,
    #[serde(default, rename = "gradle-dependencies")]
    gradle_dependencies: Vec<PackageString>,
    #[serde(default, rename = "gradle-repositories")]
    gradle_repositories: Vec<PackageString>,
    #[serde(default)]
    permissions: Vec<String>,
    /// R8/ProGuard rule files (relative to the crate), one per component that needs its Java
    /// classes kept by name under release minification.
    #[serde(default)]
    proguard: StringOrVec,
    /// Manifest fragments (relative to the crate) holding the `<receiver>`/`<service>`/`<activity>`
    /// elements the crate's Java classes need declared. Each file holds only the elements (no
    /// `<manifest>` or `<application>` wrapper; the CLI adds those) and must name its classes
    /// fully-qualified, since the overlay merges into an app whose package it cannot know.
    #[serde(default, rename = "manifest-components")]
    manifest_components: StringOrVec,
    #[serde(default, rename = "disable-native-heap-pointer-tagging")]
    disable_native_heap_pointer_tagging: Option<PackageFeatureGate>,
}

/// Accept `java = "platform/android/java"` or `java = ["a", "b"]`.
#[derive(Default)]
struct StringOrVec(Vec<String>);
impl<'de> Deserialize<'de> for StringOrVec {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum V {
            One(String),
            Many(Vec<String>),
        }
        Ok(StringOrVec(match V::deserialize(d)? {
            V::One(s) => vec![s],
            V::Many(v) => v,
        }))
    }
}

/// The `[package.metadata.day.piece]` marker a standalone piece declares to name the backends it
/// carries a native-renderer *feature* for. The Day CLI unions `<pkg>/<backend>` into the app build
/// (see [`feature_union`]) so the app need only depend on the piece, never re-list its per-backend
/// features. Composed pieces (built from core pieces, no per-backend feature) omit this table and
/// so contribute nothing.
#[derive(Deserialize, Default)]
struct PieceMeta {
    /// Backend toolkit names (`appkit`, `gtk`, `qt`, `uikit`, `material`, `xaml`, `mock`) this piece
    /// declares a `[features]` entry for. Only these get `<pkg>/<backend>` unioned in.
    #[serde(default)]
    backends: Vec<String>,
    /// Data-asset directories the piece ships (relative to its crate root), staged into every
    /// target's bundle under `<crate-name>/` so the piece can resolve its own files by name on
    /// any backend: `resource("day-piece-lottie/lottie/index.html")` wherever the app runs.
    ///
    /// The namespace is the crate name and is not configurable, so two pieces shipping a file of
    /// the same name cannot collide, and an app reading its own `resource/assets/` never sees a
    /// piece's files under a name it chose itself.
    #[serde(default)]
    assets: Vec<String>,
    /// Stage this library's resource/vectors with a package namespace.
    #[serde(default)]
    vectors: bool,
}

/// Compute the extra `--features` entries that wire each standalone piece's per-backend renderer into
/// a build whose toolkit is `backend`. Scans the app's dependency closure for pieces declaring
/// `[package.metadata.day.piece].backends` that include `backend` and returns one `<pkg>/<backend>`
/// per match (deduped, sorted). This lets the app depend on a piece with a plain `{ workspace = true }`
/// and no per-backend feature fan-out; the CLI derives them here.
///
/// Only pieces that declare `backend` contribute (so `cargo`'s "feature does not exist" error
/// can't fire), and only the app's *direct* dependencies, because `<pkg>/<feature>` names a
/// feature of a direct dependency and cargo refuses any other ("not a direct dependency"). A piece
/// the app reaches through another crate (a gallery of example pages that plays a piece, a piece
/// composing another) gets its backend from that crate, which declares the same `backends` and
/// forwards each one: `appkit = ["day-piece-lottie/appkit"]`. A metadata failure degrades to an
/// empty list (warn, don't fail) so the app still builds with whatever features it lists itself.
/// Because the union is additive, an app that still lists the per-piece features stays correct
/// (dupes are fine).
pub fn feature_union(project: &Project, backend: &str) -> Vec<String> {
    let meta = match cargo_metadata(project, &[backend]) {
        Ok(m) => m,
        Err(e) => {
            eprintln!(
                "day: piece feature discovery failed ({e}); \
                 building with the app's declared features only"
            );
            return Vec::new();
        }
    };
    backend_features(&meta, backend)
}

/// The `<pkg>/<backend>` features [`feature_union`] adds, from resolved metadata: one per piece
/// among the app's direct dependencies that declares `backend`.
fn backend_features(meta: &Metadata, backend: &str) -> Vec<String> {
    let direct = direct_dependencies(meta);
    let mut feats = Vec::new();
    for pkg in &meta.packages {
        if !direct.contains(&pkg.id) {
            continue;
        }
        let Some(piece) = piece_meta::<PieceMeta>(pkg, "piece") else {
            continue;
        };
        if piece.backends.iter().any(|b| b == backend) {
            feats.push(format!("{}/{backend}", pkg.name));
        }
    }
    feats.sort();
    feats.dedup();
    feats
}

/// The package ids the app depends on directly: the resolve root's own edges. Without a resolve
/// graph (an old cargo, a metadata shape this does not know), every package counts, which is
/// the behavior before this distinction existed.
fn direct_dependencies(meta: &Metadata) -> HashSet<String> {
    let Some(resolve) = &meta.resolve else {
        return meta.packages.iter().map(|p| p.id.clone()).collect();
    };
    let Some(root) = &resolve.root else {
        return meta.packages.iter().map(|p| p.id.clone()).collect();
    };
    resolve
        .nodes
        .iter()
        .find(|n| n.id == *root)
        .map_or_default(|n| n.deps.iter().map(|d| d.pkg.clone()).collect())
}

/// Run `cargo metadata` for the app with a specific feature selection (no default features), so only
/// pieces actually pulled in by that backend's features are considered.
/// [`cargo_metadata`] with the piece-backend features the build unions in, for the scans that
/// collect what pieces contribute.
///
/// Without the second half, a piece that depends on another piece is invisible: the inner one is
/// an optional dependency behind the outer one's backend feature, so `cargo metadata` leaves it
/// out of the resolve graph, and its Swift shims, frameworks, Java, permissions and assets never
/// reach the app. day-piece-lottie's web-view arm (which depends on day-piece-webview) is the
/// case that found this: the app linked no `WebKit` and died on its first `WKWebView`.
pub(crate) fn cargo_metadata_for_contributions(
    project: &Project,
    features: &[&str],
) -> Result<Metadata, String> {
    let mut all: Vec<String> = features
        .iter()
        .map(std::string::ToString::to_string)
        .collect();
    for f in features {
        all.extend(feature_union(project, f));
    }
    all.sort();
    all.dedup();
    let refs: Vec<&str> = all.iter().map(String::as_str).collect();
    cargo_metadata(project, &refs)
}

pub(crate) fn cargo_metadata(project: &Project, features: &[&str]) -> Result<Metadata, String> {
    cargo_metadata_inner(project, features, false, None)
}

/// `cargo metadata --all-features`, the form external-toolkit discovery needs: a toolkit crate
/// is an optional dependency (behind the very feature its declaration names), and cargo omits
/// unactivated optional deps from `packages` under any narrower flag set (verified empirically:
/// only `--all-features` lists them). Feature-closure consumers keep the precise form above.
pub(crate) fn cargo_metadata_all_features(project: &Project) -> Result<Metadata, String> {
    cargo_metadata_inner(project, &[], true, None)
}

/// `platform` narrows the resolve graph to one target triple (`--filter-platform`). Without it
/// the graph is every platform's at once, which suits contributions keyed by toolkit feature;
/// one keyed by target instead (the web modules) needs the dependencies that target links.
fn cargo_metadata_inner(
    project: &Project,
    features: &[&str],
    all_features: bool,
    platform: Option<&str>,
) -> Result<Metadata, String> {
    let manifest = project.root.join("Cargo.toml");
    // Resolve cargo the way the build commands do (day_toolchain: RUSTUP_HOME-aware, plus the
    // toolchain's bin dir on the child's PATH, as the raw toolchain cargo finds `rustc` through
    // PATH), never from the ambient environment alone: an Xcode GUI script phase runs on
    // Xcode's minimal PATH with no ~/.cargo/bin, where this call failed, and because every
    // metadata consumer degrades rather than fails, that surfaced as feature_union quietly
    // dropping every optional piece, i.e. ⟨kind⟩ placeholders on GUI builds only. The ambient
    // PATH stays as fallback and tail.
    let mut cmd = match crate::mobile::rustup_cargo() {
        Ok((cargo, bin)) => {
            let mut cmd = Command::new(cargo);
            let home = std::env::var("HOME").unwrap_or_default();
            let path = std::env::var("PATH").unwrap_or_default();
            cmd.env(
                "PATH",
                format!("{}:{home}/.cargo/bin:{path}", bin.display()),
            );
            cmd
        }
        Err(_) => Command::new("cargo"),
    };
    // Run from the project root, like every build command: cargo discovers `.cargo/config.toml`
    // (the `day patch` table) from the current directory, not the manifest path. Without this,
    // `day` invoked from outside the project resolves the graph without the patch table: a crate
    // that exists only in the local checkout fails resolution, and every metadata consumer
    // (feature union, piece staging) silently degrades to "no contributions".
    // The feature union must be resolved against the same day the build links. Resolving without
    // the `--day-src` patch reports the piece features of whatever day the manifest names, and a
    // piece whose renderer feature goes missing renders as a `⟨kind⟩` placeholder, the exact
    // silent degradation the paragraph above describes, from a different cause.
    crate::patch::configure_cargo(&mut cmd, &project.root)?;
    cmd.current_dir(&project.root)
        .args(["metadata", "--format-version", "1"])
        .arg("--manifest-path")
        .arg(&manifest);
    if all_features {
        cmd.arg("--all-features");
    } else {
        cmd.arg("--no-default-features");
    }
    let mut enabled: Vec<_> = features.iter().map(|f| (*f).to_owned()).collect();
    if !all_features {
        enabled.extend(crate::flavor::inputs().features.iter().cloned());
    }
    enabled.sort();
    enabled.dedup();
    if !enabled.is_empty() {
        cmd.arg("--features").arg(enabled.join(","));
    }
    if let Some(platform) = platform {
        cmd.args(["--filter-platform", platform]);
    }
    // On a machine that has never built a Day app, this is where cargo downloads every crate and
    // git source in the graph, so it runs under the progress panel.
    let out = crate::progress::output(&mut cmd, crate::progress::Step::Resolve)
        .map_err(|e| format!("cargo metadata: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "cargo metadata failed: {}",
            String::from_utf8_lossy(&out.stderr)
                .lines()
                .next_back()
                .unwrap_or("")
        ));
    }
    serde_json::from_slice(&out.stdout).map_err(|e| format!("cargo metadata parse: {e}"))
}

/// Deserialize a piece's `[package.metadata.day.<toolkit>]` table, warning (not failing) on a
/// malformed one. Returns `None` when the piece declares no such table.
pub(crate) fn piece_meta<T: serde::de::DeserializeOwned>(
    pkg: &Package,
    toolkit: &str,
) -> Option<T> {
    let table = pkg
        .metadata
        .as_ref()
        .and_then(|m| m.get("day")) // Cargo.toml `[package.metadata.day.*]` (lowercase key)
        .and_then(|d| d.get(toolkit))?;
    match serde_json::from_value(table.clone()) {
        Ok(v) => Some(v),
        Err(e) => {
            eprintln!(
                "day: {} has malformed [package.metadata.day.{toolkit}]: {e}",
                pkg.manifest_path
            );
            None
        }
    }
}

/// A dependency's conditional Flatpak base requirement.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub(crate) struct FlatpakBase {
    pub toolkit: String,
    pub library_prefix: String,
    pub id: String,
    /// Omitted means use the target's runtime version, including its environment override.
    pub version: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct FlatpakMeta {
    #[serde(default)]
    bases: Vec<FlatpakBase>,
    /// Sandbox permissions the crate needs at run time, as `flatpak build-finish` spells them
    /// (`--socket=pulseaudio`).
    #[serde(default)]
    finish_args: Vec<String>,
}

/// What an app's dependencies ask of its Flatpak.
#[derive(Debug, Default)]
pub(crate) struct FlatpakNeeds {
    pub bases: Vec<FlatpakBase>,
    /// Sorted and without repeats, so the manifest is the same on every build.
    pub finish_args: Vec<String>,
}

pub(crate) fn resolve_flatpak(project: &Project, toolkit: &str) -> Result<FlatpakNeeds, String> {
    let mut features = vec![toolkit.to_string()];
    features.extend(feature_union(project, toolkit));
    let refs: Vec<_> = features.iter().map(String::as_str).collect();
    flatpak_needs(&cargo_metadata(project, &refs)?)
}

fn flatpak_needs(meta: &Metadata) -> Result<FlatpakNeeds, String> {
    let reachable = closure(meta);
    let mut bases = Vec::new();
    let mut finish_args = std::collections::BTreeSet::new();
    for pkg in &meta.packages {
        if !reachable.contains(&pkg.id) {
            continue;
        }
        let Some(table) = pkg
            .metadata
            .as_ref()
            .and_then(|m| m.get("day"))
            .and_then(|d| d.get("flatpak"))
        else {
            continue;
        };
        // Packaging must not silently omit a dependency because its declaration is malformed.
        let declared: FlatpakMeta = serde_json::from_value(table.clone()).map_err(|e| {
            format!(
                "{}: invalid [package.metadata.day.flatpak]: {e}",
                pkg.manifest_path
            )
        })?;
        for base in declared.bases {
            if base.toolkit.trim().is_empty()
                || base.library_prefix.trim().is_empty()
                || base.id.trim().is_empty()
                || base.version.as_ref().is_some_and(|v| v.trim().is_empty())
            {
                return Err(format!(
                    "{}: Flatpak base fields must not be empty",
                    pkg.manifest_path
                ));
            }
            bases.push(base);
        }
        for arg in declared.finish_args {
            // One `--option[=value]` word each: the manifest lists them, and flatpak-builder
            // hands each to `flatpak build-finish` as an argument.
            if !arg.starts_with("--")
                || arg.len() < 3
                || arg.chars().any(|c| c.is_whitespace() || c.is_control())
            {
                return Err(format!(
                    "{}: Flatpak finish-args entry {arg:?} is not one `--option[=value]` word",
                    pkg.manifest_path
                ));
            }
            finish_args.insert(arg);
        }
    }
    Ok(FlatpakNeeds {
        bases,
        finish_args: finish_args.into_iter().collect(),
    })
}

/// A dependency's default for one variable in a toolkit's AppImage launcher.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub(crate) struct AppImageEnv {
    pub toolkit: String,
    pub name: String,
    pub value: String,
    /// The crate that declared it, for the pack log and conflict errors.
    #[serde(skip)]
    pub declared_by: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AppImageMeta {
    #[serde(default)]
    env: Vec<AppImageEnv>,
    #[serde(default)]
    plugins: Vec<AppImagePlugin>,
}

/// A linuxdeploy plugin required by a dependency on the selected toolkit.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AppImagePlugin {
    pub toolkit: String,
    pub name: String,
}

/// Launcher defaults and loadable-module bundlers from the reachable dependency graph.
#[derive(Debug)]
pub(crate) struct AppImageNeeds {
    pub env: Vec<AppImageEnv>,
    pub plugins: Vec<String>,
}

/// The launcher defaults the app's dependency closure declares for `toolkit`, sorted by name.
pub(crate) fn resolve_appimage(project: &Project, toolkit: &str) -> Result<AppImageNeeds, String> {
    let mut features = vec![toolkit.to_string()];
    features.extend(feature_union(project, toolkit));
    let refs: Vec<_> = features.iter().map(String::as_str).collect();
    appimage_needs(&cargo_metadata(project, &refs)?, toolkit)
}

fn appimage_needs(meta: &Metadata, toolkit: &str) -> Result<AppImageNeeds, String> {
    let reachable = closure(meta);
    let mut chosen = std::collections::BTreeMap::<String, AppImageEnv>::new();
    let mut plugins = std::collections::BTreeSet::new();
    for pkg in &meta.packages {
        if !reachable.contains(&pkg.id) {
            continue;
        }
        let Some(table) = pkg
            .metadata
            .as_ref()
            .and_then(|m| m.get("day"))
            .and_then(|d| d.get("appimage"))
        else {
            continue;
        };
        // Validated for every toolkit, so a bad declaration fails the first pack, not the one
        // that happens to select it.
        let declared: AppImageMeta = serde_json::from_value(table.clone()).map_err(|e| {
            format!(
                "{}: invalid [package.metadata.day.appimage]: {e}",
                pkg.manifest_path
            )
        })?;
        for entry in declared.plugins {
            if entry.toolkit.trim().is_empty()
                || entry.name.is_empty()
                || !entry
                    .name
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-')
                || entry.name.starts_with('-')
            {
                return Err(format!(
                    "{}: invalid AppImage plugin name or toolkit",
                    pkg.manifest_path
                ));
            }
            if entry.toolkit == toolkit {
                plugins.insert(entry.name);
            }
        }
        for mut entry in declared.env {
            if entry.toolkit.trim().is_empty() || entry.value.is_empty() {
                return Err(format!(
                    "{}: AppImage env fields must not be empty",
                    pkg.manifest_path
                ));
            }
            if !is_env_name(&entry.name) || entry.name.starts_with("DAY_") {
                return Err(format!(
                    "{}: `{}` cannot be an AppImage env name; use letters, digits and `_`, not \
                     starting with a digit or with DAY_ (the launcher's own paths)",
                    pkg.manifest_path, entry.name
                ));
            }
            if entry.toolkit != toolkit {
                continue;
            }
            entry.declared_by.clone_from(&pkg.name);
            match chosen.get(&entry.name) {
                Some(prev) if prev.value == entry.value => {}
                Some(prev) => {
                    return Err(format!(
                        "conflicting AppImage defaults for {}: `{}` from {}, `{}` from {}",
                        entry.name, prev.value, prev.declared_by, entry.value, entry.declared_by
                    ));
                }
                None => {
                    chosen.insert(entry.name.clone(), entry);
                }
            }
        }
    }
    Ok(AppImageNeeds {
        env: chosen.into_values().collect(),
        plugins: plugins.into_iter().collect(),
    })
}

/// A POSIX shell variable name.
fn is_env_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c == '_' || c.is_ascii_alphabetic())
        && chars.all(|c| c == '_' || c.is_ascii_alphanumeric())
}

/// Resolve every piece in the app's Android dependency closure and collect its contributions.
/// The `features` are the ones the Android build compiles with (so only pieces actually pulled in
/// by that feature set contribute); currently `["material"]`, no default features.
pub fn resolve_android(project: &Project, features: &[&str]) -> Result<AndroidPieces, String> {
    let meta = cargo_metadata_for_contributions(project, features)?;

    // Transitive closure of package ids reachable from the resolve root (the app).
    let in_closure = closure(&meta);

    let mut pieces = AndroidPieces::default();
    let mut seen_java = HashSet::new();
    for pkg in &meta.packages {
        if !in_closure.contains(&pkg.id) {
            continue;
        }
        // The framework's Java shim rides with the day-toolkit-material crate (§17.1); resolve it
        // from wherever cargo checked the crate out instead of assuming a day repo layout.
        if pkg.name == "day-toolkit-material" {
            let java = Path::new(&pkg.manifest_path)
                .parent()
                .unwrap_or(Path::new("."))
                .join("java");
            if !java.is_dir() {
                return Err(format!(
                    "day-toolkit-material crate at {:?} has no java/ dir — the Android Java shim is \
                     missing from this day checkout",
                    pkg.manifest_path
                ));
            }
            pieces.day_java_src_dir = Some(java.to_string_lossy().into_owned());
            let plugin = Path::new(&pkg.manifest_path)
                .parent()
                .unwrap_or(Path::new("."))
                .join("gradle-plugin");
            if plugin.is_dir() {
                pieces.gradle_plugin_dir = Some(plugin);
            }
        }
        if pkg.name == "day-platform-android" {
            // The framework's R8 keep rules ride alongside the Java shim (optional: an older
            // day-platform-android checkout without the file contributes none).
            let rules = Path::new(&pkg.manifest_path)
                .parent()
                .unwrap_or(Path::new("."))
                .join("proguard-rules.pro");
            if rules.is_file() {
                pieces.day_proguard_file = Some(rules.to_string_lossy().into_owned());
            }
        }
        let Some(android) = piece_meta::<AndroidMeta>(pkg, "android") else {
            continue;
        };
        let enabled = meta
            .resolve
            .as_ref()
            .and_then(|r| r.nodes.iter().find(|n| n.id == pkg.id))
            .map_or_default(|n| n.features.as_slice());
        pieces.disable_native_heap_pointer_tagging |= android
            .disable_native_heap_pointer_tagging
            .as_ref()
            .is_some_and(|gate| gate.enabled(enabled));
        let crate_dir = Path::new(&pkg.manifest_path)
            .parent()
            .unwrap_or(Path::new("."));
        for rel in &android.java.0 {
            let path = crate_dir.join(rel);
            if path.is_file() {
                // One source file, kept beside the crate's Rust (`src/DayFoo.java`). Gradle
                // compiles roots rather than files, so it is linked under a generated root when
                // day-pieces.json is written.
                if !pieces.java_files.contains(&path) {
                    pieces.java_files.push(path);
                }
                continue;
            }
            if !path.is_dir() {
                eprintln!(
                    "day: {} java path \"{}\" not found — skipping",
                    pkg.id,
                    path.display()
                );
                continue;
            }
            let abs = path.to_string_lossy().into_owned();
            if seen_java.insert(abs.clone()) {
                pieces.java_src_dirs.push(abs);
            }
        }
        for rel in &android.res.0 {
            let dir = crate_dir.join(rel);
            if !dir.is_dir() {
                eprintln!(
                    "day: {} res dir \"{}\" not found — skipping",
                    pkg.id,
                    dir.display()
                );
                continue;
            }
            let abs = dir.to_string_lossy().into_owned();
            if !pieces.res_src_dirs.contains(&abs) {
                pieces.res_src_dirs.push(abs);
            }
        }
        for dep in android
            .gradle_dependencies
            .iter()
            .filter_map(|entry| entry.enabled_name(enabled))
        {
            if !pieces.dependencies.iter().any(|existing| existing == dep) {
                pieces.dependencies.push(dep.to_owned());
            }
        }
        for repo in android
            .gradle_repositories
            .iter()
            .filter_map(|entry| entry.enabled_name(enabled))
        {
            if !pieces.repositories.iter().any(|existing| existing == repo) {
                pieces.repositories.push(repo.to_owned());
            }
        }
        for perm in android.permissions {
            if !pieces.permissions.contains(&perm) {
                pieces.permissions.push(perm);
            }
        }
        for rel in &android.proguard.0 {
            let file = crate_dir.join(rel);
            if !file.is_file() {
                eprintln!(
                    "day: {} proguard file \"{}\" not found — skipping",
                    pkg.id,
                    file.display()
                );
                continue;
            }
            let abs = file.to_string_lossy().into_owned();
            if !pieces.proguard_files.contains(&abs) {
                pieces.proguard_files.push(abs);
            }
        }
        // A missing fragment is a hard error, unlike the skip-and-warn above: the others degrade to
        // a smaller build, but a dropped `<receiver>` yields an APK that installs, runs, and then
        // silently never delivers, which is the failure mode this key exists to prevent.
        for rel in &android.manifest_components.0 {
            let file = crate_dir.join(rel);
            if !file.is_file() {
                return Err(format!(
                    "{}: manifest-components file \"{}\" not found",
                    pkg.id,
                    file.display()
                ));
            }
            let abs = file.to_string_lossy().into_owned();
            if !pieces.manifest_components.contains(&abs) {
                pieces.manifest_components.push(abs);
            }
        }
    }
    Ok(pieces)
}

/// Package ids transitively reachable from the resolve root (falls back to "all resolved" if the
/// root is a virtual workspace with no single root).
fn closure(meta: &Metadata) -> HashSet<String> {
    let Some(resolve) = &meta.resolve else {
        return meta.packages.iter().map(|p| p.id.clone()).collect();
    };
    let by_id: std::collections::HashMap<&str, &Node> =
        resolve.nodes.iter().map(|n| (n.id.as_str(), n)).collect();
    let Some(root) = &resolve.root else {
        return resolve.nodes.iter().map(|n| n.id.clone()).collect();
    };
    let mut seen = HashSet::new();
    let mut stack = vec![root.clone()];
    while let Some(id) = stack.pop() {
        if !seen.insert(id.clone()) {
            continue;
        }
        if let Some(node) = by_id.get(id.as_str()) {
            for d in &node.deps {
                stack.push(d.pkg.clone());
            }
        }
    }
    seen
}

/// Vector sources in linked pieces, separated from the application's own namespace.
pub fn contributed_vectors(
    project: &Project,
    toolkit: &str,
) -> Result<Vec<(String, std::path::PathBuf)>, String> {
    if !project.root.join("Cargo.toml").is_file() {
        return Ok(Vec::new());
    }
    let meta = cargo_metadata_for_contributions(project, &[toolkit])?;
    let want = closure(&meta);
    let mut out = Vec::new();
    for pkg in meta.packages.iter().filter(|p| want.contains(&p.id)) {
        if piece_meta::<PieceMeta>(pkg, "piece").is_some_and(|piece| piece.vectors) {
            let root = Path::new(&pkg.manifest_path)
                .parent()
                .ok_or("missing package root")?;
            out.push((pkg.name.clone(), root.join("resource/vectors")));
        }
    }
    out.sort();
    out.dedup();
    Ok(out)
}

/// Every data-asset directory pieces in the app's dependency closure declare with
/// `[package.metadata.day.piece].assets`, as `(crate_name, absolute_dir)`.
///
/// The app package itself is in the closure and may use the key, though an app has
/// `resource/assets/` for the same job. A directory that does not exist is dropped with a
/// warning: a stale path is a piece's mistake, and failing the app's build for it would leave
/// the app author nothing to do about it.
pub fn contributed_assets(
    project: &Project,
    backends: &[&str],
) -> Vec<(String, std::path::PathBuf)> {
    let Ok(meta) = cargo_metadata_for_contributions(project, backends) else {
        return Vec::new();
    };
    let want = closure(&meta);
    let mut out: Vec<(String, std::path::PathBuf)> = Vec::new();
    for pkg in meta.packages.iter().filter(|p| want.contains(&p.id)) {
        let Some(piece) = piece_meta::<PieceMeta>(pkg, "piece") else {
            continue;
        };
        let crate_dir = Path::new(&pkg.manifest_path)
            .parent()
            .map_or_default(Path::to_path_buf);
        for rel in &piece.assets {
            let dir = crate_dir.join(rel);
            if dir.is_dir() {
                out.push((pkg.name.clone(), dir));
            } else {
                eprintln!(
                    "day: {} declares [package.metadata.day.piece].assets = \"{rel}\", which is not a directory",
                    pkg.manifest_path
                );
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

/// The `[package.metadata.day.web]` table: the browser half a crate ships for web-dom
/// (docs/web.md "Web modules").
#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct WebMeta {
    /// ES modules (paths relative to the crate root) the host page imports before it
    /// instantiates the app. A module may export `register(rt)`, returning wasm imports, and
    /// `start(rt, module)`, awaited before the app's entry point runs.
    #[serde(default)]
    modules: Vec<String>,
    /// Other files staged beside the modules, for them to load by relative URL: a worker
    /// script, a data file.
    #[serde(default)]
    files: Vec<String>,
    /// The crate reaches the browser through wasm-bindgen (wgpu's WebGPU backend does), so the
    /// build runs the wasm-bindgen CLI over the app's module and the page loads its JavaScript.
    #[serde(default, rename = "wasm-bindgen")]
    wasm_bindgen: bool,
}

/// What the app's web build needs from its dependencies' `[package.metadata.day.web]` tables.
#[derive(Debug, PartialEq, Default)]
pub(crate) struct WebPlan {
    /// The browser halves to stage, sorted by crate name.
    pub crates: Vec<WebContribution>,
    /// Set when some crate declares `wasm-bindgen = true`.
    pub wasm_bindgen: Option<WasmBindgen>,
}

/// The wasm-bindgen run a web build needs.
#[derive(Debug, PartialEq)]
pub(crate) struct WasmBindgen {
    /// The `wasm-bindgen` crate version the build resolved. The CLI must be this exact version,
    /// because the two agree on a private format.
    pub version: String,
    /// The crates that asked for it, sorted, for messages.
    pub requested_by: Vec<String>,
}

/// One crate's browser half, as declared in `[package.metadata.day.web]`.
#[derive(Debug, PartialEq)]
pub(crate) struct WebContribution {
    /// The declaring crate's name, which is also the directory its files stage under.
    pub krate: String,
    /// The ES modules the page imports, as absolute source paths.
    pub modules: Vec<std::path::PathBuf>,
    /// The files staged beside them, as absolute source paths.
    pub files: Vec<std::path::PathBuf>,
}

/// Every browser half the app's dependency closure declares, sorted by crate name, and whether
/// the build needs wasm-bindgen.
///
/// The closure is the wasm target's, not every platform's: an app that keeps a crate out of
/// its web build with a `cfg(not(target_arch = "wasm32"))` dependency table does not link that
/// crate's wasm half, so the page must not import its browser half either.
pub(crate) fn contributed_web(project: &Project) -> Result<WebPlan, String> {
    let mut features = vec!["dom".to_string()];
    features.extend(feature_union(project, "dom"));
    let refs: Vec<&str> = features.iter().map(String::as_str).collect();
    web_contributions(&cargo_metadata_inner(
        project,
        &refs,
        false,
        Some("wasm32-unknown-unknown"),
    )?)
}

/// A declaration that cannot be staged fails the build here. The page would otherwise meet it
/// as a wasm import nobody supplies, and refuse to start with nothing naming the crate.
fn web_contributions(meta: &Metadata) -> Result<WebPlan, String> {
    let reachable = closure(meta);
    let mut out = Vec::new();
    let mut bindgen_requests = Vec::new();
    for pkg in meta.packages.iter().filter(|p| reachable.contains(&p.id)) {
        let Some(table) = pkg
            .metadata
            .as_ref()
            .and_then(|m| m.get("day"))
            .and_then(|d| d.get("web"))
        else {
            continue;
        };
        let declared: WebMeta = serde_json::from_value(table.clone()).map_err(|e| {
            format!(
                "{}: invalid [package.metadata.day.web]: {e}",
                pkg.manifest_path
            )
        })?;
        let crate_dir = Path::new(&pkg.manifest_path)
            .parent()
            .map_or_default(Path::to_path_buf);
        // Everything stages flat into one directory per crate, so a module reaches its
        // siblings by `new URL('./name', import.meta.url)`; two files of one name would
        // overwrite each other there.
        let mut names = HashSet::new();
        let mut resolve = |key: &str, rels: &[String]| -> Result<Vec<std::path::PathBuf>, String> {
            let mut paths = Vec::new();
            for rel in rels {
                let path = crate_dir.join(rel);
                let name = path.file_name().map(std::ffi::OsStr::to_os_string);
                if !path.is_file() || name.is_none() {
                    return Err(format!(
                        "{}: [package.metadata.day.web].{key} names \"{rel}\", which is not a file",
                        pkg.manifest_path
                    ));
                }
                if !names.insert(name) {
                    return Err(format!(
                        "{}: [package.metadata.day.web] names two files called \"{}\"; they \
                         stage into one directory",
                        pkg.manifest_path,
                        path.file_name().unwrap_or_default().to_string_lossy()
                    ));
                }
                paths.push(path);
            }
            Ok(paths)
        };
        let modules = resolve("modules", &declared.modules)?;
        let files = resolve("files", &declared.files)?;
        if declared.wasm_bindgen {
            bindgen_requests.push(pkg.name.clone());
        }
        if !modules.is_empty() || !files.is_empty() {
            out.push(WebContribution {
                krate: pkg.name.clone(),
                modules,
                files,
            });
        }
    }
    out.sort_by(|a, b| a.krate.cmp(&b.krate));
    let wasm_bindgen = if bindgen_requests.is_empty() {
        None
    } else {
        bindgen_requests.sort();
        let version = meta
            .packages
            .iter()
            .find(|p| p.name == "wasm-bindgen" && reachable.contains(&p.id))
            .map(|p| p.version.clone())
            .ok_or_else(|| {
                format!(
                    "{} declare[s] `wasm-bindgen = true` in [package.metadata.day.web], but the \
                     app's web build has no wasm-bindgen crate",
                    bindgen_requests.join(", ")
                )
            })?;
        Some(WasmBindgen {
            version,
            requested_by: bindgen_requests,
        })
    };
    Ok(WebPlan {
        crates: out,
        wasm_bindgen,
    })
}

/// Every `[package.metadata.day.permissions].uses` in the app's dependency closure, as
/// `(crate_name, permission)`. The app package itself participates (the closure starts at the
/// resolve root), so an app may use the same key instead of Day.toml when it has no reason to give.
pub fn contributed_permissions(project: &Project, backends: &[&str]) -> Vec<(String, String)> {
    let Ok(meta) = cargo_metadata_for_contributions(project, backends) else {
        return Vec::new();
    };
    let reachable = closure(&meta);
    let mut out = Vec::new();
    for pkg in meta.packages.iter().filter(|p| reachable.contains(&p.id)) {
        if let Some(m) = piece_meta::<PermissionsMeta>(pkg, "permissions") {
            for perm in m.uses {
                out.push((pkg.name.clone(), perm));
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

/// The ELF section `java_class!` writes its R8 keep rules to (day-macros `java.rs`).
const KEEP_SECTION: &str = "day_keep";

/// Collect the keep rules from every native library under `build/day/jniLibs` into
/// `build/day/android/day-jni-keep.pro`, and return its path.
///
/// The rules come from the libraries rather than from the sources because only the libraries
/// know which bindings are linked into this app, including bindings that other macros generate.
/// One rule per class, however many ABIs carry it.
fn write_jni_keep_rules(root: &Path) -> Result<std::path::PathBuf, String> {
    let mut rules: Vec<String> = Vec::new();
    let libs = root.join("build/day/jniLibs");
    for abi in std::fs::read_dir(&libs).into_iter().flatten().flatten() {
        for lib in std::fs::read_dir(abi.path())
            .into_iter()
            .flatten()
            .flatten()
        {
            let path = lib.path();
            if path.extension().and_then(|e| e.to_str()) != Some("so") {
                continue;
            }
            let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            if let Some(section) = elf_section(&bytes, KEEP_SECTION) {
                for rule in keep_rules(section) {
                    if !rules.contains(&rule) {
                        rules.push(rule);
                    }
                }
            }
        }
    }
    rules.sort();
    let mut text = String::from(
        "# Generated by `day build` from the app's native libraries: the Java classes and members\n\
         # Rust reaches through `java_class!` bindings (docs/android-jni.md). Do not edit.\n",
    );
    for rule in &rules {
        text.push_str(rule);
    }
    let dir = root.join("build/day/android");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let out = dir.join("day-jni-keep.pro");
    std::fs::write(&out, text).map_err(|e| format!("{}: {e}", out.display()))?;
    Ok(out)
}

/// The rules in a `day_keep` section: each record is a complete rule ending in a newline, and the
/// linker may pad between records with zeros.
fn keep_rules(section: &[u8]) -> Vec<String> {
    let text = String::from_utf8_lossy(section).replace('\0', "");
    let mut rules: Vec<String> = Vec::new();
    for line in text.lines() {
        if line.starts_with("-keep") || rules.is_empty() {
            rules.push(String::new());
        }
        if let Some(rule) = rules.last_mut() {
            rule.push_str(line);
            rule.push('\n');
        }
    }
    rules.retain(|r| r.starts_with("-keep"));
    rules
}

/// The contents of the section called `name` in an ELF file (32- or 64-bit, little-endian, as
/// every Android ABI is), or `None` when the file has no such section.
fn elf_section<'a>(elf: &'a [u8], name: &str) -> Option<&'a [u8]> {
    if elf.get(..4)? != b"\x7fELF" || *elf.get(5)? != 1 {
        return None;
    }
    let wide = *elf.get(4)? == 2;
    let u16_at = |o: usize| -> Option<usize> {
        Some(u16::from_le_bytes(elf.get(o..o + 2)?.try_into().ok()?) as usize)
    };
    let u32_at = |o: usize| -> Option<usize> {
        Some(u32::from_le_bytes(elf.get(o..o + 4)?.try_into().ok()?) as usize)
    };
    let u64_at = |o: usize| -> Option<usize> {
        usize::try_from(u64::from_le_bytes(elf.get(o..o + 8)?.try_into().ok()?)).ok()
    };
    let (shoff, shentsize, shnum, shstrndx) = if wide {
        (u64_at(0x28)?, u16_at(0x3A)?, u16_at(0x3C)?, u16_at(0x3E)?)
    } else {
        (u32_at(0x20)?, u16_at(0x2E)?, u16_at(0x30)?, u16_at(0x32)?)
    };
    // (name offset, file offset, size) of section `i`.
    let header = |i: usize| -> Option<(usize, usize, usize)> {
        let h = shoff.checked_add(i.checked_mul(shentsize)?)?;
        if wide {
            Some((u32_at(h)?, u64_at(h + 0x18)?, u64_at(h + 0x20)?))
        } else {
            Some((u32_at(h)?, u32_at(h + 0x10)?, u32_at(h + 0x14)?))
        }
    };
    let (_, names_at, names_len) = header(shstrndx)?;
    let names = elf.get(names_at..names_at.checked_add(names_len)?)?;
    for i in 0..shnum {
        let (n, at, len) = header(i)?;
        let rest = names.get(n..)?;
        let end = rest.iter().position(|&b| b == 0)?;
        if &rest[..end] == name.as_bytes() {
            return elf.get(at..at.checked_add(len)?);
        }
    }
    None
}

/// Write the resolved contributions to `build/day/android/day-pieces.json` for Gradle to read (and,
/// when pieces contribute Android permissions, a `day-pieces-manifest.xml` overlay the scaffold
/// merges). Always writes (an empty manifest when there are no pieces) so a stale file never lingers.
pub fn write_android_manifest(project: &Project) -> Result<(), String> {
    let mut pieces = resolve_android(project, &["material"]).unwrap_or_else(|e| {
        eprintln!("day: piece discovery failed ({e}); building with framework pieces only");
        AndroidPieces::default()
    });
    let dir = project.root.join("build/day/android");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;

    // Day.toml's [permissions] joins the pieces' raw contributions here, so both reach the overlay
    // through one path. `pieces.permissions` must carry every name: scaffolds generated before
    // manifest components existed gate the overlay on that list being non-empty.
    let contributed = contributed_permissions(project, &["material"]);
    let declared = crate::permissions::resolve_project(project, "android", &contributed)
        .map_err(|e| format!("Day.toml: {e}"))?;
    let mut entries = crate::permissions::android_entries(&declared);
    for name in &pieces.permissions {
        if !entries.iter().any(|e| &e.name == name) {
            entries.push(crate::permissions::AndroidRaw {
                name: name.clone(),
                max_sdk: None,
            });
        }
    }
    entries.sort_by(|a, b| a.name.cmp(&b.name));
    pieces.permissions = entries.iter().map(|e| e.name.clone()).collect();

    // daybridge adapters (docs/bridge.md): rendered from each bridged crate's source and staged
    // into a generated root, which joins the piece java dirs Gradle already reads. Nothing else in
    // the scaffold changes; a bridged crate contributes exactly like a piece with a Java shim.
    // A Kotlin arm with no Kotlin plugin builds a working-looking APK whose bridge class does not
    // exist. Fail here, with the fix, rather than let it install and crash on first use.
    let kotlin_arms = crate::bridge::kotlin_arm_crates(project);
    if !kotlin_arms.is_empty() && !crate::bridge::android_compiles_kotlin(project) {
        return Err(crate::bridge::kotlin_plugin_help(&kotlin_arms));
    }
    match crate::bridge::write_jvm(
        project,
        &crate::bridge::stage(project, "android", &["material"]),
    ) {
        Ok(Some(dir)) => pieces.java_src_dirs.push(dir.display().to_string()),
        Ok(None) => {}
        Err(e) => eprintln!("day: bridge staging failed ({e}); building without bridged Kotlin"),
    }
    // Single-file `java` entries become one generated source root. Unlike the bridge above, a
    // failure here stops the build: a piece's Rust arm reaches its Java class by name, so an APK
    // built without the class installs and then crashes on first use.
    if let Some(dir) = link_java_files(&project.root, &pieces.java_files)? {
        pieces.java_src_dirs.push(dir.display().to_string());
    }
    // Day's Gradle plugins, from the same day-toolkit-material crate as the Java shim, so the build logic
    // always matches the shim it configures.
    if let Some(src) = &pieces.gradle_plugin_dir {
        stage_gradle_plugin(src, &dir.join("gradle-plugin"))?;
    }

    // R8: the keep rules `java_class!` recorded in the app's native libraries, which name
    // exactly the Java classes and members Rust reaches (docs/android-jni.md). Written on every
    // build, empty when there are none, so the path Gradle is handed always exists.
    let keep = write_jni_keep_rules(&project.root)?;
    pieces.proguard_files.push(keep.display().to_string());
    // R8's optimizations stay off unless the app asks for them (`[android] optimize`): they
    // inline and merge across every library in the APK, and some reflect on their own classes in
    // ways their consumer rules do not cover (WorkManager's Room database did).
    if !project.manifest.android.optimize
        && let Some(rules) = &pieces.day_proguard_file
    {
        let off = Path::new(rules).with_file_name("proguard-dontoptimize.pro");
        if off.is_file() {
            pieces.proguard_files.push(off.display().to_string());
        }
    }

    // day-pieces.json is written after the merge so Gradle sees the full list.
    let json = serde_json::to_string_pretty(&pieces).map_err(|e| e.to_string())?;
    std::fs::write(dir.join("day-pieces.json"), json).map_err(|e| e.to_string())?;

    // Permissions → a manifest overlay Day's Gradle plugin registers with every app variant.
    // Remove any stale overlay when there are none.
    //
    // The FILENAME is a compatibility surface: it is baked into every scaffold `day new` has ever
    // generated, including older plugins that use debug/release source-set manifest slots.
    // Widen what this file contains; never move or split it, or permission merging breaks
    // silently in every checked-out app.
    let overlay = dir.join("day-pieces-manifest.xml");
    let mut components = read_manifest_components(&pieces.manifest_components)?;
    // Day.toml [[shortcuts]] rides the same overlay: an <activity> fragment the manifest
    // merger folds into the launcher activity by name (docs/deep-links.md, "Shortcuts are
    // saved deep links").
    if let Some(frag) = crate::shortcuts::android_manifest_fragment(project) {
        components.push(frag);
    }
    if let Some(frag) = crate::documents::android(project) {
        components.push(frag);
    }
    // Shortcuts and the document/URL/share filters both extend the launcher activity, and the
    // merger refuses one file that declares an activity twice: fold them into one element.
    let components = merge_activity_fragments(components);
    if entries.is_empty() && components.is_empty() && !pieces.disable_native_heap_pointer_tagging {
        let _ = std::fs::remove_file(&overlay);
    } else {
        // A scaffold generated before manifest-components existed gates the overlay on the
        // permission list being non-empty, so a crate contributing only components would have its
        // receivers silently dropped. Say so, with the one-line fix, rather than shipping an APK
        // that installs and never delivers. Only such a scaffold hears it: one built on Day's
        // Gradle plugin merges the overlay unconditionally.
        let gradle = project.root.join("platform/android/app/build.gradle.kts");
        let gates_on_permissions = std::fs::read_to_string(&gradle)
            .is_ok_and(|s| s.contains("piecePermissions.isNotEmpty()"));
        if entries.is_empty() && gates_on_permissions {
            eprintln!(
                "day: a dependency or Day.toml [[shortcuts]] contributes Android manifest \
                 components but no permissions. \
                 If this app's platform/android/app/build.gradle.kts still reads \
                 `if (piecePermissions.isNotEmpty() && pieceManifest.exists())`, change it to \
                 `if (pieceManifest.exists())` or the components will not be merged."
            );
        }
        std::fs::write(
            &overlay,
            pieces_manifest(
                &entries,
                &components,
                pieces.disable_native_heap_pointer_tagging,
            ),
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// What Gradle writes inside the staged build. Staging neither copies nor prunes these.
const GRADLE_OUTPUT_DIRS: [&str; 3] = ["build", ".gradle", ".kotlin"];

/// Mirror the plugin sources in `src` into `dest`. Unchanged files keep their bytes and mtimes, so
/// an unchanged plugin is not recompiled; files the source no longer has are removed.
fn stage_gradle_plugin(src: &Path, dest: &Path) -> Result<(), String> {
    let mut expected = HashSet::new();
    copy_plugin_tree(src, dest, true, &mut expected)?;
    prune_plugin_tree(dest, true, &expected);
    Ok(())
}

fn is_gradle_output(name: &std::ffi::OsStr) -> bool {
    name.to_str()
        .is_some_and(|n| GRADLE_OUTPUT_DIRS.contains(&n))
}

fn copy_plugin_tree(
    src: &Path,
    dest: &Path,
    top: bool,
    expected: &mut HashSet<std::path::PathBuf>,
) -> Result<(), String> {
    std::fs::create_dir_all(dest).map_err(|e| format!("{}: {e}", dest.display()))?;
    let rd = std::fs::read_dir(src).map_err(|e| format!("{}: {e}", src.display()))?;
    for entry in rd.flatten() {
        let name = entry.file_name();
        if top && is_gradle_output(&name) {
            continue;
        }
        let (from, to) = (entry.path(), dest.join(&name));
        if from.is_dir() {
            copy_plugin_tree(&from, &to, false, expected)?;
        } else {
            copy_if_changed(&from, &to)?;
        }
        expected.insert(to);
    }
    Ok(())
}

fn prune_plugin_tree(dir: &Path, top: bool, expected: &HashSet<std::path::PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in rd.flatten() {
        let path = entry.path();
        if top && is_gradle_output(&entry.file_name()) {
            continue;
        }
        if !expected.contains(&path) {
            let _ = if path.is_dir() {
                std::fs::remove_dir_all(&path)
            } else {
                std::fs::remove_file(&path)
            };
        } else if path.is_dir() {
            prune_plugin_tree(&path, false, expected);
        }
    }
}

/// Everything outside `<!-- … -->`. Used for validation only; the comments are kept in the
/// generated overlay, where they explain to a reader which crate contributed what.
fn strip_xml_comments(xml: &str) -> String {
    let mut out = String::with_capacity(xml.len());
    let mut rest = xml;
    while let Some(start) = rest.find("<!--") {
        out.push_str(&rest[..start]);
        match rest[start..].find("-->") {
            Some(end) => rest = &rest[start + end + 3..],
            // An unterminated comment swallows the remainder, which is what a parser would do.
            None => return out,
        }
    }
    out.push_str(rest);
    out
}

/// Read and validate each contributed manifest fragment. The fragment holds only the elements that
/// belong inside `<application>`; rejecting a wrapper here turns a confusing AGP merge failure into
/// a build error naming the file.
fn read_manifest_components(paths: &[String]) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    for path in paths {
        let body = std::fs::read_to_string(path)
            .map_err(|e| format!("manifest-components {path}: {e}"))?;
        let trimmed = body.trim();
        if trimmed.is_empty() {
            return Err(format!("manifest-components {path}: file is empty"));
        }
        // Look for a wrapper only outside comments: a fragment's header comment routinely
        // mentions `<application>` while explaining that it must not contain one, and matching
        // that would reject a correct file (it rejected this crate's own reference fragment).
        let code = strip_xml_comments(trimmed);
        if code.contains("<manifest") || code.contains("<application") {
            return Err(format!(
                "manifest-components {path}: contains a <manifest>/<application> wrapper — the \
                 file must hold ONLY the elements that go inside <application> (the CLI adds the \
                 wrapper)"
            ));
        }
        out.push(trimmed.to_string());
    }
    Ok(out)
}

/// The overlay: the `<uses-permission>`s, plus any `<application>` components pieces/parts
/// declared, merged into the app manifest by AGP's manifest merger (which also dedups against any
/// the app already declares).
/// Fold `<activity>` fragments that name the same activity into one element: the first
/// fragment's opening tag (its attributes), then every fragment's children in order. The manifest
/// merger merges an activity across files by name, but within one file a second declaration is
/// an error ("duplicated with element declared at"). Other fragments pass through unchanged.
fn merge_activity_fragments(components: Vec<String>) -> Vec<String> {
    struct Activity {
        name: String,
        lead: String,
        open: String,
        body: String,
    }
    fn parse(fragment: &str) -> Option<Activity> {
        let trimmed = fragment.trim_end();
        let start = trimmed.find("<activity")?;
        if trimmed[start + 1..].contains("<activity") || !trimmed.ends_with("</activity>") {
            return None;
        }
        let open_end = start + trimmed[start..].find('>')?;
        if trimmed[..open_end].ends_with('/') {
            return None;
        }
        let open = &trimmed[start..=open_end];
        let at = open.find("android:name=\"")? + "android:name=\"".len();
        let name = open[at..].split('"').next()?.to_string();
        let body = &trimmed[open_end + 1..trimmed.len() - "</activity>".len()];
        Some(Activity {
            name,
            lead: trimmed[..start].to_string(),
            open: open.to_string(),
            body: body.to_string(),
        })
    }
    let mut out: Vec<Result<Activity, String>> = Vec::new();
    for fragment in components {
        match parse(&fragment) {
            Some(activity) => {
                let same = out
                    .iter_mut()
                    .find_map(|o| o.as_mut().ok().filter(|a| a.name == activity.name));
                match same {
                    Some(first) => {
                        first.lead.push_str(&activity.lead);
                        first.body.push_str(&activity.body);
                    }
                    None => out.push(Ok(activity)),
                }
            }
            None => out.push(Err(fragment)),
        }
    }
    out.into_iter()
        .map(|o| match o {
            Ok(a) => format!("{}{}{}</activity>", a.lead, a.open, a.body),
            Err(fragment) => fragment,
        })
        .collect()
}

fn pieces_manifest(
    permissions: &[crate::permissions::AndroidRaw],
    components: &[String],
    disable_pointer_tagging: bool,
) -> String {
    let mut s = String::from(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n\
         <!-- Generated by `day build` from Day.toml [permissions] and \
         [package.metadata.day.*] contributions. Do not edit. -->\n\
         <manifest xmlns:android=\"http://schemas.android.com/apk/res/android\">\n",
    );
    for perm in permissions {
        match perm.max_sdk {
            // The cap matters: an uncapped legacy storage permission makes stores flag the app for
            // requesting broad access that API 33+ replaced with the granular READ_MEDIA_* set.
            Some(max) => {
                let _ = writeln!(
                    s,
                    "    <uses-permission android:name=\"{}\" android:maxSdkVersion=\"{max}\" />",
                    perm.name
                );
            }
            None => {
                let _ = writeln!(s, "    <uses-permission android:name=\"{}\" />", perm.name);
            }
        }
    }
    if !components.is_empty() || disable_pointer_tagging {
        s.push_str(if disable_pointer_tagging {
            "    <application android:allowNativeHeapPointerTagging=\"false\">\n"
        } else {
            "    <application>\n"
        });
        for frag in components {
            for line in frag.lines() {
                if line.trim().is_empty() {
                    s.push('\n');
                } else {
                    s.push_str("        ");
                    s.push_str(line.trim_end());
                    s.push('\n');
                }
            }
        }
        s.push_str("    </application>\n");
    }
    s.push_str("</manifest>\n");
    s
}

// ===========================================================================
// iOS: a piece's Swift shims + SwiftPM package dependencies
// ===========================================================================

/// A SwiftPM package dependency declared by a piece (`[package.metadata.day.ios/macos]
/// .swift-packages`): **remote** (`url` + a version requirement) or **local** (`path`, relative to
/// the declaring crate; absolutized at discovery). Local packages are additionally scanned for
/// exportable public SwiftUI views (docs/swiftui.md); `day build` generates their provider glue
/// and day-build generates the app's typed `crate::swiftui::*` bindings from the same scan.
#[derive(Debug, Clone, Deserialize)]
struct SwiftPackage {
    #[serde(default)]
    url: Option<String>,
    /// A local package directory, relative to the declaring crate.
    #[serde(default)]
    path: Option<String>,
    #[serde(default)]
    from: Option<String>,
    #[serde(default)]
    exact: Option<String>,
    #[serde(default)]
    branch: Option<String>,
    #[serde(default)]
    revision: Option<String>,
    #[serde(default)]
    products: Vec<String>,
}

impl SwiftPackage {
    /// SwiftPM derives a package's identity from the last path component of its URL (sans
    /// `.git`), or of its directory, for a local package.
    fn identity(&self) -> String {
        let base = self.path.as_deref().or(self.url.as_deref()).unwrap_or("");
        base.trim_end_matches('/')
            .rsplit('/')
            .next()
            .unwrap_or(base)
            .trim_end_matches(".git")
            .to_string()
    }
    /// The library products to link: the declared list, or the package identity by convention
    /// (the scaffold layout `swift package init` produces).
    fn product_names(&self) -> Vec<String> {
        if self.products.is_empty() {
            vec![self.identity()]
        } else {
            self.products.clone()
        }
    }
    /// The `.package(…)` dependency clause.
    fn dependency_clause(&self) -> String {
        match &self.path {
            Some(p) => format!(".package(path: \"{p}\")"),
            None => format!(
                ".package(url: \"{}\", {})",
                self.url.as_deref().unwrap_or(""),
                self.requirement()
            ),
        }
    }
    /// The version requirement clause for `.package(url:, …)`.
    fn requirement(&self) -> String {
        if let Some(v) = &self.exact {
            format!("exact: \"{v}\"")
        } else if let Some(b) = &self.branch {
            format!("branch: \"{b}\"")
        } else if let Some(r) = &self.revision {
            format!("revision: \"{r}\"")
        } else {
            // Default to `from:` (allows compatible newer versions); fall back to any version.
            format!("from: \"{}\"", self.from.as_deref().unwrap_or("0.0.0"))
        }
    }
}

/// A string contribution, optionally requiring a feature of its declaring Cargo package.
///
/// The table form also carries keys the build does not read, such as `updates = false`, which
/// keeps daybrite/actions' native-deps check from proposing new versions of a Gradle dependency.
#[derive(Deserialize)]
#[serde(untagged)]
enum PackageString {
    Name(String),
    Table {
        name: String,
        #[serde(default)]
        feature: Option<String>,
    },
}
impl PackageString {
    fn enabled_name(&self, features: &[String]) -> Option<&str> {
        match self {
            Self::Name(name) => Some(name),
            Self::Table { name, feature } => feature
                .as_ref()
                .is_none_or(|feature| features.contains(feature))
                .then_some(name),
        }
    }
}

/// Explicit opt-in to a package contribution, optionally gated on its Cargo feature.
#[derive(Deserialize)]
#[serde(untagged)]
enum PackageFeatureGate {
    Always(bool),
    Feature { feature: String },
}
impl PackageFeatureGate {
    fn enabled(&self, features: &[String]) -> bool {
        match self {
            Self::Always(enabled) => *enabled,
            Self::Feature { feature } => features.contains(feature),
        }
    }
}

/// The `[package.metadata.day.ios]` / `[package.metadata.day.macos]` table, as declared by a piece
/// crate, or by the app itself (the app crate is in its own dependency closure, which is how an
/// app contributes Swift sources and packages).
#[derive(Deserialize, Default)]
struct AppleMeta {
    #[serde(default)]
    swift: StringOrVec,
    #[serde(default, rename = "swift-packages")]
    swift_packages: Vec<SwiftPackage>,
    /// System frameworks to link (e.g. `["WebKit"]`), so a piece needn't `dlopen` or
    /// hand-`#[link]`.
    #[serde(default)]
    frameworks: Vec<String>,
    /// System libraries required at the final Xcode link, such as c++ or z.
    #[serde(default)]
    libraries: Vec<PackageString>,
    #[serde(default, rename = "linker-options")]
    linker_options: Vec<PackageString>,
    #[serde(default, rename = "selective-archive-loading")]
    selective_archive_loading: Option<PackageFeatureGate>,
    /// The minimum platform version this contribution needs (e.g. `"16.0"`). The generated
    /// package's floor (and the leg's deployment target) is the max across contributions.
    #[serde(default)]
    platform: Option<String>,
}

/// The resolved Apple-leg contributions across all pieces in the app's dependency closure.
#[derive(Default)]
struct ApplePieces {
    /// `(namespace, absolute dir)` Swift source dirs to compile; the namespace (the piece's crate
    /// name) subfolders the staged shims so two pieces' files can't collide.
    swift_dirs: Vec<(String, String)>,
    /// SwiftPM package dependencies (deduped by identity).
    packages: Vec<SwiftPackage>,
    /// System frameworks the app links (deduped).
    frameworks: Vec<String>,
    libraries: Vec<String>,
    linker_options: Vec<String>,
    selective_archive_loading: bool,
    /// The max `platform` floor across contributions (`None` = every contribution is fine with
    /// the leg's default).
    platform: Option<String>,
    /// Local packages to scan for exportable SwiftUI views: `(identity, absolute dir)`.
    scan_roots: Vec<(String, String)>,
    /// Whether `day-piece-swiftui` is in the closure; the generated provider glue subclasses the
    /// base class its shim stages, so without it the view export is skipped (with a warning).
    has_swiftui_piece: bool,
}

/// The higher of two dotted platform versions ("16.0" vs "9.4"), numerically per component.
fn max_platform(a: &str, b: &str) -> String {
    fn key(v: &str) -> Vec<u32> {
        v.split('.')
            .map(|c| c.trim().parse().unwrap_or(0))
            .collect()
    }
    if key(b) > key(a) {
        b.to_string()
    } else {
        a.to_string()
    }
}

/// Resolve every piece in the app's dependency closure for one Apple leg (`("ios", ["uikit"])` or
/// `("macos", ["appkit"])`) and collect its Swift dirs, SwiftPM packages, frameworks, and floor.
fn resolve_apple(
    project: &Project,
    features: &[&str],
    platform_key: &str,
) -> Result<ApplePieces, String> {
    let meta = cargo_metadata_for_contributions(project, features)?;
    collect_apple(&meta, platform_key)
}

fn collect_apple(meta: &Metadata, platform_key: &str) -> Result<ApplePieces, String> {
    let in_closure = closure(meta);

    let mut pieces = ApplePieces::default();
    let mut seen_dirs = HashSet::new();
    let mut seen_pkgs = HashSet::new();
    for pkg in &meta.packages {
        if !in_closure.contains(&pkg.id) {
            continue;
        }
        if pkg.name == "day-piece-swiftui" {
            pieces.has_swiftui_piece = true;
        }
        let Some(apple) = piece_meta::<AppleMeta>(pkg, platform_key) else {
            continue;
        };
        let crate_dir = Path::new(&pkg.manifest_path)
            .parent()
            .unwrap_or(Path::new("."));
        let namespace = crate_dir
            .file_name()
            .map_or_else(|| "piece".into(), |s| s.to_string_lossy().into_owned());
        for rel in &apple.swift.0 {
            let dir = crate_dir.join(rel);
            if !dir.is_dir() {
                eprintln!(
                    "day: {} swift dir \"{}\" not found — skipping",
                    pkg.id,
                    dir.display()
                );
                continue;
            }
            let abs = dir.to_string_lossy().into_owned();
            if seen_dirs.insert(abs.clone()) {
                pieces.swift_dirs.push((namespace.clone(), abs));
            }
        }
        for mut spkg in apple.swift_packages {
            if let Some(rel) = &spkg.path {
                // Local package: absolutize against the declaring crate, validate, and record it
                // as a scan root for the SwiftUI view export.
                let dir = crate_dir.join(rel);
                if !dir.join("Package.swift").is_file() {
                    eprintln!(
                        "day: {} swift package \"{}\" not found (no Package.swift) — skipping",
                        pkg.id,
                        dir.display()
                    );
                    continue;
                }
                let abs = dir.to_string_lossy().into_owned();
                spkg.path = Some(abs.clone());
                if seen_pkgs.insert(format!("path:{abs}")) {
                    pieces.scan_roots.push((spkg.identity(), abs));
                    pieces.packages.push(spkg);
                }
            } else if spkg.url.is_some() {
                if seen_pkgs.insert(spkg.identity()) {
                    pieces.packages.push(spkg);
                }
            } else {
                eprintln!(
                    "day: {} has a swift-packages entry with neither `url` nor `path` — skipping",
                    pkg.id
                );
            }
        }
        let features = meta
            .resolve
            .as_ref()
            .and_then(|r| r.nodes.iter().find(|n| n.id == pkg.id))
            .map_or_default(|n| n.features.as_slice());
        pieces.selective_archive_loading |= apple
            .selective_archive_loading
            .as_ref()
            .is_some_and(|gate| gate.enabled(features));
        for option in &apple.linker_options {
            if let Some(name) = option.enabled_name(features) {
                if !name.starts_with('-')
                    || !name
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || "_-".contains(c))
                {
                    return Err(format!(
                        "{} has invalid Apple linker option {name:?}",
                        pkg.name
                    ));
                }
                if !pieces.linker_options.iter().any(|n| n == name) {
                    pieces.linker_options.push(name.to_owned());
                }
            }
        }
        for library in &apple.libraries {
            if let Some(name) = library.enabled_name(features) {
                if !name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "_+-".contains(c))
                    || name.is_empty()
                {
                    return Err(format!(
                        "{} has invalid Apple library name {name:?}",
                        pkg.name
                    ));
                }
                if !pieces.libraries.iter().any(|n| n == name) {
                    pieces.libraries.push(name.to_owned());
                }
            }
        }
        for fw in apple.frameworks {
            if !pieces.frameworks.contains(&fw) {
                pieces.frameworks.push(fw);
            }
        }
        if let Some(p) = apple.platform {
            pieces.platform = Some(match pieces.platform.take() {
                Some(cur) => max_platform(&cur, &p),
                None => p,
            });
        }
    }
    Ok(pieces)
}

pub(crate) fn apple_selective_archive_loading(
    project: &Project,
    feature: &str,
    platform: &str,
) -> Result<bool, String> {
    Ok(resolve_apple(project, &[feature], platform)?.selective_archive_loading)
}

/// Generate the local `DayPieces` SwiftPM package (Package.swift + staged Swift shims + generated
/// SwiftUI provider glue) under `build/day/ios/DayPieces`, from every piece's
/// `[package.metadata.day.ios]`. The app's `.xcodeproj` depends on this local package, so `day
/// build` (ios) calls this before `xcodebuild`. Always writes a valid package (an empty target
/// with a placeholder source when no pieces contribute), so the project's local-package reference
/// always resolves.
///
/// Returns the deployment-target override to pass to xcodebuild: `Some(floor)` when a
/// contribution's `platform` exceeds the scaffold Xcode project's checked-in value (a command-line
/// setting raises the app and the SwiftPM package targets; the Xcode project itself is never edited,
/// per §15.2 "aggregation never mutates the scaffolds").
pub fn write_ios_pieces(project: &Project) -> Result<Option<String>, String> {
    let pieces = resolve_apple(project, &["uikit"], "ios").unwrap_or_else(|e| {
        eprintln!("day: iOS piece discovery failed ({e}); building with framework pieces only");
        ApplePieces::default()
    });

    let pkg_dir = project.root.join("build/day/ios/DayPieces");
    let sources = pkg_dir.join("Sources/DayPieces");
    std::fs::create_dir_all(&sources).map_err(|e| e.to_string())?;
    // Staged like the macOS leg: only files whose bytes changed are written, and the strays are
    // pruned at the end. xcodebuild's llbuild keys on mtime + size, so rewriting this tree
    // wholesale (as this did before 2026-08) recompiled the whole DayPieces module every build.
    let mut expected: Vec<std::path::PathBuf> = Vec::new();

    // A placeholder keeps the target valid (≥1 source) even with no piece shims.
    let placeholder = sources.join("_DayPieces.swift");
    write_if_changed(
        &placeholder,
        "// Generated by `day build`. The DayPieces local package aggregates every standalone piece's\n\
         // iOS Swift shims and SwiftPM package dependencies (docs/extending.md). Do not edit.\n\
         enum _DayPieces {}\n",
    )?;
    expected.push(placeholder);

    // Stage every piece's Swift shim files under a per-crate subdir so they can't collide.
    for (namespace, dir) in &pieces.swift_dirs {
        sync_swift_dir(Path::new(dir), &sources.join(namespace), &mut expected)?;
    }

    // daybridge adapters (docs/bridge.md), staged per crate exactly as on the macOS leg.
    stage_bridge_swift(project, "ios", &["uikit"], &sources, &mut expected)?;

    // Exported SwiftUI views (docs/swiftui.md): scan local packages, generate provider glue.
    if let Some(glue) = render_view_glue(&pieces) {
        let path = sources.join("_DayViews.swift");
        write_if_changed(&path, &glue)?;
        expected.push(path);
    }

    // Processed images (§18.3): generate a Media.xcassets from the project's images/ into the target
    // so SwiftPM `.process` compiles it (actool) into the package's Assets.car.
    // uikit renders the imageset SVGs (`preserves-vector-representation`), so the only rasters
    // this catalog picks up are the fallbacks for art that has no SVG form (docs/vectors.md).
    let images = crate::resources::ResourceSet::scan(project, "uikit").images;
    let vectors: Vec<(String, std::path::PathBuf)> =
        std::fs::read_dir(crate::resources::vector_svg_dir(project))
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().and_then(|x| x.to_str()) == Some("svg"))
            .filter_map(|p| {
                let stem = p.file_stem()?.to_str()?.to_string();
                Some((stem, p))
            })
            .collect();
    let has_resources = crate::resources::apple::write_media_xcassets(&sources, &images, &vectors)?;

    // Bundled fonts (§18.4): copied verbatim into the target so SwiftPM `.copy`s the directory
    // into the DayPieces bundle (`DayPieces_DayPieces.bundle/fonts/…`; fonts must not be
    // `.process`ed). day-toolkit-uikit registers every file in there with CoreText at launch, and
    // build_ios lists the same paths in the app Info.plist's UIAppFonts.
    let fonts = crate::resources::scan_fonts(project)?;
    if !fonts.is_empty() {
        let fdir = sources.join("fonts");
        std::fs::create_dir_all(&fdir).map_err(|e| e.to_string())?;
        for f in &fonts {
            let name = f.path.file_name().ok_or("font file name")?;
            copy_if_changed(&f.path, &fdir.join(name))?;
        }
    }
    // Both trees are written by other generators (write_media_xcassets above, the fonts loop
    // here); collect what they produced so the prune below keeps it.
    collect_files(&sources.join("Media.xcassets"), &mut expected);
    collect_files(&sources.join("fonts"), &mut expected);
    prune_except(&sources, &expected.into_iter().collect());

    // A project declaring no target at all gets day-toolkit-uikit's floor, the scaffold's value.
    let app_floor = apple_ios_target(project).unwrap_or_else(|| "15.0".into());
    let floor = ios_package_floor(&app_floor, pieces.platform.as_deref());
    write_if_changed(
        &pkg_dir.join("Package.swift"),
        &package_swift(
            &pieces,
            "ios",
            &format!(".iOS(\"{floor}\")"),
            false,
            has_resources,
            !fonts.is_empty(),
        ),
    )?;

    // Override only when the contributions exceed the scaffold's checked-in target, and never
    // lower a value the user set by hand.
    Ok((max_platform(&app_floor, &floor) != app_floor).then_some(floor))
}

/// The generated `DayPieces` package's minimum iOS: the APP's own checked-in deployment target,
/// raised by a contribution that needs more (docs/swiftui.md).
///
/// The baseline is the app's, not a constant. A hardcoded one cuts both ways: it may never
/// EXCEED the effective app target (xcodebuild errors, which is what the returned override
/// guarantees), and a target the app had lowered below it was silently raised back on every
/// xcodebuild invocation — so `IPHONEOS_DEPLOYMENT_TARGET` in `DayApp.xcconfig` decided nothing
/// and an app could not ship below the scaffold's 16.0.
fn ios_package_floor(app_target: &str, contributed: Option<&str>) -> String {
    match contributed {
        Some(p) => max_platform(app_target, p),
        None => app_target.to_string(),
    }
}

/// The highest deployment floor declared in the app's xcconfig or JSON project.
fn apple_ios_target(project: &Project) -> Option<String> {
    std::fs::read_to_string(project.root.join("platform/ios/DayApp.xcconfig"))
        .ok()
        .and_then(|text| ios_target_from_xcconfig(&text))
        .into_iter()
        .chain(crate::xcode::ios_deployment_targets(&project.root))
        .reduce(|a, b| max_platform(&a, &b))
}

fn ios_target_from_xcconfig(text: &str) -> Option<String> {
    text.lines()
        .filter_map(|l| {
            let (key, value) = l.trim().split_once('=')?;
            (key.trim() == "IPHONEOS_DEPLOYMENT_TARGET").then(|| value.trim().to_string())
        })
        .reduce(|a, b| max_platform(&a, &b))
}

/// Render the generated SwiftUI provider glue for every scan root (docs/swiftui.md), or `None`
/// when there is nothing to export. Skipped views are reported so a missing binding is never a
/// silent mystery; a scan failure degrades to a warning (the app still builds without the export).
fn render_view_glue(pieces: &ApplePieces) -> Option<String> {
    if pieces.scan_roots.is_empty() {
        return None;
    }
    if !pieces.has_swiftui_piece {
        eprintln!(
            "day: local Swift packages are declared but day-piece-swiftui is not a dependency — \
             skipping the SwiftUI view export (docs/swiftui.md)"
        );
        return None;
    }
    let mut scans = Vec::new();
    for (name, dir) in &pieces.scan_roots {
        match day_build::swiftui::scan_package(Path::new(dir)) {
            Ok(scan) => {
                for (view, reason) in &scan.skipped {
                    eprintln!("day: swiftui: {view} not exported — {reason}");
                }
                scans.push((name.clone(), scan));
            }
            Err(e) => eprintln!("day: swiftui view scan failed for {name}: {e}"),
        }
    }
    scans
        .iter()
        .any(|(_, s)| !s.views.is_empty())
        .then(|| day_build::swiftui::render_glue(&scans))
}

/// Copy every `.swift` file under `src` into `dest` (recursively), so a piece's shims join the
/// `DayPieces` target's sources.
/// The `[package.metadata.day.ohos]` table, as declared by a piece crate.
#[derive(Deserialize, Default)]
struct OhosMeta {
    /// Dirs (relative to the crate) of ArkTS sources staged into the app's hvigor project. Each
    /// dir must carry an `Index.ets` exporting `dayPiece: DayPieceModule` (docs/extending.md).
    #[serde(default)]
    ets: StringOrVec,
    /// HarmonyOS permissions the crate needs in `module.json5` (`ohos.permission.*`), for the
    /// `system_grant` ones no prompt covers and the platform-neutral `[package.metadata.day.
    /// permissions]` names therefore do not: Android's `[package.metadata.day.android]
    /// permissions`, for HarmonyOS.
    #[serde(default)]
    permissions: Vec<String>,
}

/// The raw HarmonyOS permissions every crate in the app's closure declares
/// (`[package.metadata.day.ohos] permissions`), sorted and deduplicated.
pub fn contributed_ohos_permissions(project: &Project) -> Vec<String> {
    let Ok(meta) = cargo_metadata_for_contributions(project, &["arkui"]) else {
        return Vec::new();
    };
    let reachable = closure(&meta);
    let mut out: Vec<String> = meta
        .packages
        .iter()
        .filter(|p| reachable.contains(&p.id))
        .filter_map(|p| piece_meta::<OhosMeta>(p, "ohos"))
        .flat_map(|m| m.permissions)
        .collect();
    out.sort();
    out.dedup();
    out
}

/// The resolved HarmonyOS contributions across all pieces in the app's dependency closure.
#[derive(Default)]
struct OhosPieces {
    /// The framework's ArkTS host (`platform/harmony/` in the day-toolkit-arkui crate: both abilities,
    /// both pages, the native module's typings; docs/harmonyos.md), resolved from wherever cargo
    /// has the crate, like the Java shim on Android. `None` when the day-toolkit-arkui checkout predates
    /// the host moving out of the app scaffold.
    host_dir: Option<String>,
    /// `(namespace, absolute dir)` ArkTS dirs to stage; the namespace (the piece's crate name)
    /// subfolders them so two pieces' files can't collide, as on iOS.
    ets_dirs: Vec<(String, String)>,
}

/// Resolve every piece in the app's HarmonyOS dependency closure (features = `["arkui"]`) and
/// collect its ArkTS dirs.
fn resolve_ohos(project: &Project, features: &[&str]) -> Result<OhosPieces, String> {
    let meta = cargo_metadata_for_contributions(project, features)?;
    let in_closure = closure(&meta);

    let mut pieces = OhosPieces::default();
    let mut seen = HashSet::new();
    for pkg in &meta.packages {
        if !in_closure.contains(&pkg.id) {
            continue;
        }
        // The framework's ArkTS host rides with the day-toolkit-arkui crate (§17.1), the way the Java
        // shim rides with day-toolkit-material, resolved from wherever cargo checked it out.
        if pkg.name == "day-toolkit-arkui" {
            let host = Path::new(&pkg.manifest_path)
                .parent()
                .unwrap_or(Path::new("."))
                .join("platform/harmony");
            if host.join("ets/Index.ets").is_file() {
                pieces.host_dir = Some(host.to_string_lossy().into_owned());
            }
        }
        let Some(ohos) = piece_meta::<OhosMeta>(pkg, "ohos") else {
            continue;
        };
        let crate_dir = Path::new(&pkg.manifest_path)
            .parent()
            .unwrap_or(Path::new("."));
        let namespace = crate_dir
            .file_name()
            .map_or_else(|| "piece".into(), |s| s.to_string_lossy().into_owned());
        for rel in &ohos.ets.0 {
            let dir = crate_dir.join(rel);
            if !dir.is_dir() {
                eprintln!(
                    "day: {} ets dir \"{}\" not found — skipping",
                    pkg.id,
                    dir.display()
                );
                continue;
            }
            if !dir.join("Index.ets").is_file() {
                eprintln!(
                    "day: {} ets dir \"{}\" has no Index.ets (the `dayPiece` entry module) — skipping",
                    pkg.id,
                    dir.display()
                );
                continue;
            }
            let abs = dir.to_string_lossy().into_owned();
            if seen.insert(abs.clone()) {
                pieces.ets_dirs.push((namespace.clone(), abs));
            }
        }
    }
    pieces.ets_dirs.sort();
    Ok(pieces)
}

/// Stage every piece's ArkTS into the hvigor project's `entry/src/main/ets/daypieces/` and generate
/// the two files the host page leans on: `DayPiece.ets` (the `DayPieceModule` interface both sides
/// implement) and `DayPieces.ets` (the aggregator whose `registerDayPieces(uiContext)` hands the
/// native shim one factory + command sink + disposer for all pieces). Hvigor compiles ArkTS only
/// from inside the module, so these land in the staged hvigor project under build/day.
/// Always writes both generated files, even with no contributing piece,
/// because the host page imports them unconditionally.
pub fn write_ohos_pieces(project: &Project, harmony: &Path) -> Result<(), String> {
    let pieces = resolve_ohos(project, &["arkui"]).unwrap_or_else(|e| {
        eprintln!(
            "day: HarmonyOS piece discovery failed ({e}); building with framework pieces only"
        );
        OhosPieces::default()
    });

    let dir = harmony.join("entry/src/main/ets/daypieces");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    // Touch only what changed, then prune, so a removed piece leaves no stale module the
    // aggregator won't import but hvigor would still compile, and so an unchanged tree does not
    // restamp every .ets and re-run the ArkTS compile (DESIGN.md §17.5).
    let mut expected: Vec<std::path::PathBuf> = Vec::new();

    let contract = dir.join("DayPiece.ets");
    write_if_changed(&contract, DAY_PIECE_ETS)?;
    expected.push(contract);
    for (namespace, src) in &pieces.ets_dirs {
        sync_ets_dir(Path::new(src), &dir.join(namespace), &mut expected)?;
    }
    let aggregator = dir.join("DayPieces.ets");
    write_if_changed(&aggregator, &day_pieces_ets(&pieces))?;
    expected.push(aggregator);
    prune_except(&dir, &expected.into_iter().collect());

    // daybridge ArkTS arms (docs/bridge.md) live in their own tree beside the pieces, with their
    // own aggregator, so the two generators never contend over one directory.
    crate::bridge::write_arkts(harmony, &crate::bridge::stage(project, "ohos", &["arkui"]))?;

    write_ohos_host(harmony, pieces.host_dir.as_deref())
}

/// Stage the framework's ArkTS host into the hvigor project (docs/harmonyos.md): the abilities
/// and pages into `entry/src/main/ets/day/`, the native module's typings (with the
/// `oh-package.json5` that makes them a local ohpm package) into `entry/src/main/cpp/types/libentry/`,
/// plus the page list and start-window colors those files reference. All in the staged project; a
/// scaffold since 2026-09 checks in only the hvigor skeleton (module.json5 points here).
///
/// A project that still carries its own host page (`entry/src/main/ets/pages/Index.ets`, the
/// pre-2026-09 layout) keeps it: nothing is staged over it, and a one-time note says how to
/// move on. Its module.json5 still names its own abilities, so a staged copy would compile as
/// dead weight at best and shadow a page the app edited at worst.
fn write_ohos_host(harmony: &Path, host_dir: Option<&str>) -> Result<(), String> {
    let module = harmony.join("entry/src/main");
    if module.join("ets/pages/Index.ets").is_file() {
        static HINTED: std::sync::Once = std::sync::Once::new();
        HINTED.call_once(|| {
            crate::ops::status(
                "Note",
                "platform/harmony carries its own ArkTS host page (entry/src/main/ets/pages/Index.ets); \
                 day now stages the framework's from the day-toolkit-arkui crate — delete the app's copies \
                 (ets/pages, ets/entryability, cpp/types, main_pages.json, sign-hap.mjs) and point \
                 module.json5's srcEntry at ./ets/day/ to adopt it (docs/harmonyos.md)",
            );
        });
        return Ok(());
    }
    let Some(host) = host_dir else {
        return Err(
            "the day-toolkit-arkui crate this app depends on ships no platform/harmony/ host (its ArkTS \
             abilities and pages) — the app's hvigor project declares no host of its own either, so \
             there is nothing for hvigor to build. Depend on a day checkout from 2026-09 or later, \
             or restore the app's own host page under entry/src/main/ets/pages/ (docs/harmonyos.md)"
                .into(),
        );
    };
    let host = Path::new(host);

    let ets = module.join("ets/day");
    let mut expected: Vec<std::path::PathBuf> = Vec::new();
    sync_ets_dir(&host.join("ets"), &ets, &mut expected)?;
    prune_except(&ets, &expected.into_iter().collect());

    let types = module.join("cpp/types/libentry");
    std::fs::create_dir_all(&types).map_err(|e| format!("{}: {e}", types.display()))?;
    copy_if_changed(&host.join("types/Index.d.ts"), &types.join("Index.d.ts"))?;
    write_if_changed(&types.join("oh-package.json5"), LIBENTRY_OH_PACKAGE)?;

    let profile = module.join("resources/base/profile");
    std::fs::create_dir_all(&profile).map_err(|e| format!("{}: {e}", profile.display()))?;
    write_if_changed(&profile.join("main_pages.json"), MAIN_PAGES_JSON)?;
    for (dir, json) in [("base", START_COLOR_LIGHT), ("dark", START_COLOR_DARK)] {
        let element = module.join("resources").join(dir).join("element");
        std::fs::create_dir_all(&element).map_err(|e| format!("{}: {e}", element.display()))?;
        write_if_changed(&element.join("color.json"), json)?;
    }
    Ok(())
}

/// The local ohpm package that carries the native module's type declarations: `entry`'s
/// oh-package.json5 depends on `libentry.so` by this path.
const LIBENTRY_OH_PACKAGE: &str = r#"{
  "name": "libentry.so",
  "types": "./Index.d.ts",
  "version": "1.0.0",
  "description": "Day HarmonyOS ArkUI backend native module (Rust cdylib) — staged by `day build`"
}
"#;

/// The module's page list: the framework's two pages, at the staged path module.json5 names.
const MAIN_PAGES_JSON: &str = r#"{
  "src": [
    "day/Index",
    "day/DayWindow"
  ]
}
"#;

/// `$color:start_window_background`, the launch frame's ground per color mode.
const START_COLOR_LIGHT: &str =
    "{ \"color\": [ { \"name\": \"start_window_background\", \"value\": \"#FFFFFF\" } ] }\n";
const START_COLOR_DARK: &str =
    "{ \"color\": [ { \"name\": \"start_window_background\", \"value\": \"#1A1A1C\" } ] }\n";

/// The generated `DayPieceModule` contract between a piece's ArkTS and the aggregator.
/// Written verbatim every build so the two generated files always agree.
const DAY_PIECE_ETS: &str = r"// Generated by `day build`. The contract between a standalone piece's ArkTS and the generated
// aggregator (docs/extending.md). Do not edit.
import { FrameNode, UIContext } from '@kit.ArkUI';

export interface DayPieceModule {
  // The piece kind this module renders, matching the Rust `KIND` (e.g. 'day.piece.webview').
  kind: string;
  // Build the component and return its FrameNode; undefined declines the node (Day then renders
  // its placeholder leaf). `props` is whatever the piece's Rust renderer encoded.
  make: (ui: UIContext, id: number, props: string) => FrameNode | undefined;
  // A command from the piece's Rust renderer. `cmd`/`arg` are the piece's own vocabulary.
  update: (id: number, cmd: string, arg: string) => void;
  // Release everything held for `id`; Day disposed the node.
  dispose: (id: number) => void;
  // Optional, before a dayscript screenshot: resolve once every live node of this kind has
  // committed whatever it renders outside ArkUI's own frame (a web view's renderer frame).
  // ArkUI's render checkpoint cannot see that work, and a capture must not wait forever on a
  // node that paints nothing, so a settle caps its own wait.
  settle?: () => Promise<void>;
}
";

/// Render the aggregator for the resolved pieces.
fn day_pieces_ets(pieces: &OhosPieces) -> String {
    let mut imports = String::new();
    let mut entries = String::new();
    for (i, (namespace, _)) in pieces.ets_dirs.iter().enumerate() {
        let _ = writeln!(
            imports,
            "import {{ dayPiece as dayPiece{i} }} from './{namespace}/Index';"
        );
        let _ = writeln!(entries, "  dayPiece{i},");
    }
    format!(
        r"// Generated by `day build`. Registers every standalone piece's ArkTS component with the native
// shim (docs/extending.md): one factory, one command sink, one disposer for all of them. Do not edit.
import nativeEntry from 'libentry.so';
import {{ FrameNode, UIContext }} from '@kit.ArkUI';
import {{ DayPieceModule }} from './DayPiece';
{imports}
const dayPieces: DayPieceModule[] = [
{entries}];

// Which module owns a live node, so commands and disposal reach the right piece.
const dayPieceOwners: Map<number, DayPieceModule> = new Map();
let dayPieceModules: DayPieceModule[] = [];

// Before a dayscript screenshot (DayCapture.ets): every module with a `settle` reports when its
// nodes' out-of-frame rendering has committed. Settled all at once, not one after another.
export function settleDayPieces(): Promise<void> {{
  const waits: Promise<void>[] = [];
  for (const m of dayPieceModules) {{
    if (m.settle !== undefined) {{
      waits.push(m.settle());
    }}
  }}
  return Promise.all(waits).then((): void => {{}});
}}

// Call once, before `start()`: a piece node can be realized during the first tree build.
// `builtins` are the framework's own ArkTS-only components, which the host page passes in (the
// menu-style picker's Select); an app's piece of the same kind wins over one of them.
export function registerDayPieces(ui: UIContext, builtins: DayPieceModule[] = []): void {{
  const modules: DayPieceModule[] = dayPieces.concat(builtins);
  dayPieceModules = modules;
  nativeEntry.registerPiece(
    (kind: string, id: number, props: string): FrameNode | undefined => {{
      for (const m of modules) {{
        if (m.kind === kind) {{
          const node: FrameNode | undefined = m.make(ui, id, props);
          if (node !== undefined) {{
            dayPieceOwners.set(id, m);
          }}
          return node;
        }}
      }}
      return undefined;
    }},
    (id: number, cmd: string, arg: string): void => {{
      dayPieceOwners.get(id)?.update(id, cmd, arg);
    }},
    (id: number): void => {{
      const m: DayPieceModule | undefined = dayPieceOwners.get(id);
      if (m !== undefined) {{
        dayPieceOwners.delete(id);
        m.dispose(id);
      }}
    }}
  );
}}
"
    )
}

/// Copy a piece's ArkTS sources (`.ets`) into the project, recursively. The HarmonyOS counterpart
/// of [`sync_swift_dir`], and mtime-stable for the same reason: hvigor's incremental compile keys
/// on timestamps.
fn sync_ets_dir(
    src: &Path,
    dest: &Path,
    expected: &mut Vec<std::path::PathBuf>,
) -> Result<(), String> {
    std::fs::create_dir_all(dest).map_err(|e| e.to_string())?;
    let rd = std::fs::read_dir(src).map_err(|e| format!("{}: {e}", src.display()))?;
    for entry in rd.flatten() {
        let path = entry.path();
        if path.is_dir() {
            sync_ets_dir(&path, &dest.join(entry.file_name()), expected)?;
        } else if path.extension().and_then(|e| e.to_str()) == Some("ets") {
            let target = dest.join(entry.file_name());
            copy_if_changed(&path, &target)?;
            expected.push(target);
        }
    }
    Ok(())
}

/// Render the generated `DayPieces/Package.swift` for one Apple leg. When `has_resources`, the
/// target processes the generated `Media.xcassets` (§18.3); SwiftPM runs `actool` → an optimized
/// `Assets.car` in the package's resource bundle, which `day-toolkit-uikit` loads images from by name.
/// When `has_fonts`, the staged `fonts/` directory is `.copy`d verbatim into the same bundle
/// (§18.4). The macOS leg passes `static_product` (its archive is linked into the cargo binary)
/// and neither resource kind (`pack/macos.rs` ships those via `Contents/Resources`).
fn package_swift(
    pieces: &ApplePieces,
    meta_key: &str,
    platform_clause: &str,
    static_product: bool,
    has_resources: bool,
    has_fonts: bool,
) -> String {
    let deps: String = pieces.packages.iter().fold(String::new(), |mut out, p| {
        let _ = writeln!(out, "        {},", p.dependency_clause());
        out
    });
    let products: String = pieces
        .packages
        .iter()
        .flat_map(|p| {
            let id = p.identity();
            p.product_names().into_iter().map(move |prod| {
                format!("            .product(name: \"{prod}\", package: \"{id}\"),\n")
            })
        })
        .collect();
    // System frameworks link on the target (`.linkedFramework`), so a piece can declare `frameworks =
    // ["WebKit"]` instead of `dlopen`ing or hand-`#[link]`ing them; they reach the app via DayPieces.
    let linker: String = if pieces.frameworks.is_empty()
        && pieces.libraries.is_empty()
        && pieces.linker_options.is_empty()
    {
        String::new()
    } else {
        let fws: String = pieces.frameworks.iter().fold(String::new(), |mut out, f| {
            let _ = write!(out, ".linkedFramework(\"{f}\"), ");
            out
        });
        let libs: String = pieces.libraries.iter().fold(String::new(), |mut out, l| {
            let _ = write!(out, ".linkedLibrary(\"{l}\"), ");
            out
        });
        let opts: String = pieces
            .linker_options
            .iter()
            .fold(String::new(), |mut out, o| {
                let _ = write!(out, ".unsafeFlags([\"-Xlinker\", \"{o}\"]), ");
                out
            });
        format!(", linkerSettings: [{fws}{libs}{opts}]")
    };
    // App images (§18.3) staged as a `.process`ed asset catalog next to the shims; app fonts
    // (§18.4) as a `.copy`d directory (font files must reach the bundle byte-identical).
    let mut entries: Vec<&str> = Vec::new();
    if has_resources {
        entries.push(".process(\"Media.xcassets\")");
    }
    if has_fonts {
        entries.push(".copy(\"fonts\")");
    }
    let resources = if entries.is_empty() {
        String::new()
    } else {
        format!(", resources: [{}]", entries.join(", "))
    };
    let product_type = if static_product {
        "type: .static, "
    } else {
        ""
    };
    format!(
        "// swift-tools-version:5.9\n\
         // Generated by `day build` from standalone pieces' [package.metadata.day.{meta_key}]. Do not edit.\n\
         import PackageDescription\n\n\
         let package = Package(\n\
         \x20   name: \"DayPieces\",\n\
         \x20   platforms: [{platform_clause}],\n\
         \x20   products: [.library(name: \"DayPieces\", {product_type}targets: [\"DayPieces\"])],\n\
         \x20   dependencies: [\n{deps}    ],\n\
         \x20   targets: [\n\
         \x20       .target(name: \"DayPieces\", dependencies: [\n{products}        ], path: \"Sources/DayPieces\"{resources}{linker}),\n\
         \x20   ]\n\
         )\n"
    )
}

// ===========================================================================
// macOS: the appkit leg's Swift contributions (docs/swiftui.md)
// ===========================================================================

/// Generate the local `DayPieces` SwiftPM package under `build/day/macos/DayPieces` from every
/// piece's `[package.metadata.day.macos]`, the macOS analog of [`write_ios_pieces`], minus the
/// resource legs (the `day xcode-backend stage-resources` phase owns those). The Xcode host
/// references the package unconditionally, so it is written even when
/// nothing contributes Swift; an empty package must still exist for xcodebuild to resolve.
///
/// Unlike the iOS leg this stages **only files whose bytes changed** (and prunes the rest):
/// churned mtimes would make Xcode's incremental SwiftPM build recompile from scratch each
/// time (§17.5's touch-only-when-changed rule).
pub fn write_macos_pieces(project: &Project) -> Result<(), String> {
    let pieces = resolve_apple(project, &["appkit"], "macos").unwrap_or_else(|e| {
        eprintln!("day: macOS piece discovery failed ({e}); building without Swift contributions");
        ApplePieces::default()
    });

    let pkg_dir = project.root.join("build/day/macos/DayPieces");
    let sources = pkg_dir.join("Sources/DayPieces");
    std::fs::create_dir_all(&sources).map_err(|e| e.to_string())?;
    let mut expected: Vec<std::path::PathBuf> = Vec::new();

    // A placeholder keeps the target valid (≥1 source) even with package-only contributions.
    let placeholder = sources.join("_DayPieces.swift");
    write_if_changed(
        &placeholder,
        "// Generated by `day build`. The DayPieces local package aggregates every standalone piece's\n\
         // macOS Swift shims and SwiftPM package dependencies (docs/extending.md). Do not edit.\n\
         enum _DayPieces {}\n",
    )?;
    expected.push(placeholder);

    for (namespace, dir) in &pieces.swift_dirs {
        sync_swift_dir(Path::new(dir), &sources.join(namespace), &mut expected)?;
    }

    // daybridge adapters (docs/bridge.md): generated per crate into its OUT_DIR, staged here under
    // the crate's own namespace so two bridged crates cannot collide in the one Swift module.
    stage_bridge_swift(project, "macos", &["appkit"], &sources, &mut expected)?;

    if let Some(glue) = render_view_glue(&pieces) {
        let path = sources.join("_DayViews.swift");
        write_if_changed(&path, &glue)?;
        expected.push(path);
    }

    prune_except(&sources, &expected.into_iter().collect());

    // SwiftUI needs a meaningful baseline; 13.0 is the floor of the APIs the docs promise
    // (Grid, NavigationSplitView-era layout) and of every Mac Day supports.
    let platform = max_platform("13.0", pieces.platform.as_deref().unwrap_or("13.0"));
    write_if_changed(
        &pkg_dir.join("Package.swift"),
        &package_swift(
            &pieces,
            "macos",
            &format!(".macOS(\"{platform}\")"),
            true,
            false,
            false,
        ),
    )?;

    Ok(())
}

/// Packages depending on day-bridge, as `(name, crate root)`, which the bridge
/// stager walks to find crates declaring a `bridge!` block (docs/bridge.md).
pub(crate) fn bridge_dependency_roots(
    project: &Project,
    features: Option<&[&str]>,
) -> Vec<(String, std::path::PathBuf)> {
    let metadata = match features {
        Some(features) => cargo_metadata_for_contributions(project, features),
        None => cargo_metadata_all_features(project),
    };
    let Ok(meta) = metadata else {
        return Vec::new();
    };
    bridge_roots_from_metadata(&meta)
}

fn bridge_roots_from_metadata(meta: &Metadata) -> Vec<(String, std::path::PathBuf)> {
    let active = closure(meta);
    meta.packages
        .iter()
        .filter(|pkg| active.contains(&pkg.id))
        .filter(|pkg| pkg.dependencies.iter().any(|dep| dep.name == "day-bridge"))
        .filter_map(|pkg| {
            Path::new(&pkg.manifest_path)
                .parent()
                .map(|dir| (pkg.name.clone(), dir.to_path_buf()))
        })
        .collect()
}

#[cfg(test)]
mod optional_bridge_tests {
    #[test]
    fn disabled_provider_and_unrelated_workspace_bridges_are_not_staged() {
        let mut fixture = serde_json::json!({
            "packages": [
                {"id":"app", "name":"app", "manifest_path":"/fixture/app/Cargo.toml"},
                {"id":"provider", "name":"provider", "manifest_path":"/fixture/provider/Cargo.toml",
                 "dependencies":[{"name":"day-bridge"}]},
                {"id":"other", "name":"other", "manifest_path":"/fixture/other/Cargo.toml",
                 "dependencies":[{"name":"day-bridge"}]}
            ],
            "resolve":{"root":"app", "nodes":[
                {"id":"app", "deps":[]}, {"id":"provider", "deps":[]}, {"id":"other", "deps":[]}
            ]}
        });
        let collect = |value: &serde_json::Value| {
            super::bridge_roots_from_metadata(&serde_json::from_value(value.clone()).unwrap())
        };
        assert_eq!(
            collect(&fixture),
            [] as [(std::string::String, std::path::PathBuf); 0]
        );
        fixture["resolve"]["nodes"][0]["deps"] = serde_json::json!([{"pkg":"provider"}]);
        assert_eq!(
            collect(&fixture),
            vec![("provider".into(), "/fixture/provider".into())]
        );
    }
}

/// Stage every bridged crate's generated Swift for `platform` into the `DayPieces` sources, one
/// namespace directory per crate. Returns quietly when no crate in the build declares a bridge.
///
/// Adapters come from source declarations in the selected feature graph (see `crate::bridge`).
/// Disabled optional dependencies must not contribute native source files.
fn stage_bridge_swift(
    project: &Project,
    platform: &str,
    features: &[&str],
    sources: &Path,
    expected: &mut Vec<std::path::PathBuf>,
) -> Result<(), String> {
    crate::bridge::stage(project, platform, features).write_swift(sources, expected)
}

/// Write `content` only when the file's bytes differ: generated trees must not churn mtimes, or
/// the incremental Swift build behind them recompiles on every `day build` (DESIGN.md §17.5's
/// touch-only-when-changed rule; `swift build` and hvigor key on mtime + size, unlike Gradle,
/// which content-hashes).
pub(crate) fn write_if_changed(path: &Path, content: &str) -> Result<(), String> {
    write_bytes_if_changed(path, content.as_bytes())
}

/// The binary counterpart of [`write_if_changed`], for fonts and image payloads.
pub(crate) fn write_bytes_if_changed(path: &Path, content: &[u8]) -> Result<(), String> {
    if std::fs::read(path).is_ok_and(|cur| cur == content) {
        return Ok(());
    }
    std::fs::write(path, content).map_err(|e| format!("{}: {e}", path.display()))
}

/// Copy `src` to `dest` only when the bytes differ. `std::fs::copy` always restamps the
/// destination (and does not carry the source mtime), so a plain copy of an unchanged file is
/// enough to invalidate the native build that consumes it.
pub(crate) fn copy_if_changed(src: &Path, dest: &Path) -> Result<(), String> {
    let content = std::fs::read(src).map_err(|e| format!("{}: {e}", src.display()))?;
    write_bytes_if_changed(dest, &content)
}

/// Record every existing file under `root` into `expected`, so [`prune_except`] keeps trees
/// written by another generator (the iOS `Media.xcassets`, the staged `fonts/`) instead of
/// deleting them as strays.
pub(crate) fn collect_files(root: &Path, expected: &mut Vec<std::path::PathBuf>) {
    let Ok(rd) = std::fs::read_dir(root) else {
        return;
    };
    for entry in rd.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_files(&path, expected);
        } else {
            expected.push(path);
        }
    }
}

/// Copy every `.swift` file under `src` into `dest` (recursively) via [`write_if_changed`],
/// recording each destination in `expected`, the mtime-stable counterpart of [`stage_swift_dir`].
fn sync_swift_dir(
    src: &Path,
    dest: &Path,
    expected: &mut Vec<std::path::PathBuf>,
) -> Result<(), String> {
    std::fs::create_dir_all(dest).map_err(|e| e.to_string())?;
    let rd = std::fs::read_dir(src).map_err(|e| format!("{}: {e}", src.display()))?;
    for entry in rd.flatten() {
        let path = entry.path();
        if path.is_dir() {
            sync_swift_dir(&path, &dest.join(entry.file_name()), expected)?;
        } else if path.extension().and_then(|e| e.to_str()) == Some("swift") {
            let content =
                std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            let target = dest.join(entry.file_name());
            write_if_changed(&target, &content)?;
            expected.push(target);
        }
    }
    Ok(())
}

/// Remove every file under `root` not in `expected` (and any directory left empty), so a removed
/// piece never leaves a stale shim behind, the pruning half of the mtime-stable staging.
pub(crate) fn prune_except(root: &Path, expected: &HashSet<std::path::PathBuf>) {
    for entry in std::fs::read_dir(root).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            prune_except(&path, expected);
            if std::fs::read_dir(&path).is_ok_and(|mut d| d.next().is_none()) {
                let _ = std::fs::remove_dir(&path);
            }
        } else if !expected.contains(&path) {
            let _ = std::fs::remove_file(&path);
        }
    }
}

/// Link each single-file `java` contribution under `build/day/android/piece-java`, in the directory
/// its `package` line names, and return that root for Gradle's `java.srcDirs` (`None`, with the
/// root removed, when there are none). Gradle compiles source roots and javac places a class by
/// its package, so a file kept beside a crate's Rust sources needs a root of its own. A link keeps
/// the crate's file the one that is edited and compiled. Links no longer contributed are pruned.
/// The link keeps the file's name, so a `.java` file must be named after its public class, as
/// javac requires.
pub(crate) fn link_java_files(
    project_root: &Path,
    files: &[std::path::PathBuf],
) -> Result<Option<std::path::PathBuf>, String> {
    let root = project_root.join("build/day/android/piece-java");
    if files.is_empty() {
        let _ = std::fs::remove_dir_all(&root);
        return Ok(None);
    }
    let mut staged: std::collections::HashMap<std::path::PathBuf, &Path> =
        std::collections::HashMap::new();
    for file in files {
        let source = std::fs::read_to_string(file)
            .map_err(|e| format!("java file {}: {e}", file.display()))?;
        let name = file
            .file_name()
            .ok_or_else(|| format!("java file {} has no file name", file.display()))?;
        let mut link = root.clone();
        for segment in jvm_package(&source).split('.').filter(|s| !s.is_empty()) {
            link.push(segment);
        }
        link.push(name);
        if let Some(other) = staged.get(&link) {
            return Err(format!(
                "java files {} and {} both belong at {}; rename one or move it to another package",
                other.display(),
                file.display(),
                link.strip_prefix(&root).unwrap_or(&link).display()
            ));
        }
        if let Some(dir) = link.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        link_file(file, &link)?;
        staged.insert(link, file);
    }
    prune_except(&root, &staged.into_keys().collect());
    Ok(Some(root))
}

/// Make `link` a symlink to `target`. The target is absolute: it sits in the crate, wherever cargo
/// keeps it, and `build/` is never moved with a checkout. A link already pointing at `target` is
/// left alone. Where no symlink can be made (Windows without the privilege) the file is copied,
/// and the copy is rewritten only when the source changes, so Gradle does not recompile it.
fn link_file(target: &Path, link: &Path) -> Result<(), String> {
    match std::fs::symlink_metadata(link) {
        Ok(meta) if meta.file_type().is_symlink() => {
            if std::fs::read_link(link).is_ok_and(|to| to == target) {
                return Ok(());
            }
            std::fs::remove_file(link).map_err(|e| format!("{}: {e}", link.display()))?;
        }
        // A copy made earlier on a host without symlinks.
        Ok(meta) if meta.is_file() => return copy_if_changed(target, link),
        Ok(_) => {
            std::fs::remove_dir_all(link).map_err(|e| format!("{}: {e}", link.display()))?;
        }
        Err(_) => {}
    }
    #[cfg(unix)]
    let linked = std::os::unix::fs::symlink(target, link).is_ok();
    #[cfg(windows)]
    let linked = std::os::windows::fs::symlink_file(target, link).is_ok();
    #[cfg(not(any(unix, windows)))]
    let linked = false;
    if linked {
        Ok(())
    } else {
        copy_if_changed(target, link)
    }
}

/// The package a Java or Kotlin source declares, or `""` for the default package. Reads past blank
/// lines, `//` and `/* */` comments, and Kotlin `@file:` annotations to the first declaration, so
/// `package a.b;` and Kotlin's `package a.b` both count.
fn jvm_package(source: &str) -> String {
    let mut in_comment = false;
    for line in source.lines() {
        let mut rest = line.trim();
        if in_comment {
            match rest.find("*/") {
                Some(end) => {
                    in_comment = false;
                    rest = rest[end + 2..].trim_start();
                }
                None => continue,
            }
        }
        while let Some(body) = rest.strip_prefix("/*") {
            if let Some(end) = body.find("*/") {
                rest = body[end + 2..].trim_start();
            } else {
                in_comment = true;
                rest = "";
            }
        }
        if rest.is_empty() || rest.starts_with("//") || rest.starts_with("@file:") {
            continue;
        }
        return match rest.strip_prefix("package") {
            Some(decl) if decl.starts_with(char::is_whitespace) => decl
                .trim_start()
                .split([';', ' ', '\t'])
                .next()
                .unwrap_or("")
                .to_string(),
            _ => String::new(),
        };
    }
    String::new()
}

#[cfg(test)]
mod tests {
    #[test]
    fn fragments_for_one_activity_merge_into_one_element() {
        let shortcuts = "<!-- shortcuts -->\n<activity android:name=\"dev.daybrite.day.bridge.DayActivity\">\n    <meta-data android:name=\"android.app.shortcuts\" android:resource=\"@xml/day_shortcuts\" />\n</activity>".to_string();
        let filters = "<activity android:name=\"dev.daybrite.day.bridge.DayActivity\" android:exported=\"true\">\n<intent-filter><action android:name=\"android.intent.action.SEND\"/></intent-filter>\n</activity>\n".to_string();
        let receiver = "<receiver android:name=\"a.B\" android:exported=\"false\" />".to_string();
        let merged = super::merge_activity_fragments(vec![shortcuts, receiver.clone(), filters]);
        assert_eq!(merged.len(), 2, "{merged:#?}");
        let activity = &merged[0];
        assert_eq!(activity.matches("<activity").count(), 1, "{activity}");
        assert!(activity.contains("android.app.shortcuts"));
        assert!(activity.contains("android.intent.action.SEND"));
        assert!(activity.ends_with("</activity>"));
        assert_eq!(merged[1], receiver);
        // Different activities stay apart.
        let other = "<activity android:name=\"x.Other\"><meta-data android:name=\"k\" android:value=\"v\"/></activity>".to_string();
        assert_eq!(
            super::merge_activity_fragments(vec![other.clone()]),
            vec![other]
        );
    }

    #[test]
    fn bridge_roots_use_resolved_dependency_names() {
        // Cargo's name is the real package, including renamed/workspace-inherited dependencies.
        let meta: super::Metadata = serde_json::from_value(serde_json::json!({
            "packages": [
                {"id":"yes", "name":"yes", "manifest_path":"yes/Cargo.toml",
                 "dependencies":[{"name":"day-bridge", "rename":"bridge_alias"}]},
                {"id":"no", "name":"no", "manifest_path":"no/Cargo.toml",
                 "metadata":{"note":"day-bridge"},
                 "dependencies":[{"name":"another-package", "rename":"day-bridge"}]}
            ]
        }))
        .unwrap();
        assert_eq!(
            super::bridge_roots_from_metadata(&meta),
            vec![("yes".into(), std::path::PathBuf::from("yes"))]
        );
    }

    /// A 64-bit ELF holding `sections` (name, bytes), laid out the way a linker would: data,
    /// then the name table, then the section headers.
    fn elf64(sections: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = vec![0u8; 64];
        out[..4].copy_from_slice(b"\x7fELF");
        out[4] = 2; // 64-bit
        out[5] = 1; // little-endian
        let mut placed = vec![(0usize, 0usize, 0usize)]; // the null section
        let mut names = vec![0u8];
        for (name, data) in sections {
            let n = names.len();
            names.extend_from_slice(name.as_bytes());
            names.push(0);
            placed.push((n, out.len(), data.len()));
            out.extend_from_slice(data);
        }
        let strtab_name = names.len();
        names.extend_from_slice(b".shstrtab\0");
        placed.push((strtab_name, out.len(), names.len()));
        out.extend_from_slice(&names);
        let shoff = out.len();
        for (n, at, len) in &placed {
            let mut h = [0u8; 64];
            h[..4].copy_from_slice(&(*n as u32).to_le_bytes());
            h[0x18..0x20].copy_from_slice(&(*at as u64).to_le_bytes());
            h[0x20..0x28].copy_from_slice(&(*len as u64).to_le_bytes());
            out.extend_from_slice(&h);
        }
        out[0x28..0x30].copy_from_slice(&(shoff as u64).to_le_bytes());
        out[0x3A..0x3C].copy_from_slice(&64u16.to_le_bytes());
        out[0x3C..0x3E].copy_from_slice(&(placed.len() as u16).to_le_bytes());
        out[0x3E..0x40].copy_from_slice(&((placed.len() - 1) as u16).to_le_bytes());
        out
    }

    /// The keep rules `java_class!` links into the app are found by section name and split into
    /// whole rules, padding and all.
    #[test]
    fn keep_rules_are_read_from_the_library_section() {
        let rules = b"-keep,includedescriptorclasses class a.B {\n    *** f(...);\n}\n\0\0-keep class c.D\n";
        let elf = elf64(&[(".text", b"code"), (KEEP_SECTION, rules)]);
        let section = elf_section(&elf, KEEP_SECTION).expect("the section is found");
        assert_eq!(section, rules);
        assert_eq!(
            keep_rules(section),
            vec![
                "-keep,includedescriptorclasses class a.B {\n    *** f(...);\n}\n".to_string(),
                "-keep class c.D\n".to_string(),
            ]
        );
        assert_eq!(elf_section(&elf, "missing"), None);
        assert_eq!(elf_section(b"not an elf", KEEP_SECTION), None);
    }

    /// A piece the app reaches only through another crate gets no `<pkg>/<backend>` feature (cargo
    /// would refuse it: not a direct dependency); the crate in between forwards it instead, and
    /// it is that crate's own feature the union names.
    #[test]
    fn backend_features_name_only_direct_dependencies() {
        let piece = |id: &str, backends: &[&str]| {
            serde_json::json!({"id": id, "name": id, "manifest_path": format!("{id}/Cargo.toml"),
                "metadata": {"day": {"piece": {"backends": backends}}}})
        };
        let meta: super::Metadata = serde_json::from_value(serde_json::json!({
            "packages": [
                {"id":"app", "name":"app", "manifest_path":"app/Cargo.toml"},
                piece("day-piece-lottie-gallery", &["appkit", "uikit"]),
                piece("day-piece-lottie", &["appkit", "uikit"]),
                piece("day-piece-charts-gallery", &[]),
                piece("direct-piece", &["gtk"]),
            ],
            "resolve": {"root": "app", "nodes": [
                {"id":"app", "deps":[{"pkg":"day-piece-lottie-gallery"},
                    {"pkg":"day-piece-charts-gallery"}, {"pkg":"direct-piece"}]},
                {"id":"day-piece-lottie-gallery", "deps":[{"pkg":"day-piece-lottie"}]},
                {"id":"day-piece-lottie", "deps":[]},
                {"id":"day-piece-charts-gallery", "deps":[]},
                {"id":"direct-piece", "deps":[]},
            ]}
        }))
        .unwrap();
        assert_eq!(
            super::backend_features(&meta, "appkit"),
            vec!["day-piece-lottie-gallery/appkit".to_string()]
        );
        assert_eq!(
            super::backend_features(&meta, "gtk"),
            vec!["direct-piece/gtk".to_string()]
        );
        // With no resolve graph to read, every package counts, as it did before.
        let flat: super::Metadata = serde_json::from_value(serde_json::json!({
            "packages": [piece("day-piece-lottie", &["appkit"])]
        }))
        .unwrap();
        assert_eq!(
            super::backend_features(&flat, "appkit"),
            vec!["day-piece-lottie/appkit".to_string()]
        );
    }

    #[test]
    fn flatpak_requirements_follow_dependency_closure_and_validate_metadata() {
        let mut data = serde_json::json!({
            "packages": [
                {"id":"app", "name":"app", "manifest_path":"app/Cargo.toml"},
                {"id":"piece", "name":"piece", "manifest_path":"piece/Cargo.toml",
                 "metadata":{"day":{"flatpak":{"bases":[{
                     "toolkit":"qt", "library-prefix":"libExample", "id":"org.example.BaseApp"
                 }]}}}},
                {"id":"unused", "name":"unused", "manifest_path":"unused/Cargo.toml",
                 "metadata":{"day":{"flatpak":{"bad-field":true}}}}
            ],
            "resolve":{"root":"app", "nodes":[
                {"id":"app", "deps":[{"pkg":"piece"}]}, {"id":"piece", "deps":[]}
            ]}
        });
        let collect = |v: &serde_json::Value| {
            super::flatpak_needs(&serde_json::from_value(v.clone()).unwrap())
        };
        let needs = collect(&data).unwrap();
        assert_eq!(needs.bases.len(), 1);
        assert_eq!(needs.bases[0].id, "org.example.BaseApp");
        assert_eq!(needs.finish_args, [] as [std::string::String; 0]);
        // Sandbox permissions are collected across the closure, sorted and without repeats;
        // a crate may declare them with no base at all.
        data["packages"][0]["metadata"] = serde_json::json!({"day":{"flatpak":{
            "finish-args":["--socket=pulseaudio", "--talk-name=org.example.Player"]
        }}});
        data["packages"][1]["metadata"]["day"]["flatpak"]["finish-args"] =
            serde_json::json!(["--socket=pulseaudio"]);
        let needs = collect(&data).unwrap();
        assert_eq!(needs.bases.len(), 1);
        assert_eq!(
            needs.finish_args,
            ["--socket=pulseaudio", "--talk-name=org.example.Player"]
        );
        for bad in [
            "socket=pulseaudio",
            "--",
            "--socket=pulseaudio --share=network",
        ] {
            data["packages"][0]["metadata"]["day"]["flatpak"]["finish-args"] =
                serde_json::json!([bad]);
            assert!(
                collect(&data).unwrap_err().contains("finish-args"),
                "{bad:?} must be refused"
            );
        }
        data["packages"][0]["metadata"] = serde_json::Value::Null;
        data["packages"][1]["metadata"]["day"]["flatpak"]["bases"][0]["library-prefix"] = "".into();
        assert!(collect(&data).unwrap_err().contains("must not be empty"));
        data["packages"][1]["metadata"]["day"]["flatpak"] = serde_json::json!({"unknown":true});
        assert!(collect(&data).unwrap_err().contains("invalid"));
    }

    #[test]
    fn gradle_plugin_staging_mirrors_sources_and_keeps_gradle_outputs() {
        let tmp =
            std::env::temp_dir().join(format!("day-gradle-plugin-stage-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let (src, dest) = (tmp.join("src"), tmp.join("dest"));
        std::fs::create_dir_all(src.join("src/main/java")).unwrap();
        std::fs::write(src.join("build.gradle.kts"), "plugins {}").unwrap();
        std::fs::write(src.join("src/main/java/A.java"), "class A {}").unwrap();
        std::fs::create_dir_all(src.join("build")).unwrap();
        std::fs::write(src.join("build/out.jar"), "jar").unwrap();

        super::stage_gradle_plugin(&src, &dest).unwrap();
        assert!(dest.join("src/main/java/A.java").is_file());
        assert!(
            !dest.join("build").exists(),
            "the source's own outputs are not staged"
        );

        // Gradle's state in the stage survives a restage; a file the source dropped does not.
        std::fs::create_dir_all(dest.join(".gradle")).unwrap();
        std::fs::write(dest.join(".gradle/state"), "state").unwrap();
        std::fs::write(dest.join("src/main/java/Stale.java"), "class Stale {}").unwrap();
        std::fs::remove_file(src.join("src/main/java/A.java")).unwrap();
        super::stage_gradle_plugin(&src, &dest).unwrap();
        assert!(dest.join(".gradle/state").is_file());
        assert!(dest.join("build.gradle.kts").is_file());
        assert!(!dest.join("src/main/java/A.java").exists());
        assert!(!dest.join("src/main/java/Stale.java").exists());
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn web_contributions_follow_the_closure_and_refuse_what_cannot_be_staged() {
        let tmp = std::env::temp_dir().join(format!("day-web-meta-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(tmp.join("engine/web")).unwrap();
        std::fs::create_dir_all(tmp.join("engine/alt")).unwrap();
        std::fs::write(tmp.join("engine/web/page.js"), "export {}").unwrap();
        std::fs::write(tmp.join("engine/web/worker.js"), "").unwrap();
        std::fs::write(tmp.join("engine/alt/worker.js"), "").unwrap();
        let manifest = |krate: &str| tmp.join(krate).join("Cargo.toml").display().to_string();
        let mut data = serde_json::json!({
            "packages": [
                {"id":"app", "name":"app", "manifest_path":manifest("app")},
                {"id":"engine", "name":"engine", "manifest_path":manifest("engine"),
                 "metadata":{"day":{"web":{
                     "modules":["web/page.js"], "files":["web/worker.js"]
                 }}}},
                {"id":"unused", "name":"unused", "manifest_path":manifest("unused"),
                 "metadata":{"day":{"web":{"modules":["missing.js"]}}}}
            ],
            "resolve":{"root":"app", "nodes":[
                {"id":"app", "deps":[{"pkg":"engine"}]}, {"id":"engine", "deps":[]}
            ]}
        });
        let collect = |v: &serde_json::Value| {
            super::web_contributions(&serde_json::from_value(v.clone()).unwrap())
        };
        // The unreachable crate's table is never read, missing file and all.
        assert_eq!(
            collect(&data).unwrap().crates,
            [super::WebContribution {
                krate: "engine".into(),
                modules: vec![tmp.join("engine/web/page.js")],
                files: vec![tmp.join("engine/web/worker.js")],
            }]
        );
        assert_eq!(collect(&data).unwrap().wasm_bindgen, None);

        let web = "/packages/1/metadata/day/web";
        *data.pointer_mut(&format!("{web}/modules/0")).unwrap() = "web/gone.js".into();
        let err = collect(&data).unwrap_err();
        assert!(
            err.contains("modules") && err.contains("web/gone.js"),
            "{err}"
        );
        *data.pointer_mut(&format!("{web}/modules/0")).unwrap() = "web/page.js".into();

        // Same file name from two directories: they would overwrite each other once staged.
        data.pointer_mut(&format!("{web}/files"))
            .unwrap()
            .as_array_mut()
            .unwrap()
            .push("alt/worker.js".into());
        assert!(collect(&data).unwrap_err().contains("two files"));

        *data.pointer_mut(web).unwrap() = serde_json::json!({"scripts":[]});
        assert!(collect(&data).unwrap_err().contains("invalid"));

        // wasm-bindgen: asked for with nothing to bind is an error; with the crate in the
        // closure, the plan names its exact version.
        *data.pointer_mut(web).unwrap() = serde_json::json!({"wasm-bindgen": true});
        assert!(
            collect(&data)
                .unwrap_err()
                .contains("no wasm-bindgen crate")
        );
        data["packages"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!(
                {"id":"wb", "name":"wasm-bindgen", "version":"0.2.127",
                 "manifest_path":manifest("wasm-bindgen")}
            ));
        data["resolve"]["nodes"][1]["deps"] = serde_json::json!([{"pkg":"wb"}]);
        data["resolve"]["nodes"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!({"id":"wb", "deps":[]}));
        let plan = collect(&data).unwrap();
        assert!(plan.crates.is_empty(), "the flag alone stages no files");
        assert_eq!(
            plan.wasm_bindgen,
            Some(super::WasmBindgen {
                version: "0.2.127".into(),
                requested_by: vec!["engine".into()],
            })
        );
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn appimage_plugins_follow_reachable_toolkits_and_reject_paths() {
        let mut data = serde_json::json!({
            "packages": [
                {"id":"app", "name":"app", "manifest_path":"app/Cargo.toml"},
                {"id":"media", "name":"media", "manifest_path":"media/Cargo.toml",
                 "metadata":{"day":{"appimage":{"plugins":[
                     {"toolkit":"gtk", "name":"gstreamer"},
                     {"toolkit":"gtk", "name":"gstreamer"}
                 ]}}}},
                {"id":"unused", "name":"unused", "manifest_path":"unused/Cargo.toml",
                 "metadata":{"day":{"appimage":{"plugins":[
                     {"toolkit":"gtk", "name":"not-installed"}
                 ]}}}}
            ],
            "resolve":{"root":"app", "nodes":[
                {"id":"app", "deps":[{"pkg":"media"}]}, {"id":"media", "deps":[]}
            ]}
        });
        let collect = |v: &serde_json::Value, toolkit: &str| {
            super::appimage_needs(&serde_json::from_value(v.clone()).unwrap(), toolkit)
        };
        assert_eq!(collect(&data, "gtk").unwrap().plugins, ["gstreamer"]);
        assert_eq!(
            collect(&data, "qt").unwrap().plugins,
            [] as [std::string::String; 0]
        );
        for bad in ["../gstreamer", "--output", "", "gst stream"] {
            data["packages"][1]["metadata"]["day"]["appimage"]["plugins"][0]["name"] = bad.into();
            assert!(collect(&data, "gtk").unwrap_err().contains("plugin"));
        }
    }

    #[test]
    fn appimage_defaults_follow_closure_and_toolkit_and_refuse_conflicts() {
        let mut data = serde_json::json!({
            "packages": [
                {"id":"app", "name":"app", "manifest_path":"app/Cargo.toml"},
                {"id":"piece", "name":"piece", "manifest_path":"piece/Cargo.toml",
                 "metadata":{"day":{"appimage":{"env":[
                     {"toolkit":"qt", "name":"QT_MEDIA_BACKEND", "value":"ffmpeg"},
                     {"toolkit":"gtk", "name":"GDK_DEBUG", "value":"portals"}
                 ]}}}},
                {"id":"other", "name":"other", "manifest_path":"other/Cargo.toml",
                 "metadata":{"day":{"appimage":{"env":[
                     {"toolkit":"qt", "name":"QT_MEDIA_BACKEND", "value":"ffmpeg"}
                 ]}}}},
                {"id":"unused", "name":"unused", "manifest_path":"unused/Cargo.toml",
                 "metadata":{"day":{"appimage":{"bad-field":true}}}}
            ],
            "resolve":{"root":"app", "nodes":[
                {"id":"app", "deps":[{"pkg":"piece"}, {"pkg":"other"}]},
                {"id":"piece", "deps":[]}, {"id":"other", "deps":[]}
            ]}
        });
        let collect = |v: &serde_json::Value, toolkit: &str| {
            super::appimage_needs(&serde_json::from_value(v.clone()).unwrap(), toolkit)
                .map(|needs| needs.env)
        };
        // Two crates agreeing coalesce to the first; the unreachable crate's table is never read.
        let qt = collect(&data, "qt").unwrap();
        assert_eq!(qt.len(), 1);
        assert_eq!(
            (
                qt[0].name.as_str(),
                qt[0].value.as_str(),
                qt[0].declared_by.as_str()
            ),
            ("QT_MEDIA_BACKEND", "ffmpeg", "piece")
        );
        let gtk = collect(&data, "gtk").unwrap();
        assert_eq!(gtk.len(), 1);
        assert_eq!(gtk[0].name, "GDK_DEBUG");

        let entry = "/packages/2/metadata/day/appimage/env/0";
        *data.pointer_mut(&format!("{entry}/value")).unwrap() = "gstreamer".into();
        let err = collect(&data, "qt").unwrap_err();
        assert!(err.contains("conflicting") && err.contains("piece") && err.contains("other"));
        // The other toolkit's pack does not see the conflict.
        assert!(collect(&data, "gtk").is_ok());

        // A bad name fails every toolkit's pack, not only the one that selects it.
        for bad in ["DAY_ASSET_ROOT", "1ST", "QT MEDIA", ""] {
            *data.pointer_mut(&format!("{entry}/name")).unwrap() = bad.into();
            let err = collect(&data, "gtk").unwrap_err();
            assert!(err.contains("env name"), "{bad}: {err}");
        }
        *data.pointer_mut(&format!("{entry}/name")).unwrap() = "QT_MEDIA_BACKEND".into();
        *data.pointer_mut(&format!("{entry}/value")).unwrap() = "".into();
        assert!(
            collect(&data, "qt")
                .unwrap_err()
                .contains("must not be empty")
        );
        data["packages"][2]["metadata"]["day"]["appimage"] = serde_json::json!({"unknown":true});
        assert!(collect(&data, "qt").unwrap_err().contains("invalid"));
    }

    use super::*;
    use crate::permissions::AndroidRaw;

    fn raw(name: &str) -> AndroidRaw {
        AndroidRaw {
            name: name.to_string(),
            max_sdk: None,
        }
    }

    #[test]
    fn overlay_without_components_is_unchanged() {
        // The pre-existing shape: permissions only, no <application> element at all. Guards the
        // compatibility surface: every checked-out app's scaffold already merges this file.
        let xml = pieces_manifest(&[raw("android.permission.INTERNET")], &[], false);
        assert!(xml.contains("<uses-permission android:name=\"android.permission.INTERNET\" />"));
        assert!(!xml.contains("<application"));
        assert!(xml.trim_end().ends_with("</manifest>"));
    }

    #[test]
    fn components_are_wrapped_in_application_and_indented() {
        let frag = "<receiver android:name=\"dev.daybrite.day.notify.DayNotifyAlarmReceiver\"\n    android:exported=\"false\" />";
        let xml = pieces_manifest(
            &[raw("android.permission.RECEIVE_BOOT_COMPLETED")],
            &[frag.to_string()],
            false,
        );
        assert!(xml.contains("    <application>\n"));
        assert!(xml.contains("    </application>\n"));
        assert!(
            xml.contains(
                "        <receiver android:name=\"dev.daybrite.day.notify.DayNotifyAlarmReceiver\""
            ),
            "fragment should be indented inside <application>:\n{xml}"
        );
        // The permission still rides in the same file, above the application block.
        let perm_at = xml.find("<uses-permission").expect("permission present");
        let app_at = xml.find("<application").expect("application present");
        assert!(perm_at < app_at);
    }

    #[test]
    fn android_maven_contributions_follow_the_declaring_feature() {
        let meta: AndroidMeta = serde_json::from_value(serde_json::json!({
            "gradle-dependencies": ["fixture:always:1", {"name":"fixture:optional:1", "feature":"engine"}],
            "gradle-repositories": [{"name":"https://fixture.invalid/maven", "feature":"engine"}]
        })).unwrap();
        let names = |features: &[String]| {
            meta.gradle_dependencies
                .iter()
                .filter_map(|entry| entry.enabled_name(features))
                .collect::<Vec<_>>()
        };
        assert_eq!(names(&[]), ["fixture:always:1"]);
        assert_eq!(
            names(&["engine".into()]),
            ["fixture:always:1", "fixture:optional:1"]
        );
        assert!(meta.gradle_repositories[0].enabled_name(&[]).is_none());
        assert_eq!(
            meta.gradle_repositories[0].enabled_name(&["engine".into()]),
            Some("https://fixture.invalid/maven")
        );
    }

    #[test]
    fn android_maven_tables_without_a_feature_always_apply() {
        // `updates = false` is read by daybrite/actions' native-deps check, not by the build.
        let meta: AndroidMeta = serde_json::from_value(serde_json::json!({
            "gradle-dependencies": [
                {"name": "fixture:pinned:0.2.0", "updates": false},
                {"name": "fixture:gated:1", "feature": "engine", "updates": false}
            ]
        }))
        .unwrap();
        let names = meta
            .gradle_dependencies
            .iter()
            .filter_map(|entry| entry.enabled_name(&[]))
            .collect::<Vec<_>>();
        assert_eq!(names, ["fixture:pinned:0.2.0"]);
    }

    #[test]
    fn pointer_tagging_opt_out_is_feature_gated_and_emits_an_application_without_components() {
        let meta: AndroidMeta = serde_json::from_value(serde_json::json!({
            "disable-native-heap-pointer-tagging": { "feature": "servo" }
        }))
        .unwrap();
        let gate = meta.disable_native_heap_pointer_tagging.unwrap();
        assert!(!gate.enabled(&[]));
        assert!(gate.enabled(&["servo".into()]));
        assert!(
            pieces_manifest(&[], &[], true)
                .contains("android:allowNativeHeapPointerTagging=\"false\"")
        );
        assert!(!pieces_manifest(&[], &[], false).contains("allowNativeHeapPointerTagging"));
    }

    #[test]
    fn components_alone_still_produce_an_overlay() {
        let xml = pieces_manifest(
            &[],
            &["<service android:name=\"a.B\" />".to_string()],
            false,
        );
        assert!(xml.contains("<service android:name=\"a.B\" />"));
        assert!(!xml.contains("<uses-permission"));
    }

    #[test]
    fn wrapper_in_a_fragment_is_rejected() {
        let dir = std::env::temp_dir().join("day-pieces-frag-wrapper");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("components.xml");
        std::fs::write(
            &path,
            "<manifest><application><receiver android:name=\"a.B\" /></application></manifest>",
        )
        .unwrap();
        let err = read_manifest_components(&[path.to_string_lossy().into_owned()])
            .expect_err("a wrapped fragment must be rejected");
        assert!(err.contains("wrapper"), "unhelpful error: {err}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The wrapper check must not fire on a header comment. This is not hypothetical: this crate's
    /// own reference fragment explains "only the elements that go inside <application>", and the
    /// bare substring check rejected it on the first real Android build.
    #[test]
    fn wrapper_named_only_inside_a_comment_is_accepted() {
        let dir = std::env::temp_dir().join("day-pieces-frag-comment");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("components.xml");
        std::fs::write(
            &path,
            "<!-- Only the elements that go inside <application>; no <manifest> wrapper. -->\n\
             <receiver android:name=\"a.B\" android:exported=\"false\" />",
        )
        .unwrap();
        let out = read_manifest_components(&[path.to_string_lossy().into_owned()])
            .expect("a comment mentioning the wrapper must not be rejected");
        assert!(out[0].contains("<receiver"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unterminated_comment_does_not_hide_a_real_wrapper() {
        // A truncated comment must not become a way to smuggle an <application> past the check.
        assert!(!strip_xml_comments("<!-- oops <application>").contains("<application"));
        assert!(strip_xml_comments("<!-- c --><application>").contains("<application"));
    }

    #[test]
    fn empty_fragment_is_rejected() {
        let dir = std::env::temp_dir().join("day-pieces-frag-empty");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("components.xml");
        std::fs::write(&path, "   \n\t\n").unwrap();
        let err = read_manifest_components(&[path.to_string_lossy().into_owned()])
            .expect_err("an empty fragment must be rejected");
        assert!(err.contains("empty"), "unhelpful error: {err}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn android_meta_parses_the_new_key() {
        let meta: AndroidMeta = toml::from_str(
            "java = \"platform/android/java\"\nmanifest-components = [\"platform/android/components.xml\"]\n",
        )
        .expect("parses");
        assert_eq!(meta.java.0, vec!["platform/android/java".to_string()]);
        assert_eq!(
            meta.manifest_components.0,
            vec!["platform/android/components.xml".to_string()]
        );
    }

    #[test]
    fn android_meta_without_the_key_still_parses() {
        // Every existing part's manifest must keep parsing; the field is additive.
        let meta: AndroidMeta =
            toml::from_str("java = [\"platform/android/java\"]\npermissions = []\n")
                .expect("parses");
        assert_eq!(meta.manifest_components.0, [] as [std::string::String; 0]);
    }

    #[test]
    fn max_platform_compares_numerically() {
        assert_eq!(max_platform("15.0", "16.0"), "16.0");
        assert_eq!(max_platform("16.0", "15.4"), "16.0");
        // Numeric, not lexicographic: "9.9" < "10.0".
        assert_eq!(max_platform("9.9", "10.0"), "10.0");
        assert_eq!(max_platform("13.0", "13.0"), "13.0");
        assert_eq!(max_platform("13.0.1", "13.0"), "13.0.1");
    }

    #[test]
    fn the_ios_package_floor_follows_the_app_target() {
        // No contribution: the package matches the app, wherever the app put it. The 15.0 case
        // is the one that regressed — a hardcoded 16.0 baseline re-raised it on every build.
        assert_eq!(ios_package_floor("16.0", None), "16.0");
        assert_eq!(ios_package_floor("15.0", None), "15.0");
        assert_eq!(ios_package_floor("18.0", None), "18.0");
        // A contribution raises from there, and never lowers what the app asked for.
        assert_eq!(ios_package_floor("15.0", Some("16.0")), "16.0");
        assert_eq!(ios_package_floor("18.0", Some("16.0")), "18.0");
    }

    #[test]
    fn apple_meta_parses_with_and_without_the_new_keys() {
        // Every existing piece's manifest must keep parsing; the fields are additive.
        let old: AppleMeta = toml::from_str(
            "swift = [\"platform/ios/swift\"]\n\
             swift-packages = [{ url = \"https://github.com/airbnb/lottie-ios\", from = \"4.5.0\", products = [\"Lottie\"] }]\n",
        )
        .expect("parses");
        assert!(old.platform.is_none());
        assert_eq!(old.swift_packages[0].identity(), "lottie-ios");
        assert_eq!(old.swift_packages[0].product_names(), vec!["Lottie"]);

        let new: AppleMeta =
            toml::from_str("platform = \"16.0\"\nswift-packages = [{ path = \"swiftui\" }]\n")
                .expect("parses");
        assert_eq!(new.platform.as_deref(), Some("16.0"));
        let pkg = &new.swift_packages[0];
        assert_eq!(pkg.identity(), "swiftui");
        // A local package's products default to its identity (the `swift package init` layout).
        assert_eq!(pkg.product_names(), vec!["swiftui"]);
        assert_eq!(pkg.dependency_clause(), ".package(path: \"swiftui\")");
    }

    #[test]
    fn ios_target_parses_from_the_scaffold_xcconfig() {
        // Since the xcconfig split (§17.4) the scaffold declares the floor in
        // DayApp.xcconfig (the floor override maxes against that value), and project.xcproj
        // must not redeclare it (a buildSettings value would override the xcconfig, leaving
        // the committed setting dead).
        let root = concat!(env!("CARGO_MANIFEST_DIR"), "/templates/app/platform/ios");
        let json =
            crate::xcode::open(&std::path::Path::new(root).join("DayApp.xcodeproj/project.xcproj"))
                .unwrap();
        assert!(
            !json
                .project()
                .build_settings
                .contains_key("IPHONEOS_DEPLOYMENT_TARGET")
        );
        let xcc =
            std::fs::read_to_string(format!("{root}/DayApp.xcconfig")).expect("template xcconfig");
        assert_eq!(ios_target_from_xcconfig(&xcc).as_deref(), Some("15.0"));
        // Tolerant of spacing, takes the max across configurations.
        let raw = "  IPHONEOS_DEPLOYMENT_TARGET = 15.0\n\tIPHONEOS_DEPLOYMENT_TARGET=16.0 \n";
        assert_eq!(ios_target_from_xcconfig(raw).as_deref(), Some("16.0"));
        assert_eq!(ios_target_from_xcconfig("nothing here"), None);
    }

    #[test]
    fn macos_package_swift_is_static_with_local_deps() {
        let pieces = ApplePieces {
            packages: vec![SwiftPackage {
                url: None,
                path: Some("/abs/swiftui".into()),
                from: None,
                exact: None,
                branch: None,
                revision: None,
                products: vec![],
            }],
            frameworks: vec!["UserNotifications".into()],
            ..Default::default()
        };
        let text = package_swift(&pieces, "macos", ".macOS(\"13.0\")", true, false, false);
        assert!(text.contains("platforms: [.macOS(\"13.0\")]"));
        assert!(
            text.contains(".library(name: \"DayPieces\", type: .static, targets: [\"DayPieces\"])")
        );
        assert!(text.contains(".package(path: \"/abs/swiftui\"),"));
        assert!(text.contains(".product(name: \"swiftui\", package: \"swiftui\"),"));
        assert!(text.contains(".linkedFramework(\"UserNotifications\")"));
        assert!(text.contains("[package.metadata.day.macos]"));
    }

    #[test]
    fn ios_package_swift_keeps_its_shipped_shape() {
        // The iOS output with no new metadata must stay byte-compatible with what shipped:
        // url deps + explicit products, non-static product, the .v15-equivalent floor.
        let pieces = ApplePieces {
            packages: vec![SwiftPackage {
                url: Some("https://github.com/airbnb/lottie-ios".into()),
                path: None,
                from: Some("4.5.0".into()),
                exact: None,
                branch: None,
                revision: None,
                products: vec!["Lottie".into()],
            }],
            ..Default::default()
        };
        let text = package_swift(&pieces, "ios", ".iOS(\"15.0\")", false, true, false);
        assert!(text.contains("platforms: [.iOS(\"15.0\")]"));
        assert!(text.contains(".library(name: \"DayPieces\", targets: [\"DayPieces\"])"));
        assert!(
            text.contains(
                ".package(url: \"https://github.com/airbnb/lottie-ios\", from: \"4.5.0\"),"
            )
        );
        assert!(text.contains(".product(name: \"Lottie\", package: \"lottie-ios\"),"));
        assert!(text.contains(".process(\"Media.xcassets\")"));
        assert!(text.contains("[package.metadata.day.ios]"));
    }

    #[test]
    fn jvm_package_reads_past_headers_to_the_declaration() {
        use super::jvm_package;
        assert_eq!(
            jvm_package("// Copyright\n// SPDX\n\npackage dev.example.foo;\n\nimport x;\n"),
            "dev.example.foo"
        );
        assert_eq!(
            jvm_package("/*\n * License\n */\npackage a.b.c; // trailing\n"),
            "a.b.c"
        );
        assert_eq!(jvm_package("/* one */ package a.b;\n"), "a.b");
        // Kotlin: no semicolon, and file annotations may come first.
        assert_eq!(
            jvm_package("@file:JvmName(\"Foo\")\npackage dev.example.kt\n\nobject Foo\n"),
            "dev.example.kt"
        );
        // The default package: the first declaration is not a package.
        assert_eq!(jvm_package("public final class Foo {}\n"), "");
        assert_eq!(jvm_package("packages x;\n"), "");
    }

    #[test]
    fn single_java_files_link_under_their_package_and_prune() {
        use super::link_java_files;
        let base =
            std::env::temp_dir().join(format!("day-pieces-java-files-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let project = base.join("app");
        let crate_src = base.join("piece/src");
        std::fs::create_dir_all(&crate_src).expect("mkdir");
        let foo = crate_src.join("DayFoo.java");
        std::fs::write(
            &foo,
            "package dev.example.foo;\npublic final class DayFoo {}\n",
        )
        .expect("write foo");
        let bar = crate_src.join("DayBar.java");
        std::fs::write(
            &bar,
            "package dev.example.bar;\npublic final class DayBar {}\n",
        )
        .expect("write bar");

        let root = link_java_files(&project, &[foo.clone(), bar.clone()])
            .expect("links")
            .expect("a root");
        assert_eq!(root, project.join("build/day/android/piece-java"));
        let foo_link = root.join("dev/example/foo/DayFoo.java");
        let bar_link = root.join("dev/example/bar/DayBar.java");
        assert_eq!(
            std::fs::read_to_string(&foo_link).expect("read the link"),
            std::fs::read_to_string(&foo).expect("read the source")
        );
        #[cfg(unix)]
        assert!(
            std::fs::symlink_metadata(&foo_link)
                .expect("link metadata")
                .file_type()
                .is_symlink()
        );
        assert!(bar_link.is_file());

        // Running again changes nothing, and a file no longer contributed loses its link.
        link_java_files(&project, &[foo.clone(), bar.clone()]).expect("relink");
        link_java_files(&project, std::slice::from_ref(&foo)).expect("prune");
        assert!(foo_link.is_file());
        assert!(
            std::fs::symlink_metadata(&bar_link).is_err(),
            "the stale link survived"
        );

        // Two files that belong at the same path are refused rather than one silently winning.
        let other = base.join("other/src");
        std::fs::create_dir_all(&other).expect("mkdir");
        let clash = other.join("DayFoo.java");
        std::fs::write(&clash, "package dev.example.foo;\n").expect("write clash");
        let err = link_java_files(&project, &[foo.clone(), clash]).expect_err("a clash");
        assert!(err.contains("DayFoo.java"), "{err}");

        // No files: no root.
        assert!(link_java_files(&project, &[]).expect("empty").is_none());
        assert!(!root.exists());
        let _ = std::fs::remove_dir_all(&base);
    }
}

#[cfg(test)]
mod apple_library_tests {
    use super::*;
    #[test]
    fn selective_loading_requires_an_active_contribution_on_this_platform() {
        // Synthetic Cargo metadata: an unrelated workspace member must not opt the app in.
        let mut fixture = serde_json::json!({
            "packages": [
                {"id":"app", "name":"app", "manifest_path":"/fixture/app/Cargo.toml"},
                {"id":"engine", "name":"engine", "manifest_path":"/fixture/engine/Cargo.toml",
                 "metadata":{"day":{"macos":{"selective-archive-loading":{"feature":"servo"}}}}},
                {"id":"unused", "name":"unused", "manifest_path":"/fixture/unused/Cargo.toml",
                 "metadata":{"day":{"macos":{"selective-archive-loading":true}}}}
            ],
            "resolve":{"root":"app", "nodes":[
                {"id":"app", "features":["servo"], "deps":[{"pkg":"engine"}]},
                {"id":"engine", "features":[]},
                {"id":"unused", "features":[]}
            ]}
        });
        let selected = |value: &serde_json::Value, platform| {
            collect_apple(&serde_json::from_value(value.clone()).unwrap(), platform)
                .unwrap()
                .selective_archive_loading
        };
        assert!(!selected(&fixture, "macos"));
        fixture["resolve"]["nodes"][1]["features"] = serde_json::json!(["servo"]);
        assert!(selected(&fixture, "macos"));
        assert!(!selected(&fixture, "ios"));
        fixture["packages"][1]["metadata"]["day"]["macos"] = serde_json::json!({});
        assert!(!selected(&fixture, "macos"));
        fixture["packages"][1]["metadata"]["day"]["macos"]["selective-archive-loading"] =
            false.into();
        assert!(!selected(&fixture, "macos"));
        fixture["packages"][1]["metadata"]["day"]["macos"]["selective-archive-loading"] =
            true.into();
        assert!(selected(&fixture, "macos"));
        fixture["resolve"]["nodes"][0]["deps"] = serde_json::json!([]);
        assert!(!selected(&fixture, "macos"));
    }

    #[test]
    fn optional_engine_libraries_follow_resolved_package_features() {
        let apple: AppleMeta = serde_json::from_value(serde_json::json!({
            "libraries": ["sqlite3", {"name":"c++", "feature":"servo"}, {"name":"z", "feature":"servo"}]
        })).unwrap();
        let native: Vec<_> = apple
            .libraries
            .iter()
            .filter_map(|l| l.enabled_name(&[]))
            .collect();
        assert_eq!(native, ["sqlite3"]);
        let features = vec!["appkit".into(), "servo".into()];
        let servo: Vec<_> = apple
            .libraries
            .iter()
            .filter_map(|l| l.enabled_name(&features))
            .collect();
        assert_eq!(servo, ["sqlite3", "c++", "z"]);
        let pieces = ApplePieces {
            libraries: servo.into_iter().map(str::to_owned).collect(),
            ..Default::default()
        };
        let package = package_swift(&pieces, "macos", ".macOS(\"13.0\")", false, false, false);
        assert!(package.contains(".linkedLibrary(\"c++\")"));
        assert!(package.contains(".linkedLibrary(\"z\")"));
    }
}
