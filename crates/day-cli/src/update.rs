// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

//! Newer versions of the CLI: the background notice and `day upgrade`.
//!
//! The notice is a best-effort "is there a newer day-cli on crates.io?" check. [`spawn`] kicks off the crates.io query on a background thread the moment the CLI starts, so it
//! runs concurrently with whatever command the user asked for. [`finish`] is called right before
//! the process exits: it polls the result without blocking. If the reply already landed (i.e. the
//! command took long enough) and a newer stable release exists, it prints a one-line yellow nudge;
//! if the reply isn't back yet it just returns, and the detached worker thread is torn down by
//! process exit. So the check never delays the CLI: a slow command absorbs it at no extra cost, a
//! fast one skips it.
//!
//! Silent (and makes no network call) on debug builds, when the `DAY_NO_UPDATE_CHECK` env var is
//! set (the opt-out for anyone who wants day to stay offline, since this is the only call it makes
//! unasked), and whenever `spawn` is called with `enabled = false` (`day upgrade`, the build-system
//! plumbing callbacks and `--format json` machine output opt out; see `cli::run`).
//!
//! [`upgrade`] replaces the running CLI the way it was installed, which [`find_install`] reads from
//! the record `cargo install` keeps in its install root. An installation it does not recognize is
//! left alone and explained. Each further way to install day is one more [`Source`].

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::Receiver;
use std::time::Duration;

use crate::cli::CliError;
use crate::ops::{run_capture_within, status};
use crate::term::WARN;

/// The version of this binary.
const CURRENT: &str = env!("CARGO_PKG_VERSION");

/// Set this env var (to any non-empty value) to skip the background update check, the only network
/// call day makes unasked. Follows the `NO_COLOR` convention: present + non-empty ⇒ disabled.
const DISABLE_ENV: &str = "DAY_NO_UPDATE_CHECK";

/// The crates.io metadata endpoint returns `{ "crate": { "max_stable_version": "x.y.z", … }, … }`.
#[derive(serde::Deserialize)]
struct CratesResp {
    #[serde(rename = "crate")]
    krate: CrateInfo,
}
#[derive(serde::Deserialize)]
struct CrateInfo {
    /// Newest non-prerelease, non-yanked version: exactly what a `cargo install day-cli` would pick.
    max_stable_version: Option<String>,
}

/// Start the background crates.io check, returning a channel [`finish`] polls at exit. Returns
/// `None` (nothing is checked or spawned, so no network call at all) on debug builds, when
/// `DAY_NO_UPDATE_CHECK` is set, or when `enabled` is false.
pub fn spawn(enabled: bool) -> Option<Receiver<String>> {
    // Presence (non-empty) opts out, the NO_COLOR convention.
    let opted_out = std::env::var_os(DISABLE_ENV).is_some_and(|v| !v.is_empty());
    if cfg!(debug_assertions) || !enabled || opted_out {
        return None;
    }
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        if let Some(latest) = fetch_latest() {
            // Ignore a send error: the receiver being gone means the process is already exiting.
            let _ = tx.send(latest);
        }
    });
    Some(rx)
}

/// Poll the check without blocking. If the crates.io reply already arrived and names a newer stable
/// release than this build, print a yellow update nudge to stderr. Called just before the CLI exits.
pub fn finish(rx: Option<Receiver<String>>) {
    // No check was started, or the reply hasn't arrived yet (`try_recv` never blocks) → nothing to do.
    let Some(rx) = rx else { return };
    let Ok(latest) = rx.try_recv() else { return };

    if is_newer(&latest, CURRENT) {
        eprintln!(
            "{WARN}A new release of day-cli is available: {CURRENT} → {latest}. \
             Update with `day upgrade`.{WARN:#}"
        );
    }
}

