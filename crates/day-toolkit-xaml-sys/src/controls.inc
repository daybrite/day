// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

// Included by shim.cpp inside the C ABI block. Shared declarations and include order live there.

// ---- label ----

// Whether each label was built to wrap (`LabelProps::wraps`, realize-time): a paragraph patch
// keeps a one-line label on one line whatever its line cap says. Dropped with the node.
static std::map<void*, bool> g_label_wraps;
// Typography for a label or a run, defined with the paragraph setters below.
static void apply_features(WUX::DependencyObject const& o, bool small_caps, bool oldstyle);

void* day_xaml_label_new(const char* text, int wraps) {
    WUXC::TextBlock t;
    t.Text(hs(text));
    t.TextWrapping(wraps ? WUX::TextWrapping::Wrap : WUX::TextWrapping::NoWrap);
    if (!wraps) { t.MaxLines(1); t.TextTrimming(WUX::TextTrimming::CharacterEllipsis); }
    auto h = boxh(t);
    g_label_wraps[h] = wraps != 0;
    // Passive until it is made selectable, given a link or anything else that takes input.
    t.IsHitTestVisible(false);
    g_passive.insert(h);
    return h;
}
int day_xaml_label_wraps(void* h) {
    auto it = g_label_wraps.find(h);
    return it == g_label_wraps.end() || it->second ? 1 : 0;
}
// The label's text as it stands (a heap copy for day_xaml_string_free), runs flattened.
char* day_xaml_label_text(void* h) {
    std::string out;
    guard([&] {
        if (auto tb = elem(h).try_as<WUXC::TextBlock>()) out = u8(tb.Text());
    });
    return _strdup(out.c_str());
}
void day_xaml_label_set_text(void* h, const char* t) {
    auto tb = elem(h).try_as<WUXC::TextBlock>();
    if (!tb) return;
    // Clear any Inlines first: setting Text while Inlines are populated leaves the old runs in
    // place on some builds, so a label losing its runs would keep rendering the styled version.
    tb.Inlines().Clear();
    tb.Text(hs(t));
}

typedef void (*DayLinkCb)(unsigned long long id, const char* url);

/// The node a link run reports against, and the trampoline. Set by `day_xaml_label_runs_begin`
/// so every Hyperlink appended after it knows where to send its Click (docs/text-runs.md).
///
/// Declared here, above the first use: `runs_begin` below assigns `g_link_node`, and C++ resolves
/// plain identifiers by declaration order, so defining these after it does not compile.
static unsigned long long g_link_node = 0;
static DayLinkCb g_link_cb = nullptr;

/// Begin a styled label: clear the block so runs can be appended (docs/text-runs.md).
void day_xaml_label_runs_begin(void* h, unsigned long long node) {
    g_link_node = node;
    if (auto tb = elem(h).try_as<WUXC::TextBlock>()) {
        tb.Text(hs(""));
        tb.Inlines().Clear();
    }
}

void day_xaml_label_link_cb(DayLinkCb cb) { g_link_cb = cb; }

/// Append one run. `flags` packs bold/italic/mono/strike/hasColor; `link` is empty for a plain
/// run. Each run is an INLINE inside the one TextBlock, so the paragraph still wraps, selects
/// and is read as a single block — which is the whole reason for runs.

