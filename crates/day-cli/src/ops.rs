// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

//! Build / launch operations. Desktop = cargo with per-(target, profile) `CARGO_TARGET_DIR`
//! (§16.5; parallel targets never contend on the cargo build-dir lock). Mobile pipelines
//! attach here at M5 (xcodebuild + simctl; gradle + adb).

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::cli::Profile;
use crate::meta::Project;
use crate::targets::{Target, TargetKind};
use crate::term::{HEADER, LOG_DEBUG, LOG_ERR, LOG_ERROR, LOG_INFO, LOG_OUT, LOG_TRACE, LOG_WARN};

pub struct BuildOutcome {
    pub target: &'static str,
    pub artifact: PathBuf,
    pub seconds: f64,
}

/// Where this run's compiled output goes: `<project>/build/day`, or the day-src's own subtree
/// under it when `--day-src` is in effect.
///
/// The separation is what makes an A/B comparison worth doing. Two day versions otherwise share one
/// cargo target directory and one product directory, so switching between them recompiles the whole
/// framework each way and the second build overwrites the first app's binary, which is the
/// comparison, gone. With a subtree each, switching is incremental and both apps exist at once.
///
/// Only compiled output moves. Staged resources, the generated xcconfig, and gradle's and hvigor's
/// own build directories stay on the shared path: they are cheap to regenerate, and duplicating
/// them would buy nothing.
pub(crate) fn build_root(project: &Project) -> PathBuf {
    let base = crate::patch::day_src_dir().unwrap_or_else(|| project.root.join("build/day"));
    // A flavor is a different app — its own id, its own features — so it gets its own subtree for
    // the same reason `--day-src` does: switching between them stays incremental, and both apps
    // exist at once instead of overwriting each other's binaries. The default flavor keeps the
    // plain path, so every existing tool, workflow and .gitignore still finds what it expects.
    match crate::flavor::active() {
        Some(name) => base.join("flavors").join(name),
        None => base,
    }
}

/// Where this run's *staged* output goes: `<project>/build/day`, plus the flavor's subtree.
///
/// The difference from [`build_root`] is `--day-src`, which moves compiled output and leaves
/// staged output where it is: staged files are cheap to regenerate and identical whichever day
/// built them. A flavor moves both, because its assets, its icons and its strings are different
/// files, and a run that staged the base app's over them would ship the wrong app.
pub(crate) fn staged_root(project: &Project) -> PathBuf {
    let base = project.root.join("build/day");
    match crate::flavor::active() {
        Some(name) => base.join("flavors").join(name),
        None => base,
    }
}

pub(crate) fn cargo_dir(project: &Project, target: &Target, profile: Profile) -> PathBuf {
    build_root(project)
        .join("cargo")
        .join(target.name)
        .join(profile.as_str())
}

/// Install the Rust standard library for each of `triples` this toolchain lacks, through
/// `rustup target add`, before a cross-compile that would otherwise stop at "can't find crate
/// for `core`" (a fresh install trying `day launch -t web-dom`, 2026-09). Said as a status
/// line, since it is a network install. A toolchain without rustup, a distribution's Rust
/// say, installs nothing here and is left to the build's own error, which names the target
/// and `day doctor`; a target already installed costs one `rustup target list`.
pub(crate) fn ensure_rust_targets(triples: &[&str]) -> Result<(), String> {
    let Ok(out) = Command::new("rustup")
        .args(["target", "list", "--installed"])
        .output()
    else {
        return Ok(());
    };
    if !out.status.success() {
        return Ok(());
    }
    let installed = String::from_utf8_lossy(&out.stdout);
    for triple in missing_rust_targets(&installed, triples) {
        status(
            "Installing",
            &format!("the {triple} Rust target (rustup target add {triple})"),
        );
        let st = Command::new("rustup")
            .args(["target", "add", &triple])
            .status()
            .map_err(|e| format!("rustup target add {triple}: {e}"))?;
        if !st.success() {
            return Err(format!(
                "rustup target add {triple} failed ({st}); install it yourself (`rustup target \
                 add {triple}`), then build again"
            ));
        }
    }
    Ok(())
}

/// The `wanted` triples absent from `rustup target list --installed`'s output.
pub(crate) fn missing_rust_targets(installed: &str, wanted: &[&str]) -> Vec<String> {
    wanted
        .iter()
        .filter(|t| !installed.lines().any(|l| l.trim() == **t))
        .map(std::string::ToString::to_string)
        .collect()
}

pub fn status(prefix: &str, msg: &str) {
    crate::progress::above(|| anstream::eprintln!("{HEADER}{prefix:>12}{HEADER:#} {msg}"));
}

/// `--verbose` (global flag): forward every sub-command's raw stdout/stderr to the terminal as it
/// runs, instead of capturing it and showing only day's own status lines (and the tool's output on
/// failure). Set once from the parsed flag in `cli::run`; read by the tool-runner helpers.
static VERBOSE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Record whether `--verbose` was passed (called once at startup).
pub fn set_verbose(on: bool) {
    VERBOSE.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// Whether `--verbose` is in effect; build tools consult this to decide whether to forward their
/// sub-commands' output.
pub fn verbose() -> bool {
    VERBOSE.load(std::sync::atomic::Ordering::Relaxed)
}

/// Variables that steer the dynamic loader or a toolkit's module loading. A snap-packaged host
/// (VS Code installed as a snap on Linux is the common one) points them into its own runtime
/// under `/snap/`, and a child that inherits them loads the snap's older libraries in place of the
/// system's: a Qt app then dies with `symbol lookup error: /snap/core20/.../libpthread.so.0:
/// undefined symbol: __libc_pthread_init`. Nothing `day` builds or launches wants those entries.
/// day-vscode's `snapEnvOverrides` (src/snapEnv.ts) mirrors this list for its debug sessions.
const SNAP_SCRUBBED_VARS: &[&str] = &[
    "LD_LIBRARY_PATH",
    "LD_PRELOAD",
    "LOCPATH",
    "GTK_PATH",
    "GTK_EXE_PREFIX",
    "GTK_IM_MODULE_FILE",
    "GIO_MODULE_DIR",
    "GDK_PIXBUF_MODULE_FILE",
    "GDK_PIXBUF_MODULEDIR",
    "GSETTINGS_SCHEMA_DIR",
    "QT_PLUGIN_PATH",
    "QT_QPA_PLATFORM_PLUGIN_PATH",
    "LIBGL_DRIVERS_PATH",
    "__EGL_VENDOR_LIBRARY_DIRS",
    "XDG_DATA_DIRS",
    "XDG_CONFIG_DIRS",
];

/// The suffix VS Code's snap launcher gives the saved, pre-snap value of each variable it
/// overrides (`GTK_PATH_VSCODE_SNAP_ORIG`, ...). VS Code's own terminals restore from them.
const SNAP_ORIG_SUFFIX: &str = "_VSCODE_SNAP_ORIG";

/// The edits that undo a snap host's environment: `(name, Some(value))` sets a variable,
/// `(name, None)` removes it. First every `<NAME>_VSCODE_SNAP_ORIG` is put back as `<NAME>` (an
/// empty saved value means the variable was unset) and the marker itself dropped; then any entry
/// under `/snap/` left in [`SNAP_SCRUBBED_VARS`] is removed, and a variable with no entries left
/// is removed whole. An environment without snap traces yields no edits, so this is a no-op
/// everywhere but under a snap host.
pub(crate) fn snap_env_edits(env: &BTreeMap<String, String>) -> Vec<(String, Option<String>)> {
    let mut env = env.clone();
    let mut edits = Vec::new();
    let origs: Vec<(String, String)> = env
        .iter()
        .filter_map(|(k, v)| Some((k.strip_suffix(SNAP_ORIG_SUFFIX)?.to_string(), v.clone())))
        .filter(|(name, _)| !name.is_empty())
        .collect();
    for (name, orig) in origs {
        env.remove(&format!("{name}{SNAP_ORIG_SUFFIX}"));
        edits.push((format!("{name}{SNAP_ORIG_SUFFIX}"), None));
        if orig.is_empty() {
            if env.remove(&name).is_some() {
                edits.push((name, None));
            }
        } else if env.get(&name) != Some(&orig) {
            env.insert(name.clone(), orig.clone());
            edits.push((name, Some(orig)));
        }
    }
    for name in SNAP_SCRUBBED_VARS {
        let Some(value) = env.get(*name) else {
            continue;
        };
        // ld.so takes LD_PRELOAD entries separated by spaces or colons; the rest are colon lists.
        let separators: &[char] = if *name == "LD_PRELOAD" {
            &[':', ' ']
        } else {
            &[':']
        };
        let entries: Vec<&str> = value.split(separators).filter(|e| !e.is_empty()).collect();
        if !entries.iter().any(|e| e.starts_with("/snap/")) {
            continue;
        }
        let kept: Vec<&str> = entries
            .into_iter()
            .filter(|e| !e.starts_with("/snap/"))
            .collect();
        let edit = (!kept.is_empty()).then(|| kept.join(":"));
        // A later edit to the same name (after an ORIG restore) supersedes the earlier one.
        edits.retain(|(n, _)| n != name);
        edits.push((name.to_string(), edit));
    }
    edits
}

/// Apply [`snap_env_edits`] to this process's own environment, so every tool and app `day` runs
/// inherits the host system's loader setup rather than a snap's. Returns the names changed.
///
/// Called first thing in `main`, before any thread exists.
pub fn scrub_snap_env() -> Vec<String> {
    let env: BTreeMap<String, String> = std::env::vars_os()
        .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
        .collect();
    let edits = snap_env_edits(&env);
    for (name, value) in &edits {
        // SAFETY: `main` calls this before spawning any thread, so nothing can read the
        // environment concurrently with these writes.
        unsafe {
            match value {
                Some(value) => std::env::set_var(name, value),
                None => std::env::remove_var(name),
            }
        }
    }
    edits
        .into_iter()
        .map(|(name, _)| name)
        .filter(|name| !name.ends_with(SNAP_ORIG_SUFFIX))
        .collect()
}

/// Whether this process runs in a CI job, by the variables CI services set. `CI` is the common
/// one (GitHub Actions, GitLab, Travis, Buildkite, Bitbucket and most others set it); `false`,
/// `0`, `no` or `off` in any case says "not CI" outright. For the services that don't set it
/// there are their own names: Azure Pipelines' `TF_BUILD`, Jenkins' `JENKINS_URL`, and
/// `TEAMCITY_VERSION`. Generic names such as `BUILD_NUMBER` are left out: developers export them
/// on their own machines too.
pub fn ci() -> bool {
    ci_in(|name| std::env::var(name).ok())
}

/// [`ci`] over the variables `var` reads.
fn ci_in(var: impl Fn(&str) -> Option<String>) -> bool {
    match var("CI").as_deref().map(str::trim) {
        Some(v)
            if ["false", "0", "no", "off"]
                .iter()
                .any(|n| v.eq_ignore_ascii_case(n)) =>
        {
            false
        }
        Some(v) if !v.is_empty() => true,
        _ => [
            "GITHUB_ACTIONS",
            "TF_BUILD",
            "JENKINS_URL",
            "TEAMCITY_VERSION",
            "GITLAB_CI",
            "BUILDKITE",
            "CIRCLECI",
        ]
        .into_iter()
        .any(|name| var(name).is_some_and(|v| !v.is_empty())),
    }
}

/// Whether this process runs inside a GitHub Actions job. The documented signal is
/// `GITHUB_ACTIONS=true`, set for every step of every runner. Shared by the commands that report
/// into a job (`day lint`'s findings, `day doctor verify`'s combo table).
pub fn github_actions() -> bool {
    std::env::var("GITHUB_ACTIONS").is_ok_and(|v| v == "true")
}

/// Escape a message for a `::warning::`/`::error::` workflow command: GitHub terminates the
/// command at a literal newline and treats `%` as the escape lead-in.
pub fn gha_escape(msg: &str) -> String {
    msg.replace('%', "%25")
        .replace('\r', "%0D")
        .replace('\n', "%0A")
}

/// Run `cmd` to completion, capturing its stdout and stderr. Under [`verbose`] each stream is also
/// forwarded verbatim to day's own logging stream (**stderr**) as it arrives, so a
/// sub-command's raw output streams live while the captured copy still feeds day's own failure
/// diagnostics (the `run_quiet`/`run_tool`/gradle/xcodebuild error text). Forwarding goes to stderr
/// (not stdout) for two reasons: it is where day already writes its status lines, and it keeps
/// stdout clean for `--format json`'s NDJSON result stream (raw tool bytes there would corrupt it).
/// Both pipes are drained concurrently; a tool that fills one while day only read the other would
/// deadlock.
///
/// The default (non-verbose) result is byte-identical to [`Command::output`], so callers that
/// filter on the captured `Output` are unaffected.
pub(crate) fn run_capture(cmd: &mut Command, what: &str) -> Result<std::process::Output, String> {
    fn tee(src: &mut impl Read, forward: bool) -> Vec<u8> {
        let mut collected = Vec::new();
        let mut chunk = [0u8; 8192];
        while let Ok(n) = src.read(&mut chunk) {
            if n == 0 {
                break;
            }
            if forward {
                let mut w = std::io::stderr().lock();
                let _ = w.write_all(&chunk[..n]);
                let _ = w.flush();
            }
            collected.extend_from_slice(&chunk[..n]);
        }
        collected
    }
    use std::io::{Read, Write};
    // stdin closed to match `Command::output`'s contract (a child reading stdin gets immediate EOF
    // rather than the parent's terminal); these tool calls never read it.
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| format!("{what}: {e}"))?;
    let forward = verbose();
    // piped just above, so both handles are always Some.
    let mut child_out = child.stdout.take().expect("stdout was piped");
    let mut child_err = child.stderr.take().expect("stderr was piped");
    // Byte-chunk tee (not line-based): forwards output verbatim, partial lines and `\r` progress
    // redraws included, so `--verbose` is unfiltered, and each chunk is flushed so it lands
    // live rather than sitting in a block buffer when the destination is a pipe.
    let out_reader = std::thread::spawn(move || tee(&mut child_out, forward));
    let stderr = tee(&mut child_err, forward);
    let stdout = out_reader.join().unwrap_or_default();
    let status = child.wait().map_err(|e| format!("{what}: {e}"))?;
    Ok(std::process::Output {
        status,
        stdout,
        stderr,
    })
}

