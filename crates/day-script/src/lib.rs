// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

//! day-script: the embedded dayscript engine (DESIGN.md §14). Bind-only-when-invited: the
//! server starts only when `DAYSCRIPT_PORT` + `DAYSCRIPT_TOKEN` are present in the environment
//! (never otherwise), listens on 127.0.0.1, and accepts only the step catalog. Steps execute
//! as synthesized Day events on the main thread between flushes, deterministic and
//! toolkit-uniform. Locator steps get an implicit bounded wait (default 5s).

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use day_core::{NodeProbe, rnode_to_id, with_tree};

/// The dayscript **recorder** and in-process **playback** (§14.6): capture the events an app
/// receives back into a replayable dayscript, and replay one against the live UI. See
/// [`record::start`]/[`record::play`].
pub mod record;
pub use record::play;
/// The in-app test runner behind `day test` (docs/testing.md).
pub mod conformance;
mod memory;
mod memory_watch;
/// The PNG reader behind `sample_pixel` (docs/testing.md).
pub mod png;

/// How long one dispatch may wait for the main thread before the step is failed.
///
/// This is not the step's implicit-wait budget ([`DEFAULT_TIMEOUT_SECS`], §14.3). That one governs
/// re-asking a question whose answer may change ("is it visible yet?"). This one governs a main
/// thread that has not answered *at all*: a CI runner compositing its first frame on a shared vCPU,
/// a debug build faulting in pages, a compositor stall. Those are properties of the machine, not of
/// the script, which is why `DAY_SCRIPT_MAIN_TIMEOUT_SECS` can raise it without editing a
/// walkthrough. It was a flat 10s, and a single Windows runner hiccup mid-walkthrough was enough to
/// fail an otherwise perfect 407-step run.
pub const DEFAULT_MAIN_TIMEOUT_SECS: f64 = 30.0;

// Preserve the embedded engine's public protocol API; the definitions live in the leaf crate.
pub use day_script_protocol::{
    DEFAULT_TIMEOUT_SECS, DialogMode, PixelSample, Reply, Request, Step,
};

/// `size_class:`'s `width:` spelling → the class. Kebab-case, matching how the docs name them.
fn parse_width_class(s: &str) -> Option<day_spec::WidthClass> {
    use day_spec::WidthClass as W;
    match s {
        "compact" => Some(W::Compact),
        "medium" => Some(W::Medium),
        "expanded" => Some(W::Expanded),
        "large" => Some(W::Large),
        "extra-large" => Some(W::ExtraLarge),
        _ => None,
    }
}

/// `size_class:`'s `height:` spelling → the class.
fn parse_height_class(s: &str) -> Option<day_spec::HeightClass> {
    use day_spec::HeightClass as H;
    match s {
        "compact" => Some(H::Compact),
        "medium" => Some(H::Medium),
        "expanded" => Some(H::Expanded),
        _ => None,
    }
}

/// The `undo:`/`redo:` steps' shared body: through the installed bridge, or a non-retryable
/// failure when the app has no undo stack.
fn drive_undo(redo: bool) -> Result<Reply, Reply> {
    if day_core::invoke_undo(redo) {
        day_reactive::flush_sync();
        Ok(Reply::ok())
    } else {
        Err(Reply::fail("no undo stack installed".to_string(), false))
    }
}

// ---------------------------------------------------------------------------
// Engine activation + server
// ---------------------------------------------------------------------------

/// Start the engine iff invited via env (call before `launch_with`; inert otherwise).
pub fn init() {
    // Recording (§14.6) is independent of the socket engine: `DAY_RECORD=<path>` (from `day launch
    // --record`, or set directly) starts a headless recorder that continuously flushes a replayable
    // dayscript to that file for the app's lifetime; no port/token needed. Checked before the
    // engine gate so `--record` works on an ordinary launch, and on every backend that calls
    // `init()`.
    if let Some(path) = std::env::var_os("DAY_RECORD").filter(|p| !p.is_empty()) {
        record::start_to_file(path);
    }
    // `DAY_LOG_ACTIONS=1` narrates every action to stdout without recording anything (§14.6): the
    // same lines a recording echoes. An app can also switch it on for itself with
    // `day::record::log_actions(true)`; the env var is here so any app gets it without a rebuild.
    if std::env::var("DAY_LOG_ACTIONS").is_ok_and(|v| v == "1") {
        record::log_actions(true);
    }
    let (Ok(port), Ok(token)) = (
        std::env::var("DAYSCRIPT_PORT"),
        std::env::var("DAYSCRIPT_TOKEN"),
    ) else {
        return;
    };
    let Ok(port) = port.parse::<u16>() else {
        return;
    };
    std::thread::spawn(move || serve(port, &token));
}

// ---------------------------------------------------------------------------
// Web transport (docs/web.md): the host page pipes newline-JSON request lines from a
// WebSocket into [`web_line`], and replies leave through the sender given to [`web_init`]
// (the day-cli dev server bridges that WebSocket to the same TCP protocol the runner
// already speaks, so `day drive`/`--script` are unchanged). Everything runs on the one
// wasm thread: the implicit bounded wait reschedules through the delayed poster instead
// of sleeping, and there is no `Instant` (it traps on wasm), so attempts are counted.
// ---------------------------------------------------------------------------

/// Retry cadence of the implicit bounded wait, shared by both transports.
const RETRY_MS: u32 = 100;

#[cfg(target_arch = "wasm32")]
mod web {
    use super::*;
    use std::cell::RefCell;

    /// One reply line out to the page (installed by [`web_init`]).
    type WebSender = Box<dyn Fn(&str)>;

    thread_local! {
        /// (token, reply sender) once [`web_init`] ran; requests before/without it are dropped.
        static WEB: RefCell<Option<(String, WebSender)>> = const { RefCell::new(None) };
        static WATCH: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    }

    /// Arm the web transport: `token` authenticates each request (the query-parameter
    /// spelling of `DAYSCRIPT_TOKEN`), `send` carries one reply line back to the page.
    pub fn web_init(token: String, send: impl Fn(&str) + 'static) {
        WATCH.with(|w| w.set(w.get() + 1));
        WEB.with(|w| *w.borrow_mut() = Some((token, Box::new(send))));
    }

    /// One request line from the page. Executes on the main thread now; a retryable failure
    /// reschedules itself until the shared step timeout is spent, then the reply goes out
    /// through the sender. Requests are answered in order because the runner awaits each
    /// reply before sending the next step.
    pub fn web_line(line: &str) {
        let reply = match serde_json::from_str::<Request>(line.trim()) {
            Ok(req) => {
                let authed =
                    WEB.with(|w| w.borrow().as_ref().is_some_and(|(t, _)| *t == req.token));
                if authed {
                    if let Step::MemoryWatch { interval_ms } = req.step {
                        if !memory_watch::valid_interval(interval_ms) {
                            send_reply(&Reply::fail(
                                "memory_watch interval must be 0 or 100..60000 ms",
                                false,
                            ));
                            return;
                        }
                        let generation = WATCH.with(|w| {
                            w.set(w.get() + 1);
                            w.get()
                        });
                        send_reply(&memory_watch::sample());
                        if interval_ms > 0 {
                            watch_tick(generation, interval_ms as u32);
                        }
                        send_reply(&Reply::ok());
                        return;
                    }
                    let budget_ms = (req.step.wait_budget_secs() * 1000.0) as u32;
                    attempt(req.step, budget_ms, next_capture_revision());
                    return;
                }
                Reply::fail("bad token", false)
            }
            Err(e) => Reply::fail(format!("bad request: {e}"), false),
        };
        send_reply(&reply);
    }

    fn attempt(step: Step, remaining_ms: u32, revision: u32) {
        let reply = exec(step.clone(), revision);
        if reply.ok || !reply.retryable || remaining_ms == 0 {
            send_reply(&reply);
            return;
        }
        let interval = if reply.capture_pending { 16 } else { RETRY_MS };
        let delay = interval.min(remaining_ms);
        day_reactive::on_main_delayed(delay, move || attempt(step, remaining_ms - delay, revision));
    }

    fn watch_tick(generation: u64, interval: u32) {
        day_reactive::on_main_delayed(interval, move || {
            if WATCH.with(std::cell::Cell::get) == generation {
                send_reply(&memory_watch::sample());
                watch_tick(generation, interval);
            }
        });
    }

    fn send_reply(reply: &Reply) {
        let mut out = serde_json::to_string(reply).unwrap_or_else(|_| "{\"ok\":false}".into());
        out.push('\n');
        WEB.with(|w| {
            if let Some((_, send)) = w.borrow().as_ref() {
                send(&out);
            }
        });
    }
}
#[cfg(target_arch = "wasm32")]
pub use web::{web_init, web_line};

fn serve(port: u16, token: &str) {
    // Give the app time to mount before binding traffic arrives.
    std::thread::sleep(Duration::from_millis(300));
    serve_connections(
        || bind_listener(port),
        |listener| {
            let (stream, _) = listener.accept()?;
            handle_conn(stream, token);
            Ok(())
        },
    );
}

// iOS can invalidate a listening socket across suspension. Every subsequent accept on
// that descriptor can then fail immediately, even when no client is connecting.
fn serve_connections<L>(
    mut bind: impl FnMut() -> Option<L>,
    mut accept: impl FnMut(&L) -> std::io::Result<()>,
) {
    let mut replacing = false;
    while let Some(listener) = bind() {
        let error = loop {
            match accept(&listener) {
                Ok(()) => replacing = false,
                Err(error) => break error,
            }
        };
        if replacing {
            log::error!(
                "day-script: replacement listener also failed ({error}); stopping the script server"
            );
            return;
        }
        log::warn!("day-script: accept failed ({error}); reopening the listener");
        drop(listener);
        replacing = true;
        std::thread::sleep(Duration::from_millis(250));
    }
}

fn bind_listener(port: u16) -> Option<TcpListener> {
    // Retry, because the port is a fixed per-target number and a capture sweep relaunches the
    // app on it every variant: the previous instance can still be letting go of the socket when
    // this one starts. Giving up on the first EADDRINUSE is what made that silent: the engine
    // thread ended, the app carried on without one, and the runner then talked to
    // whatever was still listening. That is the previous variant's app, which shares this run's
    // token and answers every step, so a locale sweep re-photographs the earlier locale instead
    // of failing.
    let deadline = std::time::Instant::now() + Duration::from_secs(15);
    let mut said = false;
    loop {
        match TcpListener::bind(("127.0.0.1", port)) {
            Ok(listener) => return Some(listener),
            Err(e) if std::time::Instant::now() < deadline => {
                // Once, not per attempt: a sweep that waits a second or two per variant would
                // otherwise bury the run's own output.
                if !said {
                    said = true;
                    log::warn!("day-script: 127.0.0.1:{port} still busy ({e}) — waiting for it");
                }
                std::thread::sleep(Duration::from_millis(250));
            }
            Err(e) => {
                // Loud: an app with no engine looks exactly like a healthy one until a script
                // drives the wrong process.
                log::error!(
                    "day-script: bind 127.0.0.1:{port} failed after 15s: {e} — this app has NO \
                     dayscript engine; anything driving this port is reaching a DIFFERENT process"
                );
                return None;
            }
        }
    }
}

fn handle_conn(stream: TcpStream, token: &str) {
    let _ = stream.set_nodelay(true);
    let _ = stream.set_write_timeout(Some(Duration::from_secs(15)));
    let mut reader = BufReader::new(stream.try_clone().expect("clone stream"));
    let writer = Arc::new(std::sync::Mutex::new(stream));
    let mut watch = None;
    let mut line = String::new();
    loop {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        let reply = match serde_json::from_str::<Request>(line.trim()) {
            Ok(req) if req.token == token => {
                if let Step::MemoryWatch { interval_ms } = req.step {
                    if memory_watch::valid_interval(interval_ms) {
                        drop(watch.take());
                        if interval_ms > 0 {
                            watch = Some(memory_watch::Watch::start(writer.clone(), interval_ms));
                        }
                        Reply::ok()
                    } else {
                        Reply::fail("memory_watch interval must be 0 or 100..60000 ms", false)
                    }
                } else {
                    run_step_with_wait(&req.step)
                }
            }
            Ok(_) => Reply::fail("bad token", false),
            Err(e) => Reply::fail(format!("bad request: {e}"), false),
        };
        let mut out = serde_json::to_string(&reply).unwrap_or_else(|_| "{\"ok\":false}".into());
        out.push('\n');
        if writer.lock().unwrap().write_all(out.as_bytes()).is_err() {
            return;
        }
    }
}

/// How many times in a row a failed window snapshot is retried before the engine answers
/// "unsupported" (the `screenshot` step): about three seconds at [`RETRY_MS`].
const SNAPSHOT_RETRIES: u32 = 30;
/// Consecutive failed snapshots of the current `screenshot` step.
static SNAPSHOT_MISSES: AtomicU32 = AtomicU32::new(0);
/// A snapshot has succeeded in this process, so a failure is a window not ready, not a backend
/// that cannot capture.
static SNAPSHOT_WORKS: AtomicBool = AtomicBool::new(false);
/// The retries ran out before any snapshot ever succeeded: this backend does not capture, and
/// later `screenshot` steps answer "unsupported" at once.
static SNAPSHOT_NEVER: AtomicBool = AtomicBool::new(false);

/// How many retries a `focus` step waits for the toolkit's focus report before passing
/// without it: about a second at [`RETRY_MS`].
const FOCUS_WAIT_POLLS: u32 = 10;
/// Retries the current `focus` step has spent waiting for its focus report.
static FOCUS_WAITS: AtomicU32 = AtomicU32::new(0);

