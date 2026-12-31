// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

//! day-mock: the headless toolkit (DESIGN.md §3.2, §21.2 M0–M1).
//!
//! Records every toolkit call into a compact op log (golden-diffable), performs deterministic
//! measurement (8pt/char × 16pt line labels, fixed control sizes), and lets tests inject
//! native events through the real sink. The op log is the contract for the fine-grained
//! guarantees: "exactly one op per state change" and "bounded measure calls" are assertions
//! over this log.

use std::any::Any;
use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt::Write as _;
use std::rc::Rc;

use day_spec::props::*;
use day_spec::*;

mod clock;

// --- the opt-in native behavior: list and tree viewports, cover reports ----------------------
//
// A native list binds the rows it shows into cells by itself: on attach, after a reload, and
// around a row it is asked to scroll to. Unit tests drive that by hand through
// `MockProbe::list_bind`; the conformance harness has no test in the loop to do it, so it turns
// this on (`MockProbe::set_list_viewport`) and the mock binds a window of rows itself.
//
// The binding cannot happen where the list learns of a change: that is inside a Toolkit duty,
// with Day's tree borrowed, and day-core skips a bind it cannot reach the tree for. So a change
// marks the viewport dirty, and the next `post_delayed` (a `sleep`, which the runner's retry
// loop reaches with the tree free) binds it.

/// An event a native toolkit raises by itself, with the sink to raise it through.
type NativeEvent = (Rc<dyn Fn(NodeId, Event)>, NodeId, Event);
/// A viewport's rows in display order, given the disclosed rows.
type VisibleRows = Rc<dyn Fn(&std::collections::HashSet<u64>) -> Vec<u64>>;

thread_local! {
    /// Rows a list shows at once; 0 = off (the default: unit tests bind by hand).
    static VIEWPORT_ROWS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static VIEWPORTS: RefCell<HashMap<u64, Viewport>> = RefCell::new(HashMap::new());
    /// Each bound viewport cell's row height, as the source reported it after the bind and
    /// `ListPatch::RowSizeInvalidated` corrected it since: the cells stack by these heights,
    /// which is where `read_native` finds a row's content in the window.
    static CELL_HEIGHTS: RefCell<HashMap<u64, f64>> = RefCell::new(HashMap::new());
    /// Events a native toolkit would raise by itself (a cover's size and its dismissal), held
    /// like the viewport binds until the tree is free, with the sink to raise them through.
    static NATIVE_EVENTS: RefCell<Vec<NativeEvent>> = RefCell::new(Vec::new());
    /// The primary window's size, which a presented cover fills.
    static MOCK_WINDOW: std::cell::Cell<Size> = const { std::cell::Cell::new(Size::new(0.0, 0.0)) };
    /// Elapsed seconds for frame timestamps and animation sampling. Default sleeps advance
    /// it immediately. In manual mode the probe advances it to each deadline.
    static MOCK_CLOCK: std::cell::Cell<f64> = const { std::cell::Cell::new(0.0) };
    /// Frame requests waiting for the clock to move in native-behavior or manual mode.
    static FRAMES: RefCell<Vec<(u64, FrameCallback)>> = const { RefCell::new(Vec::new()) };
    static NEXT_FRAME: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// What the mock's animator gets wrong on purpose (`MockProbe::set_animation_flaw`).
    static ANIM_FLAW: std::cell::Cell<Option<AnimFlaw>> = const { std::cell::Cell::new(None) };
}

// --- the mock's animator ------------------------------------------------------------------------
//
// A native toolkit plays an `AnimSpec` on its own animator. The mock's animator is the contract
// itself: it records each animated change with the time it was made, and `read_displayed`
// samples `AnimSpec::sample` at the mock's clock. That makes it the reference the conformance
// cases are written against, and `AnimFlaw` turns it into each of the faulty animators those
// cases exist to catch.

/// A property the mock animates.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AnimProperty {
    /// `set_frame`.
    Frame,
    /// `set_opacity`.
    Opacity,
    /// `set_transform`.
    Transform,
    /// `ContainerPatch::Background`.
    Background,
    /// Any other `update` patch.
    Other,
}

/// One animated change a widget was asked for, in the order asked (probe-visible).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AnimRequest {
    /// What was changed.
    pub property: AnimProperty,
    /// The intent it came with.
    pub spec: AnimSpec,
    /// The mock's clock when it was asked, in seconds.
    pub at: f64,
}

/// A way a toolkit's animator can fall short of the `AnimSpec` contract, for proving that the
/// conformance cases notice ([`MockProbe::set_animation_flaw`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AnimFlaw {
    /// Starts at once, whatever `delay_ms` says.
    IgnoresDelay,
    /// Plays one cycle, whatever `repeat` says.
    IgnoresRepeat,
    /// Restarts every cycle from the start, whatever `autoreverse` says.
    IgnoresAutoreverse,
    /// Plays a spring as an ease-in-out over the spring's response.
    FlattensSprings,
    /// Applies a background color at once instead of animating it.
    SnapsBackground,
    /// Applies every animated change at once.
    Instant,
}

/// An animated change in flight: from where, to where, how, since when.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MockFlight<T> {
    /// The value shown when the change was made.
    pub from: T,
    /// The value asked for.
    pub to: T,
    /// The intent.
    pub spec: AnimSpec,
    /// The mock's clock when the change was made, in seconds.
    pub start: f64,
}

impl<T: Copy> MockFlight<T> {
    /// The value shown at the mock's clock, mixing the two ends with `mix`.
    fn shown(&self, mix: impl Fn(T, T, f64) -> T) -> T {
        let mut spec = self.spec;
        match ANIM_FLAW.with(std::cell::Cell::get) {
            Some(AnimFlaw::IgnoresDelay) => spec.delay_ms = 0,
            Some(AnimFlaw::IgnoresRepeat) => spec.repeat = 0,
            Some(AnimFlaw::IgnoresAutoreverse) => spec.autoreverse = false,
            Some(AnimFlaw::FlattensSprings) => {
                if let Curve::Spring { response, .. } = spec.curve {
                    spec.curve = Curve::EaseInOut;
                    spec.duration_ms = (response * 1000.0) as u32;
                }
            }
            Some(AnimFlaw::Instant) => return self.to,
            Some(AnimFlaw::SnapsBackground) | None => {}
        }
        let sample = spec.sample(mock_now() - self.start);
        if sample.done {
            self.to
        } else {
            mix(self.from, self.to, sample.progress)
        }
    }
}

/// The animated changes a widget has in flight, one per property (probe-visible).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MockFlights {
    pub frame: Option<MockFlight<Rect>>,
    pub opacity: Option<MockFlight<f64>>,
    pub transform: Option<MockFlight<Transform>>,
    pub background: Option<MockFlight<Color>>,
}