/// Run a command to completion, giving up after `limit` and killing the child. `None` means it
/// never finished, or never started.
///
/// Device tooling is what this exists for. `adb`, `hdc` and `simctl` do not fail against a
/// device that has stopped answering; they wait for it, with no deadline of their own. So the
/// cleanup that follows a lost engine (force-stop the app, read the crash buffer) is exactly
/// where a run stops making progress, and a CI job then sits until its own timeout hours later,
/// having already printed the diagnosis it was asked for.
pub fn status_within(cmd: &mut Command, limit: Duration) -> Option<std::process::ExitStatus> {
    let mut child = cmd.spawn().ok()?;
    let deadline = Instant::now() + limit;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Some(status),
            Err(_) => return None,
            Ok(None) => {}
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        std::thread::sleep(POLL);
    }
}

/// [`status_within`] for a command whose output is wanted. The pipes are drained on their own
/// threads: a child that fills a pipe buffer would otherwise never exit, and the poll below
/// would wait out the whole limit for a command that had already said everything.
pub fn output_within(cmd: &mut Command, limit: Duration) -> Option<std::process::Output> {
    try_output_within(cmd, limit).ok().flatten()
}

/// Like `output_within`, but distinguish an elapsed deadline (`Ok(None)`) from a launch or wait error.
pub(crate) fn try_output_within(
    cmd: &mut Command,
    limit: Duration,
) -> std::io::Result<Option<std::process::Output>> {
    use std::io::Read;
    let mut child = cmd.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    let mut out = child.stdout.take().expect("stdout was piped");
    let mut err = child.stderr.take().expect("stderr was piped");
    let o = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = out.read_to_end(&mut buf);
        buf
    });
    let e = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = err.read_to_end(&mut buf);
        buf
    });
    let deadline = Instant::now() + limit;
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Ok(None);
        }
        std::thread::sleep(POLL);
    };
    Ok(Some(std::process::Output {
        status,
        stdout: o.join().unwrap_or_default(),
        stderr: e.join().unwrap_or_default(),
    }))
}

/// How often the two waits above look at the child. Short enough that a fast command is not
/// noticeably delayed, long enough that a slow one costs nothing to watch.
const POLL: Duration = Duration::from_millis(50);

/// Ceilings for the device-tool calls on the install/launch path. `adb`, `simctl`, `devicectl`
/// and `hdc` wait for an unresponsive device with no deadline of their own (the same wedge the
/// post-mortem paths above already guard against), so every install and launch call runs under
/// one of these. Generous because a cold emulator install takes minutes, never ten.
pub const INSTALL_TIMEOUT: Duration = Duration::from_secs(600);
pub const LAUNCH_TIMEOUT: Duration = Duration::from_secs(180);
/// gradle / hvigor assemble the whole app host project, and a first run downloads dependencies,
/// so the ceiling is an hour: far above any real build, far below a job timeout.
pub const BUILD_TIMEOUT: Duration = Duration::from_hours(1);

/// [`run_capture`] with a deadline: the child is killed when `limit` passes and the timeout is
/// reported as an error naming the tool, so a wedged device shows up in minutes instead of
/// holding the run until a job timeout does it.
pub(crate) fn run_capture_within(
    cmd: &mut Command,
    what: &str,
    limit: Duration,
) -> Result<std::process::Output, String> {
    run_capture_watched(cmd, what, Some(limit), None)
}

/// [`run_capture_within`] that also hands the tool's output to the live progress panel
/// ([`crate::progress`]) when `watch` is given. Each line and each `\r`-ended redraw frame goes to
/// [`crate::progress::read`]; the frames are left out of the captured output, which then reads
/// as the tool's log would without a terminal. `limit` is the deadline the same command has when
/// it runs unwatched, `None` for none: whether the panel is drawn changes the screen only.
pub(crate) fn run_capture_watched(
    cmd: &mut Command,
    what: &str,
    limit: Option<Duration>,
    watch: Option<crate::progress::Watch>,
) -> Result<std::process::Output, String> {
    fn tee(
        src: &mut impl Read,
        forward: bool,
        watch: Option<crate::progress::Watch>,
        stderr: bool,
    ) -> Vec<u8> {
        let mut collected = Vec::new();
        let mut chunk = [0u8; 8192];
        let mut splitter = crate::progress::Splitter::default();
        let keep = |text: &[u8], frame: bool, collected: &mut Vec<u8>| {
            if let Some(watch) = watch {
                crate::progress::read(watch, text, frame, stderr);
            }
            if !frame {
                collected.extend_from_slice(text);
                collected.push(b'\n');
            }
        };
        while let Ok(n) = src.read(&mut chunk) {
            if n == 0 {
                break;
            }
            if forward {
                let mut w = std::io::stderr().lock();
                let _ = w.write_all(&chunk[..n]);
                let _ = w.flush();
            }
            if watch.is_some() {
                splitter.feed(&chunk[..n], &mut |t, f| keep(t, f, &mut collected));
            } else {
                collected.extend_from_slice(&chunk[..n]);
            }
        }
        if watch.is_some() {
            splitter.finish(&mut |t, f| keep(t, f, &mut collected));
        }
        collected
    }
    use std::io::{Read, Write};
    if let Some(watch) = watch {
        crate::progress::prepare(cmd, watch);
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| format!("{what}: {e}"))?;
    let forward = verbose();
    // piped just above, so both handles are always Some.
    let mut child_out = child.stdout.take().expect("stdout was piped");
    let mut child_err = child.stderr.take().expect("stderr was piped");
    // The same byte-chunk tee as `run_capture`, on a thread per stream; killing the child
    // closes the pipes, which is what lets the reads (and the join below) finish.
    let out_reader = std::thread::spawn(move || tee(&mut child_out, forward, watch, false));
    let err_reader = std::thread::spawn(move || tee(&mut child_err, forward, watch, true));
    let deadline = limit.map(|limit| (Instant::now() + limit, limit));
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Err(e) => return Err(format!("{what}: {e}")),
            Ok(None) => {}
        }
        if let Some((deadline, limit)) = deadline
            && Instant::now() >= deadline
        {
            let _ = child.kill();
            let _ = child.wait();
            let _ = out_reader.join();
            let _ = err_reader.join();
            return Err(timeout_message(what, limit));
        }
        std::thread::sleep(POLL);
    };
    let output = std::process::Output {
        status,
        stdout: out_reader.join().unwrap_or_default(),
        stderr: err_reader.join().unwrap_or_default(),
    };
    if let Some(watch) = watch {
        crate::progress::finished(watch, status.success());
    }
    Ok(output)
}

/// The one wording for a tool that hit its deadline, naming the tool so the reader knows what
/// to go look at (usually a device that stopped answering).
pub(crate) fn timeout_message(what: &str, limit: Duration) -> String {
    format!(
        "{what} did not finish within {}s and was killed — the tool looks wedged; check the \
         device/emulator and run again",
        limit.as_secs()
    )
}

/// Whether an error came from [`timeout_message`]: the command was killed at its deadline rather
/// than failing, which is the one case a caller may sensibly retry.
pub(crate) fn is_timeout_message(error: &str) -> bool {
    error.contains("did not finish within")
}

/// The exit code to report for a finished child, with a signal death made visible.
///
/// `ExitStatus::code()` is `None` when a process was killed by a signal, and mapping that to 0
/// (which every call site here used to do) turned an app that aborted or segfaulted into a clean
/// exit: `day launch` returned success after a crash, and nothing downstream could tell that the
/// app had died badly. `128 + signo` is the shell's convention (SIGABRT ⇒ 134, SIGSEGV ⇒ 139).
pub fn exit_code_of(status: std::process::ExitStatus) -> i32 {
    if let Some(code) = status.code() {
        return code;
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(signo) = status.signal() {
            return 128 + signo;
        }
    }
    1
}

/// Whether an exit code says the process was killed by a fatal signal: a crash, not a quit.
pub fn died_on_signal(code: i32) -> bool {
    // 128 + {SIGILL, SIGABRT, SIGBUS(both spellings), SIGFPE, SIGSEGV, SIGSYS}
    matches!(code, 132 | 134 | 135 | 136 | 138 | 139 | 141)
}

/// Export the app identity (Day.toml `[app]`) to a cargo/build or launch command. day-piece-crash-reporter's
/// `build.rs` bakes these into the binary so crash reports carry id/version/build without
/// reading platform manifests at runtime (docs/break.md); on launch commands they double as the
/// runtime fallback for dev flows whose binary predates the vars.
/// `DAY_APP_TITLE` carries the target-resolved display name for `day_build::app_title()`.
pub fn apply_app_identity(cmd: &mut Command, project: &Project, target: &str) {
    for (k, v) in app_identity_env(project, target) {
        cmd.env(k, v);
    }
}

/// The same variables as a map, for callers that report an environment instead of spawning with
/// one (`desktop_launch_plan`, and `day build --format json` through it).
pub fn app_identity_env(project: &Project, target: &str) -> BTreeMap<String, OsString> {
    let mut env = BTreeMap::from([
        (
            "DAY_APP_ID".to_string(),
            project.manifest.app.id.clone().into(),
        ),
        (
            "DAY_APP_VERSION".to_string(),
            project.manifest.app.version.clone().into(),
        ),
        (
            "DAY_APP_BUILD".to_string(),
            project.manifest.app.build.to_string().into(),
        ),
    ]);
    env.insert(
        "DAY_APP_TITLE".to_string(),
        project.manifest.resolve(target).title.into(),
    );
    // The URL scheme a desktop launcher shortcut's command line links through
    // (`day_core::launch_link`, docs/deep-links.md): Windows jump lists are built at run time.
    env.insert(
        "DAY_APP_SCHEME".to_string(),
        project.manifest.resolve(target).scheme().into(),
    );
    // The app's tint (`[app] tint`, docs/color.md "The app tint"), which `day_core::app_tint`
    // reads: the toolkits whose theme is set at run time (GTK, Qt, WinUI, ArkUI) apply it from
    // there, and the ones whose theme is a build product (Android, Apple, web) get it generated.
    if let Some(tint) = project.manifest.resolve(target).tint {
        env.insert("DAY_APP_TINT".to_string(), tint.to_string().into());
    }
    // A menu-bar app (`[app.macos] dock = false`): the bundle says so with LSUIElement, and an
    // unbundled `day launch` binary, which has no Info.plist, hears it here (docs/status-item.md).
    if !project.manifest.resolve(target).dock {
        env.insert("DAY_MACOS_DOCK".to_string(), "0".into());
    }
    env.extend(determinism_env());
    // The active flavor's build inputs (DESIGN.md §16.6): its `[env]`, and the merged resource
    // tree, which `day-build` reads in the app's build.rs so the generated constants and the
    // compiled-in strings are the flavor's. Empty for an unflavored build.
    env.extend(crate::flavor::build_env());
    if let Some(resources) = crate::flavor::merged_resources(project) {
        env.insert("DAY_RESOURCE_ROOT".to_string(), resources.into_os_string());
        // And the overlay it was merged from, which is what the build script watches for changes:
        // the merged tree is rewritten on every run and would rebuild the app crate every time.
        if let Some(overlay) = crate::flavor::resource_overlay(project) {
            env.insert("DAY_RESOURCE_OVERLAY".to_string(), overlay.into_os_string());
        }
    }
    env
}