/// GET the crate metadata from crates.io with a descriptive User-Agent (crates.io rejects generic
/// ones), returning its newest stable version. Any failure (offline, timeout, 404 before the crate is
/// published, malformed JSON) yields `None`; the check is best-effort and never surfaces errors.
///
/// Also the resolver behind [`upgrade`] and `--day-version latest` (`new::DaySource::parse`), where
/// a `None` is reported: there the answer decides what gets built, so guessing would be worse than
/// failing.
pub fn fetch_latest() -> Option<String> {
    let ua = format!(
        "day-cli/{} ({}; {}; +{})",
        CURRENT,
        std::env::consts::OS,
        std::env::consts::ARCH,
        env!("CARGO_PKG_REPOSITORY"),
    );
    let body = ureq::get("https://crates.io/api/v1/crates/day-cli")
        .header("User-Agent", &ua)
        .config()
        .timeout_global(Some(std::time::Duration::from_secs(5)))
        .build()
        .call()
        .ok()?
        .into_body()
        .read_to_string()
        .ok()?;
    serde_json::from_str::<CratesResp>(&body)
        .ok()?
        .krate
        .max_stable_version
}

/// `latest > current`, comparing only the numeric `major.minor.patch` core (crates.io's stable
/// version carries no pre-release/build suffix). Unparseable input compares as "not newer".
fn is_newer(latest: &str, current: &str) -> bool {
    match (parse(latest), parse(current)) {
        (Some(l), Some(c)) => l > c,
        _ => false,
    }
}

fn parse(v: &str) -> Option<(u64, u64, u64)> {
    let core = v.split(['-', '+']).next().unwrap_or(v);
    let mut parts = core.split('.');
    let major = parts.next()?.trim().parse().ok()?;
    let minor = parts.next()?.trim().parse().ok()?;
    let patch = parts.next()?.trim().parse().ok()?;
    Some((major, minor, patch))
}

// --- `day upgrade` -------------------------------------------------------------------------------

/// The command that moves any installation onto the newest release, for the messages about one
/// `day upgrade` leaves alone.
const REINSTALL: &str = "cargo install day-cli --force";

/// Where a `cargo install` gets day from.
#[derive(Debug, PartialEq, Eq)]
enum Source {
    /// The newest release on crates.io.
    Release,
    /// A branch of a git repository (`None`: its default branch), and the commit installed from it.
    Git {
        url: String,
        branch: Option<String>,
        commit: String,
    },
}

/// `day upgrade`: replace this CLI with the newest version from the place it was installed from.
/// `check` reports what is available and installs nothing.
pub fn upgrade(check: bool, json: bool) -> Result<i32, CliError> {
    let exe = std::env::current_exe()
        .map_err(|e| CliError::env(format!("locating this day binary: {e}")))?;
    let (root, source) = find_install(&exe, CURRENT).map_err(CliError::env)?;
    let (from, to) = source.versions().map_err(CliError::env)?;
    let available = match source {
        Source::Release => is_newer(&to, &from),
        Source::Git { .. } => from != to,
    };
    let report = |upgraded: bool| {
        println!(
            "{}",
            serde_json::json!({
                "event": "result", "command": "upgrade", "ok": true,
                "installed": from, "latest": to, "available": available, "upgraded": upgraded,
            })
        );
    };

    if check || !available {
        if json {
            report(false);
        } else if available {
            println!("day {to} is available; this is {from}. Run `day upgrade` to install it.");
        } else {
            println!("day {from} is up to date");
        }
        return Ok(0);
    }

    let args = source.install_args(&root);
    status("Upgrading", &format!("day {from} → {to}"));
    status("Running", &display_command(&args));
    if cfg!(windows) {
        free_running_exe(&root.join("bin").join("day.exe")).map_err(CliError::env)?;
    }
    // Run from the install root: rustup picks a toolchain from the working directory, and an app's
    // `rust-toolchain.toml` says nothing about the one that should build the CLI.
    let built = Command::new("cargo")
        .args(&args)
        .current_dir(&root)
        .status()
        .map_err(|e| {
            CliError::env(format!(
                "could not run cargo: {e}. `day upgrade` needs the Rust toolchain that installed day"
            ))
        })?;
    if !built.success() {
        return Err(CliError::build(format!(
            "cargo install failed, so day {from} is still installed; see the output above"
        )));
    }
    // Cargo also succeeds when it decides there is nothing to do.
    if !source.replaced_in(&root) {
        return Err(CliError::build(format!(
            "cargo finished without installing day {to}, so day {from} is still installed"
        )));
    }
    status("Upgraded", &format!("day {from} → {to}"));
    status(
        "Note",
        "an app keeps the Day version in its Cargo.lock; run `cargo update` in the app to move it",
    );
    if json {
        report(true);
    }
    Ok(0)
}