/// Implicit bounded wait (§14.3): retryable failures poll on the main thread until timeout
/// (the shared default, or the step's `timeout_secs` where it declares one).
static CAPTURE_REVISION: AtomicU32 = AtomicU32::new(1);
fn next_capture_revision() -> u32 {
    CAPTURE_REVISION.fetch_add(1, Ordering::Relaxed)
}

/// Run one step on the calling thread, which must be Day's UI thread with a tree installed:
/// the entry a harness that already sits on that thread (the mock, `cargo test`) uses instead
/// of the socket.
#[must_use]
pub fn step(step: Step) -> Reply {
    exec(step, next_capture_revision())
}

fn run_step_with_wait(step: &Step) -> Reply {
    let revision = next_capture_revision();
    let budget = Duration::from_secs_f64(step.wait_budget_secs());
    let deadline = Instant::now() + budget;
    let main_budget = main_thread_budget(budget);
    loop {
        let reply = run_on_main(step.clone(), main_budget, revision);
        if reply.ok || !reply.retryable || Instant::now() > deadline {
            return reply;
        }
        let retry_ms = if reply.capture_pending { 16 } else { RETRY_MS };
        std::thread::sleep(Duration::from_millis(u64::from(retry_ms)));
    }
}

/// The main-thread budget for one dispatch: [`DEFAULT_MAIN_TIMEOUT_SECS`], overridable by
/// `DAY_SCRIPT_MAIN_TIMEOUT_SECS`, and never shorter than the step's wait budget: a step that
/// declares `timeout_secs: 60` is saying the app may legitimately take that long.
fn main_thread_budget(step_budget: Duration) -> Duration {
    let secs = std::env::var("DAY_SCRIPT_MAIN_TIMEOUT_SECS")
        .ok()
        .and_then(|v| v.parse::<f64>().ok())
        .filter(|v| v.is_finite() && *v > 0.0)
        .unwrap_or(DEFAULT_MAIN_TIMEOUT_SECS);
    Duration::from_secs_f64(secs).max(step_budget)
}

fn run_on_main(step: Step, budget: Duration, revision: u32) -> Reply {
    // The engine can take a step before the backend has started and installed its main-thread
    // poster (a runner connecting during a slow launch). Nothing can reach the UI thread yet,
    // so the step goes back to the bounded wait as "not there yet", the same answer as a tree
    // that is not built.
    if !day_reactive::has_main_poster() {
        return Reply::fail(
            "the app is still starting (its UI thread is not running yet)",
            true,
        );
    }
    let (tx, rx) = mpsc::sync_channel::<Reply>(1);
    // A dispatch that times out leaves its closure queued on the main thread, where it would run
    // later and apply a `navigate`/`tap` the runner has already given up on, moving the app to a
    // state the rest of the script does not expect, so the real damage shows up as a later step
    // failing for no visible reason. The flag makes an abandoned dispatch a no-op. (It is checked
    // before `exec`, so a dispatch that starts in the instant before the timeout still runs; that
    // window is inherent without cancelling work already on the main thread.)
    let abandoned = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&abandoned);
    day_reactive::on_main(move || {
        if flag.load(Ordering::SeqCst) {
            return;
        }
        // The engine listens from the moment `day_script::init` runs, which is before the
        // backend has built the tree; a runner that connects during a slow startup (day-piece-crash-reporter
        // reconciling a crash from the previous launch is the reliable way to be slow) can land
        // a step in that window. Answering "retryable" hands it back to the bounded wait, which
        // is exactly the "not there yet" case that machinery exists for; running it anyway would
        // panic inside `with_tree`.
        if !day_core::has_tree() {
            let _ = tx.send(Reply::fail("the app is still starting", true));
            return;
        }
        let _ = tx.send(exec(step, revision));
    });
    if let Ok(reply) = rx.recv_timeout(budget) {
        reply
    } else {
        abandoned.store(true, Ordering::SeqCst);
        Reply {
            main_thread_stalled: true,
            ..Reply::fail(
                format!(
                    "main thread did not respond within {:.0}s — raise \
                     DAY_SCRIPT_MAIN_TIMEOUT_SECS if this machine is just slow",
                    budget.as_secs_f64()
                ),
                false,
            )
        }
    }
}

// ---------------------------------------------------------------------------
// Step execution (main thread; events go through the normal Day path)
// ---------------------------------------------------------------------------

/// Resolve a Fluent key (+ JSON args) in the current locale: the shared engine for the
/// `key:`-flavored script fields (`assert_text`, input).
/// Walk the app-menu model for `Action` leaves matching the `menu:` step's target: by
/// exact label, or (when the step used `key:`) by the role's core-catalog key (the
/// injected Preferences item carries an empty label; its role is its identity). `path`
/// filters by ancestor submenu labels (suffix match). Returns `(id, enabled, trail)`.
/// `[shift, primary, alt]` (with `cmd`/`ctrl` accepted for `primary`) → the day mask.
fn parse_modifiers(names: &[String]) -> day_spec::Modifiers {
    use day_spec::Modifiers;
    let mut m = Modifiers::NONE;
    for n in names {
        match n.to_ascii_lowercase().as_str() {
            "shift" => m |= Modifiers::SHIFT,
            "primary" | "cmd" | "ctrl" | "meta" => m |= Modifiers::PRIMARY,
            "alt" | "option" => m |= Modifiers::ALT,
            _ => {}
        }
    }
    m
}

fn find_menu_actions(
    items: &[day_spec::MenuItem],
    target_label: &str,
    target_key: Option<&str>,
    target_id: Option<&str>,
    path: &[(String, String)],
) -> Vec<(u64, bool, Vec<String>)> {
    // Mirrors day-pieces' role_catalog_key (docs/menus.md), the stable `day_*` key set.
    fn role_key(role: day_spec::MenuRole) -> &'static str {
        use day_spec::MenuRole as R;
        match role {
            R::Cut => "day_cut",
            R::Copy => "day_copy",
            R::Paste => "day_paste",
            R::SelectAll => "day_select_all",
            R::Undo => "day_undo",
            R::Redo => "day_redo",
            R::Delete => "day_delete",
            R::About => "day_about",
            R::Quit => "day_quit",
            R::Preferences => "day_preferences",
            R::Minimize => "day_minimize",
            R::CloseWindow => "day_close",
            R::Fullscreen => "day_fullscreen",
            R::NewWindow => "day_new_window",
            R::CheckForUpdates => "day_check_for_updates",
        }
    }
    #[allow(clippy::too_many_arguments)]
    fn walk(
        items: &[day_spec::MenuItem],
        trail: &mut Vec<String>,
        target_label: &str,
        target_key: Option<&str>,
        target_id: Option<&str>,
        path: &[(String, String)],
        out: &mut Vec<(u64, bool, Vec<String>)>,
    ) {
        for it in items {
            match it {
                day_spec::MenuItem::Action {
                    id,
                    action,
                    label,
                    enabled,
                    role,
                    ..
                } => {
                    // An `id:` step is an exact address and nothing else may answer it: matching
                    // the label too would let a step that named a missing id quietly hit some
                    // other item whose title happened to read the same.
                    let by_id = target_id.is_some_and(|w| id.as_deref() == Some(w));
                    let by_label =
                        target_id.is_none() && !label.is_empty() && label == target_label;
                    let by_key = target_id.is_none()
                        && target_key.is_some_and(|k| role.is_some_and(|r| role_key(r) == k));
                    let path_ok = path.is_empty()
                        || (path.len() <= trail.len()
                            && trail[trail.len() - path.len()..]
                                .iter()
                                .zip(path)
                                .all(|(seen, want)| seen == &want.0 || seen == &want.1));
                    if (by_id || by_label || by_key) && path_ok {
                        out.push((*action, *enabled, trail.clone()));
                    }
                }
                day_spec::MenuItem::Submenu { label, items, .. } => {
                    trail.push(label.clone());
                    walk(items, trail, target_label, target_key, target_id, path, out);
                    trail.pop();
                }
                day_spec::MenuItem::Separator => {}
            }
        }
    }
    let mut out = Vec::new();
    walk(
        items,
        &mut Vec::new(),
        target_label,
        target_key,
        target_id,
        path,
        &mut out,
    );
    out
}

fn format_key(key: &str, args: Option<BTreeMap<String, serde_json::Value>>) -> String {
    let mut lt = day_localization_ui::tr(key);
    for (name, v) in args.unwrap_or_default() {
        lt = match v {
            serde_json::Value::Number(n) => lt.arg(&name, n.as_f64().unwrap_or(0.0)),
            serde_json::Value::String(s) => lt.arg(&name, s),
            other => lt.arg(&name, other.to_string()),
        };
    }
    lt.format()
}

fn find(id: &str) -> Result<day_core::RNode, Reply> {
    with_tree(|t| t.find_by_id(id)).ok_or_else(|| Reply::fail(format!("no element {id:?}"), true))
}

fn probe(id: &str) -> Result<NodeProbe, Reply> {
    let node = find(id)?;
    with_tree(|t| t.node_probe(node)).ok_or_else(|| Reply::fail("element vanished", true))
}

/// `at` in the node's coordinates, or its center.
fn point_in(node: day_core::RNode, at: Option<[f64; 2]>) -> day_spec::Point {
    match at {
        Some([x, y]) => day_spec::Point::new(x, y),
        None => with_tree(|t| t.node_frame(node)).map_or(day_spec::Point::ZERO, |f| {
            day_spec::Point::new(f.size.width / 2.0, f.size.height / 2.0)
        }),
    }
}

fn emit(id: &str, ev: day_spec::Event) -> Result<(), Reply> {
    let node = find(id)?;
    day_core::enqueue_event(rnode_to_id(node), ev);
    day_reactive::flush_sync();
    Ok(())
}

fn visible(id: &str) -> Result<(), Reply> {
    let node = find(id)?;
    let frame = with_tree(|t| t.node_frame(node));
    match frame {
        Some(f) if f.size.width > 0.0 && f.size.height > 0.0 => Ok(()),
        _ => Err(Reply::fail(format!("{id:?} has no visible frame"), true)),
    }
}

/// `#rrggbb` as its three channels.
fn parse_hex_color(s: &str) -> Option<[u8; 3]> {
    let hex = s.strip_prefix('#')?;
    if hex.len() != 6 {
        return None;
    }
    let channel = |i: usize| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok();
    Some([channel(0)?, channel(2)?, channel(4)?])
}

fn norm(s: &str) -> String {
    day_localization_ui::strip_isolates(s)
}

/// Hosts that present frames of their own (`day_spec::capture::register_hold`) must have them
/// on screen before a capture checkpoint is requested: a frame that lands after the checkpoint
/// commits is not in the capture, and the fence for this revision does not rearm.
fn hosts_settled() -> Result<(), Reply> {
    if day_spec::capture::holds_settled() {
        Ok(())
    } else {
        Err(Reply {
            capture_pending: true,
            ..Reply::fail("waiting for a host's pending frame", true)
        })
    }
}

fn id_catalog() -> Result<&'static day_script_protocol::IdCatalog, String> {
    static CATALOG: std::sync::OnceLock<Result<day_script_protocol::IdCatalog, String>> =
        std::sync::OnceLock::new();
    CATALOG
        .get_or_init(|| {
            Ok(day_script_protocol::IdCatalog {
                schema_version: 1,
                declarations: day_core::element_id::registry()?
                    .iter()
                    .cloned()
                    .map(|d| day_script_protocol::IdDeclaration {
                        family: d.family,
                        keyed: d.keyed,
                        package: d.package,
                        version: d.version,
                        locations: d.locations,
                    })
                    .collect(),
            })
        })
        .as_ref()
        .map_err(Clone::clone)
}

