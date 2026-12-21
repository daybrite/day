// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0
// Included only by the WinUI build. ItemsRepeater/StackLayout own realization and
// scroll extents; Day owns the contents of each recycled Canvas. Factory callbacks
// only post work, since calling ListSource during XAML layout would re-enter Day.
//
// Section headers (docs/list.md "Sections"): ItemsRepeater has no group headers, so a header
// row is a plain Border around its Canvas, pooled apart from the ItemContainer rows, never
// selected, focused or swiped. A copy of the current section's header is pinned over the
// viewport: one extra Canvas that Day binds to that header row, set beside the template's
// ScrollContentPresenter so it stays put while the rows scroll under it.
namespace {
struct WinuiListCell {
    bool header = false;
    WUXC::Border frame{nullptr}; // a header row's element, in place of `root`
    WUXC::ItemContainer root;
    WUXC::SwipeControl swipe;
    WUXC::Canvas content;
    WUXC::MenuFlyout menu;
    WUXC::SwipeItems leading;
    WUXC::SwipeItems trailing;
    void* handle = nullptr;
    int row = -1;
    uint64_t generation = 0;
    ~WinuiListCell() { if (handle) day_xaml_delete(handle); }
    // The element the repeater places for this cell.
    FrameworkElement element() const {
        return header ? frame.as<FrameworkElement>() : root.as<FrameworkElement>();
    }
};
struct WinuiList {
    WUXC::ScrollViewer scroll;
    WUXC::ItemsRepeater repeater;
    WUXC::StackLayout layout;
    std::vector<std::shared_ptr<WinuiListCell>> cells;
    std::set<int> selection;
    void* host = nullptr;
    int count = 0, focus = 0, pending = -2;
    bool pending_nearest = false;
    // A row scroll's alignment (docs/list.md "Scrolling to a row"): 0 nearest, 1 start, 2 center,
    // 3 end; and whether it animates. An animated scroll is asked for once, not retried per frame.
    int pending_align = 1;
    bool pending_animated = false;
    // Supplementary rows (a list's header, footer, empty state and padding): row chrome like a
    // section header's (none), but never pinned.
    std::set<int> plain;
    winrt::event_token reveal_frame{};
    // While a glide runs: the frame watch that ends it once its view has gone quiet.
    winrt::event_token glide_frame{};
    std::weak_ptr<WinuiListCell> drag;
    uint64_t drag_generation = 0;
    double pitch = 44;
    // Sectioned lists only: the header rows, and the pinned copy of the current one.
    std::set<int> headers;
    double header_pitch = 44;
    WUXC::Border pin{nullptr};
    WUXC::Canvas pin_content{nullptr};
    WUXM::TranslateTransform pin_shift{nullptr};
    WUXM::RectangleGeometry pin_clip{nullptr};
    void* pin_handle = nullptr;
    bool pin_installed = false;
    int pin_want = -1, pin_bound = -1;
    double pin_height = 0;
    bool selectable = false, activatable = false, reorderable = false, syncing = false;
    void (*changed)(void*) = nullptr;
    void (*selected)(void*, int, int) = nullptr;
    void (*offer)(void*, void*, int) = nullptr;
    void (*action)(void*, int, uint64_t, int, int) = nullptr;
    int (*can_move)(void*, int, int) = nullptr;
    void (*moved)(void*, int, int) = nullptr;
    // The reader's own scrolls (docs/list.md "Following the end"). A wheel notch or a scrolling
    // key arms the list; the first view change that moves it within a moment is the reader's,
    // so an input that moves nothing (a wheel at the end) reports nothing. A touch or pen pan is
    // a DirectManipulation started under a contact; the scroll bar raises Scroll only for the
    // user. The list's own BringIntoView raises none of these.
    void (*reader)(void*) = nullptr;
    ULONGLONG armed_at = 0;
    double armed_offset = 0;
    bool contact = false, bar_hooked = false;
    // The list's own animated scroll is running (BringIntoView with animation, until the view
    // settles). A key the reader presses meanwhile stops it before revealing its row: the
    // running animation would otherwise carry on over the key's jump.
    bool gliding = false;
    // The pending jump has glided already: what is left is the landing check, which corrects
    // the position without animation and without moving the keyboard focus.
    bool pending_glided = false;
    // When the running glide last moved (or started), and when the pending row jump was asked
    // for: `day_winui_list_settling` stops counting either once it has gone quiet too long.
    ULONGLONG glide_at = 0, pending_at = 0;
    void notify() { if (host) changed(host); }
    void unwatch_glide() {
        if (!glide_frame.value) return;
        WUXM::CompositionTarget::Rendering(glide_frame);
        glide_frame = {};
    }
    void stop_glide() {
        if (!gliding) return;
        gliding = false;
        unwatch_glide();
        scroll.ChangeView(nullptr, WF::IReference<double>(scroll.VerticalOffset()), nullptr, true);
    }
    void reader_scroll() { if (host && reader) reader(host); }
    void arm() { armed_at = GetTickCount64(); armed_offset = scroll.VerticalOffset(); }
    ~WinuiList() { if (pin_handle) day_xaml_delete(pin_handle); }
};
std::map<void*, std::shared_ptr<WinuiList>> winui_lists;
static std::shared_ptr<WinuiList> winui_list(void* host) {
    auto it = winui_lists.find(host);
    return it == winui_lists.end() ? nullptr : it->second;
}
static std::shared_ptr<WinuiListCell> winui_cell(WinuiList const& list, void* handle) {
    for (auto const& c : list.cells) if (c->handle == handle) return c;
    return nullptr;
}
static int winui_list_modifiers() {
    return ((GetKeyState(VK_CONTROL) & 0x8000) ? 1 : 0)
        | ((GetKeyState(VK_SHIFT) & 0x8000) ? 2 : 0);
}
static bool winui_list_embedded(WF::IInspectable const& source, WinuiListCell const& cell) {
    auto current = source.try_as<WUX::DependencyObject>();
    while (current && current != cell.root) {
        if (current.try_as<WUXC::Control>() && current != cell.swipe) return true;
        current = WUXM::VisualTreeHelper::GetParent(current);
    }
    return false;
}
// A row with no row chrome: a section header or a supplementary row.
static bool winui_list_bare(WinuiList const& l, int row) {
    return l.headers.count(row) != 0 || l.plain.count(row) != 0;
}
// Under a pinned header (docs/list.md "Sections") a row is only in view below it, so a
// reveal brings the row plus that much space above it into view.
static double winui_list_reveal_inset(WinuiList const& list, int row) {
    if (!list.pin || list.headers.count(row)) return 0;
    return list.pin_height > 0 ? list.pin_height : list.header_pitch;
}
static bool winui_list_reveal_landed(WinuiList const& list, int row, bool nearest) {
    auto element = list.repeater.TryGetElement(row).try_as<WUX::FrameworkElement>();
    if (!element || element.ActualWidth() <= 0 || element.ActualHeight() <= 0) return false;
    double inset = winui_list_reveal_inset(list, row);
    auto bounds = element.TransformToVisual(list.scroll).TransformBounds(
        {0, float(-inset), float(element.ActualWidth()), float(element.ActualHeight() + inset)});
    double viewport = list.scroll.ViewportHeight();
    if (nearest) {
        return (bounds.Y >= -.5 && bounds.Y + bounds.Height <= viewport + .5) ||
            (bounds.Y <= 0 && bounds.Y + bounds.Height >= viewport);
    }
    const int align = list.pending < 0 ? 3 : list.pending_align;
    double alignment = align == 3 ? viewport - bounds.Height : align == 2 ? (viewport - bounds.Height) / 2 : 0;
    double offset = list.scroll.VerticalOffset();
    double destination = std::clamp(offset + bounds.Y - alignment, 0.0,
        list.scroll.ScrollableHeight());
    return std::abs(destination - offset) <= .5;
}
static void winui_list_reveal(WinuiList& list) {
    // A running glide is asked nothing more until it ends; its row is checked then.
    if (list.pending == -2 || list.reveal_frame.value || list.gliding || list.count == 0 ||
        list.scroll.ViewportHeight() <= 0) return;
    int row = list.pending < 0 ? list.count - 1 : (std::min)(list.pending, list.count - 1);
    auto element = list.repeater.GetOrCreateElement(row);
    list.repeater.UpdateLayout();
    WUX::BringIntoViewOptions options;
    options.AnimationDesired(list.pending_animated);
    if (!list.pending_nearest) {
        const int align = list.pending < 0 ? 3 : list.pending_align;
        options.VerticalAlignmentRatio(align == 3 ? 1.0 : align == 2 ? 0.5 : 0.0);
    }
    if (double inset = winui_list_reveal_inset(list, row); inset > 0) {
        if (auto fe = element.try_as<WUX::FrameworkElement>()) {
            options.TargetRect(WF::IReference<WF::Rect>(WF::Rect{
                0, float(-inset), float(fe.ActualWidth()), float(fe.ActualHeight() + inset)}));
        }
    }
    int request = list.pending;
    bool nearest = list.pending_nearest;
    element.StartBringIntoView(options);
    if (list.pending_animated) {
        // The platform's own scroll animation runs from here; asking again every frame would
        // restart it. Its ViewChanged frames report the viewport as it goes. The request stays
        // pending: a far row the repeater had not realized can end the glide short of it, so
        // once the view settles the landing check below runs, and moves the rest of the way.
        list.gliding = true;
        list.glide_at = GetTickCount64();
        list.pending_glided = true;
        list.pending_animated = false;
        // The row is fixed now: an end request checks the row that was last when it glided,
        // not one that rows added meanwhile have made last.
        if (list.pending < 0) {
            list.pending = row;
            list.pending_align = 3;
            list.pending_nearest = false;
        }
        // A reveal that moves nothing raises no ViewChanged at all, and one the repeater cuts
        // short may not finish with a final one: a glide whose view has not changed for a
        // moment is over, and its row's landing check runs.
        list.unwatch_glide();
        std::weak_ptr<WinuiList> glider = winui_list(list.host);
        list.glide_frame = WUXM::CompositionTarget::Rendering([glider](auto const&, auto const&) {
            auto l = glider.lock();
            if (!l) return;
            if (!l->gliding) { l->unwatch_glide(); return; }
            if (GetTickCount64() - l->glide_at < 300) return;
            l->gliding = false;
            l->pending_at = GetTickCount64();
            l->unwatch_glide();
            l->notify();
        });
        list.notify();
        return;
    }
    // A queued keyboard jump may not have a container until this request runs.
    if (nearest && !list.pending_glided)
        if (auto c = element.try_as<WUXC::Control>()) c.Focus(WUX::FocusState::Keyboard);
    // ItemsRepeater retains its bring-into-view anchor until Rendering. Another request
    // before that frame can replace the anchor while the first scroll is still pending.
    // Keep the request until its target reaches the viewport. Rendering releases the
    // repeater's anchor, but does not guarantee ScrollViewer has applied the offset yet.
    // Retry on a later frame if it was lost; newer requests replace the queued target.
    // Only post work from Rendering, since it can run inside Day's layout borrow.
    std::weak_ptr<WinuiList> weak = winui_list(list.host);
    list.reveal_frame = WUXM::CompositionTarget::Rendering([weak, request, row, nearest](auto const&, auto const&) {
        if (auto l = weak.lock()) {
            WUXM::CompositionTarget::Rendering(l->reveal_frame);
            l->reveal_frame = {};
            int target = request < 0 ? l->count - 1 : (std::min)(request, l->count - 1);
            if (l->pending == request && l->pending_nearest == nearest && row == target &&
                winui_list_reveal_landed(*l, row, nearest)) l->pending = -2;
            if (l->host && l->pending != -2) l->notify();
        }
    });
    list.notify();
}
// Keyboard travel lands on rows, never headers: keep going the way the key moved, and turn
// back at the end of the list (a header precedes every section, so some row is always near).
static int winui_list_skip_headers(WinuiList const& l, int target, int dir) {
    if ((l.headers.empty() && l.plain.empty()) || dir == 0 || !winui_list_bare(l, target)) return target;
    for (int r = target; r >= 0 && r < l.count; r += dir) if (!winui_list_bare(l, r)) return r;
    for (int r = target - dir; r >= 0 && r < l.count; r -= dir) if (!winui_list_bare(l, r)) return r;
    return target;
}
// The pinned header's ground: opaque, so rows scrolling under it never show through. The
// same page ground an emulated cover takes (day_xaml_cover_ground): the theme resource only
// while the app follows the system scheme, which is the scheme that resource answers for.
static void winui_list_pin_ground(WUXC::Border const& pin) {
    if (!g_forced_theme && !g_app_override) {
        auto res = WUX::Application::Current().Resources();
        auto key = winrt::box_value(winrt::hstring(L"ApplicationPageBackgroundThemeBrush"));
        if (res.HasKey(key)) {
            if (auto brush = res.Lookup(key).try_as<WUXM::Brush>()) { pin.Background(brush); return; }
        }
    }
    pin.Background(WUXM::SolidColorBrush(color_argb(effective_dark() ? 0xFF'202020u : 0xFF'F3F3F3u)));
}
// Put the pinned header beside the ScrollViewer template's ScrollContentPresenter, in the same
// cell, just above it in z-order (the scroll bars stay above both). Outside the scrolled
// content it does not move with the rows, so a scroll never needs a UI-thread catch-up.
static void winui_list_pin_install(WinuiList& l) {
    if (l.pin_installed || !l.pin) return;
    l.scroll.ApplyTemplate();
    WUXC::ScrollContentPresenter presenter{nullptr};
    std::vector<std::pair<WUX::DependencyObject, int>> stack{{l.scroll, 0}};
    while (!presenter && !stack.empty()) {
        auto [at, depth] = stack.back();
        stack.pop_back();
        int n = WUXM::VisualTreeHelper::GetChildrenCount(at);
        for (int i = 0; i < n && !presenter; ++i) {
            auto child = WUXM::VisualTreeHelper::GetChild(at, i);
            presenter = child.try_as<WUXC::ScrollContentPresenter>();
            if (!presenter && depth < 4) stack.push_back({child, depth + 1});
        }
    }
    if (!presenter) return;
    auto panel = WUXM::VisualTreeHelper::GetParent(presenter).try_as<WUXC::Panel>();
    uint32_t index = 0;
    if (!panel || !panel.Children().IndexOf(presenter, index)) return;
    WUXC::Grid::SetRow(l.pin, WUXC::Grid::GetRow(presenter));
    WUXC::Grid::SetRowSpan(l.pin, WUXC::Grid::GetRowSpan(presenter));
    WUXC::Grid::SetColumn(l.pin, WUXC::Grid::GetColumn(presenter));
    WUXC::Grid::SetColumnSpan(l.pin, WUXC::Grid::GetColumnSpan(presenter));
    l.pin.Margin(presenter.Margin());
    panel.Children().InsertAt(index + 1, l.pin);
    l.pin_installed = true;
}
// The template's vertical scroll bar raises Scroll only when the user drags its thumb or
// presses its track or arrows; the view changes it makes are the reader's (docs/list.md
// "Following the end"). The bar exists once the template is applied.
static void winui_list_hook_bar(std::shared_ptr<WinuiList> const& list) {
    if (list->bar_hooked) return;
    list->scroll.ApplyTemplate();
    std::vector<std::pair<WUX::DependencyObject, int>> stack{{list->scroll, 0}};
    while (!stack.empty()) {
        auto [at, depth] = stack.back();
        stack.pop_back();
        int n = WUXM::VisualTreeHelper::GetChildrenCount(at);
        for (int i = 0; i < n; ++i) {
            auto child = WUXM::VisualTreeHelper::GetChild(at, i);
            auto bar = child.try_as<WUXCP::ScrollBar>();
            if (bar && bar.Orientation() == WUXC::Orientation::Vertical) {
                std::weak_ptr<WinuiList> weak = list;
                bar.Scroll([weak](auto const&, WUXCP::ScrollEventArgs const& a) {
                    auto l = weak.lock();
                    if (l && a.ScrollEventType() != WUXCP::ScrollEventType::EndScroll &&
                        std::abs(a.NewValue() - l->scroll.VerticalOffset()) > .5) {
                        l->stop_glide();
                        l->reader_scroll();
                    }
                });
                list->bar_hooked = true;
                return;
            }
            if (!bar && depth < 5) stack.push_back({child, depth + 1});
        }
    }
}
// A realized row's top edge in viewport coordinates.
static bool winui_list_row_top(WinuiList const& l, int row, double& top) {
    for (auto const& c : l.cells) {
        if (c->row != row) continue;
        auto e = c->element();
        if (e.ActualHeight() <= 0) return false;
        top = e.TransformToVisual(l.scroll).TransformPoint({0, 0}).Y;
        return true;
    }
    return false;
}
// Place the pinned header for the current scroll offset: the header of the section holding the
// topmost visible row, hidden while that header row is itself in full view, and pushed up by
// the next header as it arrives. A change of header asks Day for a rebind (`pin_want`); until
// it lands the copy stays hidden rather than show the wrong section.
static void winui_list_pin(WinuiList& l) {
    if (!l.pin) return;
    winui_list_pin_install(l);
    double viewport = l.scroll.ViewportHeight();
    int first = -1;
    for (auto const& c : l.cells) {
        if (c->row < 0 || (first >= 0 && c->row >= first)) continue;
        auto e = c->element();
        double height = e.ActualHeight();
        if (height <= 0) continue;
        double top = e.TransformToVisual(l.scroll).TransformPoint({0, 0}).Y;
        if (top + height > .5 && top < viewport) first = c->row;
    }
    auto next = first < 0 ? l.headers.end() : l.headers.upper_bound(first);
    double top = 0;
    if (first < 0 || next == l.headers.begin() ||
        (winui_list_row_top(l, *std::prev(next), top) && top >= -.5)) {
        l.pin.Visibility(WUX::Visibility::Collapsed);
        return;
    }
    int header = *std::prev(next);
    if (l.pin_want != header) { l.pin_want = header; l.notify(); }
    double shift = 0, arriving = 0;
    if (next != l.headers.end() && winui_list_row_top(l, *next, arriving))
        shift = (std::min)(0.0, arriving - l.pin_height);
    if (l.pin_bound != header || l.pin_height <= 0 || shift <= -l.pin_height) {
        l.pin.Visibility(WUX::Visibility::Collapsed);
        return;
    }
    l.pin.Height(l.pin_height);
    l.pin_shift.Y(shift);
    // The clip is in the pin's own coordinates: keep only the part still inside the viewport.
    l.pin_clip.Rect({0, float(-shift), float((std::max)(0.0, l.scroll.ActualWidth())),
        float(l.pin_height + shift)});
    l.pin.Visibility(WUX::Visibility::Visible);
}
static std::shared_ptr<WinuiListCell> winui_list_make_cell(std::shared_ptr<WinuiList> const& list, bool header) {
    auto cell = std::make_shared<WinuiListCell>();
    cell->handle = boxh(cell->content);
    cell->content.Background(WUXM::SolidColorBrush(color_argb(0)));
    if (header) {
        // No ItemContainer: nothing to select, hover, focus, swipe or drag. Controls inside
        // the header piece still take their own input.
        cell->header = true;
        cell->frame = WUXC::Border();
        cell->frame.Child(cell->content);
        cell->frame.HorizontalAlignment(WUX::HorizontalAlignment::Stretch);
        cell->frame.Height(list->header_pitch);
        list->cells.push_back(cell);
        return cell;
    }
    cell->swipe.Content(cell->content);
    cell->root.Child(cell->swipe);
    // ItemContainer's theme padding is for text templates. Day supplies the complete
    // row (including its padding), so subtracting that chrome clips short/automatic rows.
    cell->root.Padding({0, 0, 0, 0});
    cell->root.MinHeight(0);
    cell->root.HorizontalContentAlignment(WUX::HorizontalAlignment::Stretch);
    cell->root.VerticalContentAlignment(WUX::VerticalAlignment::Stretch);
    cell->swipe.Padding({0, 0, 0, 0});
    cell->swipe.MinHeight(0);
    cell->swipe.HorizontalContentAlignment(WUX::HorizontalAlignment::Stretch);
    cell->swipe.VerticalContentAlignment(WUX::VerticalAlignment::Stretch);
    cell->root.Height(list->pitch);
    cell->root.HorizontalAlignment(WUX::HorizontalAlignment::Stretch);
    cell->root.IsTabStop(list->selectable || list->activatable);
    cell->root.ContextFlyout(cell->menu);
    std::weak_ptr<WinuiList> weak = list;
    std::weak_ptr<WinuiListCell> wc = cell;
    // ItemContainer's automation peer writes IsSelected directly. Feed that back
    // through the same model as pointer/keyboard selection, without echoing our paint.
    cell->root.RegisterPropertyChangedCallback(WUXC::ItemContainer::IsSelectedProperty(),
        [weak, wc](auto const&, auto const&) {
            auto l = weak.lock(); auto c = wc.lock();
            if (l && l->host && !l->syncing && c && c->row >= 0 && l->selectable)
                l->selected(l->host, c->row, c->root.IsSelected() ? 32 : 64);
        });
    cell->root.Tapped([weak, wc](auto const&, WUXIn::TappedRoutedEventArgs const& e) {
        auto l = weak.lock(); auto c = wc.lock();
        if (!l || !l->host || !c || c->row < 0 || winui_list_embedded(e.OriginalSource(), *c)) return;
        l->focus = c->row;
        c->root.Focus(WUX::FocusState::Pointer);
        if (l->selectable) l->selected(l->host, c->row, winui_list_modifiers());
    });
    cell->root.DoubleTapped([weak, wc](auto const&, WUXIn::DoubleTappedRoutedEventArgs const& e) {
        auto l = weak.lock(); auto c = wc.lock();
        if (l && l->host && c && c->row >= 0 && l->activatable && !winui_list_embedded(e.OriginalSource(), *c))
            l->selected(l->host, c->row, 4);
    });
    cell->root.GotFocus([weak, wc](auto const&, auto const&) {
        if (auto l = weak.lock()) if (auto c = wc.lock()) if (c->row >= 0) l->focus = c->row;
    });
    cell->root.PointerPressed([weak, wc](auto const&, auto const&) {
        auto l = weak.lock(); auto c = wc.lock();
        if (l && l->host && c && c->row >= 0) l->offer(l->host, c->handle, c->row);
    });
    // Refresh menus opened with the keyboard as well as those opened by a pointer.
    cell->menu.Opening([weak, wc](auto const&, auto const&) {
        auto l = weak.lock(); auto c = wc.lock();
        if (l && l->host && c && c->row >= 0) l->offer(l->host, c->handle, c->row);
    });
    if (list->reorderable) {
        using Operation = winrt::Windows::ApplicationModel::DataTransfer::DataPackageOperation;
        cell->root.CanDrag(true);
        cell->root.AllowDrop(true);
        cell->root.DragStarting([weak, wc](auto const&, WUX::DragStartingEventArgs const& e) {
            auto l = weak.lock(); auto c = wc.lock();
            if (!l || !l->host || !c || c->row < 0 || l->can_move(l->host, c->row, c->row) < 0) {
                e.Cancel(true); return;
            }
            l->drag = c; l->drag_generation = c->generation;
            e.Data().SetText(L"Day list row");
            e.Data().RequestedOperation(Operation::Move);
        });
        cell->root.DropCompleted([weak](auto const&, auto const&) {
            if (auto l = weak.lock()) l->drag.reset();
        });
        cell->root.DragOver([weak, wc](auto const&, WUX::DragEventArgs const& e) {
            auto l = weak.lock(); auto c = wc.lock();
            if (!l || !l->host || !c || c->row < 0) return;
            auto from = l->drag.lock();
            if (!from || from->generation != l->drag_generation || from->row < 0) return;
            e.AcceptedOperation(l->can_move(l->host, from->row, c->row) >= 0 ? Operation::Move : Operation::None);
            e.Handled(true);
        });
        cell->root.Drop([weak, wc](auto const&, WUX::DragEventArgs const& e) {
            auto l = weak.lock(); auto c = wc.lock();
            if (!l || !l->host || !c || c->row < 0) return;
            auto from = l->drag.lock(); l->drag.reset();
            if (!from || from->generation != l->drag_generation || from->row < 0) return;
            int target = l->can_move(l->host, from->row, c->row);
            if (target >= 0 && target != from->row) l->moved(l->host, from->row, target);
            e.Handled(true);
        });
    }
    list->cells.push_back(cell);
    return cell;
}
struct WinuiListFactory : winrt::implements<WinuiListFactory, WUX::IElementFactory> {
    std::weak_ptr<WinuiList> list;
    explicit WinuiListFactory(std::shared_ptr<WinuiList> const& value) : list(value) {}
    UIElement GetElement(WUX::ElementFactoryGetArgs const& args) {
        auto l = list.lock();
        if (!l) return nullptr;
        int row = winrt::unbox_value<int>(args.Data());
        bool header = winui_list_bare(*l, row);
        std::shared_ptr<WinuiListCell> cell;
        for (auto const& c : l->cells) if (c->row < 0 && c->header == header) { cell = c; break; }
        if (!cell) cell = winui_list_make_cell(l, header);
        cell->row = row;
        ++cell->generation;
        if (header) {
            cell->frame.Height(l->header_pitch);
        } else {
            l->syncing = true;
            cell->root.IsSelected(l->selection.count(cell->row) != 0);
            l->syncing = false;
            cell->root.Height(l->pitch);
        }
        l->notify();
        return cell->element();
    }
    void RecycleElement(WUX::ElementFactoryRecycleArgs const& args) {
        if (auto l = list.lock()) {
            for (auto const& c : l->cells) if (c->element() == args.Element()) {
                c->row = -1;
                ++c->generation;
                if (c->header) break;
                c->swipe.Close();
                c->menu.Hide();
                // Old action closures must never follow this physical cell to a new row.
                c->menu.Items().Clear();
                c->swipe.LeftItems(nullptr); c->swipe.RightItems(nullptr);
                break;
            }
            l->notify();
        }
    }
};
} // namespace