void day_xaml_label_runs_add(void* h, const char* text, int flags, unsigned argb, unsigned bg_argb,
                             int scale_permille, const char* link) {
    auto tb = elem(h).try_as<WUXC::TextBlock>();
    if (!tb) return;
    WUXD::Run run;
    run.Text(hs(text));
    if (flags & 1) run.FontWeight(WUTextNames::FontWeights::Bold());
    if (flags & 2) run.FontStyle(WUI::Text::FontStyle::Italic);
    // The family name is the XAML convention for "the fixed-pitch face"; Consolas is the
    // Windows default behind it.
    if (flags & 4) run.FontFamily(WUXM::FontFamily(L"Consolas, Courier New, monospace"));
    if (flags & 16) run.Foreground(brush_bits(argb));
    if (flags & (128 | 256)) apply_features(run, (flags & 128) != 0, (flags & 256) != 0);
    // TextDecorations is a FLAGS enum, so underline and strikethrough combine in one write —
    // setting the property twice would keep only the second (Windows 10 1809+).
    {
        auto deco = WUI::Text::TextDecorations::None;
        if (flags & 8) deco |= WUI::Text::TextDecorations::Strikethrough;
        if (flags & 64) deco |= WUI::Text::TextDecorations::Underline;
        if (deco != WUI::Text::TextDecorations::None) run.TextDecorations(deco);
    }
    if (scale_permille != 1000 && scale_permille > 0) {
        // `FontSpec::scale` is relative and FontSize is absolute, so the multiply happens against
        // whatever size the TextBlock resolved for itself — which is what a run inherits.
        run.FontSize(tb.FontSize() * scale_permille / 1000.0);
    }
    if (link && link[0]) {
        // A link takes presses, so the label does (docs/gestures.md "Pass-through").
        day_hit_on(h);
        // A Hyperlink is an inline container: the run goes inside it, so the link sits in the
        // same wrapping paragraph as its neighbors. Activation is Phase 4.
        WUXD::Hyperlink hl;
        hl.Inlines().Append(run);
        // NavigateUri is deliberately NOT set: it would make the shell open the target itself,
        // behind Day's back. Click reports to Rust and the label's `.on_link()` decides — whose
        // default opens the URL through `Toolkit::open_url`, the path every backend shares.
        std::string target(link);
        unsigned long long node = g_link_node;
        hl.Click([node, target](WUXD::Hyperlink const&, WUXD::HyperlinkClickEventArgs const&) {
            if (g_link_cb) g_link_cb(node, target.c_str());
        });
        tb.Inlines().Append(hl);
        return;
    }
    tb.Inlines().Append(run);
    if (flags & 32) {
        // A `Run` has NO Background property — XAML paints text highlights through the
        // TextBlock's TextHighlighters, which take character ranges rather than inlines. The
        // range is where this run's text just landed, which is the running length of everything
        // appended before it.
        int start = 0;
        for (auto const& inl : tb.Inlines()) {
            if (auto r = inl.try_as<WUXD::Run>()) {
                if (r == run) break;
                start += (int)r.Text().size();
            }
        }
        WUXD::TextHighlighter hi;
        hi.Background(brush_bits(bg_argb));
        WUXD::TextRange range{start, (int)run.Text().size()};
        hi.Ranges().Append(range);
        tb.TextHighlighters().Append(hi);
    }
}
// Make a label's text user-selectable (the `.selectable()` modifier, docs/text.md). try_as
// guards a non-TextBlock handle — a no-op rather than a bad cast.
// How a WRAPPED label's lines sit within its width (`LabelProps::align`): 0 leading, 1 center,
// 2 trailing — the same encoding the Qt shim takes. A single-line label fills its own box, so this
// shows only once the text wraps, which is exactly where a centered paragraph differs from a
// leading one. Day mirrors the whole layout under an RTL locale, so leading maps to Left here just
// as it does there; the text's own bidi is the TextBlock's business.
void day_xaml_label_set_align(void* h, int mode) {
    guard([&] {
        if (auto tb = elem(h).try_as<WUXC::TextBlock>()) {
            tb.TextAlignment(mode == 1   ? WUX::TextAlignment::Center
                             : mode == 2 ? WUX::TextAlignment::Right
                             : mode == 3 ? WUX::TextAlignment::Justify
                                         : WUX::TextAlignment::Left);
        } else if (auto box = elem(h).try_as<WUXC::TextBox>()) {
            // A text field's one line (`TextField::align`); a PasswordBox has no alignment.
            box.TextAlignment(mode == 1   ? WUX::TextAlignment::Center
                              : mode == 2 ? WUX::TextAlignment::Right
                                          : WUX::TextAlignment::Left);
        }
    });
}
#ifdef DAY_WINUI
// WinUI 3 owns the island's cursor: its input system sets it on every pointer move, so the Win32
// path below (SetCursor on enter, reasserted on the host's WM_SETCURSOR) is overwritten at once
// and the Cursors page showed the arrow over every shape. The WinUI way is an InputCursor on the
// element's ProtectedCursor, which WinUI shows while the pointer is over the element or anything
// inside it that sets none of its own. The cursor is built from the same HCURSOR the Win32 path
// uses, through the runtime's interop factory (Microsoft.UI.Input.InputCursor.Interop.h, declared
// here because that header needs ABI types the package does not ship), so every code, "hidden"
// included, maps exactly as it does on system XAML.
struct __declspec(uuid("ac6f5065-90c4-46ce-beb7-05e138e54117")) IInputCursorStaticsInterop
    : ::IInspectable {
    virtual HRESULT __stdcall CreateFromHCursor(HCURSOR cursor, void** result) = 0;
};

static winrt::Microsoft::UI::Input::InputCursor winui_cursor_for_code(int code) {
    static std::map<int, winrt::Microsoft::UI::Input::InputCursor> cache;
    auto it = cache.find(code);
    if (it != cache.end()) return it->second;
    HCURSOR hc = nullptr;
    if (code == 17) {
        // Hidden: a fully transparent cursor (AND mask all ones, XOR mask all zeros).
        static BYTE and_mask[32 * 4];
        static BYTE xor_mask[32 * 4];
        std::memset(and_mask, 0xFF, sizeof(and_mask));
        hc = CreateCursor(GetModuleHandleW(nullptr), 0, 0, 32, 32, and_mask, xor_mask);
    } else {
        hc = cursor_for_code(code);
    }
    winrt::Microsoft::UI::Input::InputCursor cursor{ nullptr };
    auto factory = winrt::get_activation_factory<winrt::Microsoft::UI::Input::InputCursor,
                                                 IInputCursorStaticsInterop>();
    void* raw = nullptr;
    if (hc && SUCCEEDED(factory->CreateFromHCursor(hc, &raw)) && raw)
        cursor = { raw, winrt::take_ownership_from_abi };
    cache.emplace(code, cursor);
    return cursor;
}
#endif

