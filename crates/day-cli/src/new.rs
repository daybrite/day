// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

//! `day new`: scaffold Day extension crates and apps (DESIGN.md §8/§15). Three shapes:
//!
//! * `day new piece <name>`: a composite piece (pure composition, every backend without any
//!   per-backend code).
//! * `day new piece <name> --toolkits <csv>`: a native piece (a distinct native control per
//!   toolkit, registered link-time with `renderer!`).
//! * `day new part <name> [--platforms <csv>]`: a headless part (a cross-platform capability with
//!   no UI, dispatched by `#[cfg(target_os)]`).
//!
//! Every scaffold is its own cargo workspace, carries a README + .gitignore, and builds out of the
//! box. A piece also gets `demo/`: the app template, written by the same code as `day new app` and
//! cut to one page that shows the piece (`--no-demo` skips it).
//!
//! Dependencies default to **crates.io** deps with the `0.*` requirement before Day 1.0;
//! `--git` takes them from the **`day` git remote** instead, and the
//! hidden `--local <path>` flag (or the `DAY_LOCAL` env var) emits `path` deps rooted at a local
//! `day` checkout, which CI uses to build a freshly-scaffolded crate against the day tree under
//! test. `--day-version <spec>` pins whichever of those applies to one day: a crates.io version,
//! or (which implies `--git`) a branch or a commit. `day doctor verify` drives that flag to check
//! several days from one CLI.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use crate::cli::CliError;
use crate::interactive::Prompt;
use crate::ops;
use crate::targets;

/// The `day` git remote, used for scaffold deps under `--git`.
const GIT_URL: &str = "https://github.com/daybrite/day.git";

/// The toolkits a native piece can carry a backend renderer for.
const TOOLKITS: &[&str] = &["appkit", "gtk", "qt", "uikit", "material", "winui", "xaml"];
/// The platforms a part can carry a native impl for.
const PLATFORMS: &[&str] = &["macos", "ios", "android", "linux", "windows"];

// ---------------------------------------------------------------------------
// Dependency source: versioned crates.io (default), git remote (--git), or a local path (--local / CI).
// ---------------------------------------------------------------------------

/// Which `day` a scaffold builds against, from `--day-version`: a released version, a branch, or
/// a commit. `latest` resolves to the newest day-cli published on crates.io ([`DaySource::parse`]).
///
/// This is the scaffold half of the answer; `day doctor verify` uses the same spec to decide which
/// day-cli binary to run, so the tool and the framework it scaffolds against stay in step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DaySource {
    /// A published release, `x.y.z`: that crates.io version, or under `--git` the matching
    /// `vX.Y.Z` tag.
    Release(String),
    Branch(String),
    Rev(String),
}

impl DaySource {
    /// Parse a `--day-version` spec:
    ///
    /// * `latest`: ask crates.io for the newest published day-cli (the only form that needs the
    ///   network; a lookup failure is an error rather than a silent fallback, because every other
    ///   answer would build against something the caller did not ask for)
    /// * `0.2.0` / `v0.2.0`: that release
    /// * 7–40 hex characters: that commit
    /// * anything else: a branch name (`main`, `my/feature`)
    pub fn parse(spec: &str) -> Result<Self, String> {
        let spec = spec.trim();
        if spec.is_empty() {
            return Err("--day-version needs a value (main, 0.2.0, latest, …)".into());
        }
        if spec.eq_ignore_ascii_case("latest") {
            let v = crate::update::fetch_latest().ok_or(
                "could not reach crates.io to resolve `latest` — name a version (e.g. \
                 --day-version 0.2.0) or a branch (--day-version main)",
            )?;
            return Ok(DaySource::Release(v));
        }
        let bare = spec.strip_prefix('v').unwrap_or(spec);
        if is_release(bare) {
            return Ok(DaySource::Release(bare.to_string()));
        }
        if (7..=40).contains(&spec.len()) && spec.chars().all(|c| c.is_ascii_hexdigit()) {
            return Ok(DaySource::Rev(spec.to_string()));
        }
        Ok(DaySource::Branch(spec.to_string()))
    }

    /// How the spec reads back in a status line (`0.2.0`, `branch main`, `commit abc1234`).
    pub fn label(&self) -> String {
        match self {
            DaySource::Release(v) => v.clone(),
            DaySource::Branch(b) => format!("branch {b}"),
            DaySource::Rev(r) => format!("commit {r}"),
        }
    }

    /// The spec to hand a child `day new`, with `latest` already resolved: the caller and the
    /// child must agree on one concrete version, not each resolve `latest` at its own moment.
    pub fn spec(&self) -> String {
        match self {
            DaySource::Release(v) => v.clone(),
            DaySource::Branch(b) => b.clone(),
            DaySource::Rev(r) => r.clone(),
        }
    }

    /// The cargo key that pins a git dependency to this source.
    fn git_pin(&self) -> String {
        match self {
            DaySource::Release(v) => format!(", tag = \"v{v}\""),
            DaySource::Branch(b) => format!(", branch = \"{b}\""),
            DaySource::Rev(r) => format!(", rev = \"{r}\""),
        }
    }
}

/// `x.y.z`, all numeric: the shape crates.io publishes and the release tags carry.
fn is_release(s: &str) -> bool {
    let parts: Vec<&str> = s.split('.').collect();
    parts.len() == 3
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
}

#[derive(Debug)]
enum Deps {
    /// Versioned crates.io deps (the default), accepting `0.*` before Day 1.0 or at
    /// `--day-version <x.y.z>`: `day = { package = "day-app", version = "x.y.z" }`.
    Version(String),
    /// The `day` git remote (`--git`, or a `--day-version` that names a branch or a commit):
    /// `day = { package = "day-app", git = "https://github.com/daybrite/day.git" }`, with the
    /// `--day-version` pin (tag/branch/rev) when one was given, and the remote's default branch
    /// when none was.
    Git(Option<DaySource>),
    /// A local `day` checkout (`--local <path>` / `DAY_LOCAL`):
    /// `day = { package = "day-app", path = "<root>/<sub>" }`. A normalized, forward-slash,
    /// TOML-safe absolute path. Used by CI and framework development.
    Local(String),
}

impl Deps {
    /// The `day-version` the shared CI workflow takes for this source: the release, the branch
    /// or commit a git dep pins, else the day repository's `main`. Only a git source writes it
    /// ([`Deps::ci_pinned`]); for crates.io deps the workflow picks the CLI that matches the day
    /// it builds against.
    fn ci_version(&self) -> String {
        match self {
            Deps::Version(v) | Deps::Git(Some(DaySource::Release(v))) => v.clone(),
            Deps::Git(Some(DaySource::Branch(b))) => b.clone(),
            Deps::Git(Some(DaySource::Rev(r))) => r.clone(),
            Deps::Git(None) | Deps::Local(_) => "main".to_string(),
        }
    }

    /// Whether the scaffolded CI names a `day-version` at all: only for a git source, whose CLI
    /// has to come from the same branch or commit. A crates.io app leaves it to the workflow,
    /// which installs the release its lock resolves (or `main`'s CLI on a push).
    fn ci_pinned(&self) -> bool {
        matches!(self, Deps::Git(_))
    }

    /// Resolve the dependency source: a local checkout (`--local` or `DAY_LOCAL`) wins, then
    /// `--git` (the git remote, at the `--day-version` pin), then the default, versioned
    /// crates.io deps: `--day-version x.y.z` if given, else `0.*` before Day 1.0 and this CLI's
    /// version afterward. A `--day-version` that
    /// names a branch or a commit has no crates.io version, so it takes the git remote too.
    ///
    /// The combinations that name two different days are refused rather than silently ranked.
    fn resolve(
        local: Option<&Path>,
        git: bool,
        registry: bool,
        day: Option<DaySource>,
    ) -> Result<Self, String> {
        let picked = local
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("DAY_LOCAL").map(PathBuf::from));
        if let Some(p) = picked {
            if day.is_some() {
                return Err(
                    "--day-version names a published day; --local (or DAY_LOCAL) builds against \
                     the checkout at that path. Pass one, not both."
                        .into(),
                );
            }
            // Cargo accepts forward slashes on every host; normalize separators and strip Windows'
            // `\\?\` verbatim prefix so the path is a valid (unescaped) TOML basic string.
            let p = p.canonicalize().unwrap_or(p);
            let s = p.to_string_lossy().replace('\\', "/");
            let s = s.strip_prefix("//?/").map(str::to_string).unwrap_or(s);
            return Ok(Deps::Local(s));
        }
        if registry && git {
            return Err("--registry and --git name two sources; pass one".into());
        }
        if git {
            return Ok(Deps::Git(day));
        }
        match day {
            None => Ok(Deps::Version(default_requirement().to_string())),
            Some(DaySource::Release(v)) => Ok(Deps::Version(v)),
            // A branch or a commit has no crates.io version to ask for.
            Some(other) if registry => Err(format!(
                "--registry needs a released version; --day-version named a {}. \
                 Drop --registry to take it from the git remote.",
                other.label()
            )),
            Some(other) => Ok(Deps::Git(Some(other))),
        }
    }

    /// A full dependency line for a day workspace crate, with `extra` (e.g. `, optional = true`)
    /// spliced inside the braces. Version/git forms ignore the subpath (cargo resolves by package name).
    fn dep(&self, name: &str, extra: &str) -> String {
        // The umbrella is package `day-app` with library `day`; apps keep the key `day`.
        let package = if name == "day" {
            format!("package = \"{}\", ", crate::patch::DAY_PACKAGE)
        } else {
            String::new()
        };
        match self {
            Deps::Version(v) => format!("{name} = {{ {package}version = \"{v}\"{extra} }}"),
            Deps::Git(pin) => format!(
                "{name} = {{ {package}git = \"{GIT_URL}\"{pin}{extra} }}",
                pin = pin.as_ref().map_or_default(DaySource::git_pin)
            ),
            Deps::Local(root) => format!(
                "{name} = {{ {package}path = \"{root}/{sub}\"{extra} }}",
                sub = subpath(name)
            ),
        }
    }
}

/// Before 1.0, Daybrite crates accept every stable 0.x release; lockfiles select a build.
fn default_requirement() -> &'static str {
    let version = env!("CARGO_PKG_VERSION");
    if version.starts_with("0.") {
        "0.*"
    } else {
        version
    }
}

/// The workspace-relative directory of a day crate (used only by the local-path form).
fn subpath(crate_name: &str) -> String {
    format!("crates/{crate_name}")
}

// ---------------------------------------------------------------------------
// Name → identifiers.
// ---------------------------------------------------------------------------

struct Repl {
    crate_name: String, // the Cargo package name, lowercase kebab (e.g. `day-piece-foo`)
    /// The repository name: what the user typed, case intact. The scaffold directory and the
    /// GitHub Pages path in website/site.toml, whose repository segment is case-sensitive.
    /// Defaults to the crate name; `day new app` overrides it with the typed spelling.
    repo: String,
    crate_ident: String, // the crate's Rust extern name (hyphens → underscores)
    snake: String,       // a snake_case identifier stem (e.g. `foo`)
    pascal: String,      // PascalCase (e.g. `Foo`) for types + the `Day<Name>` factory class
    id: String,          // reverse-DNS id, also the piece kind + the Java package
    pkg_slash: String,   // id with `.` → `/` (Java source dir)
    class_slash: String, // `<pkg_slash>/Day<Pascal>` (the JNI class path)
}

impl Repl {
    fn new(name: &str, id: Option<&str>) -> Self {
        let snake = snake_ident(name);
        let pascal = pascalize(&snake);
        let id = id.map_or_else(|| default_id(name), String::from);
        let pkg_slash = id.replace('.', "/");
        Repl {
            crate_name: name.to_string(),
            repo: name.to_string(),
            crate_ident: name.replace('-', "_"),
            class_slash: format!("{pkg_slash}/Day{pascal}"),
            pkg_slash,
            snake,
            pascal,
            id,
        }
    }

    fn expand(&self, tpl: &str) -> String {
        tpl.replace("__PASCAL__", &self.pascal)
            .replace("__SNAKE__", &self.snake)
            .replace("__KIND__", &self.id)
            .replace("__CRATE__", &self.crate_name)
            .replace("__CRATE_IDENT__", &self.crate_ident)
            .replace("__CLASSPATH__", &self.class_slash)
            .replace("__PKG_DOTS__", &self.id)
            .replace("__PKG_SLASH__", &self.pkg_slash)
    }
}

/// A lowercase `snake_case` stem from an arbitrary name (non-alphanumerics collapse to `_`).
fn snake_ident(name: &str) -> String {
    let mut out = String::new();
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        } else if !out.ends_with('_') {
            out.push('_');
        }
    }
    let s = out.trim_matches('_').to_string();
    if s.is_empty() || s.starts_with(|c: char| c.is_ascii_digit()) {
        format!("day_{s}")
    } else {
        s
    }
}

/// `PascalCase` from a `snake_case` stem.
pub(crate) fn pascalize(snake: &str) -> String {
    snake
        .split('_')
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut cs = w.chars();
            match cs.next() {
                Some(f) => f.to_ascii_uppercase().to_string() + cs.as_str(),
                None => String::new(),
            }
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Public entry points (called from cli.rs) + the flag↔dialog resolvers.
//
// The link between the command-line flags and the `day new` interactive dialog: every field has
// exactly one resolver (`resolve_name` / `resolve_id` / the per-kind target/toolkit/platform blocks
// below). Each takes the value parsed from the flags and, when it is absent and a terminal is
// present, asks the corresponding question. There is no separate wizard; the dialog is the fallback
// branch of the flags. `day new` with no subcommand ([`interactive`]) calls a resolver with every
// value unset, so the whole dialog runs, and any flag the user did pass skips its question.
// ---------------------------------------------------------------------------

/// `day new` with no subcommand: ask what to build, then run that kind's resolver with no flags set.
/// The questions a GUI must ask to scaffold something, as a versioned JSON document.
///
/// `day new`'s interactive path is a terminal conversation, and an editor cannot join it, so it
/// used to hand-copy the question set, which is how day-vscode came to offer a `windows-winui`
/// target that does not exist. This is the same set, described once, generated from the same
/// constants the prompts read (so the two cannot disagree) and from the same target catalog
/// `day metadata` publishes, which that command cannot serve here, because it needs a Day.toml
/// and this is the one moment before there is one.
///
/// Every field names the flag it fills, so a caller composes an ordinary
/// `day new <kind> <name> --flag …` and gets exactly what the prompts would have produced. A field
/// left blank is omitted, and the CLI applies the default it would have applied anyway, which
/// is why nothing here has to recompute `dev.example.<name>` or a title-cased name.
///
/// Grow-only, like the other envelopes: fields get added, never removed or repurposed.
pub fn describe() -> serde_json::Value {
    use serde_json::json;

    let name_field = |help: &str| {
        json!({
            "id": "name",
            "label": "Project name",
            "help": help,
            "type": "text",
            "positional": true,
            "required": true,
            // What `kebab_name` accepts without changing it. A name outside this still works (it
            // is normalized), but a caller can offer the normalized form before committing.
            "pattern": "^[a-z][a-z0-9]*(-[a-z0-9]+)*$",
            "placeholder": "my-thing",
        })
    };
    let id_field = |label: &str, flag: &str, help: &str| {
        json!({
            "id": "id",
            "label": label,
            "help": help,
            "type": "text",
            "flag": flag,
            "required": false,
            "placeholder": default_id("<name>"),
        })
    };

    let target_options: Vec<serde_json::Value> = targets::TARGETS
        .iter()
        .map(|t| {
            json!({
                "value": t.name,
                "label": t.label,
                "detail": format!("{} · {}", t.os, t.toolkit),
                "buildable_here": t.host == "any" || t.host == targets::host_os(),
                "experimental": t.experimental,
                "deprecated": t.deprecated,
            })
        })
        .collect();
    let toolkit_options: Vec<serde_json::Value> = TOOLKITS
        .iter()
        .map(|tk| json!({ "value": tk, "label": toolkit_label(tk) }))
        .collect();
    let platform_options: Vec<serde_json::Value> = PLATFORMS
        .iter()
        .map(|pl| json!({ "value": pl, "label": platform_label(pl) }))
        .collect();

    json!({
        "schema": 1,
        "host": {
            "os": targets::host_os(),
            // The target this machine should be told to run. On a Linux desktop it follows the
            // desktop's toolkit, so a caller never needs to detect GNOME or KDE itself.
            "default_target": targets::host_default(),
        },
        "kinds": [
            {
                "id": "app",
                "label": "App",
                "detail": "A complete Day app",
                "command": ["new", "app"],
                "fields": [
                    name_field("Becomes the crate name. `MyApp` is normalized to `my-app`."),
                    id_field(
                        "Application id",
                        "--appid",
                        "Reverse-DNS bundle id — the Apple bundle id and Android application id.",
                    ),
                    {
                        "id": "targets",
                        "label": "Platform-toolkits",
                        "help": "Each one is a platform and the native toolkit to draw with. More can be added later with `day project add-target`.",
                        "type": "multi-select",
                        "flag": "--toolkit",
                        "list": "repeat",
                        "required": true,
                        "default": [targets::host_default()],
                        "options": target_options,
                    },
                    {
                        "id": "title",
                        "label": "Window title",
                        "help": "Shown in the window and as the store display name.",
                        "type": "text",
                        "flag": "--title",
                        "required": false,
                        "placeholder": "the name, title-cased",
                    },
                    {
                        "id": "github",
                        "label": "Git repository and GitHub workflow",
                        "help": "Initialize git in the new directory, with a .gitignore and a GitHub Actions workflow that builds and tests every target on a push. No leaves all three out.",
                        "type": "boolean",
                        "flag": "--github",
                        "negated_flag": "--no-github",
                        "required": false,
                        "default": "true",
                        "options": [
                            { "value": "true", "label": "Yes" },
                            { "value": "false", "label": "No" },
                        ],
                    },
                ],
            },
            {
                "id": "piece",
                "label": "Piece",
                "detail": "A custom user-interface component (a widget)",
                "command": ["new", "piece"],
                "fields": [
                    name_field("Becomes the crate name for the piece."),
                    {
                        "id": "native",
                        "label": "What kind of piece?",
                        "type": "select",
                        // Composite is the default and needs no flag; native is expressed by
                        // naming toolkits, so this field selects which of the two paths runs
                        // rather than emitting a flag of its own.
                        "flag": null,
                        "required": true,
                        "default": "composite",
                        "options": [
                            {
                                "value": "composite",
                                "label": "Composite",
                                "detail": "Composite piece without any native per-toolkit implementation code",
                            },
                            {
                                "value": "native",
                                "label": "Native",
                                "detail": "A native control with separate per-toolkit implementations",
                            },
                        ],
                    },
                    {
                        "id": "toolkits",
                        "label": "Which toolkits should it support?",
                        "type": "multi-select",
                        "flag": "--toolkits",
                        "list": "comma",
                        "required": true,
                        "visible_when": { "field": "native", "equals": "native" },
                        "default": [TOOLKITS[host_toolkit_index()]],
                        "options": toolkit_options,
                    },
                    id_field(
                        "Package id",
                        "--id",
                        "Reverse-DNS id — also the piece KIND and the Java package.",
                    ),
                ],
            },
            {
                "id": "part",
                "label": "Part",
                "detail": "A custom platform-integration component (headless)",
                "command": ["new", "part"],
                "fields": [
                    name_field("Becomes the crate name for the part."),
                    {
                        "id": "platforms",
                        "label": "Which platforms should it support?",
                        "type": "multi-select",
                        "flag": "--platforms",
                        "list": "comma",
                        "required": true,
                        "default": PLATFORMS,
                        "options": platform_options,
                    },
                    id_field(
                        "Package id",
                        "--id",
                        "Reverse-DNS id — also the Java package.",
                    ),
                ],
            },
        ],
    })
}

pub fn interactive() -> Result<(), CliError> {
    let p = Prompt::new(false);
    if !p.enabled() {
        return Err(CliError::usage(
            "`day new` with no arguments needs an interactive terminal.\n       In a script or CI, use `day new app|piece|part <name> …` with flags.",
        ));
    }
    let kind = p.choose(
        "What kind of Day project would you like to create?",
        &[
            "App: a complete Day app".into(),
            "Part: a custom platform-integration component (headless)".into(),
            "Piece: a custom user-interface component (a widget)".into(),
        ],
        0,
    );
    match kind {
        0 => app(
            None,
            &[],
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            false,
            false,
            None, // the dialog scaffolds against the day this CLI ships with (--day-version's job)
            false,
            false, // interactive scaffolds keep the website; opting out is the flag's job
            None,  // the repository question is asked, as it is for `day new app`
            &[],   // extra locales are the flag's job too; the scaffold's default is en
            None,  // icon seed defaults to the app id (docs/icons.md#generate)
        ),
        // Interactive scaffolds keep a piece's demo and the Java in src/; opting out is the flags' job.
        1 => part(None, None, None, None, false, false, None, false, None),
        _ => piece(
            None, None, false, None, None, false, false, None, false, false, None,
        ),
    }
}

/// Resolve the required project name: the positional if given, else prompt (interactive) or error.
fn resolve_name(p: &Prompt, name: Option<&str>) -> Result<String, CliError> {
    if let Some(n) = name {
        let n = n.trim();
        if !n.is_empty() {
            return Ok(n.to_string());
        }
    }
    if p.enabled() {
        let n = p.line("Project name", None);
        if n.is_empty() {
            // Empty here means EOF (Ctrl-D) at the prompt; report it like the non-interactive path.
            Err(CliError::usage("a <name> is required."))
        } else {
            Ok(n)
        }
    } else {
        Err(CliError::usage(
            "a <name> is required (e.g. `day new app my-app`).",
        ))
    }
}

/// The crate name for whatever the user typed: lowercase kebab-case, the Cargo convention.
///
/// The name becomes the package name, and a package name with a capital in it makes a crate
/// ident with one (`Day-Rise` ⇒ `Day_Rise`), which trips `non_snake_case`. That lint fires on
/// the crate root, so the only place to silence it is a crate-level `allow`, and a crate-level
/// allow covers every function, variable and module in the app as well as its name. Normalizing
/// here is what keeps a scaffolded app from being born with its naming lints switched off.
///
/// Renaming the lib target instead is not open to us: `day build` derives the iOS staticlib and
/// Android cdylib file names from the package name (mobile.rs), so a differently-named lib would
/// not be found.
///
/// `Day-Rise` ⇒ `day-rise`, `MyApp` ⇒ `my-app`, `my_app` ⇒ `my-app`, `day-rise` ⇒ unchanged. The
/// display title is derived from the result (`day-rise` ⇒ "Day Rise"), so the capitalization the
/// user typed still reaches the window title even though the crate name is lowered.
fn kebab_name(name: &str) -> String {
    let mut out = String::new();
    let mut prev_lower_or_digit = false;
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            // A capital after a lowercase or a digit starts a new word: `MyApp` ⇒ `my-app`,
            // `Day2App` ⇒ `day2-app`. A run of capitals (`HTTPServer`) does not split on every
            // letter, only where the run ends, which `prev_lower_or_digit` already encodes.
            if ch.is_ascii_uppercase() && prev_lower_or_digit {
                out.push('-');
            }
            out.push(ch.to_ascii_lowercase());
            prev_lower_or_digit = !ch.is_ascii_uppercase();
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
            prev_lower_or_digit = false;
        }
    }
    let s = out.trim_matches('-').to_string();
    // Cargo rejects a leading digit; the same guard `snake_ident` applies.
    if s.is_empty() || s.starts_with(|c: char| c.is_ascii_digit()) {
        format!("day-{s}")
    } else {
        s
    }
}

