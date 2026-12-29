// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

//! day-toolkit-qt-sys — raw `extern "C"` declarations for the Qt 6 shim compiled by build.rs.
//! Handles are opaque `QWidget*`; ownership stays with Qt's parent/child tree (Day's release
//! calls `day_qt_delete` = deleteLater, per §4.3's deferred-destruction allowance).

use std::os::raw::{c_char, c_double, c_int, c_uint, c_void};

unsafe extern "C" {
    pub fn day_qt_app_new(app_name: *const c_char) -> *mut c_void;
    pub fn day_qt_app_run(app: *mut c_void);
    pub fn day_qt_window_new(title: *const c_char, w: c_int, h: c_int) -> *mut c_void;
    pub fn day_qt_window_show(win: *mut c_void);
    pub fn day_qt_window_on_resize(win: *mut c_void, cb: extern "C" fn(c_int, c_int));
    // Secondary windows (docs/windows.md): per-window event callbacks keyed by day node id.
    pub fn day_qt_set_window_events_cb(
        resized: extern "C" fn(u64, c_int, c_int),
        closed: extern "C" fn(u64),
        focused: extern "C" fn(u64, c_int),
    );
    pub fn day_qt_window_new2(
        title: *const c_char,
        w: c_int,
        h: c_int,
        node: u64,
        fixed: c_int,
    ) -> *mut c_void;
    pub fn day_qt_window_content(win: *mut c_void) -> *mut c_void;
    #[cfg(target_os = "macos")]
    pub fn day_qt_window_nsview(window: *mut c_void) -> *mut c_void;
    pub fn day_qt_window_close(win: *mut c_void);
    pub fn day_qt_window_raise(win: *mut c_void);
    pub fn day_qt_window_set_title(win: *mut c_void, title: *const c_char);
    pub fn day_qt_window_destroy(win: *mut c_void);
    pub fn day_qt_window_is_active(win: *mut c_void) -> c_int;
    /// Display-state reports for every Day window (docs/windows.md "Window properties"): the
    /// window's node id (0 = the primary) and a `day_spec::WindowState` code.
    pub fn day_qt_set_window_state_cb(state: extern "C" fn(u64, c_int));
    /// Ask for a display state by `day_spec::WindowState` code (showNormal / showMinimized /
    /// showMaximized / showFullScreen); the outcome comes back through the state callback.
    pub fn day_qt_window_set_state(win: *mut c_void, code: c_int);

    // The desktop shell (docs/window-chrome.md, docs/windows.md, docs/status-item.md).
    /// Keep the process when the primary window closes; its close then reports as node 0.
    pub fn day_qt_set_keep_running(on: c_int);
    /// `QCoreApplication::quit`.
    pub fn day_qt_quit();
    /// Whether Qt runs on its Wayland platform (no window positions there).
    pub fn day_qt_is_wayland() -> c_int;
    /// The chrome a window opens with, before it is first shown.
    pub fn day_qt_window_set_chrome(
        win: *mut c_void,
        frameless: c_int,
        transparent: c_int,
        shadow: c_int,
        resizable: c_int,
    );
    /// Open position: 1 centered, 2 at (x, y).
    pub fn day_qt_window_place(win: *mut c_void, mode: c_int, x: c_double, y: c_double);
    /// Move (frame top-left) and/or resize (content size).
    pub fn day_qt_window_set_frame(
        win: *mut c_void,
        has_origin: c_int,
        x: c_double,
        y: c_double,
        has_size: c_int,
        w: c_double,
        h: c_double,
    );
    /// Resize to `w`×`h` of content and keep it there (`WindowOptions::size_to_fit`): a
    /// fixed-size panel moves its pin, a resizable window just resizes.
    pub fn day_qt_window_fit(win: *mut c_void, w: c_double, h: c_double);
    /// The frame into `out[4]`; 0 where the platform does not say.
    pub fn day_qt_window_frame(win: *mut c_void, out: *mut c_double) -> c_int;
    /// Content-size limits; negative lifts a bound.
    pub fn day_qt_window_set_limits(
        win: *mut c_void,
        min_w: c_double,
        min_h: c_double,
        max_w: c_double,
        max_h: c_double,
    );
    /// 0 on top, 1 tool window, 2 minimize, 3 maximize, 4 close button, 5 resizable, 6 visible.
    pub fn day_qt_window_set_switch(win: *mut c_void, which: c_int, on: c_int);
    pub fn day_qt_window_alert(win: *mut c_void, critical: c_int);
    pub fn day_qt_screen_count() -> c_int;
    /// `out[9]`: frame, work area, scale. Returns 1 primary, 0 other, -1 out of range.
    pub fn day_qt_screen_info(
        i: c_int,
        out: *mut c_double,
        name: *mut c_char,
        name_len: c_int,
        id: *mut c_char,
        id_len: c_int,
    ) -> c_int;
    pub fn day_qt_set_drag_region(widget: *mut c_void, on: c_int);
    pub fn day_qt_tray_available() -> c_int;
    pub fn day_qt_tray_new() -> *mut c_void;
    pub fn day_qt_tray_update(
        tray: *mut c_void,
        icon: *const c_char,
        fallback: c_int,
        mask: c_int,
        tooltip: *const c_char,
        menu: *mut c_void,
        activate: u64,
    );
    pub fn day_qt_tray_delete(tray: *mut c_void);
    pub fn day_qt_container_new() -> *mut c_void;
    pub fn day_qt_app_set_rtl();
    pub fn day_qt_open_url(url: *const c_char);
    #[cfg(target_os = "macos")]
    pub fn day_qt_share_url(url: *const c_char, title: *const c_char) -> bool;
    /// The widget's opacity, shown through its `DayEffect`: at once with a null `anim`, which
    /// also stops a run in flight, or animated under `anim` from the opacity shown now.
    pub fn day_qt_set_opacity(w: *mut c_void, opacity: f64, anim: *const DayQtAnim);
    /// The widget's transform (translation in points, scale, rotation in degrees about its
    /// center), shown through its `DayEffect`, at once or animated as `day_qt_set_opacity` is.
    pub fn day_qt_set_transform(
        w: *mut c_void,
        tx: f64,
        ty: f64,
        sx: f64,
        sy: f64,
        rot: f64,
        anim: *const DayQtAnim,
    );
    /// The widget's frame in its parent, at once or animated as `day_qt_set_opacity` is.
    pub fn day_qt_set_frame(
        w: *mut c_void,
        x: c_int,
        y: c_int,
        width: c_int,
        height: c_int,
        anim: *const DayQtAnim,
    );
    /// What the widget shows now, mid-animation included (`Toolkit::read_displayed`).
    pub fn day_qt_read_displayed(w: *mut c_void, out: *mut DayQtDisplayed);
    /// Update only the background color, preserving the corner radius captured by the last
    /// `day_qt_widget_set_surface` (so a reactive `.background` keeps its rounded corners).
    /// Animated under `anim` from the fill shown now when both ends are a fill; at once
    /// otherwise.
    pub fn day_qt_widget_set_bg(
        w: *mut c_void,
        r: c_double,
        g: c_double,
        b: c_double,
        a: c_double,
        anim: *const DayQtAnim,
    );
    /// A styled surface (docs/surfaces.md): fill or gradient, per-corner rounding, border and
    /// shadow on one container. `spec` is 24 numbers (fill r,g,b,a · radius · corner bits ·
    /// clips · border r,g,b,a · border width · shadow r,g,b,a · shadow blur, dx, dy ·
    /// gradient kind (0 none, 1 linear, 2 radial, 3 conic) · the gradient's four numbers:
    /// linear start x,y and end x,y, radial center x,y and radius, conic center x,y and start
    /// degrees clockwise from +x) and `stops` is `n_stops` groups of (offset, r, g, b, a),
    /// ascending; `stops` may be null when `n_stops` is 0. The border is drawn over the
    /// container's children. Idempotent: sent again for a reactive surface and on an
    /// appearance switch.
    pub fn day_qt_widget_set_styled_surface(
        w: *mut c_void,
        spec: *const c_double,
        stops: *const c_double,
        n_stops: c_int,
    );
    /// Nonzero once the container paints its own surface (`day_qt_widget_set_styled_surface`).
    pub fn day_qt_widget_has_styled_surface(w: *mut c_void) -> c_int;
    pub fn day_qt_widget_set_section_card(w: *mut c_void, radius: f64);
    /// `SurfaceRole::Window`: the window's own background (`palette(window)`), rounded and, with
    /// `clips`, clipping its children to the rounding.
    pub fn day_qt_widget_set_window_surface(w: *mut c_void, radius: f64, clips: c_int);
    /// `QWidget::setCursor(Qt::CursorShape)`; a negative shape unsets it (docs/cursor.md).
    pub fn day_qt_widget_set_cursor(w: *mut c_void, shape: c_int);
    /// Apply a `background`/`corner_radius` surface via a scoped stylesheet (`#objName { ... }`
    /// so children don't inherit the fill) + `WA_StyledBackground`. `r,g,b` are 0..1, `a` is the
    /// alpha 0..1; `radius` in px; `clips != 0` requests rounded-child clipping (best-effort).
    pub fn day_qt_widget_set_surface(
        w: *mut c_void,
        r: c_double,
        g: c_double,
        b: c_double,
        a: c_double,
        radius: c_double,
        clips: c_int,
    );

    /// Nonzero when Qt's palette is a dark one (system scheme, `DAY_THEME`, or the
    /// pre-6.8 Fusion fallback alike).
    pub fn day_qt_dark_mode() -> c_int;
    /// The application palette's color for the `day_spec::SystemColor` wire number `role`,
    /// written to `rgba` (0..1); 0 when the palette has no color for that role.
    pub fn day_qt_system_color(role: c_int, rgba: *mut c_double) -> c_int;
    /// Day's appearance override: 1 dark, 0 light, -1 the system's again
    /// (`QStyleHints::setColorScheme`, Qt 6.8+). Nonzero when the request was made.
    pub fn day_qt_set_appearance(mode: c_int) -> c_int;
    /// Nonzero when this Qt can override the color scheme (6.8+).
    pub fn day_qt_appearance_settable() -> c_int;
    /// Called once per turn of the event loop after the palette or the color scheme changed.
    pub fn day_qt_on_appearance(cb: extern "C" fn());
    /// The app's tint for the light and the dark appearance, each a fill and the color for
    /// text on it, as `0xRRGGBB`.
    pub fn day_qt_set_tint(light: c_uint, on_light: c_uint, dark: c_uint, on_dark: c_uint);

    pub fn day_qt_label_new(text: *const c_char, wraps: c_int) -> *mut c_void;
    pub fn day_qt_label_set_text(w: *mut c_void, text: *const c_char);
    /// 0 leading, 1 center, 2 trailing, 3 justified; leading and trailing follow the label's
    /// direction.
    pub fn day_qt_label_set_align(w: *mut c_void, align: c_int);
    pub fn day_qt_label_set_rich_text(w: *mut c_void, html: *const c_char);
    pub fn day_qt_label_on_link(w: *mut c_void, id: u64, cb: extern "C" fn(u64, *const c_char));
    /// The label's base font. `tabular`, `small_caps` and `oldstyle` ask the face for the
    /// OpenType `tnum`, `smcp` and `onum` features (Qt 6.7+).
    pub fn day_qt_label_set_font(
        w: *mut c_void,
        pt: c_double,
        weight: c_int,
        italic: c_int,
        tabular: c_int,
        small_caps: c_int,
        oldstyle: c_int,
    );
    /// The paragraph attributes, whole (docs/text.md): the line limit (0 = unlimited), the
    /// truncation mode (0 tail, 1 head, 2 middle), the letter spacing in ems and the line height
    /// as a multiple of the font size (nonpositive = natural). Idempotent.
    pub fn day_qt_label_set_paragraph(
        w: *mut c_void,
        max_lines: c_int,
        truncation: c_int,
        letter_em: c_double,
        line_multiple: c_double,
    );
    /// Report the reader's selection in the label to `cb(id, start, end)`, byte offsets into
    /// the text the label displays (`start == end` when cleared).
    pub fn day_qt_label_on_selection(w: *mut c_void, id: u64, cb: extern "C" fn(u64, c_int, c_int));
    /// The widget's own reading direction (`Toolkit::set_layout_direction`).
    pub fn day_qt_widget_set_direction(w: *mut c_void, rtl: c_int);
    /// The desktop's text-size factor for Day's point-sized text (1.0 at the default).
    pub fn day_qt_text_scale() -> c_double;
    /// Call `cb` when [`day_qt_text_scale`] may have changed.
    pub fn day_qt_on_text_scale(cb: extern "C" fn());
    /// The label's unwrapped single-line natural width (font metrics — not the sizeHint
    /// heuristic, which suggests a narrow "readable" column for word-wrapped labels).
    pub fn day_qt_label_natural_width(w: *mut c_void) -> c_int;
    /// Text color via the label palette (`on == 0` restores the theme default).
    pub fn day_qt_label_set_color(
        w: *mut c_void,
        r: c_double,
        g: c_double,
        b: c_double,
        a: c_double,
        on: c_int,
    );
    /// Swap the label's font family to a bundled one (after `day_qt_label_set_font`).
    pub fn day_qt_label_set_font_family(w: *mut c_void, family: *const c_char);
    pub fn day_qt_label_set_monospace(w: *mut c_void);
    /// Make a label's text user-selectable (the `.selectable()` modifier). No-op on non-labels.
    pub fn day_qt_label_set_selectable(w: *mut c_void, on: c_int);
    /// `QFontDatabase::addApplicationFont` — returns the font id (>= 0) or -1 on failure.
    /// Requires a constructed `QApplication`.
    pub fn day_qt_register_font(path: *const c_char) -> c_int;
    pub fn day_qt_label_height_for_width(w: *mut c_void, width: c_int) -> c_int;

    pub fn day_qt_button_new(title: *const c_char, id: u64, cb: extern "C" fn(u64)) -> *mut c_void;
    pub fn day_qt_button_set_content(
        w: *mut c_void,
        title: *const c_char,
        icon: *const c_char,
        fallback: c_int,
        icon_only: c_int,
    );
    pub fn day_qt_button_set_title(w: *mut c_void, title: *const c_char);
    pub fn day_qt_button_set_style(w: *mut c_void, kind: c_int, argb: u32, fg_argb: u32);
    /// `ButtonProps::selected`: a checked `QPushButton`, restored after each click.
    pub fn day_qt_button_set_selected(w: *mut c_void, on: c_int);

    pub fn day_qt_checkbox_new(on: c_int, id: u64, cb: extern "C" fn(u64, c_int)) -> *mut c_void;
    pub fn day_qt_checkbox_set(w: *mut c_void, on: c_int);

    pub fn day_qt_slider_new(
        value: c_int,
        id: u64,
        cb: extern "C" fn(u64, c_int, c_int),
    ) -> *mut c_void;
    pub fn day_qt_slider_set(w: *mut c_void, value: c_int);

    pub fn day_qt_lineedit_new(
        text: *const c_char,
        placeholder: *const c_char,
        id: u64,
        cb: extern "C" fn(u64, *const c_char),
    ) -> *mut c_void;
    pub fn day_qt_lineedit_set_plain(w: *mut c_void);
    pub fn day_qt_lineedit_set_text(w: *mut c_void, text: *const c_char);
    /// 0 leading, 1 center, 2 trailing; leading and trailing follow the field's direction.
    pub fn day_qt_lineedit_set_align(w: *mut c_void, align: c_int);
    pub fn day_qt_lineedit_set_placeholder(w: *mut c_void, text: *const c_char);
    /// Hand Up, Down and Escape to `cb(node, name, modifiers, deliver, phase)` before the line
    /// edit sees them (docs/textfield.md "Keys"); a nonzero answer claims the key. `deliver` is
    /// 0 for Qt's shortcut-override question, 1 for the press itself; `phase` 0 down, 1 repeat,
    /// 2 up (the release of a claimed key, always delivered).
    pub fn day_qt_lineedit_enable_field_keys(
        w: *mut c_void,
        node: u64,
        cb: extern "C" fn(u64, *const c_char, c_int, c_int, c_int) -> c_int,
    );
    /// Select characters (Unicode scalar values) `start..end`, held to the text, caret at
    /// `end`. No-op on a widget that is not a `QLineEdit`.
    pub fn day_qt_lineedit_select(w: *mut c_void, start: c_int, end: c_int);
    /// How a line edit takes its text (`Toolkit::set_input_traits`): password echo, read-only,
    /// and the input-method hints for `purpose` (0 text, 1 name, 2 email, 3 url, 4 phone,
    /// 5 number, 6 decimal, 7 username, 8 password, 9 new password, 10 one-time code). Every
    /// member is applied on every call. No-op on a widget that is not a `QLineEdit`.
    pub fn day_qt_lineedit_set_traits(
        w: *mut c_void,
        secure: c_int,
        read_only: c_int,
        purpose: c_int,
    );

    /// `vertical`: 1 for a rule down a row (`QFrame::VLine`), 0 for one across a column.
    pub fn day_qt_separator_new(vertical: c_int) -> *mut c_void;

    pub fn day_qt_progress_new(determinate: c_int, value: c_int) -> *mut c_void;
    pub fn day_qt_progress_set(w: *mut c_void, value: c_int);

    pub fn day_qt_tabs_chrome(tabs: *mut c_void, native: c_int);
    pub fn day_qt_tabs_documents(
        tabs: *mut c_void,
        id: u64,
        new_label: *const c_char,
        close_label: *const c_char,
        can_add: c_int,
        cb: extern "C" fn(u64, c_int, c_int, c_int),
    );
    pub fn day_qt_tabs_move_page(tabs: *mut c_void, page: *mut c_void, index: c_int);
    pub fn day_qt_tabs_new(id: u64, cb: extern "C" fn(u64, c_int)) -> *mut c_void;
    /// The first `QTabWidget` above `w`, or null — how a nav menu finds the suite drawing its rows.
    pub fn day_qt_enclosing_tabs(w: *mut c_void) -> *mut c_void;
    /// The suite's sidebar page, whose rows became the bar: kept under the `QTabWidget` for the
    /// menu's parent chain, never a tab, so tab i is destination i.
    pub fn day_qt_tabs_park(tabs: *mut c_void, page: *mut c_void);
    pub fn day_qt_tabs_add_page(
        tabs: *mut c_void,
        page: *mut c_void,
        title: *const c_char,
        index: c_int,
    );
    /// Set (or clear, with an empty path) a tab's leading icon.
    pub fn day_qt_tabs_set_icon(tabs: *mut c_void, index: c_int, path: *const c_char);
    pub fn day_qt_tabs_remove_page(tabs: *mut c_void, page: *mut c_void);
    pub fn day_qt_tabs_set_title(tabs: *mut c_void, index: c_int, title: *const c_char);
    pub fn day_qt_tabs_set_current(tabs: *mut c_void, index: c_int);
    pub fn day_qt_tabs_content_size(tabs: *mut c_void, w: *mut f64, h: *mut f64);

    pub fn day_qt_scroll_new(horizontal: c_int) -> *mut c_void;
    pub fn day_qt_scroll_content(w: *mut c_void) -> *mut c_void;
    pub fn day_qt_scroll_bar_inset(w: *mut c_void, vertical: c_int) -> c_int;
    pub fn day_qt_scroll_set_content_size(w: *mut c_void, cw: c_int, ch: c_int);
    /// The scroll piece's preferences (docs/scroll.md): `hidden` drops both scroll bars;
    /// `snap` 0 = none, 1 = pages, 2 = every `interval` points (emulated: a glide to the
    /// nearest resting point once the user's scrolling goes quiet).
    pub fn day_qt_scroll_configure(w: *mut c_void, hidden: c_int, snap: c_int, interval: c_double);
    /// `track_offset`: report the content offset to `node` through `cb` as it moves, at most
    /// once per frame and once more at rest.
    pub fn day_qt_scroll_track_offset(
        w: *mut c_void,
        node: u64,
        cb: extern "C" fn(u64, c_double, c_double),
    );
    /// The content offset of any Qt scroll area (the scroll piece or a list), in points.
    pub fn day_qt_scroll_offset(w: *mut c_void, x: *mut c_double, y: *mut c_double);
    // The list (docs/list.md): a QListView over a count-only model. Day's cells are placed
    // over rows as viewport children and recycled through the Rust side's pool; selection,
    // keys and drag are the view's.
    pub fn day_qt_list_new(
        node: u64,
        row_h: c_int,
        selectable: c_int,
        multi: c_int,
        reorderable: c_int,
        separators: c_int,
        on_select: extern "C" fn(u64, *const c_int, c_int),
        on_activate: extern "C" fn(u64, c_int),
        can: extern "C" fn(u64, c_int, c_int) -> c_int,
        mv: extern "C" fn(u64, c_int, c_int),
        on_window: extern "C" fn(u64),
    ) -> *mut c_void;
    /// Bring the row count to `n` with one model delta; no selection report for rows dropped.
    pub fn day_qt_list_set_count(w: *mut c_void, n: c_int);
    /// One sequential row delta: kind 0 = insert at `a`, 1 = remove `a`, 2 = move `a` to `b`.
    pub fn day_qt_list_splice(w: *mut c_void, kind: c_int, a: c_int, b: c_int) -> c_int;
    /// A whole splice: `count` `kind, a, b` triples, after which the source holds `final_len`
    /// rows. Applied delta by delta when they fit the view's rows and end at `final_len`;
    /// otherwise a model reset to `final_len` that keeps the scroll position. 1 = applied,
    /// 0 = reset.
    pub fn day_qt_list_splice_all(
        w: *mut c_void,
        triples: *const c_int,
        count: c_int,
        final_len: c_int,
    ) -> c_int;
    /// The list's supplementary rows (docs/list.md "Header, footer and empty state"): no
    /// flags, no chrome, sized to their content.
    pub fn day_qt_list_set_supplements(w: *mut c_void, rows: *const c_int, n: c_int);
    /// What the list shows: first and last rows with any part in view and the distance from
    /// the viewport's end to the content's. 0 = nothing to report (no rows, no height).
    pub fn day_qt_list_viewport(
        w: *mut c_void,
        first: *mut c_int,
        last: *mut c_int,
        end_distance: *mut c_double,
    ) -> c_int;
    /// Scroll to `row` (-1: the end) aligned as `align` says (0 Nearest, 1 Start, 2 Center,
    /// 3 End), gliding when `animated`; queued behind a pending height relayout.
    pub fn day_qt_list_scroll(w: *mut c_void, row: c_int, align: c_int, animated: c_int);
    pub fn day_qt_list_set_automatic(w: *mut c_void);
    /// Row `row` is `height` tall; coalesced into one relayout per loop turn.
    pub fn day_qt_list_set_row_height(w: *mut c_void, row: c_int, height: c_int);
    /// The height of a row Day has not measured yet.
    pub fn day_qt_list_set_estimate(w: *mut c_void, height: c_int);
    /// Forget every measured height (the rows moved under them).
    pub fn day_qt_list_clear_heights(w: *mut c_void);
    /// Show Day's cell over `row`; the view keeps it there through scrolls and relayouts.
    pub fn day_qt_list_place_cell(w: *mut c_void, row: c_int, cell: *mut c_void);
    /// The cell went back to the pool: hidden, never deleted.
    pub fn day_qt_list_park_cell(w: *mut c_void, cell: *mut c_void);
    pub fn day_qt_list_cell_frame(
        w: *mut c_void,
        row: c_int,
        x: *mut c_int,
        y: *mut c_int,
        width: *mut c_int,
        height: *mut c_int,
    );
    /// The rows on screen (`last` < `first` before the view has laid anything out).
    pub fn day_qt_list_visible_rows(w: *mut c_void, first: *mut c_int, last: *mut c_int);
    pub fn day_qt_list_viewport_width(w: *mut c_void) -> c_double;
    pub fn day_qt_list_on_viewport_resized(w: *mut c_void, cb: extern "C" fn(*mut c_void));
    /// The reader started a scroll (docs/list.md "Following the end"): a wheel step, the scroll
    /// bar or a key moved the list. Never for a programmatic scroll.
    pub fn day_qt_list_on_reader_scroll(w: *mut c_void, cb: extern "C" fn(u64));
    /// Programmatic selection sync: no echo back through `on_select`.
    pub fn day_qt_list_set_selected(w: *mut c_void, rows: *const c_int, n: c_int);
    pub fn day_qt_list_scroll_to_row(w: *mut c_void, row: c_int);
    pub fn day_qt_list_scroll_to_end(w: *mut c_void);
    /// A sectioned list's header rows (docs/list.md "Sections"): unselectable, painted as
    /// headers, sized apart from the item rows.
    pub fn day_qt_list_set_headers(w: *mut c_void, rows: *const c_int, n: c_int);
    /// The header of the section holding `row` (the nearest at or before it), or -1.
    pub fn day_qt_list_header_for(w: *mut c_void, row: c_int) -> c_int;
    /// The pinned header's cell, made on the first call; it lives as long as the list.
    pub fn day_qt_list_pin_cell(w: *mut c_void) -> *mut c_void;
    /// The pinned cell shows header `row` (-1: none), laid `height` tall.
    pub fn day_qt_list_pin_bound(w: *mut c_void, row: c_int, height: c_int);
    /// The least scroll that shows the content rect, gliding when `animated`.
    pub fn day_qt_scroll_to_rect(
        w: *mut c_void,
        x: c_int,
        y: c_int,
        rw: c_int,
        rh: c_int,
        animated: c_int,
    );

    pub fn day_qt_add_child(parent: *mut c_void, child: *mut c_void);
    /// Raise a presented cover over its siblings; `opaque` fills it with the window color
    /// (a composed sheet's cover is clear, docs/cover.md "Modal sheet").
    pub fn day_qt_cover_top(w: *mut c_void, opaque: c_int);
    /// Report Escape over a presented sheet cover to `cb` (docs/cover.md "Modal sheet").
    pub fn day_qt_cover_escape(w: *mut c_void, node: u64, cb: extern "C" fn(u64));
    pub fn day_qt_stack_child(content: *mut c_void, child: *mut c_void, to: usize);
    pub fn day_qt_remove_child(child: *mut c_void);
    pub fn day_qt_delete(w: *mut c_void);
    pub fn day_qt_set_geometry(w: *mut c_void, x: c_int, y: c_int, width: c_int, height: c_int);
    pub fn day_qt_size_hint(w: *mut c_void, out_w: *mut c_double, out_h: *mut c_double);
    /// First text baseline from the widget's top for a widget `h` tall; `-1` ⇒ no text
    /// (docs/baseline.md).
    pub fn day_qt_baseline(w: *mut c_void, h: c_double) -> c_double;
    pub fn day_qt_set_enabled(w: *mut c_void, enabled: c_int);
    pub fn day_qt_set_object_name(w: *mut c_void, name: *const c_char);
    pub fn day_qt_popover(
        anchor: *mut c_void,
        content: *mut c_void,
        width: f64,
        height: f64,
        id: u64,
        dismissed: extern "C" fn(u64),
    ) -> c_int;
    pub fn day_qt_resize_popover(content: *mut c_void, width: f64, height: f64);
    pub fn day_qt_close_popover(content: *mut c_void);
    pub fn day_qt_toast(host: *mut c_void, text: *const c_char);
    pub fn day_qt_set_tooltip(w: *mut c_void, text: *const c_char);
    pub fn day_qt_set_accessible_name(w: *mut c_void, name: *const c_char);
    pub fn day_qt_set_accessible_description(w: *mut c_void, text: *const c_char);
    /// Explicit role, spoken value and hidden flag, served by the shim's own accessible
    /// interface (docs/accessibility.md). `role` follows `day_spec::Role` declaration order
    /// (shim.cpp carries the same table): 0 none (the widget's own role stays), 1 Button,
    /// 2 Toggle, 3 Slider, 4 `TextInput`, 5 Heading with `level`, 6 Image, 7 Meter, 8 Group,
    /// 9 Tree, 10 `TreeItem`, 11 Tab, 12 `TabList`. `value` NULL = none. Once hidden, a widget
    /// stays hidden. `selected` -1 = unset, else the selected state.
    pub fn day_qt_set_a11y_traits(
        w: *mut c_void,
        role: c_int,
        level: c_int,
        value: *const c_char,
        hidden: c_int,
        selected: c_int,
        expanded: c_int,
    );
    /// 1 when the Qt linked carries `QAccessibleAnnouncementEvent` (6.8+), else 0.
    pub fn day_qt_can_announce() -> c_int;
    /// Speak `text` through the running screen reader, posted on window `w`; nothing without
    /// one. `urgent` interrupts the current speech.
    pub fn day_qt_announce(w: *mut c_void, text: *const c_char, urgent: c_int);
    /// Read a widget's native state back into `out` (`Toolkit::read_native`, docs/testing.md).
    /// Release its strings with [`day_qt_native_free`].
    pub fn day_qt_read_native(w: *mut c_void, out: *mut DayQtNative);
    /// Release the strings [`day_qt_read_native`] wrote, and null them.
    pub fn day_qt_native_free(n: *mut DayQtNative);

    pub fn day_qt_canvas_new() -> *mut c_void;
    /// Take a drawing as `day_spec::encode_ops_with_geometry` flattens it: `n` numbers, the texts
    /// joined with U+001F, and `count` numbers of path and polygon points. Decoded in the call,
    /// so nothing is kept of the pointers.
    pub fn day_qt_canvas_set_ops(
        w: *mut c_void,
        nums: *const c_double,
        n: c_int,
        texts_joined: *const c_char,
        points: *const c_double,
        count: c_int,
    );
    // Canvas export (docs/canvas.md "Exporting"): the widget's painter, replayed offscreen.
    /// Render encoded ops into a `pw`×`ph` pixel bitmap at `scale` pixels per point and store it
    /// in the decoded-bitmap registry under `id`. Returns 0 when the image could not be made.
    pub fn day_qt_canvas_render_image(
        id: u64,
        nums: *const c_double,
        n: c_int,
        texts_joined: *const c_char,
        points: *const c_double,
        count: c_int,
        pw: c_int,
        ph: c_int,
        scale: c_double,
    ) -> c_int;
    /// Write `count` pages into one PDF. A heap buffer of `*out_len` bytes, released with
    /// [`day_qt_bytes_free`]; null on failure with `*err` set to a heap string, released with
    /// [`day_qt_string_free`]. `title`/`author` may be null.
    pub fn day_qt_canvas_render_pdf(
        pages: *const DayQtPdfPage,
        count: c_int,
        title: *const c_char,
        author: *const c_char,
        out_len: *mut c_int,
        err: *mut *mut c_char,
    ) -> *mut u8;
    /// `tint` is "#rrggbb" or "" for the authored colors.
    pub fn day_qt_image_new(path: *const c_char, mode: c_int, tint: *const c_char) -> *mut c_void;
    /// Repaint a realized glyph with a new tint ("" restores the authored colors).
    pub fn day_qt_image_set_tint(w: *mut c_void, tint: *const c_char);
    // Raster images from bytes (docs/images.md): the shim owns a `QImage` registry keyed by the
    // id day-core minted, because the pixels must outlive any one widget.
    /// Decode bytes into the registry under `id`; `out` (3 doubles) receives width, height and
    /// 1/0 for an alpha channel. Returns 0 when the bytes are not an image Qt reads.
    pub fn day_qt_image_decode(id: u64, bytes: *const u8, len: c_int, out: *mut f64) -> c_int;
    /// Re-encode a decoded bitmap. `quality` -1 takes the format's default; `fit_w`/`fit_h` 0
    /// means no downscale. A heap buffer of `*out_len` bytes, released with [`day_qt_bytes_free`].
    pub fn day_qt_image_encode(
        id: u64,
        format: *const c_char,
        quality: c_int,
        fit_w: c_double,
        fit_h: c_double,
        out_len: *mut c_int,
    ) -> *mut u8;
    /// Release a buffer returned by [`day_qt_image_encode`]. Safe to call with null.
    pub fn day_qt_bytes_free(p: *mut u8);
    /// Drop a decoded bitmap from the registry.
    pub fn day_qt_image_release(id: u64);
    /// An image widget showing a decoded bitmap rather than a staged file. `tint` is
    /// "#aarrggbb" to recolor it keeping its alpha, or "" for the authored colors.
    pub fn day_qt_image_new_bitmap(id: u64, mode: c_int, tint: *const c_char) -> *mut c_void;
    /// An image widget showing raw encoded bytes.
    pub fn day_qt_image_new_bytes(
        bytes: *const u8,
        len: c_int,
        mode: c_int,
        tint: *const c_char,
    ) -> *mut c_void;
    /// Point a realized image widget at a decoded bitmap (the `Source` patch).
    pub fn day_qt_image_set_bitmap(w: *mut c_void, id: u64);
    /// Point a realized image widget at raw encoded bytes (the `Source` patch).
    pub fn day_qt_image_set_bytes(w: *mut c_void, bytes: *const u8, len: c_int);
    /// Point a realized image widget at a different staged file (the `Source` patch), recording
    /// the path so a later tint re-renders from the right source.
    pub fn day_qt_image_set_path(w: *mut c_void, path: *const c_char);
    // App icon (§18.2): Dock icon on macOS, taskbar icon on Linux/Windows.
    pub fn day_qt_set_app_icon(path: *const c_char);
    /// A heap `QIcon` resolved like a toolbar item's icon (`theme|outline.svg`, a vector path,
    /// or a `QStyle` standard pixmap), for a piece shim that draws icons of its own.
    pub fn day_qt_icon_new(spec: *const c_char, standard_pixmap: c_int, px: c_int) -> *mut c_void;
    pub fn day_qt_icon_delete(icon: *mut c_void);

    // Native Qt Resource System (§18.3): register the .rcc blob; read data zero-copy.
    pub fn day_qt_register_resource(path: *const c_char);
    pub fn day_qt_resource_data(respath: *const c_char, out_len: *mut usize) -> *const c_void;
    pub fn day_qt_resource_exists(respath: *const c_char) -> c_int;
    // kind: 0 tap, 1 drag, 2 pinch, 3 pan, 4 hover, 5 rotate, 6 press, 7 long press, 8 double
    // tap, 9 touches. Callback phase codes: 0 tap; 1..=3 drag began/changed/ended; 4..=6 pinch
    // (tx = cumulative scale); 7..=9 pan (tx/ty = delta); 10..=12 hover; 13..=15 rotate (tx =
    // cumulative radians, clockwise positive); 16 long press; 17 double tap; 18 press in;
    // 19 press out. The contacts of kind 9 go to the callback `day_qt_set_touches_cb` set.
    pub fn day_qt_enable_gesture(
        w: *mut c_void,
        node: u64,
        kind: c_int,
        cb: extern "C" fn(u64, c_int, c_double, c_double, c_double, c_double),
    );
    /// Where the contact lists of every touches recognizer go (docs/gestures.md "Touches"):
    /// `cb(node, numbers, count)`, six numbers per contact (id, phase, x, y, pressure, kind),
    /// valid for the call.
    pub fn day_qt_set_touches_cb(cb: extern "C" fn(u64, *const c_double, c_int));
    /// The axis `w`'s drag follows: 0 any, 1 horizontal, 2 vertical (docs/gestures.md
    /// "Gestures inside a scroll view").
    pub fn day_qt_set_drag_axis(w: *mut c_void, axis: c_int);
    /// Install the application filter that routes presses for hit slop and pass-through and
    /// reports the input kind to `cb` (0 touch, 1 mouse, 2 stylus) when it changes. Needs the
    /// `QApplication`; once is enough, a second call replaces the callback.
    pub fn day_qt_install_input_router(cb: extern "C" fn(c_int));
    /// Mark `w` as a Day view that takes no pointer input until a recognizer, a menu, a drag,
    /// a drop or focus is attached (docs/gestures.md "Pass-through").
    pub fn day_qt_set_passive(w: *mut c_void);
    /// Grow the area `w` takes pointer input in by these points per edge; zeros restore its
    /// bounds (docs/gestures.md "Hit slop").
    pub fn day_qt_set_hit_slop(
        w: *mut c_void,
        top: c_double,
        leading: c_double,
        bottom: c_double,
        trailing: c_double,
    );
    /// Disable (0) or enable (1) the subtree under `w`, counted per call (docs/forms.md
    /// "Disabling a group").
    pub fn day_qt_subtree_enabled(w: *mut c_void, enabled: c_int);
    /// `.focusable()` beyond the keys and the focus reports: pointer input and the keyboard
    /// focus indicator (docs/focus.md).
    pub fn day_qt_set_focusable(w: *mut c_void);
    // Focus (docs/focus.md): observe via event filter (kind: 1 gained, 0 lost, 2 submitted);
    // drive via setFocus/clearFocus.
    pub fn day_qt_enable_focus(w: *mut c_void, node: u64, cb: extern "C" fn(u64, c_int));
    /// Make `w` focusable and route its arrow keys to `cb(node, code, modifiers, phase)`, which
    /// answers whether the app claimed the key (docs/menus.md). `code`: 0 left, 1 right, 2 up,
    /// 3 down, 10..=19 the digits; `phase` 0 down, 1 repeat, 2 up (only for a claimed down).
    pub fn day_qt_enable_keys(
        w: *mut c_void,
        node: u64,
        cb: extern "C" fn(u64, c_int, c_int, c_int) -> c_int,
    );
    pub fn day_qt_widget_focus(w: *mut c_void, focused: c_int);
    pub fn day_qt_set_present_cb(cb: extern "C" fn(u64, c_int, i64, *const c_char));
    pub fn day_qt_present_dialog(
        req: u64,
        title: *const c_char,
        message: *const c_char,
        buttons_joined: *const c_char,
        roles_joined: *const c_char,
        parent: *mut c_void,
    );
    pub fn day_qt_present_prompt(
        req: u64,
        title: *const c_char,
        message: *const c_char,
        placeholder: *const c_char,
        initial: *const c_char,
        ok: *const c_char,
        cancel: *const c_char,
        parent: *mut c_void,
    );
    /// `multiple` ≠ 0 lets the user pick several files; the answer joins every chosen path
    /// with the unit separator (tag 3, `PresentResult::decode`).
    pub fn day_qt_present_file_open(
        req: u64,
        title: *const c_char,
        filters_joined: *const c_char,
        multiple: c_int,
        parent: *mut c_void,
    );
    /// A directory chooser (`QFileDialog::Directory` + `ShowDirsOnly`), answered like a file.
    pub fn day_qt_present_folder_open(req: u64, title: *const c_char, parent: *mut c_void);
    pub fn day_qt_present_file_save(
        req: u64,
        title: *const c_char,
        suggested: *const c_char,
        filters_joined: *const c_char,
        parent: *mut c_void,
    );
    pub fn day_qt_dismiss_present(req: u64);
    /// Install the stack-nav back header into a splitter's detail side; returns the NEW pages
    /// host below it (use in place of pane 1). `cb(id)` fires on the back button.
    pub fn day_qt_nav_header_install(
        splitter: *mut c_void,
        id: u64,
        cb: extern "C" fn(u64),
    ) -> *mut c_void;
    /// Show/hide the back header + set its title (activates layout synchronously).
    pub fn day_qt_nav_header_update(splitter: *mut c_void, visible: c_int, title: *const c_char);
    pub fn day_qt_navlist_new(id: u64, cb: extern "C" fn(u64, c_int)) -> *mut c_void;
    /// `joined` = row titles (U+001F-separated). `icons` = a PARALLEL list of icon file
    /// paths (also U+001F-separated, empty entry = no icon for that row). `tints` = a
    /// PARALLEL list of per-row "#rrggbb" icon tints (empty entry = palette text color).
    /// `sections` = a PARALLEL list of section headings, each opening a group before its row
    /// (empty entry = the row continues the current group). The shim draws a heading as an item
    /// of its own but keeps reporting and accepting DAY's row indices, so headings never shift
    /// what `day_qt_navlist_set_selected` and the selection callback mean.
    pub fn day_qt_navlist_set_items(
        w: *mut c_void,
        joined: *const c_char,
        icons: *const c_char,
        tints: *const c_char,
        badge_icons: *const c_char,
        badge_tints: *const c_char,
        badges: *const c_char,
        sections: *const c_char,
    );
    /// New words or decorations for the comma-joined Day `rows` of the same row set, in place.
    pub fn day_qt_navlist_update_rows(
        w: *mut c_void,
        rows: *const c_char,
        joined: *const c_char,
        icons: *const c_char,
        tints: *const c_char,
        badge_icons: *const c_char,
        badge_tints: *const c_char,
        badges: *const c_char,
    );
    pub fn day_qt_navlist_set_selected(w: *mut c_void, idx: c_int);
    /// The navigation splitter: sidebar, content list, detail. `list_width` <= 0 hides the
    /// list pane; the minimums are the drag limits (docs/navigation.md).
    pub fn day_qt_splitter_new(
        list_width: c_double,
        sidebar_min: c_double,
        list_min: c_double,
    ) -> *mut c_void;
    /// Give one pane a width, taking the difference from the last pane.
    pub fn day_qt_splitter_set_pane_width(w: *mut c_void, index: c_int, width: c_double);
    /// `leading` nonzero puts the panel pane first (docs/inspector.md `.edge`).
    pub fn day_qt_inspector_new(panel_width: c_double, leading: c_int) -> *mut c_void;
    pub fn day_qt_splitter_pane(w: *mut c_void, index: c_int) -> *mut c_void;
    /// A two-pane `QSplitter` (docs/split.md), stacked when `vertical`, each pane at least
    /// `min_pane` along the axis.
    pub fn day_qt_split_new(vertical: c_int, min_pane: c_double) -> *mut c_void;
    pub fn day_qt_split_set_orientation(w: *mut c_void, vertical: c_int, min_pane: c_double);
    pub fn day_qt_split_set_fraction(w: *mut c_void, fraction: c_double);
    pub fn day_qt_split_fraction(w: *mut c_void) -> c_double;
    pub fn day_qt_splitter_on_moved(w: *mut c_void, cb: extern "C" fn(*mut c_void));
    /// Report a splitter's pane geometry on every layout pass Qt runs on it — the first of
    /// which is what turns the constructor's placeholder sizes into real ones.
    pub fn day_qt_splitter_on_resized(w: *mut c_void, cb: extern "C" fn(*mut c_void));
    pub fn day_qt_widget_size(w: *mut c_void, out_w: *mut c_double, out_h: *mut c_double);
    pub fn day_qt_set_visible(w: *mut c_void, visible: c_int);
    pub fn day_qt_post(cb: extern "C" fn(*mut c_void), data: *mut c_void);
    pub fn day_qt_request_frame(host: *mut c_void, token: u64, cb: extern "C" fn(u64, f64));
    pub fn day_qt_cancel_frame(token: u64);
    pub fn day_qt_post_delayed(ms: c_int, cb: extern "C" fn(*mut c_void), data: *mut c_void);
    /// `scale` > 0 renders at that many pixels per point; 0 keeps the widget's own ratio.
    pub fn day_qt_snapshot_png(widget: *mut c_void, path: *const c_char, scale: f64) -> c_int;

    // Canvas fonts (docs/fonts.md).
    /// The `QFontDatabase` families and styles in Day's font-list text format; a heap string to
    /// release with [`day_qt_string_free`]. Requires a constructed `QApplication`.
    pub fn day_qt_font_families() -> *mut c_char;
    /// Release a string returned by [`day_qt_font_families`]. Safe to call with null.
    pub fn day_qt_string_free(p: *mut c_char);
    /// Measure one line of canvas text; `out` (3 doubles) receives width, height, ascent.
    pub fn day_qt_measure_text(
        text: *const c_char,
        size: f64,
        weight: c_int,
        italic: c_int,
        family: *const c_char,
        out: *mut f64,
    );

    // Lifecycle (docs/lifecycle.md): phase codes match day_spec::Lifecycle order.
    pub fn day_qt_set_lifecycle_cb(cb: extern "C" fn(c_int));

    // The full key route (docs/menus.md "The full route"): the query says whether a node took
    // the whole keyboard, the callback carries every key it did by its day name.
    // The last argument is the key's phase: 0 down, 1 repeat, 2 up.
    pub fn day_qt_set_text_keys(
        query: extern "C" fn(u64) -> c_int,
        cb: extern "C" fn(u64, *const c_char, *const c_char, c_int, c_int) -> c_int,
    );

    // Menus (docs/menus.md): a flat builder walked from the day-neutral MenuItem tree.
    pub fn day_qt_set_menu_cb(cb: extern "C" fn(u64));
    pub fn day_qt_window_menubar(win: *mut c_void) -> *mut c_void;
    pub fn day_qt_window_menubar_done(win: *mut c_void);
    pub fn day_qt_menubar_add_menu(bar: *mut c_void, label: *const c_char) -> *mut c_void;

    // Window toolbar (docs/toolbars.md), edited one item at a time. Buttons ride
    // `day_qt_set_menu_cb`; values arrive on the toolbar callback as (action, kind, on, text)
    // with kind 0 = toggle, 1 = search text, 2 = segment index.
    pub fn day_qt_set_toolbar_cb(cb: extern "C" fn(u64, c_int, c_int, *const c_char));
    /// The window's bar, created and laid out for the window on first use; begins an edit.
    pub fn day_qt_window_toolbar(win: *mut c_void) -> *mut c_void;
    /// Aim the next `add_*` at `group` (0 leading, 1 principal, 2 trailing) of column `col`
    /// (0 sidebar, 1 list, 2 detail), right after item `after` ("" = first in the group).
    /// `index` is the item's place in Day's order, which a change of layout re-places by.
    pub fn day_qt_toolbar_begin_insert(
        bar: *mut c_void,
        index: c_int,
        col: c_int,
        group: c_int,
        after: *const c_char,
    );
    /// Take one item off the window's bar.
    pub fn day_qt_toolbar_remove(win: *mut c_void, id: *const c_char);
    /// End the edit: show the bar while it has items, and lay the window out.
    pub fn day_qt_window_toolbar_done(win: *mut c_void);
    #[allow(clippy::too_many_arguments)]
    pub fn day_qt_toolbar_add_action(
        bar: *mut c_void,
        id: *const c_char,
        label: *const c_char,
        theme_icon: *const c_char,
        standard_pixmap: c_int,
        tooltip: *const c_char,
        action: u64,
        enabled: c_int,
        checkable: c_int,
        checked: c_int,
    );
    pub fn day_qt_toolbar_add_menu(
        bar: *mut c_void,
        id: *const c_char,
        label: *const c_char,
        theme_icon: *const c_char,
        standard_pixmap: c_int,
        tooltip: *const c_char,
        enabled: c_int,
    ) -> *mut c_void;
    pub fn day_qt_toolbar_add_search(
        bar: *mut c_void,
        id: *const c_char,
        text: *const c_char,
        placeholder: *const c_char,
        action: u64,
        enabled: c_int,
    );
    pub fn day_qt_toolbar_add_label(bar: *mut c_void, id: *const c_char, text: *const c_char);
    pub fn day_qt_toolbar_add_separator(bar: *mut c_void, id: *const c_char);
    /// Whether this bar is laid out in columns (its window has a navigation splitter).
    pub fn day_qt_toolbar_has_columns(bar: *mut c_void) -> c_int;
    /// Re-size the column tracks to the splitter's panes.
    pub fn day_qt_toolbar_sync_columns(splitter: *mut c_void);
    pub fn day_qt_toolbar_focus(win: *mut c_void, id: *const c_char);
    pub fn day_qt_toolbar_set_text(win: *mut c_void, id: *const c_char, text: *const c_char);
    pub fn day_qt_toolbar_set_suggestions(
        win: *mut c_void,
        id: *const c_char,
        joined: *const c_char,
    );
    pub fn day_qt_toolbar_set_checked(win: *mut c_void, id: *const c_char, on: c_int);
    pub fn day_qt_toolbar_add_segmented(
        bar: *mut c_void,
        id: *const c_char,
        titles: *const c_char,
        icons: *const c_char,
        selected: c_int,
        action: u64,
        enabled: c_int,
    );
    pub fn day_qt_toolbar_set_selected(win: *mut c_void, id: *const c_char, index: c_int);
    pub fn day_qt_toolbar_set_enabled(win: *mut c_void, id: *const c_char, on: c_int);
    pub fn day_qt_toolbar_set_words(
        win: *mut c_void,
        id: *const c_char,
        label: *const c_char,
        tooltip: *const c_char,
    );
    pub fn day_qt_toolbar_set_placeholder(win: *mut c_void, id: *const c_char, text: *const c_char);
    pub fn day_qt_menu_new() -> *mut c_void;
    pub fn day_qt_menu_add_submenu(menu: *mut c_void, label: *const c_char) -> *mut c_void;
    pub fn day_qt_menu_add_separator(menu: *mut c_void);
    pub fn day_qt_menu_add_action(
        menu: *mut c_void,
        label: *const c_char,
        id: u64,
        shortcut: *const c_char,
        enabled: c_int,
        // `theme-name|outline.svg` (or a bare path) + a QStyle standard-pixmap fallback —
        // the same icon spec toolbar items take.
        icon: *const c_char,
        icon_fallback: c_int,
        // -1 for a plain command; 0/1 makes the action checkable and sets the mark.
        checked: c_int,
    );
    pub fn day_qt_menu_add_role(
        menu: *mut c_void,
        label: *const c_char,
        role: c_int,
        shortcut: *const c_char,
    );
    pub fn day_qt_set_context_menu(widget: *mut c_void, menu: *mut c_void);
    /// Summon-time context menus (docs/menus.md): `cb` receives (node, x, y) in widget
    /// coordinates and returns a fresh `QMenu`* (null = show nothing this time).
    pub fn day_qt_context_menu_fn(
        widget: *mut c_void,
        node: u64,
        cb: extern "C" fn(u64, c_double, c_double) -> *mut c_void,
    );
    /// Menu buttons (docs/menus.md "Menu buttons"): the `QPushButton` `widget`'s click calls
    /// `cb(key, 0, 0)` for a fresh `QMenu`* (null = show nothing this time) and pops it under the
    /// button instead of reporting the press.
    pub fn day_qt_button_menu_fn(
        widget: *mut c_void,
        key: u64,
        cb: extern "C" fn(u64, c_double, c_double) -> *mut c_void,
    );
    /// The modifier keys held right now (docs/menus.md): shift 1, primary 2, alt 4. A query,
    /// not a callback — Qt exposes the live keyboard state directly.
    pub fn day_qt_modifiers() -> c_int;
    /// Per-row context menus for the nav list (docs/menus.md): a parallel array of `QMenu`*
    /// (null = no menu for that row); the shim maps a custom-context request to its row.
    pub fn day_qt_navlist_set_row_menus(w: *mut c_void, menus: *const *mut c_void, n: i32);
}