fn mix(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

fn mix_rect(a: Rect, b: Rect, t: f64) -> Rect {
    Rect::new(
        mix(a.origin.x, b.origin.x, t),
        mix(a.origin.y, b.origin.y, t),
        mix(a.size.width, b.size.width, t),
        mix(a.size.height, b.size.height, t),
    )
}

fn mix_transform(a: Transform, b: Transform, t: f64) -> Transform {
    Transform {
        tx: mix(a.tx, b.tx, t),
        ty: mix(a.ty, b.ty, t),
        sx: mix(a.sx, b.sx, t),
        sy: mix(a.sy, b.sy, t),
        rotation: Angle::deg(mix(a.rotation.degrees(), b.rotation.degrees(), t)),
        ..b
    }
}

/// Channel by channel in sRGB, as most native animators blend, kept inside the two ends.
fn mix_color(a: Color, b: Color, t: f64) -> Color {
    let t = t.clamp(0.0, 1.0);
    Color::rgba(
        mix(a.r, b.r, t),
        mix(a.g, b.g, t),
        mix(a.b, b.b, t),
        mix(a.a, b.a, t),
    )
}

/// The solid color a fill shows in `palette`'s appearance; `None` for no fill or a gradient.
fn solid_fill(fill: Option<&Paint>, palette: &Palette) -> Option<Color> {
    match fill {
        Some(Paint::Solid(ink)) => Some(ink.resolve(palette)),
        _ => None,
    }
}

/// Record a container's whole surface style, at realize or from `ContainerPatch::Surface`.
fn apply_surface(w: &mut MockWidget, p: &ContainerProps) {
    w.fill.clone_from(&p.fill);
    w.background = solid_fill(p.fill.as_ref(), &Palette::current());
    w.corner_radius = p.corner_radius;
    w.corners = p.corners;
    w.border = p.border;
    w.shadow = p.shadow;
    w.clips = p.clips;
}

/// The mock's clock, in seconds.
fn mock_now() -> f64 {
    MOCK_CLOCK.with(std::cell::Cell::get)
}

impl MockWidget {
    /// The opacity shown at the mock's clock.
    #[must_use]
    pub fn shown_opacity(&self) -> f64 {
        self.flights
            .opacity
            .map_or(self.opacity.unwrap_or(1.0), |f| f.shown(mix))
    }

    /// The frame shown at the mock's clock, in the parent's space.
    #[must_use]
    pub fn shown_frame(&self) -> Rect {
        self.flights.frame.map_or(self.frame, |f| f.shown(mix_rect))
    }

    /// The transform shown at the mock's clock.
    #[must_use]
    pub fn shown_transform(&self) -> Transform {
        self.flights
            .transform
            .map_or(self.transform.unwrap_or_default(), |f| {
                f.shown(mix_transform)
            })
    }

    /// The background color shown at the mock's clock.
    #[must_use]
    pub fn shown_background(&self) -> Option<Color> {
        match self.flights.background {
            Some(f) if ANIM_FLAW.with(std::cell::Cell::get) != Some(AnimFlaw::SnapsBackground) => {
                Some(f.shown(mix_color))
            }
            _ => self.background,
        }
    }

    /// Records an animated change and answers the flight to keep for it; a change with no
    /// animation cancels the property's flight (rule 7 of the `AnimSpec` contract).
    fn fly<T: Copy>(
        &mut self,
        property: AnimProperty,
        shown: T,
        to: T,
        anim: Option<&AnimSpec>,
    ) -> Option<MockFlight<T>> {
        let spec = *anim?;
        let at = mock_now();
        self.last_anim = Some(spec);
        self.animations.push(AnimRequest { property, spec, at });
        Some(MockFlight {
            from: shown,
            to,
            spec,
            start: at,
        })
    }
}

/// Serve `ms` of sleep on the mock's clock: frames requested meanwhile are delivered a
/// sixtieth of a second apart, each stamped with the clock, until the time is used up or
/// nothing wants a frame. Off unless the native-behavior mode is on.
fn frames_flush(ms: u32) {
    let end = mock_now() + f64::from(ms) / 1000.0;
    if VIEWPORT_ROWS.with(std::cell::Cell::get) > 0 {
        loop {
            let now = mock_now();
            if now >= end {
                break;
            }
            let due = FRAMES.with(|f| std::mem::take(&mut *f.borrow_mut()));
            if due.is_empty() {
                break;
            }
            let stamp = (now + 1.0 / 60.0).min(end);
            MOCK_CLOCK.with(|c| c.set(stamp));
            for (_, cb) in due {
                cb(FrameStamp::new(stamp));
            }
        }
    }
    MOCK_CLOCK.with(|c| c.set(end));
}

struct Viewport {
    /// The rows in display order, given the tree's disclosed rows: a list's indices, a tree's
    /// tokens.
    visible: VisibleRows,
    bind_row: Rc<dyn Fn(u64, RawHandle)>,
    recycle: Rc<dyn Fn(RawHandle)>,
    /// The bound row's height (`ListSource::cell_height`); a tree's rows report none.
    cell_height: Option<Rc<dyn Fn(RawHandle) -> f64>>,
    /// A list's viewport report (`ListSource::viewport`), made after every bind.
    report: Option<Rc<dyn Fn(ListViewport)>>,
    /// A tree's disclosed rows, as `TreePatch::Expand` set them.
    expanded: std::collections::HashSet<u64>,
    /// The first row shown.
    start: usize,
    /// Scroll to the end on the next bind.
    to_end: bool,
    /// Cells bound by the last bind.
    bound: usize,
    dirty: bool,
}

/// The physical cell `slot` of list `host`: stable per list and slot, clear of widget handles.
fn viewport_cell(host: u64, slot: usize) -> RawHandle {
    ((1u64 << 40) + host * 4096 + slot as u64) as RawHandle
}

/// The list and slot a viewport cell belongs to: [`viewport_cell`] inverted.
fn viewport_slot(cell: u64) -> Option<(u64, usize)> {
    let offset = cell.checked_sub(1u64 << 40)?;
    Some((offset / 4096, (offset % 4096) as usize))
}

/// How far down its list viewport cell `cell` sits: the heights of the cells above it.
fn viewport_cell_top(cell: u64) -> f64 {
    let Some((host, slot)) = viewport_slot(cell) else {
        return 0.0;
    };
    CELL_HEIGHTS.with(|h| {
        let h = h.borrow();
        (0..slot)
            .map(|s| {
                h.get(&(viewport_cell(host, s) as u64))
                    .copied()
                    .unwrap_or(0.0)
            })
            .sum()
    })
}

/// Whether widget `id` is, or sits under, a widget `set_subtree_enabled(false)` named.
fn under_disabled_root(s: &MockState, id: u64) -> bool {
    let mut stack: Vec<u64> = s.disabled_roots.iter().copied().collect();
    while let Some(cur) = stack.pop() {
        if cur == id {
            return true;
        }
        if let Some(w) = s.widgets.get(&cur) {
            stack.extend(w.children.iter().copied());
        }
    }
    false
}

/// Widget `id`'s frame in the window, as `NativeSnapshot::frame` is defined: its own frame
/// moved by each ancestor's origin, and a list row's content by where its cell sits in the list.
fn window_frame(s: &MockState, id: u64) -> Rect {
    let Some(w) = s.widgets.get(&id) else {
        return Rect::default();
    };
    let mut frame = w.frame;
    let mut current = id;
    // Bounded: a malformed test tree must not hang the probe.
    for _ in 0..4096 {
        let next = match s.widgets.get(&current) {
            Some(w) if w.kind == kinds::LIST_CELL => viewport_slot(current).map(|(host, _)| {
                frame.origin.y += viewport_cell_top(current);
                host
            }),
            _ => s
                .widgets
                .iter()
                .find(|(_, p)| p.children.contains(&current))
                .map(|(k, _)| *k),
        };
        let Some(parent) = next else {
            break;
        };
        if let Some(p) = s.widgets.get(&parent) {
            frame.origin.x += p.frame.origin.x;
            frame.origin.y += p.frame.origin.y;
        }
        current = parent;
    }
    frame
}

fn viewport_touch(host: u64, f: impl FnOnce(&mut Viewport)) {
    VIEWPORTS.with(|v| {
        if let Some(port) = v.borrow_mut().get_mut(&host) {
            f(port);
            port.dirty = true;
        }
    });
}

/// Bind every dirty viewport's rows, outside any borrow of the registry.
fn viewport_flush() {
    let rows = VIEWPORT_ROWS.with(std::cell::Cell::get);
    if rows == 0 {
        return;
    }
    let events = NATIVE_EVENTS.with(|q| std::mem::take(&mut *q.borrow_mut()));
    for (sink, node, event) in events {
        sink(node, event);
    }
    let dirty: Vec<u64> = VIEWPORTS.with(|v| {
        v.borrow()
            .iter()
            .filter(|(_, p)| p.dirty)
            .map(|(h, _)| *h)
            .collect()
    });
    for host in dirty {
        let Some((visible, bind_row, recycle, cell_height, report, expanded, start, to_end, bound)) =
            VIEWPORTS.with(|v| {
                let mut v = v.borrow_mut();
                let p = v.get_mut(&host)?;
                p.dirty = false;
                Some((
                    p.visible.clone(),
                    p.bind_row.clone(),
                    p.recycle.clone(),
                    p.cell_height.clone(),
                    p.report.clone(),
                    p.expanded.clone(),
                    p.start,
                    p.to_end,
                    p.bound,
                ))
            })
        else {
            continue;
        };
        let rows_now = visible(&expanded);
        let total = rows_now.len();
        let start = if to_end {
            total.saturating_sub(rows)
        } else {
            start.min(total.saturating_sub(rows))
        };
        let count = rows.min(total - start.min(total));
        let mut shown = 0.0;
        for slot in 0..count {
            let cell = viewport_cell(host, slot);
            bind_row(rows_now[start + slot], cell);
            // A native list sizes the row once it is bound, from the height Day laid it at.
            if let Some(height) = &cell_height {
                let laid = height(cell);
                shown += laid;
                CELL_HEIGHTS.with(|h| h.borrow_mut().insert(cell as u64, laid));
            }
        }
        // What a native list says once it has laid the rows out: the window it shows, and how
        // much content lies past it, estimated from the rows it has measured (a row that has
        // no height yet counts as one point, so "more rows below" never reads as the end).
        if let Some(report) = &report
            && count > 0
        {
            let each = (shown / count as f64).max(1.0);
            report(ListViewport {
                first: start,
                last: start + count - 1,
                end_distance: (total - start - count) as f64 * each,
            });
        }
        // Cells past a shrunk source go back to the pool, as a native list's would.
        for slot in count..bound {
            recycle(viewport_cell(host, slot));
        }
        VIEWPORTS.with(|v| {
            if let Some(p) = v.borrow_mut().get_mut(&host) {
                p.start = start;
                p.to_end = false;
                p.bound = count;
            }
        });
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct MockHandle(pub u64);

#[derive(Default, Debug, Clone)]
pub struct MockWidget {
    pub kind: &'static str,
    pub node: u64,
    pub text: String,
    pub placeholder: String,
    /// A text field's alignment (`TextFieldProps::align`), probe-visible for tests.
    pub field_align: day_spec::props::TextAlign,
    /// Whether the text field requested a borderless editor.
    pub field_plain: bool,
    /// Field decorations and border preference from the builder.
    pub field_outlined: bool,
    pub field_icons: (Option<day_spec::Icon>, Option<day_spec::Icon>),
    /// Template icon and tint requested by the button.
    pub button_icon: Option<day_spec::Icon>,
    pub button_tint: Option<day_spec::Ink>,
    pub checkable: bool,
    /// The current decoration of an adopted item cell.
    pub row_navigates: bool,
    pub row_background: Option<day_spec::Ink>,
    pub separator_target: Option<MockHandle>,
    /// Native rules between the currently visible grouped rows.
    pub section_separators: Vec<f64>,
    /// Physical separator positions and widths within the card.
    pub section_rules: Vec<day_spec::Rect>,
    /// A toggle's style (`ToggleProps::style`), probe-visible for tests.
    pub toggle_style: day_spec::props::ToggleStyle,
    /// A text field's last requested selection (`TextFieldPatch::Select`), in characters,
    /// probe-visible for tests. The mock has no focus to gate it on, so it keeps every request.
    pub selection: Option<day_spec::props::TextSelection>,
    pub value: f64,
    pub flag: bool,
    /// A cover presented as a half sheet (`CoverProps::half`): its present reports half the
    /// window's height, as the native sheet would.
    pub half: bool,
    pub enabled: bool,
    /// This native button is the transparent control over custom artwork.
    pub custom_content: bool,
    /// A button's selected state (`ButtonProps::selected`), probe-visible for tests.
    pub selected: bool,
    /// `text_area` attributes (probe-visible for tests): editable/read-only, selectable, spell-check.
    pub editable: bool,
    pub selectable: bool,
    pub spellcheck: bool,
    /// The last text entry traits applied to this widget (docs/textfield.md), probe-visible
    /// for tests; `None` until a field asks for anything but the defaults.
    pub input_traits: Option<day_spec::InputTraits>,
    /// The last `.cursor()` applied to this widget (probe-visible for tests), `None` until set.
    pub cursor: Option<day_spec::Cursor>,
    /// The last `.hit_slop()` applied to this widget (`set_hit_slop`), probe-visible.
    pub hit_slop: day_spec::Insets,
    /// The axis this widget's drag follows (`set_drag_axis`), probe-visible.
    pub drag_axis: Option<day_spec::DragAxis>,
    /// Whether `set_focusable` opted this widget into the focus order, probe-visible.
    pub focusable: bool,
    pub children: Vec<u64>,
    pub frame: Rect,
    pub a11y: A11yProps,
    pub scroll_content: Size,
    /// The scroll offset after the last `scroll_to` (docs/scroll.md), computed with the same
    /// minimal-reveal clamp every real backend applies (probe-visible for tests).
    pub scroll_offset: Point,
    /// A scroll view's realize props (docs/scroll.md), probe-visible for tests; `None` on
    /// every other widget.
    pub scroll: Option<ScrollProps>,
    /// A scroll view's zoom scale after the last `ScrollPatch::Zoom` or
    /// [`MockProbe::scroll_zoom_by_user`]; `0.0` until either (read it as `1.0`).
    pub zoom: f64,
    pub ops: Vec<DrawOp>,
    /// The solid fill a surface shows, resolved against the appearance shown: what a
    /// `background`/`surface` decorator's [`Self::fill`] is right now (probe-visible). The mock
    /// re-resolves it on `set_appearance`, as a toolkit with dynamic colors would.
    pub background: Option<Color>,
    /// A surface's fill as Day sent it, inks unresolved (`ContainerProps::fill`).
    pub fill: Option<Paint>,
    /// A surface's border and shadow as Day sent them (`ContainerProps::{border, shadow}`).
    pub border: Option<Border>,
    pub shadow: Option<Shadow>,
    /// Which corners the radius rounds (`ContainerProps::corners`).
    pub corners: Corners,
    /// A label's color as Day sent it (`LabelProps::color`, `LabelPatch::Color`).
    pub text_color: Option<Ink>,
    pub corner_radius: f64,
    pub clips: bool,
    /// Semantic theme-adaptive surface (a form section card), probe-visible for tests.
    pub surface_role: Option<day_spec::SurfaceRole>,
    /// A label's resolved font spec (probe-visible so tests can assert e.g. `Font::Custom` flow).
    pub font: Option<day_spec::FontSpec>,
    /// A label's styled spans (docs/text-runs.md). Probe-visible so a test can assert that the
    /// second word is bold, which no screenshot comparison can state and no `assert_text` can
    /// see, since the plain text is identical either way.
    pub runs: Vec<day_spec::TextRun>,
    /// A label's paragraph attributes (`LabelProps::paragraph`, `LabelPatch::Paragraph`):
    /// the line limit, truncation mode, letter spacing and line height. The mock's label
    /// measurement honors all but the truncation mode, which changes no size.
    pub paragraph: day_spec::props::LabelParagraph,
    /// A label asked to report its selection (`LabelProps::reports_selection`).
    pub reports_selection: bool,
    /// The last reading direction given through `set_layout_direction`; `None` until told.
    pub direction: Option<day_spec::LayoutDirection>,
    /// Last focus state driven through the `focus` duty (docs/focus.md), probe-visible.
    pub focused: bool,
    /// Last opacity applied via `set_opacity` (§8.4); `None` until touched (probe-visible).
    pub opacity: Option<f64>,
    /// Last transform applied via `set_transform` (§8.4), probe-visible.
    pub transform: Option<day_spec::Transform>,
    /// The most recent animation intent seen on any duty for this widget (`update`/`set_frame`/
    /// `set_opacity`/`set_transform`). Lets tests assert `with_animation` threaded the intent.
    pub last_anim: Option<AnimSpec>,
    /// Every animated change the widget was asked for, in order: the property, the intent and
    /// when (probe-visible, so a test can assert what a `with_animation` requested).
    pub animations: Vec<AnimRequest>,
    /// The animated changes in flight, which [`Toolkit::read_displayed`] samples at the mock's
    /// clock.
    pub flights: MockFlights,
    /// A nav host's current presentation (docs/size-classes.md), probe-visible so a test can
    /// assert which of the four a morph landed on. `flag` carries only split-ness, which cannot
    /// tell `Tabs` from `Rail` from `Stack`; both are kept because the older tests read `flag`.
    pub presentation: Option<day_spec::props::NavPresentation>,
    /// Whether the native container may switch presentations as its window resizes.
    pub nav_adaptive: bool,
    /// The resident detail page index a `NavPatch::Select` last chose (docs/navigation.md).
    /// `None` until the host is asked to select one, which only happens in a presentation whose
    /// rows are chrome; a stacked host pushes and pops instead.
    pub selected_page: Option<usize>,
    /// Pages a nav host holds above its root (`NavPatch::Pushed` less `Popped`), what the
    /// mock's [`Toolkit::native_back`] pops first.
    pub nav_depth: usize,
    /// Root presentation request, independent of the current stack depth.
    pub nav_title_mode: day_spec::props::NavTitleMode,
    /// Requested presentation of this navigation page.
    pub page_style: day_spec::props::PageStyle,
    /// A nav host's back guard (`NavPatch::GuardTop`): the native back asks Day instead of
    /// popping.
    pub nav_guarded: bool,
}

/// A secondary window opened through the `open_window` duty (docs/windows.md),
/// probe-visible for the `open_window` tests.
#[derive(Clone, Debug)]
pub struct MockWindow {
    /// The content-container widget handle.
    pub handle: u64,
    /// The window root's spec-boundary id (events emit to it).
    pub node: NodeId,
    pub title: String,
    pub size: Size,
    /// `"normal"` | `"preferences"`.
    pub kind: String,
    /// The tabbing the window was opened with (docs/windows.md).
    pub tabbing: day_spec::WindowTabbing,
    pub open: bool,
    pub focused: bool,
    /// The content size the window was fitted to (`WindowOptions::size_to_fit`), or `None` if it
    /// kept the size it was opened at. Probe-visible so a test can assert that a preferences
    /// panel shrank to its rows rather than keeping the caller's ceiling.
    pub fit_size: Option<Size>,
}

#[derive(Default)]
pub struct MockState {
    /// Optional synthetic palette for appearance-reactivity tests, one color per role in
    /// [`SystemColor::ALL`] order.
    pub system_colors: Option<[day_spec::Color; SystemColor::COUNT]>,
    /// The appearance forced through `set_appearance`; `None` follows `DAY_THEME`.
    pub dark: Option<bool>,
    /// Simulate native navigation that has not settled yet in engine tests.
    pub ui_busy: bool,
    touch_tooltips: bool,
    next: u64,
    pub widgets: HashMap<u64, MockWidget>,
    pub log: Vec<String>,
    /// Held as an `Rc` rather than the `Box` day-spec hands over, so it can be CALLED without
    /// being taken out.
    ///
    /// Taking it out is what a `Box<dyn Fn>` forces, and it is a trap: the whole dispatch of one
    /// event (pump, handler, action, any completion a Toolkit duty raises along the way)
    /// happens inside that window, so a second event raised during the first found no sink and
    /// vanished. An image decode completing inside a button's action is exactly that shape
    /// (docs/images.md).
    pub sink: Option<Rc<dyn Fn(NodeId, Event)>>,
    /// Decoded images by id (docs/images.md): what `image_info` answers and `release_image`
    /// forgets, so a test can assert both that a decode landed and that dropping the handle
    /// released it.
    pub bitmaps: HashMap<u64, day_spec::BitmapInfo>,
    /// (kind, proposal) measure-call counter for the M1 bounded-measure tests.
    pub measure_calls: usize,
    /// What `origin_in_window` answers, by handle: where a test places a view in its window
    /// (docs/size-classes.md "Folds"). A view not listed answers `None`, as a backend that does
    /// not say.
    pub origins: HashMap<u64, day_spec::Point>,
    /// What `scroll_bar_inset` answers (docs/scroll.md): 0, overlay bars, unless a test plays a
    /// backend whose classic bar takes room from the viewport.
    pub scroll_bar_inset: f64,
    /// What `Cap::ScrollPhases` answers; `None` is `Native`
    /// ([`MockProbe::set_scroll_phases`]).
    pub scroll_phases: Option<Support>,
    /// What `Cap::ScrollKeyboardDismiss` answers; `None` is `Unsupported`
    /// ([`MockProbe::set_scroll_keyboard_dismiss`]).
    pub scroll_keyboard_dismiss: Option<Support>,
    /// Recycling-list row-pull sources, keyed by list host handle (docs/list.md). A test drives
    /// the "viewport" through [`MockProbe::list_bind`], simulating what a native list would do.
    pub list_sources: HashMap<u64, ListSource>,
    /// Hierarchical-tree row-pull sources, keyed by tree host handle (docs/tree.md). A test
    /// drives the "native tree" through the `MockProbe::tree_*` probes.
    pub tree_sources: HashMap<u64, day_spec::TreeSource>,
    /// Exercise the shared composed tree/section implementation instead of native pulls.
    pub emulated_trees: bool,
    /// The app menu as last applied (docs/menus.md): item titles, probe-visible.
    pub app_menu: Vec<String>,
    /// The Dock menu as last applied (docs/menus.md "Dock menu"): item titles.
    pub dock_menu: Vec<String>,
    /// The widgets marked as window drag regions (docs/window-chrome.md), by handle.
    pub drag_regions: std::collections::HashSet<u64>,
    /// The widget that last took focus through the `focus` duty, and the node it reports
    /// against: where the loss goes when another widget takes it.
    pub focus_holder: Option<(u64, NodeId)>,
    /// The widgets `set_subtree_enabled(false)` named: everything under one reads disabled.
    pub disabled_roots: std::collections::HashSet<u64>,
    /// The status items as last applied (docs/status-item.md).
    pub status_items: Vec<day_spec::StatusItemSpec>,
    /// The Dock or taskbar progress as last applied.
    pub app_progress: day_spec::AppProgress,
    /// Whether the Dock icon is shown (`None` until the app asks).
    pub dock_visible: Option<bool>,
    /// Whether day-core asked the platform to keep running with no window.
    pub keep_running: bool,
    /// The run-time launcher shortcuts as last applied.
    pub launcher_shortcuts: Vec<day_spec::LauncherShortcut>,
    /// Every `apply_window` change, oldest first, keyed by content-container handle
    /// (docs/windows.md "Window properties").
    pub window_changes: Vec<(u64, day_spec::WindowChange)>,
    /// Each window's display state as the mock platform holds it, keyed by handle.
    pub window_states: HashMap<u64, day_spec::WindowState>,
    /// Hold `WindowChange::State` requests instead of completing them, so a test can model a
    /// platform that declines one (a browser refusing fullscreen outside a gesture).
    pub decline_window_states: bool,
    /// Every window-toolbar edit, in order (docs/toolbars.md). A test reads these to hold
    /// day-core to touching only the items that changed.
    pub toolbar_edits: Vec<Vec<day_spec::ToolbarOp>>,
    /// The bar those edits and the patches produced, the way a backend keeps it.
    pub toolbar: day_spec::ToolbarMirror,
    /// `Cap::ToolbarSearch` answers `Unsupported`: a phone's bar, a row of actions with no room
    /// for a field (docs/search.md).
    pub no_toolbar_search: bool,
    /// Emulate grouped form rows with a trailing control and no inline field label.
    pub form_trailing: bool,
    /// `edit_toolbar` declines every edit, as a window with no bar to edit yet does.
    pub decline_toolbar_edits: bool,
    /// Every targeted toolbar patch, in order.
    pub toolbar_patches: Vec<day_spec::ToolbarPatch>,
    /// Context menus by widget handle (docs/menus.md): item titles per handle.
    pub context_menus: HashMap<u64, Vec<String>>,
    /// Summon-time menus, callable after releasing the probe's state borrow.
    pub context_menu_providers: HashMap<u64, day_spec::ContextMenuFn>,
    /// Menu buttons' providers by button handle (`set_button_menu`, docs/menus.md "Menu
    /// buttons"), callable after releasing the probe's state borrow, as a press would.
    pub button_menus: HashMap<u64, day_spec::ContextMenuFn>,
    /// Every share chooser presented, with the handle of the control it pointed at, if any
    /// (docs/sharing.md).
    pub shares: Vec<(day_spec::share::ShareSpec, Option<u64>)>,
    /// Whether day-core armed the system back for the app's handlers
    /// (`Toolkit::set_system_back`, docs/navigation.md "Handling the system Back").
    pub system_back: bool,
    /// Secondary windows (docs/windows.md), in open order, probe-visible.
    pub windows: Vec<MockWindow>,
    /// `open_window` answers `Unsupported` (the cover-fallback test harness).
    pub no_multi_window: bool,
    /// Delay native close confirmation until `MockProbe::close_window_natively` is called.
    pub defer_window_close: bool,
    /// Enable the OS window-tab contract for lifecycle tests.
    pub native_window_tabs: bool,
    /// Realize `kinds::LIST_ITEM` natively (`Cap::ListItem` answers `Native`), so a test sees
    /// the item's props and patches; off, the `list_item` piece composes.
    pub native_list_items: bool,
    /// Native tab groups in display order; tests can simulate an OS reorder or detach.
    pub window_tab_groups: Vec<Vec<NodeId>>,
    /// Every `announce` in order, as `(text, urgent)` (docs/accessibility.md), probe-visible.
    pub announcements: Vec<(String, bool)>,
    /// What `reduce_motion` answers (docs/accessibility.md): the user's system setting as
    /// the mock models it. A test flips it and calls `day_core::note_motion_changed`, as a
    /// backend's observer would.
    pub reduce_motion: bool,
    /// What `text_scale` answers (docs/text.md); `None` is the platform default, 1.0.
    pub text_scale: Option<f64>,
    /// Answer `Cap::TextLinks` as `Native` (`MockProbe::set_text_links`).
    pub text_links: bool,
    /// Model a toolkit whose secure field is a different native class (AppKit, WinUI):
    /// `set_input_traits` answers a secure flip with a replacement widget under a new handle
    /// (docs/textfield.md). Off by default: most toolkits flip a property.
    pub secure_class_swap: bool,
    /// `Cap::NavSplit` answers `Native`: the harness for split and re-presenting nav hosts
    /// (docs/size-classes.md). Off by default, so the mock keeps modeling a phone.
    pub nav_split: bool,
    /// `Cap::NavDrawer` answers `Native`: the harness for a menu host, which keeps a
    /// destination on screen at every width and shows its rows as a menu (docs/navigation.md
    /// "The navigation menu"). It models android-material, so `Cap::NavSplit` answers `Native`
    /// with it and `Cap::NavRepresent` answers `Emulated`. Off by default.
    pub nav_drawer: bool,
    /// `Cap::NavTabs` answers `Unsupported`: the harness for the degradation path, where an
    /// `Automatic` nav host falls back to the sidebar resolver (docs/navigation.md). Inverted
    /// like `no_multi_window` because the capability is on by default: a phone has a tab bar,
    /// so a mock that models a phone must have one too, or the default resolution is a fiction.
    pub no_nav_tabs: bool,
    /// Preserve native navigation while content lists remain draggable, as on UIKit.
    pub no_nav_reorder: bool,
    /// `Cap::NavReorder` answers `Native`: the sidebar drags its own rows, as on AppKit, so a
    /// reordering nav keeps its `day.nav_menu` and marks the movable rows. Off, the mock
    /// answers `Emulated` and the nav stands a reorderable list in.
    pub native_nav_reorder: bool,
    /// `Cap::NavTabsAdaptive` answers `Unsupported`: the harness for a desktop idiom, where a
    /// narrow window collapses to a stack instead of growing a tab bar. Also inverted: the mock
    /// models a phone by default, and a phone adapts.
    pub desktop_idiom: bool,
    /// What `Cap::NavContentList` answers (docs/navigation.md): `Unsupported` by default (the
    /// composed path); a test opts into `Native` (persistent pane) or `Emulated` (merges into
    /// the stack) with [`MockProbe::set_nav_content_list`]. Read during the build.
    pub nav_content_list: Support,
    /// `open_window` answers `Pending` (the async-completion test harness); the test
    /// finishes the open through [`MockProbe::complete_window`].
    pub pending_windows: bool,
    /// Parked `Pending` opens: (node, title, kind).
    pub pending_opens: Vec<(NodeId, String, String)>,
    /// Formatters for patch types the mock does not know; see [`MockProbe::describe_patch`].
    #[allow(clippy::type_complexity)]
    pub describers: Vec<Box<dyn Fn(&dyn Any) -> Option<String>>>,
}

impl MockState {
    fn log(&mut self, s: String) {
        self.log.push(s);
    }
}

/// The mock backend. Cloneable observer half: construct with [`MockToolkit::new`] and keep the
/// returned [`MockProbe`] to inspect state after day-core takes ownership of the toolkit.
pub struct MockToolkit {
    /// Synthetic defaults for a test mount. Set before launching the tree.
    pub metrics: &'static day_spec::ToolkitMetrics,
    pub state: Rc<RefCell<MockState>>,
}

#[derive(Clone)]
pub struct MockProbe {
    pub state: Rc<RefCell<MockState>>,
}

impl MockToolkit {
    #[must_use]
    pub fn new() -> (Self, MockProbe) {
        Self::with_clock(false)
    }

    /// Create a mock whose UI sleeps and display frames run only as [`MockProbe::advance`]
    /// moves its clock. Each mock starts at zero with an empty queue on its test thread.
    #[must_use]
    pub fn new_with_manual_clock() -> (Self, MockProbe) {
        Self::with_clock(true)
    }

    fn with_clock(manual: bool) -> (Self, MockProbe) {
        clock::reset(manual);
        // A fresh mock starts with the viewport off and no lists from an earlier one.
        VIEWPORT_ROWS.with(|r| r.set(0));
        VIEWPORTS.with(|v| v.borrow_mut().clear());
        NATIVE_EVENTS.with(|q| q.borrow_mut().clear());
        MOCK_CLOCK.with(|c| c.set(0.0));
        FRAMES.with(|f| f.borrow_mut().clear());
        ANIM_FLAW.with(|f| f.set(None));
        // Posts run on the calling thread here (see `Platform::post`), so a wake from a pool
        // thread would have no loop to land on: blocking jobs run inline, like the web's.
        day_async::set_blocking_inline(true);
        let state = Rc::new(RefCell::new(MockState::default()));
        (
            MockToolkit {
                metrics: &day_spec::ToolkitMetrics::DEFAULT,
                state: state.clone(),
            },
            MockProbe { state },
        )
    }
}

impl MockProbe {
    #[must_use]
    pub fn log(&self) -> Vec<String> {
        self.state.borrow().log.clone()
    }
    pub fn clear_log(&self) {
        let mut s = self.state.borrow_mut();
        s.log.clear();
        s.measure_calls = 0;
    }
    pub fn measure_calls(&self) -> usize {
        self.state.borrow().measure_calls
    }
    /// Teach the op log to name a patch type the mock doesn't know.
    ///
    /// A standalone piece (docs/extending.md) defines its patch enum in its own crate, so the
    /// `update` duty sees `&dyn Any` and logs `update <kind> #n ?`. Install a describer and the
    /// log carries the variant instead, which is what makes "this write patched attributes and
    /// did not replace the document" an assertion a test can make:
    ///
    /// ```ignore
    /// probe.describe_patch::<EditorPatch>(|p| format!("{p:?}"));
    /// ```
    ///
    /// Describers are tried in the order installed; the first that matches the type wins.
    pub fn describe_patch<T: 'static>(&self, f: impl Fn(&T) -> String + 'static) {
        self.state
            .borrow_mut()
            .describers
            .push(Box::new(move |any| any.downcast_ref::<T>().map(&f)));
    }
    /// Ops excluding measures (mutation ops only).
    #[must_use]
    pub fn mutations(&self) -> Vec<String> {
        self.state
            .borrow()
            .log
            .iter()
            .filter(|l| !l.starts_with("measure"))
            .cloned()
            .collect()
    }
    #[must_use]
    pub fn widget(&self, h: MockHandle) -> MockWidget {
        self.state
            .borrow()
            .widgets
            .get(&h.0)
            .cloned()
            .unwrap_or_default()
    }
    #[must_use]
    pub fn find_by_kind(&self, kind: &str) -> Vec<(MockHandle, MockWidget)> {
        let mut v: Vec<_> = self
            .state
            .borrow()
            .widgets
            .iter()
            .filter(|(_, w)| w.kind == kind)
            .map(|(k, w)| (MockHandle(*k), w.clone()))
            .collect();
        v.sort_by_key(|(h, _)| h.0);
        v
    }
    /// Report a simulated viewport without synchronously entering application code.
    pub fn list_first_visible(&self, host: MockHandle, index: usize) {
        let callback = self
            .state
            .borrow()
            .list_sources
            .get(&host.0)
            .and_then(|source| source.first_visible.clone());
        if let Some(callback) = callback {
            callback(index);
        }
    }

    /// Report a list's viewport as a native host does after a scroll or a layout
    /// (`ListSource::viewport`, docs/list.md "Visible rows"), in the host's own rows.
    pub fn list_viewport(&self, host: MockHandle, viewport: ListViewport) {
        let callback = self
            .state
            .borrow()
            .list_sources
            .get(&host.0)
            .and_then(|source| source.viewport.clone());
        if let Some(callback) = callback {
            callback(viewport);
        }
    }

    /// The reader starts scrolling a `LIST` host themselves, as a drag or a wheel does
    /// (`ListSource::reader_scroll`): what a real host reports before its viewport moves.
    pub fn list_reader_scroll(&self, host: MockHandle) {
        let callback = self
            .state
            .borrow()
            .list_sources
            .get(&host.0)
            .and_then(|source| source.reader_scroll.clone());
        if let Some(callback) = callback {
            callback();
        }
    }

    /// Whether row `index` of a `LIST` host is a supplementary row
    /// (`ListSource::is_supplement`): the list's header, footer, empty state or padding.
    #[must_use]
    pub fn list_is_supplement(&self, host: MockHandle, index: usize) -> bool {
        let f = self
            .state
            .borrow()
            .list_sources
            .get(&host.0)
            .and_then(|s| s.is_supplement.clone());
        f.is_some_and(|f| f(index))
    }

    /// Scroll a `scroll` view to `to` as a user's drag does: the offset moves, and the view
    /// reports what its props asked it to track, `Dragging`, the offset, then `Idle`
    /// (docs/scroll.md "Offset and phase").
    pub fn scroll_by_user(&self, scroll: MockHandle, to: Point) {
        let (node, props, sink) = {
            let mut s = self.state.borrow_mut();
            let Some(w) = s.widgets.get_mut(&scroll.0) else {
                return;
            };
            w.scroll_offset = to;
            (
                NodeId(w.node),
                w.scroll.clone().unwrap_or_default(),
                s.sink.clone(),
            )
        };
        let Some(sink) = sink else {
            return;
        };
        if props.track_phase {
            sink(node, Event::ScrollPhase(ScrollPhase::Dragging));
        }
        if props.track_offset {
            sink(node, Event::ScrollChanged(to));
        }
        if props.track_phase {
            sink(node, Event::ScrollPhase(ScrollPhase::Idle));
        }
    }

    /// Pinch a zooming `scroll` view to `scale` as a user does: clamped to the view's zoom
    /// range and reported with `Event::ScrollZoomed` (docs/scroll.md "Zoom").
    pub fn scroll_zoom_by_user(&self, scroll: MockHandle, scale: f64) {
        let report = {
            let mut s = self.state.borrow_mut();
            let Some(w) = s.widgets.get_mut(&scroll.0) else {
                return;
            };
            let Some(range) = w.scroll.as_ref().and_then(|p| p.zoom) else {
                return;
            };
            w.zoom = scale.clamp(range.min, range.max);
            (NodeId(w.node), w.zoom, s.sink.clone())
        };
        if let (node, zoom, Some(sink)) = report {
            sink(node, Event::ScrollZoomed(zoom));
        }
    }

    /// What `Cap::ScrollPhases` answers: `Native` by default; a test sets `Emulated` to play a
    /// toolkit that reports offsets only, where day-core derives the phase.
    pub fn set_scroll_phases(&self, support: Support) {
        self.state.borrow_mut().scroll_phases = Some(support);
    }

    /// What `Cap::ScrollKeyboardDismiss` answers: `Unsupported` by default (a desktop with
    /// no software keyboard); a test sets `Emulated` to play a toolkit that leaves the
    /// dismissal to day-core.
    pub fn set_scroll_keyboard_dismiss(&self, support: Support) {
        self.state.borrow_mut().scroll_keyboard_dismiss = Some(support);
    }

    /// Row count a `LIST` host would query from its data-source.
    #[must_use]
    pub fn list_len(&self, host: MockHandle) -> usize {
        let f = self
            .state
            .borrow()
            .list_sources
            .get(&host.0)
            .map(|s| s.len.clone());
        f.map_or(0, |f| f())
    }

    /// Simulate the native list binding row `index` into a physical `cell`: Day builds the row
    /// the first time a cell is used and rebinds (slot-write) when it is recycled. Drives the real
    /// day-core driver, so tests exercise the whole recycling path. (The source Rc is cloned out
    /// before the call so the re-entrant `with_tree`/toolkit work holds no `MockState` borrow.)
    pub fn list_bind(&self, host: MockHandle, index: usize, cell: MockHandle) {
        let f = self
            .state
            .borrow()
            .list_sources
            .get(&host.0)
            .map(|s| s.bind_row.clone());
        if let Some(f) = f {
            f(index, cell.0 as RawHandle);
        }
    }

    /// Simulate an emulated-pin host binding display row `index` into its pinned-header `cell`
    /// (`ListSource::bind_pinned`, docs/list.md "Sections").
    pub fn list_bind_pinned(&self, host: MockHandle, index: usize, cell: MockHandle) {
        let f = self
            .state
            .borrow()
            .list_sources
            .get(&host.0)
            .map(|s| s.bind_pinned.clone());
        if let Some(f) = f {
            f(index, cell.0 as RawHandle);
        }
    }

    /// Simulate the native list pooling a physical `cell` that scrolled out of view, the
    /// `onViewRecycled` / prepare-for-reuse moment. Day parks the cell subtree's ids so the
    /// hidden row stops answering lookups; the next [`Self::list_bind`] of that cell restores
    /// them (docs/list.md).
    /// Have the mock do by itself what a native toolkit does without being asked, for harnesses
    /// with no test in the loop to drive it (the conformance runner): lists and trees bind a
    /// window of `viewport_rows` rows (on attach, after a reload, around a scrolled-to row), and
    /// a presented cover reports its size and, once dismissed, that it is hidden. 0 turns it off,
    /// the default, where unit tests drive [`Self::list_bind`] and the cover events by hand.
    pub fn set_native_behavior(&self, viewport_rows: usize) {
        VIEWPORT_ROWS.with(|r| r.set(viewport_rows));
    }

    /// Make the mock's animator fall short of the `AnimSpec` contract in one way (or `None`
    /// to restore it), so a test can prove that a conformance case catches that fault.
    pub fn set_animation_flaw(&self, flaw: Option<AnimFlaw>) {
        ANIM_FLAW.with(|f| f.set(flaw));
    }

    /// The mock's elapsed time in seconds.
    #[must_use]
    pub fn now(&self) -> f64 {
        mock_now()
    }

    /// Move the mock's clock on by `ms`. In manual mode, deliver every timer and frame due
    /// through that instant, including newly scheduled work. Zero serves already-due timers.
    ///
    /// # Panics
    ///
    /// Panics if callbacks continually reschedule at the same instant (over 100,000 deliveries).
    pub fn advance(&self, ms: u32) {
        if clock::enabled() {
            clock::advance(ms);
        } else {
            frames_flush(ms);
        }
    }

    /// Model a touch platform that shows tooltip help on a long press. Set before mounting.
    pub fn set_touch_tooltips(&self, enabled: bool) {
        self.state.borrow_mut().touch_tooltips = enabled;
    }

    pub fn list_recycle(&self, host: MockHandle, cell: MockHandle) {
        let f = self
            .state
            .borrow()
            .list_sources
            .get(&host.0)
            .map(|s| s.recycle.clone());
        if let Some(f) = f {
            f(cell.0 as RawHandle);
        }
    }

    /// Simulate the native list discarding a physical `cell` for good, the factory-teardown /
    /// cell-dealloc moment: Day disposes the row it built there, so its ids are gone rather
    /// than parked and the next [`Self::list_bind`] of the same handle builds afresh
    /// (docs/list.md).
    pub fn list_release(&self, host: MockHandle, cell: MockHandle) {
        let f = self
            .state
            .borrow()
            .list_sources
            .get(&host.0)
            .map(|s| s.release.clone());
        if let Some(f) = f {
            f(cell.0 as RawHandle);
        }
    }

    /// Consult the list's reorder guard the way a native validate hook would: the accepted
    /// target index, or -1 when the guard denies. `i64::MIN` when the list is not reorderable
    /// (no `.reorderable()`).
    #[must_use]
    pub fn list_can_move(&self, host: MockHandle, from: usize, to: usize) -> i64 {
        let f = self
            .state
            .borrow()
            .list_sources
            .get(&host.0)
            .and_then(|s| s.reorder.as_ref().map(|r| r.can_move.clone()));
        f.map_or(i64::MIN, |f| f(from, to))
    }

    /// Consult the list's delete guard the way a native swipe would before offering its action:
    /// `Some(true)` to offer, `Some(false)` when the guard protects the row, `None` when the
    /// list is not deletable (no `.deletable()`).
    #[must_use]
    pub fn list_can_delete(&self, host: MockHandle, index: usize) -> Option<bool> {
        let f = self
            .state
            .borrow()
            .list_sources
            .get(&host.0)
            .and_then(|s| s.delete.as_ref().map(|d| d.can_delete.clone()));
        f.map(|f| f(index))
    }

    /// Simulate a native swipe-to-delete: consult the guard, commit on accept (shortening Day's
    /// snapshot and deferring the app's `on_delete`, exactly as a native backend would). Returns
    /// whether the delete committed.
    #[must_use]
    pub fn list_delete(&self, host: MockHandle, index: usize) -> bool {
        let d = self
            .state
            .borrow()
            .list_sources
            .get(&host.0)
            .and_then(|s| s.delete.clone());
        let Some(d) = d else {
            self.state
                .borrow_mut()
                .log(format!("list delete unsupported {index}"));
            return false;
        };
        if !(d.can_delete)(index) {
            self.state
                .borrow_mut()
                .log(format!("list delete denied {index}"));
            return false;
        }
        (d.delete_row)(index);
        true
    }

    /// Pull a row's swipe-action offer the way a native gesture would as the row starts to
    /// slide (docs/list.md): `Some(actions)`, possibly empty, when the list is swipeable,
    /// `None` when it is not (no `.swipe_leading()`/`.swipe_trailing()`).
    #[must_use]
    pub fn list_swipe_actions(
        &self,
        host: MockHandle,
        index: usize,
        edge: SwipeEdge,
    ) -> Option<Vec<ListSwipeAction>> {
        let f = self
            .state
            .borrow()
            .list_sources
            .get(&host.0)
            .and_then(|s| s.swipe.as_ref().map(|sw| sw.actions_at.clone()));
        f.map(|f| f(index, edge))
    }

    /// Simulate a native swipe activation: pull the offer and press button `action` (an index
    /// into it), committing through the source's `perform`, which defers the app's handler to
    /// the event drain, exactly as a native backend would. Returns whether an action was
    /// activated.
    #[must_use]
    pub fn list_swipe(
        &self,
        host: MockHandle,
        index: usize,
        edge: SwipeEdge,
        action: usize,
    ) -> bool {
        let sw = self
            .state
            .borrow()
            .list_sources
            .get(&host.0)
            .and_then(|s| s.swipe.clone());
        let Some(sw) = sw else {
            self.state
                .borrow_mut()
                .log(format!("list swipe unsupported {index}"));
            return false;
        };
        if (sw.actions_at)(index, edge).len() <= action {
            self.state
                .borrow_mut()
                .log(format!("list swipe no action {index}"));
            return false;
        }
        (sw.perform)(index, edge, action);
        true
    }

    /// Simulate a native drop: consult the guard, commit on accept (rotating Day's snapshot and
    /// deferring the app's `on_reorder`, exactly as a native backend would). Returns whether the
    /// move committed. (Reorder Rcs are cloned out before the call, like [`Self::list_bind`].)
    #[must_use]
    pub fn list_move(&self, host: MockHandle, from: usize, to: usize) -> bool {
        let r = self
            .state
            .borrow()
            .list_sources
            .get(&host.0)
            .and_then(|s| s.reorder.clone());
        let Some(r) = r else {
            self.state
                .borrow_mut()
                .log(format!("list move unsupported {from}->{to}"));
            return false;
        };
        let accepted = (r.can_move)(from, to);
        if accepted < 0 {
            self.state
                .borrow_mut()
                .log(format!("list move denied {from}->{to}"));
            return false;
        }
        (r.move_row)(from, accepted as usize);
        self.state
            .borrow_mut()
            .log(format!("list move {from}->{accepted}"));
        true
    }

    /// The tree's direct children of `parent` (`None` = the root level), as tokens, read
    /// straight from the injected `TreeSource` (docs/tree.md).
    #[must_use]
    pub fn tree_children(&self, host: MockHandle, parent: Option<u64>) -> Vec<u64> {
        let fns = self
            .state
            .borrow()
            .tree_sources
            .get(&host.0)
            .map(|s| (s.children_len.clone(), s.child_token.clone()));
        let Some((len, tok)) = fns else {
            return Vec::new();
        };
        (0..len(parent)).map(|i| tok(parent, i)).collect()
    }

    /// Whether this token can hold children (draws a disclosure), per the injected source.
    #[must_use]
    pub fn tree_expandable(&self, host: MockHandle, token: u64) -> bool {
        let f = self
            .state
            .borrow()
            .tree_sources
            .get(&host.0)
            .map(|s| s.expandable.clone());
        f.is_some_and(|f| f(token))
    }

    /// The row's type-ahead string, per the injected source.
    #[must_use]
    pub fn tree_type_text(&self, host: MockHandle, token: u64) -> String {
        let f = self
            .state
            .borrow()
            .tree_sources
            .get(&host.0)
            .map(|s| s.type_select_text.clone());
        f.map_or_default(|f| f(token))
    }

    /// Simulate the native tree binding `token`'s row into a physical `cell`: build on first
    /// use, rebind (slot-write) on recycle, exactly like [`Self::list_bind`]. (The source Rc
    /// is cloned out before the call so the re-entrant work holds no `MockState` borrow.)
    pub fn tree_bind(&self, host: MockHandle, token: u64, cell: MockHandle) {
        let f = self
            .state
            .borrow()
            .tree_sources
            .get(&host.0)
            .map(|s| s.bind_row.clone());
        if let Some(f) = f {
            f(token, cell.0 as RawHandle);
        }
    }

    /// Consult the tree's move guard the way a native drag-validate hook would. `None` when
    /// the tree is not movable (no `.movable()`).
    #[must_use]
    pub fn tree_can_move(
        &self,
        host: MockHandle,
        token: u64,
        parent: Option<u64>,
        index: Option<usize>,
    ) -> Option<day_spec::MoveVerdict> {
        let f = self
            .state
            .borrow()
            .tree_sources
            .get(&host.0)
            .and_then(|s| s.moves.as_ref().map(|m| m.can_move.clone()));
        f.map(|f| f(token, parent, index))
    }

    /// Simulate a native tree drop: consult the guard, commit on accept (deferring the app's
    /// `on_move`, exactly as a native backend would). Returns whether the move committed.
    #[must_use]
    pub fn tree_move(
        &self,
        host: MockHandle,
        token: u64,
        parent: Option<u64>,
        index: Option<usize>,
    ) -> bool {
        let m = self
            .state
            .borrow()
            .tree_sources
            .get(&host.0)
            .and_then(|s| s.moves.clone());
        let Some(m) = m else {
            self.state
                .borrow_mut()
                .log(format!("tree move unsupported {token}"));
            return false;
        };
        if (m.can_move)(token, parent, index) == day_spec::MoveVerdict::Deny {
            self.state
                .borrow_mut()
                .log(format!("tree move denied {token}"));
            return false;
        }
        (m.move_node)(token, parent, index);
        self.state
            .borrow_mut()
            .log(format!("tree move {token} -> {parent:?}@{index:?}"));
        true
    }

    /// Inject a native event through the real sink (as the toolkit trampoline would).
    ///
    /// # Panics
    ///
    /// Panics when no event sink is installed, which means no tree was mounted on this mock.
    pub fn emit(&self, node: NodeId, event: Event) {
        let sink = self.state.borrow().sink.clone();
        match sink {
            Some(sink) => sink(node, event),
            None => panic!("day-mock: no event sink installed"),
        }
    }

    /// Press the menu button with handle `button` as a toolkit does (docs/menus.md "Menu
    /// buttons"): ask its provider, then answer the items the toolkit would show, or `None`
    /// when the menu is empty or the provider removed the button
    /// ([`day_spec::resolve_button_menu`]). The state borrow is released while app code runs.
    #[must_use]
    pub fn press_menu_button(&self, button: u64) -> Option<Vec<day_spec::MenuItem>> {
        let provider = self.state.borrow().button_menus.get(&button).cloned()?;
        day_spec::resolve_button_menu(&provider, || {
            self.state.borrow().button_menus.contains_key(&button)
        })
    }

    /// The share choosers presented so far, oldest first, with the anchor's handle.
    #[must_use]
    pub fn shares(&self) -> Vec<(day_spec::share::ShareSpec, Option<u64>)> {
        self.state.borrow().shares.clone()
    }

    /// Whether day-core has the system back armed for the app's handlers (docs/navigation.md
    /// "Handling the system Back").
    #[must_use]
    pub fn system_back_armed(&self) -> bool {
        self.state.borrow().system_back
    }

    /// Choose app action `index` in the last share chooser, as a person tapping it would: the
    /// choice arrives as the action's `Event::MenuAction`. False if there is no such action.
    #[must_use]
    pub fn choose_share_action(&self, index: usize) -> bool {
        let id = self
            .state
            .borrow()
            .shares
            .last()
            .and_then(|(spec, _)| spec.actions.get(index))
            .map(|a| a.id);
        match id {
            Some(id) => {
                self.emit(day_spec::WINDOW_NODE, day_spec::Event::MenuAction(id));
                true
            }
            None => false,
        }
    }

    // --- secondary windows (docs/windows.md) -------------------------------------------

    /// Use grouped form rows, as on UIKit.
    pub fn set_form_trailing(&self, enabled: bool) {
        self.state.borrow_mut().form_trailing = enabled;
    }

    /// Make `Cap::ToolbarSearch` answer `Unsupported`, as a phone's action bar does.
    pub fn set_no_toolbar_search(&self, v: bool) {
        self.state.borrow_mut().no_toolbar_search = v;
    }

    /// Realize list items natively (see `MockState::native_list_items`).
    pub fn set_native_list_items(&self, v: bool) {
        self.state.borrow_mut().native_list_items = v;
    }

    /// Make the toolkit decline (or accept again) toolbar edits.
    pub fn set_decline_toolbar_edits(&self, v: bool) {
        self.state.borrow_mut().decline_toolbar_edits = v;
    }

    /// Every window-toolbar edit applied so far, oldest first.
    #[must_use]
    pub fn toolbar_edits(&self) -> Vec<Vec<day_spec::ToolbarOp>> {
        self.state.borrow().toolbar_edits.clone()
    }

    /// The window toolbar as the backend holds it now: every edit and patch applied.
    #[must_use]
    pub fn toolbar_items(&self) -> Vec<day_spec::ToolbarItem> {
        self.state.borrow().toolbar.items().to_vec()
    }

    /// Every targeted toolbar patch applied so far, oldest first.
    #[must_use]
    pub fn toolbar_patches(&self) -> Vec<day_spec::ToolbarPatch> {
        self.state.borrow().toolbar_patches.clone()
    }

    /// The secondary windows opened so far (closed ones stay listed with `open: false`).
    #[must_use]
    pub fn windows(&self) -> Vec<MockWindow> {
        self.state.borrow().windows.clone()
    }

    /// The Dock menu's item titles as last installed (docs/menus.md "Dock menu").
    #[must_use]
    pub fn dock_menu(&self) -> Vec<String> {
        self.state.borrow().dock_menu.clone()
    }

    /// Every `apply_window` change so far, oldest first, keyed by content-container handle.
    #[must_use]
    pub fn window_changes(&self) -> Vec<(u64, day_spec::WindowChange)> {
        self.state.borrow().window_changes.clone()
    }

    /// The status items as last applied.
    #[must_use]
    pub fn status_items(&self) -> Vec<day_spec::StatusItemSpec> {
        self.state.borrow().status_items.clone()
    }

    /// Whether day-core last asked the platform to keep running with no window.
    #[must_use]
    pub fn keep_running(&self) -> bool {
        self.state.borrow().keep_running
    }

    /// Whether the widget at `handle` is a window drag region.
    #[must_use]
    pub fn is_drag_region(&self, handle: u64) -> bool {
        self.state.borrow().drag_regions.contains(&handle)
    }

    /// Make the mock platform record `WindowChange::State` requests without completing them.
    pub fn set_decline_window_states(&self, v: bool) {
        self.state.borrow_mut().decline_window_states = v;
    }

    /// Model the user flipping the system's reduce-motion setting (docs/accessibility.md). The
    /// test then calls `day_core::note_motion_changed()`, which is the backend observer's job.
    pub fn set_reduce_motion(&self, v: bool) {
        self.state.borrow_mut().reduce_motion = v;
    }

    /// Stand in for a toolkit with activatable link runs: `Cap::TextLinks` answers `Native`,
    /// so a `link` is built as a link run instead of tappable accent text. Set it before the
    /// pieces build, from inside the root closure.
    pub fn set_text_links(&self, v: bool) {
        self.state.borrow_mut().text_links = v;
    }

    /// Model the reader changing the system's text size (docs/text.md "Text scale"): what
    /// `Toolkit::text_scale` answers for every style. The test then calls
    /// `day_core::note_text_size_changed()`, which is the backend observer's job.
    pub fn set_text_scale(&self, scale: f64) {
        self.state.borrow_mut().text_scale = Some(scale);
    }

    /// Make a secure flip rebuild the text field under a new handle, the harness for the
    /// toolkits whose secure field is its own native class (docs/textfield.md).
    pub fn set_secure_class_swap(&self, v: bool) {
        self.state.borrow_mut().secure_class_swap = v;
    }

    /// Make `open_window` answer `Unsupported`, the cover-fallback test harness.
    pub fn set_no_multi_window(&self, v: bool) {
        self.state.borrow_mut().no_multi_window = v;
    }

    /// Make `Cap::NavSplit` answer `Native`, the harness for a nav host that presents as split
    /// panes and re-presents on a size-class change (docs/size-classes.md). Unlike the window
    /// toggles this is read during the build, so set it before launching.
    pub fn set_nav_split(&self, v: bool) {
        self.state.borrow_mut().nav_split = v;
    }

    /// Make `Cap::NavDrawer` answer `Native`, the harness for a menu host
    /// (docs/navigation.md "The navigation menu"): a toolkit that keeps a destination on
    /// screen at every width and places the rows itself. Read during the build, so set it
    /// before launching.
    pub fn set_nav_drawer(&self, v: bool) {
        self.state.borrow_mut().nav_drawer = v;
    }

    /// Retain native navigation despite a reordering declaration, independently of lists.
    pub fn set_no_nav_reorder(&self, v: bool) {
        self.state.borrow_mut().no_nav_reorder = v;
    }

    /// Answer `Cap::NavReorder` as `Native`: the sidebar drags its own rows.
    pub fn set_native_nav_reorder(&self, v: bool) {
        self.state.borrow_mut().native_nav_reorder = v;
    }

    /// Make `Cap::NavTabs` answer `Unsupported`, modeling a toolkit without tab chrome.
    pub fn set_no_nav_tabs(&self, v: bool) {
        self.state.borrow_mut().no_nav_tabs = v;
    }

    /// Model a desktop toolkit: `Cap::NavTabs` stays on (a pinned tab bar still draws) but
    /// `Cap::NavTabsAdaptive` answers `Unsupported`, so an `Automatic` nav host collapses a
    /// narrow window to a stack rather than growing a tab bar (docs/navigation.md). Read during
    /// the build, so set it before launching.
    pub fn set_desktop_idiom(&self, v: bool) {
        self.state.borrow_mut().desktop_idiom = v;
    }

    /// What `Cap::NavContentList` answers (docs/navigation.md): the content-list pane
    /// harness. `Native` = persistent pane, `Emulated` = merges into the collapsed stack,
    /// `Unsupported` (the default) = the nav host composes. Read during the build.
    pub fn set_nav_content_list(&self, v: day_spec::Support) {
        self.state.borrow_mut().nav_content_list = v;
    }

    /// Make `open_window` answer `Pending`, the async-completion test harness. Finish an
    /// open with [`Self::complete_window`] + `day_core::finish_window_open`.
    pub fn set_pending_windows(&self, v: bool) {
        self.state.borrow_mut().pending_windows = v;
    }

    /// Materialize the parked `Pending` open for `node`: registers the content-container
    /// widget + window record (as the native side finishing creation would) and returns
    /// the raw handle to pass to `day_core::finish_window_open`. `None` = no such pending
    /// open.
    #[must_use]
    pub fn complete_window(&self, node: NodeId, size: Size) -> Option<day_spec::RawHandle> {
        let mut s = self.state.borrow_mut();
        let i = s.pending_opens.iter().position(|(n, _, _)| *n == node)?;
        let (node, title, kind) = s.pending_opens.remove(i);
        s.next += 1;
        let h = s.next;
        s.widgets.insert(
            h,
            MockWidget {
                kind: kinds::CONTAINER,
                node: node.0,
                enabled: true,
                ..Default::default()
            },
        );
        s.windows.push(MockWindow {
            handle: h,
            node,
            title,
            size,
            kind,
            tabbing: day_spec::WindowTabbing::Automatic,
            open: true,
            focused: false,
            fit_size: None,
        });
        s.log(format!("window_ready #{h} {}", fmt_size(size)));
        Some(h as day_spec::RawHandle)
    }

    /// Resize a secondary window (as a native drag would): updates the record and reports
    /// `WindowResized` to the window's root.
    pub fn resize_window(&self, node: NodeId, size: Size) {
        {
            let mut s = self.state.borrow_mut();
            if let Some(w) = s.windows.iter_mut().find(|w| w.node == node) {
                w.size = size;
            }
        }
        self.emit(node, Event::WindowResized(size));
    }

    /// Model a native dismissal animation: retain the window until the test confirms it
    /// with [`Self::close_window_natively`].
    pub fn set_defer_window_close(&self, defer: bool) {
        self.state.borrow_mut().defer_window_close = defer;
    }

    /// Close a secondary window from the native side (the title-bar path): marks it closed
    /// and reports `WindowClosed` to the window's root.
    pub fn close_window_natively(&self, node: NodeId) {
        {
            let mut s = self.state.borrow_mut();
            if let Some(w) = s.windows.iter_mut().find(|w| w.node == node) {
                w.open = false;
            }
        }
        self.emit(node, Event::WindowClosed);
    }

    /// The current op-log length; pair with [`Self::log_since`] to scope assertions.
    #[must_use]
    pub fn log_len(&self) -> usize {
        self.state.borrow().log.len()
    }

    /// The op-log entries recorded after `mark` (from [`Self::log_len`]).
    #[must_use]
    pub fn log_since(&self, mark: usize) -> Vec<String> {
        self.state.borrow().log[mark..].to_vec()
    }
}

fn fmt_size(s: Size) -> String {
    format!("{}x{}", s.width, s.height)
}
fn fmt_rect(r: Rect) -> String {
    format!(
        "({},{} {}x{})",
        r.origin.x, r.origin.y, r.size.width, r.size.height
    )
}

/// Deterministic text metrics: 8pt per char, 16pt line height, greedy wrap.
/// The mock's line box: one line of text is this tall, whatever it says.
pub const MOCK_LINE_H: f64 = 16.0;

/// The synthetic pixel size every mock decode reports (docs/images.md): deterministic, so a
/// test can predict the frame an `image(bytes)` measures to, exactly like the synthetic text
/// metrics above.
pub const MOCK_IMAGE_W: f64 = 64.0;
pub const MOCK_IMAGE_H: f64 = 48.0;
/// What the mock claims it can encode: the two formats every real backend also manages, so a
/// test that asserts a WebP refusal exercises the same path a desktop backend takes.
pub const MOCK_ENCODE_FORMATS: [day_spec::ImageFormat; 2] =
    [day_spec::ImageFormat::Png, day_spec::ImageFormat::Jpeg];

/// How the probe spells an image source in the log and in `WidgetProbe::text`: the name for a
/// staged asset, `bytes:<len>` for a buffer, `bitmap:<id>` for a shared decode.
fn describe_image_source(source: &day_spec::ImageSource) -> String {
    match source {
        day_spec::ImageSource::Named(name) => name.clone(),
        day_spec::ImageSource::Bytes(b) => format!("bytes:{}", b.len()),
        day_spec::ImageSource::Decoded(id) => format!("bitmap:{}", id.0),
    }
}

/// A label's size: [`text_size`]'s 8 × 16 cell per character (an em space is one em wide, as
/// in a real font), with the paragraph attributes
/// applied the way a native label applies them. Explicit newlines start lines and a line limit
/// caps the height. Letter spacing and line height are multiples of the font size, which the
/// mock takes as 17 points at `Body` ([`font_scale`]): spacing widens every cell by that many
/// ems, and a line height replaces the 16-point line.
#[must_use]
pub fn label_size(
    text: &str,
    proposal: Proposal,
    wraps: bool,
    scale: f64,
    paragraph: &day_spec::props::LabelParagraph,
) -> Size {
    let points = 17.0 * scale;
    let cell = 8.0 * scale + paragraph.letter_spacing * points;
    let line = if paragraph.line_height.is_finite() && paragraph.line_height > 0.0 {
        paragraph.line_height * points
    } else {
        MOCK_LINE_H * scale
    };
    let limit = proposal.width.filter(|w| wraps && *w > 0.0);
    let mut lines = 0.0_f64;
    let mut width = 0.0_f64;
    for paragraph_text in text.split('\n') {
        // An em space (U+2003) is one em wide by definition, as in every real font.
        let em_spaces = paragraph_text.chars().filter(|&c| c == '\u{2003}').count() as f64;
        let cells = paragraph_text.chars().count() as f64 - em_spaces;
        let needed = cell * cells + (points + paragraph.letter_spacing * points) * em_spaces;
        match limit {
            Some(w) if needed > w => {
                lines += (needed / w).ceil();
                width = w;
            }
            _ => {
                lines += 1.0;
                width = width.max(needed);
            }
        }
    }
    if !wraps {
        lines = 1.0;
    }
    if paragraph.max_lines > 0 {
        lines = lines.min(f64::from(paragraph.max_lines));
    }
    Size::new(width, line * lines)
}

pub fn text_size(text: &str, proposal: Proposal, wraps: bool, scale: f64) -> Size {
    let needed = 8.0 * scale * text.chars().count() as f64;
    let line = MOCK_LINE_H * scale;
    match (proposal.width, wraps) {
        (Some(w), true) if needed > w && w > 0.0 => {
            let lines = (needed / w).ceil();
            Size::new(w, line * lines)
        }
        _ => Size::new(needed, line),
    }
}

/// A semantic style's size against `Body`, the mock's 8 × 16 cell: Apple's default point sizes
/// (Body 17), so a large-title row measures taller than a caption row the way it does natively.
/// `Body` and `Headline` stay exactly 1.0, the size every older mock expectation assumes.
#[must_use]
pub fn font_scale(style: Font) -> f64 {
    let points = match style {
        Font::LargeTitle => 34.0,
        Font::Title => 28.0,
        Font::Title2 => 22.0,
        Font::Title3 => 20.0,
        Font::Headline | Font::Body => 17.0,
        Font::Subheadline => 15.0,
        Font::Callout => 16.0,
        Font::Footnote => 13.0,
        Font::Caption => 12.0,
        Font::Caption2 => 11.0,
        Font::System(pt) | Font::Custom(_, pt) => pt,
    };
    points / 17.0
}

impl MockToolkit {
    /// Raise a completion through the installed sink (docs/images.md).
    ///
    /// Clones the `Rc` rather than taking the sink, so a completion raised while another event
    /// is being dispatched still reaches day-core. A missing sink is logged, not swallowed: a
    /// dropped completion leaves a future parked forever, which reads as a hang rather than a
    /// failure.
    fn raise(&self, event: Event) {
        let sink = self.state.borrow().sink.clone();
        match sink {
            Some(sink) => sink(NodeId(0), event),
            None => self
                .state
                .borrow_mut()
                .log(format!("dropped {event:?}: no event sink installed")),
        }
    }
}

impl Toolkit for MockToolkit {
    fn request_frame(&mut self, _host: &MockHandle, cb: FrameCallback) -> CancelFrame {
        // Pending for ever by default: unit tests inject a scheduler in day-core. The
        // native-behavior mode delivers frames as its clock moves (see `frames_flush`).
        if !clock::enabled() && VIEWPORT_ROWS.with(std::cell::Cell::get) == 0 {
            return Box::new(|| {});
        }
        let id = NEXT_FRAME.with(|n| n.replace(n.get() + 1));
        clock::request_frame();
        FRAMES.with(|f| f.borrow_mut().push((id, cb)));
        Box::new(move || {
            let _ = FRAMES.try_with(|f| f.borrow_mut().retain(|(other, _)| *other != id));
        })
    }

    fn system_color(&mut self, role: day_spec::SystemColor) -> day_spec::Color {
        let dark = self.dark_mode();
        let colors = self.state.borrow().system_colors;
        colors.map_or_else(|| role.fallback(dark), |colors| colors[role as usize])
    }

    fn dark_mode(&mut self) -> bool {
        self.state
            .borrow()
            .dark
            .unwrap_or_else(|| std::env::var("DAY_THEME").ok().as_deref() == Some("dark"))
    }

    /// Switch the appearance and re-resolve every surface fill, the way a toolkit with dynamic
    /// colors shows the new appearance without Day sending anything.
    fn set_appearance(&mut self, dark: Option<bool>) {
        self.state.borrow_mut().dark = dark;
        let dark = self.dark_mode();
        let mut s = self.state.borrow_mut();
        let palette = Palette {
            dark,
            colors: s.system_colors.unwrap_or(Palette::fallback(dark).colors),
        };
        for w in s.widgets.values_mut() {
            if w.fill.is_some() {
                w.background = solid_fill(w.fill.as_ref(), &palette);
            }
        }
        s.log(format!("set_appearance dark={dark}"));
    }

    type Handle = MockHandle;

    fn metrics(&self) -> &'static day_spec::ToolkitMetrics {
        self.metrics
    }

    #[expect(
        clippy::match_same_arms,
        reason = "each capability keeps its own arm, with a comment saying why the mock answers it"
    )]
    fn capability(&self, cap: Cap) -> Support {
        match cap {
            Cap::FormTrailing if self.state.borrow().form_trailing => Support::Native,
            Cap::DisclosureGroup => Support::Emulated,
            Cap::Snapshot => Support::Native,
            // With native behavior on (the conformance harness), the mock stands in for a
            // toolkit with a toolbar and dialogs: it records the toolbar edits and the
            // presentations, and answers `dismiss`. Off, unit tests keep the toolbar-less
            // placement they assert (an `Automatic` search stays inline).
            Cap::Toolbar | Cap::Dialogs if VIEWPORT_ROWS.with(std::cell::Cell::get) > 0 => {
                Support::Native
            }
            // Native-behavior mode binds its bounded viewport pool to new rows on scroll.
            Cap::ListRecycling if VIEWPORT_ROWS.with(std::cell::Cell::get) > 0 => Support::Native,
            // Records every toolbar edit and patch, search item included (probe-visible). The
            // mock still has no `Cap::Toolbar`, so an `Automatic` search stays inline.
            Cap::ToolbarSearch => {
                if self.state.borrow().no_toolbar_search {
                    Support::Unsupported
                } else {
                    Support::Native
                }
            }
            // The mock decodes by reading magic numbers and encodes a matching signature
            // (docs/images.md): no pixels, but the whole request → completion → release path a
            // test needs. `Cap::ImageProperties` stays Unsupported in the default arm: the
            // mock reads no metadata, and pretending otherwise would let a test pass against a
            // capability no backend answers this way.
            Cap::ImageDecode | Cap::ImageEncode => Support::Native,
            // A rendered bitmap is a synthetic entry in the same table a decode fills, so app
            // logic around export (menus, save flows) runs headless. PDF stays Unsupported, the
            // answer three real toolkits give, so the disabled path is the one a test sees.
            Cap::CanvasBitmap => Support::Native,
            // Records the shape per widget (probe-visible), so a test can assert it.
            Cap::Cursor => Support::Native,
            // Records focusability, the hit slop and the drag axis per widget, and passes
            // every key phase through; the recognizers themselves stay day-core's derived
            // ones (`gesture_support` keeps its default), so a headless test exercises them.
            Cap::Focusable | Cap::KeyPhases | Cap::HitSlop => Support::Native,
            // A test raises `Event::TextSelected` through the probe, as a native label would.
            Cap::LabelSelection => Support::Native,
            // Records every window change and Dock menu and completes state requests the way a
            // platform reports them (`apply_window` below), so the two-way state signal and the
            // menu lowering are testable headless.
            // OS window tabs follow the test's own switch (`MockState::native_window_tabs`),
            // so a case that `requires` them is skipped unless a test turned them on.
            Cap::ListItem => {
                if self.state.borrow().native_list_items {
                    Support::Native
                } else {
                    Support::Unsupported
                }
            }
            Cap::WindowTabbing => {
                if self.state.borrow().native_window_tabs {
                    Support::Native
                } else {
                    Support::Unsupported
                }
            }
            Cap::WindowStates
            | Cap::WindowFullscreen
            | Cap::ContentProtection
            | Cap::DockMenu
            | Cap::DragRegion
            | Cap::StatusItem
            | Cap::AppProgress
            | Cap::DockVisibility
            | Cap::Monitors
            | Cap::DynamicShortcuts
            | Cap::WindowGeometry
            | Cap::WindowPosition
            | Cap::WindowLevel
            | Cap::WindowAppearance
            | Cap::RequestAttention => Support::Native,
            // A fixed two-family list (`font_families` below), composed, not read.
            Cap::FontList => Support::Emulated,
            Cap::Announce => Support::Native,
            Cap::ReduceMotion => Support::Native,
            // The mock answers `first_baseline` from its synthetic metrics (see below).
            Cap::BaselineAlignment => Support::Native,
            // The mock records the text-area attributes (probe-visible), so it "supports" all three.
            Cap::TextEditable | Cap::TextSelectable | Cap::TextSpellCheck => Support::Native,
            // Styled runs land in `WidgetProbe::runs`, which is what a test asserts on
            // (docs/text-runs.md). Activating a link is not modeled (nothing in the mock
            // hit-tests text), so `Cap::TextLinks` stays Unsupported in the default arm; a test
            // that wants the rail emits `Event::LinkActivated` itself.
            Cap::TextRuns => Support::Native,
            // On when a test asks (`set_text_links`), to take the pieces down the path of a
            // toolkit with activatable link runs. The test raises `Event::LinkActivated`.
            Cap::TextLinks if self.state.borrow().text_links => Support::Native,
            // The mock "runs" backend-executed animation by recording the intent (probe-visible).
            Cap::Animation => Support::Native,
            // `set_appearance` switches the mock's palette and re-resolves every surface fill,
            // as a toolkit with dynamic colors shows the new appearance (docs/color.md).
            Cap::Appearance => Support::Native,
            // Covers "present" by recording the patch (probe-visible); tests emit the
            // FrameChanged size report themselves, as the native surface would.
            Cap::Cover => Support::Native,
            // A scroll view records its props (probe-visible), reports its offset after every
            // `scroll_to`, and reports phases and zoom when a test plays the user
            // (`MockProbe::scroll_by_user`, `scroll_zoom_by_user`).
            Cap::ScrollOffset | Cap::ScrollSnap | Cap::ScrollZoom => Support::Native,
            // Unless a test plays a toolkit that reports offsets only.
            Cap::ScrollPhases => self.state.borrow().scroll_phases.unwrap_or(Support::Native),
            // No software keyboard, unless a test plays a toolkit that leaves it to day-core.
            Cap::ScrollKeyboardDismiss => self
                .state
                .borrow()
                .scroll_keyboard_dismiss
                .unwrap_or(Support::Unsupported),
            // The viewport mode reports after every bind; a unit test reports by hand
            // (`MockProbe::list_viewport`). Row scrolls land where `ListScroll::align` says.
            Cap::ListViewport | Cap::ListScrollAlign | Cap::ListReaderScroll => Support::Native,
            // The status bar "hides" by recording the duty call (probe-visible).
            Cap::StatusBarHidden => Support::Native,
            // The probe drives the whole reorder sequence, guard then commit (`list_can_move`/
            // `list_move`).
            Cap::ListReorder => Support::Native,
            Cap::NavReorder => {
                let s = self.state.borrow();
                if s.no_nav_reorder {
                    Support::Unsupported
                } else if s.native_nav_reorder {
                    Support::Native
                } else {
                    Support::Emulated
                }
            }
            // The probe drives every tree duty (`tree_children`/`tree_bind`/`tree_move`).
            Cap::Tree | Cap::TreeSections if self.state.borrow().emulated_trees => {
                Support::Emulated
            }
            Cap::Tree | Cap::TreeSections | Cap::TreeMove => Support::Native,
            // Off by default: the mock models a phone, so a nav host stacks unless a test opts in.
            // A mock that can split can also re-present: it records the patch, which is exactly
            // what the morph tests assert against.
            Cap::NavSplit | Cap::NavRepresent => {
                let st = self.state.borrow();
                if st.nav_drawer {
                    // A menu host's own container places the rows, as android-material's does.
                    if cap == Cap::NavSplit {
                        Support::Native
                    } else {
                        Support::Emulated
                    }
                } else if st.nav_split {
                    Support::Native
                } else {
                    Support::Unsupported
                }
            }
            // Off by default; a test opts into the menu host with
            // [`MockProbe::set_nav_drawer`] (docs/navigation.md "The navigation menu").
            Cap::NavDrawer => {
                if self.state.borrow().nav_drawer {
                    Support::Native
                } else {
                    Support::Unsupported
                }
            }
            // Unsupported by default (the composed path); a test opts into the pane shapes
            // (docs/navigation.md) with [`MockProbe::set_nav_content_list`].
            Cap::NavContentList => self.state.borrow().nav_content_list,
            // On by default (docs/navigation.md): the mock models a phone, and a phone has a tab
            // bar. A test opts out to exercise the degradation path, where `Automatic` falls back
            // to the sidebar resolver.
            Cap::NavTabs => {
                if self.state.borrow().no_nav_tabs {
                    Support::Unsupported
                } else {
                    Support::Native
                }
            }
            // Separate from `NavTabs`: a desktop draws a pinned tab bar but never adapts into one.
            Cap::NavTabsAdaptive => {
                let st = self.state.borrow();
                if st.no_nav_tabs || st.desktop_idiom {
                    Support::Unsupported
                } else {
                    Support::Native
                }
            }
            // Real (recorded) windows unless the test opted into the cover-fallback tier.
            Cap::MultiWindow => {
                if self.state.borrow().no_multi_window {
                    Support::Unsupported
                } else {
                    Support::Native
                }
            }
            _ => Support::Unsupported,
        }
    }

    fn realize(&mut self, kind: PieceKind, props: &dyn Any, id: NodeId) -> MockHandle {
        let mut s = self.state.borrow_mut();
        s.next += 1;
        let h = s.next;
        let mut w = MockWidget {
            kind,
            node: id.0,
            enabled: true,
            ..Default::default()
        };
        let mut detail = String::new();
        if let Some(p) = props.downcast_ref::<CoverProps>() {
            w.half = p.half;
            detail = format!(" sheet={} half={}", p.sheet, p.half);
        } else if let Some(p) = props.downcast_ref::<ScrollProps>() {
            w.scroll = Some(p.clone());
        } else if let Some(p) = props.downcast_ref::<ListItemProps>() {
            w.text.clone_from(&p.title);
            w.flag = p.checked;
            detail = format!(
                " title={:?} subtitle={:?} detail={:?} icon={:?} checked={}",
                p.title, p.subtitle, p.detail, p.icon, p.checked
            );
        } else if let Some(p) = props.downcast_ref::<LabelProps>() {
            w.text.clone_from(&p.text);
            w.flag = p.wraps;
            w.font = Some(p.font);
            w.runs.clone_from(&p.runs);
            w.text_color = p.color;
            w.paragraph = p.paragraph();
            w.reports_selection = p.reports_selection;
            detail = format!(" text={:?}", p.text);
        } else if let Some(p) = props.downcast_ref::<ButtonProps>() {
            w.custom_content = p.custom_content;
            w.button_icon.clone_from(&p.icon);
            w.button_tint = p.icon_tint;
            w.checkable = p.checkable;
            w.text.clone_from(&p.title);
            w.enabled = p.enabled;
            w.selected = p.selected;
            detail = format!(" title={:?}", p.title);
        } else if let Some(p) = props.downcast_ref::<ToggleProps>() {
            w.flag = p.on;
            w.enabled = p.enabled;
            w.toggle_style = p.style;
        } else if let Some(p) = props.downcast_ref::<SliderProps>() {
            w.value = p.value;
            w.enabled = p.enabled;
        } else if let Some(p) = props.downcast_ref::<TextFieldProps>() {
            w.text.clone_from(&p.text);
            w.placeholder.clone_from(&p.placeholder);
            w.enabled = p.enabled;
            w.field_align = p.align;
            w.field_plain = p.plain;
            w.field_outlined = p.outlined;
            w.field_icons = (p.leading_icon.clone(), p.trailing_icon.clone());
        } else if let Some(p) = props.downcast_ref::<CanvasProps>() {
            w.ops.clone_from(&p.ops);
            if p.renderer != day_spec::CanvasRenderer::Automatic {
                detail = format!(" renderer={:?}", p.renderer);
            }
        } else if let Some(p) = props.downcast_ref::<ContainerProps>() {
            apply_surface(&mut w, p);
            w.surface_role = p.role;
            if w.background.is_some() || p.corner_radius > 0.0 || p.clips {
                detail = format!(
                    " bg={:?} radius={} clips={}",
                    w.background, p.corner_radius, p.clips
                );
            }
        } else if let Some(p) = props.downcast_ref::<ImageProps>() {
            // The probe records which pixels were asked for, so a test can assert that a name
            // resolved, that bytes arrived, or that two nodes share one decode (docs/images.md).
            w.text = describe_image_source(&p.source);
            // Image probes expose template mode for artwork/glyph regression tests.
            w.flag = p.template;
            detail = format!(" source={}", w.text);
        } else if let Some(p) = props.downcast_ref::<ProgressProps>() {
            // `flag` records indeterminate-ness; `value` the determinate fraction.
            w.flag = p.value.is_none();
            w.value = p.value.unwrap_or(0.0);
            detail = format!(" value={:?}", p.value);
        } else if let Some(p) = props.downcast_ref::<NavProps>() {
            w.text.clone_from(&p.title);
            w.nav_title_mode = p.title_mode;
            w.nav_adaptive = p.adaptive;
            w.flag = p.presentation.is_split();
            w.presentation = Some(p.presentation);
            // The content-list pane's realize-time state, so a test can see the shape the host
            // was built with; the pane's initial visibility is settled here, not by a patch.
            detail = match p.list_width {
                Some(w) => format!(
                    " title={:?} presentation={:?} list_width={w} list_visible={}",
                    p.title, p.presentation, p.list_visible
                ),
                None => format!(" title={:?} presentation={:?}", p.title, p.presentation),
            };
        } else if let Some(p) = props.downcast_ref::<NavPageProps>() {
            w.page_style = p.style;
            w.text.clone_from(&p.title);
            // The page's pane, not the presentation drawing it: a nav host's list page reads
            // `sidebar` whether the host is split or stacked (docs/size-classes.md).
            w.flag = p.pane == day_spec::props::Pane::Sidebar;
            detail = format!(
                " title={:?} pane={:?} immersive={}",
                p.title, p.pane, p.immersive
            );
        } else if let Some(p) = props.downcast_ref::<NavMenuProps>() {
            w.text = p.items.join("|");
            w.value = p.selected.map_or(-1.0, |i| i as f64);
            detail = format!(
                " items={:?} selected={:?} movable={:?}",
                p.items, p.selected, p.movable
            );
            // Only a regrouping sidebar carries these, so other logs read as they always have.
            if p.regroup {
                let _ = write!(detail, " regroup sorted={:?}", p.sorted);
            }
        } else if let Some(p) = props.downcast_ref::<PickerProps>() {
            w.text = p.options.join("|");
            w.value = p.selected as f64;
            w.enabled = p.enabled;
            detail = format!(" options={:?} selected={}", p.options, p.selected);
        } else if let Some(p) = props.downcast_ref::<TextAreaProps>() {
            w.text.clone_from(&p.text);
            w.placeholder.clone_from(&p.placeholder);
            w.editable = p.editable;
            w.selectable = p.selectable;
            w.spellcheck = p.spellcheck;
            detail = format!(
                " lines={}..{} editable={} selectable={} spellcheck={}",
                p.min_lines, p.max_lines, p.editable, p.selectable, p.spellcheck
            );
        }
        s.log(format!("realize {kind} #{h}{detail}"));
        s.widgets.insert(h, w);
        MockHandle(h)
    }

    fn update(
        &mut self,
        h: &MockHandle,
        kind: PieceKind,
        patch: &dyn Any,
        anim: Option<&AnimSpec>,
    ) {
        let mut s = self.state.borrow_mut();
        // Ask the installed describers first; the borrow has to end before `widgets` is taken
        // mutably below.
        let described = s.describers.iter().find_map(|d| d(patch));
        let detail;
        // A cover shown or hidden, for the native-behavior mode to report (see `NATIVE_EVENTS`).
        // (node, shown, half)
        let mut cover_shown: Option<(u64, bool, bool)> = None;
        // A zoom applied to a scroll view, reported after the borrow.
        let mut scroll_zoomed: Option<(u64, f64)> = None;
        {
            let w = s.widgets.get_mut(&h.0).expect("update on unknown widget");
            if let Some(ContainerPatch::Fill(fill)) = patch.downcast_ref::<ContainerPatch>() {
                // A color animates from the one shown; a fill appearing or going has no
                // in-between and applies at once.
                let to = solid_fill(fill.as_ref(), &Palette::current());
                w.flights.background = match (w.shown_background(), to) {
                    (Some(shown), Some(to)) => w.fly(AnimProperty::Background, shown, to, anim),
                    _ => None,
                };
            } else if let Some(spec) = anim {
                w.last_anim = Some(*spec);
                w.animations.push(AnimRequest {
                    property: AnimProperty::Other,
                    spec: *spec,
                    at: mock_now(),
                });
            }
            detail = if let Some(p) = patch.downcast_ref::<ImagePatch>() {
                match p {
                    // The probe's `text` is which pixels the view draws, so a test can assert a
                    // source swap landed in the same view (docs/images.md).
                    ImagePatch::Source(s) => {
                        w.text = describe_image_source(s);
                        format!("source={}", w.text)
                    }
                    ImagePatch::Tint(c) => format!("tint={c:?}"),
                }
            } else if let Some(p) = patch.downcast_ref::<LabelPatch>() {
                match p {
                    LabelPatch::Text(t) => {
                        w.text.clone_from(t);
                        format!("text={t:?}")
                    }
                    LabelPatch::Color(c) => {
                        w.text_color = *c;
                        "color".into()
                    }
                    LabelPatch::Font(f) => {
                        w.font = Some(*f);
                        "font".into()
                    }
                    LabelPatch::Runs(text, runs) => {
                        w.text.clone_from(text);
                        w.runs.clone_from(runs);
                        format!("runs={}", runs.len())
                    }
                    LabelPatch::Paragraph(paragraph) => {
                        w.paragraph = *paragraph;
                        format!("paragraph={paragraph:?}")
                    }
                }
            } else if let Some(p) = patch.downcast_ref::<ButtonPatch>() {
                match p {
                    ButtonPatch::Content(c) => {
                        w.button_icon.clone_from(&c.icon);
                        w.button_tint = c.icon_tint;
                        w.text.clone_from(&c.title);
                        format!("content={c:?}")
                    }
                    ButtonPatch::Title(t) => {
                        w.text.clone_from(t);
                        format!("title={t:?}")
                    }
                    ButtonPatch::Enabled(e) => {
                        w.enabled = *e;
                        format!("enabled={e}")
                    }
                    ButtonPatch::Selected(on) => {
                        w.selected = *on;
                        format!("selected={on}")
                    }
                    // Recorded so a walkthrough can see a reactive tint change, but the mock
                    // has no pixels to apply it to.
                    ButtonPatch::Style(s) => format!("style={s:?}"),
                }
            } else if let Some(p) = patch.downcast_ref::<TogglePatch>() {
                match p {
                    TogglePatch::On(v) => {
                        w.flag = *v;
                        format!("on={v}")
                    }
                    TogglePatch::Enabled(e) => {
                        w.enabled = *e;
                        format!("enabled={e}")
                    }
                }
            } else if let Some(p) = patch.downcast_ref::<SliderPatch>() {
                match p {
                    SliderPatch::Value(v) => {
                        w.value = *v;
                        format!("value={v}")
                    }
                    SliderPatch::Enabled(e) => {
                        w.enabled = *e;
                        format!("enabled={e}")
                    }
                }
            } else if let Some(p) = patch.downcast_ref::<TextFieldPatch>() {
                match p {
                    TextFieldPatch::Text { text, from_native } => {
                        if !*from_native {
                            w.text.clone_from(text);
                        }
                        format!("text={text:?} from_native={from_native}")
                    }
                    TextFieldPatch::Placeholder(t) => {
                        w.placeholder.clone_from(t);
                        format!("placeholder={t:?}")
                    }
                    TextFieldPatch::Label(t) => format!("label={t:?}"),
                    TextFieldPatch::Enabled(e) => {
                        w.enabled = *e;
                        format!("enabled={e}")
                    }
                    TextFieldPatch::Select(r) => {
                        let r = r.clamped(&w.text);
                        w.selection = Some(r);
                        format!("select={}..{}", r.start, r.end)
                    }
                }
            } else if let Some(p) = patch.downcast_ref::<CanvasProps>() {
                w.ops.clone_from(&p.ops);
                format!("canvas ops={}", w.ops.len())
            } else if let Some(ProgressPatch::Value(v)) = patch.downcast_ref::<ProgressPatch>() {
                w.flag = v.is_none();
                w.value = v.unwrap_or(0.0);
                format!("value={v:?}")
            } else if let Some(pp) = patch.downcast_ref::<PickerPatch>() {
                let Some(w) = s.widgets.get_mut(&h.0) else {
                    return;
                };
                match pp {
                    PickerPatch::Selected(i) => {
                        w.value = *i as f64;
                        format!("picker.selected {i}")
                    }
                    PickerPatch::Options(opts) => {
                        w.text = opts.join("|");
                        format!("picker.options {opts:?}")
                    }
                    PickerPatch::Enabled(e) => {
                        w.enabled = *e;
                        format!("picker.enabled {e}")
                    }
                }
            } else if let Some(tp) = patch.downcast_ref::<TextAreaPatch>() {
                if let Some(w) = s.widgets.get_mut(&h.0) {
                    match tp {
                        TextAreaPatch::SetText(t) => w.text.clone_from(t),
                        TextAreaPatch::SetEditable(v) => w.editable = *v,
                        TextAreaPatch::SetSelectable(v) => w.selectable = *v,
                        TextAreaPatch::SetSpellCheck(v) => w.spellcheck = *v,
                    }
                }
                format!("textarea.patch {tp:?}")
            } else if let Some(p) = patch.downcast_ref::<ListItemPatch>() {
                match p {
                    ListItemPatch::Title(t) => w.text.clone_from(t),
                    ListItemPatch::Checked(on) => w.flag = *on,
                    _ => {}
                }
                format!("list_item {p:?}")
            } else if let Some(p) = patch.downcast_ref::<NavMenuPatch>() {
                match p {
                    NavMenuPatch::IconProgress(values) => format!("menu icon_progress={values:?}"),
                    NavMenuPatch::BadgeSpinner(rows) => format!("menu badge_spinner={rows:?}"),
                    NavMenuPatch::Selected(sel) => {
                        w.value = sel.map_or(-1.0, |i| i as f64);
                        format!("menu selected={sel:?}")
                    }
                    // Data-driven rows: `text` mirrors the joined labels for tests to assert.
                    NavMenuPatch::Items {
                        items,
                        selected,
                        badges,
                        rows_changed,
                        movable,
                        sorted,
                        ..
                    } => {
                        w.text = items.join("|");
                        w.value = selected.map_or(-1.0, |i| i as f64);
                        let mut line = format!(
                            "menu items={items:?} selected={selected:?} badges={badges:?} \
                             rows_changed={rows_changed:?} movable={movable:?}"
                        );
                        if !sorted.is_empty() {
                            let _ = write!(line, " sorted={sorted:?}");
                        }
                        line
                    }
                }
            } else if let Some(p) = patch.downcast_ref::<NavPatch>() {
                match p {
                    NavPatch::Pushed { title, .. } => {
                        w.text.clone_from(title);
                        w.nav_depth += 1;
                        format!("nav pushed title={title:?}")
                    }
                    NavPatch::Popped => {
                        w.nav_depth = w.nav_depth.saturating_sub(1);
                        "nav popped".into()
                    }
                    NavPatch::Title(t) => {
                        w.text.clone_from(t);
                        format!("nav title={t:?}")
                    }
                    // Probe-visible: tests assert the armed flag round-trips.
                    NavPatch::GuardTop(on) => {
                        w.flag = *on;
                        w.nav_guarded = *on;
                        format!("nav guard={on}")
                    }
                    // The host's presentation after a size-class change. `flag` tracks it the
                    // same way the initial `NavProps` did, so a walkthrough asserting the morph
                    // reads one field either side of it; `presentation` carries which of the
                    // four it actually is, which `flag` cannot say.
                    NavPatch::Presentation(p) => {
                        w.flag = p.is_split();
                        w.presentation = Some(*p);
                        format!("nav presentation={p:?}")
                    }
                    // Resident-page switch (docs/navigation.md). A stacked host never receives
                    // this (it gets `Pushed`/`Popped` instead), so recording it unconditionally
                    // is also what lets a test prove the pieces layer sent the right one.
                    NavPatch::Select(i) => {
                        w.selected_page = Some(*i);
                        w.value = *i as f64;
                        format!("nav select={i}")
                    }
                    // Content-list pane visibility / stack membership (docs/navigation.md).
                    // Logged only: mock answers `Cap::NavContentList` Unsupported, so the pieces
                    // layer composes and these arrive solely in tests that force the cap.
                    NavPatch::ListVisible(v) => format!("nav list visible={v}"),
                    NavPatch::Reorder(order) => format!("nav reorder {order:?}"),
                    NavPatch::ListInStack(v) => format!("nav list in-stack={v}"),
                    // A menu host's back and docking hints (docs/navigation.md). Logged only:
                    // they arrive solely in tests that force `Cap::NavDrawer`.
                    NavPatch::SectionBack(v) => format!("nav section-back={v}"),
                    NavPatch::SidebarYields(v) => format!("nav sidebar-yields={v}"),
                    NavPatch::TitleMode(mode) => {
                        w.nav_title_mode = *mode;
                        format!("nav title-mode={mode:?}")
                    }
                    NavPatch::RowActivated => "nav row-activated".to_string(),
                }
            } else if let Some(p) = patch.downcast_ref::<CoverPatch>() {
                // `flag` records presented-ness (probe-visible). Tests emit the FrameChanged
                // size report and the `CoverHidden` event, as the native surface would.
                match p {
                    CoverPatch::Present {
                        background,
                        dismiss_disabled,
                    } => {
                        w.flag = true;
                        w.background = background.map(Ink::resolved);
                        cover_shown = Some((w.node, true, w.half));
                        format!(
                            "cover present bg={background:?} dismiss_disabled={dismiss_disabled}"
                        )
                    }
                    CoverPatch::DismissDisabled(d) => format!("cover dismiss_disabled={d}"),
                    CoverPatch::Dismiss => {
                        w.flag = false;
                        cover_shown = Some((w.node, false, w.half));
                        "cover dismiss".into()
                    }
                }
            } else if let Some(p) = patch.downcast_ref::<ContainerPatch>() {
                match p {
                    ContainerPatch::Fill(fill) => {
                        w.fill.clone_from(fill);
                        w.background = solid_fill(fill.as_ref(), &Palette::current());
                    }
                    ContainerPatch::Surface(props) => apply_surface(w, props),
                }
                format!(
                    "bg={:?} radius={} border={:?}",
                    w.background, w.corner_radius, w.border
                )
            } else if let Some(ScrollPatch::Zoom { scale, animated }) =
                patch.downcast_ref::<ScrollPatch>()
            {
                // Zoom where the view was realized to zoom, and say so, as a native view does.
                match w.scroll.as_ref().and_then(|p| p.zoom) {
                    Some(range) => {
                        w.zoom = scale.clamp(range.min, range.max);
                        scroll_zoomed = Some((w.node, w.zoom));
                        format!("scroll zoom {} animated={animated}", w.zoom)
                    }
                    None => "scroll zoom ignored".into(),
                }
            } else if let Some(p) = patch.downcast_ref::<ListPatch>() {
                match p {
                    ListPatch::Reload => {
                        viewport_touch(h.0, |_| {});
                        "list reload".into()
                    }
                    ListPatch::Splice(deltas) => {
                        viewport_touch(h.0, |_| {});
                        format!("list splice {deltas:?}")
                    }
                    ListPatch::RowSizeInvalidated { cell, height } => {
                        CELL_HEIGHTS.with(|h| h.borrow_mut().insert(*cell as u64, *height));
                        format!("list row-size-invalidated {height}")
                    }
                    ListPatch::ScrollToEnd => {
                        // Record that the host was asked to follow its last row (probe-visible).
                        w.flag = true;
                        viewport_touch(h.0, |p| p.to_end = true);
                        "list scroll-to-end".into()
                    }
                    ListPatch::ScrollToRow(row) => {
                        let rows = VIEWPORT_ROWS.with(std::cell::Cell::get);
                        viewport_touch(h.0, |p| p.start = row.saturating_sub(rows / 2));
                        format!("list scroll-to-row {row}")
                    }
                    ListPatch::Selected(rows) => format!("list selected {rows:?}"),
                    ListPatch::Editing(on) => format!("list editing {on}"),
                }
            } else if let Some(p) = patch.downcast_ref::<TreePatch>() {
                match p {
                    TreePatch::Reload => {
                        viewport_touch(h.0, |_| {});
                        "tree reload".into()
                    }
                    TreePatch::Expand(tok, on) => {
                        let (tok, on) = (*tok, *on);
                        viewport_touch(h.0, |p| {
                            if on {
                                p.expanded.insert(tok);
                            } else {
                                p.expanded.remove(&tok);
                            }
                        });
                        format!("tree expand {tok} {on}")
                    }
                    TreePatch::Selected(toks) => format!("tree selected {toks:?}"),
                    TreePatch::Reveal(tok) => format!("tree reveal {tok}"),
                }
            } else {
                described.unwrap_or_else(|| "?".into())
            };
        }
        s.log(format!("update {kind} #{} {detail}", h.0));
        if let (Some((node, zoom)), Some(sink)) = (scroll_zoomed, s.sink.clone()) {
            sink(NodeId(node), Event::ScrollZoomed(zoom));
        }
        // What a native cover reports by itself: the size it gave the content, and that the
        // hide transition finished.
        if let (Some((node, shown, half)), Some(sink)) = (cover_shown, s.sink.clone())
            && VIEWPORT_ROWS.with(std::cell::Cell::get) > 0
        {
            let event = if shown {
                // A half sheet is the bottom half of the window (docs/cover.md).
                let mut size = MOCK_WINDOW.with(std::cell::Cell::get);
                if half {
                    size.height = (size.height * 0.5).floor();
                }
                Event::FrameChanged(size)
            } else {
                Event::CoverHidden
            };
            NATIVE_EVENTS.with(|q| q.borrow_mut().push((sink, NodeId(node), event)));
        }
    }

    fn release(&mut self, h: MockHandle) {
        VIEWPORTS.with(|v| v.borrow_mut().remove(&h.0));
        let mut s = self.state.borrow_mut();
        s.widgets.remove(&h.0);
        s.context_menu_providers.remove(&h.0);
        s.button_menus.remove(&h.0);
        s.log(format!("release #{}", h.0));
    }

    fn insert(&mut self, parent: &MockHandle, child: &MockHandle, index: usize) {
        let mut s = self.state.borrow_mut();
        {
            let p = s
                .widgets
                .get_mut(&parent.0)
                .expect("insert into unknown parent");
            let idx = index.min(p.children.len());
            p.children.insert(idx, child.0);
        }
        s.log(format!(
            "insert #{} into #{} at {}",
            child.0, parent.0, index
        ));
    }

    fn remove(&mut self, parent: &MockHandle, child: &MockHandle) {
        let mut s = self.state.borrow_mut();
        {
            let p = s
                .widgets
                .get_mut(&parent.0)
                .expect("remove from unknown parent");
            p.children.retain(|&c| c != child.0);
        }
        s.log(format!("remove #{} from #{}", child.0, parent.0));
    }

    fn move_child(&mut self, parent: &MockHandle, child: &MockHandle, to: usize) {
        let mut s = self.state.borrow_mut();
        {
            let p = s
                .widgets
                .get_mut(&parent.0)
                .expect("move in unknown parent");
            p.children.retain(|&c| c != child.0);
            let idx = to.min(p.children.len());
            p.children.insert(idx, child.0);
        }
        s.log(format!("move #{} in #{} to {}", child.0, parent.0, to));
    }

    fn measure(&mut self, h: &MockHandle, kind: PieceKind, p: Proposal) -> Size {
        let mut s = self.state.borrow_mut();
        s.measure_calls += 1;
        let w = s.widgets.get(&h.0).cloned().unwrap_or_default();
        let size = match kind {
            kinds::LABEL => {
                let scale = w.font.map_or(1.0, |f| font_scale(f.style) * f.scale);
                let s = label_size(&w.text, p, w.flag, scale, &w.paragraph);
                Size::new(s.width.min(p.width.unwrap_or(s.width)), s.height)
            }
            kinds::BUTTON => {
                let t = text_size(&w.text, Proposal::UNCONSTRAINED, false, 1.0);
                Size::new(t.width + 16.0, 24.0)
            }
            kinds::TOGGLE => Size::new(51.0, 31.0),
            kinds::SLIDER | kinds::TEXT_FIELD | kinds::LIST_ITEM => {
                Size::new(p.width.unwrap_or(200.0), 24.0)
            }
            kinds::DIVIDER => Size::new(p.width.unwrap_or(0.0), 1.0),
            kinds::IMAGE => Size::new(32.0, 32.0),
            // Indeterminate spinner is a fixed square; determinate bar fills width.
            kinds::PROGRESS if w.flag => Size::new(20.0, 20.0),
            kinds::PROGRESS => Size::new(p.width.unwrap_or(200.0), 4.0),
            _ => Size::new(p.width.unwrap_or(10.0), p.height.unwrap_or(10.0)),
        };
        s.log(format!(
            "measure {kind} #{} {:?} -> {}",
            h.0,
            p.cache_key(),
            fmt_size(size)
        ));
        size
    }

    /// A synthetic first baseline (docs/baseline.md), modeling the one fact that matters for
    /// the layout math: text sits at different heights inside different widgets. The mock's
    /// line box is 16pt with a 12pt ascent, and a widget that frames its text (a field, a
    /// button) insets it, so a label beside a text field must drop by exactly that inset for
    /// the two to share a line. Widgets with no text report `None`.
    fn first_baseline(&mut self, h: &MockHandle, kind: PieceKind, size: Size) -> Option<f64> {
        const ASCENT: f64 = 12.0;
        let framed_inset = |box_h: f64| (box_h - MOCK_LINE_H) / 2.0 + ASCENT;
        let s = self.state.borrow();
        let w = s.widgets.get(&h.0).cloned().unwrap_or_default();
        match kind {
            kinds::LABEL => (!w.text.is_empty() || size.height > 0.0).then_some(ASCENT),
            kinds::BUTTON | kinds::TEXT_FIELD | kinds::TEXT_AREA => Some(framed_inset(size.height)),
            // No text, so no baseline; these are the children that keep centering.
            _ => None,
        }
    }

    fn set_frame(&mut self, h: &MockHandle, frame: Rect, anim: Option<&AnimSpec>) {
        let mut s = self.state.borrow_mut();
        if let Some(w) = s.widgets.get_mut(&h.0) {
            w.flights.frame = w.fly(AnimProperty::Frame, w.shown_frame(), frame, anim);
            w.frame = frame;
        }
        let a = if anim.is_some() { " animated" } else { "" };
        s.log(format!("set_frame #{} {}{}", h.0, fmt_rect(frame), a));
    }

    fn set_opacity(&mut self, h: &MockHandle, opacity: f64, anim: Option<&AnimSpec>) {
        let mut s = self.state.borrow_mut();
        if let Some(w) = s.widgets.get_mut(&h.0) {
            w.flights.opacity = w.fly(AnimProperty::Opacity, w.shown_opacity(), opacity, anim);
            w.opacity = Some(opacity);
        }
        let a = if anim.is_some() { " animated" } else { "" };
        s.log(format!("set_opacity #{} {:.3}{}", h.0, opacity, a));
    }

    fn set_transform(
        &mut self,
        h: &MockHandle,
        t: day_spec::Transform,
        _size: day_spec::Size,
        anim: Option<&AnimSpec>,
    ) {
        let mut s = self.state.borrow_mut();
        if let Some(w) = s.widgets.get_mut(&h.0) {
            w.flights.transform = w.fly(AnimProperty::Transform, w.shown_transform(), t, anim);
            w.transform = Some(t);
        }
        let a = if anim.is_some() { " animated" } else { "" };
        s.log(format!(
            "set_transform #{} tx={:.1},ty={:.1},sx={:.2},sy={:.2},rot={:.1}{}",
            h.0,
            t.tx,
            t.ty,
            t.sx,
            t.sy,
            t.rotation.degrees(),
            a
        ));
    }

    fn set_layout_direction(
        &mut self,
        h: &MockHandle,
        _kind: PieceKind,
        direction: day_spec::LayoutDirection,
    ) {
        let mut s = self.state.borrow_mut();
        if let Some(w) = s.widgets.get_mut(&h.0) {
            w.direction = Some(direction);
        }
        s.log(format!("set_layout_direction #{} {direction:?}", h.0));
    }

    fn set_selectable(&mut self, h: &MockHandle, selectable: bool) -> Option<MockHandle> {
        let mut s = self.state.borrow_mut();
        if let Some(w) = s.widgets.get_mut(&h.0) {
            w.selectable = selectable;
        }
        s.log(format!("set_selectable #{} {}", h.0, selectable));
        None
    }

    fn set_input_traits(
        &mut self,
        h: &MockHandle,
        traits: &day_spec::InputTraits,
    ) -> Option<MockHandle> {
        let mut s = self.state.borrow_mut();
        s.log(format!(
            "set_input_traits #{} secure={} read_only={} purpose={:?} submit={:?} max={:?}",
            h.0,
            traits.secure,
            traits.read_only,
            traits.purpose,
            traits.submit_label,
            traits.max_length
        ));
        let was_secure = s
            .widgets
            .get(&h.0)
            .and_then(|w| w.input_traits.as_ref())
            .is_some_and(|t| t.secure);
        if s.secure_class_swap && was_secure != traits.secure {
            // The class-swap toolkits: a new widget carries the old one's state and takes its
            // place among the parent's children; the old handle is gone.
            let mut w = s.widgets.remove(&h.0)?;
            w.input_traits = Some(traits.clone());
            s.next += 1;
            let new = s.next;
            for parent in s.widgets.values_mut() {
                for child in parent.children.iter_mut().filter(|c| **c == h.0) {
                    *child = new;
                }
            }
            s.widgets.insert(new, w);
            s.log(format!("swap #{} for #{}", h.0, new));
            return Some(MockHandle(new));
        }
        if let Some(w) = s.widgets.get_mut(&h.0) {
            w.input_traits = Some(traits.clone());
        }
        None
    }

    fn set_cursor(&mut self, h: &MockHandle, cursor: day_spec::Cursor) {
        let mut s = self.state.borrow_mut();
        if let Some(w) = s.widgets.get_mut(&h.0) {
            w.cursor = Some(cursor.clone());
        }
        s.log(format!("set_cursor #{} {}", h.0, cursor.css_name()));
    }

    fn scroll_bar_inset(&mut self, _h: &MockHandle, _vertical: bool) -> f64 {
        self.state.borrow().scroll_bar_inset
    }

    fn set_scroll_content(&mut self, h: &MockHandle, content: Size) {
        let mut s = self.state.borrow_mut();
        if let Some(w) = s.widgets.get_mut(&h.0) {
            w.scroll_content = content;
        }
        s.log(format!("set_scroll_content #{} {}", h.0, fmt_size(content)));
    }

    fn scroll_to(&mut self, h: &MockHandle, target: Rect, _animated: bool) {
        let mut s = self.state.borrow_mut();
        let (mut track, mut node) = (false, 0);
        if let Some(w) = s.widgets.get_mut(&h.0) {
            // Minimal scroll that makes `target` (content space) visible, clamped to range.
            let (vw, vh) = (w.frame.size.width, w.frame.size.height);
            let (cw, ch) = (w.scroll_content.width, w.scroll_content.height);
            let clamp = |cur: f64, lo: f64, hi_edge: f64, view: f64, content: f64| -> f64 {
                let mut o = cur;
                if hi_edge > o + view {
                    o = hi_edge - view;
                }
                if lo < o {
                    o = lo;
                }
                o.clamp(0.0, (content - view).max(0.0))
            };
            let o = w.scroll_offset;
            track = w.scroll.as_ref().is_some_and(|p| p.track_offset);
            node = w.node;
            w.scroll_offset = Point::new(
                clamp(
                    o.x,
                    target.origin.x,
                    target.origin.x + target.size.width,
                    vw,
                    cw,
                ),
                clamp(
                    o.y,
                    target.origin.y,
                    target.origin.y + target.size.height,
                    vh,
                    ch,
                ),
            );
        }
        s.log(format!("scroll_to #{} {}", h.0, fmt_rect(target)));
        // A native scroll view reports the offset a programmatic scroll leaves it at.
        if track && let Some(sink) = s.sink.clone() {
            let at = s.widgets.get(&h.0).map_or(Point::ZERO, |w| w.scroll_offset);
            sink(NodeId(node), Event::ScrollChanged(at));
        }
    }

    fn list_scroll(&mut self, h: &MockHandle, to: ListScroll) -> bool {
        let rows = VIEWPORT_ROWS.with(std::cell::Cell::get);
        let mut s = self.state.borrow_mut();
        let line = match to.row {
            None => {
                // Record that the host was asked to follow its end (probe-visible).
                if let Some(w) = s.widgets.get_mut(&h.0) {
                    w.flag = true;
                }
                viewport_touch(h.0, |p| p.to_end = true);
                format!("list scroll-to-end animated={}", to.animated)
            }
            Some(row) => {
                viewport_touch(h.0, |p| {
                    p.start = match to.align {
                        RowAlign::Start => row,
                        RowAlign::Center => row.saturating_sub(rows / 2),
                        RowAlign::End => (row + 1).saturating_sub(rows),
                        // The least movement that shows the row.
                        RowAlign::Nearest if row < p.start => row,
                        RowAlign::Nearest if row >= p.start + rows => {
                            (row + 1).saturating_sub(rows)
                        }
                        RowAlign::Nearest => p.start,
                    };
                });
                format!(
                    "list scroll-to-row {row} align={:?} animated={}",
                    to.align, to.animated
                )
            }
        };
        s.log(format!("update {} #{} {line}", kinds::LIST, h.0));
        true
    }

    fn scroll_offset(&mut self, h: &MockHandle) -> Point {
        self.state
            .borrow()
            .widgets
            .get(&h.0)
            .map_or(Point::ZERO, |w| w.scroll_offset)
    }

    fn enable_gesture(&mut self, h: &MockHandle, _node: NodeId, kind: GestureKind) {
        self.state
            .borrow_mut()
            .log(format!("enable_gesture #{} {:?}", h.0, kind));
    }

    fn set_hit_slop(&mut self, h: &MockHandle, _node: NodeId, slop: day_spec::Insets) {
        let mut s = self.state.borrow_mut();
        if let Some(w) = s.widgets.get_mut(&h.0) {
            w.hit_slop = slop;
        }
        s.log(format!(
            "set_hit_slop #{} {},{},{},{}",
            h.0, slop.top, slop.leading, slop.bottom, slop.trailing
        ));
    }

    fn set_drag_axis(&mut self, h: &MockHandle, _node: NodeId, axis: Option<day_spec::DragAxis>) {
        let mut s = self.state.borrow_mut();
        if let Some(w) = s.widgets.get_mut(&h.0) {
            w.drag_axis = axis;
        }
        s.log(format!("set_drag_axis #{} {axis:?}", h.0));
    }

    fn set_subtree_enabled(&mut self, h: &MockHandle, _node: NodeId, enabled: bool) {
        let mut s = self.state.borrow_mut();
        if enabled {
            s.disabled_roots.remove(&h.0);
        } else {
            s.disabled_roots.insert(h.0);
        }
        s.log(format!("set_subtree_enabled #{} {enabled}", h.0));
    }

    fn set_focusable(&mut self, h: &MockHandle, _node: NodeId, focusable: bool) {
        let mut s = self.state.borrow_mut();
        if let Some(w) = s.widgets.get_mut(&h.0) {
            w.focusable = focusable;
        }
        s.log(format!("set_focusable #{} {focusable}", h.0));
    }

    fn focus(&mut self, h: &MockHandle, node: NodeId, focused: bool) {
        let (sink, lost) = {
            let mut st = self.state.borrow_mut();
            st.log(format!("focus #{} {}", h.0, focused));
            if let Some(w) = st.widgets.get_mut(&h.0) {
                w.focused = focused;
            }
            // One widget holds the keyboard: focusing another takes it from the last one.
            let lost = match st.focus_holder {
                Some((handle, holder)) if focused && handle != h.0 => {
                    if let Some(w) = st.widgets.get_mut(&handle) {
                        w.focused = false;
                    }
                    Some(holder)
                }
                _ => None,
            };
            if focused {
                st.focus_holder = Some((h.0, node));
            } else if st.focus_holder.is_some_and(|(handle, _)| handle == h.0) {
                st.focus_holder = None;
            }
            (st.sink.clone(), lost)
        };
        // A native toolkit reports the focus it was given back as an event, which is what
        // day-core's probe mirrors (docs/focus.md); the mock does the same, after the borrow:
        // the loss on the widget that had it, then the gain.
        if let Some(sink) = sink {
            if let Some(holder) = lost {
                sink(holder, Event::FocusChanged(false));
            }
            sink(node, Event::FocusChanged(focused));
        }
    }

    fn set_event_sink(&mut self, sink: EventSink) {
        self.state.borrow_mut().sink = Some(Rc::from(sink));
    }

    fn attach_tree(&mut self, host: &MockHandle, source: day_spec::TreeSource) {
        if VIEWPORT_ROWS.with(std::cell::Cell::get) > 0 {
            let (children_len, child_token) =
                (source.children_len.clone(), source.child_token.clone());
            // Depth first, into the disclosed rows only: the order a native tree shows.
            let visible = move |open: &std::collections::HashSet<u64>| {
                fn walk(
                    parent: Option<u64>,
                    open: &std::collections::HashSet<u64>,
                    len: &dyn Fn(Option<u64>) -> usize,
                    tok: &dyn Fn(Option<u64>, usize) -> u64,
                    out: &mut Vec<u64>,
                ) {
                    for i in 0..len(parent) {
                        let t = tok(parent, i);
                        out.push(t);
                        if open.contains(&t) {
                            walk(Some(t), open, len, tok, out);
                        }
                    }
                }
                let mut out = Vec::new();
                walk(None, open, &*children_len, &*child_token, &mut out);
                out
            };
            VIEWPORTS.with(|v| {
                v.borrow_mut().insert(
                    host.0,
                    Viewport {
                        visible: Rc::new(visible),
                        bind_row: source.bind_row.clone(),
                        recycle: source.recycle.clone(),
                        cell_height: None,
                        report: None,
                        expanded: std::collections::HashSet::default(),
                        start: 0,
                        to_end: false,
                        bound: 0,
                        dirty: true,
                    },
                )
            });
        }
        let mut s = self.state.borrow_mut();
        s.tree_sources.insert(host.0, source);
        s.log(format!("attach_tree #{}", host.0));
    }

    fn attach_list(&mut self, host: &MockHandle, source: ListSource) {
        if VIEWPORT_ROWS.with(std::cell::Cell::get) > 0 {
            VIEWPORTS.with(|v| {
                v.borrow_mut().insert(
                    host.0,
                    Viewport {
                        visible: {
                            let len = source.len.clone();
                            Rc::new(move |_| (0..len() as u64).collect())
                        },
                        bind_row: {
                            let bind = source.bind_row.clone();
                            Rc::new(move |row, cell| bind(row as usize, cell))
                        },
                        recycle: source.recycle.clone(),
                        cell_height: Some(source.cell_height.clone()),
                        report: source.viewport.clone(),
                        expanded: std::collections::HashSet::default(),
                        start: 0,
                        to_end: false,
                        bound: 0,
                        dirty: true,
                    },
                )
            });
        }
        let mut s = self.state.borrow_mut();
        s.list_sources.insert(host.0, source);
        s.log(format!("attach_list #{}", host.0));
    }

    fn set_section_separators(&mut self, section: &MockHandle, rules: &[day_spec::Rect]) {
        if let Some(card) = self.state.borrow_mut().widgets.get_mut(&section.0) {
            card.section_rules = rules.to_vec();
            card.section_separators = rules.iter().map(|rule| rule.origin.y).collect();
        }
    }

    fn style_list_cell(
        &mut self,
        cell: &MockHandle,
        navigate: bool,
        background: Option<day_spec::Ink>,
    ) {
        if let Some(row) = self.state.borrow_mut().widgets.get_mut(&cell.0) {
            row.row_navigates = navigate;
            row.row_background = background;
        }
    }
    fn align_list_separator(&mut self, cell: &MockHandle, target: Option<&MockHandle>) {
        if let Some(row) = self.state.borrow_mut().widgets.get_mut(&cell.0) {
            row.separator_target = target.copied();
        }
    }
    fn adopt(&mut self, raw: RawHandle) -> MockHandle {
        // A recycling list's cell: register a container widget so row content can attach to it.
        let h = raw as u64;
        let mut s = self.state.borrow_mut();
        s.widgets.entry(h).or_insert_with(|| MockWidget {
            kind: kinds::LIST_CELL,
            node: h,
            enabled: true,
            ..Default::default()
        });
        MockHandle(h)
    }

    fn reduce_motion(&mut self) -> bool {
        self.state.borrow().reduce_motion
    }
    fn text_scale(&mut self, _style: Font) -> f64 {
        self.state.borrow().text_scale.unwrap_or(1.0)
    }

    fn announce(&mut self, text: &str, urgent: bool) {
        let mut s = self.state.borrow_mut();
        s.announcements.push((text.to_string(), urgent));
        s.log(format!("announce {text:?} urgent={urgent}"));
    }

    fn set_tooltip(&mut self, h: &MockHandle, text: &str) {
        self.state
            .borrow_mut()
            .log(format!("tooltip #{} {text:?}", h.0));
    }

    fn needs_touch_tooltip(&self) -> bool {
        self.state.borrow().touch_tooltips
    }
    fn open_popover(
        &mut self,
        anchor: &MockHandle,
        content: &MockHandle,
        size: Size,
        _id: NodeId,
    ) -> bool {
        self.state
            .borrow_mut()
            .log(format!("popover #{} -> #{} {size:?}", anchor.0, content.0));
        true
    }
    fn resize_popover(&mut self, content: &MockHandle, size: Size) {
        self.state
            .borrow_mut()
            .log(format!("resize popover #{} {size:?}", content.0));
    }
    fn close_popover(&mut self, content: &MockHandle) {
        self.state
            .borrow_mut()
            .log(format!("close popover #{}", content.0));
    }
    fn show_toast(&mut self, host: &MockHandle, text: &str) {
        self.state
            .borrow_mut()
            .log(format!("toast #{} {text:?}", host.0));
    }
    fn set_a11y(&mut self, h: &MockHandle, a11y: &A11yProps) {
        let mut s = self.state.borrow_mut();
        if let Some(w) = s.widgets.get_mut(&h.0) {
            w.a11y = a11y.clone();
        }
        s.log(format!("a11y #{} id={:?}", h.0, a11y.identifier));
    }

    // --- raster images (docs/images.md) --------------------------------------------------
    //
    // The mock "decodes" without pixels: it reads the format from the magic numbers and invents
    // a size, which is what a test needs to assert against. Undecodable bytes answer
    // `ImageError::Decode`, so the failure path is exercised too.

    fn decode_image(&mut self, req: u64, id: day_spec::BitmapId, bytes: &[u8]) {
        let format = day_spec::ImageFormat::sniff(bytes);
        let mut s = self.state.borrow_mut();
        s.log(format!(
            "decode_image #{} {} bytes {:?}",
            id.0,
            bytes.len(),
            format
        ));
        let event = match format {
            Some(format) => {
                let info = day_spec::BitmapInfo {
                    // A deterministic synthetic size a test can predict, in the same spirit as
                    // the mock's synthetic text metrics.
                    pixels: Size::new(MOCK_IMAGE_W, MOCK_IMAGE_H),
                    scale: 1.0,
                    format: Some(format),
                    has_alpha: format == day_spec::ImageFormat::Png,
                };
                s.bitmaps.insert(id.0, info);
                Event::ImageDecoded {
                    req,
                    result: Ok(info),
                }
            }
            None => Event::ImageDecoded {
                req,
                result: Err(day_spec::ImageError::Decode),
            },
        };
        drop(s);
        self.raise(event);
    }

    fn image_info(&mut self, id: day_spec::BitmapId) -> Option<day_spec::BitmapInfo> {
        self.state.borrow().bitmaps.get(&id.0).copied()
    }

    fn encode_image(&mut self, req: u64, id: day_spec::BitmapId, spec: &day_spec::EncodeSpec) {
        let mut s = self.state.borrow_mut();
        s.log(format!("encode_image #{} {:?}", id.0, spec.format));
        let known = s.bitmaps.contains_key(&id.0);
        let result = if !known {
            Err(day_spec::ImageError::Gone)
        } else if !MOCK_ENCODE_FORMATS.contains(&spec.format) {
            Err(day_spec::ImageError::Encode)
        } else {
            // A recognizable stand-in, not real pixels: the format's magic number, so a test
            // can assert what came back round-trips through `ImageFormat::sniff`.
            Ok(match spec.format {
                day_spec::ImageFormat::Jpeg => vec![0xff, 0xd8, 0xff, 0xe0],
                _ => vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a],
            })
        };
        drop(s);
        self.raise(Event::ImageEncoded { req, result });
    }

    fn encode_formats(&mut self) -> Vec<day_spec::ImageFormat> {
        MOCK_ENCODE_FORMATS.to_vec()
    }

    fn release_image(&mut self, id: day_spec::BitmapId) {
        let mut s = self.state.borrow_mut();
        s.bitmaps.remove(&id.0);
        s.log(format!("release_image #{}", id.0));
    }

    /// No pixels, like a decode: the bitmap's facts are the size and scale asked for, which is
    /// what a test asserts against, and it joins the table `encode_image` reads.
    fn render_bitmap(
        &mut self,
        req: u64,
        id: day_spec::BitmapId,
        ops: &[DrawOp],
        size: Size,
        scale: f64,
    ) {
        let (w, h) = day_spec::export_pixels(size, scale);
        let info = day_spec::BitmapInfo {
            pixels: Size::new(f64::from(w), f64::from(h)),
            scale,
            format: None,
            has_alpha: true,
        };
        let mut s = self.state.borrow_mut();
        s.log(format!(
            "render_bitmap #{} {} ops {} @{scale}",
            id.0,
            ops.len(),
            fmt_size(size)
        ));
        s.bitmaps.insert(id.0, info);
        drop(s);
        self.raise(Event::BitmapRendered {
            req,
            result: Ok(info),
        });
    }

    fn replay(&mut self, h: &MockHandle, ops: &[DrawOp], size: Size) {
        let mut s = self.state.borrow_mut();
        if let Some(w) = s.widgets.get_mut(&h.0) {
            w.ops = ops.to_vec();
        }
        s.log(format!(
            "replay #{} {} ops in {}",
            h.0,
            ops.len(),
            fmt_size(size)
        ));
    }

    /// A deterministic list a test can assert on: "Day Sans" in four faces and "Day Mono" in one.
    fn font_families(&mut self) -> Vec<day_spec::FontFamilyInfo> {
        use day_spec::FontWeight::{Bold, Regular};
        self.state.borrow_mut().log("font_families".to_string());
        let face = |name: &str, weight: day_spec::FontWeight, italic: bool| day_spec::FontFace {
            name: name.to_string(),
            weight,
            italic,
        };
        vec![
            day_spec::FontFamilyInfo {
                family: "Day Sans".to_string(),
                faces: vec![
                    face("Regular", Regular, false),
                    face("Bold", Bold, false),
                    face("Italic", Regular, true),
                    face("Bold Italic", Bold, true),
                ],
            },
            day_spec::FontFamilyInfo {
                family: "Day Mono".to_string(),
                faces: vec![face("Regular", Regular, false)],
            },
        ]
    }

    /// The same formula as `TextMetrics::approximate`, so a test can predict a frame.
    fn measure_text(
        &mut self,
        text: &str,
        size: f64,
        _font: &day_spec::CanvasFont,
    ) -> Option<day_spec::TextMetrics> {
        self.state
            .borrow_mut()
            .log(format!("measure_text {text:?} {size}"));
        Some(day_spec::TextMetrics::approximate(text, size))
    }

    fn snapshot_window(&mut self) -> Result<Vec<u8>, String> {
        Ok(vec![0x89, b'P', b'N', b'G'])
    }

    fn fit_window(&mut self, host: &MockHandle, size: Size) {
        let mut st = self.state.borrow_mut();
        if let Some(w) = st.windows.iter_mut().find(|w| w.handle == host.0) {
            w.fit_size = Some(size);
            w.size = size;
        }
        st.log(format!("fit_window {} {size:?}", host.0));
    }

    fn native_window_tabs(&self) -> bool {
        self.state.borrow().native_window_tabs
    }
    fn native_document_tabs(&self) -> bool {
        true
    }
    fn group_windows(&mut self, hosts: &[MockHandle]) {
        let mut state = self.state.borrow_mut();
        let ids: Vec<_> = hosts
            .iter()
            .filter_map(|h| {
                state
                    .windows
                    .iter()
                    .find(|w| w.handle == h.0 && w.open)
                    .map(|w| w.node)
            })
            .collect();
        for group in &mut state.window_tab_groups {
            group.retain(|id| !ids.contains(id));
        }
        state.window_tab_groups.retain(|group| !group.is_empty());
        if !ids.is_empty() {
            state.window_tab_groups.push(ids);
        }
        state.log(format!("group_windows {hosts:?}"));
    }
    fn window_tab_order(&self, host: &MockHandle) -> Vec<NodeId> {
        let state = self.state.borrow();
        let Some(window) = state.windows.iter().find(|w| w.handle == host.0 && w.open) else {
            return Vec::new();
        };
        state
            .window_tab_groups
            .iter()
            .find(|group| group.contains(&window.node))
            .map_or_default(|group| {
                group
                    .iter()
                    .copied()
                    .filter(|id| state.windows.iter().any(|w| w.node == *id && w.open))
                    .collect()
            })
    }
    fn open_window(
        &mut self,
        id: NodeId,
        options: &day_spec::WindowOptions,
        kind: day_spec::WindowKind,
    ) -> day_spec::WindowOpenReply<MockHandle> {
        let kind_s = match kind {
            day_spec::WindowKind::Normal => "normal",
            day_spec::WindowKind::Preferences => "preferences",
            day_spec::WindowKind::About => "about",
        };
        let mut s = self.state.borrow_mut();
        if s.no_multi_window {
            s.log(format!("open_window unsupported kind={kind_s}"));
            return day_spec::WindowOpenReply::Unsupported;
        }
        if s.pending_windows {
            s.log(format!("open_window pending {:?} kind={kind_s}", id.0));
            s.pending_opens
                .push((id, options.title.clone(), kind_s.into()));
            return day_spec::WindowOpenReply::Pending;
        }
        s.next += 1;
        let h = s.next;
        s.widgets.insert(
            h,
            MockWidget {
                kind: kinds::CONTAINER,
                node: id.0,
                enabled: true,
                ..Default::default()
            },
        );
        s.windows.push(MockWindow {
            handle: h,
            node: id,
            title: options.title.clone(),
            size: options.size,
            kind: kind_s.into(),
            tabbing: options.tabbing.clone(),
            open: true,
            focused: false,
            fit_size: None,
        });
        s.log(format!(
            "open_window #{h} {:?} {} kind={kind_s}",
            options.title,
            fmt_size(options.size)
        ));
        day_spec::WindowOpenReply::Open(MockHandle(h))
    }

    fn quit_app(&mut self) {
        // Recorded rather than acted on: a test asserts the close policy reached the platform
        // exit, and the harness has no process to end (docs/windows.md).
        self.state.borrow_mut().log("quit_app".to_string());
    }

    fn close_window(&mut self, host: &MockHandle) {
        // Model the native round-trip: mark closed, then confirm through the sink with
        // `WindowClosed`; day-core tears down when the (queued) event drains.
        let mut s = self.state.borrow_mut();
        let Some(w) = s.windows.iter_mut().find(|w| w.handle == host.0 && w.open) else {
            return;
        };
        let node = w.node;
        s.log(format!("close_window #{}", host.0));
        if s.defer_window_close {
            return;
        }
        s.windows.iter_mut().find(|w| w.node == node).unwrap().open = false;
        let sink = s.sink.clone();
        drop(s);
        if let Some(sink) = sink {
            sink(node, Event::WindowClosed);
        }
    }

    fn focus_window(&mut self, host: &MockHandle) {
        let mut s = self.state.borrow_mut();
        let Some(node) = s
            .windows
            .iter()
            .find(|w| w.handle == host.0 && w.open)
            .map(|w| w.node)
        else {
            return;
        };
        let prev = s.windows.iter().find(|w| w.focused).map(|w| w.node);
        for w in &mut s.windows {
            w.focused = w.handle == host.0;
        }
        s.log(format!("focus_window #{}", host.0));
        let sink = s.sink.clone();
        drop(s);
        if let Some(sink) = sink {
            if let Some(p) = prev
                && p != node
            {
                sink(p, Event::WindowFocused(false));
            }
            sink(node, Event::WindowFocused(true));
        }
    }

    fn set_window_title(&mut self, host: &MockHandle, title: &str) {
        let mut s = self.state.borrow_mut();
        if let Some(w) = s.windows.iter_mut().find(|w| w.handle == host.0) {
            w.title = title.to_string();
        }
        s.log(format!("set_window_title #{} {title:?}", host.0));
    }

    fn snapshot_window_of(&mut self, host: &MockHandle) -> Result<Vec<u8>, String> {
        // Distinguishable from the primary snapshot so the dayscript `window:` routing is
        // assertable.
        Ok(vec![0x89, b'P', b'N', b'G', host.0 as u8])
    }

    fn present(&mut self, req: u64, spec: &day_spec::present::PresentSpec) {
        // No native UI; day-core's `PENDING` registry holds the spec. Log for op-log asserts;
        // tests answer via day_core::respond_presentation / pending_presentation.
        self.state
            .borrow_mut()
            .log(format!("present req={req} title={:?}", spec.title()));
    }

    fn dismiss(&mut self, req: u64) {
        self.state.borrow_mut().log(format!("dismiss req={req}"));
    }

    fn share_support(&self) -> day_spec::Support {
        day_spec::Support::Native
    }

    fn share(&mut self, spec: &day_spec::share::ShareSpec, anchor: Option<&Self::Handle>) -> bool {
        // No chooser to show; record it so a test can read the request and choose an action
        // (`MockProbe::choose_share_action`).
        let anchor = anchor.map(|h| h.0);
        self.state.borrow_mut().shares.push((spec.clone(), anchor));
        true
    }

    fn open_url(&mut self, url: &str) {
        // No browser to launch; record it so op-log assertions can verify a `link` fired.
        self.state.borrow_mut().log(format!("open_url {url}"));
    }

    fn defer_system_gestures(&mut self, edges: day_spec::Edges) {
        // No system gestures to defer; record the union (docs/cover.md) for op-log asserts.
        self.state
            .borrow_mut()
            .log(format!("defer_system_gestures edges={:#06b}", edges.0));
    }

    fn set_status_bar_hidden(&mut self, hidden: bool) {
        // No status bar; record the union (docs/cover.md) for op-log asserts.
        self.state
            .borrow_mut()
            .log(format!("set_status_bar_hidden {hidden}"));
    }

    // The remaining duties, implemented observably so mock stays a complete conformance probe
    // (a duty a piece exercises must never vanish into a trait default here).

    fn edit_toolbar(&mut self, _h: &MockHandle, ops: &[day_spec::ToolbarOp]) -> bool {
        let mut s = self.state.borrow_mut();
        if s.decline_toolbar_edits {
            return false;
        }
        for op in ops {
            s.toolbar.apply(op);
        }
        s.toolbar_edits.push(ops.to_vec());
        s.log(format!("edit_toolbar [{} ops]", ops.len()));
        true
    }

    fn update_toolbar(&mut self, _h: &MockHandle, patch: &day_spec::ToolbarPatch) {
        let mut s = self.state.borrow_mut();
        s.toolbar.patch(patch);
        s.toolbar_patches.push(patch.clone());
    }

    fn set_app_menu(&mut self, items: &[day_spec::MenuItem]) {
        let mut s = self.state.borrow_mut();
        s.app_menu = items.iter().map(menu_title).collect();
        s.log(format!("set_app_menu [{} items]", items.len()));
    }

    fn set_status_items(&mut self, items: &[day_spec::StatusItemSpec]) {
        let mut s = self.state.borrow_mut();
        s.status_items = items.to_vec();
        s.log(format!("set_status_items [{} items]", items.len()));
    }

    fn set_app_progress(&mut self, progress: day_spec::AppProgress) {
        let mut s = self.state.borrow_mut();
        s.app_progress = progress;
        s.log(format!("set_app_progress {progress:?}"));
    }

    fn set_dock_visible(&mut self, visible: bool) {
        let mut s = self.state.borrow_mut();
        s.dock_visible = Some(visible);
        s.log(format!("set_dock_visible {visible}"));
    }

    fn set_keep_running(&mut self, keep: bool) {
        let mut s = self.state.borrow_mut();
        s.keep_running = keep;
        s.log(format!("set_keep_running {keep}"));
    }

    fn monitors(&self) -> Vec<day_spec::Monitor> {
        // One fixed display, so placement arithmetic is testable headless.
        let frame = day_spec::Rect::new(0.0, 0.0, 1440.0, 900.0);
        vec![day_spec::Monitor {
            id: "mock-0".into(),
            name: "Mock Display".into(),
            frame,
            work_area: day_spec::Rect::new(0.0, 25.0, 1440.0, 875.0),
            scale: 2.0,
            primary: true,
        }]
    }

    fn window_frame(&self, host: &MockHandle) -> Option<day_spec::Rect> {
        // The last `Frame` change applied to this window, as a platform would report it back.
        let s = self.state.borrow();
        s.window_changes.iter().rev().find_map(|(h, c)| match c {
            day_spec::WindowChange::Frame {
                origin: Some(o),
                size: Some(z),
            } if *h == host.0 => Some(day_spec::Rect::new(o.x, o.y, z.width, z.height)),
            _ => None,
        })
    }

    fn origin_in_window(&self, view: &MockHandle) -> Option<day_spec::Point> {
        self.state.borrow().origins.get(&view.0).copied()
    }

    fn set_launcher_shortcuts(&mut self, shortcuts: &[day_spec::LauncherShortcut]) {
        let mut s = self.state.borrow_mut();
        s.launcher_shortcuts = shortcuts.to_vec();
        s.log(format!(
            "set_launcher_shortcuts [{} items]",
            shortcuts.len()
        ));
    }

    fn set_drag_region(&mut self, h: &MockHandle, drag: bool) {
        let mut s = self.state.borrow_mut();
        if drag {
            s.drag_regions.insert(h.0);
        } else {
            s.drag_regions.remove(&h.0);
        }
        s.log(format!("set_drag_region #{} {drag}", h.0));
    }

    fn set_dock_menu(&mut self, items: &[day_spec::MenuItem]) {
        let mut s = self.state.borrow_mut();
        s.dock_menu = items.iter().map(menu_title).collect();
        s.log(format!("set_dock_menu [{} items]", items.len()));
    }

    fn apply_window(&mut self, host: &MockHandle, change: &day_spec::WindowChange) {
        // Model the platform: record the request, and for a state change complete it and report
        // the outcome the way a real window does, through `WindowStateChanged` on the window's
        // own node (the primary's goes to `WINDOW_NODE`, as AppKit's does).
        let mut s = self.state.borrow_mut();
        s.log(format!("apply_window #{} {change:?}", host.0));
        s.window_changes.push((host.0, change.clone()));
        let day_spec::WindowChange::State(state) = change else {
            return;
        };
        if s.decline_window_states {
            return;
        }
        s.window_states.insert(host.0, *state);
        let node = s
            .windows
            .iter()
            .find(|w| w.handle == host.0)
            .map_or(day_spec::WINDOW_NODE, |w| w.node);
        let sink = s.sink.clone();
        drop(s);
        if let Some(sink) = sink {
            sink(node, Event::WindowStateChanged(*state));
        }
    }

    fn set_context_menu(&mut self, h: &MockHandle, _node: NodeId, items: &[day_spec::MenuItem]) {
        let mut s = self.state.borrow_mut();
        if items.is_empty() {
            s.context_menus.remove(&h.0);
        } else {
            s.context_menus
                .insert(h.0, items.iter().map(menu_title).collect());
        }
        s.log(format!("set_context_menu #{} [{} items]", h.0, items.len()));
    }

    fn set_context_menu_fn(&mut self, h: &MockHandle, _node: NodeId, f: day_spec::ContextMenuFn) {
        self.state
            .borrow_mut()
            .context_menu_providers
            .insert(h.0, f);
    }

    fn set_button_menu(&mut self, h: &MockHandle, _node: NodeId, f: day_spec::ContextMenuFn) {
        let mut s = self.state.borrow_mut();
        s.button_menus.insert(h.0, f);
        s.log(format!("set_button_menu #{}", h.0));
    }

    fn supports_lifecycle(&self, _phase: day_spec::Lifecycle) -> bool {
        // Headless CI stands in for every platform: claim the full lifecycle so tests can
        // exercise mobile-only phases (day-core synthesizes delivery).
        true
    }

    fn read_native(&self, h: &MockHandle) -> day_spec::NativeSnapshot {
        // Echo what the setters recorded, so `a11y_audit` and `assert_native` diff cleanly
        // against expectations: the mock's "native" state is its widget record.
        let s = self.state.borrow();
        let Some(w) = s.widgets.get(&h.0) else {
            return day_spec::NativeSnapshot::default();
        };
        let kind = w.kind;
        let texty = matches!(
            kind,
            "day.label" | "day.button" | "day.text_field" | "day.text_area"
        );
        // A picker shows its selected option; the mock keeps the options `|`-joined.
        let picked = (kind == "day.picker")
            .then(|| w.text.split('|').nth(w.value as usize).map(str::to_owned))
            .flatten();
        day_spec::NativeSnapshot {
            found: true,
            role: w.a11y.role,
            label: w.a11y.label.clone(),
            value: w.a11y.value.clone(),
            identifier: w.a11y.identifier.clone(),
            text: texty.then(|| w.text.clone()).or(picked),
            number: matches!(kind, "day.slider" | "day.progress").then_some(w.value),
            // A toggle's state, or a button's selected state.
            checked: match kind {
                "day.toggle" => Some(w.flag),
                "day.button" => Some(w.selected),
                _ => None,
            },
            enabled: Some(w.enabled && !under_disabled_root(&s, h.0)),
            visible: None,
            frame: Some(window_frame(&s, h.0)),
        }
    }

    fn read_displayed(&self, h: &MockHandle) -> day_spec::Displayed {
        // The mock's animator is the `AnimSpec` contract itself, sampled at the mock's clock.
        let s = self.state.borrow();
        let Some(w) = s.widgets.get(&h.0) else {
            return day_spec::Displayed::default();
        };
        let (shown, model) = (w.shown_frame(), w.frame);
        let mut frame = window_frame(&s, h.0);
        frame.origin.x += shown.origin.x - model.origin.x;
        frame.origin.y += shown.origin.y - model.origin.y;
        frame.size = shown.size;
        let t = w.shown_transform();
        day_spec::Displayed {
            opacity: Some(w.shown_opacity()),
            frame: Some(frame),
            translation: Some(Point::new(t.tx, t.ty)),
            background: w.shown_background(),
        }
    }

    fn set_system_back(&mut self, armed: bool) {
        let mut s = self.state.borrow_mut();
        s.system_back = armed;
        s.log(format!("system_back armed={armed}"));
    }

    /// Android's back dispatcher, in its order: the topmost presented cover's callback, then a
    /// nav host with a page above its root (asking Day when guarded, else popping natively and
    /// reporting it), then the app's own system-back callback while day-core arms it. With
    /// none of them, the press would leave the app: `false`.
    fn native_back(&mut self) -> bool {
        let target = {
            let mut s = self.state.borrow_mut();
            let Some(sink) = s.sink.clone() else {
                return false;
            };
            let cover = s
                .widgets
                .values()
                .filter(|w| w.kind == kinds::COVER && w.flag)
                .map(|w| w.node)
                .max();
            let host = s
                .widgets
                .iter()
                .filter(|(_, w)| w.nav_depth > 0)
                .max_by_key(|(_, w)| w.node)
                .map(|(h, _)| *h);
            let target = if let Some(node) = cover {
                Some((
                    NodeId(node),
                    Event::NavBack {
                        already_popped: false,
                    },
                ))
            } else if let Some(h) = host {
                let w = s.widgets.get_mut(&h).expect("host just found");
                let guarded = w.nav_guarded;
                if !guarded {
                    w.nav_depth -= 1;
                }
                Some((
                    NodeId(w.node),
                    Event::NavBack {
                        already_popped: !guarded,
                    },
                ))
            } else if s.system_back {
                Some((
                    day_spec::WINDOW_NODE,
                    Event::NavBack {
                        already_popped: false,
                    },
                ))
            } else {
                None
            };
            if let Some((node, _)) = &target {
                s.log(format!("native_back -> {node:?}"));
            }
            target.map(|(node, ev)| (sink, node, ev))
        };
        match target {
            Some((sink, node, ev)) => {
                sink(node, ev);
                true
            }
            None => false,
        }
    }

    fn ui_idle(&mut self) -> bool {
        // No native transitions exist; idle is immediate, but log the poll so scripted runs
        // can assert dayscript's settle path touched it.
        self.state.borrow_mut().log("ui_idle".into());
        !self.state.borrow().ui_busy
    }

    fn on_suspend(&mut self) {
        self.state.borrow_mut().log("on_suspend".into());
    }

    fn on_resume(&mut self) {
        self.state.borrow_mut().log("on_resume".into());
    }

    fn on_memory_warning(&mut self) {
        self.state.borrow_mut().log("on_memory_warning".into());
    }
}

