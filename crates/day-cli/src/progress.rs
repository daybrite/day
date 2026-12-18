// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

//! The live progress panel for the slow steps of `day build` and `day launch` (DESIGN.md §16.3).
//!
//! Day captures what cargo, git and xcodebuild print and shows it only when a step fails, so a
//! first build on a new machine would otherwise sit on one status line for minutes. A [`Task`]
//! covers one such [`Step`]. While it runs, the bottom of the terminal shows a two-line panel:
//! the step, a bar, how long it has taken and, where the tool reports a count (cargo's units,
//! git's objects), the share done and an estimate of the time left; under it, what the tool is
//! working on right now. A step the tool gives no count for draws a beam sweeping the bar's track.
//!
//! ```text
//!    Compiling ━━━━━━━━━━━━━━━━━━╸─────────────────  58%  262/452  0:41  about 1 min left
//!              objc2-app-kit · day-core · wgpu-hal
//! ```
//!
//! The bar is colored like a sunrise, indigo through rose and orange to gold, by position, so it
//! warms as it fills. Terminals without 24-bit color get the nearest 256-color shades, and
//! `NO_COLOR` keeps the heavy and light line glyphs, which still read as filled and empty.
//! A step that succeeds leaves one line behind saying what it did and how long it took.
//!
//! By default the panel is drawn only when stderr is a terminal outside CI and `--verbose` is off;
//! `--progress`/`--no-progress` (or `DAY_PROGRESS`) override that. Everywhere else (CI, a pipe,
//! an editor's output pane) a task does nothing and the output is what it was before. Neither
//! choice changes how a command runs, its deadline included: only what reaches the screen.
//!
//! Clearing the panel assumes nothing else was written to the terminal since it was drawn, so
//! anything printed while a task is live must go through [`above`], which lifts the panel, prints,
//! and draws it again. [`crate::ops::status`] and the warnings printed between build steps do;
//! a bare `eprintln!` or `println!` there would leave the old panel's rows on the screen.

use std::fmt::Write as _;
use std::io::{IsTerminal, Write};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anstyle::{AnsiColor, Color, Style};

use crate::term::{BOLD, DIM, HEADER, SKY};

/// How often the panel is redrawn, and how far the beam moves each time: one cell per tick.
const TICK: Duration = Duration::from_millis(60);
/// A step that finishes sooner than this never draws, so a warm build doesn't flicker.
const SHOW_AFTER: Duration = Duration::from_secs(1);
/// The estimate waits for this much of a phase, so its first second or two of counting
/// doesn't set the figure.
const ESTIMATE_AFTER: Duration = Duration::from_secs(5);
/// How long one detail must stand before the panel shows how long it has stood.
const HELD_AFTER: Duration = Duration::from_secs(10);
/// cargo's progress frames need a width when they are forced into a pipe. Wide enough that the
/// frame carries the names of the crates in flight.
const CARGO_FRAME_WIDTH: &str = "200";
/// The label column: status verbs are right-aligned in 12 columns, then a space.
const INDENT: usize = 13;

/// The sunrise the bar is painted with: (position in thousandths, color).
const SUNRISE: [(usize, (u8, u8, u8)); 4] = [
    (0, (94, 96, 206)),     // indigo
    (450, (214, 76, 140)),  // rose
    (750, (245, 128, 52)),  // orange
    (1000, (255, 210, 70)), // gold
];
/// The empty part of the bar's track.
const TRACK: Style = Style::new().fg_color(Some(Color::Ansi(AnsiColor::BrightBlack)));

/// A slow step of a build or launch, with what the panel says about it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    /// `git clone` under `day launch --git`.
    Clone,
    /// `cargo metadata`, which on a cold machine downloads every crate and git source.
    Resolve,
    /// A cargo build of the app.
    Compile,
    /// xcodebuild's half of an Apple build: Swift, the script phase, linking, the bundle.
    Xcode,
    /// gradle's half of an Android build.
    Gradle,
}

impl Step {
    fn label(self) -> &'static str {
        match self {
            Step::Clone => "Cloning",
            Step::Resolve => "Resolving",
            Step::Compile => "Compiling",
            Step::Xcode | Step::Gradle => "Building",
        }
    }

    fn tool(self) -> Tool {
        match self {
            Step::Clone => Tool::Git,
            Step::Resolve | Step::Compile => Tool::Cargo,
            Step::Xcode => Tool::Xcodebuild,
            Step::Gradle => Tool::Gradle,
        }
    }

    /// The line a successful step leaves: a past-tense verb for the label column, what it did,
    /// and a note for after the time.
    fn summary(self, line: &Line) -> (&'static str, String, Option<String>) {
        let total = |phase: &str| {
            line.totals
                .iter()
                .find(|(p, _)| p == phase)
                .map(|(_, t)| *t)
        };
        match self {
            Step::Clone => (
                "Cloned",
                total("receiving objects")
                    .map_or_else(|| "the repository".to_owned(), |n| format!("{n} objects")),
                None,
            ),
            Step::Resolve => (
                "Resolved",
                "dependencies".to_owned(),
                line.downloaded.as_ref().map(|d| format!("downloaded {d}")),
            ),
            Step::Compile => (
                "Compiled",
                total("Building").map_or_else(
                    || "the Rust code".to_owned(),
                    |n| format!("{n} build units"),
                ),
                None,
            ),
            Step::Xcode => ("Finished", "xcodebuild".to_owned(), None),
            Step::Gradle => ("Finished", "gradle".to_owned(), None),
        }
    }
}