/// Resolve the reverse-DNS id: the flag if given, else prompt with `default` (interactive) or `default`.
fn resolve_id(p: &Prompt, question: &str, id: Option<&str>, default: &str) -> String {
    if let Some(s) = id {
        let s = s.trim();
        if !s.is_empty() {
            return s.to_string();
        }
    }
    if p.enabled() {
        p.line(question, Some(default))
    } else {
        default.to_string()
    }
}

/// The last segment of a default app id.
///
/// A reverse-DNS id has to satisfy two rules at once, and they disagree about separators: Apple
/// bundle ids allow only alphanumerics, `-` and `.`, while an Android package segment must be a
/// Java identifier, so `-` is out and `_` is in. The MSIX manifest schema sides with Apple. The
/// intersection is alphanumerics alone, so a separator in the project name is DROPPED rather than
/// mapped to a character that is invalid on some platform the scaffold also generates for.
fn bundle_segment(name: &str) -> String {
    let s: String = name
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect();
    if s.is_empty() || s.starts_with(|c: char| c.is_ascii_digit()) {
        format!("day{s}")
    } else {
        s
    }
}

fn default_id(name: &str) -> String {
    format!("dev.example.{}", bundle_segment(name))
}

/// Parse + validate a comma-separated toolkit list for a native piece.
fn parse_toolkits(csv: &str) -> Result<Vec<String>, CliError> {
    let mut v = Vec::new();
    for t in csv.split(',') {
        let t = t.trim().to_ascii_lowercase();
        let t = targets::canonical(&t).to_string();
        if t.is_empty() {
            continue;
        }
        if !TOOLKITS.contains(&t.as_str()) {
            return Err(CliError::usage(format!(
                "unknown toolkit {t:?} (choose from {})",
                TOOLKITS.join(", ")
            )));
        }
        if !v.contains(&t) {
            v.push(t);
        }
    }
    Ok(with_xaml_family(v))
}

/// `winui` and `xaml` are one native half: a single shim compiled against WinUI 3 or system XAML
/// (`DAY_WINUI`), whose `winui` feature builds on `xaml`. Asking for either scaffolds both, so a
/// piece never supports one Windows target and fails to build for the other.
fn with_xaml_family(mut v: Vec<String>) -> Vec<String> {
    let family = ["winui", "xaml"];
    if v.iter().any(|t| family.contains(&t.as_str())) {
        for t in family {
            if !v.iter().any(|x| x == t) {
                v.push(t.to_string());
            }
        }
    }
    v
}

/// Parse + validate a comma-separated platform list for a PART.
fn parse_platforms(csv: &str) -> Result<Vec<String>, CliError> {
    let mut v = Vec::new();
    for pl in csv.split(',') {
        let pl = pl.trim().to_ascii_lowercase();
        if pl.is_empty() {
            continue;
        }
        if !PLATFORMS.contains(&pl.as_str()) {
            return Err(CliError::usage(format!(
                "unknown platform {pl:?} (choose from {})",
                PLATFORMS.join(", ")
            )));
        }
        if !v.contains(&pl) {
            v.push(pl);
        }
    }
    Ok(v)
}

fn toolkit_label(tk: &str) -> String {
    let human = match tk {
        "appkit" => "AppKit — macOS",
        "gtk" => "GTK — Linux / macOS / Windows",
        "qt" => "Qt — Linux / macOS / Windows",
        "uikit" => "UIKit — iOS",
        "material" => "Android — Material Design Components",
        "winui" => "WinUI 3 — Windows",
        "xaml" => "XAML (deprecated) — Windows",
        _ => tk,
    };
    format!("{human}  ({tk})")
}

fn platform_label(pl: &str) -> String {
    let human = match pl {
        "macos" => "macOS",
        "ios" => "iOS",
        "android" => "Android",
        "linux" => "Linux",
        "windows" => "Windows",
        _ => pl,
    };
    format!("{human}  ({pl})")
}

/// The `TOOLKITS` index of the host's desktop toolkit: the sensible preselection for a native
/// piece.
///
/// Taken from the host default rather than matched by OS a second time: this used to answer `gtk`
/// for every Linux host, which preselected the wrong toolkit for anyone on a Qt desktop.
fn host_toolkit_index() -> usize {
    let want = targets::find(targets::host_default()).map_or("appkit", |t| t.toolkit);
    TOOLKITS.iter().position(|&t| t == want).unwrap_or(0)
}

fn target_menu_label(t: &targets::Target) -> String {
    if let Some(successor) = t.deprecated {
        format!("{}  ({})  [DEPRECATED: use {successor}]", t.label, t.name)
    } else if t.experimental {
        format!("{}  ({})  [EXPERIMENTAL]", t.label, t.name)
    } else {
        format!("{}  ({})", t.label, t.name)
    }
}

/// Parse `--day-version` (if any) and resolve the dependency source, reporting a bad spec or a
/// contradictory combination as a usage error. Shared by the three scaffold entry points.
fn resolve_deps(
    local: Option<&Path>,
    git: bool,
    registry: bool,
    day_version: Option<&str>,
) -> Result<Deps, CliError> {
    let day = day_version
        .map(DaySource::parse)
        .transpose()
        .map_err(CliError::usage)?;
    if let Some(d) = &day {
        ops::status("Day", &format!("scaffolding against {}", d.label()));
    }
    Deps::resolve(local, git, registry, day).map_err(CliError::usage)
}

/// Scaffold a piece. No `--toolkits` (and not interactively chosen native) ⇒ a composite piece.
/// Unless `no_demo`, `demo/` beside the crate is a one-page app that shows it ([`PieceDemo`]).
/// A native piece's Android Java goes to `src/Day<Name>.java` unless `java_in_src` is
/// `Some(false)`, which keeps a `platform/android/java/` tree.
#[allow(clippy::too_many_arguments)] // one arg per `day new piece` flag, resolved in order
pub fn piece(
    name: Option<&str>,
    toolkits_csv: Option<&str>,
    composite: bool,
    id: Option<&str>,
    local: Option<&Path>,
    git: bool,
    registry: bool,
    day_version: Option<&str>,
    no_input: bool,
    no_demo: bool,
    java_in_src: Option<bool>,
) -> Result<(), CliError> {
    let p = Prompt::new(no_input);
    let name = kebab_name(&resolve_name(&p, name)?);
    let dir = PathBuf::from(&name);
    if dir.exists() {
        return Err(CliError::failure(format!("{name:?} already exists")));
    }
    let deps = resolve_deps(local, git, registry, day_version)?;

    // Toolkits: an explicit --toolkits list wins; --composite forces empty; otherwise ask (or, when
    // non-interactive, default to a composite piece, the zero-config choice).
    let toolkits: Vec<String> = if composite {
        Vec::new()
    } else if let Some(csv) = toolkits_csv {
        parse_toolkits(csv)?
    } else if p.enabled() {
        let native = p.choose(
            "What kind of piece?",
            &[
                "Composite — pure composition; every toolkit with no per-backend code".into(),
                "Native — a distinct native control, one implementation per toolkit".into(),
            ],
            0,
        ) == 1;
        if native {
            let opts: Vec<String> = TOOLKITS.iter().map(|t| toolkit_label(t)).collect();
            let picked = p.choose_multi(
                "Which toolkits should it support?",
                &opts,
                &[host_toolkit_index()],
            );
            if picked.is_empty() {
                return Err(CliError::usage(
                    "a native piece needs at least one toolkit.",
                ));
            }
            with_xaml_family(picked.iter().map(|i| TOOLKITS[*i].to_string()).collect())
        } else {
            Vec::new()
        }
    } else {
        Vec::new()
    };

    // Only the Android backend has Java to place. Naming the flag without `material` is a mistake; the
    // default has nothing to move.
    if java_in_src == Some(true) && !toolkits.iter().any(|t| t == "material") {
        return Err(CliError::usage(
            "--java-in-src places a native piece's Android Java; add material to --toolkits.",
        ));
    }
    let java_in_src = java_in_src.unwrap_or(true);

    let rid = resolve_id(
        &p,
        "Reverse-DNS id (also the piece KIND)",
        id,
        &default_id(&name),
    );
    let repl = Repl::new(&name, Some(rid.as_str()));

    let (mut files, next) = if toolkits.is_empty() {
        (composite_piece_files(&repl, &deps), COMPOSITE_NEXT)
    } else {
        (
            native_piece_files(&repl, &deps, &toolkits, java_in_src),
            NATIVE_NEXT,
        )
    };
    let mut next = repl.expand(next);
    if !no_demo {
        for (path, text) in &mut files {
            if path == "README.md" {
                text.push_str(&repl.expand(DEMO_SECTION));
            }
        }
    }
    write_all(&dir, &files, &name)?;
    if !no_demo {
        let demo = PieceDemo {
            piece: &repl,
            toolkits: &toolkits,
        };
        let app = demo.app(&deps);
        write_app(
            &dir.join("demo"),
            &format!("{name}/demo"),
            &app,
            Some(&demo),
        )?;
        let _ = writeln!(
            next,
            "    # the demo app:  cd demo && day launch -t {} --script dayscript/demo.yaml",
            targets::suggested(&app.targets)
        );
    }
    eprintln!("{next}");
    Ok(())
}

/// Scaffold a headless part. No `--platforms` (and not interactively chosen) ⇒ all platforms.
/// Its Android Java goes to `src/Day<Name>.java` unless `java_in_src` is `Some(false)`, which
/// keeps a `platform/android/java/` tree.
#[allow(clippy::too_many_arguments)] // one arg per `day new part` flag, resolved in order
pub fn part(
    name: Option<&str>,
    platforms_csv: Option<&str>,
    id: Option<&str>,
    local: Option<&Path>,
    git: bool,
    registry: bool,
    day_version: Option<&str>,
    no_input: bool,
    java_in_src: Option<bool>,
) -> Result<(), CliError> {
    let p = Prompt::new(no_input);
    let name = kebab_name(&resolve_name(&p, name)?);
    let dir = PathBuf::from(&name);
    if dir.exists() {
        return Err(CliError::failure(format!("{name:?} already exists")));
    }
    let deps = resolve_deps(local, git, registry, day_version)?;

    let platforms: Vec<String> = if let Some(csv) = platforms_csv {
        parse_platforms(csv)?
    } else if p.enabled() {
        let opts: Vec<String> = PLATFORMS.iter().map(|pl| platform_label(pl)).collect();
        let all: Vec<usize> = (0..PLATFORMS.len()).collect();
        let picked = p.choose_multi("Which platforms should it support?", &opts, &all);
        if picked.is_empty() {
            return Err(CliError::usage("a part needs at least one platform."));
        }
        picked.iter().map(|i| PLATFORMS[*i].to_string()).collect()
    } else {
        PLATFORMS
            .iter()
            .map(std::string::ToString::to_string)
            .collect()
    };

    // Only the Android platform has Java to place. Naming the flag without it is a mistake; the
    // default has nothing to move.
    if java_in_src == Some(true) && !platforms.iter().any(|pl| pl == "android") {
        return Err(CliError::usage(
            "--java-in-src places a part's Android Java; add android to --platforms.",
        ));
    }

    let rid = resolve_id(
        &p,
        "Reverse-DNS id (also the Java package)",
        id,
        &default_id(&name),
    );
    let repl = Repl::new(&name, Some(rid.as_str()));
    let files = part_files(&repl, &deps, &platforms, java_in_src.unwrap_or(true));
    write_all(&dir, &files, &name)?;
    eprintln!("{}", repl.expand(PART_NEXT));
    Ok(())
}

/// Scaffold a Day APP. Targets come from repeated `--toolkit <target>` and/or a `--targets <csv>`;
/// absent ⇒ interactive multi-select (or, non-interactively, the host's default target). `--appid` /
/// `--bundleid` / `--id` all name the same reverse-DNS id.
#[allow(clippy::too_many_arguments)] // one arg per `day new app` flag, resolved in order
pub fn app(
    name: Option<&str>,
    toolkits: &[String],
    appid: Option<&str>,
    bundleid: Option<&str>,
    id: Option<&str>,
    title: Option<&str>,
    template: Option<&str>,
    targets_csv: Option<&str>,
    local: Option<&Path>,
    git: bool,
    registry: bool,
    day_version: Option<&str>,
    no_input: bool,
    no_website: bool,
    github: Option<bool>,
    locales: &[String],
    icon_seed: Option<&str>,
) -> Result<(), CliError> {
    let p = Prompt::new(no_input);
    // Two names, because an app has two identities and they follow different conventions.
    //
    // `repo` is what the user typed, case intact: the directory this scaffolds into, and the
    // GitHub Pages path in website/site.toml. A Pages URL is case-sensitive in its repository
    // segment, so `daybrite.github.io/Day-Rise` and `.../day-rise` are not the same site;
    // lowering it would point a scaffolded app's canonical URL at a 404.
    //
    // `name` is the Cargo package name, always lowercase kebab (see `kebab_name`), which is
    // what every derived identifier hangs off. `day new app Day-Rise` therefore produces a
    // `Day-Rise/` directory holding a `day-rise` package, exactly the shape the Day apps have.
    let repo = resolve_name(&p, name)?;
    let name = kebab_name(&repo);
    let dir = PathBuf::from(&repo);
    if dir.exists() {
        return Err(CliError::failure(format!("{repo:?} already exists")));
    }
    let deps = resolve_deps(local, git, registry, day_version)?;

    // --locales, comma/space-splittable like --toolkit. Validated before anything is written,
    // so a bad tag is a clean error rather than a half-localized scaffold.
    let mut wanted_locales: Vec<String> = Vec::new();
    for t in crate::cli::split_list(locales) {
        if let Err(e) = crate::localize::validate_tag(&t) {
            return Err(CliError::usage(format!("--locales: {e}")));
        }
        if !wanted_locales.contains(&t) {
            wanted_locales.push(t);
        }
    }

    // --appid / --bundleid / --id all name the same reverse-DNS id; reject a conflict between them.
    let flag_id = match (appid.map(str::trim), bundleid.map(str::trim)) {
        (Some(a), Some(b)) if !a.is_empty() && !b.is_empty() && a != b => {
            return Err(CliError::usage(format!(
                "--appid ({a:?}) and --bundleid ({b:?}) must match"
            )));
        }
        (Some(a), _) if !a.is_empty() => Some(a),
        (_, Some(b)) if !b.is_empty() => Some(b),
        _ => id,
    };
    let rid = resolve_id(
        &p,
        "Bundle id / application id (reverse-DNS)",
        flag_id,
        &default_id(&name),
    );

    // Targets: repeated --toolkit + optional --targets csv, each comma-splittable.
    let mut requested: Vec<String> = Vec::new();
    for raw in toolkits.iter().map(String::as_str).chain(targets_csv) {
        for t in raw.split(',') {
            let t = t.trim();
            if !t.is_empty() && !requested.iter().any(|x| x == t) {
                requested.push(t.to_string());
            }
        }
    }

    let targets: Vec<String> = if !requested.is_empty() {
        for t in &requested {
            if targets::find(t).is_none() {
                return Err(CliError::usage(format!(
                    "unknown target {t:?}\n       choose from: {}",
                    targets::TARGETS
                        .iter()
                        .map(|t| t.name)
                        .collect::<Vec<_>>()
                        .join(", ")
                )));
            }
        }
        requested
    } else if p.enabled() {
        let opts: Vec<String> = targets::TARGETS.iter().map(target_menu_label).collect();
        // Every target pre-selected. An app is cheaper to narrow than to widen: dropping one is
        // deleting a line from `[app] targets`, while adding one back means `day project add-target`
        // and a host project that was never generated. Day's whole claim is that the same source
        // runs everywhere, so the scaffold says so from the first build.
        let all: Vec<usize> = (0..targets::TARGETS.len()).collect();
        let picked = p.choose_multi(
            "Which platforms/toolkits should the app support?",
            &opts,
            &all,
        );
        if picked.is_empty() {
            return Err(CliError::usage("an app needs at least one target."));
        }
        picked
            .iter()
            .map(|i| targets::TARGETS[*i].name.to_string())
            .collect()
    } else {
        // Same answer with `--no-input`: all of them, so a scripted scaffold and an interactive
        // one produce the same project.
        targets::TARGETS
            .iter()
            .map(|t| t.name.to_string())
            .collect()
    };

    // The id has to be one every chosen target accepts, because one id serves them all until
    // the project adds an override. Android and HarmonyOS take a Java package name, which is the
    // strict end: AGP refuses a hyphen in a namespace, and so does HarmonyOS in `bundleName`.
    for target in &targets {
        let os = crate::targets::find(target).map_or_default(|t| t.os);
        if let Err(why) = crate::meta::validate_app_id(&rid, os) {
            return Err(CliError::usage(format!(
                "{why}\n       `--appid` names the id every target builds under; \
                 `day new app <name>` without it derives one that always works"
            )));
        }
    }

    let title = if let Some(t) = title.map(str::trim).filter(|t| !t.is_empty()) {
        t.to_string()
    } else {
        let d = default_title(&name);
        p.line("App title (window / store display name)", Some(&d))
    };

    // A repository from the first commit: git initialized in the new directory, .gitignore, and
    // the GitHub workflow that builds and tests every target on a push. Declined, all three stay
    // out; `--github` / `--no-github` answer for the prompt, and `--no-input` says yes.
    let github = if let Some(answer) = github {
        answer
    } else {
        let options = ["Yes".to_string(), "No".to_string()];
        p.choose(
            "Set up a git repository with a GitHub workflow that builds and tests the app?",
            &options,
            0,
        ) == 0
    };

    let mut repl = Repl::new(&name, Some(rid.as_str()));
    repl.repo.clone_from(&repo);
    // Computed here rather than taken from the template context: this is advice for the person
    // standing at this terminal, and nothing rendered into the project may depend on the host.
    let run_target = targets::suggested(&targets).to_string();
    // Asked before the directory exists, from where it will be created: a `true` answer comes
    // from a repository above it.
    let nested = github && inside_repository(dir.parent().filter(|p| !p.as_os_str().is_empty()));
    let spec = AppSpec {
        repl,
        title,
        deps: &deps,
        targets,
        template,
        no_website,
        github,
        nested,
        locales: wanted_locales,
        icon_seed,
    };
    write_app(&dir, &name, &spec, None)?;
    if nested {
        ops::status(
            "Git",
            &format!(
                "inside an existing repository, so none was initialized and no workflow was \
                 written; one at that repository's root builds this project with \
                 `project-path: {}` (https://github.com/daybrite/actions)",
                dir.display()
            ),
        );
    } else if github {
        init_repository(&dir);
    }
    // The suggested target is what this machine can run, not the first one declared; see
    // `targets::suggested`. `day doctor` stays unscoped: the app declares several targets and a
    // first run is the moment to learn which of them this machine is missing tools for. The
    // directory is `repo`, the name as typed: `day new app Some-Fair` scaffolds `Some-Fair/`
    // holding a `some-fair` package, and a `cd some-fair` finds nothing on a case-sensitive
    // file system.
    eprintln!("\n  next:\n    cd {repo}\n    day doctor\n    day launch -t {run_target}\n");
    Ok(())
}