/// One page of [`day_qt_canvas_render_pdf`] (shim.cpp's `DayQtPdfPage`): its size in PDF points
/// and its ops as [`day_qt_canvas_set_ops`] takes them. The pointers are borrowed for the call.
#[repr(C)]
pub struct DayQtPdfPage {
    pub w: c_double,
    pub h: c_double,
    pub nums: *const c_double,
    pub n: c_int,
    pub texts: *const c_char,
    pub points: *const c_double,
    pub count: c_int,
}

/// A widget's native state as `day_qt_read_native` writes it (shim.cpp's `DayQtNative`). Each
/// field holds what was read from the widget, or its "not read" value: NULL, `checked` -1,
/// `number_kind` 0, `frame_ok` 0.
#[repr(C)]
pub struct DayQtNative {
    /// Nonzero when the accessibility group (`role` through `identifier`) was read.
    pub found: c_int,
    /// The reported role as a Day role code (the `day_qt_set_a11y_traits` table), 0 for none.
    pub role: c_int,
    /// A heading's level.
    pub level: c_int,
    /// The accessible name.
    pub label: *mut c_char,
    /// The accessible value.
    pub value: *mut c_char,
    /// The objectName, where Day puts `.id()`.
    pub identifier: *mut c_char,
    /// The displayed text, mnemonic markers stripped; NULL where it is masked or does not apply.
    pub text: *mut c_char,
    /// 0 none, 1 slider ticks, 2 progress ticks (both 0..=1000).
    pub number_kind: c_int,
    /// The ticks `number_kind` names.
    pub number: c_int,
    /// A checkable button's state, -1 when the widget is not checkable.
    pub checked: c_int,
    /// `isEnabled`.
    pub enabled: c_int,
    /// `isVisible`: shown, and every ancestor too.
    pub visible: c_int,
    /// Nonzero when the frame was read.
    pub frame_ok: c_int,
    /// The frame in the window content's coordinates, logical px.
    pub x: c_double,
    pub y: c_double,
    pub w: c_double,
    pub h: c_double,
}