/// The tool whose output a watched run reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tool {
    Cargo,
    Git,
    Xcodebuild,
    Gradle,
}

/// What a watched run passes to the threads that read its output: which task to update, how to
/// read the tool, and whether to print each output line above the panel.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Watch {
    task: u64,
    tool: Tool,
    echo: bool,
}

impl Watch {
    /// The same watch, printing each line of the tool's output as it arrives. For a build step
    /// whose output reached the terminal before the panel existed.
    pub(crate) fn echoed(self) -> Self {
        Self { echo: true, ..self }
    }
}

/// One slow step. Dropping it clears the panel and, if the step succeeded after drawing, prints
/// its summary line.
pub(crate) struct Task {
    id: u64,
    step: Step,
    stop: Option<Arc<AtomicBool>>,
    ticker: Option<JoinHandle<()>>,
}

impl Task {
    /// A [`Watch`] for a command run under this task, or `None` when the task draws nothing:
    /// the caller then runs the command exactly as it did before.
    pub(crate) fn watch(&self) -> Option<Watch> {
        self.stop.as_ref().map(|_| Watch {
            task: self.id,
            tool: self.step.tool(),
            echo: false,
        })
    }

    /// [`crate::ops::run_capture`] for a build step under this task: watched when the panel is
    /// drawn, and exactly as before when it is not. Neither has a deadline.
    pub(crate) fn capture(&self, cmd: &mut Command, what: &str) -> Result<Output, String> {
        match self.watch() {
            Some(watch) => crate::ops::run_capture_watched(cmd, what, None, Some(watch)),
            None => crate::ops::run_capture(cmd, what),
        }
    }
}

impl Drop for Task {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            stop.store(true, Ordering::Relaxed);
        }
        if let Some(ticker) = self.ticker.take() {
            let _ = ticker.join();
        }
        let mut live = lock();
        if live.as_ref().is_some_and(|l| l.id == self.id)
            && let Some(mut line) = live.take()
        {
            line.clear();
            if line.shown && line.ok == Some(true) {
                let (verb, what, note) = self.step.summary(&line);
                let took = clock(line.started.elapsed());
                let note = note.map_or_default(|n| format!(" · {n}"));
                anstream::eprintln!(
                    "{HEADER}{verb:>12}{HEADER:#} {what} in {SKY}{took}{SKY:#}{DIM}{note}{DIM:#}"
                );
            }
        }
    }
}

/// Start a task for `step`. It draws nothing when the panel is off or another task is already
/// running, so nested steps stay under the outer one.
pub(crate) fn task(step: Step) -> Task {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let idle = Task {
        id: 0,
        step,
        stop: None,
        ticker: None,
    };
    if !enabled() {
        return idle;
    }
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    {
        let mut live = lock();
        if live.is_some() {
            return idle;
        }
        *live = Some(Line::new(id, step.label()));
    }
    let stop = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&stop);
    let ticker = std::thread::spawn(move || {
        while !flag.load(Ordering::Relaxed) {
            std::thread::sleep(TICK);
            if let Some(line) = lock().as_mut() {
                line.draw();
            }
        }
    });
    Task {
        id,
        step,
        stop: Some(stop),
        ticker: Some(ticker),
    }
}

/// [`Command::output`] under a task for `step`, for a tool that is quick when its work is cached
/// and slow on a cold machine: cargo resolving a graph whose crates it has never fetched.
pub(crate) fn output(cmd: &mut Command, step: Step) -> std::io::Result<Output> {
    let task = task(step);
    match task.watch() {
        Some(watch) => crate::ops::run_capture_watched(cmd, step.label(), None, Some(watch))
            .map_err(std::io::Error::other),
        None => cmd.output(),
    }
}

/// Print with `print` above the panel, if one is drawn.
pub(crate) fn above(print: impl FnOnce()) {
    let mut live = lock();
    if let Some(line) = live.as_mut() {
        line.clear();
    }
    print();
    if let Some(line) = live.as_mut() {
        line.draw();
    }
}

/// Set up `cmd` for the watched run: cargo is told to write its progress frames into the pipe,
/// which it otherwise does only for a terminal.
pub(crate) fn prepare(cmd: &mut Command, watch: Watch) {
    if watch.tool == Tool::Cargo {
        cmd.env("CARGO_TERM_PROGRESS_WHEN", "always")
            .env("CARGO_TERM_PROGRESS_WIDTH", CARGO_FRAME_WIDTH);
        if watch.echo {
            cmd.env("CARGO_TERM_COLOR", "always");
        }
    }
}

/// The watched command exited, successfully or not. A task whose commands all succeeded leaves
/// its summary line.
pub(crate) fn finished(watch: Watch, success: bool) {
    if let Some(line) = lock().as_mut().filter(|l| l.id == watch.task) {
        line.ok = Some(line.ok.unwrap_or(true) && success);
    }
}