/// An app with every question answered: what [`write_app`] scaffolds.
struct AppSpec<'a> {
    repl: Repl,
    title: String,
    deps: &'a Deps,
    targets: Vec<String>,
    /// The `--template` source; `None` is the embedded app template.
    template: Option<&'a str>,
    no_website: bool,
    /// Whether the scaffold is a repository: `.gitignore` and `.github/` ship, and `day new app`
    /// runs `git init`. Declined, every git-facing file stays out of the tree.
    github: bool,
    /// The directory sits inside a repository already (a Day project added to an existing
    /// one): `.gitignore` still ships, since the enclosing repository's knows nothing of
    /// `build/` or `target/` here, but the workflow does not, because GitHub reads `.github/`
    /// at the repository root only. No `git init` either; the enclosing repository is the one.
    nested: bool,
    /// Locales beyond the template's own `en`.
    locales: Vec<String>,
    icon_seed: Option<&'a str>,
}

/// Whether `dir` (the current directory when `None`, which is where `day new app Name` run in
/// place creates its directory) lies inside a git work tree. `false` without git on PATH.
fn inside_repository(dir: Option<&Path>) -> bool {
    use std::process::{Command, Stdio};
    let mut cmd = Command::new("git");
    cmd.args(["rev-parse", "--is-inside-work-tree"]);
    if let Some(dir) = dir {
        cmd.current_dir(dir);
    }
    cmd.stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// `git init` in the scaffolded directory, unless it already sits inside a repository (a demo
/// or a sub-project of one), in which case that repository is the one. Best-effort: without git
/// on PATH the scaffold is still complete, and the note says what was skipped.
fn init_repository(dir: &Path) {
    use std::process::{Command, Stdio};
    // Asked from the new directory itself, which is not a repository yet: a `true` answer
    // comes from a repository above it.
    if inside_repository(Some(dir)) {
        ops::status(
            "Git",
            "inside an existing repository, so none was initialized",
        );
        return;
    }
    match Command::new("git")
        .args(["init", "-q"])
        .current_dir(dir)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
    {
        Ok(s) if s.success() => ops::status("Git", "initialized an empty repository"),
        Ok(_) => ops::status(
            "Git",
            "`git init` failed; initialize the repository by hand",
        ),
        Err(_) => ops::status(
            "Git",
            "git is not on PATH; initialize the repository by hand",
        ),
    }
}

/// Everything `day new app` does once its questions are answered: render the template, write it
/// into `dir`, add the extra locales, and generate the icon. `day new piece` writes its `demo/`
/// through here too, so a demo gets the same host projects, manifest, and icon an app does.
/// `label` names the directory in the status line.
fn write_app(
    dir: &Path,
    label: &str,
    app: &AppSpec<'_>,
    demo: Option<&PieceDemo<'_>>,
) -> Result<(), CliError> {
    let rendered = render_app(app, demo).map_err(CliError::failure)?;
    write_all_bytes(dir, &rendered, label)?;
    // The scaffold ships `en` and translated catalogs for a few more locales (the template's
    // `resource/locales/<tag>/`); each of those, and each further `--locales` tag, is exactly a
    // `day localize add` on the fresh project, so the flag and the command can never disagree
    // about what adding a locale means (fluent copies, store copies, Xcode localizations,
    // site.toml; see localize.rs). A catalog that is already there is kept as it is.
    let shipped = rendered
        .iter()
        .filter_map(|(path, _)| path.strip_prefix("resource/locales/")?.split_once('/'))
        .map(|(tag, _)| tag.to_string());
    let mut tags: Vec<String> = Vec::new();
    for tag in shipped.chain(app.locales.iter().cloned()) {
        if !tags.contains(&tag) {
            tags.push(tag);
        }
    }
    for tag in tags.iter().filter(|t| t.as_str() != "en") {
        let lines = crate::localize::add(dir, tag)
            .map_err(|e| CliError::failure(format!("--locales {tag}: {e}")))?;
        for l in &lines {
            ops::status("Localize", l);
        }
    }
    // A unique generated icon per app (docs/icons.md#generate), seeded by the app id by
    // default, so the same id always scaffolds the same icon; `--icon-seed` overrides. The
    // template's placeholder master is replaced, then every platform output is rendered from
    // it. Best-effort: a fresh scaffold without its icon set regenerated is still a valid
    // project (`day icon build` finishes the job), so failures warn rather than abort.
    let seed = match app.icon_seed {
        Some(spec) => crate::icon::resolve_seed(Some(spec)),
        None => day_vector::icongen::seed_from_str(&app.repl.id),
    };
    match crate::meta::find_project(Some(dir)) {
        Ok(project) => match crate::icon::generate_master(&project, seed, true) {
            Ok(master) => {
                ops::status("Icon", &format!("generated (seed {seed})"));
                // The same mark, staged as a vector so the Welcome page can draw it through
                // `res::vectors::app_mark` (docs/vectors.md). Copied rather than referenced:
                // `resource/icons/` is the icon pipeline's input and is not a resource bucket,
                // and an app that later redraws its welcome art should not thereby change every
                // platform's launcher icon. Scaffold-time only; `day icon build` never rewrites it.
                let mark = project.root.join("resource/vectors/app_mark.svg");
                let staged = mark
                    .parent()
                    .ok_or_else(|| "no parent".to_string())
                    .and_then(|d| std::fs::create_dir_all(d).map_err(|e| format!("mkdir: {e}")))
                    .and_then(|()| std::fs::copy(&master, &mark).map_err(|e| format!("copy: {e}")));
                if let Err(e) = staged {
                    ops::status("Warning", &format!("welcome art: {e}"));
                }
                let opts = crate::icon::IconOptions {
                    master: None,
                    check: false,
                    platforms: Vec::new(),
                };
                if let Err(crate::icon::IconError::Other(e)) = crate::icon::run(&project, &opts) {
                    ops::status(
                        "Warning",
                        &format!("icon outputs: {e} — run `day icon build`"),
                    );
                }
            }
            Err(e) => ops::status("Warning", &format!("icon: {e} — run `day icon new`")),
        },
        Err(e) => ops::status("Warning", &format!("icon: {e} — run `day icon new`")),
    }
    Ok(())
}

/// The files [`write_app`] writes, rendered and not yet on disk.
fn render_app(
    app: &AppSpec<'_>,
    demo: Option<&PieceDemo<'_>>,
) -> Result<Vec<(String, Vec<u8>)>, String> {
    let mut ctx = template_context(&app.repl, app.title.clone(), app.deps, &app.targets);
    if let Some(demo) = demo {
        demo.adjust_context(&mut ctx, app.deps);
    }
    let files = load_template(app.template)?;
    // Only the host projects the chosen targets need; `day project add-target` materializes the
    // rest from the same template later.
    let mut files = crate::template::filter_for_targets(files, &app.targets);
    files.retain(|f| {
        !crate::xcode::is_scaffold_file(&f.path) && !crate::native_host::is_scaffold_file(&f.path)
    });
    // website/ ships by default: two small files that make the shared CI workflow build and
    // deploy a project site (daysite). Opting out is one flag, and adding it back later is
    // copying those two files; nothing else references them.
    if app.no_website {
        files.retain(|f| !f.path.starts_with("website/"));
    }
    let mut rendered = crate::template::render(&files, &ctx)?;
    // No repository: nothing git reads — `.gitignore` at any depth, `.github/`, and a `.git/`
    // a template might carry — and the README stops describing the workflow it does not have.
    if !app.github {
        rendered.retain(|(path, _)| !is_git_facing(path));
        for (path, bytes) in &mut rendered {
            if path == "README.md" {
                *bytes = without_workflow_bullet(bytes);
            }
        }
    } else if app.nested {
        // Inside a repository already: `.gitignore` stays (see `AppSpec::nested`), the workflow
        // goes, and the README stops describing it.
        rendered.retain(|(path, _)| !path.split('/').any(|segment| segment == ".github"));
        for (path, bytes) in &mut rendered {
            if path == "README.md" {
                *bytes = without_workflow_bullet(bytes);
            }
        }
    }
    Ok(match demo {
        Some(demo) => demo.cut(rendered, app),
        None => rendered,
    })
}

/// A rendered path that exists for git or GitHub: `.gitignore` anywhere, and anything under
/// `.github/` or `.git/`.
fn is_git_facing(path: &str) -> bool {
    path.split('/')
        .any(|segment| segment == ".gitignore" || segment == ".github" || segment == ".git")
}

/// The README without its `.github/workflows/ci.yml` bullet (the bullet and its indented
/// continuation lines).
fn without_workflow_bullet(bytes: &[u8]) -> Vec<u8> {
    let text = String::from_utf8_lossy(bytes);
    let mut out = String::with_capacity(text.len());
    let mut skipping = false;
    for line in text.split_inclusive('\n') {
        if line.starts_with("- `.github/workflows/ci.yml`") {
            skipping = true;
            continue;
        }
        if skipping && line.starts_with("  ") {
            continue;
        }
        skipping = false;
        out.push_str(line);
    }
    out.into_bytes()
}

/// A piece's `demo/`: the app template, rendered by [`render_app`] like any app and then cut to
/// one page that shows the piece. Its manifests and host projects are what `day new app` writes
/// for the same targets.
struct PieceDemo<'a> {
    piece: &'a Repl,
    /// A native piece's toolkits; empty for a composite piece.
    toolkits: &'a [String],
}

impl PieceDemo<'_> {
    /// The demo as an app: `<piece>-demo`, id `<piece id>.demo`, on the targets the piece draws on.
    fn app<'d>(&self, deps: &'d Deps) -> AppSpec<'d> {
        let name = format!("{}-demo", self.piece.crate_name);
        let id = format!("{}.demo", self.piece.id);
        AppSpec {
            repl: Repl::new(&name, Some(&id)),
            title: format!("{} Demo", default_title(&self.piece.crate_name)),
            deps,
            targets: demo_targets(self.toolkits),
            template: None,
            no_website: true,
            // The demo keeps its .gitignore (the piece's repository holds it); `cut` drops
            // `.github/`, and no `git init` runs for a demo.
            github: true,
            nested: false,
            locales: Vec::new(),
            icon_seed: None,
        }
    }

    /// Depend on the piece in place of the starter's own crates.
    fn adjust_context(
        &self,
        ctx: &mut std::collections::BTreeMap<&'static str, String>,
        deps: &Deps,
    ) {
        // The starter's editor binds through `model`, and one page has no editor.
        ctx.insert("day_dep", deps.dep("day", ""));
        // The piece by path, in place of the starter's settings crate, so the demo always builds the
        // code beside it.
        ctx.insert(
            "day_piece_deps",
            format!(
                "{} = {{ version = \"0.*\", path = \"..\" }}",
                self.piece.crate_name
            ),
        );
    }

    /// Keep what the template rendered for the manifests and host projects ([`DEMO_KEEPS`]), and
    /// replace the starter's pages, strings, walkthroughs, and README with the demo's own.
    fn cut(&self, rendered: Vec<(String, Vec<u8>)>, app: &AppSpec<'_>) -> Vec<(String, Vec<u8>)> {
        let mut files: Vec<(String, Vec<u8>)> = rendered
            .into_iter()
            .filter(|(path, _)| {
                DEMO_KEEPS.iter().any(|keep| {
                    path.as_str() == *keep || (keep.ends_with('/') && path.starts_with(*keep))
                })
            })
            .map(|(path, bytes)| {
                let bytes = match path.as_str() {
                    "Cargo.toml" => demo_cargo_toml(&bytes),
                    ".gitignore" => demo_gitignore(&bytes),
                    _ => bytes,
                };
                (path, bytes)
            })
            .collect();
        let native = !self.toolkits.is_empty();
        let pick = |native_tpl: &'static str, composite_tpl: &'static str| {
            if native { native_tpl } else { composite_tpl }
        };
        let first_target = app.targets.first().map_or("macos-appkit", String::as_str);
        for (path, tpl) in [
            ("README.md", DEMO_README),
            ("src/lib.rs", pick(DEMO_NATIVE_LIB, DEMO_COMPOSITE_LIB)),
            (
                "resource/locales/en/app.ftl",
                pick(DEMO_NATIVE_STRINGS, DEMO_COMPOSITE_STRINGS),
            ),
            (
                "dayscript/demo.yaml",
                pick(DEMO_NATIVE_SCRIPT, DEMO_COMPOSITE_SCRIPT),
            ),
        ] {
            let text = self
                .piece
                .expand(tpl)
                .replace("__TITLE__", &app.title)
                .replace("__FIRST_TARGET__", first_target);
            files.push((path.to_string(), text.into_bytes()));
        }
        files.sort_by(|a, b| a.0.cmp(&b.0));
        files
    }
}

/// What a piece's demo keeps from the rendered app template: the manifests, the build script, the
/// desktop entry point, the icon master, and every host project. A trailing `/` keeps a directory.
const DEMO_KEEPS: &[&str] = &[
    "Cargo.toml",
    "Day.toml",
    "build.rs",
    "clippy.toml",
    ".gitignore",
    "src/main.rs",
    "resource/icons/",
    "platform/",
];

/// Every target a native piece's toolkits draw on; every target for a composite piece, which
/// renders wherever Day does.
fn demo_targets(toolkits: &[String]) -> Vec<String> {
    targets::TARGETS
        .iter()
        .filter(|t| toolkits.is_empty() || toolkits.iter().any(|tk| tk == t.toolkit))
        .map(|t| t.name.to_string())
        .collect()
}

/// The app template's Cargo.toml without the serde dependencies the starter's item list persists
/// through (src/model.rs); a one-page demo has no item list.
fn demo_cargo_toml(bytes: &[u8]) -> Vec<u8> {
    let text = String::from_utf8_lossy(bytes);
    let mut out = String::with_capacity(text.len());
    for line in text
        .lines()
        .filter(|l| !l.starts_with("serde") && !l.contains("src/model.rs"))
    {
        out.push_str(line);
        out.push('\n');
    }
    out.into_bytes()
}

/// The app template's .gitignore, with its advice to commit Cargo.lock replaced by an entry that
/// ignores it: the demo builds the piece beside it, and the piece commits no lock.
fn demo_gitignore(bytes: &[u8]) -> Vec<u8> {
    let text = String::from_utf8_lossy(bytes);
    let lock = "# Cargo.lock too: the demo builds the piece beside it, which commits no lock.\nCargo.lock\n";
    let out = match text.find("# Not Cargo.lock") {
        Some(start) => {
            let end = text[start..]
                .find("\n\n")
                .map_or(text.len(), |i| start + i + 1);
            format!("{}{lock}{}", &text[..start], &text[end..])
        }
        None => format!("{text}\n{lock}"),
    };
    out.into_bytes()
}

/// The template context (docs/cli.md): every {{placeholder}} a template may use, built once
/// here so `day new app` and `day project add-target` render the same template identically.
fn template_context(
    repl: &Repl,
    title: String,
    deps: &Deps,
    targets: &[String],
) -> std::collections::BTreeMap<&'static str, String> {
    let mut ctx = std::collections::BTreeMap::new();
    ctx.insert("name", repl.crate_name.clone());
    ctx.insert("repo", repl.repo.clone());
    ctx.insert("repo_no_hyphens", repl.repo.replace('-', ""));
    ctx.insert("ident", repl.crate_ident.clone());
    ctx.insert("snake", repl.snake.clone());
    ctx.insert("pascal", repl.pascal.clone());
    ctx.insert("title", title);
    ctx.insert("id", repl.id.clone());
    // The organization segment of the app id (`dev.acme.thing` ⇒ `acme`), which is the GitHub
    // owner for the overwhelming majority of projects, and so the Pages host the generated
    // website should claim. The default id is `dev.example.<name>`, so an app scaffolded without
    // `--appid` still gets the `example.github.io` placeholder it had before.
    let org = repl
        .id
        .split('.')
        .nth(1)
        .filter(|s| !s.is_empty())
        .unwrap_or("example")
        .to_string();
    ctx.insert("org", org);
    // A deep-link URI scheme derived from the name (schemes allow only ALPHA/DIGIT/+/-/.).
    let scheme: String = repl
        .crate_name
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect::<String>()
        .to_lowercase();
    ctx.insert(
        "scheme",
        if scheme.is_empty() {
            "dayapp".into()
        } else {
            scheme
        },
    );
    // `model`: the per-property observable store the starter's editor binds through
    // (src/model.rs, docs/model.md).
    ctx.insert("day_dep", deps.dep("day", ", features = [\"model\"]"));
    // The resource-constant codegen helper the app's build.rs calls (§18.5), from the same source
    // (git / version / local path) as the `day` dep so it resolves identically.
    ctx.insert("day_build_dep", deps.dep("day-build", ""));
    // The body of `[lints.clippy]`: the list `day lint` holds every app's manifest to. The table
    // closes the manifest, so the list comes without its final newline; the template's line
    // supplies the one the file ends with.
    ctx.insert(
        "app_clippy_lints",
        crate::lint::APP_CLIPPY_LINTS.trim_end().to_string(),
    );
    // Settings supplies the starter's appearance and language controls.
    ctx.insert("day_piece_deps", deps.dep("day-piece-settings", ""));
    ctx.insert(
        "targets_toml",
        targets
            .iter()
            .map(|t| format!("\"{t}\""))
            .collect::<Vec<_>>()
            .join(", "),
    );
    // The same list unquoted, which is the form a CI workflow's `targets:` input takes. A
    // template that ships CI can then build exactly what the app was scaffolded with.
    ctx.insert("targets_list", targets.join(", "));
    // The day CLI the shared CI workflow installs (`day-version:`), from the same source as the
    // `day` dep so the CLI and the framework crates never disagree: a release's version, a git
    // pin's branch or commit, and `main` for an unpinned git dep or a local checkout, which CI
    // cannot reach.
    ctx.insert("day_ci_version", deps.ci_version());
    // Whether the scaffolded workflow names that version at all ([`Deps::ci_pinned`]). Empty is
    // false to `{{#if}}`.
    ctx.insert(
        "day_ci_pinned",
        if deps.ci_pinned() { "true" } else { "" }.to_string(),
    );
    // `deploy-web:` for the same workflow, which refuses the flag when web-dom is not a target.
    ctx.insert(
        "deploy_web",
        if targets.iter().any(|t| t == "web-dom") {
            "true".to_string()
        } else {
            "false".to_string()
        },
    );
    // Not the host's target (`targets::suggested`): a template renders into
    // files that get committed and read on other machines, and the scaffold is diffed against a
    // fresh `day new` on a Linux runner. A placeholder whose value depended on the desktop that
    // generated it would report drift forever. Host-specific advice belongs on the terminal,
    // where it is addressed to the person standing there.
    ctx.insert(
        "first_target",
        targets
            .first()
            .map_or("macos-appkit", String::as_str)
            .to_string(),
    );
    ctx
}

/// The `--template` source (dir / git URL), or the embedded default.
fn load_template(source: Option<&str>) -> Result<Vec<crate::template::TemplateFile>, String> {
    match source {
        Some(s) => crate::template::load(s),
        None => Ok(crate::template::builtin_app()),
    }
}