fn exec(step: Step, revision: u32) -> Reply {
    use day_spec::Event;
    use day_spec::present::PresentResult;
    let evidence_class = step.evidence_class();
    let evidence_id = step.element_references().into_iter().next();
    // An optional absent action succeeds without an interaction. Capture presence before
    // executing, since a successful button can remove itself or close its window.
    let absent_optional_action = matches!(&step,
        Step::Tap { id, if_present: true, .. }
        | Step::Select { id, if_present: true, .. }
        | Step::ContextMenu { id, if_present: true, .. } if find(id).is_err());

    let result: Result<Reply, Reply> = (|| {
        match step {
            Step::IdMounted => Ok(Reply {
                data: Some(serde_json::json!(with_tree(|t| t.mounted_id_families()))),
                ..Reply::ok()
            }),
            Step::IdCatalog => {
                let catalog = id_catalog().map_err(|e| Reply::fail(e, false))?;
                Ok(Reply {
                    data: Some(serde_json::to_value(catalog).unwrap()),
                    ..Reply::ok()
                })
            }
            Step::WaitFor { id, .. } | Step::AssertVisible { id } => {
                visible(&id)?;
                Ok(Reply::ok())
            }
            Step::WaitIdle => {
                day_reactive::flush_sync();
                if !with_tree(|t| t.ui_idle()) {
                    return Err(Reply::fail("ui transitions still settling", true));
                }
                Ok(Reply::ok())
            }
            Step::MemoryUsage { fail_if_above } => Ok(memory::sample(fail_if_above)),
            Step::MemoryWatch { .. } => Err(Reply::fail(
                "memory_watch requires a transport connection",
                false,
            )),
            Step::Tap {
                id,
                if_present,
                repeat,
                at,
                modifiers,
            } => {
                // Finding a node is not proof that a user can activate it. In particular,
                // Button's enabled gate silently ignores Pressed while an async operation
                // is finishing. Retry BEFORE dispatch, never replay an accepted action.
                day_reactive::flush_sync();
                if !with_tree(|t| t.ui_idle()) {
                    return Err(Reply::fail("ui transitions still settling", true));
                }
                if if_present && with_tree(|t| t.find_by_id(&id)).is_none() {
                    return Ok(Reply::ok());
                }
                visible(&id)?;
                if !probe(&id)?.enabled {
                    return Err(Reply::fail(format!("{id:?} is disabled"), true));
                }
                // Deliver a button `Pressed` and a gesture `Tap` (at `at`, or the node's local
                // center), so one step exercises buttons (which ignore `Tap`) and
                // shape/`.on_tap` pieces (which ignore `Pressed`) alike; the native
                // recognizers deliver the same `Tap`.
                let node = find(&id)?;
                let point = match at {
                    Some([x, y]) => day_spec::Point::new(x, y),
                    None => with_tree(|t| t.node_frame(node)).map_or(day_spec::Point::ZERO, |f| {
                        day_spec::Point::new(f.size.width / 2.0, f.size.height / 2.0)
                    }),
                };
                // Declared modifiers stand in for held keys while the tap dispatches
                // (`day::modifiers()` answers them), then clear, since a synthetic tap cannot
                // hold a real shift key.
                if !modifiers.is_empty() {
                    day_core::set_modifier_override(Some(parse_modifiers(&modifiers)));
                }
                for _ in 0..repeat.unwrap_or(1).max(1) {
                    day_core::enqueue_event(rnode_to_id(node), Event::Pressed);
                    day_core::enqueue_event(rnode_to_id(node), Event::Tap(point));
                }
                day_reactive::flush_sync();
                day_core::set_modifier_override(None);
                Ok(Reply::ok())
            }
            Step::Key {
                key,
                id,
                modifiers,
                phase,
            } => {
                use day_spec::{KeyEvent, KeyPhase, Modifiers};
                // Keys follow focus, so a synthetic one lands where the platform would put it:
                // on the named piece, else on whatever holds focus. With nothing focused there
                // is no target and the step says so, rather than dropping the key silently the
                // way delivering it to the window used to.
                let target = match &id {
                    Some(id) => rnode_to_id(find(id)?),
                    None => match day_core::focused_node() {
                        Some(n) => rnode_to_id(n),
                        None => {
                            return Err(Reply::fail(
                                "nothing has focus — name an `id`, or `focus:` a piece first",
                                true,
                            ));
                        }
                    },
                };
                let phase = match phase.as_deref() {
                    None | Some("down") => KeyPhase::Down,
                    Some("repeat") => KeyPhase::Repeat,
                    Some("up") => KeyPhase::Up,
                    Some(other) => {
                        return Err(Reply::fail(
                            format!("unknown key phase {other:?} (down, repeat or up)"),
                            false,
                        ));
                    }
                };
                let mut mods = parse_modifiers(&modifiers);
                // The physical Control key (docs/menus.md "The full route") is a key-event
                // modifier `day::modifiers()` does not answer, so it is read off the names.
                if modifiers.iter().any(|n| n.eq_ignore_ascii_case("control")) {
                    mods |= Modifiers::CONTROL;
                }
                // The step's `key:` is the web name; this is where it becomes a typed key.
                // On the full route (docs/menus.md "The full route") a key that types does so
                // here too: a name outside the vocabulary, pressed with nothing but Shift, is
                // the text it types, so `key: a` reaches a terminal the way a real press does.
                let chord = mods.primary() || mods.alt() || mods.control();
                let event = if day_spec::keys::text(target)
                    && !chord
                    && !KeyEvent::NAMED.contains(&key.as_str())
                {
                    KeyEvent::typed_text(key, mods)
                } else {
                    KeyEvent::named(key, mods)
                };
                day_core::enqueue_event(target, Event::Key(event.with_phase(phase)));
                day_reactive::flush_sync();
                Ok(Reply::ok())
            }
            Step::Press { id, at, release } => {
                let node = find(&id)?;
                let location = point_in(node, at);
                day_core::enqueue_event(
                    rnode_to_id(node),
                    Event::Press {
                        pressed: !release,
                        location,
                    },
                );
                day_reactive::flush_sync();
                Ok(Reply::ok())
            }
            Step::LongPress { id, at } => {
                let node = find(&id)?;
                day_core::enqueue_event(rnode_to_id(node), Event::LongPress(point_in(node, at)));
                day_reactive::flush_sync();
                Ok(Reply::ok())
            }
            Step::DoubleTap { id, at } => {
                let node = find(&id)?;
                day_core::enqueue_event(rnode_to_id(node), Event::DoubleTap(point_in(node, at)));
                day_reactive::flush_sync();
                Ok(Reply::ok())
            }
            Step::Touches { id, points, phase } => {
                use day_spec::{Touch, TouchPhase};
                let node = find(&id)?;
                let phase = match phase.as_deref() {
                    None | Some("began") => TouchPhase::Began,
                    Some("moved") => TouchPhase::Moved,
                    Some("ended") => TouchPhase::Ended,
                    Some("cancelled") => TouchPhase::Cancelled,
                    Some(other) => {
                        return Err(Reply::fail(
                            format!(
                                "unknown touch phase {other:?} (began, moved, ended or cancelled)"
                            ),
                            false,
                        ));
                    }
                };
                let touches = points
                    .iter()
                    .zip(0u64..)
                    .map(|(p, i)| Touch::new(i, phase, day_spec::Point::new(p[0], p[1])))
                    .collect();
                day_core::enqueue_event(rnode_to_id(node), Event::Touches(touches));
                day_reactive::flush_sync();
                Ok(Reply::ok())
            }
            Step::Pointer { kind } => {
                let Some(kind) = day_spec::PointerKind::from_name(&kind) else {
                    return Err(Reply::fail(
                        format!("unknown pointer kind {kind:?} (touch, mouse or stylus)"),
                        false,
                    ));
                };
                day_core::enqueue_event(day_spec::WINDOW_NODE, Event::PointerKindChanged(kind));
                day_reactive::flush_sync();
                Ok(Reply::ok())
            }
            Step::Drop {
                id,
                files,
                text,
                at,
                phase,
            } => {
                use day_spec::transfer::{Item, Location, Offer, Operation, Representation};
                let node = find(&id)?;
                // The target sits on the layer `.drop_target` wrapped the piece in: the node
                // itself, or the nearest one above it.
                let mut cur = Some(node);
                let mut target = None;
                while let Some(n) = cur {
                    target = with_tree(|t| t.drop_target(n));
                    if target.is_some() {
                        break;
                    }
                    cur = with_tree(|t| t.parent_of(n));
                }
                let Some(target) = target else {
                    return Err(Reply::fail(format!("{id:?} has no drop target"), true));
                };
                let mut representations = Vec::new();
                if !files.is_empty() {
                    let mut list = String::new();
                    for file in &files {
                        list.push_str("file://");
                        list.push_str(file);
                        list.push_str("\r\n");
                    }
                    representations.push(Representation::new("text/uri-list", list));
                }
                if let Some(text) = text {
                    representations.push(Representation::new("text/plain", text));
                }
                let offer = Offer {
                    items: vec![Item::new(representations)],
                };
                let location = Location {
                    position: point_in(node, at),
                    types: offer.types(),
                    allowed: vec![Operation::Copy, Operation::Move, Operation::Link],
                    local: false,
                };
                match phase.as_deref() {
                    Some("enter") => {
                        if target.proposal(&location) == Operation::None {
                            return Err(Reply::fail(format!("{id:?} refuses this drag"), false));
                        }
                    }
                    Some("leave") => target.leave(),
                    None | Some("drop") => {
                        if target.proposal(&location) == Operation::None
                            || !target.deliver(location, offer)
                        {
                            return Err(Reply::fail(format!("{id:?} refused the drop"), false));
                        }
                    }
                    Some(other) => {
                        return Err(Reply::fail(
                            format!("unknown drop phase {other:?} (enter, leave or drop)"),
                            false,
                        ));
                    }
                }
                day_reactive::flush_sync();
                Ok(Reply::ok())
            }
            Step::Drag {
                id,
                from,
                to,
                steps,
                modifiers,
                velocity,
            } => {
                let node = find(&id)?;
                let (fx, fy) = (from[0], from[1]);
                let (tx, ty) = (to[0], to[1]);
                let n = steps.unwrap_or(4).max(1);
                let emit_drag = |phase, x: f64, y: f64| {
                    day_core::enqueue_event(
                        rnode_to_id(node),
                        Event::Drag {
                            phase,
                            location: day_spec::Point::new(x, y),
                            translation: day_spec::Point::new(x - fx, y - fy),
                        },
                    );
                };
                // Held for the whole gesture rather than one phase: a drag that reads
                // modifiers reads them at `Began`, and the override has to still be in place
                // at `Ended` for a handler that re-reads them there.
                if !modifiers.is_empty() {
                    day_core::set_modifier_override(Some(parse_modifiers(&modifiers)));
                }
                emit_drag(day_spec::DragPhase::Began, fx, fy);
                day_reactive::flush_sync();
                for i in 1..=n {
                    let f = f64::from(i) / f64::from(n);
                    emit_drag(
                        day_spec::DragPhase::Changed,
                        fx + (tx - fx) * f,
                        fy + (ty - fy) * f,
                    );
                    day_reactive::flush_sync();
                }
                if let Some([vx, vy]) = velocity {
                    day_core::enqueue_event(
                        rnode_to_id(node),
                        Event::GestureVelocity {
                            kind: day_spec::GestureKind::Drag,
                            velocity: day_spec::Point::new(vx, vy),
                        },
                    );
                }
                emit_drag(day_spec::DragPhase::Ended, tx, ty);
                day_reactive::flush_sync();
                day_core::set_modifier_override(None);
                Ok(Reply::ok())
            }
            Step::Hover { id, at, leave } => {
                let node = find(&id)?;
                let location = if let Some([x, y]) = at {
                    day_spec::Point::new(x, y)
                } else {
                    let f = with_tree(|t| t.node_frame(node)).unwrap_or_default();
                    day_spec::Point::new(f.size.width / 2.0, f.size.height / 2.0)
                };
                let phase = if leave {
                    day_spec::DragPhase::Ended
                } else {
                    day_spec::DragPhase::Began
                };
                day_core::enqueue_event(rnode_to_id(node), Event::Hover { phase, location });
                day_reactive::flush_sync();
                Ok(Reply::ok())
            }
            Step::Pan { id, by, steps } => {
                let node = find(&id)?;
                let f = with_tree(|t| t.node_frame(node)).unwrap_or_default();
                let location = day_spec::Point::new(f.size.width / 2.0, f.size.height / 2.0);
                let n = steps.unwrap_or(4).max(1);
                let emit_pan = |phase, dx: f64, dy: f64| {
                    day_core::enqueue_event(
                        rnode_to_id(node),
                        Event::Pan {
                            phase,
                            delta: day_spec::Point::new(dx, dy),
                            location,
                        },
                    );
                    day_reactive::flush_sync();
                };
                emit_pan(day_spec::DragPhase::Began, 0.0, 0.0);
                // Incremental deltas, as the platforms report them, adding up to `by`.
                for _ in 0..n {
                    emit_pan(
                        day_spec::DragPhase::Changed,
                        by[0] / f64::from(n),
                        by[1] / f64::from(n),
                    );
                }
                emit_pan(day_spec::DragPhase::Ended, 0.0, 0.0);
                Ok(Reply::ok())
            }
            Step::Pinch { id, scale, steps } => {
                let node = find(&id)?;
                let f = with_tree(|t| t.node_frame(node)).unwrap_or_default();
                let location = day_spec::Point::new(f.size.width / 2.0, f.size.height / 2.0);
                let n = steps.unwrap_or(4).max(1);
                let emit_pinch = |phase, s: f64| {
                    day_core::enqueue_event(
                        rnode_to_id(node),
                        Event::Pinch {
                            phase,
                            scale: s,
                            location,
                        },
                    );
                    day_reactive::flush_sync();
                };
                emit_pinch(day_spec::DragPhase::Began, 1.0);
                // Cumulative since `Began`, as the platforms report it.
                for i in 1..=n {
                    emit_pinch(
                        day_spec::DragPhase::Changed,
                        1.0 + (scale - 1.0) * f64::from(i) / f64::from(n),
                    );
                }
                emit_pinch(day_spec::DragPhase::Ended, scale);
                Ok(Reply::ok())
            }
            Step::Rotate {
                id,
                rotation,
                steps,
            } => {
                let node = find(&id)?;
                let f = with_tree(|t| t.node_frame(node)).unwrap_or_default();
                let location = day_spec::Point::new(f.size.width / 2.0, f.size.height / 2.0);
                let n = steps.unwrap_or(4).max(1);
                let emit_rotate = |phase, r: f64| {
                    day_core::enqueue_event(
                        rnode_to_id(node),
                        Event::Rotate {
                            phase,
                            rotation: r,
                            location,
                        },
                    );
                    day_reactive::flush_sync();
                };
                emit_rotate(day_spec::DragPhase::Began, 0.0);
                // Cumulative since `Began`, as the platforms report it.
                for i in 1..=n {
                    emit_rotate(
                        day_spec::DragPhase::Changed,
                        rotation * f64::from(i) / f64::from(n),
                    );
                }
                emit_rotate(day_spec::DragPhase::Ended, rotation);
                Ok(Reply::ok())
            }
            Step::Submit { id } => emit(&id, Event::Submitted).map(|()| Reply::ok()),
            Step::Input {
                id,
                text,
                key,
                args,
            } => {
                let value = match key {
                    Some(k) => format_key(&k, args),
                    None => text.unwrap_or_default(),
                };
                // Paint-then-event via the shared synthesizer (day-core): the widget must
                // show the typed text, not only deliver it to the app's signal.
                let node = find(&id)?;
                day_core::synthesize_text(node, value);
                day_reactive::flush_sync();
                Ok(Reply::ok())
            }
            Step::SetValue { id, value } => {
                // Both, for the same reason `tap` sends `Pressed` and `Tap`: a binding follows
                // the live value and anything durable follows the committed one, and a replayed
                // `set_value` is a user who dragged and let go, so it has to look like one.
                emit(&id, Event::ValueChanged(value))?;
                emit(&id, Event::ValueCommitted(value))?;
                Ok(Reply::ok())
            }
            Step::Toggle { id, value } => {
                let target = match value {
                    Some(v) => v,
                    None => !probe(&id)?.flag,
                };
                emit(&id, Event::ToggleChanged(target))?;
                Ok(Reply::ok())
            }
            Step::Activate { id, index } => {
                emit(&id, Event::ListActivated(index))?;
                Ok(Reply::ok())
            }
            Step::Select {
                id,
                index,
                if_present,
            } => {
                if if_present {
                    // Absent only counts once the UI has settled: a control still being
                    // built is one to wait for, not one to skip (the same rule as `tap`).
                    day_reactive::flush_sync();
                    if !with_tree(|t| t.ui_idle()) {
                        return Err(Reply::fail("ui transitions still settling", true));
                    }
                    if with_tree(|t| t.find_by_id(&id)).is_none() {
                        return Ok(Reply::ok());
                    }
                }
                let node = find(&id)?;
                let state = probe(&id)?;
                if with_tree(|t| t.node_kind(node)) == Some(day_spec::kinds::PICKER)
                    && (index < 0 || index as usize >= state.options.len())
                {
                    return Err(Reply::fail(
                        format!(
                            "select {id:?}: index {index} is out of range for {} options",
                            state.options.len()
                        ),
                        false,
                    ));
                }
                emit(&id, Event::SelectionChanged(index))?;
                Ok(Reply::ok())
            }
            Step::Reorder { id, from, to } => {
                let node = find(&id)?;
                match day_core::list_try_reorder(node, from, to) {
                    Ok(_) => Ok(Reply::ok()),
                    // Not retryable: a guard denial or a non-reorderable list won't change by
                    // waiting; surface it to the runner immediately.
                    Err(e) => Err(Reply::fail(
                        format!("reorder {id:?} {from}->{to}: {e}"),
                        false,
                    )),
                }
            }
            Step::Undo => drive_undo(false),
            Step::Redo => drive_undo(true),
            Step::Expand { id, row, expanded } => {
                let node = find(&id)?;
                let driver = day_core::tree_driver(node).ok_or_else(|| {
                    Reply::fail(format!("expand {id:?}: no tree at this node"), false)
                })?;
                let token = (driver.resolve_row)(&row).ok_or_else(|| {
                    // Retryable: the row may appear after a pending reload (or the tree may
                    // not carry `.row_id`s at all, which the timeout will surface).
                    Reply::fail(format!("expand {id:?}: no row {row:?}"), true)
                })?;
                emit(&id, Event::TreeExpanded { token, expanded })?;
                Ok(Reply::ok())
            }
            Step::TreeMove {
                id,
                row,
                parent,
                index,
            } => {
                let node = find(&id)?;
                let driver = day_core::tree_driver(node).ok_or_else(|| {
                    Reply::fail(format!("tree_move {id:?}: no tree at this node"), false)
                })?;
                let token = (driver.resolve_row)(&row).ok_or_else(|| {
                    Reply::fail(format!("tree_move {id:?}: no row {row:?}"), true)
                })?;
                let parent_tok = match &parent {
                    Some(p) => Some((driver.resolve_row)(p).ok_or_else(|| {
                        Reply::fail(format!("tree_move {id:?}: no parent row {p:?}"), true)
                    })?),
                    None => None,
                };
                match day_core::tree_try_move(node, token, parent_tok, index) {
                    Ok(()) => Ok(Reply::ok()),
                    // Not retryable: a guard denial or an immovable tree won't change by waiting.
                    Err(e) => Err(Reply::fail(format!("tree_move {id:?} {row:?}: {e}"), false)),
                }
            }
            Step::DeleteRow { id, row } => {
                let node = find(&id)?;
                match day_core::list_try_delete(node, row) {
                    Ok(()) => Ok(Reply::ok()),
                    // Not retryable: a guard refusal or a non-deletable list won't change by
                    // waiting; surface it to the runner immediately.
                    Err(e) => Err(Reply::fail(format!("delete_row {id:?} {row}: {e}"), false)),
                }
            }
            Step::SwipeRow {
                id,
                row,
                edge,
                action,
                label,
                key,
            } => {
                let node = find(&id)?;
                let edge = match edge.as_deref() {
                    None | Some("trailing") => day_spec::SwipeEdge::Trailing,
                    Some("leading") => day_spec::SwipeEdge::Leading,
                    Some(other) => {
                        return Err(Reply::fail(
                            format!("swipe_row {id:?}: edge {other:?} (leading|trailing)"),
                            false,
                        ));
                    }
                };
                let expected = match (&label, &key) {
                    (Some(l), _) => Some(l.clone()),
                    (None, Some(k)) => Some(format_key(k, None)),
                    (None, None) => None,
                };
                // The pin is checked before the press (docs/list.md): a mismatched offer
                // refuses the activation rather than flipping state the script did not mean
                // to flip, which is how one aborted run would poison every later one.
                match day_core::list_try_swipe(node, row, edge, action, expected.as_deref()) {
                    Ok(_) => Ok(Reply::ok()),
                    // Not retryable: the offer was pulled live; a list without swipe offers, an
                    // out-of-offer action, or a different button at this position won't
                    // change by waiting. Surface it to the runner immediately.
                    Err(e) => Err(Reply::fail(format!("swipe_row {id:?} {row}: {e}"), false)),
                }
            }
            Step::WebEval {
                id,
                script,
                contains,
                text,
                ..
            } => {
                // The eval resolves at a later event drain, and a step handler cannot block
                // the pump it needs, so the step is a retryable poll: the first pass starts
                // the evaluation, retries within the runner's implicit wait collect it, and
                // an assertion mismatch discards the result so the retry re-evaluates (a page
                // mid-load settles into passing). Keyed by (id, script): the runner resends
                // the identical step on retry, and that pair is what identifies the request.
                use std::cell::RefCell;
                use std::rc::Rc;
                type EvalCell = Rc<RefCell<Option<Result<String, String>>>>;
                thread_local! {
                    static WEB_EVALS: RefCell<
                        std::collections::HashMap<(String, String), (u32, EvalCell)>,
                    > = RefCell::new(std::collections::HashMap::new());
                }
                let node = find(&id)?;
                let key = (id.clone(), script.clone());
                let pending = WEB_EVALS.with(|m| m.borrow().get(&key).map(|(_, c)| c.clone()));
                let Some(cell) = pending else {
                    let cell: EvalCell = Rc::new(RefCell::new(None));
                    let done = {
                        let cell = cell.clone();
                        Box::new(move |r: Result<String, String>| *cell.borrow_mut() = Some(r))
                    };
                    if !day_core::piece_operation(node, "day.webview.eval", &script, done) {
                        return Err(Reply::fail(
                            format!(
                                "web_eval {id:?}: not a web view (or no webview piece registered an evaluator)"
                            ),
                            false,
                        ));
                    }
                    WEB_EVALS.with(|m| m.borrow_mut().insert(key, (0, cell)));
                    return Err(Reply::fail(
                        format!("web_eval {id:?}: awaiting the engine"),
                        true,
                    ));
                };
                let Some(result) = cell.borrow_mut().take() else {
                    // Still pending. A reply that never comes (a torn-down view drops its
                    // callback) must not wedge every later identical step: after enough
                    // polls, forget the request so the next retry starts fresh.
                    let stale = WEB_EVALS.with(|m| {
                        let mut m = m.borrow_mut();
                        match m.get_mut(&key) {
                            Some((polls, _)) => {
                                *polls += 1;
                                *polls > 25
                            }
                            None => false,
                        }
                    });
                    if stale {
                        WEB_EVALS.with(|m| m.borrow_mut().remove(&key));
                    }
                    return Err(Reply::fail(
                        format!("web_eval {id:?}: awaiting the engine"),
                        true,
                    ));
                };
                WEB_EVALS.with(|m| m.borrow_mut().remove(&key));
                match result {
                    // Retryable: a throw from a page still loading (`document` half-built)
                    // resolves with time; a permanent error just spends the wait.
                    Err(e) => Err(Reply::fail(format!("web_eval {id:?}: {e}"), true)),
                    Ok(json) => {
                        // A string value compares as itself; anything else as its JSON text.
                        let value = serde_json::from_str::<serde_json::Value>(&json)
                            .ok()
                            .and_then(|v| v.as_str().map(str::to_string))
                            .unwrap_or(json);
                        let failed = match (&contains, &text) {
                            (Some(c), _) if !value.contains(c.as_str()) => {
                                Some(format!("result {value:?} does not contain {c:?}"))
                            }
                            (_, Some(t)) if value != *t => {
                                Some(format!("result {value:?}, expected {t:?}"))
                            }
                            _ => None,
                        };
                        match failed {
                            // Retryable: the page may still be settling; the retry
                            // re-evaluates against its current state.
                            Some(why) => Err(Reply::fail(format!("web_eval {id:?}: {why}"), true)),
                            None => Ok(Reply::ok()),
                        }
                    }
                }
            }
            Step::ContextMenu {
                id,
                if_present,
                item_id,
                item,
                key,
                path,
            } => {
                if if_present {
                    // The `tap` rule: absent counts only once the UI has settled.
                    day_reactive::flush_sync();
                    if !with_tree(|t| t.ui_idle()) {
                        return Err(Reply::fail("ui transitions still settling", true));
                    }
                    if with_tree(|t| t.find_by_id(&id)).is_none() {
                        return Ok(Reply::ok());
                    }
                }
                let node = find(&id)?;
                let menu = with_tree(|t| t.context_menu_of(node)).ok_or_else(|| {
                    Reply::fail(
                        format!("context_menu {id:?}: the element has no menu"),
                        true,
                    )
                })?;
                // Asked outside the tree borrow, at the origin, as a native summon asks it: a
                // provider may select what it was summoned over and flush.
                let items = menu(day_spec::Point::ZERO);
                let target_label = match (&item_id, &item, &key) {
                    (Some(_), _, _) => String::new(),
                    (None, Some(l), _) => l.clone(),
                    (None, None, Some(k)) => format_key(k, None),
                    (None, None, None) => {
                        return Err(Reply::fail(
                            "context_menu: needs `item_id:`, `item:` or `key:`",
                            false,
                        ));
                    }
                };
                let path: Vec<(String, String)> = path
                    .unwrap_or_default()
                    .into_iter()
                    .map(|p| {
                        let resolved = format_key(&p, None);
                        (p, resolved)
                    })
                    .collect();
                let matches = find_menu_actions(
                    &items,
                    &target_label,
                    key.as_deref(),
                    item_id.as_deref(),
                    &path,
                );
                let what = match &item_id {
                    Some(want) => format!("id {want:?}"),
                    None => format!("{target_label:?}"),
                };
                match matches.as_slice() {
                    [] => Err(Reply::fail(
                        format!("context_menu {id:?}: no item {what}"),
                        true,
                    )),
                    [(action, enabled, _)] => {
                        if *action == 0 {
                            Err(Reply::fail(
                                format!(
                                    "context_menu {id:?}: {what} runs a native command (no day \
                                     action)"
                                ),
                                false,
                            ))
                        } else if !enabled {
                            // Retryable, as a disabled `tap` target is: an item's enabled state
                            // follows app state that may still be arriving (a page's load).
                            Err(Reply::fail(
                                format!("context_menu {id:?}: {what} is disabled"),
                                true,
                            ))
                        } else {
                            day_core::dispatch_menu_action(*action);
                            day_reactive::flush_sync();
                            Ok(Reply::ok())
                        }
                    }
                    _ => Err(Reply::fail(
                        format!("context_menu {id:?}: {what} is ambiguous; add a path"),
                        false,
                    )),
                }
            }
            Step::Menu {
                id,
                item,
                key,
                path,
            } => {
                let target_label = match (&id, &item, &key) {
                    (Some(_), _, _) => String::new(),
                    (None, Some(l), _) => l.clone(),
                    (None, None, Some(k)) => format_key(k, None),
                    (None, None, None) => {
                        return Err(Reply::fail("menu: needs `id:`, `item:` or `key:`", false));
                    }
                };
                // Each `path:` entry matches an ancestor submenu by its literal label OR by
                // its Fluent key resolved in the run's locale, so `path: [menu_file]` works
                // wherever `key: menu_file` does.
                let path: Vec<(String, String)> = path
                    .unwrap_or_default()
                    .into_iter()
                    .map(|p| {
                        let resolved = format_key(&p, None);
                        (p, resolved)
                    })
                    .collect();
                let matches = find_menu_actions(
                    &day_core::menu::app_menu_model(),
                    &target_label,
                    key.as_deref(),
                    id.as_deref(),
                    &path,
                );
                // The auto items (docs/windows.md) exist even when the app never installed a
                // menu (the backend's default menu carries them): resolve their keys straight
                // to the registered dispatch actions when the model has no entry.
                let auto_id = match (matches.is_empty(), key.as_deref()) {
                    (true, Some("day_preferences")) => {
                        Some(day_core::windows::preferences_action_id())
                    }
                    (true, Some("day_new_window")) => {
                        Some(day_core::windows::new_window_action_id())
                    }
                    (true, Some("day_about")) => Some(day_core::windows::about_action_id()),
                    (true, Some("day_check_for_updates")) => {
                        Some(day_core::windows::check_for_updates_action_id())
                    }
                    _ => None,
                };
                if let Some(id) = auto_id
                    && id != 0
                {
                    day_core::dispatch_menu_action(id);
                    day_reactive::flush_sync();
                    return Ok(Reply::ok());
                }
                // Name the item back the way the step named it, so a failure says which spelling
                // it was actually asked to find.
                let what = match &id {
                    Some(want) => format!("id {want:?}"),
                    None => format!("{target_label:?}"),
                };
                match matches.as_slice() {
                    [] => Err(Reply::fail(
                        // Retryable: the (reactive) app menu may not have installed yet.
                        format!("menu: no item {what}"),
                        true,
                    )),
                    [(action, enabled, _)] => {
                        if *action == 0 {
                            Err(Reply::fail(
                                format!(
                                    "menu: {what} runs a native selector (no day action) — not \
                                     invokable from dayscript"
                                ),
                                false,
                            ))
                        } else if !enabled {
                            // Retryable, as a disabled `tap` target is: an item's enabled state
                            // follows app state that may still be arriving (a page's load).
                            Err(Reply::fail(format!("menu: {what} is disabled"), true))
                        } else {
                            day_core::dispatch_menu_action(*action);
                            day_reactive::flush_sync();
                            Ok(Reply::ok())
                        }
                    }
                    many => Err(Reply::fail(
                        format!(
                            "menu: {what} is ambiguous — disambiguate with path: {:?}",
                            many.iter()
                                .map(|(_, _, p)| p.join(" ▸ "))
                                .collect::<Vec<_>>()
                        ),
                        false,
                    )),
                }
            }
            Step::Toolbar {
                item,
                text,
                key,
                args,
                on,
                index,
                submit,
            } => {
                // `key` resolves through the run's locale, like `input`'s does; `text` stays a
                // literal. Resolved before the item lookup so a bad key fails as a bad key.
                let text = match key {
                    Some(k) => Some(format_key(&k, args)),
                    None => text,
                };
                // Every live chrome's items (docs/toolbars.md): the window's own, plus whichever
                // pages are showing. One bar per window at a time, so an id that appears twice is
                // an app bug rather than an ambiguity to resolve here.
                let model = day_core::toolbar::toolbar_model();
                let Some(found) = model.iter().find(|i| i.id == item) else {
                    // The reserved search id names one field wherever the platform put it
                    // (docs/search.md): on the bar it is the item found above; inline, on a
                    // phone's navigation surface, there is no item and the host answers for it.
                    // The text goes in as the native field would send it, so the same query and
                    // the same outbound patch (the field showing the text) follow on both.
                    if item == day_spec::SEARCH_ITEM_ID
                        && let Some(host) = day_core::inline_search_host()
                    {
                        let Some(t) = text else {
                            return Err(Reply::fail(
                                "toolbar: day::search rides the navigation surface here, which takes text (or key) only",
                                false,
                            ));
                        };
                        day_core::enqueue_event(rnode_to_id(host), Event::SearchChanged(t.clone()));
                        if submit {
                            day_core::enqueue_event(rnode_to_id(host), Event::SearchSubmitted(t));
                        }
                        day_reactive::flush_sync();
                        return Ok(Reply::ok());
                    }
                    // Retryable: a reactive toolbar may not have installed yet.
                    return Err(Reply::fail(format!("toolbar: no item {item:?}"), true));
                };
                if !found.enabled {
                    return Err(Reply::fail(format!("toolbar: {item:?} is disabled"), false));
                }
                // The sidebar affordance a host supplies for itself is an ordinary button
                // whose action carries its host, so it is pressed like any other: the same
                // path a click takes (docs/toolbars.md).
                if found.action == 0 {
                    return Err(Reply::fail(
                        format!("toolbar: {item:?} has no command"),
                        false,
                    ));
                }
                // A toggle's action lives in the value registry, not the menu-action one, so a
                // bare `toolbar: { item }` on one used to dispatch into the wrong registry and
                // do nothing at all: the step passed, the app did not move, and the script was
                // left asserting against a state it never reached. Say what is missing instead.
                // A segmented item takes an index; nothing else in the vocabulary does, and a
                // bare press on one would have no choice to make.
                if let day_spec::ToolbarItemKind::Segmented { segments, .. } = &found.kind {
                    let Some(i) = index else {
                        return Err(Reply::fail(
                            format!("toolbar: {item:?} is segmented — say `index: <n>`"),
                            false,
                        ));
                    };
                    if i >= segments.len() {
                        return Err(Reply::fail(
                            format!(
                                "toolbar: {item:?} has {} segments, asked for {i}",
                                segments.len()
                            ),
                            false,
                        ));
                    }
                    day_core::toolbar::dispatch_toolbar_value(
                        found.action,
                        &day_spec::ToolbarValue::Selected(i),
                    );
                    day_reactive::flush_sync();
                    return Ok(Reply::ok());
                }
                if matches!(found.kind, day_spec::ToolbarItemKind::Toggle { .. })
                    && on.is_none()
                    && text.is_none()
                {
                    return Err(Reply::fail(
                        format!("toolbar: {item:?} is a toggle — say `on: true` or `on: false`"),
                        false,
                    ));
                }
                if submit && text.is_none() {
                    return Err(Reply::fail(
                        format!("toolbar: submitting {item:?} needs `text:` (or `key:`)"),
                        false,
                    ));
                }
                match (text, on) {
                    (Some(t), _) => {
                        day_core::toolbar::synthesize_toolbar_value(
                            found.action,
                            &day_spec::ToolbarValue::Text(t.clone()),
                        );
                        if submit {
                            day_reactive::flush_sync();
                            day_core::toolbar::dispatch_toolbar_value(
                                found.action,
                                &day_spec::ToolbarValue::Submit(t),
                            );
                        }
                    }
                    (None, Some(v)) => day_core::toolbar::dispatch_toolbar_value(
                        found.action,
                        &day_spec::ToolbarValue::On(v),
                    ),
                    (None, None) => day_core::dispatch_menu_action(found.action),
                }
                day_reactive::flush_sync();
                Ok(Reply::ok())
            }
            Step::AssertHidden { id } => {
                let Some(node) = with_tree(|t| t.find_by_id(&id)) else {
                    return Ok(Reply::ok());
                };
                let empty = with_tree(|t| t.node_frame(node))
                    .is_none_or(|f| f.size.width <= 0.0 || f.size.height <= 0.0);
                let native = with_tree(|t| t.read_native(node)).unwrap_or_default();
                if empty || (native.found && native.visible == Some(false)) {
                    Ok(Reply::ok())
                } else {
                    Err(Reply::fail(format!("element {id:?} is shown"), true))
                }
            }
            Step::AssertMissing { id } => match with_tree(|t| t.find_by_id(&id)) {
                Some(_) => Err(Reply::fail(format!("element {id:?} is present"), true)),
                None => Ok(Reply::ok()),
            },
            Step::AssertText {
                id,
                text,
                key,
                args,
                ..
            } => {
                let actual = norm(&probe(&id)?.text);
                let expected = if let Some(k) = key {
                    norm(&format_key(&k, args))
                } else {
                    norm(&text.unwrap_or_default())
                };
                if actual == expected {
                    Ok(Reply::ok())
                } else {
                    Err(Reply::fail(
                        format!("{id:?}: expected {expected:?}, found {actual:?}"),
                        true,
                    ))
                }
            }
            Step::AssertNoPlaceholders { allow } => {
                let unexpected: Vec<&str> = day_spec::placeholder::seen()
                    .into_iter()
                    .filter(|k| !allow.iter().any(|a| a == k))
                    .collect();
                if unexpected.is_empty() {
                    Ok(Reply::ok())
                } else {
                    Err(Reply::fail(
                        format!(
                            "rendered a placeholder for {} — no renderer on this backend. Enable \
                             the piece's feature for this toolkit, or add the kind to `allow:` if \
                             the gap is intended.",
                            unexpected.join(", ")
                        ),
                        true,
                    ))
                }
            }
            Step::AssertValue { id, value } => {
                let p = probe(&id)?;
                let ok = match &value {
                    serde_json::Value::Bool(b) => p.flag == *b,
                    serde_json::Value::Number(n) => {
                        (p.value - n.as_f64().unwrap_or(f64::NAN)).abs() < 0.5
                    }
                    serde_json::Value::String(s) => norm(&p.text) == norm(s),
                    _ => false,
                };
                if ok {
                    Ok(Reply::ok())
                } else {
                    Err(Reply::fail(
                        format!(
                            "{id:?}: expected {value}, probe text={:?} value={} flag={}",
                            p.text, p.value, p.flag
                        ),
                        true,
                    ))
                }
            }
            Step::AssertAnnounced { text } => {
                let said = day_core::conformance::announcements();
                if said.iter().any(|s| norm(s) == norm(&text)) {
                    Ok(Reply::ok())
                } else {
                    Err(Reply::fail(
                        format!("{text:?} was not announced (announced: {said:?})"),
                        true,
                    ))
                }
            }
            Step::AssertOpenedUrl { url } => {
                let opened = day_core::conformance::opened_urls();
                if opened.contains(&url) {
                    Ok(Reply::ok())
                } else {
                    Err(Reply::fail(
                        format!("{url:?} was not opened (opened: {opened:?})"),
                        true,
                    ))
                }
            }
            Step::AssertFrame {
                id,
                width,
                height,
                x,
                y,
                relative_to,
                tolerance,
            } => {
                let tol = tolerance.unwrap_or(1.0);
                let node = find(&id)?;
                let day = with_tree(|t| t.node_frame(node))
                    .ok_or_else(|| Reply::fail(format!("{id:?} has no frame"), true))?;
                let native = with_tree(|t| t.read_native(node)).and_then(|n| n.frame);
                let (base_day, base_native) = match &relative_to {
                    Some(other) => {
                        let o = find(other)?;
                        let f = with_tree(|t| t.node_frame(o))
                            .ok_or_else(|| Reply::fail(format!("{other:?} has no frame"), true))?;
                        let n = with_tree(|t| t.read_native(o)).and_then(|n| n.frame);
                        (f.origin, n.map(|r| r.origin))
                    }
                    None => (day_spec::Point::ZERO, Some(day_spec::Point::ZERO)),
                };
                let mut fails = Vec::new();
                let mut check = |source: &str, f: day_spec::Rect, base: day_spec::Point| {
                    let got = [
                        ("width", f.size.width, width),
                        ("height", f.size.height, height),
                        ("x", f.origin.x - base.x, x),
                        ("y", f.origin.y - base.y, y),
                    ];
                    for (name, value, want) in got {
                        if let Some(w) = want
                            && (value - w).abs() > tol
                        {
                            fails.push(format!("{source} {name} {value:.1} ≠ {w}"));
                        }
                    }
                };
                check("Day", day, base_day);
                let unread = match (native, base_native) {
                    (Some(f), Some(base)) => {
                        check("native", f, base);
                        false
                    }
                    _ => true,
                };
                if !fails.is_empty() {
                    return Err(Reply::fail(format!("{id:?}: {}", fails.join("; ")), true));
                }
                Ok(Reply {
                    data: unread.then(|| serde_json::json!({ "unread": ["frame"] })),
                    ..Reply::ok()
                })
            }
            Step::AssertDisplayed {
                id,
                opacity,
                tx,
                ty,
                width,
                height,
                background,
                tolerance,
            } => {
                let want_color = match &background {
                    Some(c) => Some(parse_hex_color(c).ok_or_else(|| {
                        Reply::fail(format!("assert_displayed: {c:?} is not #rrggbb"), false)
                    })?),
                    None => None,
                };
                let node = find(&id)?;
                // A value in flight is only right at the moment it is asked for, so nothing
                // here is retried: flush what is pending, read once, answer.
                day_reactive::flush_sync();
                let shown = with_tree(|t| t.read_displayed(node)).unwrap_or_default();
                let unit = tolerance.unwrap_or(0.05);
                let points = tolerance.unwrap_or(1.0);
                let mut unread = Vec::new();
                let mut fails = Vec::new();
                let mut check = |field: &str, got: Option<f64>, want: Option<f64>, tol: f64| match (
                    got, want,
                ) {
                    (None, Some(_)) => {
                        if !unread.iter().any(|u| u == field) {
                            unread.push(field.to_owned());
                        }
                    }
                    (Some(g), Some(w)) if (g - w).abs() > tol => {
                        fails.push(format!("displayed {field} {g:.3} ≠ expected {w:.3} ±{tol}"));
                    }
                    _ => {}
                };
                check("opacity", shown.opacity, opacity, unit);
                check("translation", shown.translation.map(|t| t.x), tx, points);
                check("translation", shown.translation.map(|t| t.y), ty, points);
                check("frame", shown.frame.map(|f| f.size.width), width, points);
                check("frame", shown.frame.map(|f| f.size.height), height, points);
                if let Some(want) = want_color {
                    let got = shown.background.map(|c| [c.r, c.g, c.b]);
                    for (i, want) in want.into_iter().enumerate() {
                        check(
                            "background",
                            got.map(|g| g[i]),
                            Some(f64::from(want) / 255.0),
                            unit,
                        );
                    }
                }
                if !fails.is_empty() {
                    return Err(Reply::fail(format!("{id:?}: {}", fails.join("; ")), false));
                }
                Ok(Reply {
                    data: (!unread.is_empty()).then(|| serde_json::json!({ "unread": unread })),
                    ..Reply::ok()
                })
            }
            Step::SamplePixel {
                id,
                x,
                y,
                color,
                tolerance,
                more,
            } => {
                let points: Vec<([u8; 3], PixelSample)> =
                    std::iter::once(PixelSample { x, y, color })
                        .chain(more)
                        .map(|p| {
                            let want = parse_hex_color(&p.color).ok_or_else(|| {
                                Reply::fail(
                                    format!("sample_pixel: {:?} is not #rrggbb", p.color),
                                    false,
                                )
                            })?;
                            Ok((want, p))
                        })
                        .collect::<Result<_, Reply>>()?;
                if day_core::capability(day_spec::Cap::Snapshot) == day_spec::Support::Unsupported {
                    return Ok(Reply {
                        data: Some(serde_json::json!({ "unread": ["pixel"] })),
                        ..Reply::ok()
                    });
                }
                day_reactive::flush_sync();
                if !with_tree(|t| t.ui_idle()) {
                    return Err(Reply::fail("ui transitions still settling", true));
                }
                hosts_settled()?;
                let readiness = with_tree(|t| t.prepare_snapshot(None, revision))
                    .map_err(|e| Reply::fail(format!("sample_pixel readiness: {e}"), false))?;
                if readiness == day_spec::capture::Readiness::Pending {
                    return Err(Reply {
                        capture_pending: true,
                        ..Reply::fail("waiting for a render checkpoint", true)
                    });
                }
                let node = find(&id)?;
                // A node's frame is relative to its nearest realized native ancestor (§7): add
                // the origins of the native ancestors below the window's root, so a node inside
                // a native container (a `.background`) is sampled where it is in the window.
                let frame = with_tree(|t| {
                    let mut f = t.node_frame(node)?;
                    let root = t.root_node();
                    let mut up = t.parent_of(node);
                    while let Some(a) = up.filter(|a| *a != root) {
                        if t.node_handle_any(a).is_some()
                            && let Some(p) = t.node_frame(a)
                        {
                            f.origin.x += p.origin.x;
                            f.origin.y += p.origin.y;
                        }
                        up = t.parent_of(a);
                    }
                    Some(f)
                })
                .ok_or_else(|| Reply::fail(format!("{id:?} has no frame"), true))?;
                let window = with_tree(|t| t.node_frame(t.root_node()))
                    .ok_or_else(|| Reply::fail("the window has no frame", true))?;
                let bytes = with_tree(|t| t.snapshot())
                    .map_err(|e| Reply::fail(format!("sample_pixel capture: {e}"), true))?;
                let origin = with_tree(|t| t.snapshot_origin());
                // A capture this reader cannot read (the mock's placeholder bytes) is a gap
                // to record, like a toolkit with no capture, not a wrong color.
                let unread = || Reply {
                    data: Some(serde_json::json!({ "unread": ["pixel"] })),
                    ..Reply::ok()
                };
                // Read as far as the header: only the sampled pixel's rows are decoded below.
                let Ok(img) = png::Png::read(&bytes) else {
                    return Ok(unread());
                };
                drop(bytes);
                // The capture is the window's content at the screen's scale. Where the toolkit
                // says where Day's root sits in it (Android's edge-to-edge content, with bars
                // above and below), that is the offset, and the scale comes from the screen
                // width the capture spans. Otherwise the capture is measured across Day's own
                // width, and rows beyond Day's content are window area above it (AppKit's
                // full-size content view under a transparent title bar).
                let (scale, left, above) = if let Some(o) = origin {
                    (
                        img.width as f64 / (window.size.width + 2.0 * o.x).max(1.0),
                        o.x,
                        o.y,
                    )
                } else {
                    let scale = img.width as f64 / window.size.width.max(1.0);
                    let above = (img.height as f64 / scale - window.size.height).max(0.0);
                    (scale, 0.0, above)
                };
                let tol = tolerance.unwrap_or(64);
                for (want, PixelSample { x, y, color }) in points {
                    let px = ((left + frame.origin.x - window.origin.x + x * frame.size.width)
                        * scale)
                        .floor()
                        .max(0.0) as usize;
                    let py = ((above + frame.origin.y - window.origin.y + y * frame.size.height)
                        * scale)
                        .floor()
                        .max(0.0) as usize;
                    let Ok(got) = img.pixel(px, py) else {
                        return Ok(unread());
                    };
                    let got = got.ok_or_else(|| {
                        Reply::fail(
                            format!("{id:?}: ({px}, {py}) is outside the capture"),
                            false,
                        )
                    })?;
                    if (0..3).any(|i| got[i].abs_diff(want[i]) > tol) {
                        return Err(Reply::fail(
                            format!(
                                "{id:?} at ({x}, {y}): #{:02x}{:02x}{:02x} ≠ {color}",
                                got[0], got[1], got[2]
                            ),
                            true,
                        ));
                    }
                }
                Ok(Reply::ok())
            }
            Step::AssertNative {
                id,
                text,
                number,
                checked,
                enabled,
                visible,
            } => {
                let node = find(&id)?;
                let native = with_tree(|t| t.read_native(node)).unwrap_or_default();
                if let Some(want) = enabled
                    && probe(&id)?.enabled != want
                {
                    return Err(Reply::fail(
                        format!("{id:?}: Day has enabled={}, expected {want}", !want),
                        true,
                    ));
                }
                let mut unread = Vec::new();
                let mut fails = Vec::new();
                let mut check = |field: &str,
                                 got: Option<String>,
                                 want: Option<String>,
                                 eq: bool| match (got, want) {
                    (None, Some(_)) => unread.push(field.to_owned()),
                    (Some(g), Some(w)) if !eq => {
                        fails.push(format!("native {field} {g} ≠ expected {w}"));
                    }
                    _ => {}
                };
                let text_eq =
                    matches!((&native.text, &text), (Some(g), Some(w)) if norm(g) == norm(w));
                check(
                    "text",
                    native.text.as_ref().map(|t| format!("{t:?}")),
                    text.as_ref().map(|t| format!("{t:?}")),
                    text_eq,
                );
                let number_eq = matches!((native.number, number), (Some(g), Some(w)) if (g - w).abs() <= 1e-3 * w.abs().max(1.0));
                check(
                    "number",
                    native.number.map(|n| n.to_string()),
                    number.map(|n| n.to_string()),
                    number_eq,
                );
                check(
                    "checked",
                    native.checked.map(|b| b.to_string()),
                    checked.map(|b| b.to_string()),
                    native.checked == checked,
                );
                check(
                    "enabled",
                    native.enabled.map(|b| b.to_string()),
                    enabled.map(|b| b.to_string()),
                    native.enabled == enabled,
                );
                check(
                    "visible",
                    native.visible.map(|b| b.to_string()),
                    visible.map(|b| b.to_string()),
                    native.visible == visible,
                );
                if !fails.is_empty() {
                    return Err(Reply::fail(format!("{id:?}: {}", fails.join("; ")), true));
                }
                Ok(Reply {
                    data: (!unread.is_empty()).then(|| serde_json::json!({ "unread": unread })),
                    ..Reply::ok()
                })
            }
            Step::ScrollTo { id, edge, x, y } => {
                let node = find(&id)?;
                let target = match (edge.as_deref(), x, y) {
                    (Some("top"), _, _) => day_core::ScrollTarget::Top,
                    (Some("bottom"), _, _) => day_core::ScrollTarget::Bottom,
                    (Some("leading"), _, _) => day_core::ScrollTarget::Leading,
                    (Some("trailing"), _, _) => day_core::ScrollTarget::Trailing,
                    (Some(other), _, _) => {
                        return Err(Reply::fail(
                            format!(
                                "scroll_to: unknown edge {other:?} (top|bottom|leading|trailing)"
                            ),
                            false,
                        ));
                    }
                    (None, None, None) => {
                        // Reveal the element in its nearest enclosing scroll.
                        let ok = with_tree(|t| t.scroll_reveal(node, false));
                        if !ok {
                            return Err(Reply::fail(
                                format!("scroll_to: {id:?} has no enclosing scroll"),
                                true,
                            ));
                        }
                        day_reactive::flush_sync();
                        return Ok(Reply::ok());
                    }
                    (None, x, y) => day_core::ScrollTarget::Offset(day_spec::Point::new(
                        x.unwrap_or(0.0),
                        y.unwrap_or(0.0),
                    )),
                };
                let ok = with_tree(|t| t.scroll_to_target(node, &target, false));
                if !ok {
                    return Err(Reply::fail(
                        format!("scroll_to: {id:?} does not support this scroll target"),
                        true,
                    ));
                }
                day_reactive::flush_sync();
                Ok(Reply::ok())
            }
            Step::Focus { id, focused } => {
                let want = focused.unwrap_or(true);
                let node = find(&id)?;
                with_tree(|t| t.focus_node(node, want));
                day_reactive::flush_sync();
                // Wait, briefly, for the toolkit to report the move. XAML raises GotFocus and
                // LostFocus as queued routed events, so on WinUI the report lands after this step
                // returns: the app's reaction to gaining focus (an address bar selecting its whole
                // address) then overwrote what a following `input` had typed. A control that never
                // reports focus still passes, after FOCUS_WAIT_POLLS retries.
                if probe(&id)?.focused != want
                    && FOCUS_WAITS.fetch_add(1, Ordering::Relaxed) < FOCUS_WAIT_POLLS
                {
                    return Err(Reply::fail(
                        format!("{id:?}: waiting for the toolkit to report focused={want}"),
                        true,
                    ));
                }
                FOCUS_WAITS.store(0, Ordering::Relaxed);
                Ok(Reply::ok())
            }
            Step::AssertFocused { id, focused } => {
                let want = focused.unwrap_or(true);
                let got = probe(&id)?.focused;
                if got == want {
                    Ok(Reply::ok())
                } else {
                    Err(Reply::fail(
                        format!("{id:?}: expected focused={want}, found focused={got}"),
                        true,
                    ))
                }
            }
            Step::CloseWindow { window } => {
                let handle = match &window {
                    Some(key) => day_core::window_by_key(key),
                    None => day_core::initial_window(),
                };
                if let Some(handle) = handle {
                    handle.close();
                }
                day_reactive::flush_sync();
                Ok(Reply::ok())
            }
            Step::Screenshot {
                window, in_process, ..
            } => {
                day_reactive::flush_sync();
                // Wait (retryable, bounded by the step timeout) for native transitions to
                // settle so the capture never shows a half-dismissed dialog or mid-push page.
                if !with_tree(|t| t.ui_idle()) {
                    return Err(Reply::fail("ui transitions still settling", true));
                }
                hosts_settled()?;
                let root = match window.as_deref() {
                    Some(key) => Some(
                        day_core::windows::window_root_by_key(key)
                            .ok_or_else(|| Reply::fail(format!("no window {key:?}"), true))?,
                    ),
                    None => None,
                };
                let readiness = with_tree(|t| t.prepare_snapshot(root, revision))
                    .map_err(|e| Reply::fail(format!("screenshot readiness: {e}"), false))?;
                if readiness == day_spec::capture::Readiness::Pending {
                    return Err(Reply {
                        capture_pending: true,
                        ..Reply::fail("waiting for screenshot render checkpoint", true)
                    });
                }
                let capture_revision =
                    (readiness == day_spec::capture::Readiness::Ready).then_some(revision);
                if !in_process {
                    return Ok(Reply {
                        capture_revision,
                        ..Reply::ok()
                    });
                }
                let png = match window.as_deref() {
                    Some(key) => match day_core::windows::window_root_by_key(key) {
                        Some(root) => with_tree(|t| t.snapshot_of(root)),
                        // Retryable: the window may still be opening (a Pending native
                        // creation, or the opening tap's turn not yet drained).
                        None => return Err(Reply::fail(format!("no window {key:?}"), true)),
                    },
                    None => with_tree(|t| t.snapshot()),
                };
                match png {
                    Ok(bytes) => {
                        SNAPSHOT_MISSES.store(0, Ordering::Relaxed);
                        SNAPSHOT_WORKS.store(true, Ordering::Relaxed);
                        Ok(Reply {
                            ok: true,
                            png_base64: Some(b64encode(&bytes)),
                            capture_revision: Some(revision),
                            ..Default::default()
                        })
                    }
                    // A backend also fails a snapshot it cannot take YET: a GTK window has no
                    // render node until its first frame, and a large window (the 1280x800
                    // capture size) is still laying out when a script's opening `screenshot`
                    // arrives. Answering "unsupported" there dropped a run's first capture, so
                    // the miss is retryable, a bounded number of times. A backend that has
                    // never produced a snapshot pays that wait once and is then believed.
                    Err(_)
                        if (SNAPSHOT_WORKS.load(Ordering::Relaxed)
                            || !SNAPSHOT_NEVER.load(Ordering::Relaxed))
                            && SNAPSHOT_MISSES.fetch_add(1, Ordering::Relaxed)
                                < SNAPSHOT_RETRIES =>
                    {
                        Err(Reply::fail("the window has nothing to capture yet", true))
                    }
                    Err(_) => {
                        SNAPSHOT_MISSES.store(0, Ordering::Relaxed);
                        if !SNAPSHOT_WORKS.load(Ordering::Relaxed) {
                            SNAPSHOT_NEVER.store(true, Ordering::Relaxed);
                        }
                        Ok(Reply {
                            ok: true,
                            screenshot_unsupported: true,
                            ..Default::default()
                        })
                    }
                }
            }
            Step::Pause { secs } => {
                // Pausing the main thread would freeze the UI; the runner sleeps instead.
                let _ = secs;
                Ok(Reply::ok())
            }
            Step::ExpectExit { within } => {
                // Runner-side (day-cli watches for the connection to drop); the engine only reaches
                // this arm if the step was somehow delivered; treat it as a no-op success.
                let _ = within;
                Ok(Reply::ok())
            }
            Step::SizeClass { width, height } => {
                if width == "auto" {
                    day_core::restore_reported_size_class();
                    day_reactive::flush_sync();
                    return Ok(Reply::ok());
                }
                let width = parse_width_class(&width).ok_or_else(|| {
                    Reply::fail(
                        format!(
                            "size_class: unknown width {width:?} \
                             (auto|compact|medium|expanded|large|extra-large)"
                        ),
                        false,
                    )
                })?;
                let height = match height.as_deref() {
                    None => day_spec::HeightClass::Expanded,
                    Some(h) => parse_height_class(h).ok_or_else(|| {
                        Reply::fail(
                            format!("size_class: unknown height {h:?} (compact|medium|expanded)"),
                            false,
                        )
                    })?,
                };
                day_core::override_size_class(day_spec::SizeClass { width, height });
                // Settle the re-present before the next step looks: the class write schedules a
                // binding, and the backend's re-home runs inside it.
                day_reactive::flush_sync();
                Ok(Reply::ok())
            }
            Step::Resize {
                width,
                height,
                restore,
            } => {
                // The runner has already asked the platform to resize; this half waits for the
                // app to have seen it. Everything downstream (the re-present, a piece rebuilding
                // off `size_class()`) rides the report, so acknowledging before it landed would
                // hand the next step the old layout.
                if !with_tree(|t| t.ui_idle()) {
                    return Err(Reply::fail("ui transitions still settling", true));
                }
                // Real geometry ends a class an earlier `size_class:` step forced.
                day_core::restore_reported_size_class();
                day_reactive::flush_sync();
                let (Some(w), Some(h)) = (width, height) else {
                    // `resize: auto`, or a resize with no dimensions to check against: the
                    // runner restored the device's own geometry and there is nothing to assert.
                    let _ = restore;
                    return Ok(Reply::ok());
                };
                // Compared as a width class, and only that.
                //
                // Two reasons, both learned from the first run of this step. What reaches day-core
                // is the safe-area-inset content size, not the window's: a window resized to 900dp
                // tall reports about 830 once the status bar, the navigation bar and the app bar
                // are taken out, so asserting the height class fails a resize that was letter
                // perfect. And width is what the step exists to control: every re-presentation
                // decision reads `SizeClass::width` (`prefers_split`, the Tabs/Rail/Split ladder),
                // while height enters into none of them. Top and bottom chrome is also exactly
                // where the insets are, so height is the axis the content size distorts most.
                let want = day_spec::SizeClass::from_size(w, h).width;
                let have = day_core::size_class();
                if have.map(|c| c.width) == Some(want) {
                    Ok(Reply::ok())
                } else {
                    // Retryable: a platform resize is animated, and the report lands when it ends.
                    Err(Reply::fail(
                        format!(
                            "resize to {w}x{h} wants width {want:?}, window reports {have:?} \
                             (a width within a few points of a breakpoint can fall the other \
                             side of it once safe-area insets come out — aim for mid-bucket)"
                        ),
                        true,
                    ))
                }
            }
            Step::OpenUrl { url } => {
                day_core::request_open_url(&url);
                Ok(Reply::ok())
            }
            Step::DeepLink { url } => {
                day_reactive::flush_sync();
                let route = day_spec::route_of_url(&url);
                if day_core::navigate(&route) {
                    day_reactive::flush_sync();
                    Ok(Reply::ok())
                } else {
                    // Retryable: the nav host may not have mounted yet.
                    Err(Reply::fail(format!("no route for {url:?}"), true))
                }
            }
            Step::Navigate { route } => {
                day_reactive::flush_sync();
                if day_core::navigate(&route) {
                    day_reactive::flush_sync();
                    Ok(Reply::ok())
                } else {
                    // Retryable: the nav host may not have mounted yet.
                    Err(Reply::fail(format!("no route {route:?}"), true))
                }
            }
            Step::NavBack { native } => {
                // `native`: the platform's own back affordance, so the backend's user-back
                // path (the bar's `shouldPop`, the pop, the report to Day) is what runs. The
                // pop animates and Day hears of it on completion, so nothing is flushed here;
                // the next `assert_route` waits for it like any assertion.
                // A native press must not race the transition before it: pressed during a
                // push still animating, the bar has nothing to pop yet, and a wide window
                // would then pass this step as "nothing was pushed" (below). Retryable, like
                // `screenshot`'s own settle.
                if native && !with_tree(|t| t.ui_idle()) {
                    return Err(Reply::fail("ui transitions still settling", true));
                }
                let popped = if native {
                    with_tree(|t| t.native_back())
                } else {
                    day_core::nav_back()
                };
                if popped {
                    if !native {
                        day_reactive::flush_sync();
                    }
                    Ok(Reply::ok())
                } else if day_core::size_class().is_some_and(day_spec::SizeClass::prefers_split) {
                    // Nothing to pop, and nothing should be: a window past the compact width keeps
                    // the detail beside the list instead of pushing it (docs/size-classes.md), so
                    // the script is already where `nav_back` would have taken it.
                    //
                    // Without this, one walkthrough could not describe both form factors of the
                    // same target. The step was gated `only_on: [uikit, material]`, a toolkit condition,
                    // which silently meant "phone" until ios-uikit started running on an iPad,
                    // where the presentation is expanded exactly like a desktop's. The toolkit was
                    // never the thing that decided; the width class is.
                    //
                    // Still a failure while compact, which is where a missing pop is a regression
                    // and where the guard in the scaffold's walkthrough does its job. Tolerating
                    // it everywhere would have made this step unable to fail.
                    Ok(Reply::ok())
                } else {
                    Err(Reply::fail("nothing to pop", true))
                }
            }
            Step::AssertRoute { route } => {
                let current = day_core::current_route();
                if current.as_deref() == Some(route.as_str()) {
                    Ok(Reply::ok())
                } else {
                    Err(Reply::fail(
                        format!("expected route {route:?}, current {current:?}"),
                        true,
                    ))
                }
            }
            Step::DialogMode { mode } => {
                let mode = match mode {
                    DialogMode::Native => day_core::PresentationMode::Native,
                    DialogMode::Scripted => day_core::PresentationMode::Scripted,
                };
                day_core::set_presentation_mode(mode).map_err(|why| Reply::fail(why, false))?;
                Ok(Reply::ok())
            }
            Step::AssertNotPresented => {
                if let Some((_, spec)) = day_core::pending_presentation() {
                    Err(Reply::fail(
                        format!("unanswered presentation: {:?}", spec.title()),
                        true,
                    ))
                } else {
                    Ok(Reply::ok())
                }
            }
            Step::AssertPresented { title } => match day_core::pending_presentation() {
                Some((_, spec)) => {
                    let actual = norm(spec.title());
                    match title {
                        Some(want) if norm(&want) != actual => Err(Reply::fail(
                            format!("modal title {actual:?} != expected {want:?}"),
                            true,
                        )),
                        _ => Ok(Reply::ok()),
                    }
                }
                None => Err(Reply::fail("no modal presented", true)),
            },
            Step::Respond {
                button,
                text,
                path,
                dismiss,
            } => {
                let Some((req, _)) = day_core::pending_presentation() else {
                    return Err(Reply::fail("no modal to respond to", true));
                };
                let result = if dismiss {
                    PresentResult::Dismissed
                } else if let Some(t) = text {
                    PresentResult::Text(t)
                } else if let Some(p) = path {
                    // Relative paths resolve against the app-writable temp dir so a scripted
                    // open/save round-trip works on desktop, iOS, and Android alike.
                    let pb = std::path::PathBuf::from(&p);
                    let full = if pb.is_absolute() {
                        pb
                    } else {
                        day_core::app_temp_dir().join(pb)
                    };
                    PresentResult::Files(vec![full.to_string_lossy().into_owned()])
                } else if let Some(i) = button {
                    PresentResult::Button(i)
                } else {
                    PresentResult::Dismissed
                };
                let _ = day_core::respond_presentation(req, result);
                day_reactive::flush_sync();
                Ok(Reply::ok())
            }
            Step::Tests => Ok(Reply {
                data: Some(conformance::listing().map_err(|e| Reply::fail(e, false))?),
                ..Reply::ok()
            }),
            Step::RunTests {
                filter,
                shots,
                case_timeout_secs,
                ..
            } => conformance::run_tests(&filter, shots, case_timeout_secs),
            Step::A11yAudit { id } => {
                let rows = with_tree(|t| t.a11y_nodes());
                let rows: Vec<_> = match &id {
                    Some(want) => rows.into_iter().filter(|(nid, ..)| nid == want).collect(),
                    None => rows,
                };
                if let Some(want) = &id
                    && rows.is_empty()
                {
                    return Err(Reply::fail(
                        format!("a11y_audit: no element {want:?}"),
                        true,
                    ));
                }
                let mut fails = Vec::new();
                for (nid, _kind, expected, actual) in &rows {
                    audit_a11y_node(nid, expected, actual, &mut fails);
                }
                if !fails.is_empty() {
                    return Err(Reply::fail(
                        format!("a11y_audit: {}", fails.join("; ")),
                        false,
                    ));
                }
                Ok(Reply::ok())
            }
        }
    })();
    let mut reply = result.unwrap_or_else(|r| r);
    if reply.ok
        && !absent_optional_action
        && let (Some(class), Some(id)) = (evidence_class, evidence_id)
        && let Ok(catalog) = id_catalog()
        && let Ok(d) = catalog.resolve(&id)
    {
        reply.id_evidence = Box::new([day_script_protocol::IdEvidence {
            family: d.family.clone(),
            class,
        }]);
    }
    reply.fast_animations = Some(day_core::testing::fast_animations());
    reply
}