/// One line (`frame` false) or one `\r`-ended redraw frame of the watched tool's output, from
/// its stderr (`stderr` true) or its stdout. Each tool is read on the stream it narrates on:
/// cargo's stdout is `cargo metadata`'s JSON, which no progress parser should see.
pub(crate) fn read(watch: Watch, raw: &[u8], frame: bool, stderr: bool) {
    let narrates = match watch.tool {
        Tool::Cargo | Tool::Git => stderr,
        Tool::Xcodebuild | Tool::Gradle => !stderr,
    };
    let seen = if narrates {
        let text = strip_ansi(&String::from_utf8_lossy(raw));
        match watch.tool {
            Tool::Cargo => cargo(&text),
            Tool::Git => git(&text),
            Tool::Xcodebuild => xcodebuild(&text),
            Tool::Gradle => gradle(&text),
        }
    } else {
        None
    };
    let mut live = lock();
    let mut line = live.as_mut().filter(|l| l.id == watch.task);
    if let (Some(line), Some(seen)) = (line.as_mut(), seen) {
        line.update(seen, watch.tool);
    }
    if watch.echo && !frame {
        if let Some(line) = line.as_mut() {
            line.clear();
        }
        let mut err = std::io::stderr().lock();
        let _ = err.write_all(raw);
        let _ = err.write_all(b"\n");
        let _ = err.flush();
        drop(err);
        if let Some(line) = line {
            line.draw();
        }
    }
}

/// `--progress` (`Some(true)`), `--no-progress` (`Some(false)`), or neither: set once at
/// startup from the flags or `DAY_PROGRESS`.
static FORCED: OnceLock<Option<bool>> = OnceLock::new();

/// Record the `--progress`/`--no-progress` choice (called once at startup; `None` = decide from
/// the terminal).
pub(crate) fn force(on: Option<bool>) {
    let _ = FORCED.set(on);
}

fn enabled() -> bool {
    // `--verbose` prints the tools' own output in the panel's place, and a Windows console that
    // can't be switched to escape sequences would print them as text.
    if crate::ops::verbose() || anstyle_query::windows::enable_ansi_colors() == Some(false) {
        return false;
    }
    FORCED.get().copied().flatten().unwrap_or_else(|| {
        std::io::stderr().is_terminal()
            && std::env::var_os("TERM").is_none_or(|t| t != "dumb")
            // A CI log keeps every redraw as a line of its own, even where the runner gives the
            // job a terminal.
            && !crate::ops::ci()
    })
}

fn lock() -> MutexGuard<'static, Option<Line>> {
    static LIVE: Mutex<Option<Line>> = Mutex::new(None);
    LIVE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What the terminal can show, asked once.
struct Palette {
    /// Styles are written at all (not under `NO_COLOR`, for one).
    color: bool,
    /// 24-bit color; otherwise the 256-color cube.
    truecolor: bool,
}

fn palette() -> &'static Palette {
    static PALETTE: OnceLock<Palette> = OnceLock::new();
    PALETTE.get_or_init(|| {
        let program = std::env::var("TERM_PROGRAM").unwrap_or_default();
        Palette {
            color: anstream::AutoStream::choice(&std::io::stderr()) != anstream::ColorChoice::Never,
            truecolor: anstyle_query::truecolor()
                || std::env::var_os("WT_SESSION").is_some()
                || matches!(
                    program.as_str(),
                    "iTerm.app" | "WezTerm" | "vscode" | "ghostty" | "zed"
                ),
        }
    })
}

/// The sunrise's color at `at` thousandths of the way along.
fn sunrise(at: usize) -> Color {
    let at = at.min(1000);
    let (rgb, next) = SUNRISE
        .windows(2)
        .find(|w| at <= w[1].0)
        .map_or((SUNRISE[3], SUNRISE[3]), |w| (w[0], w[1]));
    let mix = |a: u8, b: u8| {
        let span = next.0.saturating_sub(rgb.0).max(1);
        let into = at.saturating_sub(rgb.0);
        let (a, b) = (usize::from(a), usize::from(b));
        let value = if b >= a {
            a + (b - a) * into / span
        } else {
            a - (a - b) * into / span
        };
        u8::try_from(value).unwrap_or(u8::MAX)
    };
    let (r, g, b) = (
        mix(rgb.1.0, next.1.0),
        mix(rgb.1.1, next.1.1),
        mix(rgb.1.2, next.1.2),
    );
    if palette().truecolor {
        Color::Rgb(anstyle::RgbColor(r, g, b))
    } else {
        // The nearest entry of the 6×6×6 cube in the 256-color palette.
        let six = |c: u8| (u16::from(c) * 5 + 127) / 255;
        let index = 16 + 36 * six(r) + 6 * six(g) + six(b);
        Color::Ansi256(anstyle::Ansi256Color(
            u8::try_from(index).unwrap_or(u8::MAX),
        ))
    }
}

/// One styled piece of the panel.
type Piece = (String, Style);