/// `day project add-target <target>…` adds targets to an existing app: it appends them to
/// Day.toml's `targets:` (textually, preserving comments and formatting) and materializes any
/// native host projects they need from the same template `day new app` scaffolds from.
pub fn add_target(
    project: &crate::meta::Project,
    requested: &[String],
    template: Option<&str>,
    persist_native_project: bool,
) -> Result<(), CliError> {
    // Requested targets: repeatable and comma-splittable, validated against the target table.
    let mut wanted: Vec<String> = Vec::new();
    for raw in requested {
        for t in raw.split(',') {
            let t = t.trim();
            if !t.is_empty() && !wanted.iter().any(|x| x == t) {
                wanted.push(t.to_string());
            }
        }
    }
    if wanted.is_empty() {
        return Err(CliError::usage(
            "no target given\n       usage: day project add-target <target>… (e.g. android-material)",
        ));
    }
    for t in &wanted {
        if targets::find(t).is_none() {
            return Err(CliError::usage(format!(
                "unknown target {t:?}\n       choose from: {}",
                targets::TARGETS
                    .iter()
                    .map(|t| t.name)
                    .collect::<Vec<_>>()
                    .join(", ")
            )));
        }
    }
    let existing = &project.manifest.app.targets;
    let new_targets: Vec<String> = wanted
        .iter()
        .filter(|t| !existing.contains(t))
        .cloned()
        .collect();
    // Already-declared targets still materialize below (never overwriting): that is how an
    // app adopts a host project the scaffold gained after it was created, e.g. running
    // `day project add-target macos-appkit` on an app that predates platform/macos/.
    for already in wanted.iter().filter(|t| existing.contains(t)) {
        eprintln!("day: {already} is already in Day.toml — materializing any missing files");
    }

    // The same context `day new app` renders with, rebuilt from the app's own Day.toml.
    let app = &project.manifest.app;
    let mut repl = Repl::new(&app.name, Some(app.id.as_str()));
    // The checkout's directory name is the repository this app lives in, the same
    // spelling `day new app` recorded when it scaffolded the tree.
    if let Some(dir) = project.root.file_name().and_then(|d| d.to_str()) {
        repl.repo = dir.to_string();
    }
    let title = app
        .title
        .clone()
        .unwrap_or_else(|| default_title(&app.name));
    // `add-target` only materializes host projects into an app that already declares its own day
    // dependency, so there is no version to pick here; the plain remote form is never written.
    let deps = Deps::resolve(None, false, false, None).unwrap_or(Deps::Git(None));
    let all_targets: Vec<String> = existing.iter().chain(new_targets.iter()).cloned().collect();
    let ctx = template_context(&repl, title, &deps, &all_targets);

    let mut files = load_template(template).map_err(CliError::failure)?;
    // A lean custom template (such as Appfair) can omit generated native projects entirely.
    // Opting into persistence still materializes those projects from Day's built-in defaults.
    let mut builtin_projects = std::collections::HashSet::new();
    if persist_native_project {
        for file in crate::template::builtin_app() {
            if (crate::native_host::is_scaffold_file(&file.path)
                || crate::xcode::is_scaffold_file(&file.path))
                && !files.iter().any(|f| f.path == file.path)
            {
                builtin_projects.insert(file.path.clone());
                files.push(file);
            }
        }
    }
    let mut files = crate::template::platform_files_for_targets(files, &wanted);
    files.retain(|f| {
        if crate::native_host::is_scaffold_file(&f.path) || crate::xcode::is_cli_shim(&f.path) {
            return persist_native_project;
        }
        !crate::xcode::is_project_file(&f.path)
            || (persist_native_project
                && !project
                    .root
                    .join(f.path.split("/DayApp.xcodeproj/").next().unwrap())
                    .join("DayApp.xcodeproj")
                    .exists())
    });
    let rendered = crate::template::render(&files, &ctx).map_err(CliError::failure)?;

    // Write the host-project files, never overwriting anything already in the project.
    let mut written = 0usize;
    let mut skipped = 0usize;
    for (path, content) in &rendered {
        let full = project.root.join(path);
        if full.exists() {
            skipped += 1;
            continue;
        }
        if let Some(parent) = full.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let initialized;
        let content = if (template.is_none() || builtin_projects.contains(path))
            && crate::xcode::is_project_file(path)
            && path.ends_with("project.xcproj")
        {
            let platform = path.split('/').nth(1).unwrap();
            initialized = crate::xcode::initialize_persistent(project, platform, content)
                .map_err(CliError::failure)?;
            &initialized
        } else {
            content
        };
        std::fs::write(&full, content)
            .map_err(|e| CliError::failure(format!("writing {}: {e}", full.display())))?;
        written += 1;
    }

    // Day.toml: append to `[app] targets` via toml_edit, so comments and formatting survive.
    // Nothing to append when every requested target was already declared (a pure
    // materialization run).
    if !new_targets.is_empty() {
        let day_toml = project.root.join("Day.toml");
        let text = std::fs::read_to_string(&day_toml)
            .map_err(|e| CliError::failure(format!("reading {}: {e}", day_toml.display())))?;
        let refs: Vec<&str> = new_targets.iter().map(String::as_str).collect();
        let updated = add_targets_to_day_toml(&text, &refs).map_err(CliError::failure)?;
        std::fs::write(&day_toml, updated)
            .map_err(|e| CliError::failure(format!("writing {}: {e}", day_toml.display())))?;
    }

    let files_note = if skipped > 0 {
        format!("{written} file(s) added, {skipped} already present")
    } else {
        format!("{written} file(s) added")
    };
    if new_targets.is_empty() {
        ops::status(
            "Added",
            &format!("{} host-project files ({files_note})", wanted.join(", ")),
        );
    } else {
        ops::status(
            "Added",
            &format!("{} → Day.toml ({files_note})", new_targets.join(", ")),
        );
    }
    let first = &wanted[0];
    // `day doctor` groups by its own toolkit ids, which differ from the backend feature names
    // for the two mobile toolkits.
    let toolkit = crate::doctor::group_id(targets::find(first).map_or_default(|t| t.toolkit));
    eprintln!("\n  next:\n    day doctor --toolkit {toolkit}\n    day launch -t {first}\n");
    Ok(())
}

/// Append targets to Day.toml's `[app] targets` array via `toml_edit`, the format- and
/// comment-preserving TOML layer cargo itself uses, so the rest of the file (and the array's
/// style) comes back byte-identical. Creates the array (or the [app] table) if absent.
fn add_targets_to_day_toml(text: &str, new_targets: &[&str]) -> Result<String, String> {
    let mut doc: toml_edit::DocumentMut = text.parse().map_err(|e| format!("Day.toml: {e}"))?;
    let app = doc
        .entry("app")
        .or_insert(toml_edit::Item::Table(toml_edit::Table::new()));
    let app = app.as_table_mut().ok_or("Day.toml: [app] is not a table")?;
    let targets = app
        .entry("targets")
        .or_insert(toml_edit::value(toml_edit::Array::new()));
    let arr = targets
        .as_array_mut()
        .ok_or("Day.toml: app.targets is not an array")?;
    for t in new_targets {
        arr.push(*t);
    }
    Ok(doc.to_string())
}

/// `hello-world` ⇒ `Hello World`: the default display title from a crate-style name.
fn default_title(name: &str) -> String {
    name.split(['-', '_'])
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut cs = w.chars();
            match cs.next() {
                Some(f) => f.to_uppercase().to_string() + cs.as_str(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn write_all_bytes(dir: &Path, files: &[(String, Vec<u8>)], name: &str) -> Result<(), CliError> {
    for (path, content) in files {
        let full = dir.join(path);
        if let Some(parent) = full.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        std::fs::write(&full, content)
            .map_err(|e| CliError::failure(format!("writing {}: {e}", full.display())))?;
    }
    ops::status("Created", &format!("{name}/ ({} files)", files.len()));
    Ok(())
}

fn write_all(dir: &Path, files: &[(String, String)], name: &str) -> Result<(), CliError> {
    for (path, content) in files {
        let full = dir.join(path);
        if let Some(parent) = full.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        std::fs::write(&full, content)
            .map_err(|e| CliError::failure(format!("writing {}: {e}", full.display())))?;
    }
    ops::status("Created", &format!("{name}/ ({} files)", files.len()));
    Ok(())
}

/// The lint table every scaffolded piece and part manifest carries: Clippy's `pedantic` group with
/// the framework workspace's named exceptions. The app template's `Cargo.toml.hbs` spells the
/// same table, so a new project of any kind starts under the policy the framework itself meets.
const SCAFFOLD_LINTS: &str = r#"# Lint policy: Clippy's `pedantic` group. The project's CI treats every warning as an error
# (`cargo clippy --all-targets -- -D warnings`), so a finding blocks the change that
# introduced it. Fix findings in the code; for a site where the lint is wrong, use
# `#[expect(clippy::<lint>, reason = "…")]`.
[lints.clippy]
pedantic = { level = "warn", priority = -1 }
# Every `unsafe` block states why it is sound in a `// SAFETY:` comment.
undocumented_unsafe_blocks = "warn"
# UI code converts between float layout units and integer indices and pixel counts, and `as`
# is the only operator for float-to-integer.
cast_possible_truncation = "allow"
cast_possible_wrap = "allow"
cast_precision_loss = "allow"
cast_sign_loss = "allow"
# Function length and short or similar names are style limits a UI tree does not fit.
many_single_char_names = "allow"
similar_names = "allow"
too_many_lines = "allow"
# Option structs mirror native toolkit flags, which are booleans.
fn_params_excessive_bools = "allow"
struct_excessive_bools = "allow"
# `use day::prelude::*` is how Day code imports the piece vocabulary.
wildcard_imports = "allow"
# Asks for `#[must_use]` on nearly every function that returns a value.
must_use_candidate = "allow"
"#;

// ---------------------------------------------------------------------------
// Composite piece: pure composition, no features, works on every backend.
// ---------------------------------------------------------------------------

fn composite_piece_files(r: &Repl, deps: &Deps) -> Vec<(String, String)> {
    let cargo = format!(
        r#"[package]
name = "{name}"
version = "0.1.0"
edition = "2024"

# A composite Day piece: a reusable widget built purely from Day's core primitives, with no native
# or per-backend code and no cargo features, so it works on every toolkit. Depend on it with a
# plain `{{ workspace = true }}` (or git) line and call the builder from `use day::prelude::*` code.

[dependencies]
{day_pieces}
{day_core}
{day_reactive}

{lints}
[workspace]
"#,
        name = r.crate_name,
        lints = SCAFFOLD_LINTS,
        day_pieces = deps.dep("day-pieces", ""),
        day_core = deps.dep("day-core", ""),
        day_reactive = deps.dep("day-reactive", ""),
    );

    vec![
        ("Cargo.toml".into(), cargo),
        (".gitignore".into(), GITIGNORE.into()),
        ("README.md".into(), r.expand(COMPOSITE_README)),
        ("src/lib.rs".into(), r.expand(COMPOSITE_LIB)),
    ]
}

// ---------------------------------------------------------------------------
// Native piece: a distinct native control per toolkit, two-way bound to a Signal<String>.
// ---------------------------------------------------------------------------

fn native_piece_files(
    r: &Repl,
    deps: &Deps,
    toolkits: &[String],
    java_in_src: bool,
) -> Vec<(String, String)> {
    let has = |t: &str| toolkits.iter().any(|x| x == t);
    // Where the Android factory lives: a source tree under platform/, or one file beside the Rust
    // arms (`--java-in-src`), which `day build` links into the Gradle build by its package. The
    // first is the `java` entry the metadata declares, the second the file written.
    let (java_entry, java_file) = if java_in_src {
        // javac requires a public class to live in a file of the same name.
        let file = format!("src/Day{}.java", r.pascal);
        (file.clone(), file)
    } else {
        (
            "platform/android/java".to_string(),
            format!("platform/android/java/{}/Day{}.java", r.pkg_slash, r.pascal),
        )
    };
    let needs_build_rs = has("qt") || has("xaml");

    // [features]
    let mut features = String::new();
    for t in toolkits {
        let entry = match t.as_str() {
            "appkit" => {
                "appkit = [\"dep:day-toolkit-appkit\", \"dep:objc2\", \"dep:objc2-app-kit\", \"dep:objc2-foundation\"]"
            }
            "gtk" => "gtk = [\"dep:day-toolkit-gtk\", \"dep:gtk4\"]",
            "qt" => "qt = [\"dep:day-toolkit-qt\"]",
            "uikit" => {
                "uikit = [\"dep:day-toolkit-uikit\", \"dep:objc2\", \"dep:objc2-ui-kit\", \"dep:objc2-foundation\", \"dep:objc2-core-foundation\"]"
            }
            "material" => "material = [\"dep:day-toolkit-material\", \"dep:day-platform-android\"]",
            "xaml" => "xaml = [\"dep:day-toolkit-winui\", \"dep:day-toolkit-xaml-sys\"]",
            // Enable WinUI in both the Rust toolkit and its C++ shim.
            "winui" => {
                "winui = [\"xaml\", \"day-toolkit-winui/winui\", \"day-toolkit-xaml-sys/winui\"]"
            }
            _ => continue,
        };
        features.push_str(entry);
        features.push('\n');
    }
    // A no-renderer mock feature so an app can enable `<pkg>/mock` uniformly (the kind then falls back
    // to day's placeholder leaf under the mock backend).
    features.push_str("mock = []\n");

    // [package.metadata.day.piece].backends
    let mut backends: Vec<String> = toolkits.iter().map(|t| format!("\"{t}\"")).collect();
    backends.push("\"mock\"".into());

    // day-crate deps (optional, gated by the features above).
    let mut day_deps = String::new();
    let mut push_dep = |s: String| {
        day_deps.push_str(&s);
        day_deps.push('\n');
    };
    if has("appkit") {
        push_dep(deps.dep("day-toolkit-appkit", ", optional = true"));
    }
    if has("gtk") {
        push_dep(deps.dep("day-toolkit-gtk", ", optional = true"));
    }
    if has("qt") {
        push_dep(deps.dep("day-toolkit-qt", ", optional = true"));
    }
    if has("uikit") {
        push_dep(deps.dep("day-toolkit-uikit", ", optional = true"));
    }
    if has("material") {
        push_dep(deps.dep("day-toolkit-material", ", optional = true"));
        push_dep(deps.dep("day-platform-android", ", optional = true"));
    }
    if has("xaml") {
        push_dep(deps.dep("day-toolkit-winui", ", optional = true"));
        push_dep(deps.dep("day-toolkit-xaml-sys", ", optional = true"));
    }

    // crates.io deps for the native bindings (only for chosen toolkits).
    let mut ext_deps = String::new();
    if has("gtk") {
        ext_deps.push_str("gtk4 = { version = \"0.11\", optional = true }\n");
    }
    if has("appkit") || has("uikit") {
        ext_deps.push_str("objc2 = { version = \"0.6\", optional = true }\n");
        ext_deps.push_str("objc2-foundation = { version = \"0.3\", optional = true, features = [\"NSString\", \"NSNotification\"] }\n");
    }
    if has("appkit") {
        ext_deps.push_str("objc2-app-kit = { version = \"0.3\", optional = true, features = [\"NSControl\", \"NSTextField\", \"NSView\", \"NSResponder\"] }\n");
    }
    if has("uikit") {
        ext_deps.push_str("objc2-ui-kit = { version = \"0.3\", optional = true, features = [\"UITextField\", \"UIControl\", \"UIView\", \"UIResponder\"] }\n");
        ext_deps.push_str("objc2-core-foundation = { version = \"0.3\", optional = true, features = [\"CFCGTypes\"] }\n");
    }

    // Android / iOS backend-contribution metadata.
    let mut meta = String::new();
    if has("material") {
        let _ = writeln!(
            meta,
            "\n# Standalone-piece Android contribution: `day build` reads this from `cargo metadata`\n\
             # and folds the piece's own Java into the app's Gradle build, without touching day-toolkit-material.\n\
             # `java` takes source dirs or single files; a file is linked in by its `package` line.\n\
             [package.metadata.day.android]\n\
             java = [\"{java_entry}\"]\n\
             # res = [\"platform/android/res\"]\n\
             # gradle-dependencies = [\"group:artifact:version\"]\n\
             # permissions = [\"android.permission.INTERNET\"]",
        );
    }
    if has("uikit") {
        meta.push_str(
            "\n# Standalone-piece iOS contribution: system frameworks to link, and any SwiftPM packages\n\
             # or Swift shim dirs. A plain UITextField needs none; it is left empty as a template.\n\
             [package.metadata.day.ios]\n\
             frameworks = []\n\
             # swift = [\"platform/ios/swift\"]\n\
             # platform = \"16.0\"   # raise the deployment floor when your Swift needs newer APIs\n",
        );
    }
    if has("appkit") {
        meta.push_str(
            "\n# Standalone-piece macOS contribution: Swift sources/packages `day build` compiles into\n\
             # a statically linked SwiftPM package (docs/swiftui.md). A plain AppKit piece needs none.\n\
             # [package.metadata.day.macos]\n\
             # swift = [\"platform/apple/swift\"]\n\
             # platform = \"13.0\"\n",
        );
    }

    let build_line = if needs_build_rs {
        "build = \"build.rs\"\n"
    } else {
        ""
    };
    let build_deps = if needs_build_rs {
        // day-toolchain: shared SDK discovery (cppwinrt headers etc.) with env overrides
        // (docs/environment.md), from the same remote/local source as the other day deps.
        format!(
            "\n[build-dependencies]\ncc = \"1\"\n{}\n",
            deps.dep("day-toolchain", "")
        )
    } else {
        String::new()
    };

    let cargo = format!(
        r#"[package]
name = "{name}"
version = "0.1.0"
edition = "2024"
{build_line}
# A native Day piece: a two-way text input realized as a distinct native control per toolkit,
# registered link-time into each backend's renderer slice without touching any core day crate.
# Depend on it with a plain `{{ workspace = true }}` (or git) line; `day` unions `<pkg>/<backend>`
# into the app build, so an app never re-lists these per-backend features.

[features]
{features}
# Backends this piece carries a native-renderer [features] entry for.
[package.metadata.day.piece]
backends = [{backends}]

[dependencies]
{day_spec}
{day_core}
{day_pieces}
{day_reactive}
linkme = "0.3"
{day_deps}{ext_deps}{build_deps}{meta}
{lints}"#,
        name = r.crate_name,
        lints = SCAFFOLD_LINTS,
        features = features.trim_end(),
        backends = backends.join(", "),
        day_spec = deps.dep("day-spec", ""),
        day_core = deps.dep("day-core", ""),
        day_pieces = deps.dep("day-pieces", ""),
        day_reactive = deps.dep("day-reactive", ""),
        day_deps = day_deps,
        ext_deps = ext_deps,
    );

    // src/lib.rs front-end: one glue_modules! call for the chosen toolkits instead of the
    // hand-written per-toolkit cfg blocks (docs/extending.md §2; "mock" has no glue module).
    // `winui` enables `xaml` and uses the same lib-xaml.rs renderer; with_xaml_family ensures
    // that module is present. It is a build variant, not a second glue module to register.
    let glue: Vec<String> = toolkits
        .iter()
        .filter(|t| !matches!(t.as_str(), "mock" | "winui"))
        .cloned()
        .collect();
    let mod_decls = if glue.is_empty() {
        String::new()
    } else {
        format!("day_pieces::glue_modules!({});", glue.join(", "))
    };
    let lib = r.expand(&NATIVE_LIB.replace("__MOD_DECLS__", &mod_decls));

    let mut files = vec![
        ("Cargo.toml".into(), cargo),
        (".gitignore".into(), GITIGNORE.into()),
        ("README.md".into(), r.expand(NATIVE_README)),
        ("src/lib.rs".into(), lib),
    ];

    if has("appkit") {
        files.push(("src/lib-appkit.rs".into(), r.expand(APPKIT_IMPL)));
    }
    if has("gtk") {
        files.push(("src/lib-gtk.rs".into(), r.expand(GTK_IMPL)));
    }
    if has("qt") {
        files.push(("src/lib-qt.rs".into(), r.expand(QT_IMPL)));
        files.push(("src/lib-qt-shim.cpp".into(), r.expand(QT_SHIM)));
    }
    if has("uikit") {
        files.push(("src/lib-uikit.rs".into(), r.expand(UIKIT_IMPL)));
    }
    if has("material") {
        files.push(("src/lib-android.rs".into(), r.expand(ANDROID_IMPL)));
        files.push((java_file, r.expand(ANDROID_JAVA)));
    }
    if has("xaml") {
        files.push(("src/lib-xaml.rs".into(), r.expand(XAML_IMPL)));
        files.push(("src/lib-xaml-shim.cpp".into(), r.expand(XAML_SHIM)));
    }
    if needs_build_rs {
        files.push(("build.rs".into(), r.expand(BUILD_RS)));
    }

    files
}

// ---------------------------------------------------------------------------
// Part: a headless cross-platform capability.
// ---------------------------------------------------------------------------

fn part_files(
    r: &Repl,
    deps: &Deps,
    platforms: &[String],
    java_in_src: bool,
) -> Vec<(String, String)> {
    let has = |p: &str| platforms.iter().any(|x| x == p);
    // Where the Android shim lives: one file beside the Rust, named after its public class as javac
    // requires, or a source tree under platform/. The first is the `java` entry the metadata
    // declares, the second the file written.
    let (java_entry, java_file) = if java_in_src {
        let file = format!("src/Day{}.java", r.pascal);
        (file.clone(), file)
    } else {
        (
            "platform/android/java".to_string(),
            format!("platform/android/java/{}/Day{}.java", r.pkg_slash, r.pascal),
        )
    };

    // Per-platform cfg/path module declarations for src/lib.rs.
    let mut cfg_mods = String::new();
    let mut push_mod = |cfg: &str, file: &str| {
        let _ = writeln!(cfg_mods, "#[cfg({cfg})]\n#[path = \"{file}\"]\nmod imp;\n");
    };
    if has("macos") {
        push_mod("target_os = \"macos\"", "macos.rs");
    }
    if has("ios") {
        push_mod("target_os = \"ios\"", "ios.rs");
    }
    if has("windows") {
        push_mod("target_os = \"windows\"", "windows.rs");
    }
    if has("linux") {
        push_mod(
            "all(target_os = \"linux\", not(target_env = \"ohos\"))",
            "linux.rs",
        );
    }
    if has("android") {
        push_mod("target_os = \"android\"", "android.rs");
    }

    // The mandatory catch-all fallback: every target not covered above returns None.
    let os_terms: Vec<String> = platforms
        .iter()
        .map(|p| format!("target_os = \"{p}\""))
        .collect();

    // Target-gated deps: only Android rides on the day runtime (its Java shim needs day-platform-android).
    let mut dep_sections = String::new();
    if has("android") {
        let _ = writeln!(
            dep_sections,
            "\n# Android reads through a Java shim + day-platform-android's cached JVM/Context, the one platform\n\
             # where a headless part rides on the day runtime (like the pieces' Android backends).\n\
             [target.'cfg(target_os = \"android\")'.dependencies]\n{}",
            deps.dep("day-platform-android", ""),
        );
    }

    // Backend-contribution metadata.
    let mut meta = String::new();
    if has("android") {
        let _ = writeln!(
            meta,
            "\n# `day build` stages this Java into the app's Gradle build (and merges any permissions),\n\
             # without touching day-toolkit-material. This headless part registers no renderer. `java` takes\n\
             # source dirs or single files; a file is linked in by its `package` line.\n\
             [package.metadata.day.android]\n\
             java = [\"{java_entry}\"]\n\
             # permissions = [\"android.permission.INTERNET\"]",
        );
    }
    if has("ios") || has("macos") {
        meta.push_str(
            "\n# System frameworks the app must link on iOS (Rust `#[link]` is honored only when cargo\n\
             # drives the final link; on iOS xcodebuild links the staticlib and ignores it). Empty template.\n\
             [package.metadata.day.ios]\n\
             frameworks = []\n",
        );
    }

    let cargo = format!(
        r#"[package]
name = "{name}"
version = "0.1.0"
edition = "2024"

# A headless Day part: a cross-platform capability with no UI. Any Rust code can depend on it and
# call `{ident}::status()`. Platform selection is by `#[cfg(target_os)]` (it depends on the OS, not
# a widget toolkit), so there are no backend features; it just works per target.

[dependencies]
# Most platforms need no crates for a native reading (plain std / C FFI). Add per-platform deps as you
# implement each, e.g.:
#   [target.'cfg(target_os = "macos")'.dependencies]
#   core-foundation = "0.10"
{dep_sections}{meta}
{lints}
[workspace]
"#,
        name = r.crate_name,
        lints = SCAFFOLD_LINTS,
        ident = r.crate_ident,
        dep_sections = dep_sections,
        meta = meta,
    );

    let lib = r.expand(
        &PART_LIB
            .replace("__CFG_MODS__", cfg_mods.trim_end())
            .replace("__NOT_ANY__", &os_terms.join(",\n    ")),
    );

    let mut files = vec![
        ("Cargo.toml".into(), cargo),
        (".gitignore".into(), GITIGNORE.into()),
        ("README.md".into(), r.expand(PART_README)),
        ("src/lib.rs".into(), lib),
        (format!("examples/{}.rs", r.snake), r.expand(PART_EXAMPLE)),
    ];
    if has("macos") {
        files.push(("src/macos.rs".into(), r.expand(&part_stub("macOS"))));
    }
    if has("ios") {
        files.push(("src/ios.rs".into(), r.expand(&part_stub("iOS"))));
    }
    if has("windows") {
        files.push(("src/windows.rs".into(), r.expand(&part_stub("Windows"))));
    }
    if has("linux") {
        files.push(("src/linux.rs".into(), r.expand(&part_stub("Linux"))));
    }
    if has("android") {
        files.push(("src/android.rs".into(), r.expand(PART_ANDROID)));
        files.push((java_file, r.expand(PART_ANDROID_JAVA)));
    }
    files
}

/// A per-OS stub returning a sample value (replace the body with the real native reading).
fn part_stub(os: &str) -> String {
    format!(
        "// {os}: TODO: read your capability via the platform's native API. This stub returns a sample.\n\n\
         #[allow(\n    clippy::unnecessary_wraps,\n    reason = \"other platforms can have no reading\"\n)]\n\
         pub fn status() -> Option<super::Sample> {{\n    \
         Some(super::Sample {{ value: 42 }})\n}}\n"
    )
}

// ===========================================================================
// Templates. `__PASCAL__` / `__SNAKE__` / `__KIND__` / `__CRATE__` / `__CRATE_IDENT__` /
// `__CLASSPATH__` / `__PKG_DOTS__` / `__PKG_SLASH__` are substituted by `Repl::expand`.
// ===========================================================================

const GITIGNORE: &str = "/target\n/build\n/.cargo/config.toml\nCargo.lock\n";

const COMPOSITE_NEXT: &str = "\n  next:\n    cd __CRATE__\n    cargo build            # builds against day on crates.io (--git / --local override the source)\n    # then, from an app:  __CRATE_IDENT__::__SNAKE__(\"Hello\")\n";
const NATIVE_NEXT: &str = "\n  next:\n    cd __CRATE__\n    cargo build --features <toolkit>   # e.g. appkit / gtk / qt\n    # wire it into an app: add __CRATE__ as a dependency and call __CRATE_IDENT__::__SNAKE__(signal)\n";
const PART_NEXT: &str = "\n  next:\n    cd __CRATE__\n    cargo build            # host platform\n    cargo run --example __SNAKE__\n";

// --- Composite piece --------------------------------------------------------

const COMPOSITE_LIB: &str = r#"//! __CRATE__: a composite Day piece (built purely from Day's core primitives).
//!
//! There is no per-backend/native code and no cargo features here: this widget works on every backend
//! with no extra work. Drop the crate in as a plain dependency and call [`__SNAKE__`] from
//! `use day::prelude::*` code. This sample is a rounded "chip" badge; replace it with your own
//! composition.

use day_pieces::prelude::*;

/// The chip's fill: the platform's accent color, which follows the appearance. Swap in your own
/// `Ink::adaptive(light, dark)` for a brand color.
const CHIP_BG: Ink = Ink::system(SystemColor::Accent);

/// A small rounded, padded, colored label, the "hello world" of composite pieces. Pure composition
/// over [`label`] + the [`Decorate`] modifiers, so it renders natively on every backend.
///
/// ```ignore
/// use day::prelude::*;
/// column((
///     label("Downloads"),
///     __SNAKE__("3 new"),
/// ))
/// ```
pub fn __SNAKE__(text: impl Into<String>) -> impl Piece {
    label(text.into())
        .font(Font::Caption)
        .color(Color::WHITE)
        .padding(Insets::symmetric(10.0, 4.0))
        .background(CHIP_BG)
        .corner_radius(Corner::CAPSULE)
}
"#;

const COMPOSITE_README: &str = r#"# __CRATE__

A **composite** Day piece — a reusable widget built purely from Day's core primitives. There is no
per-backend or native code and no cargo features, so it works on every backend (AppKit, GTK, Qt,
UIKit, Android, XAML) for free.

## Use

Add it as a dependency (versioned, from crates.io by default) and call the builder from your app:

```rust
use day::prelude::*;
use __CRATE_IDENT__::__SNAKE__;

fn view() -> impl Piece {
    column((
        label("Downloads"),
        __SNAKE__("3 new"),
    ))
}
```

## Build

```sh
cargo build                 # compiles the library against day on crates.io
```

The crate has no binary of its own; it is checked by compiling and by an app that uses it. Scaffold
against the day git remote with `--git`, or against a local day checkout with `DAY_LOCAL` set /
`day new piece … --local <path>`.

## Next steps

- Rename `__SNAKE__` and give it real parameters / builder methods.
- Compose from `row` / `column` / `canvas` / `label` and the `Decorate` modifiers.
- Bind reactive attributes to a `Signal<_>` for live updates.
"#;

// --- Native piece -----------------------------------------------------------

const NATIVE_LIB: &str = r#"//! __CRATE__, a native Day piece: a two-way text input realized as a distinct native control per
//! toolkit (`NSTextField` / `GtkEntry` / a `QLineEdit` shim / `UITextField` / an Android `EditText` / a XAML
//! `TextBox`), registered link-time into each backend's renderer slice without touching day.
//!
//! It is bound **two-way** to a `Signal<String>`: a native edit dispatches `Event::TextChanged`
//! back to Rust which `set`s the signal, and an external signal change patches the control via
//! [`__PASCAL__Patch::SetText`]. A per-build echo guard remembers the last value that arrived from
//! the native control so its own change is not written straight back (a feedback loop).
//!
//! ```ignore
//! let text = Signal::new(String::new());
//! __SNAKE__(text).placeholder("Type here…")
//! ```

use day_core::{BuildCx, Flex, Piece, RNode, with_tree};
use day_pieces::{IntoText, TextSource};
use day_reactive::{Signal, bind_seeded};
use day_spec::Event;
use std::cell::RefCell;
use std::rc::Rc;

/// The unique piece kind key (every backend renderer registers under the same `kind:`).
pub const KIND: &str = "__KIND__";

/// Full props (build-time realize). Only `text` changes after build (via [`__PASCAL__Patch`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct __PASCAL__Props {
    pub text: String,
    pub placeholder: String,
}

/// The single imperative update: replace the control's text (programmatic sync from the signal).
#[derive(Clone, Debug, PartialEq)]
pub enum __PASCAL__Patch {
    SetText(String),
}

/// A native text input bound two-way to `value`. Configure a prompt with [`__PASCAL__::placeholder`].
pub struct __PASCAL__ {
    value: Signal<String>,
    placeholder: Option<TextSource>,
}

/// `__SNAKE__(value)`: a native text input whose text mirrors `value` in both directions.
#[must_use]
pub fn __SNAKE__(value: Signal<String>) -> __PASCAL__ {
    __PASCAL__ {
        value,
        placeholder: None,
    }
}

impl __PASCAL__ {
    /// The empty-state prompt (evaluated once for the initial value; not reactive after build).
    #[must_use]
    pub fn placeholder<M>(mut self, t: impl IntoText<M>) -> Self {
        self.placeholder = Some(t.into_text());
        self
    }
}

impl Piece for __PASCAL__ {
    fn build(self, cx: &mut BuildCx) -> RNode {
        let __PASCAL__ { value, placeholder } = self;
        let initial = value.get_untracked();
        let ph = placeholder.map_or_default(|p| p.initial());
        let node = cx.leaf(
            KIND,
            &__PASCAL__Props {
                text: initial.clone(),
                placeholder: ph,
            },
            // A text input fills the available width and keeps its natural (single-line) height.
            Flex {
                grow_w: true,
                ..Default::default()
            },
        );
        // Controlled input with origin tracking: the echo guard remembers the last value that arrived
        // from the native widget so bind_seeded does not patch that same value straight back.
        let guard: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
        let g = guard.clone();
        bind_seeded(
            initial,
            move || value.get(),
            move |t: &String| {
                let from_native = g.borrow_mut().take().as_deref() == Some(t.as_str());
                if !from_native {
                    with_tree(|tr| {
                        let patch = Box::new(__PASCAL__Patch::SetText(t.clone()));
                        tr.patch(node, patch, false);
                    });
                }
            },
        );
        cx.on(node, move |ev| {
            if let Event::TextChanged(t) = ev {
                *guard.borrow_mut() = Some(t.clone());
                value.set(t.clone());
            }
        });
        node
    }
}

// ---------------------------------------------------------------------------
// Per-toolkit native renderers: one file per backend, each registering a `Renderer` link-time into
// its backend's `RENDERERS` slice. `#[cfg]` gates each to its feature + target; `#[path]` keeps the
// files grouped next to lib.rs.
// ---------------------------------------------------------------------------

__MOD_DECLS__
"#;

const APPKIT_IMPL: &str = r#"// AppKit: an editable NSTextField. A per-node delegate implements controlTextDidChange:
// and dispatches Event::TextChanged; programmatic setStringValue does not fire the delegate (no
// echo guard needed on this backend; update only writes when the value differs).

use super::*;
use std::cell::RefCell;
use std::collections::HashMap;

use day_toolkit_appkit::AppKit;
use day_spec::{NodeId, Proposal, Size};
use objc2::rc::Retained;
use objc2::runtime::{NSObjectProtocol, ProtocolObject};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{NSControlTextEditingDelegate, NSTextField, NSTextFieldDelegate, NSView};
use objc2_foundation::{NSNotification, NSObject, NSString};

struct FieldIvars {
    node: NodeId,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "Day__PASCAL__Target"]
    #[ivars = FieldIvars]
    struct FieldTarget;

    unsafe impl NSObjectProtocol for FieldTarget {}
    unsafe impl NSTextFieldDelegate for FieldTarget {}

    unsafe impl NSControlTextEditingDelegate for FieldTarget {
        #[unsafe(method(controlTextDidChange:))]
        fn control_text_did_change(&self, notification: &NSNotification) {
            let node = self.ivars().node;
            if let Some(obj) = notification.object()
                && let Ok(tf) = obj.downcast::<NSTextField>()
            {
                day_toolkit_appkit::emit(node, Event::TextChanged(tf.stringValue().to_string()));
            }
        }
    }
);

impl FieldTarget {
    fn new(mtm: MainThreadMarker, node: NodeId) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(FieldIvars { node });
        // SAFETY: `init` is NSObject's initializer, sent once to a new instance whose ivars are set.
        unsafe { msg_send![super(this), init] }
    }
}