void day_xaml_set_cursor(void* h, int code) {
    UIElement e = elem(h);
#ifdef DAY_WINUI
    guard([&] {
        auto prot = e.try_as<WUX::IUIElementProtected>();
        if (!prot) return;
        prot.ProtectedCursor(code == 0 ? winrt::Microsoft::UI::Input::InputCursor{ nullptr }
                                       : winui_cursor_for_code(code));
    });
    return;
#endif
    void* key = winrt::get_abi(e);
    if (code == 0) {
        g_cursor_codes.erase(key);
    } else {
        g_cursor_codes[key] = code;
    }
    if (g_cursor_hooked.insert(key).second) {
        e.PointerEntered([](WF::IInspectable const& s, WUXIn::PointerRoutedEventArgs const&) {
            if (auto el = s.try_as<UIElement>()) apply_cursor_now(cursor_code_over(el));
        });
        e.PointerExited([](WF::IInspectable const& s, WUXIn::PointerRoutedEventArgs const&) {
            auto el = s.try_as<UIElement>();
            if (!el) { apply_cursor_now(0); return; }
            // Back to whatever the nearest decorated ancestor wants, or the arrow.
            WUX::DependencyObject parent = WUXM::VisualTreeHelper::GetParent(el);
            UIElement pe{nullptr};
            if (parent) pe = parent.try_as<UIElement>();
            apply_cursor_now(pe ? cursor_code_over(pe) : 0);
        });
    }
    // A reactive change while the pointer is already inside takes effect at once.
    if (g_cursor_current != 0) apply_cursor_now(cursor_code_over(e));
}
void day_xaml_label_set_selectable(void* h, int on) {
    if (auto tb = elem(h).try_as<WUXC::TextBlock>()) {
        tb.IsTextSelectionEnabled(on != 0);
        if (on) day_hit_on(h);
    }
}
void day_xaml_label_set_color(void* h, unsigned argb) {
    auto tb = elem(h).try_as<WUXC::TextBlock>();
    if (!tb) return;
    // Alpha 0 (Color::CLEAR / a `None` color token) = "no override" — restore the inherited default
    // foreground; otherwise paint the requested color.
    if ((argb >> 24) == 0)
        tb.ClearValue(WUXC::TextBlock::ForegroundProperty());
    else
        tb.Foreground(brush_bits(argb));
}
// `.secondary()` (TextRole::Secondary): the platform's de-emphasized text color. Applied as a
// style whose setter is a {ThemeResource}, not a brush looked up here, because only a theme
// reference re-resolves when the element's scheme changes (the Appearance override re-themes per
// element, and a brush fetched once would keep the old scheme's gray). A later explicit color is
// a local value, which beats the style; clearing it (alpha 0) falls back to the style again.
void day_xaml_label_set_secondary(void* h) try {
    auto tb = elem(h).try_as<WUXC::TextBlock>();
    if (!tb) return;
    static WUX::Style style{nullptr};
    if (!style) {
        style = WUXMk::XamlReader::Load(
                    L"<Style xmlns=\"http://schemas.microsoft.com/winfx/2006/xaml/presentation\" "
                    L"TargetType=\"TextBlock\"><Setter Property=\"Foreground\" Value=\""
#ifdef DAY_WINUI
                    L"{ThemeResource TextFillColorSecondaryBrush}"
#else
                    L"{ThemeResource SystemControlForegroundBaseMediumBrush}"
#endif
                    L"\"/></Style>")
                    .as<WUX::Style>();
    }
    tb.Style(style);
} catch (...) {
}
// A label's line height as a multiple of its font size (`LabelProps::line_height`), kept so a font
// change recomputes it. Absent: the font's own line height. Dropped with the node.
static std::map<void*, double> g_line_multiple;
static void apply_line_height(void* h, WUXC::TextBlock const& tb) {
    auto it = g_line_multiple.find(h);
    if (it == g_line_multiple.end()) {
        tb.ClearValue(WUXC::TextBlock::LineHeightProperty());
        tb.LineStackingStrategy(WUX::LineStackingStrategy::MaxHeight);
        return;
    }
    // Every line box exactly `multiple × size` tall, the glyphs inside it (the CSS model).
    tb.LineStackingStrategy(WUX::LineStackingStrategy::BlockLineHeight);
    tb.LineHeight(it->second * tb.FontSize());
}