/// What one piece of a tool's output says.
#[derive(Debug, Default, PartialEq, Eq)]
struct Seen {
    /// `(phase, done, total)`: a count, and the phase it counts. A new phase starts the
    /// estimate over.
    count: Option<(String, u32, u32)>,
    detail: Option<String>,
    /// cargo's `Downloaded 497 crates (90.9MiB) …`, as `497 crates (90.9MiB)`.
    downloaded: Option<String>,
}

/// The state of the drawn panel.
struct Line {
    id: u64,
    label: &'static str,
    started: Instant,
    detail: String,
    /// When the detail last changed: a unit that holds it for long shows how long.
    detail_since: Instant,
    count: Option<Count>,
    /// The last total seen for each counted phase, for the summary.
    totals: Vec<(String, u32)>,
    downloaded: Option<String>,
    /// `Some(true)` once every watched command under the task has succeeded.
    ok: Option<bool>,
    /// The panel's rows on the screen now, so the next draw can go back over them.
    rows: usize,
    /// Whether the panel was ever drawn: a step too quick to draw leaves no summary either.
    shown: bool,
}

struct Count {
    tool: Tool,
    phase: String,
    done: u32,
    total: u32,
    /// When this phase's count was first seen, and its value then: the base of the rate.
    since: Instant,
    from: u32,
    /// The last estimate, the count it was made at, and when: while the count stands still (one
    /// large crate compiling, then the link) the estimate counts down instead of growing.
    estimate: Option<(u32, Instant, Duration)>,
    /// The share last drawn, in thousandths: the bar never moves backwards.
    shown: usize,
}

impl Line {
    fn new(id: u64, label: &'static str) -> Self {
        Self {
            id,
            label,
            started: Instant::now(),
            detail: String::new(),
            detail_since: Instant::now(),
            count: None,
            totals: Vec::new(),
            downloaded: None,
            ok: None,
            rows: 0,
            shown: false,
        }
    }

    fn update(&mut self, seen: Seen, tool: Tool) {
        if let Some(detail) = seen.detail
            && detail != self.detail
        {
            self.detail = detail;
            self.detail_since = Instant::now();
        }
        if seen.downloaded.is_some() {
            self.downloaded = seen.downloaded;
        }
        if let Some((phase, done, total)) = seen.count {
            match self.totals.iter_mut().find(|(p, _)| *p == phase) {
                Some(entry) => entry.1 = total,
                None => self.totals.push((phase.clone(), total)),
            }
            match &mut self.count {
                Some(c) if c.phase == phase && c.total == total => c.done = done,
                _ => {
                    self.count = Some(Count {
                        tool,
                        phase,
                        done,
                        total,
                        since: Instant::now(),
                        from: done,
                        estimate: None,
                        shown: 0,
                    });
                }
            }
        }
    }

    fn draw(&mut self) {
        let now = Instant::now();
        if now.duration_since(self.started) < SHOW_AFTER {
            return;
        }
        let width = terminal_size::terminal_size_of(std::io::stderr())
            .map(|(w, _)| usize::from(w.0))
            .filter(|w| *w > 0)
            .unwrap_or(80);
        let rows = self.render(now, width);
        let mut buf = self.rewind();
        let color = palette().color;
        // One column short of the width on every row, so the cursor never wraps.
        let room = width.saturating_sub(1);
        for (i, row) in rows.iter().enumerate() {
            if i > 0 {
                buf.push('\n');
            }
            let mut used = 0;
            for (text, style) in row {
                let left = room.saturating_sub(used);
                if left == 0 {
                    break;
                }
                let piece: String = text.chars().take(left).collect();
                used += piece.chars().count();
                if color {
                    let _ = write!(buf, "{style}{piece}{style:#}");
                } else {
                    buf.push_str(&piece);
                }
            }
        }
        let mut err = std::io::stderr().lock();
        let _ = err.write_all(buf.as_bytes());
        let _ = err.flush();
        self.rows = rows.len();
        self.shown = true;
    }

    /// The escape sequence that takes the cursor back to the panel's first row and clears from
    /// there down, or nothing when no panel is drawn.
    fn rewind(&self) -> String {
        match self.rows {
            0 => String::new(),
            1 => "\r\x1b[J".to_owned(),
            n => format!("\r\x1b[{}A\x1b[J", n - 1),
        }
    }

    fn clear(&mut self) {
        if self.rows == 0 {
            return;
        }
        let mut err = std::io::stderr().lock();
        let _ = err.write_all(self.rewind().as_bytes());
        let _ = err.flush();
        self.rows = 0;
    }

    /// The panel's rows as styled pieces, the least important last in each, since a narrow
    /// terminal cuts the end.
    fn render(&mut self, now: Instant, width: usize) -> Vec<Vec<Piece>> {
        let plain = Style::new();
        let elapsed = now.duration_since(self.started);
        // The bar takes what the numbers leave, within reason.
        let cells = width.saturating_sub(INDENT + 40).clamp(12, 40);
        let mut top = vec![(format!("{:>12} ", self.label), HEADER)];
        if let Some(c) = &mut self.count {
            let left = c.left(now);
            let share = c.share(now, left);
            top.extend(bar(share, cells));
            top.push((format!(" {:>3}%", share / 10), BOLD));
            top.push((format!("  {}/{}", c.done, c.total), plain));
            top.push((format!("  {}", clock(elapsed)), SKY));
            if let Some(left) = left {
                top.push((format!("  {}", remaining(left)), plain));
            }
        } else {
            top.extend(beam(elapsed, cells));
            top.push((format!("  {}", clock(elapsed)), SKY));
        }
        let mut rows = vec![top];
        if !self.detail.is_empty() {
            let mut row = vec![(" ".repeat(INDENT), plain), (self.detail.clone(), DIM)];
            // One large crate or the final link can hold the line for minutes; say for how long.
            let held = now.duration_since(self.detail_since);
            if held >= HELD_AFTER {
                row.push((format!("  {}", clock(held)), SKY));
            }
            rows.push(row);
        }
        rows
    }
}