thread_local! {
    // Keep each field's delegate alive for the view's lifetime (the control holds it weakly).
    static TARGETS: RefCell<HashMap<usize, Retained<FieldTarget>>> = RefCell::new(HashMap::new());
}

fn make(backend: &mut AppKit, p: &__PASCAL__Props, id: NodeId) -> Retained<NSView> {
    let mtm = backend.mtm();
    let field = NSTextField::new(mtm);
    if !p.placeholder.is_empty() {
        field.setPlaceholderString(Some(&NSString::from_str(&p.placeholder)));
    }
    field.setStringValue(&NSString::from_str(&p.text));
    let target = FieldTarget::new(mtm, id);
    // SAFETY: the field holds its delegate weakly; `TARGETS` keeps `target` alive with the view.
    unsafe { field.setDelegate(Some(ProtocolObject::from_ref(&*target))) };
    let ns: Retained<NSView> = Retained::from(<NSTextField as AsRef<NSView>>::as_ref(&field));
    TARGETS.with(|m| {
        m.borrow_mut()
            .insert(std::ptr::from_ref::<NSView>(ns.as_ref()) as usize, target)
    });
    ns
}

fn update(_backend: &mut AppKit, h: &Retained<NSView>, patch: &__PASCAL__Patch) {
    let __PASCAL__Patch::SetText(t) = patch;
    if let Some(field) = h.downcast_ref::<NSTextField>()
        && field.stringValue().to_string() != *t
    {
        field.setStringValue(&NSString::from_str(t));
    }
}

fn measure(_backend: &mut AppKit, h: &Retained<NSView>, p: Proposal) -> Size {
    // Grow to the proposed width; natural single-line height.
    let fit = h.fittingSize();
    let w = p.width.unwrap_or(fit.width).max(120.0);
    Size::new(w, fit.height.ceil().max(22.0))
}

day_spec::renderer!(day_toolkit_appkit::RENDERERS, AppKit,
    kind: KIND, props: __PASCAL__Props, patch: __PASCAL__Patch,
    make: make, update: update, measure: measure);
"#;

const GTK_IMPL: &str = r#"// GTK: a GtkEntry. Its "changed" signal fires on user input and on programmatic set_text, so a
// per-node `suppress` cell guards the programmatic sync in `update` from echoing back.

use super::*;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use day_toolkit_gtk::Gtk;
use day_spec::{NodeId, Proposal, Size};
use gtk4::prelude::*;

struct FieldState {
    entry: gtk4::Entry,
    suppress: Rc<Cell<bool>>,
}

thread_local! {
    static STATE: RefCell<HashMap<usize, FieldState>> = RefCell::new(HashMap::new());
}

fn key(w: &gtk4::Widget) -> usize {
    w.as_ptr() as usize
}

fn make(_backend: &mut Gtk, p: &__PASCAL__Props, id: NodeId) -> gtk4::Widget {
    let entry = gtk4::Entry::new();
    if !p.placeholder.is_empty() {
        entry.set_placeholder_text(Some(&p.placeholder));
    }
    if !p.text.is_empty() {
        entry.set_text(&p.text);
    }
    let suppress = Rc::new(Cell::new(false));
    let sup = suppress.clone();
    entry.connect_changed(move |e| {
        if sup.get() {
            return;
        }
        day_toolkit_gtk::emit(id, Event::TextChanged(e.text().to_string()));
    });
    let w: gtk4::Widget = entry.clone().upcast();
    STATE.with(|m| {
        m.borrow_mut()
            .insert(key(&w), FieldState { entry, suppress })
    });
    w
}

fn update(_backend: &mut Gtk, h: &gtk4::Widget, patch: &__PASCAL__Patch) {
    let __PASCAL__Patch::SetText(t) = patch;
    STATE.with(|m| {
        let m = m.borrow();
        let Some(st) = m.get(&key(h)) else {
            return;
        };
        if st.entry.text().as_str() != t {
            st.suppress.set(true);
            st.entry.set_text(t);
            st.suppress.set(false);
        }
    });
}

fn measure(_backend: &mut Gtk, h: &gtk4::Widget, p: Proposal) -> Size {
    let (_, nat_w, _, _) = h.measure(gtk4::Orientation::Horizontal, -1);
    let (_, nat_h, _, _) = h.measure(gtk4::Orientation::Vertical, -1);
    let w = p.width.unwrap_or(nat_w as f64).max(120.0);
    Size::new(w, (nat_h as f64).max(24.0))
}

day_spec::renderer!(day_toolkit_gtk::RENDERERS, Gtk,
    kind: KIND, props: __PASCAL__Props, patch: __PASCAL__Patch,
    make: make, update: update, measure: measure);
"#;

const QT_IMPL: &str = r#"// Qt: this crate's shim (src/lib-qt-shim.cpp), a QLineEdit behind a flat C ABI. textChanged
// dispatches Event::TextChanged; programmatic setText is wrapped in blockSignals so it never echoes.

use super::*;
use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_void};

use day_toolkit_qt::{Qt, QtHandle};
use day_spec::{NodeId, Proposal, Size};

unsafe extern "C" {
    fn day___SNAKE___new(
        placeholder: *const c_char,
        initial: *const c_char,
        id: u64,
        cb: extern "C" fn(u64, *const c_char),
    ) -> *mut c_void;
    fn day___SNAKE___set_text(w: *mut c_void, text: *const c_char);
    // From day-toolkit-qt-sys (already linked into the binary):
    fn day_qt_size_hint(w: *mut c_void, out_w: *mut f64, out_h: *mut f64);
}

extern "C" fn on_text(id: u64, text: *const c_char) {
    let s = if text.is_null() {
        String::new()
    } else {
        // SAFETY: the shim passes a non-null, NUL-terminated string that is valid for the call.
        unsafe { CStr::from_ptr(text) }
            .to_string_lossy()
            .into_owned()
    };
    day_toolkit_qt::emit(NodeId(id), Event::TextChanged(s));
}

fn cstr(s: &str) -> CString {
    CString::new(s).unwrap_or_default()
}

fn make(_backend: &mut Qt, p: &__PASCAL__Props, id: NodeId) -> QtHandle {
    // SAFETY: both C strings outlive the call and the shim copies them; `on_text` has the
    // callback signature the shim declares.
    QtHandle(unsafe {
        day___SNAKE___new(
            cstr(&p.placeholder).as_ptr(),
            cstr(&p.text).as_ptr(),
            id.0,
            on_text,
        )
    })
}

fn update(_backend: &mut Qt, h: &QtHandle, patch: &__PASCAL__Patch) {
    let __PASCAL__Patch::SetText(t) = patch;
    // SAFETY: `h.0` is the live widget `make` created; the shim copies the text during the call.
    unsafe { day___SNAKE___set_text(h.0, cstr(t).as_ptr()) };
}

fn measure(_backend: &mut Qt, h: &QtHandle, p: Proposal) -> Size {
    let mut w = 0.0;
    let mut hh = 0.0;
    // SAFETY: `h.0` is a live widget; the shim writes both out-parameters before it returns.
    unsafe { day_qt_size_hint(h.0, &raw mut w, &raw mut hh) };
    let width = p.width.unwrap_or(w).max(120.0);
    Size::new(width, hh.max(24.0))
}

day_spec::renderer!(day_toolkit_qt::RENDERERS, Qt,
    kind: KIND, props: __PASCAL__Props, patch: __PASCAL__Patch,
    make: make, update: update, measure: measure);
"#;

const QT_SHIM: &str = r#"// This piece's Qt shim behind a flat C ABI: a QLineEdit. textChanged reports edits back to Rust as
// a UTF-8 C string (valid only during the callback; Rust copies it); programmatic setText is wrapped in
// blockSignals so it never echoes back as a change. Qt libs are already linked by day-toolkit-qt-sys.

#include <QLineEdit>
#include <QString>

#include <cstdint>

class Day__PASCAL__ : public QLineEdit {
public:
    void setTextGuarded(const QString &t) {
        if (text() != t) {
            blockSignals(true); // programmatic ⇒ no textChanged echo
            setText(t);
            blockSignals(false);
        }
    }
};

extern "C" {

void *day___SNAKE___new(const char *placeholder, const char *initial, uint64_t id,
                        void (*cb)(uint64_t, const char *)) {
    Day__PASCAL__ *w = new Day__PASCAL__();
    w->setPlaceholderText(QString::fromUtf8(placeholder));
    if (initial && *initial)
        w->setText(QString::fromUtf8(initial));
    QObject::connect(w, &QLineEdit::textChanged, [id, cb](const QString &t) {
        QByteArray b = t.toUtf8();
        cb(id, b.constData());
    });
    return w;
}

void day___SNAKE___set_text(void *w, const char *text) {
    static_cast<Day__PASCAL__ *>(w)->setTextGuarded(QString::fromUtf8(text));
}

} // extern "C"
"#;

const UIKIT_IMPL: &str = r#"// UIKit: a UITextField. A per-node target fires on UIControlEvents::EditingChanged and
// dispatches Event::TextChanged; programmatic setText does not fire EditingChanged (no echo guard
// needed here).

use super::*;
use std::cell::RefCell;
use std::collections::HashMap;

use day_spec::{NodeId, Proposal, Size};
use day_toolkit_uikit::Uikit;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObjectProtocol};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_core_foundation::CGSize;
use objc2_foundation::NSString;
use objc2_ui_kit::{UIControlEvents, UITextField, UIView};

struct FieldIvars {
    node: NodeId,
}

define_class!(
    #[unsafe(super(objc2_foundation::NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "DayUIKit__PASCAL__Target"]
    #[ivars = FieldIvars]
    struct FieldTarget;

    unsafe impl NSObjectProtocol for FieldTarget {}

    impl FieldTarget {
        #[unsafe(method(fire:))]
        fn fire(&self, sender: &AnyObject) {
            if let Some(tf) = sender.downcast_ref::<UITextField>() {
                let s = tf.text().map_or_default(|s| s.to_string());
                day_toolkit_uikit::emit(self.ivars().node, Event::TextChanged(s));
            }
        }
    }
);