impl Source {
    /// Read a source as cargo records it, such as `git+https://host/day?branch=main#<commit>`.
    /// The error completes the sentence "this day was installed from …".
    fn parse(recorded: &str) -> Result<Source, String> {
        if matches!(
            recorded,
            "registry+https://github.com/rust-lang/crates.io-index"
                | "sparse+https://index.crates.io/"
        ) {
            return Ok(Source::Release);
        }
        let git = recorded
            .strip_prefix("git+")
            .and_then(|rest| rest.rsplit_once('#'));
        let Some((repository, commit)) = git else {
            return Err(match recorded.strip_prefix("path+") {
                Some(path) => format!(
                    "the checkout at {path}. Update the checkout and install it again, or switch \
                     to the newest release with `{REINSTALL}`"
                ),
                None => format!(
                    "{recorded}, which `day upgrade` cannot check for a newer version. Update it \
                     from there, or switch to the newest crates.io release with `{REINSTALL}`"
                ),
            });
        };
        let (url, reference) = repository.split_once('?').unwrap_or((repository, ""));
        let branch = match reference.split_once('=') {
            None => None,
            Some(("branch", name)) => Some(name.to_string()),
            Some((kind, name)) => {
                let kind = if kind == "rev" { "commit" } else { kind };
                return Err(format!(
                    "the {kind} {name} of {url}, which stays at one version. Install another \
                     {kind} the same way, or switch to the newest release with `{REINSTALL}`"
                ));
            }
        };
        Ok(Source::Git {
            url: url.to_string(),
            branch,
            commit: commit.to_string(),
        })
    }

    /// The installed version and the newest one, as shown to the user.
    fn versions(&self) -> Result<(String, String), String> {
        match self {
            Source::Release => {
                let latest = fetch_latest()
                    .ok_or("could not read the newest day-cli release from crates.io")?;
                Ok((CURRENT.to_string(), latest))
            }
            Source::Git {
                url,
                branch,
                commit,
            } => {
                let name = branch.as_deref().unwrap_or("default branch");
                let label =
                    |commit: &str| format!("{name} ({})", commit.get(..8).unwrap_or(commit));
                Ok((
                    label(commit),
                    label(&newest_commit(url, branch.as_deref())?),
                ))
            }
        }
    }

    /// The `cargo` arguments that install the newest version from this source into `root`.
    fn install_args(&self, root: &Path) -> Vec<OsString> {
        let mut args: Vec<OsString> = vec!["install".into()];
        if let Source::Git { url, branch, .. } = self {
            args.extend(["--git".into(), url.into()]);
            if let Some(branch) = branch {
                args.extend(["--branch".into(), branch.into()]);
            }
        }
        // `--locked`: the dependency versions this day was released (or committed) with.
        args.extend([
            "day-cli".into(),
            "--locked".into(),
            "--root".into(),
            root.into(),
        ]);
        args
    }

    /// Whether `root` now holds something newer than this source describes.
    fn replaced_in(&self, root: &Path) -> bool {
        let Some((version, source)) = recorded(root) else {
            return false;
        };
        match (self, Source::parse(&source)) {
            (Source::Release, Ok(Source::Release)) => is_newer(&version, CURRENT),
            (Source::Git { commit: old, .. }, Ok(Source::Git { commit: new, .. })) => *old != new,
            _ => false,
        }
    }
}