/// Environment that makes Apple's toolchain stop stamping the clock into its output
/// (DESIGN.md §20.3).
///
/// `libtool` and `ld64` write file modification times into static archives and into the debug map's
/// `OSO` entries, so two builds of identical sources differ by whenever they happened to run.
/// `ZERO_AR_DATE` zeroes both. It is set here rather than in CI so local packs are deterministic
/// too; reproducibility that only holds on the build farm is not worth much.
///
/// Scope: archive and debug-map timestamps only. It does not touch `__DATE__`/`__TIME__` (Day uses
/// neither), and it is inert on non-Apple hosts.
/// Build settings every `xcodebuild` invocation carries, whatever it is building.
///
/// Index-while-building is turned off, and the reason is not speed. Xcode 27 was measured emitting
/// `-index-store-path` with an empty value, so `swiftc` took the next token on the line as the
/// path; with a `-Xcc` from `OTHER_SWIFT_FLAGS` sitting there, it created a directory literally
/// named `-Xcc`. It landed inside `platform/ios/DayApp.xcodeproj/`, because that is the
/// `-working-directory` Xcode passes, which left an untracked directory in the source tree and
/// failed the pristine check that proves a packed artifact was rebuilt from its commit.
///
/// A CLI build has no use for the index store either way: it exists to make the Xcode GUI's
/// jump-to-definition instant, and nothing here opens the GUI.
pub fn apply_xcode_hygiene(cmd: &mut Command) {
    cmd.arg("COMPILER_INDEX_STORE_ENABLE=NO");
}

pub fn apply_determinism(cmd: &mut Command) {
    for (k, v) in determinism_env() {
        cmd.env(k, v);
    }
}

/// The determinism variables as a map; see `app_identity_env` for why the map form exists.
pub fn determinism_env() -> BTreeMap<String, OsString> {
    BTreeMap::from([
        ("ZERO_AR_DATE".to_string(), OsString::from("1")),
        // Export the resolved epoch so any SOURCE_DATE_EPOCH-aware tool downstream agrees with the
        // value Day stamps into archives itself; flatpak-builder honors it (1.3.1+), as do many
        // compilers and archivers. Passing through the caller's value when they set one, and Day's
        // default otherwise, means one clock governs the whole pack.
        (
            "SOURCE_DATE_EPOCH".to_string(),
            crate::pack::reproducible_epoch().to_string().into(),
        ),
    ])
}

/// The comma-joined `--features` string for a `backend` toolkit: the toolkit feature itself plus the
/// unioned `<pkg>/<backend>` renderer feature of every standalone piece in the app's dependency
/// closure (Tier A.2: apps no longer fan out per-piece features in their own Cargo.toml).
pub fn feature_selection(project: &Project, backend: &str) -> String {
    let mut features = vec![backend.to_string()];
    features.extend(crate::pieces::feature_union(project, backend));
    // A flavor's features come last and are additive: the backend feature and the pieces' union
    // are what makes the app build at all, and a flavor chooses what it is, not how it is drawn.
    features.extend(crate::flavor::inputs().features.iter().cloned());
    features.join(",")
}

/// Where [`build`] records the last successful artifact path for a (target, profile): the
/// `--skip-build` reuse stamp. One line, the absolute artifact path.
fn artifact_stamp(project: &Project, target: &Target, profile: Profile) -> PathBuf {
    // Under the day-src root, so `--skip-build` reuses the binary built against that day rather
    // than whichever one wrote the stamp last.
    build_root(project)
        .join("artifacts")
        .join(format!("{}-{profile}.path", target.name))
}

/// Reuse the previous [`build`]'s artifact instead of building (`day launch --skip-build`):
/// the artifact is read from the stamp and must still exist. For runs whose variants share one
/// binary (theme/locale are runtime inputs), this drops the per-invocation build overhead;
/// CI's iOS walkthrough pays xcodebuild once instead of once per variant.
pub fn reuse_build(
    project: &Project,
    target: &'static Target,
    profile: Profile,
) -> Result<BuildOutcome, String> {
    let stamp = artifact_stamp(project, target, profile);
    let artifact = std::fs::read_to_string(&stamp)
        .ok()
        .map(|s| PathBuf::from(s.trim()))
        .filter(|p| p.exists())
        .ok_or_else(|| {
            format!(
                "--skip-build: no reusable {} {profile} artifact — build once without the flag first",
                target.name
            )
        })?;
    status(
        "Reusing",
        &format!("{} → {}", target.name, artifact.display()),
    );
    Ok(BuildOutcome {
        target: target.name,
        artifact,
        seconds: 0.0,
    })
}

/// Build for a physical device instead of a simulator/emulator. Separate from [`build`] so the
/// eight callers that can only ever mean "the usual build" keep saying exactly that. Only iOS
/// differs today; every other target builds one artifact that runs in both places.
pub fn build_for_device(
    project: &Project,
    target: &'static Target,
    profile: Profile,
) -> Result<BuildOutcome, String> {
    let start = std::time::Instant::now();
    match target.kind {
        TargetKind::IosSim => {
            if target.experimental_here() {
                return Err(
                    "a build for a physical iPhone or iPad is signed, which takes a macos host; \
                     without --ios-device the app runs on a simulator here"
                        .into(),
                );
            }
            crate::patch::verify_graph(project)?;
            let outcome = crate::mobile::build_ios_for(project, target, profile, start, true)?;
            Ok(outcome)
        }
        _ => build(project, target, profile),
    }
}