/// Compare readable, shown native accessibility nodes. Hidden navigation panes may retain
/// widgets whose platform accessibility nodes omit their metadata until shown again.
fn audit_a11y_node(
    nid: &str,
    expected: &day_spec::A11yProps,
    actual: &day_spec::NativeSnapshot,
    fails: &mut Vec<String>,
) {
    if !actual.found || actual.visible == Some(false) {
        return;
    }
    if actual.identifier.as_deref() != Some(nid) {
        fails.push(format!(
            "{nid}: native identifier {:?} ≠ {nid:?}",
            actual.identifier
        ));
    }
    // Role: audit only explicit (user-set) roles, the canvas/custom cases where
    // Day itself applies a role. Native controls own their roles (Day's job
    // is to not break them, §13), and those vary per platform, so we don't diff
    // the kind-default. Compare only when the native role also maps to a known Role.
    if expected.role != day_spec::Role::None
        && actual.role != day_spec::Role::None
        && !role_eq(expected.role, actual.role)
    {
        fails.push(format!(
            "{nid}: role {:?} ≠ expected {:?}",
            actual.role, expected.role
        ));
    }
    if let Some(lbl) = &expected.label
        && actual.label.as_deref() != Some(lbl.as_str())
    {
        fails.push(format!(
            "{nid}: label {:?} ≠ expected {lbl:?}",
            actual.label
        ));
    }
    if let Some(val) = &expected.value
        && actual.value.as_deref() != Some(val.as_str())
    {
        fails.push(format!(
            "{nid}: value {:?} ≠ expected {val:?}",
            actual.value
        ));
    }
}