/// The install root and source of the day binary at `exe`, whose version is `version`. The error
/// says what was found instead and how to update that.
fn find_install(exe: &Path, version: &str) -> Result<(PathBuf, Source), String> {
    // As invoked, then with symlinks resolved: a link to `~/.cargo/bin/day` can sit in a `bin` that
    // cargo knows nothing about, and the install root itself can be reached through one.
    let resolved = std::fs::canonicalize(exe).map(crate::meta::strip_verbatim);
    let paths = [Some(exe.to_path_buf()), resolved.ok()];
    let found = paths.iter().flatten().find_map(|path| {
        // `cargo install` always writes to `<root>/bin`.
        let bin = path.parent().filter(|dir| dir.ends_with("bin"))?;
        let root = bin.parent()?;
        recorded(root).map(|(version, source)| (root.to_path_buf(), version, source))
    });
    let Some((root, recorded_version, source)) = found else {
        // Cargo writes `.rustc_info.json` at the top of a target directory, which holds the binary
        // at `<profile>/day` or `<triple>/<profile>/day`.
        let target = exe
            .ancestors()
            .skip(2)
            .take(2)
            .find(|dir| dir.join(".rustc_info.json").is_file());
        return Err(match target {
            Some(dir) => format!(
                "this day was built from source in {}. Update the source and build it again, or \
                 install the newest release with `{REINSTALL}`",
                dir.display()
            ),
            None => format!(
                "cargo has no record of installing {}. Update day the way you installed it, or \
                 switch to a cargo install with `{REINSTALL}`",
                exe.display()
            ),
        });
    };
    // Another installer can overwrite the binary without touching cargo's record.
    if recorded_version != version {
        return Err(format!(
            "cargo recorded day {recorded_version} in {}, but this is day {version}, so something \
             else installed it. Update it the same way, or switch to a cargo install with \
             `{REINSTALL}`",
            root.display()
        ));
    }
    let source =
        Source::parse(&source).map_err(|from| format!("this day was installed from {from}"))?;
    Ok((root, source))
}

/// The version and source `cargo install` recorded for the `day` binary in `root`. Cargo keys each
/// entry of `.crates2.json` as `<package> <version> (<source>)` and lists the binaries it owns. An
/// install that failed while replacing day leaves an entry for the new version that owns none.
fn recorded(root: &Path) -> Option<(String, String)> {
    let text = std::fs::read_to_string(root.join(".crates2.json")).ok()?;
    let record: serde_json::Value = serde_json::from_str(&text).ok()?;
    let installs = record.get("installs")?.as_object()?;
    installs.iter().find_map(|(key, install)| {
        let (version, source) = key.strip_prefix("day-cli ")?.split_once(' ')?;
        let source = source.strip_prefix('(')?.strip_suffix(')')?;
        let owns_day = install
            .get("bins")?
            .as_array()?
            .iter()
            .any(|bin| matches!(bin.as_str(), Some("day" | "day.exe")));
        owns_day.then(|| (version.to_string(), source.to_string()))
    })
}