thread_local! {
    /// Set for the duration of [`build_self_contained`].
    static WINUI_SELF_CONTAINED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// [`build`], linking a `windows-winui` exe self-contained: its manifest registers the Windows App
/// SDK runtime that `day pack` stages beside it (docs/winui.md "Packing"). The same as [`build`]
/// for every other target.
pub fn build_self_contained(
    project: &Project,
    target: &'static Target,
    profile: Profile,
) -> Result<BuildOutcome, String> {
    WINUI_SELF_CONTAINED.set(true);
    let outcome = build(project, target, profile);
    WINUI_SELF_CONTAINED.set(false);
    outcome
}

/// `LSUIElement` in the macOS Info.plist, from `[app.macos] dock` (docs/status-item.md): present
/// and true for a menu-bar app, absent otherwise. Day.toml is the source of truth for the key.
fn sync_dock_visibility(plist: &std::path::Path, dock: bool) -> Result<(), String> {
    if !plist.exists() {
        return Ok(());
    }
    let text = std::fs::read_to_string(plist).map_err(|e| format!("{}: {e}", plist.display()))?;
    let value = plist::Value::from_reader_xml(text.as_bytes())
        .map_err(|e| format!("{}: {e}", plist.display()))?;
    let current = value
        .as_dictionary()
        .and_then(|d| d.get("LSUIElement"))
        .cloned();
    let wanted = (!dock).then_some(plist::Value::Boolean(true));
    if current == wanted {
        return Ok(());
    }
    let out = crate::plist::apply_value_key(&text, "LSUIElement", wanted.as_ref())?;
    std::fs::write(plist, out).map_err(|e| format!("{}: {e}", plist.display()))
}

pub fn build(
    project: &Project,
    target: &'static Target,
    profile: Profile,
) -> Result<BuildOutcome, String> {
    // One copy of every day crate, whichever command got here. `day build` and `day launch`
    // have asked already and this replays their answer; `day pack`, `day test` and
    // `day relaunch` ask here.
    crate::patch::verify_graph(project)?;
    if target.os == "macos" {
        let plist = project.root.join("platform/macos/Runner/Info.plist");
        crate::documents::sync_apple(project, &plist, false)?;
        sync_dock_visibility(&plist, project.manifest.resolve(target.name).dock)?;
    }
    if target.name == "macos-appkit" {
        // The Runner host is AppKit's: the usage descriptions TCC and App Review read
        // (docs/permissions.md), written the way the iOS host's are.
        crate::mobile::sync_macos_usage_descriptions(project)?;
    }
    let host = crate::targets::host_os();
    if target.experimental_here() {
        // The simulator's toolchain is the only one an experimental host needs today; without it
        // the error says what to install.
        crate::simulator::Toolchain::require()?;
        crate::progress::above(|| {
            eprintln!(
                "warning: building {} on {host} is experimental; check a release on {}",
                target.name, target.host
            );
        });
    } else if target.host != "any" && target.host != host {
        return Err(format!(
            "target {} builds on a {} host (this is {})",
            target.name, target.host, host
        ));
    }
    if let Some(successor) = target.deprecated {
        crate::progress::above(|| {
            eprintln!(
                "warning: {} is deprecated; move to {successor} (`day project add-target \
                 {successor}`)",
                target.name
            );
        });
    }
    let start = std::time::Instant::now();
    // The derived host files (icon catalogs, mipmaps, HarmonyOS media) live under
    // build/day/host and are never checked in; regenerate them when the master moved
    // (crate::icon::ensure, cheap when the lock is current). A failure here is a real one:
    // the host build would compile a catalog that does not exist.
    crate::icon::ensure(project, &[target.name])?;
    // Stage declared resources (images/ + assets/) into this target's native locations before its
    // platform build runs, so actool/aapt2/rcc/hvigor can process them (§18.3). Best-effort: this
    // needs the toolkit's native resource compiler (rcc / glib-compile-resources / …), which isn't
    // always installed. When it's missing the resource blob is skipped (day loads assets from the
    // filesystem roots (DAY_IMAGE_ROOT) and the app icon rides DAY_APP_ICON), so a missing tool
    // must not fail the build.
    // HarmonyOS stages resources after copying its native project in stage_host. iOS stages
    // them in mobile::prepare_ios, the one staging step `day pack` runs too, so a pack from a
    // fresh clone and a build write the same DayPieces catalog.
    if !matches!(target.toolkit, "arkui" | "uikit")
        && let Err(e) = crate::resources::stage(project, target)
    {
        status("Warning", &format!("resource staging skipped ({e})"));
    }
    // Day.toml [[shortcuts]] → staged Android shortcut resources, after the image stage that
    // wipes the res tree (docs/deep-links.md "Shortcuts are saved deep links"). Unlike the
    // best-effort staging above, a failure here is a config error (a missing translation, a
    // manifest with no scheme), so it fails the build.
    if target.toolkit == "material" {
        crate::shortcuts::sync_android(project)?;
    }
    // macos-appkit builds through the Xcode host project (§17.4, platform/macos/), always:
    // a real bundle with identity, compiled appiconset, and staged resources, the same
    // build a developer gets pressing Run in Xcode. (The bare-cargo path this replaced was
    // retired 2026-08; the shared artifact stamping below keeps `--skip-build` reuse.)
    let outcome = if target.name == "macos-appkit" {
        crate::mobile::build_macos_xcode(project, target, profile, start)
    } else {
        build_native(project, target, profile, start)
    }?;
    // Record the artifact for `--skip-build` reuse ([`reuse_build`]). Best-effort: a failed
    // stamp write must never fail a successful build.
    let stamp = artifact_stamp(project, target, profile);
    if let Some(dir) = stamp.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(&stamp, outcome.artifact.display().to_string());
    Ok(outcome)
}

/// Preserve the Cargo executable when its display title differs only by case. On the
/// default macOS filesystem those spellings name the same file; removing the old alias
/// would otherwise remove the build artifact before it can be launched or bundled.
fn desktop_title_alias(binary: &Path, title: &str) -> PathBuf {
    let Some(dir) = binary.parent() else {
        return binary.to_owned();
    };
    if title.is_empty()
        || title.contains('/')
        || binary
            .file_name()
            .is_some_and(|name| name.to_string_lossy().eq_ignore_ascii_case(title))
    {
        return binary.to_owned();
    }
    let link = dir.join(title);
    // realpath also catches equivalent Unicode spellings on filesystems that normalize names.
    if std::fs::canonicalize(&link)
        .ok()
        .zip(std::fs::canonicalize(binary).ok())
        .is_some_and(|(alias, original)| alias == original)
    {
        return binary.to_owned();
    }
    let _ = std::fs::remove_file(&link);
    if std::fs::hard_link(binary, &link).is_ok() {
        link
    } else {
        binary.to_owned()
    }
}

/// The per-kind native build pipelines (the pre-dispatch body of [`build`]).
fn build_native(
    project: &Project,
    target: &'static Target,
    profile: Profile,
    start: std::time::Instant,
) -> Result<BuildOutcome, String> {
    let outcome = match target.kind {
        TargetKind::Desktop => {
            let mut cmd = Command::new("cargo");
            cmd.current_dir(&project.root)
                .env("CARGO_TARGET_DIR", cargo_dir(project, target, profile));
            crate::patch::configure_cargo(&mut cmd, &project.root)?;
            apply_app_identity(&mut cmd, project, target.name);
            crate::bridge::apply_staged(&mut cmd, project, target.name);
            // The toolkit feature (e.g. `appkit`) + every standalone piece's `<pkg>/<toolkit>`
            // renderer feature, derived from `cargo metadata`, so the app depends on a piece
            // without re-listing its per-backend feature (Tier A.2).
            let features = feature_selection(project, target.toolkit);
            if matches!(target.toolkit, "xaml" | "winui") {
                // XAML Islands refuses to start unless the app manifest declares
                // `maxversiontested` (§9). rustc's default embedded manifest lacks it, so we
                // embed our own; `cargo rustc -- <link-args>` scopes this to the bin only.
                let manifest = write_xaml_manifest(project, target, profile)?;
                cmd.args(["rustc", "--bin", &project.manifest.app.name])
                    .args(["--no-default-features", "--features", &features]);
                if profile == Profile::Release {
                    cmd.arg("--release");
                }
                cmd.arg("--");
                cmd.arg("-Clink-arg=/MANIFEST:EMBED");
                cmd.arg(format!("-Clink-arg=/MANIFESTINPUT:{}", manifest.display()));
                // A self-contained WinUI build (what `day pack` ships, docs/winui.md "Packing"):
                // merge the manifest that registers the app-local Windows App SDK runtime's
                // classes. Only for pack, which stages that runtime beside the exe; an exe carrying
                // these entries activates from its own folder and cannot fall back to an
                // installed runtime, so a plain build or launch stays framework-dependent.
                if target.toolkit == "winui" && WINUI_SELF_CONTAINED.get() {
                    let sdk = day_toolchain::winappsdk::self_contained_manifest()?;
                    let path = cargo_dir(project, target, profile).join("day-winappsdk.manifest");
                    std::fs::write(&path, sdk).map_err(|e| format!("manifest write: {e}"))?;
                    cmd.arg(format!("-Clink-arg=/MANIFESTINPUT:{}", path.display()));
                }
                // Reproducible PE output (§20.3): without this the linker stamps the COFF header
                // and the debug directory with the wall clock, so the same commit built twice
                // differs by exactly those bytes and nothing else. `/Brepro` substitutes a hash of
                // the input, which is what makes the .exe comparable across builds. It rides here
                // rather than in RUSTFLAGS because CI already sets RUSTFLAGS and appending to an
                // inherited value is easy to get wrong; `cargo rustc --` scopes it to this bin.
                cmd.arg("-Clink-arg=/Brepro");
            } else {
                cmd.args([
                    "build",
                    "-p",
                    &project.manifest.app.name,
                    "--no-default-features",
                ])
                .args(["--features", &features]);
                if profile == Profile::Release {
                    cmd.arg("--release");
                }
            }
            status("Building", &format!("{} ({})", target.name, profile));
            // cargo's output reaches the terminal either way. Under the progress panel it is
            // printed above the panel, which counts cargo's units in place of cargo's own bar.
            let task = crate::progress::task(crate::progress::Step::Compile);
            let out = match task.watch() {
                Some(watch) => {
                    run_capture_watched(&mut cmd, "cargo", None, Some(watch.echoed()))?.status
                }
                None => cmd.status().map_err(|e| format!("cargo: {e}"))?,
            };
            drop(task);
            if !out.success() {
                return Err(format!("cargo build failed for {}", target.name));
            }
            // The desktop binary carries the platform's executable extension (`.exe` on Windows,
            // none elsewhere). `day launch`'s `Command::new` auto-appends it on Windows, but the
            // raw `fs::copy` in `pack` (msix/nsis stage the exe) needs the full path, so bake it in
            // here.
            let artifact = cargo_dir(project, target, profile)
                .join(profile.as_str())
                .join(format!(
                    "{}{}",
                    project.manifest.app.name,
                    std::env::consts::EXE_SUFFIX
                ));
            let artifact = crate::documents::desktop_artifact(project, target, profile, artifact)?;
            Ok(BuildOutcome {
                target: target.name,
                artifact,
                seconds: start.elapsed().as_secs_f64(),
            })
        }
        TargetKind::IosSim => crate::mobile::build_ios(project, target, profile, start),
        TargetKind::Android => crate::mobile::build_android(project, target, profile, start),
        TargetKind::HarmonyOs => crate::ohos::build_ohos(project, target, profile, start),
        TargetKind::Web => crate::web::build_web(project, target, profile, start),
    }?;
    Ok(outcome)
}

/// Side-by-side manifest that lets an unpackaged app host `Windows.UI.Xaml` islands (§9).
/// The `maxversiontested` element is the specific thing `WindowsXamlManager` demands.
const XAML_MANIFEST: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<assembly manifestVersion="1.0" xmlns="urn:schemas-microsoft-com:asm.v1">
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <!-- Windows 10 and Windows 11 -->
      <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/>
      <maxversiontested Id="10.0.22621.0"/>
    </application>
  </compatibility>
  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
    </windowsSettings>
  </application>
</assembly>
"#;

fn write_xaml_manifest(
    project: &Project,
    target: &Target,
    profile: Profile,
) -> Result<PathBuf, String> {
    let dir = cargo_dir(project, target, profile);
    std::fs::create_dir_all(&dir).map_err(|e| format!("manifest dir: {e}"))?;
    let path = dir.join("day-xaml.manifest");
    std::fs::write(&path, XAML_MANIFEST).map_err(|e| format!("manifest write: {e}"))?;
    Ok(path)
}

#[derive(Clone)]
pub struct LaunchSpec {
    pub locale: Option<String>,
    pub envs: Vec<(String, String)>,
    pub attached: bool,
    /// Device selection, one field per runtime, so a single `day launch` can name a different
    /// one for each `-t` it was given. Left `None`, a target uses every device of its kind it
    /// can see: right for a capture sweep, wrong when you mean one specific phone.
    ///
    /// The split is not cosmetic: an iOS simulator and an iOS device are different runtimes
    /// (simctl vs devicectl) and, what matters more, different builds; a device needs the
    /// `iphoneos` SDK and code signing, decided before `build` runs.
    pub ios_device: Option<String>,
    pub ios_simulator: Option<String>,
    pub android_device: Option<String>,
    /// OpenHarmony connect key (`hdc -t`). Without it every reachable target gets the app, the
    /// same rule the other two runtimes follow.
    pub ohos_device: Option<String>,
    /// Portable permissions to mark granted on the device after the install and before the
    /// start (`--grant`, `crate::grant`), so a scripted run never meets the OS consent prompt.
    pub grants: Vec<&'static day_build::permissions::PermissionSpec>,
}

impl LaunchSpec {
    /// Whether this launch targets a physical iOS device, which the iOS build has to know.
    pub fn wants_ios_device(&self) -> bool {
        self.ios_device.is_some()
    }
}

/// Whether `target` launches onto a device (a simulator, an emulator, a phone) rather than this
/// machine's own desktop or browser.
pub fn runs_on_devices(target: &Target) -> bool {
    matches!(
        target.kind,
        TargetKind::IosSim | TargetKind::Android | TargetKind::HarmonyOs
    )
}

/// The device `spec` names for `target`, checked before anything is built: `Err` when it is not
/// there to launch on. Nothing named passes (every connected device is the default).
///
/// HarmonyOS is checked where it launches instead: finding its targets connects to them.
pub fn check_requested_device(target: &Target, spec: &LaunchSpec) -> Result<(), String> {
    match target.kind {
        TargetKind::Android => match crate::mobile::requested_android_serial(spec) {
            Some(serial) => crate::mobile::android_device_problem(&serial).map_or(Ok(()), Err),
            None => Ok(()),
        },
        TargetKind::IosSim => crate::mobile::check_ios_simulator(spec),
        _ => Ok(()),
    }
}

/// What this run actually launched onto, remembered for the steps that come after the launch.
///
/// A dayscript run forwards a port and takes screenshots long after `LaunchSpec` is out of scope,
/// and those paths used to pin whichever device enumerated first, so a `--android-device` run
/// forwarded to a bystander phone, and a `--ios-simulator` run photographed the wrong screen.
/// Recording the resolved identity (a simulator UDID, an adb serial, an hdc key) once at launch
/// keeps every later step on the device the user actually named.
///
/// Set-once per process: one `day launch` selects at most one device per runtime, and a second
/// write would mean the selection changed underneath a run in progress.
mod selected {
    use std::sync::OnceLock;

    pub(super) static IOS_SIMULATOR: OnceLock<String> = OnceLock::new();
    pub(super) static ANDROID_SERIAL: OnceLock<String> = OnceLock::new();
    pub(super) static OHOS_KEY: OnceLock<String> = OnceLock::new();
}

/// Record the simulator this run launched on, as a resolved UDID.
pub fn remember_ios_simulator(udid: impl Into<String>) {
    let _ = selected::IOS_SIMULATOR.set(udid.into());
}

/// Record the adb serial this run launched on.
pub fn remember_android_serial(serial: impl Into<String>) {
    let _ = selected::ANDROID_SERIAL.set(serial.into());
}

/// Record the hdc connect key this run launched on.
pub fn remember_ohos_key(key: impl Into<String>) {
    let _ = selected::OHOS_KEY.set(key.into());
}

/// The simulator UDID this run launched on, if it named one.
pub fn selected_ios_simulator() -> Option<&'static str> {
    selected::IOS_SIMULATOR.get().map(String::as_str)
}

/// The adb serial this run launched on, if it named one.
pub fn selected_android_serial() -> Option<&'static str> {
    selected::ANDROID_SERIAL.get().map(String::as_str)
}

/// The hdc connect key this run launched on, if it named one.
pub fn selected_ohos_key() -> Option<&'static str> {
    selected::OHOS_KEY.get().map(String::as_str)
}

/// Everything needed to start a desktop target's own binary: the program, its arguments, the
/// working directory, and the environment Day layers onto the caller's.
///
/// `launch` spawns exactly this, and `day build --format json` reports it verbatim, which is what
/// lets an outside debugger (the VS Code extension delegating to lldb) start the app the way Day
/// would. There is one producer so that an env var added for a launch cannot go unmirrored here,
/// which would leave the app resource-less under the debugger, and only there.
pub struct DesktopLaunchPlan {
    /// The executable to start. For a macOS `.app` bundle this is the binary inside it, since a
    /// debugger needs a Mach-O to load, and macOS reads the adjacent Info.plist either way.
    pub program: PathBuf,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    /// Day's additions to the inherited environment, not a complete environment block.
    pub env: BTreeMap<String, OsString>,
    /// The wrapper argv this host needs to give the app a display (`xvfb-run`, under
    /// `dbus-run-session` when there is one), if any. `program`/`args` describe the app itself
    /// either way, so a caller that cannot wrap (a debugger launches the binary directly) still
    /// has something to run, and something to warn about.
    pub wrapper: Option<Vec<String>>,
}