/// A menu item's display title (submenus render as their title; separators as "—").
fn menu_title(item: &day_spec::MenuItem) -> String {
    match item {
        day_spec::MenuItem::Action { label, .. } | day_spec::MenuItem::Submenu { label, .. } => {
            label.clone()
        }
        day_spec::MenuItem::Separator => "—".into(),
    }
}

impl Platform for MockToolkit {
    const TARGET: &'static str = "mock-mock";
    const TOOLKIT: &'static str = "mock";
    // The host owns the loop: `run` hands back at once, and DidExit is its last callback.
    const RUN_ENDS_APP: bool = false;

    fn run(mut self, options: WindowOptions, ready: Box<dyn FnOnce(Self, MockHandle, Size)>) {
        // No native loop: create the root container, hand off, return. Tests drive via
        // MockProbe::emit + day_reactive::flush_sync.
        let root = self.realize(kinds::CONTAINER, &ContainerProps::default(), NodeId(0));
        MOCK_WINDOW.with(|w| w.set(options.size));
        ready(self, root, options.size);
    }

    fn post(f: Box<dyn FnOnce() + Send>) {
        // No loop to defer to: run immediately (tests are synchronous).
        f();
    }

    fn post_delayed(ms: u32, f: Box<dyn FnOnce() + Send>) {
        if clock::enabled() {
            clock::schedule(ms, f);
            return;
        }
        // A sleep is where the opt-in list viewport binds (see `viewport_flush`).
        viewport_flush();
        // The default rides a helper thread home, which has no tree or task table: a sleep in
        // a synchronous test is over the moment it starts, on this thread.
        f();
        // And where the mock's clock moves and its frames are delivered (see `frames_flush`).
        // After `f`, not before it: `f` only marks the sleep done (the sleeping task is in the
        // middle of its poll and goes round again once this returns, so it still resumes with
        // the time served), and day-reactive's timer queue is shared by every thread of a test
        // binary, so nothing slow may sit between a timer being armed and `f` running it.
        frames_flush(ms);
    }
}