impl FieldTarget {
    fn new(mtm: MainThreadMarker, node: NodeId) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(FieldIvars { node });
        // SAFETY: `init` is NSObject's initializer, sent once to a new instance whose ivars are set.
        unsafe { msg_send![super(this), init] }
    }
}

thread_local! {
    static TARGETS: RefCell<HashMap<usize, Retained<FieldTarget>>> = RefCell::new(HashMap::new());
}

fn make(_backend: &mut Uikit, p: &__PASCAL__Props, id: NodeId) -> Retained<UIView> {
    let mtm = MainThreadMarker::new().unwrap();
    let field = UITextField::new(mtm);
    if !p.placeholder.is_empty() {
        field.setPlaceholder(Some(&NSString::from_str(&p.placeholder)));
    }
    if !p.text.is_empty() {
        field.setText(Some(&NSString::from_str(&p.text)));
    }
    let target = FieldTarget::new(mtm, id);
    // SAFETY: UIKit does not retain targets; `TARGETS` keeps `target` alive with the view, and
    // its class implements `fire:`.
    unsafe {
        field.addTarget_action_forControlEvents(
            Some(&target),
            sel!(fire:),
            UIControlEvents::EditingChanged,
        );
    }
    let ns: Retained<UIView> = Retained::from(<UITextField as AsRef<UIView>>::as_ref(&field));
    TARGETS.with(|m| {
        m.borrow_mut()
            .insert(std::ptr::from_ref::<UIView>(ns.as_ref()) as usize, target)
    });
    ns
}

fn update(_backend: &mut Uikit, h: &Retained<UIView>, patch: &__PASCAL__Patch) {
    let __PASCAL__Patch::SetText(t) = patch;
    if let Some(field) = (**h).downcast_ref::<UITextField>() {
        let cur = field.text().map_or_default(|s| s.to_string());
        if cur != *t {
            field.setText(Some(&NSString::from_str(t)));
        }
    }
}

fn measure(_backend: &mut Uikit, h: &Retained<UIView>, p: Proposal) -> Size {
    let fit = h.sizeThatFits(CGSize::new(1.0e6, 1.0e6));
    let w = p.width.unwrap_or(fit.width).max(120.0);
    Size::new(w, fit.height.ceil().max(28.0))
}

day_spec::renderer!(day_toolkit_uikit::RENDERERS, Uikit,
    kind: KIND, props: __PASCAL__Props, patch: __PASCAL__Patch,
    make: make, update: update, measure: measure);
"#;

const ANDROID_IMPL: &str = r#"// Android: an EditText. This crate's Java factory (Day__PASCAL__), declared by `java` in
// [package.metadata.day.android], is pulled into the app's Gradle build without any edits to
// day-toolkit-material. A TextWatcher dispatches edits back to Rust via DayBridge.nativeOnEvent(id, 1, …)
// (kind 1 = TextChanged).

use super::*;
use day_toolkit_material::jni::objects::JString;
use day_toolkit_material::{AHandle, Material, java};
use day_spec::{NodeId, Proposal, Size};

// The Java factory, bound by its own names (docs/android-jni.md): a signature that stops matching
// the Java is named when the app launches, and R8 keeps exactly these methods.
day_toolkit_material::java_class! {
    Day__PASCAL__ => "__PKG_DOTS__.Day__PASCAL__",
    methods {
        static fn makeField(id: jlong, placeholder: JString, text: JString) -> android.view.View,
        static fn setFieldText(view: android.view.View, text: JString),
    },
}

fn make(_backend: &mut Material, p: &__PASCAL__Props, id: NodeId) -> AHandle {
    day_toolkit_material::realize("__SNAKE__", |env| {
        let placeholder = JString::from_str(env, &p.placeholder)?;
        let text = JString::from_str(env, &p.text)?;
        Day__PASCAL__::makeField(env, id.0 as i64, &placeholder, &text)
    })
}

fn update(_backend: &mut Material, h: &AHandle, patch: &__PASCAL__Patch) {
    let __PASCAL__Patch::SetText(t) = patch;
    java(|env| {
        let text = JString::from_str(env, t)?;
        Day__PASCAL__::setFieldText(env, h.0.as_obj(), &text)
    });
}

fn measure(_backend: &mut Material, _h: &AHandle, p: Proposal) -> Size {
    // Fill the proposed width (grow_w leaf); natural single-line height.
    Size::new(p.width.unwrap_or(180.0), p.height.unwrap_or(44.0))
}

day_spec::renderer!(day_toolkit_material::RENDERERS, Material,
    kind: KIND, props: __PASCAL__Props, patch: __PASCAL__Patch,
    make: make, update: update, measure: measure);
"#;

const ANDROID_JAVA: &str = r"// This piece's Android factory, bundled with the crate and pulled into the app's Gradle
// build via [package.metadata.day.android], without touching day-toolkit-material. It uses only
// day-toolkit-material's public Java surface: DayBridge.ctx (the Android Context) and
// DayBridge.nativeOnEvent (the event trampoline).
package __PKG_DOTS__;

import android.text.Editable;
import android.text.InputType;
import android.text.TextWatcher;
import android.view.View;
import android.widget.EditText;

import dev.daybrite.day.bridge.DayBridge;

public final class Day__PASCAL__ {
    // A single-line EditText. Every edit reports back via DayBridge.nativeOnEvent kind 1 (TextChanged).
    public static View makeField(final long id, String placeholder, String initial) {
        EditText e = new EditText(DayBridge.ctx);
        e.setSingleLine(true);
        e.setInputType(InputType.TYPE_CLASS_TEXT);
        e.setHint(placeholder);
        if (initial != null && !initial.isEmpty()) {
            e.setText(initial);
            e.setSelection(initial.length());
        }
        e.addTextChangedListener(new TextWatcher() {
            public void afterTextChanged(Editable s) {
                DayBridge.nativeOnEvent(id, 1, 0, s.toString());
            }
            public void beforeTextChanged(CharSequence s, int a, int b, int c) {}
            public void onTextChanged(CharSequence s, int a, int b, int c) {}
        });
        return e;
    }

    // Programmatic sync from the bound signal. Guard on equality so setting the same text is a no-op.
    public static void setFieldText(View v, String text) {
        EditText e = (EditText) v;
        if (!e.getText().toString().equals(text)) {
            e.setText(text);
            e.setSelection(text.length());
        }
    }
}
";

const XAML_IMPL: &str = r#"// XAML: this crate's C++/WinRT shim (src/lib-xaml-shim.cpp), a TextBox boxed into a Day handle
// via the day_xaml_box/unbox functions that day-toolkit-xaml-sys exports. Windows-only; built in CI, not
// verified on non-Windows hosts.

use super::*;
use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_void};

use day_spec::{NodeId, Proposal, Size};
use day_toolkit_winui::{WinHandle, Xaml};

unsafe extern "C" {
    fn day___SNAKE___xaml_new(
        placeholder: *const c_char,
        initial: *const c_char,
        id: u64,
        cb: extern "C" fn(u64, *const c_char),
    ) -> *mut c_void;
    fn day___SNAKE___xaml_set_text(w: *mut c_void, text: *const c_char);
    // Generic size hint from day-toolkit-xaml-sys (already linked).
    fn day_xaml_measure(
        w: *mut c_void,
        avail_w: f64,
        avail_h: f64,
        out_w: *mut f64,
        out_h: *mut f64,
    );
}

extern "C" fn on_text(id: u64, text: *const c_char) {
    let s = if text.is_null() {
        String::new()
    } else {
        // SAFETY: the shim passes a non-null, NUL-terminated string that is valid for the call.
        unsafe { CStr::from_ptr(text) }
            .to_string_lossy()
            .into_owned()
    };
    day_toolkit_winui::emit(NodeId(id), Event::TextChanged(s));
}

fn cstr(s: &str) -> CString {
    CString::new(s).unwrap_or_default()
}

fn make(_backend: &mut Xaml, p: &__PASCAL__Props, id: NodeId) -> WinHandle {
    // SAFETY: both C strings outlive the call and the shim copies them; `on_text` has the
    // callback signature the shim declares.
    WinHandle(unsafe {
        day___SNAKE___xaml_new(
            cstr(&p.placeholder).as_ptr(),
            cstr(&p.text).as_ptr(),
            id.0,
            on_text,
        )
    })
}

fn update(_backend: &mut Xaml, h: &WinHandle, patch: &__PASCAL__Patch) {
    let __PASCAL__Patch::SetText(t) = patch;
    // SAFETY: `h.0` is the live element `make` created; the shim copies the text during the call.
    unsafe { day___SNAKE___xaml_set_text(h.0, cstr(t).as_ptr()) };
}

fn measure(_backend: &mut Xaml, h: &WinHandle, p: Proposal) -> Size {
    let mut w = 0.0;
    let mut hh = 0.0;
    // SAFETY: `h.0` is a live element; the shim writes both out-parameters before it returns.
    unsafe { day_xaml_measure(h.0, -1.0, -1.0, &raw mut w, &raw mut hh) };
    let width = p.width.unwrap_or(w).max(160.0);
    Size::new(width, hh.max(32.0))
}

day_spec::renderer!(day_toolkit_winui::RENDERERS, Xaml,
    kind: KIND, props: __PASCAL__Props, patch: __PASCAL__Patch,
    make: make, update: update, measure: measure);
"#;

const XAML_SHIM: &str = r#"// This piece's C++/WinRT shim: a TextBox boxed into a Day handle via the day_xaml_box/unbox
// functions that day-toolkit-xaml-sys exports. TextChanged reports edits back to Rust as a UTF-8 C string;
// programmatic Text(...) is guarded so it only re-writes when the value differs. Windows-only;
// compiled by build.rs, once per XAML stack: against WinUI 3 (Microsoft.UI.Xaml) for
// windows-winui, where build.rs defines DAY_WINUI, and against system XAML (Windows.UI.Xaml) for
// the deprecated windows-xaml. The control code below is the same under both namespaces.

#include <winrt/Windows.Foundation.h>
#ifdef DAY_WINUI
#include <winrt/Microsoft.UI.Xaml.h>
#include <winrt/Microsoft.UI.Xaml.Controls.h>
#else
#include <winrt/Windows.UI.Xaml.h>
#include <winrt/Windows.UI.Xaml.Controls.h>
#endif

#include <windows.h>

#include <cstdint>
#include <string>

using namespace winrt;
#ifdef DAY_WINUI
namespace WUX = winrt::Microsoft::UI::Xaml;
namespace WUXC = winrt::Microsoft::UI::Xaml::Controls;
#else
namespace WUX = winrt::Windows::UI::Xaml;
namespace WUXC = winrt::Windows::UI::Xaml::Controls;
#endif

// The boxing functions, exported by day-toolkit-xaml-sys (already linked into the app).
extern "C" void *day_xaml_box(void *iinspectable_abi);
extern "C" void *day_xaml_unbox(void *handle);

static winrt::hstring hs(const char *s) {
    if (!s || !*s)
        return winrt::hstring{};
    int len = MultiByteToWideChar(CP_UTF8, 0, s, -1, nullptr, 0);
    if (len <= 1)
        return winrt::hstring{};
    std::wstring w(static_cast<size_t>(len - 1), L'\0');
    MultiByteToWideChar(CP_UTF8, 0, s, -1, w.data(), len);
    return winrt::hstring{w};
}

static std::string to_utf8(winrt::hstring const &h) {
    if (h.empty())
        return std::string{};
    int len = WideCharToMultiByte(CP_UTF8, 0, h.c_str(), -1, nullptr, 0, nullptr, nullptr);
    if (len <= 1)
        return std::string{};
    std::string s(static_cast<size_t>(len - 1), '\0');
    WideCharToMultiByte(CP_UTF8, 0, h.c_str(), -1, s.data(), len, nullptr, nullptr);
    return s;
}

extern "C" {

void *day___SNAKE___xaml_new(const char *placeholder, const char *initial, uint64_t id,
                              void (*cb)(uint64_t, const char *)) {
    WUXC::TextBox box;
    box.PlaceholderText(hs(placeholder));
    if (initial && *initial)
        box.Text(hs(initial));
    // The TextChanged delegate's sender is IInspectable (not DependencyObject): cppwinrt
    // reconstructs it as such and can't downcast to a narrower type, so declaring anything else
    // fails the delegate's noexcept Invoke to compile. Query the TextBox back out of it.
    box.TextChanged([id, cb](winrt::Windows::Foundation::IInspectable const &s,
                             WUXC::TextChangedEventArgs const &) {
        if (auto tb = s.try_as<WUXC::TextBox>()) {
            std::string t = to_utf8(tb.Text());
            cb(id, t.c_str());
        }
    });
    return day_xaml_box(winrt::get_abi(box));
}

void day___SNAKE___xaml_set_text(void *handle, const char *text) {
    WUX::UIElement e{nullptr};
    winrt::copy_from_abi(e, day_xaml_unbox(handle));
    if (auto box = e.try_as<WUXC::TextBox>()) {
        auto nt = hs(text);
        if (box.Text() != nt)
            box.Text(nt);
    }
}

} // extern "C"
"#;

const BUILD_RS: &str = r#"//! Compiles this piece's native shims when their feature is on: a native Day piece carrying C++
//! without touching Day's toolkit crates. Qt uses `cc` + pkg-config; XAML uses `cc` (MSVC) + the
//! Windows SDK cppwinrt projection, mirroring day-toolkit-xaml-sys.

fn main() {
    println!("cargo:rerun-if-changed=src/lib-qt-shim.cpp");
    println!("cargo:rerun-if-changed=src/lib-xaml-shim.cpp");
    println!("cargo:rerun-if-changed=build.rs");

    if std::env::var("CARGO_FEATURE_QT").is_ok() {
        build_qt();
    }
    // Windows-only, and only when the app targets XAML: windows-winui (the `winui` feature, which
    // turns `xaml` on too) or the deprecated windows-xaml.
    if std::env::var("CARGO_FEATURE_XAML").is_ok() && std::env::var("CARGO_CFG_WINDOWS").is_ok() {
        build_xaml();
    }
}

fn build_qt() {
    let cflags = std::process::Command::new("pkg-config")
        .args(["--cflags", "Qt6Widgets"])
        .output()
        .expect("pkg-config Qt6Widgets");
    let mut build = cc::Build::new();
    build.cpp(true).std("c++17").file("src/lib-qt-shim.cpp");
    for tok in String::from_utf8_lossy(&cflags.stdout).split_whitespace() {
        build.flag(tok);
    }
    build.flag_if_supported("-Wno-unused-parameter");
    build.compile("day__SNAKE__qtshim");
    // Qt libs themselves are already linked by day-toolkit-qt-sys.
}

fn build_xaml() {
    // Shared, env-overridable lookup (DAY_CPPWINRT / DAY_WINDOWS_KITS_ROOT / WindowsSdkDir, see
    // docs/environment.md); also emits the matching rerun-if-env-changed lines.
    let cppwinrt = day_toolchain::cppwinrt_include_for_build_script().expect(
        "Windows 10/11 SDK cppwinrt headers not found. Install the Windows SDK \
         (Visual Studio 'Desktop development with C++'), or point DAY_CPPWINRT / \
         DAY_WINDOWS_KITS_ROOT at a relocated install.",
    );
    let mut build = cc::Build::new();
    build
        .cpp(true)
        .std("c++20")
        .define("_SILENCE_EXPERIMENTAL_COROUTINE_DEPRECATION_WARNINGS", None)
        .file("src/lib-xaml-shim.cpp")
        // The SDK's cppwinrt headers, plus (for windows-winui, this crate's `winui` feature) the
        // generated Windows App SDK projection ahead of them.
        .includes(day_toolchain::winappsdk::shim_includes(&cppwinrt))
        .flag("/utf-8") // the sources are UTF-8; without this MSVC reads them in the system code page
        .flag("/EHsc")
        .flag("/bigobj")
        .flag_if_supported("/permissive-");
    if day_toolchain::winappsdk::shim_is_winui() {
        build.define("DAY_WINUI", None);
    }
    build.compile("day__SNAKE__xamlshim");
    // WindowsApp.lib + the day_xaml_box/unbox functions are already linked by day-toolkit-xaml-sys.
}

"#;

const NATIVE_README: &str = r#"# __CRATE__

A **native** Day piece: a two-way text input realized as a distinct native control per toolkit,
registered link-time into each backend's renderer slice without touching day.

## Use

Add it as a dependency (versioned, from crates.io by default) and call the builder from your app. Because
it declares its backends in `[package.metadata.day.piece]`, `day` unions `<pkg>/<backend>` into the app
build automatically — you never re-list the per-backend features:

```rust
use day::prelude::*;
use __CRATE_IDENT__::__SNAKE__;

fn view() -> impl Piece {
    let text = Signal::new(String::new());
    __SNAKE__(text).placeholder("Type here…")
}
```

## Build a single backend

```sh
cargo build --features appkit    # or gtk / qt / uikit / material / xaml
```

- `appkit` / `uikit` build on macOS with the iOS-sim target respectively.
- `qt` / `xaml` compile a small C++ shim (`build.rs`).
- `material` carries its own Java factory, declared by `java` in `[package.metadata.day.android]` and staged
  into the app's Gradle build.

## Next steps

- Rename the `__PASCAL__` type / `__SNAKE__` builder and adjust `__PASCAL__Props` / `__PASCAL__Patch`.
- Wire your control's real events in each `src/lib-<backend>.rs`.
- Drop any backends you don't need from `[features]` and `[package.metadata.day.piece]`.
"#;

// --- Piece demo -------------------------------------------------------------
// Written into `demo/` over the rendered app template (`PieceDemo::cut`), expanded with the piece's
// names. `__TITLE__` is the demo's title and `__FIRST_TARGET__` the first target its Day.toml lists.

/// Appended to the piece's own README when `demo/` is scaffolded.
const DEMO_SECTION: &str = r"
## Demo

`demo/` is a one-page app that shows this piece, and its walkthrough is the piece's on-device test.
It depends on the crate by path, so it always builds the code here. From `demo/`, run
`day launch -t <target> --script dayscript/demo.yaml` with any target its `Day.toml` lists.
";

const DEMO_README: &str = r#"# __TITLE__

A one-page app that shows [`__CRATE__`](..). It depends on the piece by path
(`__CRATE__ = { version = "0.*", path = ".." }`), so it always builds the code beside it.

## Run it

```sh
day doctor
day launch -t __FIRST_TARGET__ --script dayscript/demo.yaml
```

`Day.toml` lists the targets the piece supports; pass any of them to `-t`. The walkthrough checks
that the page and the piece are on screen and saves a screenshot under `build/day/screenshots/`.
Add a step for each feature you give the piece (https://daybrite.dev/docs/how-to/dayscript).
"#;

const DEMO_COMPOSITE_LIB: &str = r"//! __TITLE__: one page that shows `__CRATE__`, driven by `dayscript/demo.yaml`.

use day::prelude::*;

// Typed constants for everything under resource/: https://daybrite.dev/docs/how-to/resources
day::resources!();
// The mobile and web entry point; desktop enters through src/main.rs.
day::day_start!(options: res::window_options(), root);

/// The page. Each piece has an id, so `dayscript/demo.yaml` can find it.
pub fn root() -> impl Piece {
    let piece = __CRATE_IDENT__::__SNAKE__(res::str::demo_text().format());
    column((
        label(res::str::app_title())
            .font(Font::Title)
            .id(id!(demo_title)),
        piece.id(id!(demo_piece)),
    ))
    .spacing(Space::M)
    .padding(Space::L)
}
";

const DEMO_NATIVE_LIB: &str = r"//! __TITLE__: one page that shows `__CRATE__`, driven by `dayscript/demo.yaml`.

use day::prelude::*;

// Typed constants for everything under resource/: https://daybrite.dev/docs/how-to/resources
day::resources!();
// The mobile and web entry point; desktop enters through src/main.rs.
day::day_start!(options: res::window_options(), root);

/// The page. Each piece has an id, so `dayscript/demo.yaml` can find it.
pub fn root() -> impl Piece {
    // The piece edits `text` and the label under it reads it back, so the walkthrough can check
    // what reached the app.
    let text = Signal::new(String::new());
    let piece = __CRATE_IDENT__::__SNAKE__(text);
    column((
        label(res::str::app_title())
            .font(Font::Title)
            .id(id!(demo_title)),
        piece
            .placeholder(res::str::demo_placeholder())
            .id(id!(demo_piece)),
        label(move || text.get()).id(id!(demo_echo)),
    ))
    .spacing(Space::M)
    .padding(Space::L)
}
";

const DEMO_COMPOSITE_STRINGS: &str = r"# __TITLE__ UI strings (https://daybrite.dev/docs/how-to/localization).

app_title = __TITLE__
demo_text = Hello
";

const DEMO_NATIVE_STRINGS: &str = r"# __TITLE__ UI strings (https://daybrite.dev/docs/how-to/localization).

app_title = __TITLE__
demo_placeholder = Type here
";

const DEMO_COMPOSITE_SCRIPT: &str = r#"# The demo's walkthrough (https://daybrite.dev/docs/how-to/dayscript) and the piece's on-device test:
#
#     day launch -t __FIRST_TARGET__ --script dayscript/demo.yaml
flow:
  - wait_for: { id: demo_piece }
  - assert_text: { id: demo_title, text: "__TITLE__" }
  - assert_visible: { id: demo_piece }
  - screenshot: demo
"#;

const DEMO_NATIVE_SCRIPT: &str = r#"# The demo's walkthrough (https://daybrite.dev/docs/how-to/dayscript) and the piece's on-device test:
#
#     day launch -t __FIRST_TARGET__ --script dayscript/demo.yaml
flow:
  - wait_for: { id: demo_piece }
  - assert_text: { id: demo_title, text: "__TITLE__" }
  # Typing reaches the app through the piece's own event handler, and the label shows what arrived.
  - input: { id: demo_piece, text: "Typed by the walkthrough" }
  - assert_text: { id: demo_echo, text: "Typed by the walkthrough" }
  - screenshot: demo
"#;

// --- Part -------------------------------------------------------------------

const PART_LIB: &str = r#"//! __CRATE__, a headless Day part: a cross-platform capability with no UI. Any Rust code can depend
//! on this crate and call [`status`] to read a snapshot through the platform's native API.
//!
//! ```no_run
//! if let Some(s) = __CRATE_IDENT__::status() {
//!     println!("value = {}", s.value);
//! }
//! ```
//!
//! Platform selection is purely `#[cfg(target_os)]` (a capability is an OS concern, not a widget-toolkit
//! one), so there are no backend features; it "just works" per target. Platforms without an impl
//! return `None`.

/// A sample snapshot. Replace `value` with your capability's real fields.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sample {
    /// A stand-in reading. Replace with the real data your part exposes.
    pub value: i64,
}