/// Compute the plan without spawning anything and without printing. The `xvfb-run` probe lives
/// here because it decides the wrapper, but the narration belongs to `launch`: a `build` that only
/// wants the plan must stay quiet.
pub fn desktop_launch_plan(
    project: &Project,
    target: &'static Target,
    outcome: &BuildOutcome,
    spec: &LaunchSpec,
) -> Result<DesktopLaunchPlan, String> {
    let mut env: BTreeMap<String, OsString> = BTreeMap::new();

    // Headless CI (a linux host with no display server): give the toolkit what the CI shims used
    // to wrap around the CLI: xvfb sized to the window the app opens (`[window]`, or a scripted
    // run's capture window), the WebKit flags for gtk, the xcb platform for qt. Qt could
    // render displayless (QT_QPA_PLATFORM=offscreen, the previous plumbing), but X selections
    // need a display server to broker them, so the system clipboard (day-part-clipboard's xclip)
    // was a silent no-op there and every copy/paste walkthrough step failed empty-handed. This
    // knowledge lived in two workflow files (day's ci.yml and dayapp.yml) and drifted
    // between them; the CLI knows the target and the window, so it decides.
    // …sized to the window the app will actually open: a scripted run's capture size arrives
    // as `DAY_WINDOW` (screenshot.rs `capture_envs`), and a screen smaller than the window
    // would clip it.
    let (screen_w, screen_h) = spec
        .envs
        .iter()
        .find(|(k, _)| k == "DAY_WINDOW")
        .and_then(|(_, v)| v.split_once('x'))
        .and_then(|(w, h)| Some((w.trim().parse::<f64>().ok()?, h.trim().parse::<f64>().ok()?)))
        .filter(|(w, h)| *w > 0.0 && *h > 0.0)
        .unwrap_or((
            project.manifest.window.width,
            project.manifest.window.height,
        ));
    // A capture run names the CONTENT it captures, and GTK's window is that plus its header
    // bar: leave the screen room for the bar, so the window is never taller than its display.
    let capture_run = spec.envs.iter().any(|(k, _)| k == "DAY_CAPTURE_SCALE");
    let screen_h = if capture_run {
        screen_h + 64.0
    } else {
        screen_h
    };
    // A shell without DISPLAY/WAYLAND_DISPLAY is not always a host without a display: an SSH
    // session into a machine whose owner is logged in graphically has the session's Wayland
    // socket in XDG_RUNTIME_DIR. GTK finds it on its own (libwayland falls back to `wayland-0`),
    // which is why the gtk target "just worked" over SSH while qt, whose default platform is
    // xcb, was sent offscreen. Name the socket for both and pin qt to its wayland platform.
    let session = session_display(
        std::env::var_os("DISPLAY").as_deref(),
        std::env::var_os("WAYLAND_DISPLAY").as_deref(),
        std::env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .as_deref(),
    );
    if let SessionDisplay::WaylandSocket(name) = &session {
        env.insert("WAYLAND_DISPLAY".to_string(), OsString::from(name));
        if target.toolkit == "qt" {
            env.insert("QT_QPA_PLATFORM".to_string(), OsString::from("wayland"));
        }
    }
    let wrap = headless_wrap(
        target.toolkit,
        crate::targets::host_os(),
        session != SessionDisplay::None,
        screen_w,
        screen_h,
    );
    let wrapper = match &wrap {
        HeadlessWrap::Xvfb { width, height } => {
            // Probe rather than assume: without xvfb-run, gtk's bare run at least fails with the
            // toolkit's own display error (more actionable than "No such file or directory" from
            // the wrapper), and qt still has a displayless platform to fall back to.
            if Command::new("xvfb-run").arg("--help").output().is_ok() {
                // …and under a session bus, when one can be had. A headless runner has no D-Bus
                // session, and GTK's file dialogs are portal-backed: with no bus `g_bus_get`
                // yields NULL and GTK carries on with it, which shows up as
                //   g_dbus_connection_send_message_with_reply_finish:
                //     assertion 'G_IS_DBUS_CONNECTION (connection)' failed
                // and then SIGSEGV on the next dialog. `dbus-run-session` starts a private bus for
                // the app's lifetime and tears it down after, so the portal call gets a real
                // connection, and fails cleanly (no portal service answers) instead of
                // dereferencing nothing.
                let bus = Command::new("dbus-run-session")
                    .arg("--version")
                    .output()
                    .is_ok_and(|o| o.status.success());
                let mut w: Vec<String> = Vec::new();
                if bus {
                    w.push("dbus-run-session".to_string());
                    w.push("--".to_string());
                }
                w.push("xvfb-run".to_string());
                w.push("-a".to_string());
                w.push("-s".to_string());
                w.push(format!("-screen 0 {width}x{height}x24"));
                match target.toolkit {
                    "gtk" => {
                        env.insert(
                            "WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS".to_string(),
                            OsString::from("1"),
                        );
                        env.insert(
                            "WEBKIT_DISABLE_COMPOSITING_MODE".to_string(),
                            OsString::from("1"),
                        );
                    }
                    // Pinned, not autodetected: an inherited QT_QPA_PLATFORM (the pre-CLI CI
                    // shims exported `offscreen`) would defeat the display xvfb just provided.
                    // A `--env` override still wins; `spec.envs` lands after this.
                    "qt" => {
                        env.insert("QT_QPA_PLATFORM".to_string(), OsString::from("xcb"));
                    }
                    _ => {}
                }
                Some(w)
            } else if target.toolkit == "qt" {
                // No xvfb-run to make a display: the offscreen platform still renders and
                // drives every dayscript step except the system clipboard (X selections need
                // a display server to broker them).
                env.insert("QT_QPA_PLATFORM".to_string(), OsString::from("offscreen"));
                None
            } else {
                None
            }
        }
        HeadlessWrap::None => None,
    };

    // An Xcode-built `.app` bundle (platform/macos/, §17.4): name its inner binary. macOS resolves
    // the adjacent Info.plist, so bundle identity, the Dock icon (compiled appiconset), and
    // `Contents/Resources` are all in place; none of the bare-binary environment below applies.
    // `launch` opens the bundle itself through LaunchServices (`launch_app_bundle`); the binary is
    // what a debugger, which needs a Mach-O to load, starts instead.
    let bundled = outcome.artifact.extension().and_then(|e| e.to_str()) == Some("app");
    let program = if bundled {
        // The executable is named by the Xcode project's PRODUCT_NAME, not the crate, so take the
        // bundle's single Contents/MacOS entry rather than guess.
        let macos_dir = outcome.artifact.join("Contents/MacOS");
        std::fs::read_dir(&macos_dir)
            .ok()
            .and_then(|rd| rd.flatten().map(|e| e.path()).next())
            .ok_or_else(|| format!("no executable under {}", macos_dir.display()))?
    } else if target.os == "macos" {
        // A bare binary on macOS (the GTK and Qt development stand-ins) is named in the menu
        // bar and the Dock after its executable, `day-rise`: AppKit takes the process name, and
        // Qt's application menu takes argv[0]. A hard link named after the app's title beside
        // the binary gives both the title, and leaves the artifact and its path pattern (the
        // runner's `pkill -f` scope) untouched.
        let title = project
            .manifest
            .app
            .title
            .clone()
            .unwrap_or_else(|| project.manifest.app.name.clone());
        desktop_title_alias(&outcome.artifact, &title)
    } else {
        outcome.artifact.clone()
    };

    if !bundled || target.toolkit != "appkit" {
        env.insert(
            "DAY_ASSET_ROOT".to_string(),
            project.resource_root().join("assets").into_os_string(),
        );
        // A dev run reads the app's assets where they lie, so a piece's cannot be copied in
        // beside them without writing into the app's source tree. They get their own root
        // instead, staged under build/ and probed second (docs/extending.md).
        let staged = staged_root(project).join("assets");
        if let Err(e) = crate::resources::stage_piece_assets(project, target.toolkit, &staged) {
            eprintln!("day: staging piece assets: {e}");
        }
        if staged.is_dir() {
            env.insert("DAY_PIECE_ASSET_ROOT".to_string(), staged.into_os_string());
        }
        env.insert(
            "DAY_IMAGE_ROOT".to_string(),
            project.resource_root().join("images").into_os_string(),
        );
        // The vector raster cache (docs/vectors.md): how the file-loading desktop backends resolve
        // `vector(…)` names, written by resources::stage at build. The fallback rasters, not the
        // whole cache: a dev launch has to fail the same way a shipped app would, or a broken
        // vector path stays hidden behind a stand-in PNG right where it would be caught.
        env.insert(
            "DAY_VECTOR_RASTER_ROOT".to_string(),
            crate::resources::vector_fallback_dir(project, target.toolkit).into_os_string(),
        );
        // The glyph SVGs themselves; day-toolkit-appkit prefers these (NSImage renders SVG at display
        // size on macOS 11+), so vectors stay vector on the desktop too.
        env.insert(
            "DAY_VECTOR_SVG_ROOT".to_string(),
            crate::resources::vector_svg_dir(project).into_os_string(),
        );
        // The XAML geometry; day-toolkit-winui draws these as real Path geometry, which is what keeps a
        // Windows glyph vector at any size and lets a tint be a brush rather than a second asset
        // (docs/vectors.md).
        env.insert(
            "DAY_VECTOR_XAML_ROOT".to_string(),
            crate::resources::vector_xaml_dir(project).into_os_string(),
        );
        // Bundled fonts (§18.4): the desktop backends register every file in this directory with
        // the platform font system at startup.
        env.insert(
            "DAY_FONT_ROOT".to_string(),
            project.resource_root().join("fonts").into_os_string(),
        );
        env.extend(app_identity_env(project, target.name));
    }

    // App icon (§18.2): the backend applies it to the dock / taskbar at startup (QApplication
    // window icon, GTK icon theme, Win32 WM_SETICON). macos-appkit never reaches this; its
    // launch is always the bundled Xcode build, whose compiled appiconset is the Dock icon.
    if let Some(icon) = (!bundled)
        .then(|| crate::resources::app_icon(project, target.toolkit))
        .flatten()
    {
        env.insert("DAY_APP_ICON".to_string(), icon.clone().into_os_string());
        if target.toolkit == "gtk" && cfg!(target_os = "linux") {
            // GTK4 window icons are THEMED-name only: stage the icon into a hicolor layout keyed
            // by the app id and point the backend's icon-theme search at it.
            let theme = project.root.join("build/day/gtk/icons");
            let apps = theme.join("hicolor/512x512/apps");
            let _ = std::fs::create_dir_all(&apps);
            let name = &project.manifest.app.id;
            if std::fs::copy(&icon, apps.join(format!("{name}.png"))).is_ok() {
                env.insert("DAY_ICON_THEME_DIR".to_string(), theme.into_os_string());
                env.insert("DAY_ICON_NAME".to_string(), name.clone().into());
            }
        }
    }
    if target.toolkit == "gtk" {
        env.insert("GSK_RENDERER".to_string(), OsString::from("cairo"));
        // Native GResource blob (§18.3); day-toolkit-gtk registers it and loads via g_resources_*.
        let g = crate::resources::gtk::gresource_path(project);
        if g.exists() {
            env.insert("DAY_GRESOURCE".to_string(), g.into_os_string());
        }
    }
    if target.toolkit == "qt" {
        // Native Qt resource blob (§18.3); the day-toolkit-qt shim registers it (QResource).
        let q = crate::resources::qt::qresource_path(project);
        if q.exists() {
            env.insert("DAY_QRESOURCE".to_string(), q.into_os_string());
        }
    }
    if let Some(locale) = &spec.locale {
        env.insert("DAY_LOCALE".to_string(), locale.clone().into());
    }
    for (k, v) in &spec.envs {
        env.insert(k.clone(), v.clone().into());
    }

    Ok(DesktopLaunchPlan {
        program,
        args: Vec::new(),
        cwd: project.root.clone(),
        env,
        wrapper,
    })
}