extern "C" {
struct DayWinuiListCell {
    void* cell;
    int row;
    uint64_t generation;
    double width;
    int visible;
};
void* day_winui_list_new(double pitch, int selectable, int activatable, int reorderable,
    void (*changed)(void*), void (*selected)(void*, int, int),
    void (*offer)(void*, void*, int), void (*action)(void*, int, uint64_t, int, int),
    int (*can_move)(void*, int, int), void (*moved)(void*, int, int), void (*reader)(void*)) {
    auto l = std::make_shared<WinuiList>();
    l->pitch = pitch; l->selectable = selectable != 0; l->activatable = activatable != 0;
    l->reorderable = reorderable != 0;
    l->changed = changed; l->selected = selected; l->offer = offer; l->action = action;
    l->can_move = can_move; l->moved = moved; l->reader = reader;
    l->layout.Orientation(WUXC::Orientation::Vertical);
    l->repeater.Layout(l->layout);
    l->repeater.ItemTemplate(winrt::make<WinuiListFactory>(l));
    l->repeater.VerticalCacheLength(1.0);
    l->scroll.HorizontalScrollMode(WUXC::ScrollMode::Disabled);
    l->scroll.HorizontalScrollBarVisibility(WUXC::ScrollBarVisibility::Disabled);
    l->scroll.VerticalScrollMode(WUXC::ScrollMode::Enabled);
    l->scroll.VerticalScrollBarVisibility(WUXC::ScrollBarVisibility::Auto);
    l->scroll.Content(l->repeater);
    l->scroll.IsTabStop(true);
    l->host = boxh(l->scroll);
    winui_lists.emplace(l->host, l);
    std::weak_ptr<WinuiList> weak = l;
    // The pinned header moves here, in step with the scroll; Day's pass only rebinds it.
    l->scroll.ViewChanged([weak](auto const&, WUXC::ScrollViewerViewChangedEventArgs const& a) {
        if (auto l = weak.lock()) {
            // A wheel or key armed the list and the view moved: the reader's scroll, reported
            // before the viewport report this change schedules.
            if (l->armed_at && GetTickCount64() - l->armed_at < 250 &&
                std::abs(l->scroll.VerticalOffset() - l->armed_offset) > .5) {
                l->armed_at = 0;
                l->reader_scroll();
            }
            if (l->gliding && !a.IsIntermediate()) {
                // The glide is over: its row's landing check runs with the pass this asks for.
                l->gliding = false;
                l->pending_at = GetTickCount64();
                l->unwatch_glide();
            } else if (l->gliding) {
                l->glide_at = GetTickCount64();
            }
            winui_list_pin(*l);
            l->notify();
        }
    });
    l->scroll.SizeChanged([weak](auto const&, auto const&) {
        if (auto l = weak.lock()) { winui_list_pin(*l); l->notify(); }
    });
    l->scroll.Loaded([weak](auto const&, auto const&) {
        if (auto l = weak.lock()) { winui_list_hook_bar(l); l->notify(); }
    });
    // A mouse wheel or a touchpad's wheel messages. The ScrollViewer handles the event, so the
    // handler hears handled ones too; a horizontal wheel or Ctrl (zoom) moves no rows.
    day_observe(l->scroll, UIElement::PointerWheelChangedEvent(),
        [weak](WF::IInspectable const&, WUXIn::PointerRoutedEventArgs const& a) {
            auto l = weak.lock();
            if (!l) return;
            auto props = a.GetCurrentPoint(l->scroll).Properties();
            if (props.IsHorizontalMouseWheel() || props.MouseWheelDelta() == 0 ||
                (a.KeyModifiers() & WS::VirtualKeyModifiers::Control) != WS::VirtualKeyModifiers::None)
                return;
            l->arm();
        });
    // A finger or pen on the list: the DirectManipulation that starts under it is the reader's
    // pan. The system cancels the pointer when the pan takes over, so the contact ends with the
    // release or with the manipulation, not with the cancel.
    day_observe(l->scroll, UIElement::PointerPressedEvent(),
        [weak](WF::IInspectable const&, WUXIn::PointerRoutedEventArgs const& a) {
            if (auto l = weak.lock())
                if (a.Pointer().PointerDeviceType() != DayPointerDeviceType::Mouse) l->contact = true;
        });
    day_observe(l->scroll, UIElement::PointerReleasedEvent(),
        [weak](WF::IInspectable const&, WUXIn::PointerRoutedEventArgs const&) {
            if (auto l = weak.lock()) l->contact = false;
        });
    l->scroll.DirectManipulationStarted([weak](auto const&, auto const&) {
        if (auto l = weak.lock(); l && l->contact) l->reader_scroll();
    });
    l->scroll.DirectManipulationCompleted([weak](auto const&, auto const&) {
        if (auto l = weak.lock()) l->contact = false;
    });
    l->scroll.PreviewKeyDown([weak](auto const&, WUXIn::KeyRoutedEventArgs const& e) {
        auto l = weak.lock();
        if (!l || !l->host || l->count == 0) return;
        // Intercept list navigation before ScrollViewer/ItemContainer consume it
        // or move focus; leave embedded editors' keys to those controls.
        if (e.OriginalSource() != l->scroll) {
            for (auto const& c : l->cells) if (c->row == l->focus && winui_list_embedded(e.OriginalSource(), *c)) return;
        }
        auto key = e.Key(); int target = l->focus, mods = winui_list_modifiers(), dir = 0;
        if (key == WS::VirtualKey::Enter) {
            if (!l->activatable) return;
            l->selected(l->host, target, 4);
        } else if (key == WS::VirtualKey::A && (mods & 1) && l->selectable) {
            l->selected(l->host, target, 16);
        } else {
            if (key == WS::VirtualKey::Up) --target, dir = -1;
            else if (key == WS::VirtualKey::Down) ++target, dir = 1;
            else if (key == WS::VirtualKey::Home) target = 0, dir = 1;
            else if (key == WS::VirtualKey::End) target = l->count - 1, dir = -1;
            else if (key == WS::VirtualKey::PageUp) target -= (std::max)(1, int(l->scroll.ViewportHeight() / l->pitch)), dir = -1;
            else if (key == WS::VirtualKey::PageDown) target += (std::max)(1, int(l->scroll.ViewportHeight() / l->pitch)), dir = 1;
            else if (key != WS::VirtualKey::Space || !l->selectable) return;
            target = winui_list_skip_headers(*l, std::clamp(target, 0, l->count - 1), dir);
            // A key that brings a row out of view into it scrolls for the reader.
            l->stop_glide();
            l->arm();
            l->focus = target; l->pending = target; l->pending_at = GetTickCount64();
            l->pending_glided = false;
            l->pending_nearest = true;
            l->pending_animated = false;
            winui_list_reveal(*l);
            if (l->selectable && (!(mods & 1) || key == WS::VirtualKey::Space)) l->selected(l->host, target, mods);
        }
        e.Handled(true);
    });
    return l->host;
}
void day_winui_list_forget(void* host) {
    guard([&] {
        auto l = winui_list(host); if (!l) return;
        if (l->reveal_frame.value) {
            WUXM::CompositionTarget::Rendering(l->reveal_frame);
            l->reveal_frame = {};
        }
        l->unwatch_glide();
        l->host = nullptr;
        if (l->pin) {
            if (auto panel = WUXM::VisualTreeHelper::GetParent(l->pin).try_as<WUXC::Panel>()) {
                uint32_t index = 0;
                if (panel.Children().IndexOf(l->pin, index)) panel.Children().RemoveAt(index);
            }
            l->pin.Child(nullptr);
        }
        l->repeater.ItemsSource(nullptr);
        l->repeater.ItemTemplate(nullptr);
        l->scroll.Content(nullptr);
        winui_lists.erase(host);
    });
}
void day_winui_list_frame(void* host, double width, double height) {
    guard([&] { if (auto l = winui_list(host)) { l->scroll.Width(width); l->scroll.Height(height); } });
}
void day_winui_list_reload(void* host, int count) {
    guard([&] {
        auto l = winui_list(host); if (!l) return;
        l->count = count;
        l->drag.reset();
        std::vector<WF::IInspectable> rows;
        rows.reserve(count);
        for (int i = 0; i < count; ++i) rows.push_back(winrt::box_value(i));
        l->repeater.ItemsSource(winrt::single_threaded_observable_vector<WF::IInspectable>(std::move(rows)));
        l->focus = std::clamp(l->focus, 0, (std::max)(0, count - 1));
    });
}
void day_winui_list_layout(void* host) {
    guard([&] { if (auto l = winui_list(host)) { l->scroll.UpdateLayout(); winui_list_reveal(*l); } });
}
int day_winui_list_cells(void* host, DayWinuiListCell* out, int capacity) {
    auto l = winui_list(host); if (!l) return 0;
    int i = 0;
    guard([&] {
        for (auto const& c : l->cells) {
            if (c->row < 0) continue;
            if (out && i < capacity) {
                auto e = c->element();
                auto bounds = e.TransformToVisual(l->scroll).TransformBounds(
                    {0, 0, float(e.ActualWidth()), float(e.ActualHeight())});
                out[i] = {c->handle, c->row, c->generation, e.ActualWidth(),
                    bounds.Y + bounds.Height > 0 && bounds.Y < l->scroll.ViewportHeight() ? 1 : 0};
            }
            ++i;
        }
    });
    return i;
}
void day_winui_list_cell_size(void* host, void* cell, uint64_t generation, double width, double height) {
    guard([&] {
        auto l = winui_list(host); if (!l) return;
        auto c = winui_cell(*l, cell); if (!c || c->generation != generation) return;
        c->content.Width(width); c->content.Height(height);
        if (c->header && l->headers.count(c->row)) l->header_pitch = height;
        auto e = c->element();
        if (std::abs(e.Height() - height) > .25) { e.Height(height); l->notify(); }
    });
}
void day_winui_list_scroll(void* host, int row) {
    guard([&] {
        if (auto l = winui_list(host)) {
            l->stop_glide();
            l->pending = row;
            l->pending_at = GetTickCount64();
            l->pending_glided = false;
            l->pending_nearest = false;
            l->pending_align = 1;
            l->pending_animated = false;
            winui_list_reveal(*l);
        }
    });
}
// A row scroll with an alignment (0 nearest, 1 start, 2 center, 3 end) and the platform's
// scroll animation or none; `row` -1 is the end of the content (docs/list.md).
void day_winui_list_scroll_to(void* host, int row, int align, int animated) {
    guard([&] {
        if (auto l = winui_list(host)) {
            l->stop_glide();
            l->pending = row;
            l->pending_at = GetTickCount64();
            l->pending_glided = false;
            l->pending_nearest = row >= 0 && align == 0;
            l->pending_align = align;
            l->pending_animated = animated != 0;
            winui_list_reveal(*l);
        }
    });
}
// Whether the list's own scroll is still on its way (Toolkit::ui_idle, docs/list.md "Visible
// rows"): an animated jump still moving, or a jump that has not reached its row, on a list that
// is shown. Each counts for a bounded time only: a glide whose view has not changed for half a
// second, or a jump that has not landed within a second of its request (or of its glide's end),
// no longer holds a script, so a scroll that cannot move can never wedge one.
int day_winui_list_settling(void* host) {
    int busy = 0;
    guard([&] {
        auto l = winui_list(host);
        if (!l || l->count == 0 || !l->scroll.IsLoaded() || l->scroll.ViewportHeight() <= 0) return;
        ULONGLONG now = GetTickCount64();
        if ((l->gliding && now - l->glide_at < 500) || (l->pending != -2 && now - l->pending_at < 1000))
            busy = 1;
    });
    return busy;
}
// The scroll extent, offset and viewport height in DIPs (the extent is the repeater's estimate
// for rows it has not realized), for the viewport report.
void day_winui_list_metrics(void* host, double* extent, double* offset, double* viewport) {
    *extent = *offset = *viewport = 0;
    guard([&] {
        if (auto l = winui_list(host)) {
            *extent = l->scroll.ExtentHeight();
            *offset = l->scroll.VerticalOffset();
            *viewport = l->scroll.ViewportHeight();
        }
    });
}
// The list's supplementary rows, sent before each reload like the section headers.
void day_winui_list_plain(void* host, int const* rows, int len) {
    guard([&] {
        auto l = winui_list(host); if (!l) return;
        l->plain.clear();
        for (int i = 0; i < len; ++i) l->plain.insert(rows[i]);
    });
}
void day_winui_list_select(void* host, int const* rows, int len) {
    guard([&] {
        auto l = winui_list(host); if (!l) return;
        l->selection.clear();
        for (int i = 0; i < len; ++i) if (rows[i] >= 0 && rows[i] < l->count) l->selection.insert(rows[i]);
        l->syncing = true;
        for (auto const& c : l->cells) if (!c->header) c->root.IsSelected(c->row >= 0 && l->selection.count(c->row));
        l->syncing = false;
    });
}
void day_winui_list_actions_begin(void* host, void* cell) {
    guard([&] {
        auto l = winui_list(host); if (!l) return;
        auto c = winui_cell(*l, cell); if (!c || c->header) return;
        c->leading = WUXC::SwipeItems(); c->trailing = WUXC::SwipeItems();
        c->menu.Items().Clear();
    });
}
void day_winui_list_action_add(void* host, void* cell, uint64_t token, int edge, int index,
    char const* label, char const* glyph, char const* geometry, int destructive, double const* color) {
    guard([&] {
        auto l = winui_list(host); if (!l) return;
        auto c = winui_cell(*l, cell); if (!c || c->row < 0 || c->header) return;
        std::weak_ptr<WinuiList> weak = l; std::weak_ptr<WinuiListCell> wc = c;
        auto invoke = [weak, wc, generation = c->generation, row = c->row, token, edge, index]() {
            auto l = weak.lock(); auto c = wc.lock();
            if (l && l->host && c && c->generation == generation && c->row == row)
                l->action(l->host, row, token, edge, index);
        };
        auto text = winrt::to_hstring(label ? label : "");
        WUXC::SwipeItem item; item.Text(text);
        if (color) {
            auto byte = [](double v) { return uint8_t(std::clamp(v, 0.0, 1.0) * 255); };
            item.Background(WUXM::SolidColorBrush({byte(color[3]), byte(color[0]), byte(color[1]), byte(color[2])}));
        } else if (destructive) item.Background(WUXM::SolidColorBrush(color_argb(0xffc42b1c)));
        item.Invoked([invoke](auto const&, auto const&) { invoke(); });
        (edge == 0 ? c->leading : c->trailing).Append(item);
        WUXC::MenuFlyoutItem menu; menu.Text(text);
        menu.Click([invoke](auto const&, auto const&) { invoke(); });
        if (glyph && *glyph) {
            menu.Icon(toolbar_icon(glyph, ""));
            WUXC::FontIconSource icon;
            icon.FontFamily(WUXM::FontFamily(toolbar_icon_font()));
            icon.Glyph(winrt::hstring{std::wstring(1, wchar_t(std::strtoul(glyph, nullptr, 16)))});
            item.IconSource(icon);
        } else if (geometry && *geometry) {
            // An app's vector (docs/vectors.md): the menu row and the swipe item each need their
            // own geometry, so the second one is built afresh and moved into the icon source.
            if (auto icon = toolbar_icon("", "", geometry)) menu.Icon(icon);
            if (void* h = day_xaml_vector_icon_new(geometry, 0u, 0, 16.0)) {
                if (auto path = elem(h).try_as<WUXC::PathIcon>()) {
                    auto data = path.Data();
                    path.Data(nullptr);
                    WUXC::PathIconSource source;
                    source.Data(data);
                    item.IconSource(source);
                }
                day_xaml_delete(h);
            }
        }
        c->menu.Items().Append(menu);
    });
}
void day_winui_list_actions_end(void* host, void* cell) {
    guard([&] {
        auto l = winui_list(host); if (!l) return;
        auto c = winui_cell(*l, cell); if (!c || c->header) return;
        bool rtl = c->root.FlowDirection() == WUX::FlowDirection::RightToLeft;
        auto left = rtl ? c->trailing : c->leading;
        auto right = rtl ? c->leading : c->trailing;
        c->swipe.LeftItems(left.Size() ? left : nullptr);
        c->swipe.RightItems(right.Size() ? right : nullptr);
        c->root.ContextFlyout(c->menu.Items().Size() ? c->menu : nullptr);
        // Action-only lists still need a keyboard route to their context menu.
        c->root.IsTabStop(l->selectable || l->activatable || c->menu.Items().Size() != 0);
    });
}
// A sectioned list's header rows (docs/list.md "Sections"), sent before each reload so the
// factory pools header elements apart from rows. The first call makes the pinned header.
void day_winui_list_headers(void* host, int const* rows, int len) {
    guard([&] {
        auto l = winui_list(host); if (!l) return;
        l->headers.clear();
        for (int i = 0; i < len; ++i) l->headers.insert(rows[i]);
        if (l->pin) return;
        l->pin = WUXC::Border();
        l->pin_content = WUXC::Canvas();
        l->pin_content.Background(WUXM::SolidColorBrush(color_argb(0)));
        l->pin_handle = boxh(l->pin_content);
        l->pin.Child(l->pin_content);
        l->pin.VerticalAlignment(WUX::VerticalAlignment::Top);
        l->pin.HorizontalAlignment(WUX::HorizontalAlignment::Stretch);
        l->pin.Visibility(WUX::Visibility::Collapsed);
        l->pin_shift = WUXM::TranslateTransform();
        l->pin.RenderTransform(l->pin_shift);
        l->pin_clip = WUXM::RectangleGeometry();
        l->pin.Clip(l->pin_clip);
        winui_list_pin_ground(l->pin);
        // An application-resource lookup is a brush snapshot: resolve it again on a theme change.
        l->pin.ActualThemeChanged([](FrameworkElement const& sender, WF::IInspectable const&) {
            if (auto pin = sender.try_as<WUXC::Border>()) winui_list_pin_ground(pin);
        });
    });
}
// The header row the pin should show now (-1: none), with the pin's cell and width for Day to
// bind and lay out.
int day_winui_list_pinned(void* host, void** cell, double* width) {
    int row = -1;
    guard([&] {
        auto l = winui_list(host); if (!l || !l->pin) return;
        winui_list_pin(*l);
        *cell = l->pin_handle;
        *width = l->scroll.ViewportWidth() > 0 ? l->scroll.ViewportWidth() : l->scroll.ActualWidth();
        row = l->pin_want;
    });
    return row;
}
// Day bound header `row` into the pin's cell and measured it.
void day_winui_list_pinned_bound(void* host, int row, double width, double height) {
    guard([&] {
        auto l = winui_list(host); if (!l || !l->pin) return;
        l->pin_content.Width(width); l->pin_content.Height(height);
        l->pin_bound = row; l->pin_height = height;
        winui_list_pin(*l);
    });
}
} // extern "C"