/// Read the current snapshot via the platform's native API, or `None` where unsupported.
#[must_use]
pub fn status() -> Option<Sample> {
    imp::status()
}

// ---------------------------------------------------------------------------
// Per-OS implementations. Each exposes `fn status() -> Option<Sample>`.
// ---------------------------------------------------------------------------

__CFG_MODS__

// Any other platform: no native API. This mandatory catch-all keeps the crate building everywhere.
#[cfg(not(any(
    __NOT_ANY__
)))]
mod imp {
    pub fn status() -> Option<super::Sample> {
        None
    }
}

#[cfg(test)]
mod tests {
    // Reading must never panic, whatever the host.
    #[test]
    fn status_does_not_panic() {
        let _ = super::status();
    }
}
"#;

const PART_ANDROID: &str = r#"// Android: read through this crate's Java shim (Day__PASCAL__.java, declared by `java` in
// [package.metadata.day.android]), staged into the app's Gradle build by `day build` without
// touching day-platform-android (it registers no renderer). The Java uses day-platform-android's cached Context
// (DayRuntime.ctx); Rust calls it through a `java_class!` binding (docs/android-jni.md).

use day_platform_android::java;

day_platform_android::java_class! {
    Day__PASCAL__ => "__PKG_DOTS__.Day__PASCAL__",
    methods {
        static fn read() -> jlong,
    },
}

pub fn status() -> Option<super::Sample> {
    let value = java(|env| Day__PASCAL__::read(env))?;
    if value < 0 {
        return None; // -1 = unavailable (no Context / capability)
    }
    Some(super::Sample { value })
}
"#;

const PART_ANDROID_JAVA: &str = r"// __CRATE__'s Android backend: a headless capability shim (no UI), bundled with this crate and
// folded into the app's Gradle build via [package.metadata.day.android], without touching day-platform-android.
package __PKG_DOTS__;

public final class Day__PASCAL__ {
    private Day__PASCAL__() {}

    /**
     * Returns a sample reading, or -1 when unavailable. Replace the body with a real native reading;
     * the Android Context is available as dev.daybrite.day.bridge.DayRuntime.ctx.
     */
    public static long read() {
        return 42L;
    }
}
";

const PART_EXAMPLE: &str = r#"// A tiny driver: `cargo run --example __SNAKE__`.
fn main() {
    match __CRATE_IDENT__::status() {
        Some(s) => println!("__SNAKE__ sample: value = {}", s.value),
        None => println!("__SNAKE__: unavailable on this platform"),
    }
}
"#;

const PART_README: &str = r#"# __CRATE__

A **headless** Day part: a cross-platform capability with no UI. Any Rust code can depend on it and call
`status()`; platform selection is purely `#[cfg(target_os)]`, so there are no backend features.

## Use

```rust
if let Some(s) = __CRATE_IDENT__::status() {
    println!("value = {}", s.value);
}
```

## Build & run

```sh
cargo build                    # host platform
cargo run --example __SNAKE__   # prints a sample reading
```

Each `src/<os>.rs` is a stub returning a sample `Sample { value: 42 }`. Android reads through a bundled
Java shim (`Day__PASCAL__.java`, declared by `java` in `[package.metadata.day.android]`) that `day build`
stages into the app's Gradle build.

## Next steps

- Replace `Sample`'s fields with your capability's real data.
- Fill in each `src/<os>.rs` with the platform's native API (add per-platform deps to `Cargo.toml`).
- The catch-all `mod imp { fn status() -> None }` fallback keeps the crate compiling on every target —
  keep it.
"#;

#[cfg(test)]
mod tests {

    /// Every flag the form spec names has to be one `day new <kind>` actually accepts, or a GUI
    /// composes a command line the CLI rejects. Checked against clap's own definition rather than
    /// a second list, so adding a field with a typo'd flag fails here instead of in someone's
    /// editor.
    #[test]
    fn every_described_flag_exists_on_its_command() {
        use clap::CommandFactory;
        let cli = crate::cli::Cli::command();
        let new = cli
            .get_subcommands()
            .find(|c| c.get_name() == "new")
            .expect("`new` subcommand");
        let doc = describe();

        for kind in doc["kinds"].as_array().expect("kinds is an array") {
            let id = kind["id"].as_str().expect("kind id");
            let sub = new
                .get_subcommands()
                .find(|c| c.get_name() == id)
                .unwrap_or_else(|| panic!("`day new {id}` does not exist"));
            let flags: Vec<String> = sub
                .get_arguments()
                .filter_map(|a| a.get_long().map(|l| format!("--{l}")))
                .collect();
            // The command the caller is told to run must be the one that exists.
            assert_eq!(
                kind["command"].as_array().expect("command"),
                &[serde_json::json!("new"), serde_json::json!(id)],
                "{id}",
            );
            for field in kind["fields"].as_array().expect("fields") {
                let fid = field["id"].as_str().expect("field id");
                match field.get("flag").and_then(|f| f.as_str()) {
                    Some(flag) => assert!(
                        flags.contains(&flag.to_string()),
                        "`day new {id}` has no {flag} (field {fid}); it has {flags:?}",
                    ),
                    // A field with no flag is either the positional name or a nav host between
                    // two code paths; both must say so rather than just omitting `flag`.
                    None => assert!(
                        field["positional"].as_bool().unwrap_or(false) || fid == "native",
                        "field {id}.{fid} names no flag and is not positional",
                    ),
                }
            }
        }
    }

    /// The options a caller shows come from the same catalogs the prompts read. A hand-copied
    /// list is what put a `windows-winui` target in day-vscode's own picker.
    #[test]
    fn described_options_come_from_the_real_catalogs() {
        let doc = describe();
        let field = |kind: &str, id: &str| -> serde_json::Value {
            doc["kinds"]
                .as_array()
                .expect("kinds")
                .iter()
                .find(|k| k["id"] == kind)
                .unwrap_or_else(|| panic!("no {kind}"))["fields"]
                .as_array()
                .expect("fields")
                .iter()
                .find(|f| f["id"] == id)
                .unwrap_or_else(|| panic!("no {kind}.{id}"))
                .clone()
        };
        let values = |f: &serde_json::Value| -> Vec<String> {
            f["options"]
                .as_array()
                .expect("options")
                .iter()
                .map(|o| o["value"].as_str().expect("value").to_string())
                .collect()
        };

        let targets = values(&field("app", "targets"));
        assert_eq!(targets.len(), crate::targets::TARGETS.len());
        for t in crate::targets::TARGETS {
            assert!(targets.contains(&t.name.to_string()), "{}", t.name);
        }
        assert_eq!(values(&field("piece", "toolkits")), TOOLKITS);
        assert_eq!(values(&field("part", "platforms")), PLATFORMS);
        // The repository question is a boolean with one bare flag per answer, defaulting to yes.
        let github = field("app", "github");
        assert_eq!(github["type"], "boolean");
        assert_eq!(github["flag"], "--github");
        assert_eq!(github["negated_flag"], "--no-github");
        assert_eq!(github["default"], "true");
        assert_eq!(values(&github), ["true", "false"]);

        // The default target is the host's own, so a caller never re-derives it; that detection
        // is `targets::host_default()`'s, including which toolkit a Linux desktop prefers.
        assert_eq!(
            doc["host"]["default_target"],
            crate::targets::host_default()
        );
        assert_eq!(
            field("app", "targets")["default"],
            serde_json::json!([crate::targets::host_default()]),
        );

        // The toolkit list only applies to a native piece, and says so rather than relying on the
        // caller knowing.
        assert_eq!(
            field("piece", "toolkits")["visible_when"],
            serde_json::json!({ "field": "native", "equals": "native" }),
        );
    }
    use super::{
        Deps, PLATFORMS, Repl, TOOLKITS, add_targets_to_day_toml, default_title, describe,
        kebab_name, template_context,
    };

    /// A scaffolded package name is lowercase kebab-case whatever the user typed, so no app is
    /// ever born needing a crate-level `allow(non_snake_case)` (see `kebab_name`).
    #[test]
    fn scaffold_names_are_lowercase_kebab() {
        for (typed, want) in [
            ("day-rise", "day-rise"),
            ("Day-Rise", "day-rise"),
            ("Day Rise", "day-rise"),
            ("MyApp", "my-app"),
            ("my_app", "my-app"),
            ("HTTPServer", "httpserver"),
            ("Day2App", "day2-app"),
            ("  spaced  ", "spaced"),
            ("2048", "day-2048"),
        ] {
            assert_eq!(kebab_name(typed), want, "kebab_name({typed:?})");
        }
    }

    /// …and the display title still comes out capitalized, so lowering the crate name costs the
    /// app nothing a user sees.
    #[test]
    fn titles_survive_the_lowering() {
        assert_eq!(default_title(&kebab_name("Day-Rise")), "Day Rise");
        assert_eq!(default_title(&kebab_name("MyApp")), "My App");
    }

    /// An app has two names and they are spelled differently: the Cargo package is
    /// lowered, the repository keeps what was typed. website/site.toml's Pages host uses the
    /// repository one, because a GitHub Pages URL is case-sensitive in that segment; lowering
    /// it would point a scaffolded app's canonical URL at a 404.
    #[test]
    fn the_repository_name_keeps_its_case() {
        let mut repl = Repl::new(&kebab_name("Day-Rise"), Some("dev.daybrite.dayrise"));
        repl.repo = "Day-Rise".to_string();
        let ctx = template_context(&repl, "Day Rise".to_string(), &Deps::Git(None), &[]);
        // Both spellings of the target list: quoted for Day.toml, bare for a CI input.
        let with_targets = template_context(
            &repl,
            "Day Rise".to_string(),
            &Deps::Git(None),
            &["macos-appkit".to_string(), "ios-uikit".to_string()],
        );
        assert_eq!(
            with_targets["targets_toml"],
            "\"macos-appkit\", \"ios-uikit\""
        );
        assert_eq!(with_targets["targets_list"], "macos-appkit, ios-uikit");
        assert_eq!(ctx["name"], "day-rise");
        assert_eq!(ctx["repo"], "Day-Rise");
        assert_eq!(ctx["repo_no_hyphens"], "DayRise");
        assert_eq!(ctx["ident"], "day_rise");
    }

    #[test]
    fn template_repo_no_hyphens_preserves_case_for_shared_store_ids() {
        for (repo, suffix) in [
            ("App-Name", "AppName"),
            ("myHTTP-App", "myHTTPApp"),
            ("A-B-C2", "ABC2"),
            ("AlreadyMixed", "AlreadyMixed"),
        ] {
            let mut repl = Repl::new(&kebab_name(repo), None);
            repl.repo = repo.into();
            let ctx = template_context(&repl, "Unrelated title".into(), &Deps::Git(None), &[]);
            assert_eq!(ctx["repo_no_hyphens"], suffix);
            let files = vec![crate::template::TemplateFile {
                path: "{{repo_no_hyphens}}/Day-appfair.toml".into(),
                bytes: b"[app]\nid = \"org.appfair.app.{{repo_no_hyphens}}\"\n".to_vec(),
            }];
            let rendered = crate::template::render(&files, &ctx).unwrap();
            assert_eq!(rendered[0].0, format!("{suffix}/Day-appfair.toml"));
            let manifest: toml::Value =
                toml::from_str(std::str::from_utf8(&rendered[0].1).unwrap()).unwrap();
            let id = manifest["app"]["id"].as_str().unwrap();
            assert_eq!(id, format!("org.appfair.app.{suffix}"));
            for os in [
                "macos", "ios", "android", "harmony", "windows", "linux", "web",
            ] {
                crate::meta::validate_app_id(id, os).unwrap();
            }
        }
    }

    #[test]
    fn day_toml_append_preserves_comments_and_formatting() {
        let input = "# my app\nschema = 1\n\n[app]\nid = \"dev.example.foo\"   # bundle id\n# the platforms we ship on\ntargets = [\"ios-uikit\", \"macos-appkit\"]\n\n[window]\nwidth = 960\n";
        let out = add_targets_to_day_toml(input, &["android-material"]).unwrap();
        let expected = "# my app\nschema = 1\n\n[app]\nid = \"dev.example.foo\"   # bundle id\n# the platforms we ship on\ntargets = [\"ios-uikit\", \"macos-appkit\", \"android-material\"]\n\n[window]\nwidth = 960\n";
        assert_eq!(out, expected);
    }

    #[test]
    fn day_toml_append_preserves_multiline_array_style() {
        let input = "schema = 1\n[app]\nid = \"x\"\ntargets = [\n  \"ios-uikit\",\n]\n";
        let out = add_targets_to_day_toml(input, &["linux-gtk"]).unwrap();
        let doc: toml_edit::DocumentMut = out.parse().unwrap();
        let arr = doc["app"]["targets"].as_array().unwrap();
        assert_eq!(arr.len(), 2);
    }