impl Count {
    /// The time left, once there is enough of this phase to measure.
    fn left(&mut self, now: Instant) -> Option<Duration> {
        if let Some((done, at, left)) = self.estimate
            && done == self.done
        {
            return left
                .checked_sub(now.duration_since(at))
                .filter(|l| !l.is_zero());
        }
        let left = self.measure(now)?;
        self.estimate = Some((self.done, now, left));
        Some(left)
    }

    /// How much of the phase is behind it, in thousandths of its time rather than of its count,
    /// for the bar: while an estimate stands it is the time spent over the time spent and left,
    /// so the bar keeps moving through a long last unit.
    fn share(&mut self, now: Instant, left: Option<Duration>) -> usize {
        if self.total > 0 && self.done >= self.total {
            self.shown = 1000;
            return 1000;
        }
        let spent = now.duration_since(self.since).as_secs_f64();
        let time = if let Some(left) = left {
            spent / (spent + left.as_secs_f64()).max(f64::EPSILON)
        } else {
            let units = self.units();
            match self.tool {
                Tool::Cargo => cargo_time(units),
                Tool::Git | Tool::Xcodebuild | Tool::Gradle => units,
            }
        };
        // Short of full until the count says it is done.
        self.shown = self.shown.max(thousandths(time).min(990));
        self.shown
    }

    /// The share of the phase's units done since it was first seen.
    fn units(&self) -> f64 {
        let span = self.total.saturating_sub(self.from).max(1);
        f64::from(self.done.saturating_sub(self.from)) / f64::from(span)
    }

    /// The time spent so far divided by the share of the phase's time that the count says is
    /// behind it.
    fn measure(&self, now: Instant) -> Option<Duration> {
        let spent = now.duration_since(self.since);
        self.total.checked_sub(self.from).filter(|s| *s > 0)?;
        let units = self.units();
        if spent < ESTIMATE_AFTER || units < 0.05 {
            return None;
        }
        let time = match self.tool {
            Tool::Cargo => cargo_time(units),
            Tool::Git | Tool::Xcodebuild | Tool::Gradle => units,
        };
        (time > 0.0).then(|| spent.mul_f64((1.0 - time) / time))
    }
}

/// The share of a cold cargo build's time that has passed when `units` of its units are done.
///
/// cargo's units are far from equal. A Day app's graph starts with hundreds of small crates that
/// build in parallel and ends with the large ones that wait on everything else (the platform
/// bindings, the toolkit, the app crate) and then the link, so a straight line from the unit count
/// says "10 s left" for most of the last minute. The points are cold Day-Showcase builds
/// (2026-12). On a Mac (macos-appkit, 10 cores) 89% of the units were done at 43% of the time and
/// the last two units took a fifth of it; a Linux machine (linux-gtk, 16 cores) sat between the
/// two curves. On Windows (windows-winui, 8 cores) the tail is longer still: the Windows App SDK
/// bindings' build scripts hold the last twenty units for about a third of the build.
fn cargo_time(units: f64) -> f64 {
    const CURVE: [(f64, f64); 9] = [
        (0.0, 0.0),
        (0.30, 0.11),
        (0.50, 0.23),
        (0.65, 0.32),
        (0.80, 0.39),
        (0.90, 0.44),
        (0.95, 0.65),
        (0.99, 0.75),
        (1.0, 1.0),
    ];
    const WINDOWS: [(f64, f64); 10] = [
        (0.0, 0.0),
        (0.30, 0.07),
        (0.50, 0.16),
        (0.65, 0.22),
        (0.80, 0.30),
        (0.90, 0.35),
        (0.95, 0.42),
        (0.98, 0.77),
        (0.99, 0.78),
        (1.0, 1.0),
    ];
    let curve: &[(f64, f64)] = if cfg!(windows) { &WINDOWS } else { &CURVE };
    let units = units.clamp(0.0, 1.0);
    curve.windows(2).find(|w| units <= w[1].0).map_or(1.0, |w| {
        let ((u0, t0), (u1, t1)) = (w[0], w[1]);
        t0 + (t1 - t0) * (units - u0) / (u1 - u0)
    })
}