/// Launch a built artifact; returns a join handle streaming prefixed logs.
pub fn launch(
    project: &Project,
    target: &'static Target,
    outcome: &BuildOutcome,
    spec: &LaunchSpec,
) -> Result<std::thread::JoinHandle<i32>, String> {
    match target.kind {
        TargetKind::Desktop => {
            let plan = desktop_launch_plan(project, target, outcome, spec)?;
            // A macOS app bundle opens as an app, through LaunchServices; see `launch_app_bundle`.
            #[cfg(target_os = "macos")]
            if plan.wrapper.is_none()
                && outcome.artifact.extension().and_then(|e| e.to_str()) == Some("app")
            {
                if let Some(note) = crate::grant::ungated_note(target, &spec.grants) {
                    status("Granting", &note);
                }
                return launch_app_bundle(target.name, &outcome.artifact, &plan, spec.attached);
            }
            let mut cmd = if let Some(w) = &plan.wrapper {
                status(
                    "Headless",
                    &format!("wrapping in {} (no DISPLAY on this host)", w.join(" ")),
                );
                let mut c = Command::new(&w[0]);
                c.args(&w[1..]).arg(&plan.program).args(&plan.args);
                c
            } else {
                if plan
                    .env
                    .get("QT_QPA_PLATFORM")
                    .is_some_and(|v| v == "offscreen")
                {
                    status(
                        "Headless",
                        "QT_QPA_PLATFORM=offscreen (no DISPLAY and no xvfb-run on this host)",
                    );
                } else if let Some(socket) = plan
                    .env
                    .get("WAYLAND_DISPLAY")
                    .filter(|_| std::env::var_os("WAYLAND_DISPLAY").is_none())
                {
                    status(
                        "Display",
                        &format!(
                            "WAYLAND_DISPLAY={} (found the session's socket in XDG_RUNTIME_DIR; no DISPLAY in this shell)",
                            socket.to_string_lossy()
                        ),
                    );
                }
                let mut c = Command::new(&plan.program);
                c.args(&plan.args);
                c
            };
            cmd.current_dir(&plan.cwd);
            for (k, v) in &plan.env {
                cmd.env(k, v);
            }
            if let Some(note) = crate::grant::ungated_note(target, &spec.grants) {
                status("Granting", &note);
            }
            if spec.attached {
                cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
            } else {
                // Detached: the day process exits after spawning, so piped stdio would close
                // with it and the app's next log write would die on SIGPIPE. The app must also
                // leave day's process group: task runners (VS Code) dispose the pty when the
                // task's root process exits, and the resulting SIGHUP to the pty's foreground
                // group would kill a keep-alive app that stayed in it.
                cmd.stdout(Stdio::null()).stderr(Stdio::null());
                #[cfg(unix)]
                {
                    use std::os::unix::process::CommandExt;
                    cmd.process_group(0);
                }
                #[cfg(windows)]
                {
                    use std::os::windows::process::CommandExt;
                    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
                    cmd.creation_flags(CREATE_NEW_PROCESS_GROUP);
                }
            }
            status("Launching", target.name);
            let mut child = cmd.spawn().map_err(|e| format!("spawn: {e}"))?;
            crate::signals::register_app_child(child.id());
            let name = target.name;
            let stdout = child.stdout.take();
            let stderr = child.stderr.take();
            let attached = spec.attached;
            let h = std::thread::spawn(move || {
                let t1 = stdout.map(|s| stream_logs(name, LogStream::Out, s));
                let t2 = stderr.map(|s| stream_logs(name, LogStream::Err, s));
                // Scripted launches do not join this handle. Report the native status here,
                // before draining the pipes, so an engine loss retains the Windows exception
                // code (or a clean exit) even when no WER report has arrived yet.
                let code = match child.wait() {
                    Ok(exit) => {
                        if attached {
                            status("Exited", &format!("{name} (pid {}): {exit}", child.id()));
                        }
                        exit_code_of(exit)
                    }
                    Err(e) => {
                        if attached {
                            eprintln!("warning: could not wait for {name}: {e}");
                        }
                        1
                    }
                };
                if let Some(t) = t1 {
                    let _ = t.join();
                }
                if let Some(t) = t2 {
                    let _ = t.join();
                }
                code
            });
            Ok(h)
        }
        TargetKind::IosSim => crate::mobile::launch_ios(project, outcome, spec),
        TargetKind::Android => crate::mobile::launch_android(project, outcome, spec),
        TargetKind::HarmonyOs => crate::ohos::launch_ohos(project, outcome, spec),
        TargetKind::Web => crate::web::launch_web(project, outcome, spec),
    }
}

/// Open a macOS app bundle through `LaunchServices` (`open -n`), the way Finder and the Dock do.
///
/// Starting the executable inside the bundle directly gives a process macOS does not count as an
/// app: `RunningBoard` files it as `anon<Name>`, and the system then refuses it things an app
/// gets, notification permission first among them (`requestAuthorization` fails at once, with no
/// prompt). Opened this way it is `app<application.<bundle id>…>`, as a user's launch is.
///
/// `open` gives the app launchd's environment, not this shell's, so Day's variables and the
/// shell's `DAY_*`, `DAYSCRIPT_*` and `RUST_*` ones go over with `--env`. Attached, `open -W` lasts
/// as long as the app, and the app's output comes back through two named pipes (`--stdout`,
/// `--stderr`). The app is not a child of this process, so it is found by its executable's path
/// and tracked by pid, which keeps Ctrl-C, the exit-time kill and the crash post-mortem working;
/// its exit status is `open`'s, so a crash reads as an exit and the post-mortem tells them apart.
#[cfg(target_os = "macos")]
fn launch_app_bundle(
    name: &'static str,
    bundle: &Path,
    plan: &DesktopLaunchPlan,
    attached: bool,
) -> Result<std::thread::JoinHandle<i32>, String> {
    let pipes = if attached {
        Some(LogPipes::new()?)
    } else {
        None
    };
    let mut cmd = Command::new("open");
    // A new instance even when one is running, as spawning the binary always gave.
    cmd.arg("-n");
    if let Some(pipes) = &pipes {
        cmd.arg("-W")
            .arg("--stdout")
            .arg(&pipes.out)
            .arg("--stderr")
            .arg(&pipes.err);
    }
    let forwarded = std::env::vars_os().filter(|(k, _)| {
        k.to_str().is_some_and(|k| {
            k.starts_with("DAY_") || k.starts_with("DAYSCRIPT_") || k.starts_with("RUST_")
        })
    });
    let mut env: BTreeMap<OsString, OsString> = forwarded.collect();
    env.extend(plan.env.iter().map(|(k, v)| (OsString::from(k), v.clone())));
    for (k, v) in env {
        let mut pair = k;
        pair.push("=");
        pair.push(v);
        cmd.arg("--env").arg(pair);
    }
    cmd.arg(bundle);
    if !plan.args.is_empty() {
        cmd.arg("--args").args(&plan.args);
    }
    cmd.stdout(Stdio::null()).stderr(Stdio::piped());
    status("Launching", name);
    let started = Instant::now();
    let mut opener = cmd.spawn().map_err(|e| format!("open: {e}"))?;
    crate::signals::register_child(opener.id());
    let readers = pipes
        .as_ref()
        .map(|p| (p.read(name, LogStream::Out), p.read(name, LogStream::Err)));
    // The app's pid, once LaunchServices has started it: the newest process running this
    // bundle's executable.
    let mut pid = None;
    while pid.is_none() && started.elapsed() < Duration::from_secs(15) {
        if let Ok(Some(exit)) = opener.try_wait() {
            if !exit.success() {
                let mut why = String::new();
                if let Some(mut e) = opener.stderr.take() {
                    let _ = std::io::Read::read_to_string(&mut e, &mut why);
                }
                return Err(format!("open {}: {}", bundle.display(), why.trim()));
            }
            if !attached {
                // Detached: `open` returns as soon as the app is on its way.
                pid = newest_pid(&plan.program);
                break;
            }
        }
        pid = newest_pid(&plan.program);
        if pid.is_none() {
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    if let Some(pid) = pid {
        crate::signals::register_app_child(pid);
    }
    Ok(std::thread::spawn(move || {
        let code = match opener.wait() {
            Ok(exit) => {
                if attached {
                    let who = pid.map_or_else(String::new, |p| format!(" (pid {p})"));
                    status("Exited", &format!("{name}{who}: {exit}"));
                }
                exit_code_of(exit)
            }
            Err(e) => {
                if attached {
                    eprintln!("warning: could not wait for {name}: {e}");
                }
                1
            }
        };
        if let (Some(pipes), Some((out, err))) = (pipes, readers) {
            pipes.finish();
            let _ = out.join();
            let _ = err.join();
        }
        code
    }))
}

/// The newest process whose command line starts with `program`, if any.
#[cfg(target_os = "macos")]
fn newest_pid(program: &Path) -> Option<u32> {
    let out = Command::new("pgrep")
        .arg("-n")
        .arg("-f")
        .arg(format!("^{}", program.display()))
        .output()
        .ok()?;
    String::from_utf8_lossy(&out.stdout).trim().parse().ok()
}

/// The two named pipes an app opened through `LaunchServices` writes its output to.
#[cfg(target_os = "macos")]
struct LogPipes {
    dir: PathBuf,
    out: PathBuf,
    err: PathBuf,
}

#[cfg(target_os = "macos")]
impl LogPipes {
    fn new() -> Result<Self, String> {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("day-launch-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let pipes = LogPipes {
            out: dir.join("stdout"),
            err: dir.join("stderr"),
            dir,
        };
        for path in [&pipes.out, &pipes.err] {
            let c = std::ffi::CString::new(path.as_os_str().as_encoded_bytes())
                .map_err(|e| e.to_string())?;
            // SAFETY: `c` is a NUL-terminated path that outlives the call.
            if unsafe { libc::mkfifo(c.as_ptr(), 0o600) } != 0 {
                return Err(format!(
                    "{}: {}",
                    path.display(),
                    std::io::Error::last_os_error()
                ));
            }
        }
        Ok(pipes)
    }

    /// Stream one pipe's lines into the log. Opening a pipe waits for its writer, the app.
    fn read(&self, name: &'static str, stream: LogStream) -> std::thread::JoinHandle<()> {
        let path = match stream {
            LogStream::Out => self.out.clone(),
            LogStream::Err => self.err.clone(),
        };
        std::thread::spawn(move || {
            if let Ok(file) = std::fs::File::open(&path) {
                let _ = stream_logs(name, stream, file).join();
            }
        })
    }

    /// The app is gone. A reader still waiting for a writer (an app that never opened its
    /// output) is let go by a writer that opens and closes at once; then the pipes go.
    fn finish(&self) {
        use std::os::unix::fs::OpenOptionsExt;
        for path in [&self.out, &self.err] {
            let _ = std::fs::OpenOptions::new()
                .write(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(path);
        }
    }
}

#[cfg(target_os = "macos")]
impl Drop for LogPipes {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Which standard stream a forwarded line came from; sets its destination, and its color when
/// the line carries no level of its own.
#[derive(Clone, Copy)]
pub enum LogStream {
    /// App stdout, forwarded to our stdout.
    Out,
    /// App stderr, forwarded to our stderr.
    Err,
}

/// The width Day's logger pads its level column to (`docs/logging.md`).
const LEVEL_WIDTH: usize = 5;

/// The color for one of Day's level words, or `None` if this isn't one.
fn level_style(word: &str) -> Option<anstyle::Style> {
    Some(match word {
        "ERROR" => LOG_ERROR,
        "WARN" => LOG_WARN,
        "INFO" => LOG_INFO,
        "DEBUG" => LOG_DEBUG,
        "TRACE" => LOG_TRACE,
        _ => return None,
    })
}

/// Render one forwarded line: `[target] LEVEL rest`, colored by level.
///
/// Day's logger writes every level to **stderr**, so coloring by stream (the only severity signal
/// available back when an app had just two file descriptors) painted an entire debug run yellow.
/// Now that each line arrives as `LEVEL target: message` the level is right there, and it colors
/// the `[target]` prefix too so a scan down the left column finds the errors.
///
/// Anything not in that format keeps the old stream color: a bare `println!`, a Qt warning on
/// stderr, a raw logcat line. The destination always follows the stream, never the level; an
/// `ERROR` an app wrote to stdout stays on stdout.
fn format_log(name: &str, stream: LogStream, line: &str) -> String {
    let leveled = line
        .split_once(' ')
        .and_then(|(word, rest)| Some((word, level_style(word)?, rest.trim_start())));
    if let Some((word, style, rest)) = leveled {
        // Re-pad the level: splitting on the first space ate the alignment the logger wrote.
        format!("{style}[{name}] {word:<LEVEL_WIDTH$}{style:#} {rest}")
    } else {
        let style = match stream {
            LogStream::Out => LOG_OUT,
            LogStream::Err => LOG_ERR,
        };
        format!("{style}[{name}]{style:#} {line}")
    }
}

/// Print one already-classified log line. Public so the mobile log pumps (logcat/simctl) can reuse
/// the exact formatting. `anstream` strips the color when our own output isn't a terminal.
pub fn emit_log(name: &str, stream: LogStream, line: &str) {
    let out = format_log(name, stream, line);
    match stream {
        LogStream::Out => write_log_line(anstream::stdout(), &out),
        LogStream::Err => write_log_line(anstream::stderr(), &out),
    }
}

fn write_log_line(mut writer: impl std::io::Write, line: &str) {
    // CI output pipes can return WouldBlock under a hilog/logcat burst, or BrokenPipe
    // when their reader exits. Keep draining the device: a diagnostic write failure
    // must not panic and permanently kill the forwarding thread. That line is lost.
    let _ = writeln!(writer, "{line}");
}

pub fn stream_logs(
    name: &'static str,
    stream: LogStream,
    src: impl std::io::Read + Send + 'static,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        for line in BufReader::new(src).lines().map_while(Result::ok) {
            emit_log(name, stream, &line);
        }
    })
}

/// Where a desktop target's display comes from, as far as the launching shell can tell.
#[derive(Debug, PartialEq)]
pub(crate) enum SessionDisplay {
    /// The environment already names one (`DISPLAY` or `WAYLAND_DISPLAY`); nothing to add.
    Inherited,
    /// Neither variable is set, but the user's graphical session left its Wayland socket in
    /// `XDG_RUNTIME_DIR` (the common SSH-into-my-desktop case). The name is the socket's, ready
    /// to export as `WAYLAND_DISPLAY`.
    WaylandSocket(String),
    /// No display anywhere; the headless story (`headless_wrap`) applies.
    None,
}

/// The decision alone, environment and runtime dir passed in, testable on any machine. Only a
/// Wayland socket is probed: it is owned by the user and needs no cookie, whereas an X socket
/// found the same way would still want the session's `XAUTHORITY`, which the shell cannot guess.
pub(crate) fn session_display(
    display: Option<&OsStr>,
    wayland_display: Option<&OsStr>,
    runtime_dir: Option<&Path>,
) -> SessionDisplay {
    if display.is_some_and(|d| !d.is_empty()) || wayland_display.is_some_and(|d| !d.is_empty()) {
        return SessionDisplay::Inherited;
    }
    let Some(dir) = runtime_dir else {
        return SessionDisplay::None;
    };
    let Ok(entries) = std::fs::read_dir(dir) else {
        return SessionDisplay::None;
    };
    // `wayland-0`, `wayland-1`, …: the compositor's socket, not its `.lock` sidecar. Lowest
    // number first, so a lone session is `wayland-0` whatever else the directory holds.
    let mut sockets: Vec<(u32, String)> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let n = name.strip_prefix("wayland-")?.parse::<u32>().ok()?;
            #[cfg(unix)]
            let is_socket = {
                use std::os::unix::fs::FileTypeExt;
                e.file_type().is_ok_and(|t| t.is_socket())
            };
            // Wayland is a unix thing; elsewhere nothing in the directory is a display.
            #[cfg(not(unix))]
            let is_socket = false;
            is_socket.then_some((n, name))
        })
        .collect();
    sockets.sort();
    match sockets.into_iter().next() {
        Some((_, name)) => SessionDisplay::WaylandSocket(name),
        None => SessionDisplay::None,
    }
}