unsafe extern "C" {
    pub fn day_qt_tree_new(
        id: u64,
        height: f64,
        indent: f64,
        selectable: c_int,
        multi: c_int,
        expanded: extern "C" fn(u64, u64, c_int),
        selected: extern "C" fn(u64, *const u64, c_int),
        viewport: extern "C" fn(*mut c_void),
    ) -> *mut c_void;
    pub fn day_qt_tree_begin(w: *mut c_void);
    pub fn day_qt_tree_add(
        w: *mut c_void,
        token: u64,
        parent: u64,
        has_parent: c_int,
        text: *const c_char,
        expandable: c_int,
        header: c_int,
        open: c_int,
    );
    pub fn day_qt_tree_end(w: *mut c_void);
    pub fn day_qt_tree_cell(w: *mut c_void, token: u64) -> *mut c_void;
    pub fn day_qt_tree_frame(w: *mut c_void, token: u64, width: *mut f64) -> c_int;
    pub fn day_qt_tree_expand(w: *mut c_void, token: u64, open: c_int);
    pub fn day_qt_tree_select(w: *mut c_void, tokens: *const u64, len: c_int);
    pub fn day_qt_tree_reveal(w: *mut c_void, token: u64);
}

/// An `AnimSpec` as the shim's animation runs take it (shim.cpp's `DayQtAnim`, docs/tween.md
/// "The animation contract").
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct DayQtAnim {
    /// The delay before the first cycle, in milliseconds.
    pub delay_ms: c_int,
    /// One cycle, in milliseconds.
    pub duration_ms: c_int,
    /// How many cycles play; `-1` repeats until the property is next set.
    pub cycles: c_int,
    /// Nonzero when every second cycle plays backwards.
    pub autoreverse: c_int,
    /// One forward cycle's progress at `n_keys` evenly spaced points, first `0`, last `1`;
    /// alive for the call (the shim copies them).
    pub keys: *const c_double,
    /// How many `keys` there are.
    pub n_keys: c_int,
}

/// What a widget shows now, as `day_qt_read_displayed` writes it (shim.cpp's
/// `DayQtDisplayed`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct DayQtDisplayed {
    /// The opacity shown, `0..=1`.
    pub opacity: c_double,
    /// The translation shown, in points.
    pub tx: c_double,
    /// The translation shown, in points.
    pub ty: c_double,
    /// Nonzero when `x`, `y`, `w`, `h` were read (not for a window's top widget).
    pub frame_ok: c_int,
    /// The frame shown, against the window content, in points.
    pub x: c_double,
    /// See `x`.
    pub y: c_double,
    /// See `x`.
    pub w: c_double,
    /// See `x`.
    pub h: c_double,
    /// Nonzero when the widget paints a fill, given in `r`, `g`, `b`, `a` (sRGB, `0..=1`).
    pub fill_ok: c_int,
    /// See `fill_ok`.
    pub r: c_double,
    /// See `fill_ok`.
    pub g: c_double,
    /// See `fill_ok`.
    pub b: c_double,
    /// See `fill_ok`.
    pub a: c_double,
}