/// A bar of `cells` cells filled to `share` thousandths, in half-cell steps: heavy line for the done
/// part in the sunrise's colors, a half-cell head, light line for the rest.
fn bar(share: usize, cells: usize) -> Vec<Piece> {
    let halves = share.min(1000) * 2 * cells / 1000;
    let span = cells.saturating_sub(1).max(1);
    (0..cells)
        .map(|i| {
            let at = i * 1000 / span;
            if i < halves / 2 {
                ("━".to_owned(), Style::new().fg_color(Some(sunrise(at))))
            } else if i == halves / 2 && halves % 2 == 1 {
                ("╸".to_owned(), Style::new().fg_color(Some(sunrise(at))))
            } else {
                ("─".to_owned(), TRACK)
            }
        })
        .collect()
}

/// The bar's track with a beam of light sweeping back and forth across it, one cell a tick: the
/// panel for a step whose tool gives no count. The beam is gold in the middle, cooling to rose at
/// its ends.
fn beam(elapsed: Duration, cells: usize) -> Vec<Piece> {
    let len = (cells / 5).max(3);
    let travel = cells.saturating_sub(len).max(1);
    let tick = usize::try_from(elapsed.as_millis() / TICK.as_millis()).unwrap_or(0);
    let phase = tick % (2 * travel);
    let start = if phase <= travel {
        phase
    } else {
        2 * travel - phase
    };
    (0..cells)
        .map(|i| {
            if (start..start + len).contains(&i) {
                // 0 at the beam's ends, 1000 in its middle.
                let half = len.max(2) / 2;
                let from_middle = (i - start).abs_diff(half);
                let warmth = 1000 - from_middle * 400 / half.max(1);
                ("━".to_owned(), Style::new().fg_color(Some(sunrise(warmth))))
            } else {
                ("─".to_owned(), TRACK)
            }
        })
        .collect()
}

/// `0:07`, `2:41`, `1:02:03`.
fn clock(elapsed: Duration) -> String {
    let s = elapsed.as_secs();
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

/// A share from 0 to 1 in thousandths.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the share is clamped to 0..=1 first, so the product is a whole number in 0..=1000"
)]
fn thousandths(share: f64) -> usize {
    (share.clamp(0.0, 1.0) * 1000.0).round() as usize
}

/// "about 2 min left", rounded so the figure doesn't change on every redraw.
fn remaining(left: Duration) -> String {
    let s = left.as_secs();
    if s < 60 {
        format!("about {} s left", ((s + 5) / 10 * 10).max(10))
    } else {
        format!("about {} min left", (s + 30) / 60)
    }
}

/// Drop ANSI escape sequences (CSI, `ESC [ … final`), which echoed cargo output carries.
fn strip_ansi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\x1b' {
            out.push(c);
            continue;
        }
        if chars.next() == Some('[') {
            for c in chars.by_ref() {
                if ('@'..='~').contains(&c) {
                    break;
                }
            }
        }
    }
    out
}

/// cargo's redraw frame (`Building [=====>    ] 312/540: a, b`) or one of its status lines
/// (`Updating crates.io index`, `Downloaded 412 crates (98.1 MB) in 4.2s`).
fn cargo(text: &str) -> Option<Seen> {
    let trimmed = text.trim();
    // A frame's brackets hold only its bar; `Finished `dev` profile [unoptimized]` is a line.
    if let Some((verb, rest)) = trimmed.split_once(" [")
        && let Some((drawn, after)) = rest.split_once("] ")
        && drawn.chars().all(|c| matches!(c, '=' | '>' | ' '))
    {
        let (counted, names) = after.split_once(": ").unwrap_or((after, ""));
        let count = counted
            .split_once('/')
            .and_then(|(d, t)| Some((d.trim().parse().ok()?, t.trim().parse().ok()?)))
            .map(|(d, t)| (verb.to_owned(), d, t));
        let detail = if !names.is_empty() {
            names.trim().replace(", ", " · ")
        } else if let Some((done, pending)) = after.trim().split_once(" complete; ") {
            // The index and git fetches of a cold resolve: `Fetch [===> ] 22 complete; 26 pending`.
            format!("fetching the crate index · {done} done, {pending}")
        } else {
            format!("{verb} {}", after.trim())
        };
        return Some(Seen {
            count,
            detail: Some(detail),
            downloaded: None,
        });
    }
    // Status lines are right-aligned under a capitalized verb; diagnostics start at column 0.
    let verb = trimmed.split(' ').next()?;
    let status = text.starts_with(' ') && verb.chars().next()?.is_ascii_uppercase();
    if !status || verb == "Compiling" || verb == "Finished" {
        return None;
    }
    // `Downloaded 497 crates (90.9MiB) in 9.44s (largest was …)` sums up the downloads.
    let downloaded = trimmed
        .strip_prefix("Downloaded ")
        .filter(|rest| {
            rest.split(' ')
                .nth(1)
                .is_some_and(|w| w.starts_with("crate"))
        })
        .and_then(|rest| rest.split_once(')').map(|(sum, _)| format!("{sum})")));
    Some(Seen {
        count: None,
        detail: Some(trimmed.replace('`', "")),
        downloaded,
    })
}

/// git's `Receiving objects:  45% (3189/7086), 1.20 MiB | 2.40 MiB/s`.
fn git(text: &str) -> Option<Seen> {
    let text = text.trim().trim_start_matches("remote:").trim();
    let (phase, rest) = text.split_once(": ")?;
    let inner = rest.split_once('(')?.1.split_once(')')?.0;
    let (done, total) = inner.split_once('/')?;
    let phase = phase.to_lowercase();
    Some(Seen {
        count: Some((phase.clone(), done.parse().ok()?, total.parse().ok()?)),
        detail: Some(phase),
        downloaded: None,
    })
}