/// How to run a desktop target on a host with no display server.
#[derive(Debug, PartialEq)]
pub(crate) enum HeadlessWrap {
    None,
    Xvfb { width: u32, height: u32 },
}

/// The decision alone, display-state and host passed in, testable on any machine. Only the
/// in-repo linux toolkits get house treatment; an external toolkit (docs/extending.md) manages
/// its own headless story.
pub(crate) fn headless_wrap(
    toolkit: &str,
    host: &str,
    display_present: bool,
    width: f64,
    height: f64,
) -> HeadlessWrap {
    if host != "linux" || display_present {
        return HeadlessWrap::None;
    }
    match toolkit {
        // Both linux toolkits take a real (virtual) X display. Qt's offscreen platform could
        // render without one, but X selections need a display server, so the system clipboard
        // (crates/day-part-clipboard/src/linux.rs) would be a silent no-op; the offscreen
        // fallback survives in `desktop_launch_plan` for hosts without xvfb-run.
        "gtk" | "qt" => HeadlessWrap::Xvfb {
            width: width.max(1.0) as u32,
            height: height.max(1.0) as u32,
        },
        _ => HeadlessWrap::None,
    }
}

#[cfg(test)]
mod build_root_tests {
    use super::*;

    #[test]
    fn title_alias_preserves_case_only_build_artifacts() {
        let tmp = std::env::temp_dir().join(format!("day-title-alias-{}", std::process::id()));
        std::fs::create_dir_all(&tmp).unwrap();
        let binary = tmp.join("skipjack");
        std::fs::write(&binary, b"synthetic executable fixture").unwrap();
        let alias = desktop_title_alias(&binary, "Skipjack");
        assert_eq!(
            std::fs::read(&alias).unwrap(),
            b"synthetic executable fixture"
        );
        assert!(
            binary.is_file(),
            "creating an alias must preserve the build artifact"
        );
        let alias = desktop_title_alias(&binary, "Browser Fixture");
        assert_eq!(
            std::fs::read(&alias).unwrap(),
            std::fs::read(&binary).unwrap()
        );
        assert_eq!(desktop_title_alias(&binary, "../escape"), binary);
        std::fs::remove_dir_all(tmp).unwrap();
    }

    #[test]
    fn build_title_uses_resolved_app_metadata() {
        let tmp = std::env::temp_dir().join(format!("day-build-title-{}", std::process::id()));
        std::fs::create_dir_all(&tmp).unwrap();
        std::fs::write(
            tmp.join("Cargo.toml"),
            "[package]\nname = 'fork-games'\nversion = '1.0.0'\n",
        )
        .unwrap();
        std::fs::write(tmp.join("Day.toml"), "schema = 1\n[app]\nid = 'dev.example.games'\ntitle = 'Fork Games'\n[app.macos]\ntitle = 'Mac Games'\n[app.macos-appkit]\ntitle = 'Native Games'\n").unwrap();
        let mut project = crate::meta::find_project(Some(&tmp)).unwrap();
        assert_eq!(
            app_identity_env(&project, "android-material")["DAY_APP_TITLE"],
            "Fork Games"
        );
        assert_eq!(
            app_identity_env(&project, "macos-appkit")["DAY_APP_TITLE"],
            "Native Games"
        );
        // Flavor merging updates this same manifest before the build environment is formed.
        project.manifest.app.title = Some("Fair Games".into());
        assert_eq!(
            app_identity_env(&project, "ios-uikit")["DAY_APP_TITLE"],
            "Fair Games"
        );
        project.manifest.app.title = None;
        assert_eq!(
            app_identity_env(&project, "ios-uikit")["DAY_APP_TITLE"],
            "fork-games"
        );
        std::fs::remove_dir_all(tmp).unwrap();
    }