void day_xaml_label_set_font(void* h, double pt, int weight, int italic, int tabular) {
    if (auto tb = elem(h).try_as<WUXC::TextBlock>()) {
        // FontSize scales with the OS text-scale-factor (accessibility "Text size"); XAML applies it.
        tb.FontSize(pt);
        apply_line_height(h, tb);
        // `weight` is a numeric font weight (100–900); build a FontWeight directly.
        winrt::Windows::UI::Text::FontWeight w;
        w.Weight = static_cast<uint16_t>(weight > 0 ? weight : 400);
        tb.FontWeight(w);
        tb.FontStyle(italic ? WUI::Text::FontStyle::Italic : WUI::Text::FontStyle::Normal);
        // Tabular figures: XAML exposes them as the Typography attached property
        // NumeralAlignment, not as a font swap, so the face is untouched and only the digits
        // change metrics. Tabular == every digit on the same advance.
        //
        // FontNumeralAlignment sits in Windows.UI.Xaml, NOT in Windows.UI.Text beside the other
        // font primitives (FontStyle just above) — the typography enums are the XAML-side half of
        // the pair, matching the Typography attached property that consumes them. Naming the Text
        // namespace here compiles to a cascade rather than a clear error: the enum expression
        // fails first, so the two-argument setter is then reported as "does not take 1 arguments".
        WUXD::Typography::SetNumeralAlignment(
            tb, tabular ? WUX::FontNumeralAlignment::Tabular
                        : WUX::FontNumeralAlignment::Normal);
    }
}
// The paragraph attributes of a label (docs/text.md): one line (`wraps` 0) or at most `max_lines`
// (0 = unlimited) with an ellipsis on the last visible line; letter spacing in ems, which XAML
// takes in thousandths of an em; the line height as a multiple of the font size, 0 for the font's
// own. Idempotent; the label is measured afresh after it.
void day_xaml_label_set_paragraph(void* h, int wraps, int max_lines, double letter_ems,
                                  double line_multiple) {
    auto tb = elem(h).try_as<WUXC::TextBlock>();
    if (!tb) return;
    guard([&] {
        if (!wraps) {
            tb.TextWrapping(WUX::TextWrapping::NoWrap);
            tb.MaxLines(1);
            tb.TextTrimming(WUX::TextTrimming::CharacterEllipsis);
        } else {
            tb.TextWrapping(WUX::TextWrapping::Wrap);
            tb.MaxLines(max_lines > 0 ? max_lines : 0);
            tb.TextTrimming(max_lines > 0 ? WUX::TextTrimming::CharacterEllipsis
                                          : WUX::TextTrimming::None);
        }
        tb.CharacterSpacing(std::isfinite(letter_ems) ? static_cast<int32_t>(std::lround(letter_ems * 1000.0)) : 0);
        if (line_multiple > 0 && std::isfinite(line_multiple)) g_line_multiple[h] = line_multiple;
        else g_line_multiple.erase(h);
        apply_line_height(h, tb);
    });
}
// Small capitals and old-style figures (`FontSpec::{small_caps, oldstyle_figures}`): the
// Typography attached properties, which ask the face for `smcp` and `onum` and draw its ordinary
// glyphs when it has neither.
static void apply_features(WUX::DependencyObject const& o, bool small_caps, bool oldstyle) {
    WUXD::Typography::SetCapitals(o, small_caps ? WUX::FontCapitals::SmallCaps : WUX::FontCapitals::Normal);
    WUXD::Typography::SetNumeralStyle(o, oldstyle ? WUX::FontNumeralStyle::OldStyle : WUX::FontNumeralStyle::Normal);
}
void day_xaml_label_set_features(void* h, int small_caps, int oldstyle) {
    if (auto tb = elem(h).try_as<WUXC::TextBlock>()) guard([&] { apply_features(tb, small_caps != 0, oldstyle != 0); });
}
// Show `shown` (a head- or middle-elided string, docs/text.md "Truncation") while the label keeps
// `full` as its accessible name: the reader hears the whole text, the screen shows what fits.
void day_xaml_label_show_elided(void* h, const char* shown, const char* full) {
    auto tb = elem(h).try_as<WUXC::TextBlock>();
    if (!tb) return;
    guard([&] {
        tb.Inlines().Clear();
        tb.Text(hs(shown));
        WUXA::AutomationProperties::SetName(tb, hs(full));
    });
}
// The width `text` takes on one line in the label's own font and spacing, for the elision above.
double day_xaml_label_text_width(void* h, const char* text) {
    double w = 0;
    guard([&] {
        auto tb = elem(h).try_as<WUXC::TextBlock>();
        if (!tb) return;
        WUXC::TextBlock probe;
        probe.FontSize(tb.FontSize());
        probe.FontFamily(tb.FontFamily());
        probe.FontWeight(tb.FontWeight());
        probe.FontStyle(tb.FontStyle());
        probe.CharacterSpacing(tb.CharacterSpacing());
        probe.TextWrapping(WUX::TextWrapping::NoWrap);
        probe.Text(hs(text));
        probe.Measure({std::numeric_limits<float>::infinity(), std::numeric_limits<float>::infinity()});
        w = probe.DesiredSize().Width;
    });
    return w;
}
// The label's base reading direction (docs/localization.md "Direction of a subtree"), and its
// paragraph alignment re-read against it: 0 leading, 1 center, 2 trailing, 3 justified.
// XAML's Left and Right are the start and end edges of the element's own flow direction.
void day_xaml_label_set_direction(void* h, int rtl, int align) {
    auto tb = elem(h).try_as<WUXC::TextBlock>();
    if (!tb) return;
    guard([&] {
        tb.FlowDirection(rtl ? WUX::FlowDirection::RightToLeft : WUX::FlowDirection::LeftToRight);
        tb.TextAlignment(align == 1   ? WUX::TextAlignment::Center
                         : align == 2 ? WUX::TextAlignment::Right
                         : align == 3 ? WUX::TextAlignment::Justify
                                      : WUX::TextAlignment::Left);
    });
}
// A leaf control's reading direction: which side a slider fills from, where a toggle's knob
// starts, a field's base direction. Never a panel, whose FlowDirection would mirror the frames
// Day placed inside it a second time.
void day_xaml_set_flow_direction(void* h, int rtl) {
    auto fe = elem(h).try_as<FrameworkElement>();
    if (!fe || fe.try_as<WUXC::Panel>()) return;
    guard([&] { fe.FlowDirection(rtl ? WUX::FlowDirection::RightToLeft : WUX::FlowDirection::LeftToRight); });
}
// Selection reports (docs/text.md "Selection"): the selection's UTF-16 offsets into the label's
// text, start <= end, each time it changes; equal offsets when it is cleared.
typedef void (*DaySelectionCb)(unsigned long long id, int start, int end);
void day_xaml_label_report_selection(void* h, unsigned long long id, DaySelectionCb cb) {
    auto tb = elem(h).try_as<WUXC::TextBlock>();
    if (!tb) return;
    guard([&] {
        auto last = std::make_shared<std::pair<int, int>>(-1, -1);
        tb.SelectionChanged([id, cb, last](WF::IInspectable const& sender, WUX::RoutedEventArgs const&) {
            try {
                auto t = sender.as<WUXC::TextBlock>();
                int a = 0, b = 0;
                auto start = t.SelectionStart(), end = t.SelectionEnd();
                if (start && end) {
                    const int origin = t.ContentStart().Offset();
                    a = start.Offset() - origin;
                    b = end.Offset() - origin;
                }
                if (a > b) std::swap(a, b);
                if (a < 0) a = 0;
                if (last->first == a && last->second == b) return;
                *last = {a, b};
                cb(id, a, b);
            } catch (...) {
            }
        });
    });
}