/// xcodebuild's action lines: `Ld /…/Showcase normal (in target 'Runner' from project 'Runner')`.
fn xcodebuild(text: &str) -> Option<Seen> {
    let target = text.split_once("(in target '")?.1.split_once('\'')?.0;
    let mut words = text.split(' ');
    let action = words.next()?;
    let doing = match action {
        "CompileSwift"
        | "SwiftCompile"
        | "SwiftDriver"
        | "SwiftEmitModule"
        | "CompileSwiftSources"
        | "SwiftDriverJobDiscovery" => "compiling Swift".to_owned(),
        "CompileC" => "compiling C".to_owned(),
        "Ld" | "Libtool" => "linking".to_owned(),
        "CodeSign" => "signing".to_owned(),
        "CompileAssetCatalog" | "CompileAssetCatalogVariant" => "compiling assets".to_owned(),
        "PhaseScriptExecution" => {
            // The phase name is the next word, with its spaces escaped.
            let mut name = String::new();
            for word in words {
                if word.starts_with('/') {
                    break;
                }
                name.push_str(word.trim_end_matches('\\'));
                name.push(' ');
            }
            format!("running {}", name.trim())
        }
        other if other.chars().next()?.is_ascii_uppercase() => other.to_owned(),
        _ => return None,
    };
    Some(Seen {
        count: None,
        detail: Some(format!("{doing} · {target}")),
        downloaded: None,
    })
}

/// gradle's `> Task :app:compileDebugKotlin`, printed when gradle is not quiet.
fn gradle(text: &str) -> Option<Seen> {
    let task = text.trim().strip_prefix("> Task ")?;
    Some(Seen {
        count: None,
        detail: Some(task.trim_start_matches(':').to_owned()),
        downloaded: None,
    })
}

/// Split a stream into lines and `\r`-ended frames, across chunk boundaries. `\r\n` ends a line.
#[derive(Default)]
pub(crate) struct Splitter {
    current: Vec<u8>,
    after_cr: bool,
}

impl Splitter {
    /// Feed `chunk`; `emit(text, frame)` gets each finished segment, without its terminator.
    pub(crate) fn feed(&mut self, chunk: &[u8], emit: &mut impl FnMut(&[u8], bool)) {
        for &b in chunk {
            if self.after_cr {
                self.after_cr = false;
                if b == b'\n' {
                    emit(&self.current, false);
                    self.current.clear();
                    continue;
                }
                emit(&self.current, true);
                self.current.clear();
            }
            match b {
                b'\r' => self.after_cr = true,
                b'\n' => {
                    emit(&self.current, false);
                    self.current.clear();
                }
                _ => self.current.push(b),
            }
        }
    }