/// The commit `branch` of `url` points at now; `None` asks for the default branch.
fn newest_commit(url: &str, branch: Option<&str>) -> Result<String, String> {
    let name = branch.map_or_else(|| "HEAD".to_string(), |b| format!("refs/heads/{b}"));
    let mut cmd = Command::new("git");
    cmd.args(["ls-remote", url, &name])
        .env("GIT_TERMINAL_PROMPT", "0");
    let out = run_capture_within(&mut cmd, "git ls-remote", Duration::from_secs(30))?;
    if !out.status.success() {
        return Err(format!(
            "could not read {name} from {url}: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    // `<commit>\t<ref>` per match, and nothing at all for a branch that is gone.
    String::from_utf8_lossy(&out.stdout)
        .split_whitespace()
        .next()
        .map(str::to_string)
        .ok_or_else(|| format!("{url} no longer has {name}"))
}

/// `cargo` and its arguments as they would be typed.
fn display_command(args: &[OsString]) -> String {
    let mut line = String::from("cargo");
    for arg in args {
        let arg = arg.to_string_lossy();
        line.push(' ');
        if arg.contains(char::is_whitespace) {
            line.push('"');
            line.push_str(&arg);
            line.push('"');
        } else {
            line.push_str(&arg);
        }
    }
    line
}

/// Where [`free_running_exe`] puts the running binary.
fn set_aside_path(exe: &Path) -> PathBuf {
    let mut name = exe.as_os_str().to_owned();
    name.push(".upgrade-old");
    PathBuf::from(name)
}

/// Windows refuses to overwrite a running executable but does let it be renamed. Move it aside and
/// leave a copy under its name: cargo can replace the copy, `day` keeps working in other terminals
/// while cargo builds, and a failed build leaves the same version installed.
fn free_running_exe(exe: &Path) -> Result<(), String> {
    let aside = set_aside_path(exe);
    std::fs::rename(exe, &aside).map_err(|e| {
        format!(
            "could not rename {} to replace it: {e}. If a `day` started before the last upgrade \
             is still running, close it and try again",
            exe.display()
        )
    })?;
    std::fs::copy(&aside, exe).map_err(|e| {
        // Put the original back, so the command the user has keeps working.
        let restored = std::fs::rename(&aside, exe);
        let left = match restored {
            Ok(()) => String::new(),
            Err(_) => format!(" (day is now at {})", aside.display()),
        };
        format!("could not copy {}: {e}{left}", exe.display())
    })?;
    Ok(())
}

/// Delete the binary an earlier upgrade set aside, which could not be deleted while it ran. Fails
/// without a word while that process is still going; a later run of day gets it.
pub fn remove_set_aside() {
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::fs::remove_file(set_aside_path(&exe));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_semver_core() {
        assert_eq!(parse("0.0.5"), Some((0, 0, 5)));
        assert_eq!(parse("1.2.3-alpha.1"), Some((1, 2, 3)));
        assert_eq!(parse("2.0.0+build.7"), Some((2, 0, 0)));
        assert_eq!(parse("nonsense"), None);
        assert_eq!(parse("1.2"), None);
    }

    #[test]
    fn newer_only_when_strictly_greater() {
        assert!(is_newer("0.1.0", "0.0.9"));
        assert!(is_newer("1.0.0", "0.9.9"));
        assert!(is_newer("0.0.6", "0.0.5"));
        assert!(!is_newer("0.0.5", "0.0.5")); // equal → no nudge
        assert!(!is_newer("0.0.4", "0.0.5")); // older on crates.io (e.g. a git build) → no nudge
        assert!(!is_newer("garbage", "0.0.5")); // unparseable → no nudge
    }

    const CRATES_IO: &str = "registry+https://github.com/rust-lang/crates.io-index";

    /// An install root holding a `day` and the record cargo would keep for it.
    struct Root(PathBuf);

    impl Root {
        fn new(name: &str, record: Option<&str>) -> Root {
            let dir =
                std::env::temp_dir().join(format!("day-upgrade-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(dir.join("bin")).expect("mkdir");
            // Resolved, so a symlinked temp dir (macOS) compares equal after canonicalize.
            let dir = crate::meta::strip_verbatim(std::fs::canonicalize(dir).expect("resolve"));
            std::fs::write(dir.join("bin/day"), "day").expect("day");
            if let Some(package) = record {
                let record = serde_json::json!({"installs": {
                    "cargo-deny 0.20.2 (registry+https://github.com/rust-lang/crates.io-index)": {},
                    package: {"bins": ["day"]},
                }});
                std::fs::write(dir.join(".crates2.json"), record.to_string()).expect("record");
            }
            Root(dir)
        }

        fn day(&self) -> PathBuf {
            self.0.join("bin/day")
        }
    }

    impl Drop for Root {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn args(source: &Source) -> String {
        display_command(&source.install_args(Path::new("/r")))
    }

    #[test]
    fn a_release_is_upgraded_from_crates_io_in_its_own_root() {
        let root = Root::new("release", Some(&format!("day-cli 0.8.8 ({CRATES_IO})")));
        let (found, source) = find_install(&root.day(), "0.8.8").expect("recognized");
        assert_eq!((found, &source), (root.0.clone(), &Source::Release));
        assert_eq!(args(&source), "cargo install day-cli --locked --root /r");
    }

    #[test]
    fn a_branch_is_upgraded_from_the_same_branch() {
        let parse = |s: &str| Source::parse(s).expect("a branch");
        let branch = parse("git+https://github.com/daybrite/day?branch=feat/x#673c6fc1");
        assert_eq!(
            args(&branch),
            "cargo install --git https://github.com/daybrite/day --branch feat/x day-cli --locked \
             --root /r"
        );
        let default = parse("git+https://github.com/daybrite/day#673c6fc1");
        assert_eq!(
            args(&default),
            "cargo install --git https://github.com/daybrite/day day-cli --locked --root /r"
        );
    }

    #[test]
    fn a_pinned_or_local_source_is_explained() {
        for (source, says) in [
            ("git+https://h/day?tag=v0.8.8#673c6fc1", "the tag v0.8.8 of"),
            ("git+https://h/day?rev=673c6f#673c6fc1", "the commit 673c6f"),
            (
                "path+file:///src/day/crates/day-cli",
                "the checkout at file",
            ),
            ("registry+https://example.com/index", "registry+https://exa"),
        ] {
            let why = Source::parse(source).expect_err(source);
            assert!(why.starts_with(says) && why.contains(REINSTALL), "{why}");
        }
    }

    #[test]
    fn a_binary_cargo_did_not_install_is_left_alone() {
        let unknown = Root::new("unknown", None);
        let why = find_install(&unknown.day(), "0.8.8").expect_err("no record");
        assert!(why.contains("no record"), "{why}");

        // Another installer replaced the binary, and cargo still lists the version it built.
        let replaced = Root::new("replaced", Some(&format!("day-cli 0.8.7 ({CRATES_IO})")));
        let why = find_install(&replaced.day(), "0.8.8").expect_err("replaced");
        assert!(why.contains("recorded day 0.8.7"), "{why}");
    }

    #[test]
    fn a_checkouts_build_is_recognized() {
        let target = Root::new("target", None);
        std::fs::write(target.0.join(".rustc_info.json"), "{}").expect("info");
        for day in ["debug/day", "aarch64-apple-darwin/release/day"] {
            let why = find_install(&target.0.join(day), "0.8.8").expect_err("a build");
            assert!(why.starts_with("this day was built from source"), "{why}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_link_to_day_finds_the_install_behind_it() {
        let root = Root::new("linked", Some(&format!("day-cli 0.8.8 ({CRATES_IO})")));
        let link = Root::new("link", None);
        std::fs::remove_file(link.day()).expect("placeholder");
        std::os::unix::fs::symlink(root.day(), link.day()).expect("link");
        let (found, _) = find_install(&link.day(), "0.8.8").expect("recognized");
        assert_eq!(found, root.0);
    }

    #[test]
    fn success_requires_a_newer_record() {
        let release = |version: &str| format!("day-cli {version} ({CRATES_IO})");
        let same = Root::new("same", Some(&release(CURRENT)));
        assert!(!Source::Release.replaced_in(&same.0));
        let newer = Root::new("newer", Some(&release("9999.0.0")));
        assert!(Source::Release.replaced_in(&newer.0));

        let old = Source::parse("git+https://h/day?branch=main#aaa").expect("branch");
        let moved = Root::new(
            "moved",
            Some("day-cli 0.8.8 (git+https://h/day?branch=main#bbb)"),
        );
        assert!(old.replaced_in(&moved.0));
        let still = Root::new(
            "still",
            Some("day-cli 0.8.8 (git+https://h/day?branch=main#aaa)"),
        );
        assert!(!old.replaced_in(&still.0));
    }

    /// The record cargo leaves when Windows refuses to replace a running `day.exe`: the new version
    /// is listed, sorts first, and owns no binary.
    #[test]
    fn a_failed_replacement_still_reads_as_the_old_version() {
        let root = Root::new("half", None);
        let record = serde_json::json!({"installs": {
            format!("day-cli 0.8.10 ({CRATES_IO})"): {"bins": []},
            format!("day-cli 0.8.9 ({CRATES_IO})"): {"bins": ["day.exe"]},
        }});
        std::fs::write(root.0.join(".crates2.json"), record.to_string()).expect("record");
        let version = recorded(&root.0).map(|(version, _)| version);
        assert_eq!(version.as_deref(), Some("0.8.9"));
    }

    /// What Windows needs, checked everywhere: the original moves, and its name still runs day.
    #[test]
    fn a_running_binary_is_set_aside_and_copied_back() {
        let root = Root::new("aside", None);
        let day = root.day();
        for _ in 0..2 {
            free_running_exe(&day).expect("set aside, over an earlier leftover too");
            for path in [&day, &set_aside_path(&day)] {
                assert_eq!(std::fs::read_to_string(path).expect("a copy"), "day");
            }
        }
    }
}