// Bundled custom font (§18.4): `spec` is a FontFamily source string of the form
// "ms-appx:///fonts/<file>#<family>". Unpackaged system XAML rejects `file://`/absolute font
// locations (like BitmapImage), so the Rust side stages the font under `<exe>/fonts/` and hands us
// the `ms-appx:///` URI XAML resolves against the executable directory. An unresolved source leaves
// the inherited (default) font.
void day_xaml_label_set_font_family(void* h, const char* spec) {
    if (auto tb = elem(h).try_as<WUXC::TextBlock>()) {
        tb.FontFamily(WUXM::FontFamily(hs(spec)));
    }
}

// ---- button ----

void* day_xaml_button_new(const char* title, unsigned long long id, void (*cb)(unsigned long long)) {
    WUXC::Button b;
    b.Content(winrt::box_value(hs(title)));
    b.Click([id, cb](WF::IInspectable const&, WUX::RoutedEventArgs const&) { cb(id); });
    return boxh(b);
}

// `ButtonProps::selected`, per button: the state day_xaml_button_set_selected applied, restored
// after a style change and read back as `checked`; and a tinted button's colors, which a
// deselection puts back. Both are dropped with the node (day_xaml_free).
static std::map<void*, bool> g_button_selected;
static std::map<void*, std::pair<unsigned, unsigned>> g_button_tint;
// Plain buttons, and buttons whose content is their icon alone (day_xaml_button_set_content):
// together they decide a plain icon button's insets (fit_plain_button). Dropped with the node.
static std::set<void*> g_button_plain;
static std::set<void*> g_button_icon_only;

// Insets for a plain button. The stock template pads its content by 11 px left and right, which
// a borderless button has no bezel to need; inside a small frame (a 26 px close button on a
// card) those insets alone leave the glyph no room, and the layout clip drops it entirely. A
// plain button that shows only its icon takes the even, tight inset of a Fluent icon button,
// so its glyph stays centered and whole down to about its own size. Text keeps the stock
// insets, which give a plain text button its usual hover target.
static void fit_plain_button(void* h) {
    auto b = elem(h).try_as<WUXC::Button>();
    if (!b) return;
    if (g_button_plain.count(h) && g_button_icon_only.count(h)) {
        b.Padding(WUX::ThicknessHelper::FromUniformLength(3.0));
    } else {
        b.ClearValue(WUXC::Control::PaddingProperty());
    }
}

// A plain Button has no checked state, so the selected look is the theme's accent fill and
// the foreground it pairs with it, the treatment a chosen item gets; off restores the stock
// look, the button's tint, or a plain button's clear fill. A ToggleButton (none are made here, but a tweak may) takes its own.
static void apply_button_selected(void* h, bool on) {
    auto b = elem(h).try_as<WUXC::Button>();
    if (!b) return;
    if (auto tb = b.try_as<WUXCP::ToggleButton>()) {
        tb.IsChecked(on);
        return;
    }
    if (on) {
        auto res = WUX::Application::Current().Resources();
        auto bg = winrt::box_value(winrt::hstring(L"SystemControlHighlightAccentBrush"));
        auto fg = winrt::box_value(winrt::hstring(L"SystemControlHighlightAltChromeWhiteBrush"));
        if (res.HasKey(bg)) {
            if (auto brush = res.Lookup(bg).try_as<WUXM::Brush>()) b.Background(brush);
        }
        if (res.HasKey(fg)) {
            if (auto brush = res.Lookup(fg).try_as<WUXM::Brush>()) b.Foreground(brush);
        }
        return;
    }
    b.ClearValue(WUXC::Control::BackgroundProperty());
    b.ClearValue(WUXC::Control::ForegroundProperty());
    auto tint = g_button_tint.find(h);
    if (tint != g_button_tint.end()) {
        b.Background(brush_bits(tint->second.first));
        b.Foreground(brush_bits(tint->second.second));
    } else if (g_button_plain.count(h)) {
        b.Background(brush_bits(0));
    }
}
void day_xaml_button_set_selected(void* h, int on) {
    guard([&] {
        g_button_selected[h] = on != 0;
        apply_button_selected(h, on != 0);
    });
}