/// Two roles match for audit purposes; `Heading` levels are ignored (the native role carries
/// no level).
fn role_eq(a: day_spec::Role, b: day_spec::Role) -> bool {
    use day_spec::Role::Heading;
    matches!((a, b), (Heading(_), Heading(_))) || a == b
}

// ---------------------------------------------------------------------------
// base64 (screenshots cross as one JSON line): day-process's, under the names this crate had
// ---------------------------------------------------------------------------

#[must_use]
pub fn b64encode(data: &[u8]) -> String {
    day_process::base64::encode(data)
}

/// The bytes `s` encodes, or none when it is not base64.
#[must_use]
pub fn b64decode(s: &str) -> Vec<u8> {
    day_process::base64::decode(s).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_accept_replaces_the_listener_until_a_replacement_also_fails() {
        let mut binds = 0;
        let mut attempts = Vec::new();
        serve_connections(
            || {
                binds += 1;
                assert!(binds <= 3, "a persistent failure must stop the test server");
                Some(binds)
            },
            |listener| {
                attempts.push(*listener);
                if attempts.as_slice() == [1, 2] {
                    // One client reached the replacement, so it can recover independently later.
                    Ok(())
                } else {
                    Err(std::io::Error::from(std::io::ErrorKind::NotConnected))
                }
            },
        );
        assert_eq!(attempts, [1, 2, 2, 3]);
    }

    #[test]
    fn a_step_before_the_backend_starts_waits_instead_of_panicking() {
        // The poster is process-wide and never removed: once another test in this binary has
        // launched a tree, there is no "before" left to test.
        if day_reactive::has_main_poster() {
            return;
        }
        let step: Step = serde_json::from_value(serde_json::json!({"op": "tap", "id": "anything"}))
            .expect("a tap step parses");
        let reply = run_on_main(step, Duration::from_millis(50), 1);
        assert!(!reply.ok, "{reply:?}");
        assert!(reply.retryable, "a starting app is retried: {reply:?}");
    }

    #[test]
    fn a11y_audit_checks_metadata_when_visible_or_visibility_is_unknown() {
        // Synthetic snapshots model an Android list parked behind a compact detail pane.
        let expected = day_spec::A11yProps {
            label: Some("Fixture list".into()),
            ..Default::default()
        };
        let mut actual = day_spec::NativeSnapshot {
            found: true,
            identifier: Some("fixture-list".into()),
            visible: Some(false),
            ..Default::default()
        };
        let mut fails = Vec::new();
        audit_a11y_node("fixture-list", &expected, &actual, &mut fails);
        assert!(
            fails.is_empty(),
            "hidden panes need not expose their labels"
        );

        for visible in [Some(true), None] {
            actual.visible = visible;
            fails.clear();
            audit_a11y_node("fixture-list", &expected, &actual, &mut fails);
            assert_eq!(
                fails.len(),
                1,
                "missing labels must still fail: {visible:?}"
            );
            assert!(fails[0].contains("label None"));
        }

        actual.visible = Some(true);
        actual.label = expected.label.clone();
        fails.clear();
        audit_a11y_node("fixture-list", &expected, &actual, &mut fails);
        assert!(
            fails.is_empty(),
            "the list exposes its label when shown again"
        );

        actual.label = None;
        actual.found = false;
        audit_a11y_node("fixture-list", &expected, &actual, &mut fails);
        assert!(
            fails.is_empty(),
            "unreadable accessibility nodes remain unsupported"
        );
    }

    #[test]
    fn dialog_steps_hold_requests_until_an_explicit_response() {
        use day_spec::present::{PresentResult, PresentSpec};
        use std::future::Future;
        use std::task::{Context, Poll, Waker};
        assert!(serde_json::from_str::<Step>(r#"{"op":"dialog_mode","mode":"typo"}"#).is_err());
        let mode: Step = serde_json::from_str(r#"{"op":"dialog_mode","mode":"scripted"}"#).unwrap();
        assert!(exec(mode, 0).ok);
        assert!(exec(Step::AssertNotPresented, 0).ok);
        // No tree is installed: neither presenting nor answering may call a toolkit.
        let mut future = std::pin::pin!(day_core::present(PresentSpec::OpenFile {
            title: "Choose file".into(),
            filters: vec![],
            multiple: false,
        }));
        let mut cx = Context::from_waker(Waker::noop());
        assert!(future.as_mut().poll(&mut cx).is_pending());
        assert!(
            exec(
                Step::AssertPresented {
                    title: Some("Choose file".into())
                },
                0
            )
            .ok
        );
        assert!(!exec(Step::AssertNotPresented, 0).ok);
        let refused = exec(
            Step::DialogMode {
                mode: DialogMode::Native,
            },
            0,
        );
        assert!(!refused.ok && !refused.retryable);
        assert!(
            exec(
                Step::Respond {
                    button: None,
                    text: None,
                    path: None,
                    dismiss: true
                },
                0
            )
            .ok
        );
        assert_eq!(
            future.as_mut().poll(&mut cx),
            Poll::Ready(PresentResult::Dismissed)
        );
        assert!(exec(Step::AssertNotPresented, 0).ok);
        assert!(
            exec(
                Step::DialogMode {
                    mode: DialogMode::Native
                },
                0
            )
            .ok
        );
    }

    #[test]
    fn optional_tap_only_skips_absent_elements_after_transitions_settle() {
        use day_pieces::prelude::*;
        let _guard = ENV_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        day_core::uninstall_tree();
        let enabled = Signal::new(false);
        let presses = Signal::new(0);
        let (mock, probe) = day_mock::MockToolkit::new();
        day_core::launch_with(mock, day_spec::WindowOptions::default(), move || {
            button("Remove fixture")
                .enabled(move || enabled.get())
                .action(move || presses.update(|n| *n += 1))
                .id(day_core::id!(remove_fixture))
                .height(50.)
                .grow(Dimension::Width)
                .any()
        });
        let tap = |id, optional| {
            exec(
                serde_json::from_value(serde_json::json!({
                    "op": "tap", "id": id, "if_present": optional
                }))
                .unwrap(),
                1,
            )
        };
        assert!(!tap("missing", false).ok);
        let absent = tap("missing", true);
        assert!(absent.ok);
        assert!(absent.id_evidence.is_empty());
        probe.state.borrow_mut().ui_busy = true;
        assert!(!tap("missing", true).ok);
        probe.state.borrow_mut().ui_busy = false;
        let disabled = tap("remove_fixture", true);
        assert!(!disabled.ok && disabled.retryable);
        assert_eq!(presses.get(), 0);
        enabled.set(true);
        id_catalog().expect("the compiled test fixture registry is valid");
        let present = tap("remove_fixture", true);
        assert!(present.ok);
        assert_eq!(present.id_evidence.len(), 1);
        assert_eq!(present.id_evidence[0].family, "remove_fixture");
        assert_eq!(
            present.id_evidence[0].class,
            day_script_protocol::EvidenceClass::Interaction
        );
        assert_eq!(presses.get(), 1);
        day_core::uninstall_tree();
    }

    /// Both forms of `nav_back` reach an app's `on_system_back` handler (docs/navigation.md
    /// "Handling the system Back"): Day's rail, and `native: true`, which presses the platform's
    /// back (the mock answers it in Android's order). Disabled, the handler takes neither, and a
    /// phone-width run fails the step as "nothing to pop".
    #[test]
    fn nav_back_steps_reach_the_system_back_handler() {
        use day_pieces::prelude::*;
        let _guard = ENV_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        day_core::uninstall_tree();
        let enabled = Signal::new(true);
        let backs = Signal::new(0);
        let (mock, probe) = day_mock::MockToolkit::new();
        day_core::launch_with(mock, day_spec::WindowOptions::default(), move || {
            label("Fixture page")
                .on_system_back(move || enabled.get(), move || backs.update(|n| *n += 1))
                .any()
        });
        let back = |native: bool| exec(Step::NavBack { native }, 1);
        assert!(back(false).ok);
        assert_eq!(backs.get(), 1);
        assert!(back(true).ok);
        assert_eq!(backs.get(), 2);
        enabled.set(false);
        day_reactive::flush_sync();
        assert!(!probe.system_back_armed());
        // Whether a missing pop fails depends on the width class; the handler must not run.
        let _ = back(false);
        let _ = back(true);
        assert_eq!(backs.get(), 2);
        day_core::uninstall_tree();
    }

    #[test]
    fn tap_waits_for_navigation_and_enabled_state_before_dispatching_once() {
        use day_pieces::prelude::*;
        let _guard = ENV_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        day_core::uninstall_tree();
        let enabled = Signal::new(false);
        let presses = Signal::new(0);
        let (mock, probe) = day_mock::MockToolkit::new();
        day_core::launch_with(mock, day_spec::WindowOptions::default(), move || {
            button("Fixture download")
                .enabled(move || enabled.get())
                .action(move || presses.update(|n| *n += 1))
                .id(day_core::id!(fixture_download))
                .height(50.)
                .grow(Dimension::Width)
                .any()
        });
        let tap = || {
            exec(
                serde_json::from_value(serde_json::json!({
                    "op": "tap", "id": "fixture_download"
                }))
                .unwrap(),
                1,
            )
        };
        let reply = tap();
        assert!(!reply.ok && reply.retryable);
        assert!(reply.error.unwrap().contains("disabled"));
        assert_eq!(presses.get(), 0);
        enabled.set(true);
        probe.state.borrow_mut().ui_busy = true;
        assert!(!tap().ok);
        assert!(!exec(Step::WaitIdle, 1).ok);
        assert_eq!(presses.get(), 0);
        probe.state.borrow_mut().ui_busy = false;
        assert!(exec(Step::WaitIdle, 1).ok);
        assert!(tap().ok);
        assert_eq!(presses.get(), 1);
        day_core::uninstall_tree();
    }

    #[test]
    fn capture_acknowledgments_are_optional_and_pending_stays_internal() {
        let old: Reply = serde_json::from_str(r#"{"ok":true}"#).unwrap();
        assert_eq!(old.capture_revision, None);
        assert_eq!(old.fast_animations, None);
        let reply = Reply {
            capture_revision: Some(73),
            fast_animations: Some(true),
            capture_pending: true,
            ..Reply::ok()
        };
        let json = serde_json::to_value(reply).unwrap();
        assert_eq!(json["capture_revision"], 73);
        assert!(json.get("capture_pending").is_none());
        let decoded: Reply = serde_json::from_value(json).unwrap();
        assert_eq!(decoded.capture_revision, Some(73));
        assert_eq!(decoded.fast_animations, Some(true));
    }

    /// Serialize the env mutation below (`set_var` is unsafe under concurrency in edition 2024).
    static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// The budget that decides whether a busy CI runner fails a walkthrough. One
    /// `main thread did not respond` was enough to fail an otherwise perfect 407-step run, so the
    /// default is generous, the environment can raise it, and a step that asks for longer gets it.
    #[test]
    fn the_main_thread_budget_is_generous_overridable_and_never_below_the_step() {
        let five = Duration::from_secs(5);
        let _guard = ENV_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // SAFETY: the guard above serializes every mutation of this variable in this crate.
        unsafe { std::env::remove_var("DAY_SCRIPT_MAIN_TIMEOUT_SECS") };
        assert_eq!(
            main_thread_budget(five),
            Duration::from_secs_f64(DEFAULT_MAIN_TIMEOUT_SECS)
        );
        // A step declaring a longer wait is saying the app may legitimately take that long.
        assert_eq!(
            main_thread_budget(Duration::from_secs(120)),
            Duration::from_secs(120)
        );
        // SAFETY: ENV_LOCK is still held (see the first mutation above).
        unsafe { std::env::set_var("DAY_SCRIPT_MAIN_TIMEOUT_SECS", "90") };
        assert_eq!(main_thread_budget(five), Duration::from_secs(90));
        // Nonsense is ignored rather than producing a zero budget that fails every step.
        for bad in ["0", "-3", "abc", ""] {
            // SAFETY: ENV_LOCK is still held (see the first mutation above).
            unsafe { std::env::set_var("DAY_SCRIPT_MAIN_TIMEOUT_SECS", bad) };
            assert_eq!(
                main_thread_budget(five),
                Duration::from_secs_f64(DEFAULT_MAIN_TIMEOUT_SECS),
                "{bad:?} should fall back to the default"
            );
        }
        // SAFETY: ENV_LOCK is still held (see the first mutation above).
        unsafe { std::env::remove_var("DAY_SCRIPT_MAIN_TIMEOUT_SECS") };
    }

    /// A download finishing or an upload's receipt can take far longer than the shared wait, and
    /// a step's `timeout_secs` is how a script says so. An `assert_text` that dropped the field
    /// failed after five seconds while its script promised two minutes.
    #[test]
    fn assert_text_honors_its_own_timeout() {
        let step = |json: &str| serde_json::from_str::<Step>(json).expect("step");
        let slow = step(r#"{"op":"assert_text","id":"state","text":"done","timeout_secs":120}"#);
        assert_eq!(slow.wait_budget_secs(), 120.0);
        let plain = step(r#"{"op":"assert_text","id":"state","text":"done"}"#);
        assert_eq!(plain.wait_budget_secs(), DEFAULT_TIMEOUT_SECS);
        let waiting = step(r#"{"op":"wait_for","id":"state","timeout_secs":30}"#);
        assert_eq!(waiting.wait_budget_secs(), 30.0);
    }

    /// A cold WebView2 engine can take longer than five seconds. The serialized step's
    /// budget must reach the engine poller, matching the CLI's socket timeout budget.
    #[test]
    fn web_eval_honors_its_own_timeout() {
        for (timeout, expected) in [
            (None, DEFAULT_TIMEOUT_SECS),
            (Some(30.0), 30.0),
            (Some(0.0), DEFAULT_TIMEOUT_SECS),
            (Some(-1.0), DEFAULT_TIMEOUT_SECS),
        ] {
            let step: Step = serde_json::from_value(serde_json::json!({
                "op": "web_eval", "id": "page", "script": "document.title",
                "timeout_secs": timeout,
            }))
            .expect("web_eval step");
            assert_eq!(step.wait_budget_secs(), expected);
        }
    }

    /// `menu: { id: … }` is the address that survives a label change (which is exactly what a
    /// checked item does to itself on every state flip), and it never falls back to the label,
    /// so a step naming an id that is not there fails instead of hitting a lookalike.
    #[test]
    fn menu_id_addresses_an_item_whose_label_moves() {
        use day_spec::MenuItem as MI;
        let model = |mark: &str| {
            vec![MI::Submenu {
                label: "View".into(),
                role: None,
                items: vec![
                    MI::Action {
                        id: Some("view-grid".into()),
                        action: 42,
                        label: format!("{mark}Grid"),
                        shortcut: None,
                        enabled: true,
                        checked: Some(mark == "\u{2713} "),
                        role: None,
                        icon: None,
                    },
                    MI::Action {
                        id: None,
                        action: 7,
                        label: "Grid".into(),
                        shortcut: None,
                        enabled: true,
                        checked: None,
                        role: None,
                        icon: None,
                    },
                ],
            }]
        };
        let by_id = |items: &[MI]| {
            find_menu_actions(items, "", None, Some("view-grid"), &[])
                .into_iter()
                .map(|(a, _, _)| a)
                .collect::<Vec<_>>()
        };
        // Same id on either side of the flip, though the label is a different string each time.
        assert_eq!(by_id(&model("\u{2713} ")), vec![42]);
        assert_eq!(by_id(&model("    ")), vec![42]);
        // The unmarked spelling matches the other item by label, which is the ambiguity an id
        // exists to avoid.
        assert_eq!(
            find_menu_actions(&model("    "), "Grid", None, None, &[])
                .into_iter()
                .map(|(a, _, _)| a)
                .collect::<Vec<_>>(),
            vec![7]
        );
        // An id that is not in the model matches nothing: never the same-named item by label.
        assert_eq!(
            find_menu_actions(&model("    "), "Grid", None, Some("view-ruler"), &[]),
            [] as [(u64, bool, std::vec::Vec<std::string::String>); 0]
        );
    }
}