    #[test]
    fn day_toml_append_creates_missing_array() {
        let out =
            add_targets_to_day_toml("schema = 1\n[app]\nid = \"x\"\n", &["macos-qt"]).unwrap();
        let doc: toml_edit::DocumentMut = out.parse().unwrap();
        assert_eq!(doc["app"]["targets"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn day_toml_wrong_shape_is_rejected() {
        assert!(
            add_targets_to_day_toml("schema = 1\n[app]\ntargets = 3\n", &["macos-qt"]).is_err()
        );
        assert!(add_targets_to_day_toml("not [ valid toml", &["macos-qt"]).is_err());
    }
}

#[cfg(test)]
mod day_version_tests {
    use super::*;

    /// The spec forms `--day-version` accepts, and what each pins. `latest` is not tested here:
    /// it is the one form that asks crates.io, and a unit test must not depend on the network.
    #[test]
    fn specs_parse_into_the_right_pin() {
        assert_eq!(
            DaySource::parse("0.2.0").unwrap(),
            DaySource::Release("0.2.0".into())
        );
        assert_eq!(
            DaySource::parse("v1.10.3").unwrap(),
            DaySource::Release("1.10.3".into())
        );
        assert_eq!(
            DaySource::parse("main").unwrap(),
            DaySource::Branch("main".into())
        );
        assert_eq!(
            DaySource::parse("release/2.x").unwrap(),
            DaySource::Branch("release/2.x".into())
        );
        assert_eq!(
            DaySource::parse("a1b2c3d").unwrap(),
            DaySource::Rev("a1b2c3d".into())
        );
        // Hex-looking but too short to be a commit; a branch may well be called `abc`.
        assert_eq!(
            DaySource::parse("abc").unwrap(),
            DaySource::Branch("abc".into())
        );
        assert!(DaySource::parse("   ").is_err());
    }

    /// Each source renders the cargo key that actually pins it, and the plain remote form is
    /// unchanged when no version was asked for.
    #[test]
    fn deps_render_the_pin() {
        let git = |spec: Option<&str>| {
            Deps::resolve(
                None,
                true,
                false,
                spec.map(|s| DaySource::parse(s).unwrap()),
            )
            .unwrap()
            .dep("day", "")
        };
        assert_eq!(
            git(None),
            "day = { package = \"day-app\", git = \"https://github.com/daybrite/day.git\" }"
        );
        assert_eq!(
            git(Some("0.2.0")),
            "day = { package = \"day-app\", git = \"https://github.com/daybrite/day.git\", tag = \"v0.2.0\" }"
        );
        assert_eq!(
            git(Some("main")),
            "day = { package = \"day-app\", git = \"https://github.com/daybrite/day.git\", branch = \"main\" }"
        );
        assert_eq!(
            git(Some("a1b2c3d4")),
            "day = { package = \"day-app\", git = \"https://github.com/daybrite/day.git\", rev = \"a1b2c3d4\" }"
        );
        // `extra` still lands inside the braces, after the pin.
        assert_eq!(
            Deps::resolve(None, true, false, Some(DaySource::Branch("main".into())))
                .unwrap()
                .dep("day-toolkit-gtk", ", optional = true"),
            "day-toolkit-gtk = { git = \"https://github.com/daybrite/day.git\", branch = \"main\", optional = true }"
        );
    }

    /// `--registry` asks crates.io for a version, so it takes a release and refuses a git ref
    /// rather than silently ignoring it.
    #[test]
    fn registry_takes_a_release_and_refuses_a_ref() {
        let d = Deps::resolve(None, false, true, Some(DaySource::Release("0.3.1".into()))).unwrap();
        assert_eq!(
            d.dep("day", ""),
            "day = { package = \"day-app\", version = \"0.3.1\" }"
        );

        let e =
            Deps::resolve(None, false, true, Some(DaySource::Branch("main".into()))).unwrap_err();
        assert!(e.contains("--registry"), "{e}");
        assert!(e.contains("branch main"), "{e}");

        // No --day-version: the pre-1.0 wildcard policy.
        let d = Deps::resolve(None, false, true, None).unwrap();
        assert_eq!(
            d.dep("day", ""),
            format!(
                "day = {{ package = \"day-app\", version = \"{}\" }}",
                default_requirement()
            )
        );
    }

    /// With no flag, a scaffold accepts published 0.x crates before Day 1.0; a branch
    /// or a commit has no crates.io version, so it takes the git remote; `--git` with
    /// `--registry` names two sources and is refused.
    #[test]
    fn crates_io_is_the_default_source() {
        let d = Deps::resolve(None, false, false, None).unwrap();
        assert_eq!(
            d.dep("day", ""),
            format!(
                "day = {{ package = \"day-app\", version = \"{}\" }}",
                default_requirement()
            )
        );
        assert!(
            !d.ci_pinned(),
            "the workflow picks the CLI for crates.io deps"
        );
        let d =
            Deps::resolve(None, false, false, Some(DaySource::Release("0.3.1".into()))).unwrap();
        assert_eq!(d.dep("day-core", ""), "day-core = { version = \"0.3.1\" }");
        let d = Deps::resolve(None, false, false, Some(DaySource::Branch("next".into()))).unwrap();
        assert!(d.dep("day", "").contains("branch = \"next\""), "{d:?}");
        assert!(d.ci_pinned());
        let e = Deps::resolve(None, true, true, None).unwrap_err();
        assert!(e.contains("two sources"), "{e}");
    }

    /// A local checkout and a named version are two different days; asking for both is refused.
    #[test]
    fn local_and_day_version_together_are_refused() {
        let dir = std::env::temp_dir();
        let e = Deps::resolve(
            Some(&dir),
            false,
            false,
            Some(DaySource::Release("0.2.0".into())),
        )
        .unwrap_err();
        assert!(e.contains("--local"), "{e}");
    }
}

#[cfg(test)]
mod scaffold_tests {
    use super::*;

    /// The `day new app` render path minus the disk writes: the builtin template, filtered
    /// for one target, rendered with the real context. Proves the manifest and the key files
    /// come out with the name/id substituted: the headless stand-in for scaffolding into a
    /// tempdir, which would also change the process CWD and run the icon pipeline.
    #[test]
    fn builtin_app_template_renders_the_key_files() {
        let repl = Repl::new("demo-app", Some("dev.example.demoapp"));
        let targets = vec!["macos-appkit".to_string()];
        let ctx = template_context(
            &repl,
            "Demo App".to_string(),
            &Deps::Version("0.6.1".into()),
            &targets,
        );
        let files = crate::template::filter_for_targets(crate::template::builtin_app(), &targets);
        let rendered = crate::template::render(&files, &ctx).expect("builtin template renders");
        let text = |path: &str| -> String {
            let (_, bytes) = rendered
                .iter()
                .find(|(p, _)| p == path)
                .unwrap_or_else(|| panic!("{path} missing from the rendered scaffold"));
            String::from_utf8_lossy(bytes).into_owned()
        };
        let day_toml = text("Day.toml");
        assert!(
            day_toml.contains("id = \"dev.example.demoapp\""),
            "{day_toml}"
        );
        assert!(day_toml.contains("\"macos-appkit\""), "{day_toml}");
        assert!(day_toml.contains("title = \"Demo App\""), "{day_toml}");
        let cargo_toml = text("Cargo.toml");
        assert!(cargo_toml.contains("name = \"demo-app\""), "{cargo_toml}");
        // The workspace version is declared above the `[package]` that inherits it. In the other
        // order Dependabot's grouped updates stop with "No Cargo.toml!" (dependabot-core#17352).
        let table = |header: &str| {
            cargo_toml
                .find(header)
                .unwrap_or_else(|| panic!("{header} missing from {cargo_toml}"))
        };
        assert!(
            table("[workspace.package]") < table("[package]"),
            "{cargo_toml}"
        );
        // The lint list closes the file, with one newline after its last line.
        assert!(
            cargo_toml.ends_with('\n') && !cargo_toml.ends_with("\n\n"),
            "{cargo_toml}"
        );
        // The app's lib crate is what `day build` compiles for every toolkit feature.
        assert_ne!(text("src/lib.rs"), "");
        assert_ne!(text("src/main.rs"), "");
        // The scaffold ships its CI: the shared workflow, on the targets it was scaffolded with,
        // the day it builds against picked per event (and the CLI with it), the write grants on
        // the calling job alone.
        let ci = text(".github/workflows/ci.yml");
        // Named after the project, so the Actions tab reads as the app rather than as "ci".
        assert!(ci.starts_with("# Demo App's CI"), "{ci}");
        assert!(ci.contains("\nname: \"demo-app\"\n"), "{ci}");
        assert!(
            ci.contains("uses: daybrite/actions/.github/workflows/dayapp.yml@v1"),
            "{ci}"
        );
        // Every target Day.toml declares, so adding one there reaches CI without a second edit.
        assert!(ci.contains("\n      targets: all\n"), "{ci}");
        // An app on the published crates leaves the CLI to the workflow, which matches it to the
        // day it builds against: main on a push, the newest release nightly or when not ticked.
        assert!(!ci.contains("day-version"), "{ci}");
        assert!(
            ci.contains("\n      day-deps: ${{ inputs.day-main && 'main' || 'auto' }}\n"),
            "{ci}"
        );
        assert!(ci.contains("\n  schedule:\n"), "{ci}");
        assert!(ci.contains("\n      day-main:\n"), "{ci}");
        assert!(ci.contains("deploy-web: false"), "{ci}");
        assert!(ci.contains("\npermissions:\n  contents: read\n"), "{ci}");
        assert!(
            ci.contains("    permissions:\n      contents: write"),
            "{ci}"
        );
        // GitHub's `${{ … }}` expressions are meant to survive; a template tag is not.
        assert!(
            !ci.replace("${{", "").contains("{{"),
            "an unrendered placeholder in {ci}"
        );
    }

    #[test]
    fn native_projects_are_derived_by_default_and_persisted_only_on_request() {
        let deps = Deps::Git(None);
        let spec = AppSpec {
            repl: Repl::new("fixture", Some("dev.example.fixture")),
            title: "Fixture".into(),
            deps: &deps,
            targets: vec![
                "macos-appkit".into(),
                "ios-uikit".into(),
                "android-material".into(),
                "harmony-arkui".into(),
            ],
            template: None,
            no_website: true,
            github: false,
            nested: false,
            locales: Vec::new(),
            icon_seed: None,
        };
        let files = render_app(&spec, None).unwrap();
        assert!(
            !files.iter().any(|(p, _)| crate::xcode::is_scaffold_file(p)
                || crate::native_host::is_scaffold_file(p))
        );
        for os in ["macos", "ios"] {
            assert!(
                files
                    .iter()
                    .any(|(p, _)| p == &format!("platform/{os}/Runner/main.swift"))
            );
        }
        let root = std::env::temp_dir().join(format!("day-persist-xcode-{}", std::process::id()));
        std::fs::create_dir_all(root.join("resource/locales/fr")).unwrap();
        std::fs::write(root.join("Day.toml"), "schema = 1\n[app]\nid = 'dev.example.fixture'\ntargets = ['macos-appkit', 'ios-uikit']\n").unwrap();
        let project = crate::meta::Project {
            root: root.clone(),
            manifest: toml::from_str(&std::fs::read_to_string(root.join("Day.toml")).unwrap())
                .unwrap(),
        };
        add_target(&project, &spec.targets, None, false).unwrap();
        assert!(!crate::xcode::path(&root, "macos").exists());
        assert!(!crate::xcode::path(&root, "ios").exists());
        for os in ["macos", "ios"] {
            assert!(!root.join(format!("platform/{os}/day-cli.sh")).exists());
        }
        let overlay = root.join("platform/android/AndroidManifest.xml");
        assert!(overlay.is_file());
        assert!(!root.join("platform/android/settings.gradle.kts").exists());
        assert!(!root.join("platform/harmony").exists());
        std::fs::write(&overlay, "<!-- synthetic customized app overlay -->").unwrap();
        // A lean custom template has no native projects; persistence fills those from Day.
        let template = root.join("lean-template");
        std::fs::create_dir_all(&template).unwrap();
        add_target(&project, &spec.targets, template.to_str(), true).unwrap();
        assert!(root.join("platform/android/settings.gradle.kts").is_file());
        assert!(root.join("platform/harmony/build-profile.json5").is_file());
        for os in ["macos", "ios"] {
            assert!(root.join(format!("platform/{os}/day-cli.sh")).is_file());
            let path = crate::xcode::path(&root, os);
            let doc = crate::xcode::open(&path).unwrap();
            assert!(doc.project().localizations.supported.contains(&"fr".into()));
            // Both repeated opt-in and ordinary add-target preserve custom contents exactly.
            std::fs::write(&path, "// synthetic custom project fixture").unwrap();
        }
        add_target(&project, &spec.targets, None, true).unwrap();
        add_target(&project, &spec.targets, None, false).unwrap();
        for os in ["macos", "ios"] {
            assert_eq!(
                std::fs::read_to_string(crate::xcode::path(&root, os)).unwrap(),
                "// synthetic custom project fixture"
            );
        }
        assert_eq!(
            std::fs::read_to_string(overlay).unwrap(),
            "<!-- synthetic customized app overlay -->"
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    /// Declining the repository leaves out everything git reads — `.gitignore` at every depth
    /// and `.github/` — and the README no longer lists the workflow; accepting keeps them all.
    #[test]
    fn declining_github_leaves_out_every_git_facing_file() {
        let deps = Deps::Git(None);
        let spec = |github: bool| AppSpec {
            repl: Repl::new("demo-app", Some("dev.example.demoapp")),
            title: "Demo App".to_string(),
            deps: &deps,
            targets: vec!["macos-appkit".to_string(), "harmony-arkui".to_string()],
            template: None,
            no_website: false,
            github,
            nested: false,
            locales: Vec::new(),
            icon_seed: None,
        };
        let paths = |rendered: &[(String, Vec<u8>)]| -> Vec<String> {
            rendered.iter().map(|(p, _)| p.clone()).collect()
        };
        let with = render_app(&spec(true), None).expect("renders");
        let with_paths = paths(&with);
        // Every file the repository adds. Declining it removes these and nothing else, so a
        // template file added under `.github/` belongs in this list.
        let git_facing = [
            ".gitignore",
            ".github/dependabot.yml",
            ".github/workflows/ci.yml",
        ];
        for expected in git_facing {
            assert!(
                with_paths.iter().any(|p| p == expected),
                "{expected} missing"
            );
        }
        let without = render_app(&spec(false), None).expect("renders");
        for (path, _) in &without {
            assert!(
                !is_git_facing(path),
                "{path} in a scaffold without a repository"
            );
        }
        let kept: Vec<String> = with_paths
            .iter()
            .filter(|p| !git_facing.contains(&p.as_str()))
            .cloned()
            .collect();
        assert_eq!(paths(&without), kept);
        let readme = |rendered: &[(String, Vec<u8>)]| -> String {
            let (_, bytes) = rendered
                .iter()
                .find(|(p, _)| p == "README.md")
                .expect("README");
            String::from_utf8_lossy(bytes).into_owned()
        };
        assert!(readme(&with).contains("- `.github/workflows/ci.yml`"));
        let trimmed = readme(&without);
        assert!(!trimmed.contains(".github/workflows/ci.yml"), "{trimmed}");
        assert!(trimmed.contains("- `Day.toml`"), "{trimmed}");
        assert!(is_git_facing(".git/config") && is_git_facing("a/.gitignore"));
        assert!(!is_git_facing("src/github.rs") && !is_git_facing("gitignore.txt"));
    }

    /// A scaffold inside an existing repository keeps its `.gitignore` (the enclosing one knows
    /// nothing of `build/` here) and leaves the workflow out: GitHub reads `.github/` at the
    /// repository root only, so the README stops listing it too.
    #[test]
    fn a_nested_scaffold_keeps_gitignore_without_a_workflow() {
        let deps = Deps::Git(None);
        let spec = AppSpec {
            repl: Repl::new("demo-app", Some("dev.example.demoapp")),
            title: "Demo App".to_string(),
            deps: &deps,
            targets: vec!["macos-appkit".to_string(), "harmony-arkui".to_string()],
            template: None,
            no_website: false,
            github: true,
            nested: true,
            locales: Vec::new(),
            icon_seed: None,
        };
        let rendered = render_app(&spec, None).expect("renders");
        let paths: Vec<&str> = rendered.iter().map(|(p, _)| p.as_str()).collect();
        assert!(paths.contains(&".gitignore"), "{paths:?}");
        assert!(
            !paths.iter().any(|p| p.starts_with("platform/harmony/")),
            "{paths:?}"
        );
        assert!(
            !paths.iter().any(|p| p.starts_with(".github/")),
            "{paths:?}"
        );
        let (_, readme) = rendered
            .iter()
            .find(|(p, _)| p == "README.md")
            .expect("README");
        let readme = String::from_utf8_lossy(readme);
        assert!(!readme.contains(".github/workflows/ci.yml"), "{readme}");
    }

    /// The scaffolded workflow follows the app's dependency source and target list: a release
    /// pin installs that CLI, web-dom among the targets turns the Pages deploy on.
    #[test]
    fn scaffolded_ci_follows_the_dep_source_and_the_targets() {
        let repl = Repl::new("demo-app", Some("dev.example.demoapp"));
        let targets = vec!["ios-uikit".to_string(), "web-dom".to_string()];
        let cases: [(Deps, &str); 4] = [
            (Deps::Version("0.4.0".into()), "0.4.0"),
            (Deps::Git(Some(DaySource::Branch("next".into()))), "next"),
            (Deps::Git(Some(DaySource::Release("0.3.1".into()))), "0.3.1"),
            (Deps::Local("/tmp/day".into()), "main"),
        ];
        for (deps, version) in cases {
            let ctx = template_context(&repl, "Demo App".to_string(), &deps, &targets);
            assert_eq!(ctx["day_ci_version"], version, "{deps:?}");
            assert_eq!(ctx["deploy_web"], "true");
            assert_eq!(ctx["targets_list"], "ios-uikit, web-dom");
        }
        let files = crate::template::filter_for_targets(crate::template::builtin_app(), &targets);
        let published = Deps::Version("0.4.0".into());
        let ctx = template_context(&repl, "Demo App".to_string(), &published, &targets);
        let rendered = crate::template::render(&files, &ctx).expect("builtin template renders");
        let (_, ci) = rendered
            .iter()
            .find(|(p, _)| p == ".github/workflows/ci.yml")
            .expect("the workflow is scaffolded");
        let ci = String::from_utf8_lossy(ci);
        assert!(ci.contains("\n      targets: all\n"), "{ci}");
        assert!(ci.contains("deploy-web: true"), "{ci}");
        // An app on the published crates leaves the CLI to the workflow: no version line, and
        // none of the blank space a skipped block could leave behind.
        assert!(!ci.contains("day-version"), "{ci}");
        assert!(
            ci.contains("\n      targets: all\n      # Which day to build against"),
            "{ci}"
        );
        // A pinned app names its version.
        let pinned = Deps::Git(Some(DaySource::Release("0.3.1".into())));
        let ctx = template_context(&repl, "Demo App".to_string(), &pinned, &targets);
        let rendered = crate::template::render(&files, &ctx).expect("builtin template renders");
        let (_, ci) = rendered
            .iter()
            .find(|(p, _)| p == ".github/workflows/ci.yml")
            .expect("the workflow is scaffolded");
        let ci = String::from_utf8_lossy(ci);
        assert!(ci.contains("\n      day-version: \"0.3.1\"\n"), "{ci}");
        // …and builds the revision its git dependency pins, not main or a release.
        assert!(ci.contains("\n      day-deps: locked\n"), "{ci}");
        assert!(!ci.contains("inputs.day-main &&"), "{ci}");
    }

    /// A piece's demo is the app template rendered through `render_app`, the path `day new app`
    /// takes, then cut to one page: the manifests and host projects stay, the starter's own files
    /// go, and the page, strings, and walkthrough use the piece.
    #[test]
    fn piece_demo_is_the_app_template_cut_to_one_page() {
        let piece = Repl::new("day-piece-chip", Some("dev.example.daypiecechip"));
        let deps = Deps::Git(None);
        for toolkits in [Vec::new(), vec!["appkit".to_string()]] {
            let demo = PieceDemo {
                piece: &piece,
                toolkits: &toolkits,
            };
            let app = demo.app(&deps);
            let rendered = render_app(&app, Some(&demo)).expect("the demo renders");
            let text = |path: &str| -> String {
                let (_, bytes) = rendered
                    .iter()
                    .find(|(p, _)| p == path)
                    .unwrap_or_else(|| panic!("{path} missing from the demo"));
                String::from_utf8_lossy(bytes).into_owned()
            };

            for (path, _) in &rendered {
                let starter = path.starts_with("src/pages/")
                    || path == "src/model.rs"
                    || path == "AGENTS.md"
                    || path.starts_with(".vscode/")
                    || path.starts_with(".github/")
                    || path.starts_with("store/")
                    || path.starts_with("website/")
                    || path.starts_with("resource/images/")
                    || path.starts_with("resource/vectors/");
                assert!(!starter, "the starter's {path} is in the demo");
            }
            assert!(text("build.rs").contains("prebuild_project"));
            assert_ne!(text("resource/icons/icon.svg"), "");
            assert_ne!(text("src/main.rs"), "");

            let cargo = text("Cargo.toml");
            assert!(cargo.contains("name = \"day-piece-chip-demo\""), "{cargo}");
            assert!(
                cargo.contains("day-piece-chip = { version = \"0.*\", path = \"..\" }"),
                "{cargo}"
            );
            for starter_dep in ["serde", "model", "day-piece-settings"] {
                assert!(!cargo.contains(starter_dep), "{starter_dep} in {cargo}");
            }
            let gitignore = text(".gitignore");
            assert!(gitignore.lines().any(|l| l == "Cargo.lock"), "{gitignore}");
            assert!(!gitignore.contains("# Not Cargo.lock"), "{gitignore}");

            let day_toml = text("Day.toml");
            assert!(
                day_toml.contains("id = \"dev.example.daypiecechip.demo\""),
                "{day_toml}"
            );
            assert!(
                day_toml.contains("title = \"Day Piece Chip Demo\""),
                "{day_toml}"
            );

            let lib = text("src/lib.rs");
            assert!(lib.contains("day_piece_chip::day_piece_chip("), "{lib}");
            for demo_file in [
                "README.md",
                "src/lib.rs",
                "resource/locales/en/app.ftl",
                "dayscript/demo.yaml",
            ] {
                let body = text(demo_file);
                assert!(
                    !body.contains("__") && !body.contains("{{"),
                    "unexpanded placeholder in {demo_file}:\n{body}"
                );
            }

            if toolkits.is_empty() {
                // A composite piece renders wherever Day does, so its demo declares every target.
                for t in crate::targets::TARGETS {
                    assert!(
                        day_toml.contains(&format!("\"{}\"", t.name)),
                        "{} missing from {day_toml}",
                        t.name
                    );
                }
                assert!(text("resource/locales/en/app.ftl").contains("demo_text ="));
            } else {
                // A native piece's demo declares only the targets the piece has a renderer for.
                assert!(day_toml.contains("\"macos-appkit\""), "{day_toml}");
                assert!(!day_toml.contains("\"ios-uikit\""), "{day_toml}");
                assert!(
                    rendered
                        .iter()
                        .any(|(p, _)| p.starts_with("platform/macos/"))
                );
                assert!(!rendered.iter().any(|(p, _)| p.starts_with("platform/ios/")));
                assert!(text("dayscript/demo.yaml").contains("input: { id: demo_piece"));
            }
        }
    }

    /// Both Windows targets share one renderer. A second `winui` glue module used to make
    /// either scaffold fail to compile, even when building without a native backend.
    #[test]
    fn windows_piece_scaffolds_share_xaml_glue() {
        let r = Repl::new("day-piece-field", None);
        for requested in ["xaml", "winui", "xaml,winui", "winui,xaml"] {
            let toolkits = parse_toolkits(requested).unwrap();
            let files = native_piece_files(&r, &Deps::Git(None), &toolkits, true);
            let text = |path: &str| -> &str { &files.iter().find(|(p, _)| p == path).unwrap().1 };
            assert!(text("src/lib.rs").contains("day_pieces::glue_modules!(xaml);"));
            let manifest: toml::Value = toml::from_str(text("Cargo.toml")).unwrap();
            let winui = manifest["features"]["winui"].as_array().unwrap();
            for feature in [
                "xaml",
                "day-toolkit-winui/winui",
                "day-toolkit-xaml-sys/winui",
            ] {
                assert!(winui.iter().any(|value| value.as_str() == Some(feature)));
            }
            assert_ne!(text("src/lib-xaml.rs"), "");
            assert!(text("src/lib-xaml-shim.cpp").contains("#ifdef DAY_WINUI"));
            assert!(!files.iter().any(|(p, _)| p == "src/lib-winui.rs"));
        }
    }

    /// `--java-in-src` moves a native piece's Android factory beside its Rust arms and names that
    /// one file in the metadata; without the flag the factory keeps its platform/ source tree.
    #[test]
    fn java_in_src_writes_the_factory_beside_the_rust_arms() {
        let r = Repl::new("day-piece-field", Some("dev.example.daypiecefield"));
        let toolkits = vec!["material".to_string()];
        let deps = Deps::Git(None);
        let paths = |files: &[(String, String)]| -> Vec<String> {
            files.iter().map(|(p, _)| p.clone()).collect()
        };
        let cargo = |files: &[(String, String)]| -> String {
            files
                .iter()
                .find(|(p, _)| p == "Cargo.toml")
                .map_or_default(|(_, t)| t.clone())
        };

        let in_src = native_piece_files(&r, &deps, &toolkits, true);
        assert!(
            paths(&in_src).contains(&"src/DayDayPieceField.java".to_string()),
            "{:?}",
            paths(&in_src)
        );
        assert!(
            !paths(&in_src).iter().any(|p| p.starts_with("platform/")),
            "{:?}",
            paths(&in_src)
        );
        assert!(
            cargo(&in_src).contains("java = [\"src/DayDayPieceField.java\"]"),
            "{}",
            cargo(&in_src)
        );

        let in_platform = native_piece_files(&r, &deps, &toolkits, false);
        assert!(
            paths(&in_platform).contains(
                &"platform/android/java/dev/example/daypiecefield/DayDayPieceField.java"
                    .to_string()
            ),
            "{:?}",
            paths(&in_platform)
        );
        assert!(cargo(&in_platform).contains("java = [\"platform/android/java\"]"));
    }

    /// A part's Android shim lands beside its Rust by default, named after its public class, and
    /// the metadata names that one file; `java_in_src = false` keeps the platform/ source tree.
    #[test]
    #[expect(
        clippy::case_sensitive_file_extension_comparisons,
        reason = "the scaffold writes Java sources with a lowercase `.java` extension"
    )]
    fn part_java_in_src_writes_the_shim_beside_the_rust() {
        let r = Repl::new("day-part-gauge", Some("dev.example.daypartgauge"));
        let platforms = vec!["android".to_string(), "linux".to_string()];
        let deps = Deps::Git(None);
        let find = |files: &[(String, String)], path: &str| -> Option<String> {
            files
                .iter()
                .find(|(p, _)| p == path)
                .map(|(_, t)| t.clone())
        };

        let in_src = part_files(&r, &deps, &platforms, true);
        let java = find(&in_src, "src/DayDayPartGauge.java").expect("the shim beside the Rust");
        assert!(
            java.contains("public final class DayDayPartGauge"),
            "{java}"
        );
        assert!(!in_src.iter().any(|(p, _)| p.starts_with("platform/")));
        let cargo = find(&in_src, "Cargo.toml").expect("Cargo.toml");
        assert!(
            cargo.contains("java = [\"src/DayDayPartGauge.java\"]"),
            "{cargo}"
        );

        let in_platform = part_files(&r, &deps, &platforms, false);
        assert!(
            find(
                &in_platform,
                "platform/android/java/dev/example/daypartgauge/DayDayPartGauge.java"
            )
            .is_some()
        );
        assert!(
            find(&in_platform, "Cargo.toml")
                .expect("Cargo.toml")
                .contains("java = [\"platform/android/java\"]")
        );

        // Without Android there is no shim to place, whichever way the flag points.
        let linux_only = part_files(&r, &deps, &["linux".to_string()], true);
        assert!(!linux_only.iter().any(|(p, _)| p.ends_with(".java")));
    }
}