/// Style a button in place: kind 0 automatic, 1 bordered, 2 prominent, 3 tinted, 4 plain,
/// 5 transparent hit target over custom artwork.
///
/// Plain is the borderless button: a transparent fill and border at rest, so it draws only its
/// content on whatever lies behind it, while the template's pointer-over and pressed states
/// still bring up the theme's own fill as feedback. XAML has no stock borderless Button style,
/// and a local brush is the same seam a tint uses, so it stays a Button in every other respect.
///
/// Prominent takes the resource set's AccentButtonStyle where it exists. A tint sets Background
/// and Foreground on the Button, which leaves it a Button — its pointer-over and pressed visual
/// states, focus rectangle, keyboard activation and automation peer are all still XAML's.
///
/// The pressed state is the caveat worth knowing: the default template's PointerOver/Pressed
/// brushes come from the theme, and a local Background wins over them, so a tinted button dims
/// less than a stock one. Setting per-state brushes needs a full template, which would replace
/// the control rather than style it.
void day_xaml_button_set_style(void* h, int kind, unsigned argb, unsigned fg_argb) {
    auto b = elem(h).try_as<WUXC::Button>();
    if (!b) return;
    b.ClearValue(WUXC::Control::BackgroundProperty());
    b.ClearValue(WUXC::Control::ForegroundProperty());
    b.ClearValue(WUXC::Control::BorderBrushProperty());
    b.ClearValue(WUX::FrameworkElement::StyleProperty());
    g_button_tint.erase(h);
    g_button_plain.erase(h);
    // Keep the native hover and press fills for ordinary plain buttons only.
    // For custom content the artwork itself dims under the transparent control.
    const bool plain = kind == 4 || kind == 5;
    static const wchar_t* const plain_state_keys[] = {
        L"ButtonBackgroundDisabled", L"ButtonBorderBrushDisabled",
        L"ButtonBorderBrushPointerOver", L"ButtonBorderBrushPressed",
    };
    auto resources = b.Resources();
    auto clear_fill = [&](const wchar_t* key, bool clear) {
        auto boxed = winrt::box_value(winrt::hstring(key));
        if (clear) resources.Insert(boxed, brush_bits(0));
        else if (resources.HasKey(boxed)) resources.Remove(boxed);
    };
    for (auto key : plain_state_keys) clear_fill(key, plain);
    clear_fill(L"ButtonBackgroundPointerOver", kind == 5);
    clear_fill(L"ButtonBackgroundPressed", kind == 5);
    if (plain) {
        g_button_plain.insert(h);
        b.Background(brush_bits(0));
        b.BorderBrush(brush_bits(0));
    }
    fit_plain_button(h);
    if (kind == 2) {
        auto res = WUX::Application::Current().Resources();
        auto key = winrt::box_value(winrt::hstring(L"AccentButtonStyle"));
        if (res.HasKey(key)) {
            if (auto style = res.Lookup(key).try_as<WUX::Style>()) b.Style(style);
        }
    } else if (kind == 3) {
        // `brush_bits` is this file's own 0xAARRGGBB → SolidColorBrush helper.
        g_button_tint[h] = { argb, fg_argb };
        b.Background(brush_bits(argb));
        b.Foreground(brush_bits(fg_argb));
    }
    // A selected button keeps its selected look across a restyle.
    auto selected = g_button_selected.find(h);
    if (selected != g_button_selected.end() && selected->second) apply_button_selected(h, true);
}
void day_xaml_button_set_title(void* h, const char* t) {
    if (auto b = elem(h).try_as<WUXC::Button>()) {
        b.Content(winrt::box_value(hs(t)));
        // A text title replaces any icon content.
        g_button_icon_only.erase(h);
        fit_plain_button(h);
    }
}