    /// The unterminated rest at the end of the stream, if any.
    pub(crate) fn finish(&mut self, emit: &mut impl FnMut(&[u8], bool)) {
        if self.after_cr {
            emit(&self.current, true);
        } else if !self.current.is_empty() {
            emit(&self.current, false);
        }
        self.current.clear();
        self.after_cr = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cargo_frame_gives_count_and_crates() {
        let seen =
            cargo("    Building [=====>      ] 312/540: objc2-app-kit, day-core   ").unwrap();
        assert_eq!(seen.count, Some(("Building".into(), 312, 540)));
        assert_eq!(seen.detail.as_deref(), Some("objc2-app-kit · day-core"));
    }

    #[test]
    fn cargo_status_lines_become_detail_and_diagnostics_do_not() {
        let seen = cargo("    Updating git repository `https://github.com/daybrite/day`").unwrap();
        assert_eq!(
            seen.detail.as_deref(),
            Some("Updating git repository https://github.com/daybrite/day")
        );
        assert_eq!(cargo("warning: unused import"), None);
        assert_eq!(
            cargo("    Finished `dev` profile [unoptimized + debuginfo] target(s) in 2m 39s"),
            None
        );
        let done =
            cargo("  Downloaded 497 crates (90.9MiB) in 9.44s (largest was windows at 9.0MiB)")
                .unwrap();
        assert_eq!(done.downloaded.as_deref(), Some("497 crates (90.9MiB)"));
        assert_eq!(
            cargo("  Downloaded vcpkg v0.2.15").unwrap().downloaded,
            None
        );
        let fetch = cargo("       Fetch [=====>   ] 22 complete; 26 pending").unwrap();
        assert_eq!(
            fetch.detail.as_deref(),
            Some("fetching the crate index · 22 done, 26 pending")
        );
        assert_eq!(cargo("   Compiling serde v1.0.0"), None);
    }

    #[test]
    fn git_progress_gives_count() {
        let seen = git("Receiving objects:  45% (3189/7086), 1.20 MiB | 2.40 MiB/s").unwrap();
        assert_eq!(seen.count, Some(("receiving objects".into(), 3189, 7086)));
        assert_eq!(git("Cloning into 'x'..."), None);
    }

    #[test]
    fn xcodebuild_actions_name_the_target() {
        let ld = "Ld /b/Showcase.app/Contents/MacOS/Showcase normal (in target 'Runner' from \
                  project 'Runner')";
        assert_eq!(
            xcodebuild(ld).unwrap().detail.as_deref(),
            Some("linking · Runner")
        );
        let phase = "PhaseScriptExecution Build\\ Rust /b/Script-1.sh (in target 'Runner' from \
                     project 'Runner')";
        assert_eq!(
            xcodebuild(phase).unwrap().detail.as_deref(),
            Some("running Build Rust · Runner")
        );
        assert_eq!(xcodebuild("export PATH=/usr/bin"), None);
    }

    #[test]
    fn splitter_separates_frames_from_lines_across_chunks() {
        let mut got = Vec::new();
        let mut s = Splitter::default();
        let mut emit = |t: &[u8], f: bool| got.push((String::from_utf8_lossy(t).into_owned(), f));
        s.feed(b"a line\nfra", &mut emit);
        s.feed(b"me\r", &mut emit);
        s.feed(b"\nwin\r\nnext\rtail", &mut emit);
        s.finish(&mut emit);
        assert_eq!(
            got,
            [
                ("a line".into(), false),
                ("frame".into(), false),
                ("win".into(), false),
                ("next".into(), true),
                ("tail".into(), false),
            ]
        );
    }

    #[test]
    fn estimate_waits_then_extrapolates_the_rate() {
        let start = Instant::now();
        let mut c = Count {
            tool: Tool::Git,
            phase: "receiving objects".into(),
            done: 0,
            total: 100,
            since: start,
            from: 0,
            estimate: None,
            shown: 0,
        };
        c.done = 50;
        assert_eq!(c.left(start + Duration::from_secs(4)), None);
        assert_eq!(
            c.left(start + Duration::from_secs(60)),
            Some(Duration::from_secs(60))
        );
        assert_eq!(remaining(Duration::from_secs(60)), "about 1 min left");
        assert_eq!(remaining(Duration::from_secs(41)), "about 40 s left");
        assert_eq!(remaining(Duration::from_secs(3)), "about 10 s left");
        let drawn: String = bar(575, 10).into_iter().map(|(t, _)| t).collect();
        assert_eq!(drawn, "━━━━━╸────");
        let full: String = bar(1000, 4).into_iter().map(|(t, _)| t).collect();
        assert_eq!(full, "━━━━");
        assert_eq!(clock(Duration::from_secs(3723)), "1:02:03");
    }

    #[test]
    fn cargo_estimate_follows_the_measured_curve() {
        // 402 of 452 units at 40 s was 43% of the 93 s the build took.
        let start = Instant::now();
        let mut c = Count {
            tool: Tool::Cargo,
            phase: "Building".into(),
            done: 402,
            total: 452,
            since: start,
            from: 0,
            estimate: None,
            shown: 0,
        };
        let left = c.left(start + Duration::from_secs(40)).unwrap().as_secs();
        // Windows builds have the longer tail, so the same count leaves more time there.
        let expected = if cfg!(windows) { 65..=85 } else { 45..=60 };
        assert!(expected.contains(&left), "{left}");
        // The count standing still, the estimate counts down rather than growing, then stops.
        let later = c.left(start + Duration::from_secs(50)).unwrap().as_secs();
        assert_eq!(later, left - 10);
        assert_eq!(c.left(start + Duration::from_secs(200)), None);
        // The bar shows the share of time, not of units, and never goes back.
        let at = start + Duration::from_secs(40);
        let share = c.share(at, Some(Duration::from_secs(53)));
        assert_eq!(share, 430);
        assert!(c.share(at, None) >= 430);
        c.done = 452;
        assert_eq!(c.share(at, None), 1000);
        assert!((cargo_time(1.0) - 1.0).abs() < f64::EPSILON);
        assert!(cargo_time(0.0).abs() < f64::EPSILON);
    }

    #[test]
    fn beam_sweeps_back_and_forth_inside_the_track() {
        let lit = |ms: u64| -> Vec<usize> {
            beam(Duration::from_millis(ms), 20)
                .iter()
                .enumerate()
                .filter(|(_, (t, _))| t == "━")
                .map(|(i, _)| i)
                .collect()
        };
        assert_eq!(lit(0), [0, 1, 2, 3]);
        // 16 cells of travel at one cell a tick: at the far end, then on its way back.
        assert_eq!(lit(16 * 60), [16, 17, 18, 19]);
        assert_eq!(lit(20 * 60), [12, 13, 14, 15]);
    }

    #[test]
    fn sunrise_runs_indigo_to_gold() {
        // The cube approximation when the terminal lacks 24-bit color, else the colors exactly.
        let ends = [sunrise(0), sunrise(1000)];
        assert!(matches!(ends[0], Color::Rgb(_) | Color::Ansi256(_)));
        assert_ne!(ends[0], ends[1]);
    }

    #[test]
    fn ansi_is_stripped() {
        assert_eq!(
            strip_ansi("\x1b[1m\x1b[32m   Compiling\x1b[0m x"),
            "   Compiling x"
        );
    }
}