    /// Without `--day-src`, every derived path is exactly where it has always been. This is the
    /// half that must not move: an existing project's `build/day/cargo` tree stays valid, and a
    /// flag nobody passed costs nobody a rebuild.
    #[test]
    fn the_default_paths_are_unchanged() {
        let tmp = std::env::temp_dir().join(format!("day-build-root-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).expect("mkdir");
        std::fs::write(
            tmp.join("Cargo.toml"),
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\n",
        )
        .expect("Cargo.toml");
        std::fs::write(
            tmp.join("Day.toml"),
            "schema = 1\n[app]\nid = \"dev.example.app\"\n",
        )
        .expect("Day.toml");
        let project = crate::meta::find_project(Some(&tmp)).expect("project");

        assert_eq!(build_root(&project), project.root.join("build/day"));
        let target = crate::targets::TARGETS
            .iter()
            .find(|t| t.name == "macos-appkit")
            .expect("macos-appkit");
        assert_eq!(
            cargo_dir(&project, target, Profile::Debug),
            project.root.join("build/day/cargo/macos-appkit/debug")
        );
        assert_eq!(
            artifact_stamp(&project, target, Profile::Debug),
            project
                .root
                .join("build/day/artifacts/macos-appkit-debug.path")
        );
        let _ = std::fs::remove_dir_all(&tmp);
    }
}

#[cfg(test)]
mod log_format_tests {
    use super::*;

    #[test]
    fn failed_output_does_not_stop_log_forwarding() {
        struct FlakyOutput {
            attempts: usize,
            bytes: Vec<u8>,
        }
        impl std::io::Write for FlakyOutput {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                self.attempts += 1;
                match self.attempts {
                    1 => Err(std::io::ErrorKind::WouldBlock.into()),
                    2 => Err(std::io::ErrorKind::BrokenPipe.into()),
                    _ => {
                        self.bytes.extend_from_slice(bytes);
                        Ok(bytes.len())
                    }
                }
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let mut output = FlakyOutput {
            attempts: 0,
            bytes: Vec::new(),
        };
        write_log_line(&mut output, "blocked");
        write_log_line(&mut output, "closed");
        write_log_line(&mut output, "recovered");
        assert_eq!(output.bytes, b"recovered\n");
    }

    /// What the terminal actually receives, escapes and all, with ESC made visible.
    fn rendered(stream: LogStream, line: &str) -> String {
        format_log("macos-appkit", stream, line).replace('\u{1b}', "^")
    }

    #[test]
    fn a_level_line_is_colored_by_level_not_by_stream() {
        // Day's logger sends every level to stderr, so these all arrive on `Err`. Before, that
        // made the whole run yellow; each must now carry its own color.
        let err = rendered(LogStream::Err, "ERROR my_app: the database is unreadable");
        assert!(err.starts_with("^[31m[macos-appkit] ERROR^[0m "), "{err}");
        let info = rendered(LogStream::Err, "INFO  my_app: importing 412 rows");
        assert!(info.starts_with("^[32m[macos-appkit] INFO ^[0m "), "{info}");
        let debug = rendered(LogStream::Err, "DEBUG day_core::nav: restoring");
        assert!(
            debug.starts_with("^[34m[macos-appkit] DEBUG^[0m "),
            "{debug}"
        );
    }

    #[test]
    fn the_level_column_keeps_its_padding_and_the_message_stays_plain() {
        // Splitting on the first space eats the logger's alignment; it has to be put back, or
        // `WARN`/`INFO` lines sit a column left of `ERROR`/`DEBUG`.
        assert_eq!(
            rendered(LogStream::Err, "WARN  day_toolkit_gtk: no bundled font"),
            "^[33m[macos-appkit] WARN ^[0m day_toolkit_gtk: no bundled font"
        );
    }

    #[test]
    fn a_line_with_no_level_keeps_the_stream_color() {
        // A bare `println!`, a Qt warning, a raw logcat line: nothing to read a level from.
        assert_eq!(
            rendered(LogStream::Out, "just some output"),
            "^[34m[macos-appkit]^[0m just some output"
        );
        assert_eq!(
            rendered(LogStream::Err, "QWidget: cannot create"),
            "^[33m[macos-appkit]^[0m QWidget: cannot create"
        );
        // A lone word can't be split into level + rest, and must not panic.
        assert!(rendered(LogStream::Err, "ERROR").contains("[macos-appkit]^[0m ERROR"));
    }
}

#[cfg(test)]
mod headless_tests {
    use super::*;

    #[test]
    fn an_environment_display_is_inherited_as_is() {
        let tmp = std::env::temp_dir().join(format!("day-session-display-{}", std::process::id()));
        std::fs::create_dir_all(&tmp).unwrap();
        let display = OsString::from(":0");
        assert_eq!(
            session_display(Some(&display), None, Some(&tmp)),
            SessionDisplay::Inherited
        );
        let wayland = OsString::from("wayland-1");
        assert_eq!(
            session_display(None, Some(&wayland), Some(&tmp)),
            SessionDisplay::Inherited
        );
        // An empty variable is as good as unset.
        let empty = OsString::new();
        assert_eq!(
            session_display(Some(&empty), Some(&empty), Some(&tmp)),
            SessionDisplay::None
        );
        // No runtime dir, or one with no socket in it: nothing to find.
        assert_eq!(session_display(None, None, None), SessionDisplay::None);
        std::fs::write(tmp.join("wayland-0.lock"), "").unwrap();
        std::fs::write(tmp.join("wayland-0"), "a plain file, not a socket").unwrap();
        assert_eq!(
            session_display(None, None, Some(&tmp)),
            SessionDisplay::None
        );
        std::fs::remove_dir_all(&tmp).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_wayland_socket_in_the_runtime_dir_is_the_session_display() {
        let tmp = std::env::temp_dir().join(format!("day-wayland-socket-{}", std::process::id()));
        std::fs::create_dir_all(&tmp).unwrap();
        // The lock sidecar and a higher-numbered socket must not win over `wayland-0`.
        std::fs::write(tmp.join("wayland-0.lock"), "").unwrap();
        let _s1 = std::os::unix::net::UnixListener::bind(tmp.join("wayland-1")).unwrap();
        assert_eq!(
            session_display(None, None, Some(&tmp)),
            SessionDisplay::WaylandSocket("wayland-1".into())
        );
        let _s0 = std::os::unix::net::UnixListener::bind(tmp.join("wayland-0")).unwrap();
        assert_eq!(
            session_display(None, None, Some(&tmp)),
            SessionDisplay::WaylandSocket("wayland-0".into())
        );
        std::fs::remove_dir_all(&tmp).unwrap();
    }

    #[test]
    fn linux_without_a_display_wraps_both_toolkits_in_xvfb() {
        // qt too, not offscreen: without a display server there is nothing to broker X
        // selections, so under offscreen the system clipboard read back nothing and every
        // copy/paste walkthrough step failed.
        for toolkit in ["gtk", "qt"] {
            assert_eq!(
                headless_wrap(toolkit, "linux", false, 960.0, 640.0),
                HeadlessWrap::Xvfb {
                    width: 960,
                    height: 640
                }
            );
        }
    }

    #[test]
    fn a_display_or_a_nonlinux_host_or_a_foreign_toolkit_runs_bare() {
        assert_eq!(
            headless_wrap("gtk", "linux", true, 1.0, 1.0),
            HeadlessWrap::None
        );
        assert_eq!(
            headless_wrap("gtk", "macos", false, 1.0, 1.0),
            HeadlessWrap::None
        );
        // External toolkits (Stage 0) own their headless behavior.
        assert_eq!(
            headless_wrap("wxwidgets", "linux", false, 1.0, 1.0),
            HeadlessWrap::None
        );
    }
}

/// The deadline the device paths depend on: a tool that waits forever must not be able to make
/// `day launch` wait forever. Unix-only, because the fixtures are `sleep` and `echo`.
#[cfg(all(test, unix))]
mod wait_tests {
    use super::*;

    #[test]
    fn a_command_that_will_not_finish_is_killed_and_reported_unfinished() {
        let start = Instant::now();
        assert!(
            status_within(Command::new("sleep").arg("30"), Duration::from_millis(300)).is_none()
        );
        assert!(
            output_within(Command::new("sleep").arg("30"), Duration::from_millis(300)).is_none()
        );
        // Both waits together, nowhere near the 30s the children asked for.
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "waited {:?}",
            start.elapsed()
        );
    }

    #[test]
    fn a_command_that_finishes_reports_its_status_and_output() {
        let status = status_within(&mut Command::new("true"), Duration::from_secs(30));
        assert!(status.is_some_and(|s| s.success()));
        let out = output_within(Command::new("echo").arg("ok"), Duration::from_secs(30))
            .expect("echo finishes well inside 30s");
        assert!(out.status.success());
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "ok");
    }
}

/// `day open -t <target>`: open the target's host project in the IDE that owns it. The caller
/// has already run `crate::icon::ensure`, so the catalogs and media the project references
/// exist. Xcode and DevEco Studio are macOS applications; Android Studio is opened through
/// `open -a` on macOS and the `studio` launcher elsewhere.
pub fn native_project(
    project: &Project,
    target: &'static crate::targets::Target,
) -> Result<(PathBuf, &'static str), String> {
    let pair = match target.name {
        "ios-uikit" => {
            crate::mobile::prepare_ios(project)?;
            (crate::xcode::ensure(project, "ios")?, "Xcode")
        }
        "macos-appkit" => {
            crate::xcconfig::write_generated(project, "macos")?;
            crate::mobile::sync_macos_usage_descriptions(project)?;
            crate::resources::stage(project, target)?;
            crate::pieces::write_macos_pieces(project)?;
            (crate::xcode::ensure(project, "macos")?, "Xcode")
        }
        "android-material" => (
            crate::native_host::prepare_android(project)?,
            "Android Studio",
        ),
        "harmony-arkui" => (crate::ohos::staged_harmony_dir(project), "DevEco-Studio"),
        other => return Err(format!("{other} has no native IDE project to open")),
    };
    if !pair.0.exists() {
        return Err(format!(
            "{} is missing — the {} host was never scaffolded",
            pair.0.display(),
            pair.1
        ));
    }
    Ok(pair)
}

pub fn open_native(dir: &Path, app: &str) -> Result<(), crate::cli::CliError> {
    if !dir.exists() {
        return Err(crate::cli::CliError::usage(format!(
            "{} is missing — the {app} host project was never scaffolded",
            dir.display()
        )));
    }
    status(
        "Opening",
        &format!("{} in {app}", crate::git::display_path(dir)),
    );
    let ok = if cfg!(target_os = "macos") {
        let mut cmd = Command::new("open");
        if app != "Xcode" {
            cmd.arg("-a").arg(app);
        }
        cmd.arg(dir).status().is_ok_and(|s| s.success())
    } else {
        app == "Android Studio"
            && ["studio", "studio.sh", "studio64"]
                .iter()
                .any(|bin| Command::new(bin).arg(dir).spawn().is_ok())
    };
    if ok {
        Ok(())
    } else {
        Err(crate::cli::CliError::env(format!(
            "could not open {app}: it is not installed here, or not on PATH — open {} yourself",
            dir.display()
        )))
    }
}

#[cfg(test)]
mod rust_target_tests {
    use super::missing_rust_targets;

    /// What `rustup target add` is asked for: the wanted triples the installed list lacks,
    /// matched whole (a `wasm32-unknown-unknown` line is not `wasm32-unknown`).
    #[test]
    fn only_the_absent_targets_are_installed() {
        let installed =
            "aarch64-apple-darwin\nwasm32-unknown-unknown (installed)\n  aarch64-apple-ios-sim\n";
        assert_eq!(
            missing_rust_targets(installed, &["aarch64-apple-ios-sim", "aarch64-apple-ios"]),
            ["aarch64-apple-ios"]
        );
        assert_eq!(
            missing_rust_targets(installed, &["wasm32-unknown-unknown", "wasm32-unknown"]),
            ["wasm32-unknown-unknown", "wasm32-unknown"],
            "a decorated line does not match, so it is re-added, which rustup treats as a no-op"
        );
        assert_eq!(
            missing_rust_targets(installed, &["aarch64-apple-darwin"]),
            [] as [std::string::String; 0]
        );
    }
}

#[cfg(test)]
mod snap_env_tests {
    use super::snap_env_edits;
    use std::collections::BTreeMap;

    fn env(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    fn edit(name: &str, value: Option<&str>) -> (String, Option<String>) {
        (name.to_string(), value.map(str::to_string))
    }

    /// A plain environment, snap names included, is left alone.
    #[test]
    fn no_snap_traces_no_edits() {
        let e = env(&[
            ("LD_LIBRARY_PATH", "/opt/qt/lib:/usr/local/lib"),
            ("XDG_DATA_DIRS", "/usr/share:/var/lib/snapd/desktop"),
            ("PATH", "/snap/bin:/usr/bin"),
        ]);
        assert_eq!(
            snap_env_edits(&e),
            [] as [(
                std::string::String,
                std::option::Option<std::string::String>
            ); 0]
        );
    }

    /// Snap runtime entries go; the user's own entries stay in order; an emptied list goes whole.
    #[test]
    fn snap_entries_are_dropped() {
        let e = env(&[
            (
                "LD_LIBRARY_PATH",
                "/snap/core20/current/lib/x86_64-linux-gnu:/opt/qt/lib",
            ),
            (
                "GIO_MODULE_DIR",
                "/snap/code/200/usr/lib/x86_64-linux-gnu/gio/modules",
            ),
            ("LD_PRELOAD", "/snap/code/200/lib/a.so /usr/lib/b.so"),
        ]);
        assert_eq!(
            snap_env_edits(&e),
            [
                edit("LD_LIBRARY_PATH", Some("/opt/qt/lib")),
                edit("LD_PRELOAD", Some("/usr/lib/b.so")),
                edit("GIO_MODULE_DIR", None),
            ]
        );
    }

    /// VS Code's saved pre-snap values come back, an empty one meaning "was unset", and the
    /// markers themselves are cleared.
    #[test]
    fn vscode_saved_values_are_restored() {
        let e = env(&[
            (
                "GTK_PATH",
                "/snap/code/200/usr/lib/x86_64-linux-gnu/gtk-3.0",
            ),
            ("GTK_PATH_VSCODE_SNAP_ORIG", ""),
            ("XDG_DATA_DIRS", "/snap/code/200/usr/share:/usr/share"),
            (
                "XDG_DATA_DIRS_VSCODE_SNAP_ORIG",
                "/usr/local/share:/usr/share",
            ),
        ]);
        assert_eq!(
            snap_env_edits(&e),
            [
                edit("GTK_PATH_VSCODE_SNAP_ORIG", None),
                edit("GTK_PATH", None),
                edit("XDG_DATA_DIRS_VSCODE_SNAP_ORIG", None),
                edit("XDG_DATA_DIRS", Some("/usr/local/share:/usr/share")),
            ]
        );
    }

    /// A restored value that itself still names the snap is scrubbed too, as one final edit.
    #[test]
    fn restored_value_is_scrubbed() {
        let e = env(&[
            ("LD_LIBRARY_PATH", "/snap/core20/current/lib"),
            (
                "LD_LIBRARY_PATH_VSCODE_SNAP_ORIG",
                "/snap/other/lib:/opt/lib",
            ),
        ]);
        assert_eq!(
            snap_env_edits(&e),
            [
                edit("LD_LIBRARY_PATH_VSCODE_SNAP_ORIG", None),
                edit("LD_LIBRARY_PATH", Some("/opt/lib")),
            ]
        );
    }
}

#[cfg(test)]
mod ci_tests {
    use super::ci_in;

    fn env(pairs: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<String> {
        move |name| {
            pairs
                .iter()
                .find(|(k, _)| *k == name)
                .map(|(_, v)| (*v).to_owned())
        }
    }

    #[test]
    fn ci_is_read_from_the_services_variables() {
        assert!(!ci_in(env(&[])));
        assert!(ci_in(env(&[("CI", "true")])));
        assert!(ci_in(env(&[("CI", "1")])));
        assert!(ci_in(env(&[("TF_BUILD", "True")])));
        assert!(ci_in(env(&[("GITHUB_ACTIONS", "true")])));
        // An explicit `CI=false` wins over a service's own variable; an empty one says nothing.
        assert!(!ci_in(env(&[
            ("CI", "false"),
            ("JENKINS_URL", "http://ci")
        ])));
        assert!(!ci_in(env(&[("CI", "0")])));
        assert!(!ci_in(env(&[("CI", "False")])));
        assert!(!ci_in(env(&[("CI", "no")])));
        assert!(!ci_in(env(&[("CI", ""), ("TF_BUILD", "")])));
        // Generic names a developer may export at home say nothing on their own.
        assert!(!ci_in(env(&[("BUILD_NUMBER", "42")])));
        assert!(!ci_in(env(&[("CONTINUOUS_INTEGRATION", "true")])));
    }
}