#ifdef DAY_WINUI
// Report changes to IsExpanded from native input, including UI Automation.
static bool g_disclosure_writing = false;
void* day_xaml_disclosure_new(const char* title, int expanded, unsigned long long id,
                              void (*changed)(unsigned long long, int)) {
    WUXC::Expander control;
    control.Header(winrt::box_value(hs(title)));
    control.Padding(WUX::ThicknessHelper::FromUniformLength(0.0));
    control.HorizontalContentAlignment(WUX::HorizontalAlignment::Stretch);
    control.VerticalContentAlignment(WUX::VerticalAlignment::Top);
    control.IsExpanded(expanded != 0);
    control.RegisterPropertyChangedCallback(WUXC::Expander::IsExpandedProperty(),
        [id, changed](WUX::DependencyObject const& sender, WUX::DependencyProperty const&) {
            if (!g_disclosure_writing) changed(id, sender.as<WUXC::Expander>().IsExpanded());
        });
    return boxh(control);
}
void day_xaml_measure(void*, double, double, double*, double*);
void day_xaml_disclosure_measure_header(void* h, double width, double* w, double* height) {
    // Measuring the control first loads its theme and template even on the first layout,
    // when ApplyTemplate alone can still leave the visual tree empty.
    day_xaml_measure(h, width, -1.0, w, height);
    guard([&] {
        auto control = elem(h).as<WUXC::Expander>();
        if (WUXM::VisualTreeHelper::GetChildrenCount(control) == 0) return;
        auto root = WUXM::VisualTreeHelper::GetChild(control, 0);
        const int count = WUXM::VisualTreeHelper::GetChildrenCount(root);
        for (int i = 0; i < count; ++i) {
            auto child = WUXM::VisualTreeHelper::GetChild(root, i).try_as<FrameworkElement>();
            if (!child || child.Name() != L"ExpanderHeader") continue;
            const float inf = std::numeric_limits<float>::infinity();
            child.Measure({width < 0 ? inf : static_cast<float>(width), inf});
            auto header = child.DesiredSize();
            if (header.Width > 0 && header.Height > 0) {
                *w = header.Width;
                *height = header.Height;
            }
            break;
        }
    });
}
void day_xaml_disclosure_title(void* h, const char* title) {
    elem(h).as<WUXC::Expander>().Header(winrt::box_value(hs(title)));
}
void day_xaml_disclosure_expanded(void* h, int expanded) {
    auto control = elem(h).as<WUXC::Expander>();
    if (control.IsExpanded() == (expanded != 0)) return;
    g_disclosure_writing = true;
    control.IsExpanded(expanded != 0);
    g_disclosure_writing = false;
}
#endif

// ---- toggle (ToggleSwitch) ----

void* day_xaml_toggle_new(int on, unsigned long long id, void (*cb)(unsigned long long, int)) {
    WUXC::ToggleSwitch t;
    t.IsOn(on != 0);
    t.OnContent(winrt::box_value(winrt::hstring{}));
    t.OffContent(winrt::box_value(winrt::hstring{}));
    // The default style reserves 154px (MinWidth) for the On/Off text beside the knob. Day's
    // toggle has no such text, so the control is the knob alone (40px), like every other
    // toolkit's switch: with the floor left in place a `labeled` pair in a narrow wrapped row
    // overran its container by the empty text column (conformance
    // `wrapped-controls-stay-inside-row`).
    t.MinWidth(0.0);
    t.Toggled([id, cb](WF::IInspectable const& s, WUX::RoutedEventArgs const&) {
        cb(id, s.as<WUXC::ToggleSwitch>().IsOn() ? 1 : 0);
    });
    return boxh(t);
}
// A toggle drawn as a check box (`ToggleStyle::Checkbox`), with no content: the row's label
// names it. Checked and Unchecked fire for Day's own writes too; the toggle piece drops a report
// of the value it already holds.
void* day_xaml_checkbox_new(int on, unsigned long long id, void (*cb)(unsigned long long, int)) {
    WUXC::CheckBox c;
    c.IsChecked(on != 0);
    c.MinWidth(0.0);
    c.Checked([id, cb](WF::IInspectable const&, WUX::RoutedEventArgs const&) { cb(id, 1); });
    c.Unchecked([id, cb](WF::IInspectable const&, WUX::RoutedEventArgs const&) { cb(id, 0); });
    return boxh(c);
}
void day_xaml_toggle_set(void* h, int on) {
    if (auto t = elem(h).try_as<WUXC::ToggleSwitch>()) {
        if (t.IsOn() != (on != 0)) t.IsOn(on != 0);
    } else if (auto c = elem(h).try_as<WUXC::CheckBox>()) {
        auto now = c.IsChecked();
        if (!now || now.Value() != (on != 0)) c.IsChecked(on != 0);
    }
}

// ---- slider (native double range: day passes the app's f64 min/max/step/value straight through) ----

// Set while day itself moves a slider (`day_xaml_slider_set`). XAML raises ValueChanged from
// inside the Value setter, so without this every value the app binds came back as a drag: the
// slider front-end hands a ValueChanged to the binding as the user's preview, and a binding that
// acts on one (a media scrubber seeking to the thumb) then answered each of its own position
// updates with a seek. Echo suppression is the backend's duty (DESIGN.md §4.4), as the Qt
// slider's `suppress` flag and AppKit's action-only-on-user-input already provide.
static bool g_slider_writing = false;

// `cb(id, value, committed)`: `committed != 0` marks the value the user settled on, as against
// the stream a drag produces (day-spec `Event::ValueCommitted`).
void* day_xaml_slider_new(double value, double min, double max, double step, unsigned long long id,
                           void (*cb)(unsigned long long, double, int)) {
    WUXC::Slider s;
    // XAML's Slider.Value/Minimum/Maximum/StepFrequency are all `double`, so day drives it in the
    // app's real units directly (like the GTK backend's Scale) — no 0..1000 integer-tick mapping.
    // That indirection only exists in the Qt backend because its QSlider is integer-only. Set the
    // bounds before the value so XAML doesn't clamp the value against the default 0..100 range.
    s.Minimum(min);
    s.Maximum(max);
    // StepFrequency governs keyboard/drag snapping; day passes the app's step (or a fine
    // 1/1000-of-range default, matching GTK) so the slider stays effectively continuous.
    if (step > 0.0) s.StepFrequency(step);
    // Day has the app render the value itself (the GTK backend likewise hides its native readout via
    // set_draw_value(false)), so suppress XAML's thumb tooltip rather than duplicate it.
    s.IsThumbToolTipEnabled(false);
    s.Value(value);
    s.ValueChanged([id, cb](WF::IInspectable const& sender,
                            WUXCP::RangeBaseValueChangedEventArgs const&) {
        if (g_slider_writing) return;
        cb(id, sender.as<WUXC::Slider>().Value(), 0);
    });
    // XAML gives a Slider no "drag ended" event. What it does give is the thumb's pointer
    // capture: the control takes it on press and loses it on release (or on the gesture being
    // cancelled), so PointerCaptureLost is the end of a drag. Keyboard steps never take capture,
    // so KeyUp covers those — arrow/Page keys move by StepFrequency and are settled on release.
    s.PointerCaptureLost([id, cb](WF::IInspectable const& sender, WUX::Input::PointerRoutedEventArgs const&) {
        cb(id, sender.as<WUXC::Slider>().Value(), 1);
    });
    s.KeyUp([id, cb](WF::IInspectable const& sender, WUX::Input::KeyRoutedEventArgs const&) {
        cb(id, sender.as<WUXC::Slider>().Value(), 1);
    });
    return boxh(s);
}
void day_xaml_slider_set(void* h, double value) {
    if (auto s = elem(h).try_as<WUXC::Slider>()) {
        if (s.Value() == value) return;
        struct Writing {
            Writing() { g_slider_writing = true; }
            ~Writing() { g_slider_writing = false; }
        } writing;
        s.Value(value);
    }
}

// ---- progress (determinate ProgressBar 0..1000, or indeterminate ProgressRing) ----

void* day_xaml_progress_new(int determinate, int value) {
    if (determinate) {
        WUXC::ProgressBar b;
        b.Minimum(0);
        b.Maximum(1000);
        b.IsIndeterminate(false);
        b.Value(value);
        return boxh(b);
    }
    WUXC::ProgressRing r;
    r.IsActive(true);
    // WinUI's unloaded template has no intrinsic size. Reserve a 20-DIP minimum
    // for the built-in spinner, including its first measure.
    r.MinWidth(20.0);
    r.MinHeight(20.0);
    return boxh(r);
}
int day_xaml_progress_is_ring(void* h) {
    return elem(h).try_as<WUXC::ProgressRing>() ? 1 : 0;
}
void day_xaml_progress_set(void* h, int value) {
    if (auto b = elem(h).try_as<WUXC::ProgressBar>())
        if (static_cast<int>(b.Value()) != value) b.Value(value);
}

// ---- the navigation suite (docs/navigation.md): a Pivot owns its page content ----

void* day_xaml_tabs_new(unsigned long long id, void (*cb)(unsigned long long, int)) {
    WUXC::Pivot p;
    p.SelectionChanged([id, cb](winrt::Windows::Foundation::IInspectable const& s,
                                WUXC::SelectionChangedEventArgs const&) {
        cb(id, s.as<WUXC::Pivot>().SelectedIndex());
    });
    return boxh(p);
}
void day_xaml_tabs_add_page(void* tabs, void* page, const char* title, int index) {
    auto p = elem(tabs).as<WUXC::Pivot>();
    WUXC::PivotItem item;
    item.Header(winrt::box_value(hs(title)));
    item.Content(elem(page));
    auto items = p.Items();
    if (index < 0 || static_cast<uint32_t>(index) >= items.Size()) items.Append(item);
    else items.InsertAt(static_cast<uint32_t>(index), item);
}
// Data-driven tabs (docs/navigation.md): drop a page's PivotItem. The item must release its
// Content first — the page widget survives the removal (Day owns and disposes it).
void day_xaml_tabs_remove_page(void* tabs, void* page) {
    auto p = elem(tabs).as<WUXC::Pivot>();
    auto items = p.Items();
    WF::IInspectable target = elem(page);
    for (uint32_t i = 0; i < items.Size(); ++i) {
        auto item = items.GetAt(i).try_as<WUXC::PivotItem>();
        if (item && item.Content() == target) {
            item.Content(nullptr);
            items.RemoveAt(i);
            return;
        }
    }
}
void day_xaml_tabs_set_current(void* tabs, int index) {
    elem(tabs).as<WUXC::Pivot>().SelectedIndex(index);
}
void day_xaml_tabs_content_size(void* tabs, double* w, double* h) {
    auto p = elem(tabs).as<WUXC::Pivot>();
    *w = p.ActualWidth();
    double ah = p.ActualHeight();
    *h = ah > 48 ? ah - 48 : ah; // subtract the header strip
}

