// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

// A flat C ABI over Qt 6 Widgets for day-toolkit-qt (hop's CQt / pane's shim, extended for day):
// node-id-carrying callbacks, height-for-width labels, scroll areas, snapshots, main-thread
// posting. Only connects to existing Qt signals via lambdas — no moc required.

#include <QApplication>
#include <QTreeWidget>
#include <QSignalBlocker>
#include "shim-resize.h"
#include <QFileOpenEvent>
#include <QWindow>
#include <QShortcut>
#include <QElapsedTimer>
#include <QStyleHints>
#include <QBuffer>
#include <QByteArray>
#include <QImage>
#include <climits>
#include <cmath>
#include <cstdlib>
#include <cstring>
#include <exception>
#include <QCheckBox>
#include <QFileDialog>
#include <QFont>
#include <QFontDatabase>
#include <QEasingCurve>
#include <QFrame>
#include <algorithm>
#include <QGraphicsEffect>
#include <QButtonGroup>
#include <QHBoxLayout>
#include <QFileInfo>
#include <QPainter>
#include <QPageLayout>
#include <QPageSize>
#include <QPdfWriter>
#include <QStyledItemDelegate>
#include <QPainterPath>
#include <QHash>
#include <QLinearGradient>
#include <QConicalGradient>
#include <QPaintEngine>
#include <QPropertyAnimation>
#include <QSequentialAnimationGroup>
#include <QVariantAnimation>
#include <functional>
#include <QToolBar>
#include <QToolButton>
#include <QStylePainter>
#include <QStyleOptionToolButton>
#include <QStyle>
#include <QStyleFactory>
#include <QTabBar>
#include <QWidgetAction>
#include <QVBoxLayout>
#include <QLabel>
#include <QLineEdit>
// Baseline derivation (day_qt_baseline): the text-bearing classes it asks about, plus the
// float-precision metrics it derives from.
#include <QAbstractButton>
#include <QAbstractSpinBox>
#include <QComboBox>
#include <QDateTimeEdit>
#include <QFontMetrics>
#include <QTextEdit>
#include <QMessageBox>
#include <QMouseEvent>
#include <QFocusFrame>
#include <QPointingDevice>
#include <QScroller>
#include <QSet>
#include <QStyleOption>
#include <QNativeGestureEvent>
#include <QWheelEvent>
#include <QDrag>
#include <QMimeData>
#include <QDragMoveEvent>
#include <QDropEvent>
#include <QInputDialog>
#include <QStringList>
#include <QProgressBar>
#include <QPushButton>
#include <QTabWidget>
#include <QMetaObject>
#include <QTimer>
#include <cstdint>
#include <cstring>
#include <memory>
#include <map>
#include <vector>
#include <QIcon>
#include <QPointer>
#include <QPainter>
#include <QPalette>
#include <QPixmap>
#include <QResource>
#include <QPushButton>
#include <QAbstractScrollArea>
#include <QScrollArea>
#include <QScrollBar>
#include <QCompleter>
#include <QStringListModel> // the completer's model, reused rather than rebuilt (see set_suggestions)
#include <QListWidget>
#include <QListView>
#include <QAbstractListModel>
#include <QItemSelection>
#include <QItemSelectionModel>
#include <QResizeEvent>
#include <QSplitter>
#include <QSlider>
#include <QString>
#include <QWidget>
#include <QMenu>
#include <QScreen>
#include <QSystemTrayIcon>
#include <QCursor>
#include <QMenuBar>
#include <QAction>
#include <QKeySequence>
#include <QDesktopServices>
#include <QUrl>
#include <QAccessible>
#include <QAccessibleWidget>
#include <QPlainTextEdit>
#include <QTextDocument>
#include <QTextBlock>
#include <QScopeGuard>
#include <QTextLayout>
#include <QStaticText>
#include <QRegion>

#include <cstdint>

extern "C" void day_qt_open_file(const char *url);
#include "shim-vector.h"

// Defined with the accessibility functions below; installed once the QApplication exists. The
// definition sits inside the `extern "C"` block, so this declaration takes the same linkage: GCC
// rejects a mismatch (Apple clang accepts it).
extern "C" {
static void day_qt_install_a11y_factory();
}
// The appearance changed (docs/color.md "How a toolkit follows the appearance"): the system's
// light/dark scheme, Day's override, the accent or any other palette change. day-toolkit-qt
// reads the new palette and applies every appearance-dependent color again. Every source of a
// change reaches `day_qt_appearance_due` (the application's palette change, the style hints'
// scheme change), often several at once, so the callback runs once, on the next turn of the
// event loop, after Qt has finished re-polishing.
static void (*g_appearance_cb)(void) = nullptr;
static bool g_appearance_due = false;
static void day_qt_appearance_due() {
    if (!g_appearance_cb || g_appearance_due || !qApp) return;
    g_appearance_due = true;
    // A queued call, as `day_qt_post` makes, rather than a zero timer: a busy event loop
    // starves zero timers on macOS.
    QMetaObject::invokeMethod(
        qApp,
        []() {
            g_appearance_due = false;
            if (g_appearance_cb) g_appearance_cb();
        },
        Qt::QueuedConnection);
}

class DayApplication : public QApplication {
public:
    DayApplication(int &argc, char **argv) : QApplication(argc, argv) {}
    bool event(QEvent *event) override {
        if (event->type() == QEvent::ApplicationPaletteChange) day_qt_appearance_due();
        if (event->type() == QEvent::FileOpen) {
            const auto url = static_cast<QFileOpenEvent *>(event)->url();
            day_qt_open_file((url.isLocalFile() ? url.toLocalFile() : url.toString(QUrl::FullyEncoded)).toUtf8().constData());
            return true;
        }
        return QApplication::event(event);
    }
};

extern "C" {

static int s_argc = 1;
// argv[0] doubles as the macOS app-menu name (Qt captures it at QApplication construction, so it
// must be set before `day_qt_app_new`). day-toolkit-qt fills it with the app's display name.
static char s_arg0[256] = "day";
static char *s_argv[] = {s_arg0, nullptr};

// Lifecycle (docs/lifecycle.md): codes match day_spec::Lifecycle order (2=DidBecomeActive,
// 3=WillResignActive, 7=WillTerminate). Set from Rust before exec.
static void (*g_lifecycle_cb)(int) = nullptr;

// Whether Qt is currently painting dark. Read from the live palette rather than
// QStyleHints::colorScheme so one answer covers all three sources of the scheme: the system,
// a DAY_THEME override, and the hand-built dark Fusion palette on pre-6.8 Qt (where
// colorScheme reports Unknown). Widgets are palette-driven, so the palette IS the truth.
int day_qt_dark_mode(void) {
    const QColor window = QApplication::palette().color(QPalette::Active, QPalette::Window);
    return window.lightness() < 128 ? 1 : 0;
}

// Day's color for a platform role (docs/color.md "Roles"), `role` being the
// day_spec::SystemColor wire number, read from the application palette's active group. Writes
// r,g,b,a (0..1) and answers 1, or answers 0 for a role the palette has no color for (Day's
// documented pair then stands in). An alpha below 1 is the role's documented alpha over the
// palette color; the palette color's own alpha is replaced, never multiplied.
int day_qt_system_color(int role, double *rgba) {
    const QPalette pal = QApplication::palette();
    auto take = [&](QPalette::ColorRole r, double alpha) {
        const QColor c = pal.color(QPalette::Active, r);
        rgba[0] = c.redF();
        rgba[1] = c.greenF();
        rgba[2] = c.blueF();
        rgba[3] = alpha < 0 ? c.alphaF() : alpha;
        return 1;
    };
    switch (role) {
#if QT_VERSION >= QT_VERSION_CHECK(6, 6, 0)
        case 0: return take(QPalette::Accent, -1);
#else
        case 0: return take(QPalette::Highlight, -1);
#endif
        case 1: return take(QPalette::WindowText, -1);
        case 2: return take(QPalette::WindowText, 0.6);
        case 3: return take(QPalette::Window, -1);
        case 4: return take(QPalette::Base, -1);
        case 5: return take(QPalette::WindowText, 0.38);
        case 6: return take(QPalette::PlaceholderText, -1);
        case 7: return take(QPalette::Link, -1);
        case 8: return take(QPalette::WindowText, 0.15);
        case 9: return take(QPalette::Button, -1);
        case 10: return take(QPalette::Window, -1);
        // ToolTipBase is a pale yellow in several styles, never a raised panel: Base.
        case 11: return take(QPalette::Base, -1);
        case 12: return take(QPalette::Highlight, 0.35);
        default: return 0; // Destructive, Success, Warning: no palette role
    }
}

// The hand-built dark palette for a Qt that cannot switch scheme by itself: Qt before 6.8 (no
// QStyleHints::setColorScheme), and a platform theme that ignores the request (X11 with no
// desktop theme, as under CI's xvfb, where Fusion paints whatever palette it is given). The
// literals are unavoidable on that path, since such a Qt exposes no symbolic dark scheme: they
// are the Qt-wiki canonical "dark Fusion" palette.
static QPalette day_qt_dark_palette() {
    QPalette p;
    const QColor window(0x2d, 0x2d, 0x2d);
    const QColor base(0x1e, 0x1e, 0x1e);
    const QColor text(0xf0, 0xf0, 0xf0);
    const QColor disabled(0x7f, 0x7f, 0x7f);
    const QColor accent(0x2a, 0x82, 0xda);
    p.setColor(QPalette::Window, window);
    p.setColor(QPalette::WindowText, text);
    p.setColor(QPalette::Base, base);
    p.setColor(QPalette::AlternateBase, window);
    p.setColor(QPalette::ToolTipBase, base);
    p.setColor(QPalette::ToolTipText, text);
    p.setColor(QPalette::Text, text);
    p.setColor(QPalette::Button, window);
    p.setColor(QPalette::ButtonText, text);
    p.setColor(QPalette::BrightText, Qt::red);
    p.setColor(QPalette::Link, accent);
    p.setColor(QPalette::Highlight, accent);
    p.setColor(QPalette::HighlightedText, Qt::white);
    p.setColor(QPalette::PlaceholderText, disabled);
#if QT_VERSION >= QT_VERSION_CHECK(6, 6, 0)
    p.setColor(QPalette::Accent, accent);
#endif
    p.setColor(QPalette::Disabled, QPalette::Text, disabled);
    p.setColor(QPalette::Disabled, QPalette::WindowText, disabled);
    p.setColor(QPalette::Disabled, QPalette::ButtonText, disabled);
    p.setColor(QPalette::Disabled, QPalette::HighlightedText, disabled);
    return p;
}

// Whether the hand-built dark palette is the application's (so a later light or system
// request takes it back).
static bool g_dark_palette = false;

// The app's tint (Day.toml `[app] tint`, docs/color.md "The app tint"): the fill and the color
// drawn on it, for the light and the dark appearance. Unset until `day_qt_set_tint`.
static bool g_tint_set = false;
static QRgb g_tint[2][2];

// Put the tint in the application palette's accent roles for the appearance now showing. Only
// those roles are stated, so every other one keeps following the platform theme (or the
// hand-built dark palette), and a scheme change needs no more than this again. A style that
// paints from the palette (Fusion, Breeze, Windows 11) shows it on every control; one that
// asks the platform to draw a control (macOS) shows it where it paints the palette itself.
//
// `scheme` is the appearance when the caller knows it (1 dark, 0 light): a scheme change is
// announced before the theme's palette has caught up. Otherwise (-1) the palette's own ground
// says, which the accent roles do not move.
static void day_qt_apply_tint(int scheme = -1) {
    if (!g_tint_set || !qApp) return;
    QPalette p = g_dark_palette ? day_qt_dark_palette() : QPalette();
    const QPalette base = g_dark_palette ? p : QGuiApplication::palette();
    const bool dark = g_dark_palette || scheme == 1 ||
        (scheme < 0 && base.color(QPalette::Active, QPalette::Window).lightness() < 128);
    const QColor fill(g_tint[dark][0]);
    const QColor on(g_tint[dark][1]);
    for (QPalette::ColorGroup group : {QPalette::Active, QPalette::Inactive}) {
        p.setColor(group, QPalette::Highlight, fill);
        p.setColor(group, QPalette::HighlightedText, on);
#if QT_VERSION >= QT_VERSION_CHECK(6, 6, 0)
        p.setColor(group, QPalette::Accent, fill);
#endif
    }
    QApplication::setPalette(p);
}

// Set the app's tint: `light`/`dark` are the fills as 0xRRGGBB, `on_light`/`on_dark` the color
// for text drawn on each. Applied now and again whenever the appearance changes.
void day_qt_set_tint(unsigned light, unsigned on_light, unsigned dark, unsigned on_dark) {
    g_tint[0][0] = 0xff000000u | light;
    g_tint[0][1] = 0xff000000u | on_light;
    g_tint[1][0] = 0xff000000u | dark;
    g_tint[1][1] = 0xff000000u | on_dark;
    const bool first = !g_tint_set;
    g_tint_set = true;
    day_qt_apply_tint();
#if QT_VERSION >= QT_VERSION_CHECK(6, 5, 0)
    if (first && qApp)
        QObject::connect(QGuiApplication::styleHints(), &QStyleHints::colorSchemeChanged, qApp,
                         [](Qt::ColorScheme scheme) {
                             day_qt_apply_tint(scheme == Qt::ColorScheme::Dark ? 1
                                               : scheme == Qt::ColorScheme::Light ? 0 : -1);
                         });
#else
    (void)first;
#endif
}

// The app's appearance override (docs/color.md "Appearance"): `mode` 1 dark, 0 light, -1 the
// system's again. Qt 6.8's QStyleHints::setColorScheme asks the platform theme for the scheme
// for this application only (on macOS, NSApp's appearance; the system setting is untouched),
// and Qt re-polishes every widget with the matching palette. A platform theme with no notion
// of a scheme (the scheme stays Unknown, the palette light) ignores the request: a dark request
// then takes the hand-built dark palette, and a light or system one gives the theme's palette
// back (a palette with no roles set is Qt's reset). A theme that answers later (a desktop
// portal) is left to deliver its palette. Before 6.8 nothing can be requested: answers 0.
int day_qt_set_appearance(int mode) {
#if QT_VERSION >= QT_VERSION_CHECK(6, 8, 0)
    QStyleHints *hints = QGuiApplication::styleHints();
    if (g_dark_palette) {
        g_dark_palette = false;
        QApplication::setPalette(QPalette());
    }
    if (mode < 0) hints->unsetColorScheme();
    else hints->setColorScheme(mode ? Qt::ColorScheme::Dark : Qt::ColorScheme::Light);
    if (mode == 1 && hints->colorScheme() == Qt::ColorScheme::Unknown && !day_qt_dark_mode()) {
        g_dark_palette = true;
        QApplication::setPalette(day_qt_dark_palette());
    }
    day_qt_apply_tint();
    day_qt_appearance_due();
    return 1;
#else
    (void)mode;
    return 0;
#endif
}

// Whether `day_qt_set_appearance` can override the scheme (Qt 6.8+).
int day_qt_appearance_settable(void) {
#if QT_VERSION >= QT_VERSION_CHECK(6, 8, 0)
    return 1;
#else
    return 0;
#endif
}

// Register the appearance callback (see `day_qt_appearance_due`).
void day_qt_on_appearance(void (*cb)(void)) {
    g_appearance_cb = cb;
#if QT_VERSION >= QT_VERSION_CHECK(6, 5, 0)
    if (qApp)
        QObject::connect(QGuiApplication::styleHints(), &QStyleHints::colorSchemeChanged, qApp,
                         [](Qt::ColorScheme) { day_qt_appearance_due(); });
#endif
}

void *day_qt_app_new(const char *app_name) {
    if (app_name && *app_name) {
        strncpy(s_arg0, app_name, sizeof(s_arg0) - 1);
        s_arg0[sizeof(s_arg0) - 1] = '\0';
    }
    // Named before the application exists: the macOS platform plugin builds the application
    // menu while QApplication constructs, and titles it from the name set by then (else the
    // executable's, `day-rise` for a bare development binary).
    QCoreApplication::setApplicationName(QString::fromUtf8(s_arg0));
    QGuiApplication::setApplicationDisplayName(QString::fromUtf8(s_arg0));
    auto *app = new DayApplication(s_argc, s_argv);
    // After the constructor: QApplication installs Qt's own widget factory there, and the
    // newest factory is asked first.
    day_qt_install_a11y_factory();
    // Quit is DELIBERATE (the primary window's closeEvent / role Quit / ⌘Q): the default
    // quit-on-last-window-closed would misfire once secondary windows exist
    // (docs/windows.md — closing the last secondary must not exit, closing the primary
    // must exit even while secondaries are open).
    QApplication::setQuitOnLastWindowClosed(false);
    // DAY_THEME=light|dark forces the color scheme (themed CI screenshot runs and local theme
    // checks); unset => follow the system. Qt 6.8+ takes it as Day's appearance override
    // (`day_qt_set_appearance`, which falls back to the hand-built dark palette where the
    // platform theme ignores the request). Older Qt (e.g. Ubuntu 24.04's 6.4) takes that dark
    // palette under Fusion, since platform styles may ignore a custom palette and Qt Widgets
    // are palette-driven; light needs nothing there, the default palette being light.
    {
        const QByteArray theme = qgetenv("DAY_THEME");
#if QT_VERSION >= QT_VERSION_CHECK(6, 8, 0)
        if (theme == "dark") day_qt_set_appearance(1);
        else if (theme == "light") day_qt_set_appearance(0);
#else
        if (theme == "dark") {
            QApplication::setStyle("Fusion");
            g_dark_palette = true;
            app->setPalette(day_qt_dark_palette());
        }
#endif
    }
    QObject::connect(app, &QApplication::applicationStateChanged, [](Qt::ApplicationState s) {
        if (!g_lifecycle_cb) return;
        if (s == Qt::ApplicationActive) g_lifecycle_cb(2);        // DidBecomeActive
        else if (s == Qt::ApplicationInactive) g_lifecycle_cb(3); // WillResignActive
    });
    QObject::connect(app, &QCoreApplication::aboutToQuit, []() {
        if (g_lifecycle_cb) g_lifecycle_cb(7);                    // WillTerminate
    });
    return app;
}
void day_qt_app_run(void *app) { static_cast<QApplication *>(app)->exec(); }

// Per-window event callbacks for SECONDARY windows (docs/windows.md), keyed by the day
// node id each window carries. Registered once at run(); the primary keeps its dedicated
// `resize_cb` and quit-on-close semantics.
static void (*g_win_resized)(unsigned long long, int, int) = nullptr;
static void (*g_win_closed)(unsigned long long) = nullptr;
static void (*g_win_focused)(unsigned long long, int) = nullptr;
void day_qt_set_window_events_cb(void (*resized)(unsigned long long, int, int),
                                 void (*closed)(unsigned long long),
                                 void (*focused)(unsigned long long, int)) {
    g_win_resized = resized;
    g_win_closed = closed;
    g_win_focused = focused;
}

// Display-state reports (docs/windows.md "Window properties") for EVERY Day window, the primary
// included: its node id (0 = the primary) and a day_spec::WindowState code (0 normal,
// 1 minimized, 2 maximized, 3 fullscreen). Registered once at run().
static void (*g_win_state)(unsigned long long, int) = nullptr;
void day_qt_set_window_state_cb(void (*state)(unsigned long long, int)) { g_win_state = state; }

// Keep the process when the primary window closes (docs/windows.md "Keeping the app running"):
// day decides when to quit, and the primary's close is reported like a secondary's (node 0).
static bool g_keep_running = false;
void day_qt_set_keep_running(int on) { g_keep_running = on != 0; }
// The platform's exit, the door day::quit() uses.
void day_qt_quit(void) { QCoreApplication::quit(); }

// Resizable top-level that reports size changes back to day (docs §7.7). Day's tree mounts
// into the inner `content` widget, not the window itself: on platforms where the QMenuBar is
// an in-window bar (Linux/Windows — macOS uses the global bar), the bar owns a strip at the
// top and `content` sits below it, so Day's absolute frames can never overlap the menus.
class DayWindow : public QWidget {
public:
    void (*resize_cb)(int, int) = nullptr;
    QWidget *content = nullptr;
    QMenuBar *menubar = nullptr;
    // Nonzero = a SECONDARY window's day root node id: events route to the g_win_*
    // callbacks and close hides (Rust owns destruction — docs/windows.md).
    unsigned long long node = 0;

    // Window chrome and properties (docs/window-chrome.md, docs/windows.md "Window
    // properties"): the flags Day asked for, combined into one setWindowFlags call by
    // applyFlags(), since Qt re-creates the native window on every flag change.
    bool frameless = false;
    bool noShadow = false;
    bool edgeResize = false;
    bool onTop = false;
    bool tool = false;
    bool minButton = true;
    bool maxButton = true;
    bool closeButton = true;
    bool resizable = true;
    // The content-size limits Day asked for (-1 = none), kept to restore after a fixed size.
    QSize minContent{-1, -1};
    QSize maxContent{-1, -1};

    // The window toolbar (docs/toolbars.md), a strip under the menu bar. A plain QToolBar
    // parented to the window rather than a QMainWindow dock: the geometry here is already
    // hand-managed, and the toolbar is a genuine QToolBar either way — it gets the style's
    // icon size, button style and hover behavior. What it does not get is dragging between
    // dock areas, which needs QMainWindow.
    QToolBar *toolbar = nullptr;

    // The in-window menu bar height (0 when absent or when the platform uses a global bar).
    int menuHeight() const {
        if (!menubar || menubar->isNativeMenuBar()) return 0;
        return menubar->sizeHint().height();
    }
    int toolbarHeight() const {
        if (!toolbar || toolbar->isHidden() || toolbar->actions().isEmpty()) return 0;
        return toolbar->sizeHint().height();
    }
    void relayoutChrome() {
        const int mh = menuHeight();
        const int th = toolbarHeight();
        if (menubar && mh > 0) menubar->setGeometry(0, 0, width(), mh);
        if (toolbar && th > 0) toolbar->setGeometry(0, mh, width(), th);
        const int top = mh + th;
        if (content) content->setGeometry(0, top, width(), height() - top);
        if (resize_cb) resize_cb(width(), height() - top);
        if (node && g_win_resized) g_win_resized(node, width(), height() - top);
    }

protected:
    void resizeEvent(QResizeEvent *e) override {
        QWidget::resizeEvent(e);
        relayoutChrome();
    }
    void closeEvent(QCloseEvent *e) override {
        if (node) {
            // Confirm to day (teardown is deferred there); the window HIDES — no
            // WA_DeleteOnClose, Rust drives destruction when day releases the content, so
            // child-widget release order stays sound.
            if (g_win_closed) g_win_closed(node);
            e->accept();
        } else if (g_keep_running) {
            // Keep running (docs/windows.md): the primary only hides, and day hears the close
            // as node 0 and decides whether the app ends.
            if (g_win_closed) g_win_closed(0);
            e->accept();
        } else {
            // Primary close quits, taking secondary windows with it (docs/windows.md) —
            // explicit, because quitOnLastWindowClosed is off (a secondary outliving the
            // primary must not keep the app alive).
            QWidget::closeEvent(e);
            QCoreApplication::quit();
        }
    }

public:
    // The strip above Day's content (menu bar + toolbar), which a content size adds back.
    int chromeTop() const { return menuHeight() + toolbarHeight(); }

    // Rebuild the window flags from the fields above. A flag change hides a shown window, so it
    // is shown again; the geometry survives on X11, and Wayland places it anew.
    void applyFlags() {
        Qt::WindowFlags f = tool ? Qt::Tool : Qt::Window;
        if (frameless) f |= Qt::FramelessWindowHint;
        if (noShadow) f |= Qt::NoDropShadowWindowHint;
        if (onTop) f |= Qt::WindowStaysOnTopHint;
        if (!minButton || !maxButton || !closeButton) {
            f |= Qt::CustomizeWindowHint | Qt::WindowTitleHint | Qt::WindowSystemMenuHint;
            if (minButton) f |= Qt::WindowMinimizeButtonHint;
            if (maxButton) f |= Qt::WindowMaximizeButtonHint;
            if (closeButton) f |= Qt::WindowCloseButtonHint;
        }
        const bool shown = isVisible();
        setWindowFlags(f);
        if (shown) show();
    }

    // Apply the size limits (content sizes; the chrome strip is added) or pin the current size.
    void applyLimits() {
        const int top = chromeTop();
        if (!resizable) {
            setFixedSize(size());
            return;
        }
        setMinimumSize(minContent.width() < 0 ? 0 : minContent.width(),
                       minContent.height() < 0 ? 0 : minContent.height() + top);
        setMaximumSize(maxContent.width() < 0 ? QWIDGETSIZE_MAX : maxContent.width(),
                       maxContent.height() < 0 ? QWIDGETSIZE_MAX : maxContent.height() + top);
    }

    // Wayland has no minimized state: xdg_toplevel.set_minimized is a one-way request and the
    // compositor never says whether the window was minimized or restored, so Qt's Wayland
    // plugin drops the flag again right after showMinimized(). A minimize THIS window asked for
    // there is assumed to have landed, and the next activation ends it (a minimized window
    // cannot hold focus). A minimize the user makes through the compositor is invisible there.
    // X11, macOS and Windows report minimized through windowState() and need none of this.
    bool assumedMinimized = false;
    // The day_spec::WindowState code last reported, so a report fires only on a real change.
    int lastState = 0;

    // Minimized wins (Qt keeps Maximized set underneath it), then fullscreen, then maximized.
    int stateCode() const {
        const Qt::WindowStates s = windowState();
        if (assumedMinimized || (s & Qt::WindowMinimized)) return 1;
        if (s & Qt::WindowFullScreen) return 3;
        if (s & Qt::WindowMaximized) return 2;
        return 0;
    }
    // Report the display state if it changed, or regardless when `force` (the settle after a
    // request, so a declined one reads back as the state the window kept).
    void reportState(bool force) {
        const int code = stateCode();
        if (code == lastState && !force) return;
        lastState = code;
        if (g_win_state) g_win_state(node, code);
    }

protected:
    void changeEvent(QEvent *e) override {
        QWidget::changeEvent(e);
        if (e->type() == QEvent::ActivationChange) {
            if (node && g_win_focused) g_win_focused(node, isActiveWindow() ? 1 : 0);
            if (isActiveWindow()) assumedMinimized = false;
            reportState(false);
        } else if (e->type() == QEvent::WindowStateChange) {
            reportState(false);
        }
    }
};

// The window's own quit shortcut, cleared when a menu takes the Quit role.
// A secondary window must neither replace this nor leave a dangling action after disposal.
static QPointer<QAction> s_default_quit;

static DayWindow *day_qt_create_window(const char *title, int w, int h, bool primary) {
    auto *win = new DayWindow();
    // The platform quit shortcut (Ctrl+Q; ⌘Q on macOS) quits with no menu declared, as GTK's
    // `app.quit` accelerator does. A declared `MenuRole::Quit` item takes the key over
    // (`day_qt_menu_add_role`), since two actions on one shortcut fire neither.
    if (primary) {
        auto *quit = new QAction(win);
        quit->setShortcut(QKeySequence::Quit);
        quit->setShortcutContext(Qt::ApplicationShortcut);
        QObject::connect(quit, &QAction::triggered, []() { QCoreApplication::quit(); });
        win->addAction(quit);
        s_default_quit = quit;
    }
    win->setWindowTitle(QString::fromUtf8(title));
    win->resize(w, h);
    win->content = new QWidget(win);
    win->content->setGeometry(0, 0, w, h);
    win->content->show();
    return win;
}
void *day_qt_window_new(const char *title, int w, int h) {
    return day_qt_create_window(title, w, h, true);
}
void day_qt_window_on_resize(void *win, void (*cb)(int, int)) {
    static_cast<DayWindow *>(win)->resize_cb = cb;
}
void day_qt_window_show(void *win) { static_cast<QWidget *>(win)->show(); }

// A SECONDARY window (docs/windows.md): carries its day node id; `fixed` pins the size
// (the Preferences-window convention).
void *day_qt_window_new2(const char *title, int w, int h, unsigned long long node, int fixed) {
    auto *win = day_qt_create_window(title, w, h, false);
    win->node = node;
    if (fixed) win->setFixedSize(w, h);
    return win;
}
void *day_qt_window_content(void *win) { return static_cast<DayWindow *>(win)->content; }
#ifdef Q_OS_MAC
void *day_qt_window_nsview(void *win) { return reinterpret_cast<void *>(static_cast<QWidget *>(win)->winId()); }
#endif
void day_qt_window_close(void *win) { static_cast<QWidget *>(win)->close(); }
void day_qt_window_raise(void *win) {
    auto *w = static_cast<QWidget *>(win);
    w->show();
    w->raise();
    w->activateWindow();
}
void day_qt_window_set_title(void *win, const char *title) {
    static_cast<QWidget *>(win)->setWindowTitle(QString::fromUtf8(title));
}
static void day_qt_toolbar_forget(QWidget *win);
void day_qt_window_destroy(void *win) {
    // The window's toolbar items go with it; a later window at the same address starts clean.
    day_qt_toolbar_forget(static_cast<QWidget *>(win));
    static_cast<QWidget *>(win)->deleteLater();
}
int day_qt_window_is_active(void *win) {
    return static_cast<QWidget *>(win)->isActiveWindow() ? 1 : 0;
}

// Ask for a display state (docs/windows.md "Window properties"), by day_spec::WindowState code.
// Each show* call is a request to the window manager; the outcome reaches day through
// changeEvent, and a settle a second later re-reports whatever the window became, so a request
// the window manager ignored settles day's optimistic signal on the truth.
void day_qt_window_set_state(void *win, int code) {
    auto *w = static_cast<DayWindow *>(win);
    const bool wasMinimized = w->stateCode() == 1;
    switch (code) {
    case 1:
        w->showMinimized();
        if (QGuiApplication::platformName().startsWith(QLatin1String("wayland"))) {
            w->assumedMinimized = true;
            w->reportState(false);
        }
        break;
    case 2: w->showMaximized(); break;
    case 3: w->showFullScreen(); break;
    default:
        w->showNormal();
        // Back from the taskbar: raise and activate as well, which is the only way a Wayland
        // compositor can be asked to restore (the assumed minimize ends when focus arrives).
        if (wasMinimized) {
            w->raise();
            w->activateWindow();
        }
        break;
    }
    QTimer::singleShot(1000, w, [w]() { w->reportState(true); });
}

// ---------------------------------------------------------------------------
// The desktop shell (docs/window-chrome.md, docs/windows.md, docs/status-item.md)
// ---------------------------------------------------------------------------

static bool day_qt_wayland() {
    return QGuiApplication::platformName().startsWith(QLatin1String("wayland"));
}
int day_qt_is_wayland(void) { return day_qt_wayland() ? 1 : 0; }

// How close to a frameless window's edge a press resizes it, in pixels.
static constexpr int kResizeBorder = 6;

// Presses near a frameless, resizable window's edge start the window manager's interactive
// resize (QWindow::startSystemResize, which works on X11 and Wayland). App-wide, because the
// press lands on whatever Day widget fills that edge, never on the window itself.
class DayEdgeResizer : public QObject {
public:
    using QObject::QObject;
protected:
    bool eventFilter(QObject *obj, QEvent *ev) override {
        if (ev->type() != QEvent::MouseButtonPress) return false;
        auto *me = static_cast<QMouseEvent *>(ev);
        if (me->button() != Qt::LeftButton) return false;
        auto *widget = qobject_cast<QWidget *>(obj);
        auto *win = widget ? dynamic_cast<DayWindow *>(widget->window()) : nullptr;
        if (!win || !win->edgeResize || !win->resizable || win->isMaximized() || win->isFullScreen())
            return false;
        const QPoint p = win->mapFromGlobal(me->globalPosition().toPoint());
        Qt::Edges edges;
        if (p.x() < kResizeBorder) edges |= Qt::LeftEdge;
        if (p.x() >= win->width() - kResizeBorder) edges |= Qt::RightEdge;
        if (p.y() < kResizeBorder) edges |= Qt::TopEdge;
        if (p.y() >= win->height() - kResizeBorder) edges |= Qt::BottomEdge;
        if (!edges || !win->windowHandle()) return false;
        return win->windowHandle()->startSystemResize(edges);
    }
};

// Set the chrome a window opens with, before it is first shown: frameless (Qt has no overlay
// title bar, so `Overlay` arrives here as standard), a transparent background, no shadow, and
// whether the user may resize it.
void day_qt_window_set_chrome(void *win, int frameless, int transparent, int shadow, int resizable) {
    auto *w = static_cast<DayWindow *>(win);
    w->frameless = frameless != 0;
    w->resizable = resizable != 0;
    if (transparent) {
        // Needs a compositing window manager; on bare X11 the unpainted pixels show black.
        w->setAttribute(Qt::WA_TranslucentBackground);
        w->setAutoFillBackground(false);
    }
    w->noShadow = shadow == 0;
    if (w->frameless || w->noShadow) w->applyFlags();
    if (w->frameless) {
        if (w->resizable) {
            w->edgeResize = true;
            static DayEdgeResizer *resizer = nullptr;
            if (!resizer) {
                resizer = new DayEdgeResizer(qApp);
                qApp->installEventFilter(resizer);
            }
        }
    }
    if (!w->resizable) w->setFixedSize(w->size());
}

// Where a window opens: 1 centered on the screen with the active window, 2 at (x, y) (the
// frame's top-left, desktop coordinates). Wayland lets no client place a window, so both are
// requests the compositor ignores there.
void day_qt_window_place(void *win, int mode, double x, double y) {
    auto *w = static_cast<DayWindow *>(win);
    if (mode == 1) {
        QWidget *active = QApplication::activeWindow();
        QScreen *screen = active ? active->screen() : QGuiApplication::primaryScreen();
        if (!screen) return;
        QRect area = screen->availableGeometry();
        QSize frame = w->frameGeometry().size().expandedTo(w->size());
        w->move(area.center() - QPoint(frame.width() / 2, frame.height() / 2));
    } else if (mode == 2) {
        w->move(QPoint(int(x), int(y)));
    }
}

// Move and/or resize: the origin is the frame's top-left, the size is Day's content size (the
// menu bar and toolbar strip go back on top).
void day_qt_window_set_frame(void *win, int has_origin, double x, double y, int has_size, double w,
                             double h) {
    auto *dw = static_cast<DayWindow *>(win);
    if (has_size) {
        const QSize size(int(w), int(h) + dw->chromeTop());
        if (!dw->resizable) dw->setFixedSize(size);
        else dw->resize(size);
    }
    if (has_origin) dw->move(QPoint(int(x), int(y)));
}

// Resize the window to `w`×`h` of CONTENT and keep it there: `WindowOptions::size_to_fit`
// (docs/windows.md). The chrome strip (an in-window menu bar, a toolbar) goes back on top. A
// panel opened fixed-size (`day_qt_window_new2` with `fixed`, the Preferences and About
// windows) moves its pin, since `resize` cannot move a widget whose minimum and maximum agree;
// a resizable window just takes the new size and stays resizable. The resize event then reports
// the new content area back to day through `relayoutChrome`.
void day_qt_window_fit(void *win, double w, double h) {
    auto *dw = static_cast<DayWindow *>(win);
    const QSize size(int(std::lround(w)), int(std::lround(h)) + dw->chromeTop());
    if (!dw->resizable || dw->minimumSize() == dw->maximumSize()) dw->setFixedSize(size);
    else dw->resize(size);
}

// The window's frame on the desktop; 0 where the platform does not say (Wayland positions).
int day_qt_window_frame(void *win, double *out) {
    if (day_qt_wayland()) return 0;
    const QRect r = static_cast<QWidget *>(win)->frameGeometry();
    out[0] = r.x();
    out[1] = r.y();
    out[2] = r.width();
    out[3] = r.height();
    return 1;
}

// Content-size limits; a negative dimension lifts that bound.
void day_qt_window_set_limits(void *win, double min_w, double min_h, double max_w, double max_h) {
    auto *w = static_cast<DayWindow *>(win);
    w->minContent = QSize(int(min_w), int(min_h));
    w->maxContent = QSize(int(max_w), int(max_h));
    w->applyLimits();
}

// One switch on a window: 0 stay on top, 1 tool window (no taskbar entry), 2 minimize button,
// 3 maximize button, 4 close button, 5 resizable, 6 visible.
void day_qt_window_set_switch(void *win, int which, int on) {
    auto *w = static_cast<DayWindow *>(win);
    const bool b = on != 0;
    switch (which) {
    case 0: w->onTop = b; w->applyFlags(); break;
    case 1: w->tool = b; w->applyFlags(); break;
    case 2: w->minButton = b; w->applyFlags(); break;
    case 3: w->maxButton = b; w->applyFlags(); break;
    case 4: w->closeButton = b; w->applyFlags(); break;
    case 5:
        w->resizable = b;
        if (b) {
            w->setMinimumSize(0, 0);
            w->setMaximumSize(QWIDGETSIZE_MAX, QWIDGETSIZE_MAX);
        }
        w->applyLimits();
        break;
    case 6:
        if (b) {
            w->show();
            w->raise();
            w->activateWindow();
        } else {
            w->hide();
        }
        break;
    default: break;
    }
}

// Flash the taskbar entry: until the window is activated (critical) or briefly.
void day_qt_window_alert(void *win, int critical) {
    QApplication::alert(static_cast<QWidget *>(win), critical ? 0 : 3000);
}

// Displays (docs/windows.md "Monitors"). `out` takes frame x, y, w, h, then work area x, y, w, h,
// then the scale; `name`/`id` are NUL-terminated into the given buffers. Returns 1 for the
// primary screen, 0 for another, -1 past the end.
int day_qt_screen_count(void) { return int(QGuiApplication::screens().size()); }
int day_qt_screen_info(int i, double *out, char *name, int name_len, char *id, int id_len) {
    const QList<QScreen *> screens = QGuiApplication::screens();
    if (i < 0 || i >= screens.size()) return -1;
    QScreen *s = screens.at(i);
    const QRect g = s->geometry();
    const QRect a = s->availableGeometry();
    const double v[9] = {double(g.x()), double(g.y()), double(g.width()), double(g.height()),
                         double(a.x()), double(a.y()), double(a.width()), double(a.height()),
                         s->devicePixelRatio()};
    for (int k = 0; k < 9; ++k) out[k] = v[k];
    QString label = s->model().isEmpty() ? s->name()
                                         : (s->manufacturer() + QLatin1Char(' ') + s->model()).trimmed();
    const QByteArray n = label.toUtf8();
    const QByteArray d = s->name().toUtf8();
    if (name_len > 0) {
        qstrncpy(name, n.constData(), size_t(name_len));
    }
    if (id_len > 0) {
        qstrncpy(id, d.constData(), size_t(id_len));
    }
    return s == QGuiApplication::primaryScreen() ? 1 : 0;
}

// A drag region (`.window_drag_region()`): a press on the region's own background, or on a
// child that ignores presses (a label, a container), then a drag past the platform's drag
// distance asks the window manager to move the window (QWindow::startSystemMove: its snapping,
// X11 and Wayland alike); a control inside accepts its own press, so it never reaches here.
// The move waits for the drag rather than starting on the press: once the window manager owns
// the pointer, Qt never sees the release, and the next press could not count as a double click.
// A double click toggles maximize, the Linux and Windows title-bar default (Qt does not expose
// the desktop's setting).
class DayDragRegion : public QObject {
public:
    using QObject::QObject;
protected:
    bool eventFilter(QObject *obj, QEvent *ev) override {
        auto *widget = qobject_cast<QWidget *>(obj);
        if (!widget) return false;
        QWidget *win = widget->window();
        switch (ev->type()) {
        case QEvent::MouseButtonPress: {
            auto *me = static_cast<QMouseEvent *>(ev);
            if (me->button() != Qt::LeftButton) return false;
            armed = true;
            pressAt = me->globalPosition().toPoint();
            return true;
        }
        case QEvent::MouseMove: {
            auto *me = static_cast<QMouseEvent *>(ev);
            if (!armed || !(me->buttons() & Qt::LeftButton)) return false;
            if ((me->globalPosition().toPoint() - pressAt).manhattanLength() <
                QApplication::startDragDistance())
                return true;
            armed = false;
            if (win->windowHandle()) win->windowHandle()->startSystemMove();
            return true;
        }
        case QEvent::MouseButtonRelease:
            armed = false;
            return false;
        case QEvent::MouseButtonDblClick: {
            auto *me = static_cast<QMouseEvent *>(ev);
            if (me->button() != Qt::LeftButton) return false;
            armed = false;
            if (win->isMaximized()) win->showNormal();
            else win->showMaximized();
            return true;
        }
        default:
            return false;
        }
    }

private:
    bool armed = false;
    QPoint pressAt;
};

void day_qt_set_drag_region(void *widget, int on) {
    auto *w = static_cast<QWidget *>(widget);
    // Found by name: the shim has no moc, so the filter class carries no Q_OBJECT to cast by.
    static const QString kName = QStringLiteral("dayDragRegion");
    QObject *existing = w->findChild<QObject *>(kName, Qt::FindDirectChildrenOnly);
    if (on && !existing) {
        auto *filter = new DayDragRegion(w);
        filter->setObjectName(kName);
        w->installEventFilter(filter);
    } else if (!on && existing) {
        w->removeEventFilter(existing);
        delete existing;
    }
}


void *day_qt_container_new() { return new QWidget(); }

// RTL locales (docs/localization): Day's layout engine mirrors every frame itself, and
// Qt's app-wide setLayoutDirection would flip splitter/scroll coordinate systems UNDERNEATH
// those absolute frames (double mirroring, panes swapping out from under day). So RTL here
// only switches widget-INTERNAL text handling: label alignment + text direction.
static bool g_rtl = false;
void day_qt_app_set_rtl() { g_rtl = true; }

// Open a URL in the desktop's default handler (browser for http(s), mail client for mailto:, ...).
// QUrl::fromUserInput tolerates bare hosts ("daybrite.dev") as well as full URLs. Fire and forget.
void day_qt_open_url(const char *url) {
    QDesktopServices::openUrl(QUrl::fromUserInput(QString::fromUtf8(url)));
}

// SurfaceRole::SectionCard: the grouped-card background. A translucent neutral over the window
// color stays subtle in every palette (it lightens dark themes and darkens light ones) — Qt has
// no grouped-card palette role, and the concrete roles (alternate-base) vary wildly per style.
// The unique object-name selector scopes the rule to this widget — a bare `background-color` on
// a parent QWidget cascades into every descendant and replaces their native drawing (flat buttons).
// A QWidget has neither an opacity of its own nor a 2-D transform, so both ride a single custom
// QGraphicsEffect (§8.4). The effect grabs the widget (and its children) as a pixmap and re-draws
// it through a transformed painter — rotate/scale/translate about the center — with a padded
// bounding rect so the result can spill outside the widget's own 112px frame (into the parent, like
// a drop shadow) instead of clipping to the widget rect. A rounded clip (matching the surface's
// corner radius) is re-applied here because the grabbed pixmap has square corners. No Q_OBJECT/moc:
// the overrides are plain virtuals and the tweens are QVariantAnimations driving a lambda.
// ---- shadows, shared by surfaces and the canvas (docs/surfaces.md, docs/canvas.md) ----------

// A drop shadow's parameters: the tint (alpha included), the CSS blur radius (twice the
// Gaussian's standard deviation) and the offset, all in points.
struct DayShadow {
    QColor color = QColor(0, 0, 0, 0);
    double blur = 0, dx = 0, dy = 0;
    bool on() const { return color.alpha() > 0; }
    bool operator==(const DayShadow &o) const {
        return color == o.color && blur == o.blur && dx == o.dx && dy == o.dy;
    }
    // How far past the silhouette the blur can reach, in points.
    double reach() const { return blur > 0 ? std::ceil(blur * 1.5) + 1.0 : 0.0; }
};

/// The three box filters whose composition approximates a Gaussian of standard deviation
/// `sigma` pixels: `out` receives, for each pass, how many pixels the box reaches to the left
/// and to the right of the one it writes. An even box width cannot be centered, so two passes
/// lean half a pixel opposite ways and the third is one wider (the construction CSS filter
/// effects specify). Returns 0 when the blur is too small to change anything.
int day_qt_blur_boxes(double sigma, int out[6]) {
    // d = sigma * 3 * sqrt(2 * pi) / 4, rounded.
    const int d = sigma > 0 ? (int)std::floor(sigma * 1.8799712059732503 + 0.5) : 0;
    if (d < 2) return 0;
    if (d % 2 == 1) {
        for (int i = 0; i < 6; i++) out[i] = (d - 1) / 2;
    } else {
        out[0] = d / 2; out[1] = d / 2 - 1;
        out[2] = d / 2 - 1; out[3] = d / 2;
        out[4] = d / 2; out[5] = d / 2;
    }
    return 1;
}

/// Blur a `w`×`h` picture of `channels` bytes to the pixel in place, `stride` bytes to the row,
/// with three box passes per axis (see `day_qt_blur_boxes`). Premultiplied color comes out
/// right, and what lies outside the picture counts as empty, so the caller pads it by the blur's
/// reach. QPainter has no blur of its own, and Qt's internal `qt_blurImage` is not public API,
/// so this is hand-written.
///
/// Each pass goes from one buffer to the other. A column pass keeps one running sum per byte of
/// a row and works along the rows, which is the order memory is in; walking the columns one by
/// one took five times as long.
void day_qt_blur_bytes(unsigned char *px, int w, int h, int stride, int channels, double sigma) {
    int boxes[6];
    if (!px || w <= 0 || h <= 0 || channels <= 0 || !day_qt_blur_boxes(sigma, boxes)) return;
    const int row = w * channels;
    std::vector<uchar> other(size_t(row) * h);
    std::vector<quint32> sums(row);
    uchar *from = px, *to = other.data();
    qptrdiff fromStride = stride, toStride = row;
    auto turn = [&]() {
        std::swap(from, to);
        std::swap(fromStride, toStride);
    };
    for (int k = 0; k < 3; k++) {
        const int left = boxes[k * 2], right = boxes[k * 2 + 1];
        // Dividing by the window, rounded, as a multiplication: a sum is at most 255 windows,
        // so the product stays inside 32 bits.
        const quint32 share = (quint32(1) << 24) / quint32(left + right + 1);
        const quint32 half = quint32(1) << 23;
        for (int y = 0; y < h; y++) {
            const uchar *s = from + y * fromStride;
            uchar *d = to + y * toStride;
            for (int c = 0; c < channels; c++) {
                quint32 sum = 0;
                for (int x = 0; x <= right && x < w; x++) sum += s[x * channels + c];
                for (int x = 0; x < w; x++) {
                    d[x * channels + c] = uchar((sum * share + half) >> 24);
                    if (x + right + 1 < w) sum += s[(x + right + 1) * channels + c];
                    if (x >= left) sum -= s[(x - left) * channels + c];
                }
            }
        }
        turn();
        std::fill(sums.begin(), sums.end(), 0);
        auto add = [&](int y) {
            const uchar *s = from + y * fromStride;
            for (int x = 0; x < row; x++) sums[x] += s[x];
        };
        auto drop = [&](int y) {
            const uchar *s = from + y * fromStride;
            for (int x = 0; x < row; x++) sums[x] -= s[x];
        };
        for (int y = 0; y <= right && y < h; y++) add(y);
        for (int y = 0; y < h; y++) {
            uchar *d = to + y * toStride;
            for (int x = 0; x < row; x++) d[x] = uchar((sums[x] * share + half) >> 24);
            if (y + right + 1 < h) add(y + right + 1);
            if (y >= left) drop(y - left);
        }
        turn();
    }
}

// The shadow of what `layer` (premultiplied ARGB) holds: its alpha blurred by `sigma` pixels
// and tinted `color`, as a premultiplied image of the same size. The layer must already be
// padded by the blur's reach.
static QImage day_qt_shadow_image(const QImage &layer, const QColor &color, double sigma) {
    const int w = layer.width(), h = layer.height();
    QImage out(w, h, QImage::Format_ARGB32_Premultiplied);
    if (out.isNull() || layer.format() != QImage::Format_ARGB32_Premultiplied) return QImage();
    std::vector<uchar> plane((size_t)w * h);
    for (int y = 0; y < h; y++) {
        const QRgb *src = reinterpret_cast<const QRgb *>(layer.constScanLine(y));
        uchar *dst = plane.data() + (size_t)y * w;
        for (int x = 0; x < w; x++) dst[x] = uchar(qAlpha(src[x]));
    }
    day_qt_blur_bytes(plane.data(), w, h, w, 1, sigma);
    // The tint at every coverage there is.
    QRgb tint[256];
    for (int v = 0; v < 256; v++) {
        const float a = v * float(color.alphaF());
        tint[v] = qRgba(int(float(color.redF()) * a + 0.5f), int(float(color.greenF()) * a + 0.5f),
                        int(float(color.blueF()) * a + 0.5f), int(a + 0.5f));
    }
    for (int y = 0; y < h; y++) {
        QRgb *dst = reinterpret_cast<QRgb *>(out.scanLine(y));
        const uchar *src = plane.data() + (size_t)y * w;
        for (int x = 0; x < w; x++) dst[x] = tint[src[x]];
    }
    return out;
}

// Gradient stops Qt will keep as given. `QGradient::setStops` REPLACES a stop that sits at the
// offset of the one before it, which turns a hard edge (two colors at one offset) into a ramp
// from the stop before; nudging the later one a hair keeps both. Input ascending.
static QGradientStops day_qt_distinct_stops(QGradientStops stops) {
    const qreal eps = 1e-6;
    for (int i = 0; i < stops.size(); i++) {
        qreal at = qBound<qreal>(0.0, stops[i].first, 1.0);
        if (i > 0 && at <= stops[i - 1].first) at = stops[i - 1].first + eps;
        stops[i].first = at;
    }
    // Pushed past the end: walk back from 1 instead.
    for (int i = stops.size() - 1; i >= 0; i--) {
        const qreal cap = i + 1 < stops.size() ? stops[i + 1].first - eps : 1.0;
        if (stops[i].first <= cap) break;
        stops[i].first = cap;
    }
    return stops;
}

// A rectangle rounded at the chosen corners only (day_spec::Corners bits: 1 top-left,
// 2 top-right, 4 bottom-right, 8 bottom-left). Physical corners, in both layout directions.
static QPainterPath day_qt_corner_path(const QRectF &r, double radius, int corners) {
    QPainterPath path;
    const double rad = qMax(0.0, qMin(radius, qMin(r.width(), r.height()) / 2.0));
    corners &= 15;
    if (rad <= 0.0 || corners == 0) { path.addRect(r); return path; }
    if (corners == 15) { path.addRoundedRect(r, rad, rad); return path; }
    const double tl = (corners & 1) ? rad : 0, tr = (corners & 2) ? rad : 0;
    const double br = (corners & 4) ? rad : 0, bl = (corners & 8) ? rad : 0;
    path.moveTo(r.left() + tl, r.top());
    path.lineTo(r.right() - tr, r.top());
    if (tr > 0) path.arcTo(QRectF(r.right() - 2 * tr, r.top(), 2 * tr, 2 * tr), 90, -90);
    path.lineTo(r.right(), r.bottom() - br);
    if (br > 0) path.arcTo(QRectF(r.right() - 2 * br, r.bottom() - 2 * br, 2 * br, 2 * br), 0, -90);
    path.lineTo(r.left() + bl, r.bottom());
    if (bl > 0) path.arcTo(QRectF(r.left(), r.bottom() - 2 * bl, 2 * bl, 2 * bl), 270, -90);
    path.lineTo(r.left(), r.top() + tl);
    if (tl > 0) path.arcTo(QRectF(r.left(), r.top(), 2 * tl, 2 * tl), 180, -90);
    path.closeSubpath();
    return path;
}

// A Day gradient as a Qt brush over `bounds` (docs/surfaces.md, docs/canvas.md). `kind` 0 is
// linear (a,b to c,d, unit points of `bounds`), 1 radial (a,b center, c radius, unit space, so
// a circle renders elliptically in a non-square box, the rule on every backend: the brush's own
// transform maps the unit square onto the box. QGradient::ObjectMode would too, but QPainter
// then draws the shape a slower way, and for a stroke takes the outline's box), 2 conic (a,b center, c the start
// angle in degrees). Day's conic angle is clockwise from +x on screen and its stops run
// clockwise; QConicalGradient's angle and stops both run COUNTER-clockwise. The same direction
// is `-start`, and stop `t` of a clockwise turn is stop `1 - t` of the counter-clockwise one,
// so the stops go in reversed. The conic center is resolved in the box, but the angle stays
// an angle on screen, so no ObjectMode: a wide box must not shear the turn. Stops ascending.
static QBrush day_qt_gradient_brush(int kind, double a, double b, double c, double d,
                                    const QGradientStops &stops, const QRectF &bounds) {
    if (kind == 2) {
        double angle = std::fmod(-c, 360.0);
        if (angle < 0) angle += 360.0;
        QConicalGradient cg(QPointF(bounds.x() + a * bounds.width(), bounds.y() + b * bounds.height()),
                            angle);
        QGradientStops turned;
        for (auto it = stops.crbegin(); it != stops.crend(); ++it)
            turned << QGradientStop(1.0 - it->first, it->second);
        cg.setStops(day_qt_distinct_stops(turned));
        return QBrush(cg);
    }
    if (kind == 1) {
        // A box with no area has only the ramp's end to show.
        if (bounds.width() <= 0 || bounds.height() <= 0)
            return QBrush(stops.isEmpty() ? QColor(Qt::transparent) : stops.last().second);
        QRadialGradient rg(QPointF(a, b), c, QPointF(a, b));
        rg.setStops(day_qt_distinct_stops(stops));
        QBrush brush(rg);
        brush.setTransform(QTransform(bounds.width(), 0, 0, bounds.height(), bounds.x(), bounds.y()));
        return brush;
    }
    QLinearGradient lg(bounds.x() + a * bounds.width(), bounds.y() + b * bounds.height(),
                       bounds.x() + c * bounds.width(), bounds.y() + d * bounds.height());
    lg.setStops(day_qt_distinct_stops(stops));
    return QBrush(lg);
}

class DaySurfaceBorder;

// A styled surface (docs/surfaces.md): the fill or gradient, the per-corner rounding and the
// border of one container. The fill is painted in that widget's own paint event through an
// event filter; the border by a child widget kept in front of the surface's content
// (DaySurfaceBorder), so a child that reaches the edge never covers it. Not a stylesheet: a
// stylesheet cascades into the children and cannot resolve a gradient's unit points against a
// frame that changes. The gradient is resolved on every paint, so it follows the widget as it
// resizes. The shadow and the rounded clip belong to DayEffect, which reads them from here. A
// child of the widget, so it goes when the widget does.
class DaySurface : public QObject {
public:
    QColor fill = QColor(0, 0, 0, 0);
    // The gradient fill: -1 none, else day_qt_gradient_brush's kind and its four numbers.
    int gradKind = -1;
    double gradA = 0, gradB = 0, gradC = 0, gradD = 0;
    QGradientStops gradStops;
    double radius = 0;
    int corners = 15;
    bool clips = false;
    QColor borderColor = QColor(0, 0, 0, 0);
    double borderWidth = 0;
    DayShadow shadow;
    // The widget this paints, as the registry's key (never dereferenced).
    QObject *const host;

    explicit DaySurface(QWidget *w) : QObject(w), host(w) {
        all().insert(host, this);
        w->installEventFilter(this);
    }
    ~DaySurface() override { all().remove(host); }
    static QHash<QObject *, DaySurface *> &all() {
        static QHash<QObject *, DaySurface *> map;
        return map;
    }
    static DaySurface *of(QObject *w) { return all().value(w, nullptr); }

    bool hasGradient() const { return gradKind >= 0 && !gradStops.isEmpty(); }
    bool hasBorder() const { return borderWidth > 0 && borderColor.alpha() > 0; }

    void paint(QWidget *w) const {
        const QRectF r(0, 0, w->width(), w->height());
        if (r.isEmpty()) return;
        QPainter p(w);
        p.setRenderHint(QPainter::Antialiasing, true);
        p.setPen(Qt::NoPen);
        const QPainterPath outline = day_qt_corner_path(r, radius, corners);
        if (hasGradient())
            p.fillPath(outline, day_qt_gradient_brush(gradKind, gradA, gradB, gradC, gradD, gradStops, r));
        else if (fill.alpha() > 0)
            p.fillPath(outline, fill);
    }

    // The border band, inside the frame: between the outline and the same outline inset by the
    // width, whose corners keep the outer ones concentric. Painted on the border child.
    void paintBorder(QWidget *on) const {
        const QRectF r(0, 0, on->width(), on->height());
        if (r.isEmpty() || !hasBorder()) return;
        QPainter p(on);
        p.setRenderHint(QPainter::Antialiasing, true);
        p.setPen(Qt::NoPen);
        const QPainterPath outline = day_qt_corner_path(r, radius, corners);
        const double bw = borderWidth;
        const QRectF inner = r.adjusted(bw, bw, -bw, -bw);
        QPainterPath band = outline;
        if (inner.width() > 0 && inner.height() > 0) {
            const double rad = qMin(radius, qMin(r.width(), r.height()) / 2.0);
            band.setFillRule(Qt::OddEvenFill);
            band.addPath(day_qt_corner_path(inner, qMax(0.0, rad - bw), corners));
        }
        p.fillPath(band, borderColor);
    }

    // Make, update or drop the border child for the current border.
    void syncBorder(QWidget *w);

protected:
    bool eventFilter(QObject *obj, QEvent *ev) override;

private:
    QPointer<QWidget> border;
};

// The border of a DaySurface, in front of every other child of the surface and transparent to
// the pointer (hit testing, drops and `day_qt_pick_at` pass through it). The surface raises it
// again whenever a child is added, since a new child goes to the front.
class DaySurfaceBorder : public QWidget {
public:
    explicit DaySurfaceBorder(QWidget *host) : QWidget(host) {
        setAttribute(Qt::WA_TransparentForMouseEvents);
        setAttribute(Qt::WA_NoSystemBackground);
        setFocusPolicy(Qt::NoFocus);
        setObjectName(QStringLiteral("daySurfaceBorder"));
        setGeometry(host->rect());
        show();
        raise();
    }

protected:
    void paintEvent(QPaintEvent *) override {
        if (const DaySurface *s = DaySurface::of(parentWidget())) s->paintBorder(this);
    }
};

void DaySurface::syncBorder(QWidget *w) {
    if (!hasBorder()) {
        if (border) border->deleteLater();
        border = nullptr;
        return;
    }
    if (!border) border = new DaySurfaceBorder(w);
    border->setGeometry(w->rect());
    border->raise();
    border->update();
}

bool DaySurface::eventFilter(QObject *obj, QEvent *ev) {
    switch (ev->type()) {
        case QEvent::Paint:
            if (auto *w = qobject_cast<QWidget *>(obj)) paint(w);
            break;
        case QEvent::Resize:
            if (border) border->setGeometry(static_cast<QWidget *>(obj)->rect());
            break;
        case QEvent::ChildAdded: {
            // A child mounted after the border goes in front of it: put the border back on
            // top once the child is in place.
            QObject *child = static_cast<QChildEvent *>(ev)->child();
            if (border && child != border && child->isWidgetType()) {
                QPointer<QWidget> b = border;
                QTimer::singleShot(0, b, [b]() {
                    if (b) b->raise();
                });
                border->raise();
            }
            break;
        }
        default:
            break;
    }
    return false;
}

class DayEffect : public QGraphicsEffect {
public:
    double opacity = 1.0;
    double tx = 0, ty = 0, sx = 1, sy = 1, rot = 0;
    double radius = 0.0;
    // Which corners `radius` cuts (day_spec::Corners bits).
    int corners = 15;
    // A surface's shadow (docs/surfaces.md): the blurred, tinted rounded rectangle drawn under
    // the widget, outside its frame. Painted here rather than by a QGraphicsDropShadowEffect
    // because a widget takes ONE graphics effect and this one already carries its opacity,
    // transform and clip; so the shadow fades, moves and scales with the surface, follows it
    // through every move and resize, and never takes part in hit testing.
    DayShadow shadow;
    double shadowRadius = 0.0;
    explicit DayEffect(QObject *parent) : QGraphicsEffect(parent) {}
    // Only a transform can spill outside the widget's frame; a plain rounded clip or an opacity
    // fade never does. The padding sets the size of the pixmap the effect renders the subtree
    // into on EVERY paint, and effects nest (a card inside a page inside a cover), so a padded
    // 161x22 chip was a 961x822 render — 220x the pixels — repeated for each enclosing effect.
    bool spills() const { return tx != 0 || ty != 0 || sx != 1 || sy != 1 || rot != 0; }
    // `updateBoundingRect` is protected; the transform tween calls this when `spills()` flips.
    void boundsChanged() { updateBoundingRect(); }
    void setShadow(const DayShadow &s, double shapeRadius) {
        if (shadow == s && shadowRadius == shapeRadius) return;
        shadow = s;
        shadowRadius = shapeRadius;
        shadowCache = QImage();
        updateBoundingRect();
        update();
    }
    QRectF boundingRectFor(const QRectF &r) const override {
        QRectF out = spills() ? r.adjusted(-400, -400, 400, 400) : r;
        if (shadow.on()) {
            const double pad = shadow.reach();
            out |= r.translated(shadow.dx, shadow.dy).adjusted(-pad, -pad, pad, pad);
        }
        return out;
    }
    void draw(QPainter *painter) override {
        // Capture the widget (and children) in logical coords; `offset` is where to blit it. Qt sets
        // the pixmap's devicePixelRatio, so drawPixmap(offset, pm) blits at the right logical size.
        QPoint offset;
        QPixmap pm = sourcePixmap(Qt::LogicalCoordinates, &offset);
        if (pm.isNull()) {
            return;
        }
        // The pixmap is padded to boundingRectFor (so a transform can spill beyond the frame), so it
        // is not the widget's size. sourceBoundingRect() is the widget's real rect — use it for the
        // pivot and the rounded clip; the widget content sits centered within the padded pixmap.
        QRectF src = sourceBoundingRect();
        QPointF c = src.center();
        painter->save();
        painter->setRenderHint(QPainter::SmoothPixmapTransform, true);
        painter->setRenderHint(QPainter::Antialiasing, true);
        painter->setOpacity(painter->opacity() * opacity);
        painter->translate(c.x() + tx, c.y() + ty);
        painter->rotate(rot);
        painter->scale(sx, sy);
        painter->translate(-c.x(), -c.y());
        if (shadow.on()) {
            const qreal dpr = pm.devicePixelRatio() > 0 ? pm.devicePixelRatio() : 1.0;
            const QImage &img = shadowFor(src.size(), dpr);
            const double pad = shadow.reach();
            if (!img.isNull())
                painter->drawImage(QPointF(src.x() + shadow.dx - pad, src.y() + shadow.dy - pad), img);
        }
        if (radius > 0.0) {
            // Re-round the corners: a QWidget doesn't clip children to its CSS border-radius, and
            // the grabbed pixmap is square, so clip to the surface radius over the real rect.
            painter->setClipPath(day_qt_corner_path(src, radius, corners));
        }
        painter->drawPixmap(offset, pm);
        painter->restore();
    }

private:
    QImage shadowCache;
    QSizeF shadowCacheSize;
    qreal shadowCacheDpr = 0;
    // The blurred silhouette for a surface of `size` points, rebuilt only when the size, the
    // pixel ratio or the shadow changes: a resize re-blurs, a repaint does not.
    const QImage &shadowFor(const QSizeF &size, qreal dpr) {
        if (!shadowCache.isNull() && shadowCacheSize == size && shadowCacheDpr == dpr)
            return shadowCache;
        shadowCacheSize = size;
        shadowCacheDpr = dpr;
        const double pad = shadow.reach();
        const int pw = (int)std::ceil((size.width() + 2 * pad) * dpr);
        const int ph = (int)std::ceil((size.height() + 2 * pad) * dpr);
        shadowCache = QImage();
        if (pw <= 0 || ph <= 0) return shadowCache;
        QImage layer(pw, ph, QImage::Format_ARGB32_Premultiplied);
        if (layer.isNull()) return shadowCache;
        layer.fill(Qt::transparent);
        {
            QPainter lp(&layer);
            lp.setRenderHint(QPainter::Antialiasing, true);
            lp.scale(dpr, dpr);
            lp.translate(pad, pad);
            lp.fillPath(day_qt_corner_path(QRectF(QPointF(0, 0), size), shadowRadius, corners),
                        Qt::black);
        }
        shadowCache = day_qt_shadow_image(layer, shadow.color, shadow.blur / 2.0 * dpr);
        shadowCache.setDevicePixelRatio(dpr);
        return shadowCache;
    }
};

static DayEffect *day_qt_effect(QWidget *w) {
    DayEffect *eff = dynamic_cast<DayEffect *>(w->graphicsEffect());
    if (!eff) {
        eff = new DayEffect(w);
        w->setGraphicsEffect(eff);
    }
    // Keep the rounded clip in sync with the widget's surface radius (set by set_surface).
    eff->radius = w->property("dayRadius").toDouble();
    if (const DaySurface *s = DaySurface::of(w)) {
        eff->corners = s->corners;
        // A shadowed surface does not clip: the shadow lies outside what a clip would keep.
        if (s->shadow.on()) eff->radius = 0.0;
        if (s->shadow.on() || eff->shadow.on()) eff->setShadow(s->shadow, s->radius);
    }
    return eff;
}

// ---- animation runs (docs/tween.md "The animation contract") ---------------------------------
//
// An animated change to a widget's opacity, transform, frame or fill plays on Qt's own
// animation framework, one run per (widget, channel):
//
//   QSequentialAnimationGroup "run"
//     QPauseAnimation               the delay, served once (rule 1)
//     QVariantAnimation × cycles    one cycle, `setLoopCount(cycles)`, -1 for ever (rules 2, 3)
//   or, with autoreverse (rule 4), Qt having no alternate direction of its own:
//     QSequentialAnimationGroup     a forward and a backward cycle, `setLoopCount(cycles / 2)`
//     QVariantAnimation             one more forward cycle when the count is odd
//
// A cycle's QVariantAnimation carries the curve as key values: AnimSpec::keyframes() sampled
// by day-toolkit-qt, which Qt interpolates linearly between neighbors. That is a physical
// spring's exact response, overshoot included (rule 6), and the exact easing curves (Qt's
// InOutQuad is not Day's smoothstep). Each tick hands the progress to the channel's `step`,
// which writes `start + (target - start) * progress`; the run's end writes the target exactly
// (rule 5). The start is what the widget shows when the call arrives, so a retarget begins from
// the value in flight; a set without an animation stops the run and lands at once (rule 7).

// One AnimSpec as day-toolkit-qt lowers it (`QtAnim`): the delay and one cycle in milliseconds,
// the number of cycles (-1 = until the property is next set), whether every second cycle plays
// backwards, and one forward cycle's progress at `n_keys` evenly spaced points (first 0, last
// 1, outside 0..1 where a spring overshoots).
struct DayQtAnim {
    int delay_ms;
    int duration_ms;
    int cycles;
    int autoreverse;
    const double *keys;
    int n_keys;
};

// One cycle on Qt's animation clock: the samples as key values at even offsets, read in
// reverse for a backward cycle (progress at `u` is the forward cycle's at `1 - u`). Each value
// goes to `step`; the connection lives as long as `run`.
static QVariantAnimation *day_qt_cycle(const DayQtAnim &a, bool backward,
                                       const std::function<void(double)> &step, QObject *run) {
    auto *cycle = new QVariantAnimation;
    cycle->setDuration(a.duration_ms);
    QVariantAnimation::KeyValues keys;
    if (a.keys && a.n_keys >= 2) {
        const int n = a.n_keys;
        for (int i = 0; i < n; i++)
            keys << QVariantAnimation::KeyValue(double(i) / double(n - 1),
                                                QVariant(a.keys[backward ? n - 1 - i : i]));
    } else {
        keys << QVariantAnimation::KeyValue(0.0, QVariant(backward ? 1.0 : 0.0))
             << QVariantAnimation::KeyValue(1.0, QVariant(backward ? 0.0 : 1.0));
    }
    cycle->setKeyValues(keys);
    QObject::connect(cycle, &QVariantAnimation::valueChanged, run,
                     [step](const QVariant &v) { step(v.toDouble()); });
    return cycle;
}

// Stop `holder`'s run on `channel`, leaving the property where it shows now. The run's signals
// are blocked first: Qt reports a stopped run of undetermined length as `finished`, which
// would land the old target.
static void day_qt_run_stop(QObject *holder, const char *channel) {
    const auto runs = holder->findChildren<QAbstractAnimation *>(QString::fromLatin1(channel),
                                                                 Qt::FindDirectChildrenOnly);
    for (QAbstractAnimation *run : runs) {
        run->setObjectName(QString());
        run->blockSignals(true);
        run->stop();
        run->deleteLater();
    }
}

// Play `a` on `holder`'s `channel`: `step(progress)` shows the in-between value, `land()` the
// target. A null `a`, or one with nothing to play, stops the channel's run and lands at once.
// The run is a child of `holder`, so it ends with it. (Not a template: this lives in
// `extern "C"`.)
static void day_qt_run(QObject *holder, const char *channel, const DayQtAnim *a,
                       const std::function<void(double)> &step, const std::function<void()> &land) {
    day_qt_run_stop(holder, channel);
    if (!a || a->cycles == 0 || (a->delay_ms <= 0 && a->duration_ms <= 0)) {
        land();
        return;
    }
    auto *run = new QSequentialAnimationGroup(holder);
    run->setObjectName(QString::fromLatin1(channel));
    if (a->delay_ms > 0) run->addPause(a->delay_ms);
    if (a->duration_ms > 0) {
        if (!a->autoreverse) {
            QVariantAnimation *cycle = day_qt_cycle(*a, false, step, run);
            cycle->setLoopCount(a->cycles < 0 ? -1 : a->cycles);
            run->addAnimation(cycle);
        } else {
            const int pairs = a->cycles < 0 ? -1 : a->cycles / 2;
            if (pairs != 0) {
                auto *pair = new QSequentialAnimationGroup;
                pair->addAnimation(day_qt_cycle(*a, false, step, run));
                pair->addAnimation(day_qt_cycle(*a, true, step, run));
                pair->setLoopCount(pairs);
                run->addAnimation(pair);
            }
            if (a->cycles > 0 && a->cycles % 2 == 1)
                run->addAnimation(day_qt_cycle(*a, false, step, run));
        }
    }
    QObject::connect(run, &QAbstractAnimation::finished, holder, [run, land]() {
        run->setObjectName(QString());
        land();
        run->deleteLater();
    });
    run->start();
}

// The fill a container shows now (its stylesheet color, its painted surface's fill, or a
// scroll area's viewport color), or an invalid color when it has none.
static QColor day_qt_fill_shown(QWidget *widget) {
    if (auto *sa = qobject_cast<QAbstractScrollArea *>(widget)) {
        QWidget *vp = sa->viewport();
        return vp->autoFillBackground() ? vp->palette().color(QPalette::Window) : QColor();
    }
    if (const DaySurface *s = DaySurface::of(widget)) return s->hasGradient() ? QColor() : s->fill;
    return widget->property("dayFill").value<QColor>();
}

void day_qt_widget_set_section_card(void *w, double radius) {
    auto *widget = static_cast<QWidget *>(w);
    static unsigned long counter = 0;
    if (widget->objectName().isEmpty())
        widget->setObjectName(QString("daySectionCard%1").arg(counter++));
    widget->setAttribute(Qt::WA_StyledBackground, true);
    widget->setStyleSheet(QStringLiteral("#%1 { background-color: rgba(127,127,127,12%); border-radius: %2px; }")
                              .arg(widget->objectName())
                              .arg(radius));
}

// SurfaceRole::Window: the window's own background, the color an opaque cover fills with
// (`autoFillBackground` over the Window role), as a scoped stylesheet so it can be rounded. A
// clipping one routes its subtree through the rounded-clip DayEffect, as day_qt_widget_set_surface
// does.
void day_qt_widget_set_window_surface(void *w, double radius, int clips) {
    auto *widget = static_cast<QWidget *>(w);
    static unsigned long counter = 0;
    if (widget->objectName().isEmpty())
        widget->setObjectName(QString("dayWindowSurface%1").arg(counter++));
    widget->setAttribute(Qt::WA_StyledBackground, true);
    widget->setProperty("dayRadius", radius);
    widget->setProperty("dayClips", clips);
    widget->setStyleSheet(QStringLiteral("#%1 { background-color: palette(window); border-radius: %2px; }")
                              .arg(widget->objectName())
                              .arg(radius));
    if (radius > 0.0 && clips) {
        day_qt_effect(widget);
        widget->graphicsEffect()->update();
    }
}

void day_qt_widget_set_surface(void *w, double r, double g, double b, double a, double radius,
                               int clips) {
    QWidget *widget = static_cast<QWidget *>(w);
    // A scroll area's fill goes on its viewport's palette, never on a stylesheet (see
    // day_qt_scroll_new): the bars would stop being native. The radius is not honored here;
    // a rounded scroll is a clip the caller can put on a container around it.
    if (auto *sa = qobject_cast<QAbstractScrollArea *>(widget)) {
        (void)radius;
        (void)clips;
        QWidget *vp = sa->viewport();
        QPalette p = vp->palette();
        p.setColor(QPalette::Window, QColor::fromRgbF(r, g, b, a));
        vp->setPalette(p);
        vp->setBackgroundRole(QPalette::Window);
        vp->setAutoFillBackground(a > 0.0);
        return;
    }
    // A unique object name scopes the stylesheet to this widget (`#name { ... }`) so the fill does
    // not bleed into child widgets the way a bare `background-color` on a parent QWidget would.
    static unsigned long counter = 0;
    if (widget->objectName().isEmpty())
        widget->setObjectName(QString("daySurface%1").arg(counter++));
    widget->setAttribute(Qt::WA_StyledBackground, true);
    // Remember the radius/clips so a later background-only update (day_qt_widget_set_bg — e.g. a
    // reactive `.background`) can rebuild the stylesheet without dropping the rounded corners.
    widget->setProperty("dayRadius", radius);
    widget->setProperty("dayClips", clips);
    // The fill shown, for an animated change to start from and `day_qt_read_displayed`.
    widget->setProperty("dayFill", QColor::fromRgbF(qBound(0.0, r, 1.0), qBound(0.0, g, 1.0),
                                                    qBound(0.0, b, 1.0), qBound(0.0, a, 1.0)));
    QString body;
    if (a > 0.0) {
        body += QString("background-color: rgba(%1,%2,%3,%4);")
                    .arg(int(r * 255.0 + 0.5))
                    .arg(int(g * 255.0 + 0.5))
                    .arg(int(b * 255.0 + 0.5))
                    .arg(a, 0, 'f', 3);
    }
    if (radius > 0.0)
        body += QString("border-radius: %1px;").arg(radius);
    widget->setStyleSheet(QString("#%1 { %2 }").arg(widget->objectName()).arg(body));
    // A QWidget's CSS border-radius rounds only its OWN background, not its children — so a clipped
    // rounded surface (`clips`, e.g. `.corner_radius`) would still show square child fills at the
    // corners. Route such a surface's subtree through the rounded-clip DayEffect (the same effect
    // used for transform/opacity), giving antialiased corners that match the other toolkits. A
    // non-clipping rounded fill stays on the stylesheet alone (cheaper; keeps native child drawing).
    if (radius > 0.0 && clips) {
        day_qt_effect(widget); // creates if absent; reads dayRadius (set above) into eff->radius
        widget->graphicsEffect()->update();
    } else if (DayEffect *eff = dynamic_cast<DayEffect *>(widget->graphicsEffect())) {
        eff->radius = radius;
        eff->update();
    }
}

/// A styled surface (docs/surfaces.md): `spec` is 24 numbers — fill r,g,b,a · radius · corner
/// bits · clips · border r,g,b,a · border width · shadow r,g,b,a · shadow blur, dx, dy ·
/// gradient kind (0 none, else 1 + day_qt_gradient_brush's kind) · the gradient's four
/// numbers (linear start x,y and end x,y; radial center x,y and radius; conic center x,y and
/// start degrees) — and `stops` is `n_stops` groups of (offset, r, g, b, a), ascending. The
/// widget paints the fill and the corners itself and the border on a child in front of its
/// content (DaySurface); the shadow and a rounded clip ride its DayEffect. Idempotent: a
/// reactive surface (`ContainerPatch::Surface`) and an appearance switch send it again.
void day_qt_widget_set_styled_surface(void *w, const double *spec, const double *stops,
                                      int n_stops) {
    QWidget *widget = static_cast<QWidget *>(w);
    if (!widget || !spec) return;
    DaySurface *s = DaySurface::of(widget);
    if (!s) {
        // A container that had a stylesheet fill (day_qt_widget_set_surface) paints from now
        // on: drop the stylesheet so its color does not show under the painted surface.
        if (widget->property("dayFill").isValid()) {
            widget->setStyleSheet(QString());
            widget->setProperty("dayFill", QVariant());
        }
        s = new DaySurface(widget);
    }
    day_qt_run_stop(widget, "dayFill");
    s->fill = QColor::fromRgbF(spec[0], spec[1], spec[2], spec[3]);
    s->radius = qMax(0.0, spec[4]);
    s->corners = (int)spec[5] & 15;
    s->clips = spec[6] != 0.0;
    s->borderColor = QColor::fromRgbF(spec[7], spec[8], spec[9], spec[10]);
    s->borderWidth = qMax(0.0, spec[11]);
    s->shadow.color = QColor::fromRgbF(spec[12], spec[13], spec[14], spec[15]);
    s->shadow.blur = qMax(0.0, spec[16]);
    s->shadow.dx = spec[17];
    s->shadow.dy = spec[18];
    s->gradKind = spec[19] >= 1.0 && stops && n_stops > 0 ? qBound(0, (int)spec[19] - 1, 2) : -1;
    s->gradA = spec[20];
    s->gradB = spec[21];
    s->gradC = spec[22];
    s->gradD = spec[23];
    QGradientStops gs;
    for (int i = 0; s->gradKind >= 0 && i < n_stops; i++) {
        const double *v = stops + i * 5;
        gs << QGradientStop(v[0], QColor::fromRgbF(v[1], v[2], v[3], v[4]));
    }
    s->gradStops = gs;
    // The rounding other entry points read (day_qt_effect, a later background patch).
    widget->setProperty("dayRadius", s->corners == 0 ? 0.0 : s->radius);
    widget->setProperty("dayClips", s->clips ? 1 : 0);
    const bool rounded = s->radius > 0.0 && s->corners != 0;
    if ((rounded && s->clips) || s->shadow.on() || widget->graphicsEffect()) {
        day_qt_effect(widget);
        widget->graphicsEffect()->update();
    }
    s->syncBorder(widget);
    widget->update();
}

// Whether the container paints its own surface (DaySurface): from then on every change to its
// surface goes through day_qt_widget_set_styled_surface.
int day_qt_widget_has_styled_surface(void *w) {
    return DaySurface::of(static_cast<QWidget *>(w)) ? 1 : 0;
}

// Update only the background color, preserving the radius/clips captured by the last
// day_qt_widget_set_surface (so a reactive `.background` doesn't square off a rounded surface).
static void day_qt_fill_set(QWidget *widget, double r, double g, double b, double a) {
    // A styled surface keeps its corners, border and shadow; the color replaces its fill,
    // a gradient included.
    if (DaySurface *s = DaySurface::of(widget)) {
        s->fill = QColor::fromRgbF(r, g, b, a);
        s->gradKind = -1;
        widget->update();
        return;
    }
    double radius = widget->property("dayRadius").toDouble();
    int clips = widget->property("dayClips").toInt();
    day_qt_widget_set_surface(widget, r, g, b, a, radius, clips);
}

// An in-between fill of an animated background. A stylesheet fill would be re-parsed and its
// subtree re-polished on every tick, so a stylesheet-filled container becomes a painted surface
// (DaySurface: the same rounded fill, painted in its own paint event) for good on its first
// animated change; a scroll area's viewport takes the color through its palette.
static void day_qt_fill_show(QWidget *widget, const QColor &c) {
    if (auto *sa = qobject_cast<QAbstractScrollArea *>(widget)) {
        QWidget *vp = sa->viewport();
        QPalette p = vp->palette();
        p.setColor(QPalette::Window, c);
        vp->setPalette(p);
        return;
    }
    DaySurface *s = DaySurface::of(widget);
    if (!s) {
        const double radius = widget->property("dayRadius").toDouble();
        const int clips = widget->property("dayClips").toInt();
        // Keep the stylesheet's rounding (and the clip it routes through DayEffect), drop its fill.
        day_qt_widget_set_surface(widget, 0, 0, 0, 0, radius, clips);
        s = new DaySurface(widget);
        s->radius = qMax(0.0, radius);
        s->clips = clips != 0;
    }
    s->fill = c;
    widget->update();
}

// A container's background, animated under `anim` (rule 8) from the fill it shows to `r,g,b,a`,
// blending each sRGB channel (and the alpha) linearly. A fill appearing or going away, a
// gradient surface, or a null `anim` applies at once and stops any run in flight.
void day_qt_widget_set_bg(void *w, double r, double g, double b, double a, const DayQtAnim *anim) {
    QWidget *widget = static_cast<QWidget *>(w);
    const QColor from = day_qt_fill_shown(widget);
    const QColor to = QColor::fromRgbF(qBound(0.0, r, 1.0), qBound(0.0, g, 1.0),
                                       qBound(0.0, b, 1.0), qBound(0.0, a, 1.0));
    if (!from.isValid() || from.alpha() == 0 || to.alpha() == 0 || from == to) anim = nullptr;
    const double fr = from.redF(), fg = from.greenF(), fb = from.blueF(), fa = from.alphaF();
    day_qt_run(
        widget, "dayFill", anim,
        [=](double t) {
            auto mix = [t](double x, double y) { return qBound(0.0, x + (y - x) * t, 1.0); };
            day_qt_fill_show(widget, QColor::fromRgbF(mix(fr, r), mix(fg, g), mix(fb, b), mix(fa, a)));
        },
        [=]() { day_qt_fill_set(widget, r, g, b, a); });
}

// --- label ---
// A Day label (docs/text.md, docs/text-runs.md). QLabel stays the renderer, so painting,
// selection, link hit testing, keyboard link traversal and accessibility are Qt's own. What
// QLabel lacks, DayLabel supplies by choosing WHAT QLabel shows:
//
// - The SOURCE is what Day gave: plain text, or Day's Qt rich text (runs). It is what
//   `read_native`, accessibility and selection offsets refer to.
// - The DISPLAY is what QLabel holds. It equals the source, except that a label held to
//   `max_lines` lines (or to one, `.single_line()`) that does not fit its width shows the lines
//   that fit, made hard breaks, and a last line elided where `truncation` says
//   (`QFontMetricsF::elidedText` with ElideRight/Left/Middle; Tail only for rich text, whose
//   runs a character-level elision would cut through). It is recomputed whenever the width,
//   the font, the paragraph attributes or the text change.
// - Line height, justification and a direction Day set on the label need Qt's rich-text
//   engine, so such a label shows its text as rich text even when the source is plain:
//   `<p style="white-space:pre-wrap; line-height:Lpx; -qt-line-height-type:fixed">`.
//   Qt's FixedHeight puts each line's baseline at 4/5 of the line box, close to (not exactly)
//   the CSS split of the extra space.
// - Letter spacing is the font's own (`QFont::AbsoluteSpacing`, ems times the font's pixel
//   size), so plain and rich text, QLabel's measuring and the elision all see it.
//
// Measuring goes through a hidden QLabel configured like the label and holding the display
// content for the proposed width, so a measured height is exactly what QLabel then paints.
struct DayLabelSeg {
    int disp; // start in the display's plain text (UTF-16)
    int src;  // start in the source's plain text (UTF-16)
    int len;
};

class DayLabel : public QLabel {
public:
    explicit DayLabel(const QString &text) : src(text) {}

    QString src;            // plain text, or Day's Qt rich text when `srcRich`
    bool srcRich = false;
    bool wraps = true;      // false for `.single_line()`
    int maxLines = 0;       // 0 = unlimited
    int trunc = 0;          // 0 tail, 1 head, 2 middle
    double letterEm = 0.0;  // letter spacing in ems
    double lineMul = 0.0;   // line height as a multiple of the font size; <= 0 natural
    int align = 0;          // 0 leading, 1 center, 2 trailing, 3 justified
    bool selectable = false;
    bool dirSet = false;    // Day set this label's direction (`set_layout_direction`)
    uint64_t selId = 0;
    void (*selCb)(uint64_t, int, int) = nullptr;
    int lastSelStart = 0, lastSelEnd = 0;

    struct Display {
        QString text;
        bool rich = false;
        bool clamped = false;
        QList<DayLabelSeg> map; // empty = identity
    };

    bool usesRich() const { return srcRich || lineMul > 0 || align == 3 || dirSet; }
    bool clamps() const { return !wraps || maxLines > 0; }
    int lineLimit() const { return wraps ? maxLines : 1; }
    bool hasLinks() const { return srcRich && src.contains(QLatin1String("<a "), Qt::CaseInsensitive); }

    // The font's em in device-independent pixels: the unit of letter spacing and line height.
    double emPx() const {
        const QFont f = font();
        if (f.pixelSize() > 0) return f.pixelSize();
        return f.pointSizeF() * logicalDpiY() / 72.0;
    }

    static QString plainHtml(const QString &s) {
        QString out = s.toHtmlEscaped();
        out.replace(QLatin1Char('\n'), QLatin1String("<br>"));
        return out;
    }

    // Rich-text content around an inner fragment: whitespace kept as written (the plain
    // label's behavior), the fixed line height, and Day's direction for this label.
    QString wrap(const QString &inner) const {
        QString style = QStringLiteral("white-space:pre-wrap;");
        if (lineMul > 0)
            style += QStringLiteral("line-height:%1px;-qt-line-height-type:fixed;")
                         .arg(lineMul * emPx(), 0, 'f', 2);
        QString dir;
        if (dirSet)
            dir = layoutDirection() == Qt::RightToLeft ? QStringLiteral(" dir=\"rtl\"")
                                                       : QStringLiteral(" dir=\"ltr\"");
        return QStringLiteral("<p style=\"") + style + QLatin1Char('"') + dir + QLatin1Char('>') +
               inner + QStringLiteral("</p>");
    }

    QString fullContent() const {
        if (!usesRich()) return src;
        return wrap(srcRich ? src : plainHtml(src));
    }

    // The source as plain text, the way Qt's document holds it (one unit per <br>).
    QString rawPlain() const {
        if (!srcRich) return src;
        QTextDocument doc;
        doc.setHtml(wrap(src));
        QString t = doc.toRawText();
        t.replace(QChar::LineSeparator, QLatin1Char('\n'));
        t.replace(QChar::ParagraphSeparator, QLatin1Char('\n'));
        return t;
    }

    // A document laid out the way QLabel lays out its rich text (QLabelPrivate::
    // ensureTextLayouted): the label's font, alignment and wrap mode, no frame margin.
    void setupDoc(QTextDocument &doc, const QString &html, int width) const {
        doc.setDefaultFont(font());
        QTextOption opt = doc.defaultTextOption();
        opt.setAlignment(alignment());
        opt.setWrapMode(wraps ? QTextOption::WordWrap : QTextOption::ManualWrap);
        if (layoutDirection() == Qt::RightToLeft) opt.setTextDirection(Qt::RightToLeft);
        doc.setDefaultTextOption(opt);
        doc.setDocumentMargin(0);
        doc.setHtml(html);
        doc.setTextWidth(wraps ? width : -1);
    }

    struct Line {
        int start;
        qreal width;
    };
    static QList<Line> docLines(QTextDocument &doc) {
        QList<Line> lines;
        (void)doc.size(); // lays the whole document out
        for (QTextBlock b = doc.begin(); b.isValid(); b = b.next()) {
            QTextLayout *l = b.layout();
            if (!l) continue;
            for (int i = 0; i < l->lineCount(); i++) {
                const QTextLine line = l->lineAt(i);
                lines.push_back({b.position() + line.textStart(), line.naturalTextWidth()});
            }
        }
        return lines;
    }

    // `html` up to plain position `limit`, with a `<br>` inserted at plain position `breakAt`
    // (-1 for none). Positions count what Qt's document counts: one per character (UTF-16
    // unit), entity and `<br>`; tags count nothing. Unclosed tags are closed by Qt's parser.
    static QString htmlPrefix(const QString &html, int limit, int breakAt) {
        QString out;
        int count = 0;
        int i = 0;
        const int n = int(html.size());
        auto unit = [&]() {
            if (count == breakAt) {
                out += QStringLiteral("<br>");
                breakAt = -1;
            }
        };
        while (i < n && count < limit) {
            const QChar c = html.at(i);
            if (c == QLatin1Char('<')) {
                int j = int(html.indexOf(QLatin1Char('>'), i));
                if (j < 0) j = n - 1;
                const QString tag = html.mid(i, j - i + 1);
                const bool br = tag.startsWith(QLatin1String("<br"), Qt::CaseInsensitive) &&
                                (tag.size() == 4 || !tag.at(3).isLetter());
                if (br) {
                    unit();
                    count++;
                }
                out += tag;
                i = j + 1;
                continue;
            }
            if (c == QLatin1Char('&')) {
                const int j = int(html.indexOf(QLatin1Char(';'), i));
                if (j > i && j - i <= 10) {
                    unit();
                    out += html.mid(i, j - i + 1);
                    count++;
                    i = j + 1;
                    continue;
                }
            }
            unit();
            out += c;
            count++;
            i++;
        }
        if (!out.isEmpty() && out.back().isHighSurrogate()) out.chop(1);
        if (breakAt >= 0 && count == breakAt) out += QStringLiteral("<br>");
        return out;
    }

    Display clampPlain(int width, int n, const Display &full) const {
        const QFont f = font();
        QList<Line> lines;
        bool overflow = false;
        int at = 0;
        const QStringList paras = src.split(QLatin1Char('\n'));
        for (const QString &para : paras) {
            QTextLayout layout(para, f);
            QTextOption opt;
            opt.setWrapMode(wraps ? QTextOption::WordWrap : QTextOption::ManualWrap);
            layout.setTextOption(opt);
            layout.beginLayout();
            bool any = false;
            for (;;) {
                QTextLine line = layout.createLine();
                if (!line.isValid()) break;
                line.setLineWidth(wraps ? qreal(width) : 1e6);
                lines.push_back({at + line.textStart(), line.naturalTextWidth()});
                if (!wraps && line.naturalTextWidth() > width) overflow = true;
                any = true;
            }
            layout.endLayout();
            if (!any) lines.push_back({at, 0});
            at += int(para.size()) + 1;
        }
        if (lines.size() <= n && !overflow) return full;
        const int last = int(std::min<qsizetype>(n, lines.size())) - 1;
        const int cut = lines.at(last).start;
        Display d;
        d.clamped = true;
        QString shown = src.left(cut);
        d.map.push_back({0, 0, cut});
        if (cut > 0 && src.at(cut - 1) != QLatin1Char('\n')) shown += QLatin1Char('\n');
        const int base = int(shown.size());
        QString rest = src.mid(cut);
        rest.replace(QLatin1Char('\n'), QLatin1Char(' '));
        const Qt::TextElideMode mode =
            trunc == 1 ? Qt::ElideLeft : trunc == 2 ? Qt::ElideMiddle : Qt::ElideRight;
        const QFontMetricsF fm(f);
        QString tail = fm.elidedText(rest, mode, width);
        if (tail == rest) {
            // The remainder fits on one line only because hard breaks cut it up: end this
            // line's own paragraph with the ellipsis instead of pulling the next one up.
            const int end = int(src.indexOf(QLatin1Char('\n'), cut));
            rest = src.mid(cut, end < 0 ? -1 : end - cut);
            tail = fm.elidedText(rest + QChar(0x2026), Qt::ElideRight, width);
        }
        // What of `rest` the elided line kept: a head before the ellipsis, a tail after it.
        int a = 0;
        while (a < tail.size() && a < rest.size() && tail.at(a) == rest.at(a)) a++;
        int b = 0;
        while (b < int(tail.size()) - a - 1 && b < int(rest.size()) - a &&
               tail.at(tail.size() - 1 - b) == rest.at(rest.size() - 1 - b))
            b++;
        d.map.push_back({base, cut, a});
        if (b > 0) d.map.push_back({base + int(tail.size()) - b, cut + int(rest.size()) - b, b});
        shown += tail;
        d.rich = usesRich();
        d.text = d.rich ? wrap(plainHtml(shown)) : shown;
        return d;
    }

    Display clampRich(int width, int n, const Display &full) const {
        QTextDocument doc;
        setupDoc(doc, full.text, width);
        const QList<Line> lines = docLines(doc);
        if (lines.size() <= n && (wraps || doc.idealWidth() <= width)) return full;
        const int last = int(std::min<qsizetype>(n, lines.size())) - 1;
        const int cut = lines.at(last).start;
        const int total = doc.characterCount() - 1;
        const QChar before = cut > 0 ? doc.characterAt(cut - 1) : QChar();
        const bool brk = cut > 0 && before != QChar::LineSeparator && before != QChar::ParagraphSeparator;
        auto candidate = [&](int keep) {
            return wrap(htmlPrefix(src, cut + keep, brk ? cut : -1) + QChar(0x2026));
        };
        auto fits = [&](int keep) {
            QTextDocument probe;
            setupDoc(probe, candidate(keep), width);
            return docLines(probe).size() <= n && (wraps || probe.idealWidth() <= width);
        };
        int lo = 0, hi = std::max(0, total - cut - 1);
        while (lo < hi) {
            const int mid = (lo + hi + 1) / 2;
            if (fits(mid))
                lo = mid;
            else
                hi = mid - 1;
        }
        Display d;
        d.clamped = true;
        d.rich = true;
        d.text = candidate(lo);
        d.map.push_back({0, 0, cut});
        d.map.push_back({cut + (brk ? 1 : 0), cut, lo});
        return d;
    }

    Display displayFor(int width) const {
        Display full;
        full.text = fullContent();
        full.rich = usesRich();
        if (!clamps() || width <= 0) return full;
        const int n = lineLimit();
        return srcRich ? clampRich(width, n, full) : clampPlain(width, n, full);
    }

    // Display position → source position. A position inside an ellipsis belongs to the text
    // it stands for: a start goes to its beginning, an end to its end.
    int toSrc(int d, bool isEnd, int srcLen) const {
        if (map.isEmpty()) return std::min(d, srcLen);
        int prevEnd = 0;
        for (const DayLabelSeg &s : map) {
            if (d < s.disp) return isEnd ? s.src : prevEnd;
            if (d <= s.disp + s.len) return s.src + d - s.disp;
            prevEnd = s.src + s.len;
        }
        return isEnd ? srcLen : prevEnd;
    }

    QList<DayLabelSeg> map;
    bool clamped = false;
    QString shownKey;

    // Show the display content for the label's current width.
    void refresh(bool force = false) {
        const int width = contentsRect().width();
        const QString key = QString::number(width) + QLatin1Char('\x1f') + font().key() +
                            QString::number(int(layoutDirection())) +
                            QString::number(int(alignment()));
        if (!force && key == shownKey) return;
        shownKey = key;
        const Display d = displayFor(width);
        const Qt::TextFormat fmt = d.rich ? Qt::RichText : Qt::PlainText;
        if (textFormat() != fmt || text() != d.text) {
            setTextFormat(fmt);
            QLabel::setText(d.text);
            // QLabel carries a select-all over to the new text; the old selection means
            // nothing in it, so the reader starts over (and hears it cleared).
            if (hasSelectedText()) setSelection(0, 0);
        }
        map = d.map;
        clamped = d.clamped;
        if (!property("day_app_named").toBool()) {
            const QString name = clamped ? rawPlain() : QString();
            if (accessibleName() != name) setAccessibleName(name);
        }
        reportSelection();
    }

    // A selectable label takes the selection flags (and the link flags when it shows a link);
    // any other label keeps the link flags it has always had, whatever it shows. Those make
    // every label a Tab stop (QLabel gives LinksAccessibleByKeyboard StrongFocus), which also
    // keeps Qt from focusing the first focusable Day view when a window activates with no
    // focus widget (QApplicationPrivate::setActiveWindow); dropping them needs a window-level
    // initial-focus policy first.
    void applyFlags() {
        Qt::TextInteractionFlags f = Qt::LinksAccessibleByMouse | Qt::LinksAccessibleByKeyboard;
        if (selectable) {
            f = Qt::TextSelectableByMouse | Qt::TextSelectableByKeyboard;
            if (hasLinks()) f |= Qt::LinksAccessibleByMouse | Qt::LinksAccessibleByKeyboard;
        }
        if (textInteractionFlags() != f) setTextInteractionFlags(f);
    }

    // Leading and trailing are Qt's logical AlignLeft/AlignRight (no AlignAbsolute), which
    // QStyle::visualAlignment and the text layout flip in a right-to-left label.
    void applyAlign() {
        Qt::Alignment h = Qt::AlignLeft;
        if (align == 1) h = Qt::AlignHCenter;
        else if (align == 2) h = Qt::AlignRight;
        else if (align == 3) h = Qt::AlignJustify;
        setAlignment(h | Qt::AlignTop);
    }

    // The letter spacing in pixels for the current font size. Called after every base font
    // change (which copies the old spacing along).
    void applyFontExtras() {
        QFont f = font();
        const double px = letterEm * emPx();
        if (letterEm == 0.0 && f.letterSpacing() == 0.0) return;
        if (f.letterSpacingType() == QFont::AbsoluteSpacing && std::abs(f.letterSpacing() - px) < 1.0 / 32) // QFont keeps 1/64 px
            return;
        f.setLetterSpacing(QFont::AbsoluteSpacing, px);
        setFont(f);
    }

    // Byte offsets into the source's plain text (what Day displays), for `Event::TextSelected`.
    void reportSelection() {
        if (!selCb) return;
        int start = 0, end = 0;
        if (hasSelectedText()) {
            const QString plain = rawPlain();
            const int len = int(plain.size());
            const int ds = selectionStart();
            const int de = ds + int(selectedText().size());
            const int s = std::clamp(toSrc(ds, false, len), 0, len);
            const int e = std::clamp(toSrc(de, true, len), s, len);
            start = int(plain.left(s).toUtf8().size());
            end = int(plain.left(e).toUtf8().size());
        }
        if (start == end) start = end = 0;
        if (start == lastSelStart && end == lastSelEnd) return;
        lastSelStart = start;
        lastSelEnd = end;
        selCb(selId, start, end);
    }

    QString measureKey() const {
        return src + QLatin1Char('\x1f') + font().key() + QLatin1Char('\x1f') +
               QString::number(int(srcRich)) + QString::number(int(wraps)) +
               QString::number(maxLines) + QString::number(trunc) +
               QString::number(letterEm) + QString::number(lineMul) + QString::number(align) +
               QString::number(int(layoutDirection())) + QString::number(int(dirSet)) +
               QString::number(int(textInteractionFlags()));
    }

protected:
    void resizeEvent(QResizeEvent *e) override {
        QLabel::resizeEvent(e);
        refresh();
    }
    void changeEvent(QEvent *e) override {
        QLabel::changeEvent(e);
        if (e->type() == QEvent::FontChange || e->type() == QEvent::LayoutDirectionChange)
            refresh(true);
    }
    // QLabel has no selection signal: compare after everything that can move the selection.
    void mouseMoveEvent(QMouseEvent *e) override {
        QLabel::mouseMoveEvent(e);
        if (e->buttons() != Qt::NoButton) reportSelection();
    }
    void mouseReleaseEvent(QMouseEvent *e) override {
        QLabel::mouseReleaseEvent(e);
        reportSelection();
    }
    void mousePressEvent(QMouseEvent *e) override {
        QLabel::mousePressEvent(e);
        reportSelection();
    }
    void mouseDoubleClickEvent(QMouseEvent *e) override {
        QLabel::mouseDoubleClickEvent(e);
        reportSelection();
    }
    void keyPressEvent(QKeyEvent *e) override {
        QLabel::keyPressEvent(e);
        reportSelection();
    }
    void keyReleaseEvent(QKeyEvent *e) override {
        QLabel::keyReleaseEvent(e);
        reportSelection();
    }
    void focusOutEvent(QFocusEvent *e) override {
        QLabel::focusOutEvent(e);
        reportSelection();
    }
    void contextMenuEvent(QContextMenuEvent *e) override {
        QLabel::contextMenuEvent(e);
        reportSelection();
    }
};

static DayLabel *day_qt_day_label(void *w) {
    return dynamic_cast<DayLabel *>(static_cast<QWidget *>(w));
}

void *day_qt_label_new(const char *text, int wraps) {
    auto *l = new DayLabel(QString::fromUtf8(text));
    l->wraps = wraps != 0;
    l->setWordWrap(l->wraps);
    l->applyFlags();
    if (g_rtl) l->setLayoutDirection(Qt::RightToLeft);
    l->applyAlign();
    l->refresh(true);
    return l;
}
// Link runs (docs/text-runs.md). QLabel hit-tests the `<a href>` in its rich text itself and
// emits linkActivated; external opening stays OFF so Day's own `.on_link()` decides. The
// interaction flags are `DayLabel::applyFlags`'.
void day_qt_label_on_link(void *w, uint64_t id, void (*cb)(uint64_t, const char *)) {
    QLabel *l = static_cast<QLabel *>(w);
    l->setOpenExternalLinks(false);
    QObject::connect(l, &QLabel::linkActivated, [id, cb](const QString &url) {
        QByteArray ba = url.toUtf8();
        cb(id, ba.constData());
    });
}
// A label's horizontal alignment (0 leading, 1 center, 2 trailing, 3 justified). Applies to
// plain and rich text alike, and follows the label's own direction.
void day_qt_label_set_align(void *w, int align) {
    if (DayLabel *l = day_qt_day_label(w)) {
        l->align = align;
        l->applyAlign();
        l->refresh(true);
    }
}
/// Set a label's text as RICH text — day's markup serializer produced the HTML (docs/text-runs.md).
///
/// `Qt::RichText` explicitly, never `AutoText`: auto-detection guesses from the content, so a
/// PLAIN translated string that happens to contain `<` would silently start being parsed as
/// markup. Day decides which it is, not a heuristic.
void day_qt_label_set_rich_text(void *w, const char *html) {
    if (DayLabel *l = day_qt_day_label(w)) {
        l->src = QString::fromUtf8(html);
        l->srcRich = true;
        l->applyFlags();
        l->refresh(true);
    }
}
void day_qt_label_set_text(void *w, const char *text) {
    // Back to plain when a label loses its runs, or the previous markup would keep parsing.
    if (DayLabel *l = day_qt_day_label(w)) {
        l->src = QString::fromUtf8(text);
        l->srcRich = false;
        l->applyFlags();
        l->refresh(true);
    }
}
// The paragraph attributes (docs/text.md "Line limits and truncation", "Letter spacing and
// line height"), whole and idempotent: realize and `LabelPatch::Paragraph` both land here.
void day_qt_label_set_paragraph(void *w, int max_lines, int truncation, double letter_em,
                                double line_multiple) {
    DayLabel *l = day_qt_day_label(w);
    if (!l) return;
    l->maxLines = std::max(0, max_lines);
    l->trunc = truncation;
    l->letterEm = std::isfinite(letter_em) ? letter_em : 0.0;
    l->lineMul = std::isfinite(line_multiple) && line_multiple > 0 ? line_multiple : 0.0;
    l->applyFontExtras();
    l->refresh(true);
}
// Report the reader's selection (`Event::TextSelected`) as byte offsets into the text Day
// displays.
void day_qt_label_on_selection(void *w, uint64_t id, void (*cb)(uint64_t, int, int)) {
    if (DayLabel *l = day_qt_day_label(w)) {
        l->selId = id;
        l->selCb = cb;
    }
}
// `small_caps` and `oldstyle` are the OpenType `smcp` and `onum` features, asked of the face
// rather than synthesized (never QFont::SmallCaps, which scales capitals). Qt before 6.7 has no
// feature API; there the face draws its ordinary glyphs.
void day_qt_label_set_font(void *w, double pt, int weight, int italic, int tabular,
                           int small_caps, int oldstyle) {
    QLabel *l = static_cast<QLabel *>(w);
    QFont f = l->font();
    f.setPointSizeF(pt);
    // `weight` is a QFont::Weight numeric value (Thin=100 … Black=900).
    if (weight > 0)
        f.setWeight(static_cast<QFont::Weight>(weight));
    f.setItalic(italic != 0);
    // Font features, so the face is untouched and only the glyphs it offers change. An absent
    // request leaves the feature at the face's default rather than switching it off.
#if QT_VERSION >= QT_VERSION_CHECK(6, 7, 0)
    auto feature = [&f](QFont::Tag tag, int on) {
        if (on != 0)
            f.setFeature(tag, 1);
        else
            f.unsetFeature(tag);
    };
    feature(QFont::Tag("tnum"), tabular);
    feature(QFont::Tag("smcp"), small_caps);
    feature(QFont::Tag("onum"), oldstyle);
#else
    (void)tabular;
    (void)small_caps;
    (void)oldstyle;
#endif
    l->setFont(f);
    if (DayLabel *d = day_qt_day_label(w)) d->applyFontExtras();
}
// Text color via the label's palette (WindowText is the role QLabel draws with). Palette, not a
// stylesheet: it composes with the style engine and never fights day_qt_widget_set_surface.
// `on == 0` restores the application default palette (theme-adaptive).
void day_qt_label_set_color(void *w, double r, double g, double b, double a, int on) {
    QLabel *l = static_cast<QLabel *>(w);
    if (on) {
        QPalette pal = l->palette();
        pal.setColor(QPalette::WindowText, QColor::fromRgbF(r, g, b, a));
        l->setPalette(pal);
    } else {
        l->setPalette(QPalette());
    }
}
// Point the label at a bundled font family (registered via day_qt_register_font). Called after
// day_qt_label_set_font, so it only swaps the family; Qt falls back to the default family when
// the name doesn't resolve.
/// Switch a label to the system's FIXED-PITCH family, keeping its size and weight — inline code
/// (docs/text-runs.md). `QFontDatabase::systemFont(FixedFont)` is the platform's own choice
/// rather than a guessed family name.
void day_qt_label_set_monospace(void *w) {
    QLabel *l = static_cast<QLabel *>(w);
    QFont mono = QFontDatabase::systemFont(QFontDatabase::FixedFont);
    QFont f = l->font();
    mono.setPointSizeF(f.pointSizeF());
    mono.setWeight(f.weight());
    mono.setItalic(f.italic());
    l->setFont(mono);
    if (DayLabel *d = day_qt_day_label(w)) d->applyFontExtras();
}
void day_qt_label_set_font_family(void *w, const char *family) {
    QLabel *l = static_cast<QLabel *>(w);
    QFont f = l->font();
    f.setFamily(QString::fromUtf8(family));
    l->setFont(f);
    if (DayLabel *d = day_qt_day_label(w)) d->applyFontExtras();
}
// Make a label's text user-selectable by mouse + keyboard (the `.selectable()` modifier,
// docs/text.md). A non-label widget is a no-op rather than a bad cast.
void day_qt_label_set_selectable(void *w, int on) {
    if (DayLabel *l = day_qt_day_label(w)) {
        l->selectable = on != 0;
        l->applyFlags();
        l->refresh(true);
        return;
    }
    QLabel *l = qobject_cast<QLabel *>(static_cast<QWidget *>(w));
    if (!l)
        return;
    l->setTextInteractionFlags(on ? (Qt::TextSelectableByMouse | Qt::TextSelectableByKeyboard)
                                  : Qt::NoTextInteraction);
}
// A widget's own reading direction (`Toolkit::set_layout_direction`, docs/localization.md
// "Direction of a subtree"). Day's containers have no Qt layout, so nothing Day placed moves;
// the widget mirrors its insides (a slider's fill, a label's leading edge and base direction).
void day_qt_widget_set_direction(void *w, int rtl) {
    QWidget *q = static_cast<QWidget *>(w);
    const Qt::LayoutDirection dir = rtl != 0 ? Qt::RightToLeft : Qt::LeftToRight;
    if (DayLabel *l = day_qt_day_label(w)) {
        if (l->dirSet && l->layoutDirection() == dir) return;
        l->dirSet = true;
        l->setLayoutDirection(dir);
        l->refresh(true);
        return;
    }
    if (q->layoutDirection() != dir) q->setLayoutDirection(dir);
}
// The factor the desktop's text size applies to Day's point-sized text: the screen's logical
// DPI against the platform plugin's reference (96 on xcb and Wayland, where GNOME's
// text-scaling-factor and KDE's forced font DPI arrive through Xft.dpi; 72 on Cocoa, which has
// no such setting and always answers 72).
double day_qt_text_scale(void) {
    const QScreen *s = QGuiApplication::primaryScreen();
    if (!s) return 1.0;
    const double reference = QGuiApplication::platformName() == QLatin1String("cocoa") ? 72.0 : 96.0;
    const double v = s->logicalDotsPerInchY() / reference;
    return std::isfinite(v) && v > 0 ? v : 1.0;
}
// Call `cb` when the primary screen's logical DPI (the text scale above) changes.
void day_qt_on_text_scale(void (*cb)(void)) {
    auto hook = [cb](QScreen *s) {
        if (s) QObject::connect(s, &QScreen::logicalDotsPerInchChanged, qApp, [cb](qreal) { cb(); });
    };
    hook(QGuiApplication::primaryScreen());
    QObject::connect(qApp, &QGuiApplication::primaryScreenChanged, qApp, [cb, hook](QScreen *s) {
        hook(s);
        cb();
    });
}
// The pointer's shape over a widget (the `.cursor()` modifier, docs/cursor.md): a
// Qt::CursorShape value, or a negative one to hand the choice back to the widget's parent.
void day_qt_widget_set_cursor(void *w, int shape) {
    QWidget *q = static_cast<QWidget *>(w);
    if (shape < 0)
        q->unsetCursor();
    else
        q->setCursor(static_cast<Qt::CursorShape>(shape));
}
// Register an application font file with the QFontDatabase (§18.4). Returns the font id
// (>= 0) or -1 on failure. Requires a constructed QApplication.
int day_qt_register_font(const char *path) {
    return QFontDatabase::addApplicationFont(QString::fromUtf8(path));
}
// Measuring (Day's `measure` for a label). A hidden QLabel set up like the label holds the
// content in question, so the answer comes from QLabel's own text engine (shaping, the
// rich-text document, the plain-text path) and agrees with what the label paints:
// - the natural width is the FULL text unwrapped (QLabel::sizeHint() with wordWrap on applies a
//   "readable column" heuristic instead, which is not Day's contract);
// - the height at a width is the DISPLAY content for that width (clamped to the line limit)
//   laid out at it.
// Both answers are remembered on the label against what they depend on, because Day's layout
// asks each label several times per pass and a rich-text label lays its whole document out
// again on every ask. The cache is what makes a pane drag re-measure in microseconds.
static std::unique_ptr<QLabel> day_qt_label_probe(const DayLabel *l, const QString &content,
                                                  bool rich, bool wrap) {
    // A fresh probe every time: a reused QLabel answered from layout state an earlier
    // configuration left behind (a natural width 16 px off on Linux, which then wrapped).
    auto probe = std::make_unique<QLabel>();
    probe->setAttribute(Qt::WA_DontShowOnScreen);
    probe->setFont(l->font());
    probe->setLayoutDirection(l->layoutDirection());
    probe->setAlignment(l->alignment());
    probe->setTextInteractionFlags(l->textInteractionFlags());
    probe->setWordWrap(wrap);
    probe->setTextFormat(rich ? Qt::RichText : Qt::PlainText);
    probe->setText(content);
    return probe;
}
int day_qt_label_natural_width(void *w) {
    QLabel *ql = static_cast<QLabel *>(w);
    DayLabel *l = day_qt_day_label(w);
    if (!l) return ql->sizeHint().width();
    const QString key = l->measureKey();
    if (l->property("dayNatKey").toString() == key) return l->property("dayNatW").toInt();
    const int width =
        day_qt_label_probe(l, l->fullContent(), l->usesRich(), false)->sizeHint().width();
    l->setProperty("dayNatKey", key);
    l->setProperty("dayNatW", width);
    return width;
}
int day_qt_label_height_for_width(void *w, int width) {
    QLabel *ql = static_cast<QLabel *>(w);
    DayLabel *l = day_qt_day_label(w);
    if (!l) return ql->heightForWidth(width);
    const QString key = l->measureKey();
    if (l->property("dayHfwW").toInt() == width && l->property("dayHfwKey").toString() == key)
        return l->property("dayHfwH").toInt();
    const DayLabel::Display d = l->displayFor(width);
    const auto probe = day_qt_label_probe(l, d.text, d.rich, l->wraps);
    const int h = l->wraps ? probe->heightForWidth(width) : probe->sizeHint().height();
    l->setProperty("dayHfwKey", key);
    l->setProperty("dayHfwW", width);
    l->setProperty("dayHfwH", h);
    return h;
}
// The label's full text (what Day displays, before any line limit), for `read_native`.
static QString day_qt_label_full_text(const DayLabel *l) {
    if (!l->srcRich) return l->src;
    QTextDocument doc;
    doc.setHtml(l->wrap(l->src));
    return doc.toPlainText();
}
// The first baseline of a label with a fixed line height: Qt's FixedHeight puts it at 4/5 of
// the line box. -1 for any other widget.
static double day_qt_label_fixed_baseline(QWidget *w) {
    const DayLabel *l = dynamic_cast<DayLabel *>(w);
    if (!l || l->lineMul <= 0) return -1.0;
    return 0.8 * l->lineMul * l->emPx();
}

// --- button ---
static QIcon day_qt_toolbar_icon(const char *theme, int standard_pixmap, int px);
void day_qt_button_set_content(void *w, const char *title, const char *icon, int fallback, int icon_only) {
    auto *button = static_cast<QPushButton *>(w);
    const QString file = QString::fromUtf8(icon);
    // A bundled vector loads from its file. Any other name (a theme icon, a raster file)
    // resolves as a toolbar item's icon does.
    auto image = file.endsWith(QLatin1String(".svg"), Qt::CaseInsensitive) && QFileInfo(file).isFile()
        ? day_qt_svg_icon(file, QColor(), button)
        : day_qt_toolbar_icon(icon, fallback, 20);
    button->setIcon(image);
    button->setIconSize(QSize(20, 20));
    button->setText(icon_only && !image.isNull() ? QString() : QString::fromUtf8(title));
    // The title is the accessible name (an icon-only button shows none), unless the app named
    // the button itself (`day_qt_set_accessible_name`); overwriting that replaced app labels on
    // every title change.
    if (!button->property("day_app_named").toBool()) button->setAccessibleName(QString::fromUtf8(title));
    button->setToolTip(icon_only && !image.isNull() ? QString::fromUtf8(title) : QString());
}
void *day_qt_button_new(const char *title, uint64_t id, void (*cb)(uint64_t)) {
    QPushButton *b = new QPushButton(QString::fromUtf8(title));
    QObject::connect(b, &QPushButton::clicked, [b, id, cb]() {
        // A menu button's click opens its menu (`day_qt_button_menu_fn`), not a press.
        if (b->property("dayMenuButton").toBool()) return;
        cb(id);
        // A checkable button toggled itself on the click; Day owns the selected state
        // (`day_qt_button_set_selected`), so put back what it last asked for.
        if (b->isCheckable()) b->setChecked(b->property("daySelected").toBool());
    });
    return b;
}
/// `ButtonProps::selected`: a checked QPushButton, which every style draws sunken or filled and
/// every bridge reports as checked. The property is the state Day holds (restored after a
/// click, read back as `checked`); the button turns checkable only once it is first selected,
/// so an ordinary button keeps its momentary behavior.
void day_qt_button_set_selected(void *w, int on) {
    auto *b = static_cast<QPushButton *>(w);
    b->setProperty("daySelected", on != 0);
    if (on || b->isCheckable()) {
        b->setCheckable(true);
        b->setChecked(on != 0);
    }
}
void day_qt_button_set_title(void *w, const char *title) {
    static_cast<QPushButton *>(w)->setText(QString::fromUtf8(title));
}

/// Style a button without replacing it: `kind` 0 automatic, 1 bordered, 2 prominent, 3 tinted, 4 plain.
///
/// A tint is a stylesheet on the QPushButton itself, so it stays a real button — focus, keyboard
/// activation (Space/Enter) and the accessibility role are the widget's, not ours. The stylesheet
/// spells out :hover, :pressed and :disabled, because setting a background-color makes Qt stop
/// drawing the native bevel that would otherwise provide them.
void day_qt_button_set_style(void *w, int kind, unsigned argb, unsigned fg_argb) {
    QPushButton *b = static_cast<QPushButton *>(w);
    b->setProperty("dayButtonInk", kind == 3 ? QColor::fromRgba(fg_argb) : QColor());
    b->setFlat(kind == 4); // Plain buttons leave custom content visible.
    if (kind != 3) {
        b->setStyleSheet(QString());
        // Prominent: Qt Widgets has no accent button, so this asks the style for the DEFAULT
        // button treatment and otherwise leaves the stock look (graceful degradation).
        b->setDefault(kind == 2);
        return;
    }
    auto hex = [](unsigned c) {
        return QString("#%1").arg(c & 0xFFFFFF, 6, 16, QChar('0'));
    };
    const QColor fill(QColor::fromRgb(argb));
    const QString base = hex(argb), text = hex(fg_argb);
    b->setStyleSheet(QString("QPushButton { background-color: %1; color: %2; border: none;"
                             " border-radius: 6px; padding: 6px 14px; }"
                             "QPushButton:hover:!pressed { background-color: %3; }"
                             "QPushButton:pressed { background-color: %4; }"
                             "QPushButton:disabled { background-color: %5; color: %6; }")
                         .arg(base, text,
                              hex(fill.lighter(112).rgb()), hex(fill.darker(115).rgb()),
                              hex(fill.lighter(140).rgb()), hex(QColor(150, 150, 150).rgb())));
}

// A disclosure header keeps Qt's button input, focus and text metrics. Only the
// arrow shows the persistent state. Qt styles can keep a tool button's icon at the
// physical left, so mirror the arrow and text rectangles with QStyle::visualRect.
class DayDisclosureButton : public QToolButton {
public:
    void refreshArrow() {
        setArrowType(isChecked() ? Qt::DownArrow : isRightToLeft() ? Qt::LeftArrow : Qt::RightArrow);
    }
protected:
    void changeEvent(QEvent *event) override {
        QToolButton::changeEvent(event);
        if (event->type() == QEvent::LayoutDirectionChange) refreshArrow();
    }
    void paintEvent(QPaintEvent *) override {
        QStyleOptionToolButton opt;
        initStyleOption(&opt);
        opt.state &= ~QStyle::State_On;
        QStylePainter painter(this);
        const int inset = style()->pixelMetric(QStyle::PM_ButtonMargin, &opt, this) / 2;
        const QRect content = opt.rect.adjusted(inset, 0, -inset, 0);
        const int side = qMin(opt.iconSize.width(), content.width());
        const QRect leading(content.x(), content.center().y() - side / 2, side, side);
        const QRect caption = content.adjusted(side + inset, 0, 0, 0);
        QStyleOption arrow(opt);
        arrow.rect = QStyle::visualRect(opt.direction, content, leading);
        const auto glyph = isChecked() ? QStyle::PE_IndicatorArrowDown :
            isRightToLeft() ? QStyle::PE_IndicatorArrowLeft : QStyle::PE_IndicatorArrowRight;
        painter.drawPrimitive(glyph, arrow);
        const auto align = QStyle::visualAlignment(opt.direction, Qt::AlignLeft | Qt::AlignVCenter);
        style()->drawItemText(&painter, QStyle::visualRect(opt.direction, content, caption),
                              align | Qt::TextShowMnemonic, opt.palette, isEnabled(), text(), QPalette::ButtonText);
        if (hasFocus()) {
            QStyleOptionFocusRect focus;
            focus.initFrom(this);
            painter.drawPrimitive(QStyle::PE_FrameFocusRect, focus);
        }
    }
};
void day_qt_disclosure_expanded(void *h, int expanded) {
    auto *button = static_cast<DayDisclosureButton *>(h);
    button->setChecked(expanded != 0);
    button->refreshArrow();
}
void day_qt_disclosure_title(void *h, const char *title) {
    auto *button = static_cast<QToolButton *>(h);
    button->setText(QString::fromUtf8(title));
}
void *day_qt_disclosure_new(const char *title, int expanded, int rtl, uint64_t id,
                            void (*changed)(uint64_t, int)) {
    auto *button = new DayDisclosureButton();
    button->setLayoutDirection(rtl ? Qt::RightToLeft : Qt::LeftToRight);
    button->setCheckable(true);
    button->setAutoRaise(true);
    button->setFocusPolicy(Qt::StrongFocus);
    button->setToolButtonStyle(Qt::ToolButtonTextBesideIcon);
    day_qt_disclosure_title(button, title);
    day_qt_disclosure_expanded(button, expanded);
    QObject::connect(button, &QToolButton::clicked, [button, id, changed](bool on) {
        button->refreshArrow();
        changed(id, on);
    });
    return button;
}

// --- toggle (checkbox: Qt Widgets has no native switch) ---
void *day_qt_checkbox_new(int on, uint64_t id, void (*cb)(uint64_t, int)) {
    QCheckBox *c = new QCheckBox();
    c->setChecked(on != 0);
    QObject::connect(c, &QCheckBox::toggled, [id, cb](bool v) { cb(id, v ? 1 : 0); });
    return c;
}
void day_qt_checkbox_set(void *w, int on) {
    QCheckBox *c = static_cast<QCheckBox *>(w);
    if (c->isChecked() != (on != 0)) c->setChecked(on != 0);
}

// --- slider (int 0..=1000; day-toolkit-qt maps to f64 range) ---
// `cb(id, value, committed)`: `committed != 0` marks the value the user settled on, as against
// the stream a drag produces (day-spec `Event::ValueCommitted`). Qt tells the two apart exactly:
// while the thumb is held, `isSliderDown()` is true and only `sliderReleased` ends it; a keyboard
// step, a wheel notch, or a click on the groove moves the value with the thumb not down, and is
// therefore already settled when `valueChanged` fires.
namespace {
// `valueChanged` fires for PROGRAMMATIC setValue too, and with `isSliderDown()` false it
// would be reported as a COMMITTED user change — so a day-driven write (a binding following
// a selection switch) must be suppressed, or it echoes back as a phantom undo unit. A user's
// keyboard arrow / track click still reports committed, as the Event contract wants.
class DaySlider : public QSlider {
public:
    using QSlider::QSlider;
    bool suppress = false;
};
} // namespace

void *day_qt_slider_new(int value, uint64_t id, void (*cb)(uint64_t, int, int)) {
    DaySlider *s = new DaySlider(Qt::Horizontal);
    s->setMinimum(0);
    s->setMaximum(1000);
    s->setValue(value);
    QObject::connect(s, &QSlider::valueChanged, [s, id, cb](int v) {
        if (s->suppress)
            return;
        cb(id, v, s->isSliderDown() ? 0 : 1);
    });
    QObject::connect(s, &QSlider::sliderReleased, [s, id, cb]() { cb(id, s->value(), 1); });
    return s;
}
void day_qt_slider_set(void *w, int value) {
    DaySlider *s = static_cast<DaySlider *>(w);
    if (s->value() != value) {
        s->suppress = true;
        s->setValue(value);
        s->suppress = false;
    }
}

// --- line edit ---
void *day_qt_lineedit_new(const char *text, const char *ph, uint64_t id,
                          void (*cb)(uint64_t, const char *)) {
    QLineEdit *e = new QLineEdit(QString::fromUtf8(text));
    if (g_rtl) e->setLayoutDirection(Qt::RightToLeft);
    e->setPlaceholderText(QString::fromUtf8(ph));
    QObject::connect(e, &QLineEdit::textChanged, [id, cb](const QString &s) {
        QByteArray ba = s.toUtf8();
        cb(id, ba.constData());
    });
    return e;
}
void day_qt_lineedit_set_plain(void *w) {
    static_cast<QLineEdit *>(w)->setFrame(false);
}
void day_qt_lineedit_set_text(void *w, const char *text) {
    QLineEdit *e = static_cast<QLineEdit *>(w);
    QString s = QString::fromUtf8(text);
    if (e->text() == s) return;
    // Day's own write, not typing: `textChanged` fires for programmatic text too, and reporting
    // it would hand the app its own write back as an edit (§4.4).
    QSignalBlocker block(e);
    e->setText(s);
}
// Where a field's text sits (`TextField::align`): 0 leading, 1 center, 2 trailing. Qt mirrors
// left and right in a right-to-left field, so leading is its left and trailing its right.
void day_qt_lineedit_set_align(void *w, int align) {
    QLineEdit *e = qobject_cast<QLineEdit *>(static_cast<QWidget *>(w));
    if (!e)
        return;
    const Qt::Alignment h = align == 1 ? Qt::AlignHCenter : align == 2 ? Qt::AlignRight : Qt::AlignLeft;
    e->setAlignment(h | Qt::AlignVCenter);
}
void day_qt_lineedit_set_placeholder(void *w, const char *text) {
    static_cast<QLineEdit *>(w)->setPlaceholderText(QString::fromUtf8(text));
}
// How the field takes its text (`Toolkit::set_input_traits`, docs/textfield.md): all of it is
// properties of the one QLineEdit, so text, focus, caret and signal wiring stay. `purpose` is
// day-toolkit-qt's `qt_input_purpose` code: 0 text, 1 name, 2 email, 3 url, 4 phone, 5 number,
// 6 decimal, 7 username, 8 password, 9 new password, 10 one-time code. qobject_cast guards a
// widget that is not a line edit: a no-op rather than a bad cast.
void day_qt_lineedit_set_traits(void *w, int secure, int read_only, int purpose) {
    QLineEdit *e = qobject_cast<QLineEdit *>(static_cast<QWidget *>(w));
    if (!e)
        return;
    // Echo first: the characters are hidden before anything else about the field moves.
    const QLineEdit::EchoMode echo = secure ? QLineEdit::Password : QLineEdit::Normal;
    if (e->echoMode() != echo)
        e->setEchoMode(echo);
    // Read-only keeps the ordinary look and the selection; disabled is a different state.
    if (e->isReadOnly() != (read_only != 0))
        e->setReadOnly(read_only != 0);
    // What a field of exact characters asks of an input method: leave them as typed.
    const Qt::InputMethodHints exact = Qt::ImhNoAutoUppercase | Qt::ImhNoPredictiveText;
    Qt::InputMethodHints hints = Qt::ImhNone;
    switch (purpose) {
    case 1: hints = Qt::ImhNoPredictiveText; break;
    case 2: hints = exact | Qt::ImhEmailCharactersOnly; break;
    case 3: hints = exact | Qt::ImhUrlCharactersOnly; break;
    case 4: hints = Qt::ImhDialableCharactersOnly; break;
    case 5: hints = Qt::ImhDigitsOnly; break;
    case 6: hints = Qt::ImhFormattedNumbersOnly; break;
    case 7: hints = exact; break;
    case 8:
    case 9: hints = exact | Qt::ImhSensitiveData; break;
    case 10: hints = exact; break;
    default: break;
    }
    // setEchoMode writes these four itself and clears them again on the way back to Normal,
    // taking a purpose's own copies with them. Setting the whole word after it, on every call,
    // keeps both directions right.
    if (secure)
        hints |= exact | Qt::ImhHiddenText | Qt::ImhSensitiveData;
    if (e->inputMethodHints() != hints)
        e->setInputMethodHints(hints);
}

// --- divider ---
void *day_qt_separator_new(int vertical) {
    QFrame *f = new QFrame();
    f->setFrameShape(vertical ? QFrame::VLine : QFrame::HLine);
    f->setFrameShadow(QFrame::Sunken);
    return f;
}

// --- progress (QProgressBar: determinate 0..1000, or busy/indeterminate range 0..0) ---
// Qt has no native spinner widget; the idiomatic indeterminate indicator is a busy
// progress bar (min==max==0), so both variants use QProgressBar (docs/progress.md).
void *day_qt_progress_new(int determinate, int value) {
    QProgressBar *b = new QProgressBar();
    b->setTextVisible(false);
    if (determinate) {
        b->setRange(0, 1000);
        b->setValue(value);
    } else {
        b->setRange(0, 0); // busy animation
    }
    return b;
}
void day_qt_progress_set(void *w, int value) {
    QProgressBar *b = static_cast<QProgressBar *>(w);
    if (b->value() != value) b->setValue(value);
}

// ---- scroll math and the scroll glide (docs/list.md "Programmatic scrolling", docs/scroll.md) --
// Pure functions first (the C++ tests call them directly), then the animation both the list and
// the scroll piece use.
extern "C" {

// Whether `count` sequential row deltas (`kind, a, b` triples: 0 = insert at `a`, 1 = remove
// `a`, 2 = move `a` to `b`) fit a model of `n` rows, every index valid against the rows the
// earlier deltas left, and leave exactly `final_len` rows. A splice that does not fit was built
// against other rows than the view holds; telling the view about it anyway is the count
// mismatch that crashes a table view, so the host reloads instead.
int day_qt_splice_fits(int n, const int *triples, int count, int final_len) {
    if (n < 0 || count < 0 || (count > 0 && !triples)) return 0;
    for (int i = 0; i < count; ++i) {
        const int kind = triples[3 * i], a = triples[3 * i + 1], b = triples[3 * i + 2];
        switch (kind) {
        case 0:
            if (a < 0 || a > n || n == INT_MAX) return 0;
            ++n;
            break;
        case 1:
            if (a < 0 || a >= n) return 0;
            --n;
            break;
        case 2:
            if (a < 0 || a >= n || b < 0 || b >= n) return 0;
            break;
        default: return 0;
        }
    }
    return n == final_len ? 1 : 0;
}

// The scroll value that shows a row `height` tall whose top is at `top` (content pixels) where
// `align` says (`RowAlign`: 0 = Nearest, 1 = Start, 2 = Center, 3 = End), in a viewport `view`
// tall now at `value`, clamped to 0..`max`. `inset` is how much of the viewport's top a pinned
// section header covers: Start lands under it, Nearest counts it as out of view, Center centers
// in what is left. Nearest moves the least that shows the whole row, nothing if it already
// shows, and the row's top when it is taller than the viewport.
int day_qt_aligned_offset(int top, int height, int view, int value, int max, int align, int inset) {
    inset = std::clamp(inset, 0, std::max(0, view));
    int to = value;
    switch (align) {
    case 1: to = top - inset; break;
    case 2: to = top + static_cast<int>(std::floor((height - view - inset) / 2.0)); break;
    case 3: to = top + height - view; break;
    default:
        if (top >= value + inset && top + height <= value + view) to = value;
        else if (top < value + inset || height > view - inset) to = top - inset;
        else to = top + height - view;
        break;
    }
    return std::clamp(to, 0, std::max(0, max));
}

// Where a snapping scroll comes to rest (docs/scroll.md `ScrollSnap`): `kind` 1 = pages of
// `interval` (the viewport's extent), 2 = multiples of `interval`. The resting points are the
// multiples and the end of the range (`max`), so the last stretch of content is reachable; the
// nearer of the two around `value` wins. A page snap moves at most one page from the resting
// point the gesture started at (`start`).
int day_qt_snap_target(int value, int start, int max, int kind, double interval) {
    max = std::max(0, max);
    value = std::clamp(value, 0, max);
    if (kind == 0 || !(interval >= 1.0)) return value;
    const double lo = std::floor(value / interval) * interval;
    const double hi = std::min(lo + interval, static_cast<double>(max));
    double stop = (value - lo) <= (hi - value) ? lo : hi;
    if (kind == 1) {
        const double s = std::clamp(start, 0, max);
        double home = std::round(s / interval) * interval;
        home = std::min(home, static_cast<double>(max));
        stop = std::clamp(stop, home - interval, std::min(home + interval, static_cast<double>(max)));
    }
    return std::clamp(static_cast<int>(std::lround(stop)), 0, max);
}

} // extern "C"

// A programmatic smooth scroll of one scroll bar (docs/scroll.md "Animated scroll_to"): the
// `value` property animated over 250 ms with an ease-out cubic, the curve the platforms' own
// smooth scrolls follow. Qt's scroll bars have none of their own. The owner stops it when a
// newer scroll arrives or the user scrolls, and `finished` runs only for a glide that ran out.
class DayScrollGlide {
public:
    QPointer<QPropertyAnimation> anim;
    bool running() const { return anim && anim->state() == QAbstractAnimation::Running; }
    void stop() {
        if (!anim) return;
        QPropertyAnimation *a = anim;
        anim = nullptr;
        a->stop();
        a->deleteLater();
    }
    void start(QScrollBar *bar, int to, std::function<void()> finished) {
        stop();
        auto *a = new QPropertyAnimation(bar, "value", bar);
        a->setDuration(250);
        a->setEasingCurve(QEasingCurve::OutCubic);
        a->setStartValue(bar->value());
        a->setEndValue(to);
        anim = a;
        QObject::connect(a, &QAbstractAnimation::finished, bar, [this, a, bar, to, finished] {
            if (anim != a) return; // stopped or replaced: not ours to finish
            anim = nullptr;
            a->deleteLater();
            bar->setValue(to); // exactly the instant path's value
            if (finished) finished();
        });
        a->start();
    }
};

// --- scroll ---
// Day's scroll piece (docs/scroll.md): a QScrollArea that also carries what Qt's lacks, the
// animated `scroll_to` (a `DayScrollGlide` per axis), the offset report (`track_offset`) and
// the emulated snap. Found as a QScrollArea everywhere else (`qobject_cast` sees the base).
typedef void (*DayScrollOffsetCb)(uint64_t node, double x, double y);

class DayScrollArea : public QScrollArea {
public:
    bool horizontalAxis = false;
    DayScrollGlide glideX, glideY;
    // `track_offset`: the node the offset reports go to, and the frame timer that coalesces
    // them (at most one per frame, the last one carrying where the content came to rest).
    uint64_t offsetNode = 0;
    DayScrollOffsetCb onOffset = nullptr;
    QTimer *offsetTimer = nullptr;
    // The emulated snap (`ScrollSnap`): 1 = pages, 2 = every `snapInterval` points; the offset a
    // user gesture started at, and the quiet timer that ends the gesture.
    int snapKind = 0;
    double snapInterval = 0.0;
    bool inGesture = false;
    int gestureStart = 0;
    QTimer *snapTimer = nullptr;

    explicit DayScrollArea(bool horizontal) : horizontalAxis(horizontal) {
        // Every scroll the user drives through a bar (a wheel step, an arrow key, a thumb drag,
        // a page click) is an action; a programmatic value change is not.
        for (QScrollBar *bar : {verticalScrollBar(), horizontalScrollBar()})
            QObject::connect(bar, &QAbstractSlider::actionTriggered, this, [this](int) { userScrolled(); });
    }
    QScrollBar *axisBar() const { return horizontalAxis ? horizontalScrollBar() : verticalScrollBar(); }
    void stopGlides() {
        glideX.stop();
        glideY.stop();
    }
    // The user took over: a programmatic glide stops where it is, and a snap gesture starts
    // (or goes on) from where the content was before this step.
    void userScrolled() {
        stopGlides();
        if (snapKind == 0 || !snapTimer) return;
        if (!inGesture) {
            inGesture = true;
            gestureStart = axisBar()->value();
        }
        snapTimer->start();
    }
    // The gesture went quiet: glide to the resting point (docs/scroll.md "Snap"), unless the
    // thumb is still held.
    void settleSnap() {
        QScrollBar *bar = axisBar();
        if (bar->isSliderDown()) {
            snapTimer->start();
            return;
        }
        inGesture = false;
        const double interval =
            snapKind == 1 ? (horizontalAxis ? viewport()->width() : viewport()->height()) : snapInterval;
        const int to = day_qt_snap_target(bar->value(), gestureStart, bar->maximum(), snapKind, interval);
        if (to == bar->value()) return;
        (horizontalAxis ? glideX : glideY).start(bar, to, nullptr);
    }
    void reportOffset() {
        if (onOffset) onOffset(offsetNode, horizontalScrollBar()->value(), verticalScrollBar()->value());
    }
    // Move to `x, y` (bar values), gliding when `animated` and there is somewhere to go. A newer
    // move stops the running glides first, so the latest request always wins.
    void moveTo(int x, int y, bool animated) {
        stopGlides();
        QScrollBar *h = horizontalScrollBar();
        QScrollBar *v = verticalScrollBar();
        x = std::clamp(x, h->minimum(), h->maximum());
        y = std::clamp(y, v->minimum(), v->maximum());
        if (animated && x != h->value()) glideX.start(h, x, nullptr);
        else h->setValue(x);
        if (animated && y != v->value()) glideY.start(v, y, nullptr);
        else v->setValue(y);
    }

protected:
    // A wheel step stops a programmatic glide before the step itself moves the bar (whether
    // or not Qt counts the step as a bar action).
    void wheelEvent(QWheelEvent *e) override {
        userScrolled();
        QScrollArea::wheelEvent(e);
    }
};

void *day_qt_scroll_new(int horizontal) {
    DayScrollArea *sa = new DayScrollArea(horizontal != 0);
    sa->setWidgetResizable(false);
    sa->setFrameShape(QFrame::NoFrame);
    if (horizontal)
        sa->setVerticalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
    else
        sa->setHorizontalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
    // Transparent like AppKit's `setDrawsBackground(false)` scroll (and GTK's day-scroll CSS):
    // content layered behind the scroll (e.g. a gradient backdrop in a zstack) must show
    // through. Through the widget flags, never a stylesheet: a stylesheet on the scroll area
    // reaches its scroll bars, and a scroll bar under one is drawn by QStyleSheetStyle itself
    // (arrow buttons, an opaque track) and answers `SH_ScrollBar_Transient` with 0 — which is
    // how the macOS overlay bar became a Windows-looking one that also ate viewport width.
    // The flag that matters is the CONTENT widget's, and it goes after `setWidget`, which
    // turns autoFillBackground back on (that erase, with the Window brush, is what the old
    // stylesheet's `QScrollArea > QWidget > QWidget` rule was undoing).
    sa->viewport()->setAutoFillBackground(false);
    QWidget *content = new QWidget();
    sa->setWidget(content);
    content->setAutoFillBackground(false);
    return sa;
}
// The scroll piece's preferences (docs/scroll.md "Preferences"), read at realize. `hidden`:
// no scroll bars on either axis; the content still scrolls by wheel, keys and touch, since a
// QAbstractScrollArea drives its hidden bars all the same. `snap`: 0 = none, 1 = pages, 2 =
// every `interval` points along the scroll axis, emulated: Qt's scroll areas have no resting
// points without a QScroller, so 150 ms after the user's last scroll step (with the thumb let
// go) the content glides to the nearest one. Programmatic scrolls do not snap.
void day_qt_scroll_configure(void *w, int hidden, int snap, double interval) {
    auto *sa = dynamic_cast<DayScrollArea *>(static_cast<QWidget *>(w));
    if (!sa) return;
    if (hidden) {
        sa->setVerticalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
        sa->setHorizontalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
    }
    sa->snapKind = (snap == 1 || (snap == 2 && interval >= 1.0)) ? snap : 0;
    sa->snapInterval = interval;
    if (sa->snapKind != 0 && !sa->snapTimer) {
        sa->snapTimer = new QTimer(sa);
        sa->snapTimer->setSingleShot(true);
        sa->snapTimer->setInterval(150);
        QObject::connect(sa->snapTimer, &QTimer::timeout, sa, [sa] { sa->settleSnap(); });
    }
}
// `track_offset` (docs/scroll.md "Offset and phase"): report the content offset to `node`
// whenever it moves, whatever moved it (the user, a glide, a jump, a relayout that clamps),
// at most once per frame (16 ms) and always once more with the value it rests at. Not
// installed at all for a scroll that does not track.
void day_qt_scroll_track_offset(void *w, uint64_t node, DayScrollOffsetCb cb) {
    auto *sa = dynamic_cast<DayScrollArea *>(static_cast<QWidget *>(w));
    if (!sa || sa->offsetTimer) return;
    sa->offsetNode = node;
    sa->onOffset = cb;
    sa->offsetTimer = new QTimer(sa);
    sa->offsetTimer->setSingleShot(true);
    sa->offsetTimer->setInterval(16);
    QObject::connect(sa->offsetTimer, &QTimer::timeout, sa, [sa] { sa->reportOffset(); });
    for (QScrollBar *bar : {sa->verticalScrollBar(), sa->horizontalScrollBar()})
        QObject::connect(bar, &QAbstractSlider::valueChanged, sa, [sa](int) {
            if (!sa->offsetTimer->isActive()) sa->offsetTimer->start();
        });
}
// The content offset of any Qt scroll area (the scroll piece, a list): the bars' values, which
// grow toward the trailing edge in either direction (Qt mirrors the horizontal bar in RTL).
void day_qt_scroll_offset(void *w, double *x, double *y) {
    *x = 0.0;
    *y = 0.0;
    auto *sa = qobject_cast<QAbstractScrollArea *>(static_cast<QWidget *>(w));
    if (!sa) return;
    *x = sa->horizontalScrollBar()->value();
    *y = sa->verticalScrollBar()->value();
}
void *day_qt_scroll_content(void *w) {
    QScrollArea *sa = qobject_cast<QScrollArea *>(static_cast<QWidget *>(w));
    return sa ? sa->widget() : nullptr;
}
// The room a shown scroll bar takes from the viewport (docs/scroll.md): the style's bar extent,
// or 0 under a style whose bars are transient overlays (macOS), which take none. Asked before
// the bar shows, so it answers for the bar the overflowing content is about to bring up.
int day_qt_scroll_bar_inset(void *w, int vertical) {
    QScrollArea *sa = qobject_cast<QScrollArea *>(static_cast<QWidget *>(w));
    if (!sa) return 0;
    const Qt::ScrollBarPolicy policy =
        vertical ? sa->verticalScrollBarPolicy() : sa->horizontalScrollBarPolicy();
    if (policy == Qt::ScrollBarAlwaysOff) return 0;
    QScrollBar *bar = vertical ? sa->verticalScrollBar() : sa->horizontalScrollBar();
    QStyle *style = bar ? bar->style() : sa->style();
    if (style->styleHint(QStyle::SH_ScrollBar_Transient, nullptr, bar)) return 0;
    return style->pixelMetric(QStyle::PM_ScrollBarExtent, nullptr, bar);
}
void day_qt_scroll_set_content_size(void *w, int cw, int ch) {
    QScrollArea *sa = qobject_cast<QScrollArea *>(static_cast<QWidget *>(w));
    if (sa && sa->widget()) sa->widget()->resize(cw, ch);
}
// Minimal scroll so [x,y,w,h] (content px) is visible — scrollRectToVisible semantics on both
// axes, clamped to the bars' ranges. `animated` glides there (250 ms, ease-out cubic; a newer
// scroll or a wheel step stops it) and lands on exactly the value the jump would set.
void day_qt_scroll_to_rect(void *w, int x, int y, int rw, int rh, int animated) {
    QScrollArea *sa = qobject_cast<QScrollArea *>(static_cast<QWidget *>(w));
    if (!sa) return;
    auto reveal = [](int v, int lo, int extent, int page) {
        if (lo + extent > v + page) v = lo + extent - page;
        if (lo < v) v = lo;
        return v;
    };
    const int vy = reveal(sa->verticalScrollBar()->value(), y, rh, sa->viewport()->height());
    const int vx = reveal(sa->horizontalScrollBar()->value(), x, rw, sa->viewport()->width());
    if (auto *day = dynamic_cast<DayScrollArea *>(sa)) {
        day->moveTo(vx, vy, animated != 0);
        return;
    }
    sa->verticalScrollBar()->setValue(vy);
    sa->horizontalScrollBar()->setValue(vx);
}
// --- tree / geometry ---
// Emulated fullscreen cover (docs/cover.md): bring the re-homed cover to the front, and give it
// an OPAQUE default surface (the palette Window color) so it occludes the page under it.
void day_qt_cover_top(void *w, int opaque) {
    QWidget *c = static_cast<QWidget *>(w);
    c->setAutoFillBackground(opaque != 0);
    c->raise();
}

// Escape closes a sheet cover (docs/cover.md "Modal sheet"). A window shortcut on the cover:
// Qt keeps it live only while the cover shows, ahead of the focused widget's own keys. Stacked
// sheets make it ambiguous; the callback picks the topmost either way.
void day_qt_cover_escape(void *w, uint64_t node, void (*cb)(uint64_t)) {
    QShortcut *s = new QShortcut(QKeySequence(Qt::Key_Escape), static_cast<QWidget *>(w));
    s->setContext(Qt::WindowShortcut);
    QObject::connect(s, &QShortcut::activated, [node, cb]() { cb(node); });
    QObject::connect(s, &QShortcut::activatedAmbiguously, [node, cb]() { cb(node); });
}

void day_qt_add_child(void *parent, void *child) {
    // Day's tree mounts under the window's CONTENT area (below any in-window menu bar).
    if (auto *dw = dynamic_cast<DayWindow *>(static_cast<QWidget *>(parent)))
        parent = dw->content;
    QWidget *c = static_cast<QWidget *>(child);
    c->setParent(static_cast<QWidget *>(parent));
    c->show();
}
// Day visits the desired order from back to front. Earlier positions
// are already correct. Move the widget under the current occupant.
void day_qt_stack_child(void *content, void *child, size_t to) {
    auto *host = static_cast<QWidget *>(content);
    auto *widget = static_cast<QWidget *>(child);
    if (widget->parentWidget() != host) return;
    size_t index = 0;
    for (auto *object : host->children()) {
        auto *sibling = qobject_cast<QWidget *>(object);
        if (sibling && index++ == to) {
            if (sibling != widget) widget->stackUnder(sibling);
            return;
        }
    }
}
void day_qt_remove_child(void *child) {
    QWidget *c = static_cast<QWidget *>(child);
    c->setParent(nullptr);
    c->hide();
}
void day_qt_delete(void *w) { static_cast<QWidget *>(w)->deleteLater(); }
void day_qt_set_geometry(void *w, int x, int y, int width, int height) {
    static_cast<QWidget *>(w)->setGeometry(x, y, width, height);
}
void day_qt_size_hint(void *w, double *out_w, double *out_h) {
    QSize s = static_cast<QWidget *>(w)->sizeHint();
    *out_w = s.width();
    *out_h = s.height();
}
// First text baseline from the widget's top, in device-independent px, for a widget laid out
// `h` tall (docs/baseline.md). Qt has no baseline-alignment protocol — QFormLayout aligns
// boxes, not text — so this derives it the way Qt's own painters do: center one line of the
// widget's font in the box, and the baseline sits an ascent below the line's top. Widgets with
// no text return -1, which day reads as "no baseline, keep centering".
double day_qt_baseline(void *w, double h) {
    QWidget *widget = static_cast<QWidget *>(w);
    // A widget with no text has nothing to sit on a line. Qt has no "has text" predicate, so
    // ask the layout-relevant classes directly and let everything else opt out.
    const bool texty = qobject_cast<QLabel *>(widget) || qobject_cast<QLineEdit *>(widget) ||
                       qobject_cast<QAbstractButton *>(widget) ||
                       qobject_cast<QComboBox *>(widget) || qobject_cast<QTextEdit *>(widget) ||
                       qobject_cast<QDateTimeEdit *>(widget) ||
                       qobject_cast<QAbstractSpinBox *>(widget);
    if (!texty) return -1.0;
    if (const double fixed = day_qt_label_fixed_baseline(widget); fixed >= 0) return fixed;
    QFontMetricsF fm(widget->font());
    const double line = fm.height();
    const double top = h > line ? (h - line) / 2.0 : 0.0;
    return top + fm.ascent();
}

void day_qt_set_enabled(void *w, int enabled) {
    static_cast<QWidget *>(w)->setEnabled(enabled != 0);
}
void day_qt_set_object_name(void *w, const char *name) {
    static_cast<QWidget *>(w)->setObjectName(QString::fromUtf8(name));
}
// The Day widget stays owned by the tree. Detach it before the popup is released.
class DayPopoverWindow final : public QFrame {
public:
    uint64_t id;
    void (*dismissed)(uint64_t);
    DayPopoverWindow(QWidget *anchor, uint64_t node, void (*callback)(uint64_t))
        : QFrame(anchor, Qt::Popup), id(node), dismissed(callback) {
        setFrameStyle(QFrame::StyledPanel);
    }
protected:
    void hideEvent(QHideEvent *event) override {
        QFrame::hideEvent(event);
        if (dismissed) dismissed(id);
    }
    void keyPressEvent(QKeyEvent *event) override {
        if (event->key() == Qt::Key_Escape) close();
        else QFrame::keyPressEvent(event);
    }
};

void day_qt_resize_popover(void *content, double width, double height) {
    auto *child = static_cast<QWidget *>(content);
    auto *popup = dynamic_cast<DayPopoverWindow *>(child->parentWidget());
    if (!popup) return;
    auto *source = popup->parentWidget();
    child->setGeometry(1, 1, qCeil(width), qCeil(height));
    popup->resize(child->size() + QSize(2, 2));
    const QRect area = source->screen()->availableGeometry();
    QPoint at = source->mapToGlobal(QPoint(0, source->height()));
    if (at.y() + popup->height() > area.bottom())
        at.setY(source->mapToGlobal(QPoint(0, 0)).y() - popup->height());
    popup->move(qBound(area.left(), at.x(), qMax(area.left(), area.right()-popup->width()+1)),
                qBound(area.top(), at.y(), qMax(area.top(), area.bottom()-popup->height()+1)));
}

int day_qt_popover(void *anchor, void *content, double width, double height, uint64_t id,
                    void (*dismissed)(uint64_t)) {
    auto *source = static_cast<QWidget *>(anchor);
    auto *child = static_cast<QWidget *>(content);
    auto *popup = new DayPopoverWindow(source, id, dismissed);
    child->setParent(popup);
    day_qt_resize_popover(child, width, height);
    popup->show();
    child->show();
    return 1;
}

void day_qt_close_popover(void *content) {
    auto *child = static_cast<QWidget *>(content);
    auto *popup = dynamic_cast<DayPopoverWindow *>(child->parentWidget());
    if (!popup) return;
    popup->dismissed = nullptr;
    child->hide();
    child->setParent(nullptr);
    popup->hide();
    popup->deleteLater();
}

class DayToastLabel final : public QLabel {
public:
    using QLabel::QLabel;
    void position() {
        auto *window = parentWidget();
        setMaximumWidth(qMax(1, window->width()-24));
        adjustSize();
        move((window->width()-width())/2, qMax(0, window->height()-height()-16));
    }
protected:
    bool eventFilter(QObject *object, QEvent *event) override {
        if (object == parentWidget() && event->type() == QEvent::Resize) position();
        return QLabel::eventFilter(object, event);
    }
};

void day_qt_toast(void *host, const char *text) {
    auto *window = static_cast<QWidget *>(host)->window();
    const QString name = QStringLiteral("day.feedback.toast");
    if (auto *old = window->findChild<QLabel *>(name, Qt::FindDirectChildrenOnly)) {
        old->hide();
        old->setObjectName(QString());
        old->deleteLater();
    }
    auto *label = new DayToastLabel(QString::fromUtf8(text), window);
    label->setObjectName(name);
    label->setTextFormat(Qt::PlainText);
    label->setAttribute(Qt::WA_TransparentForMouseEvents);
    label->setStyleSheet("QLabel { color: palette(tool-tip-text); background: palette(tool-tip-base); padding: 8px; border-radius: 6px; }");
    label->setWordWrap(true);
    label->position();
    window->installEventFilter(label);
    label->show();
    label->raise();
    QTimer::singleShot(3000, label, &QObject::deleteLater);
}
void day_qt_set_tooltip(void *w, const char *text) {
    static_cast<QWidget *>(w)->setToolTip(QString::fromUtf8(text));
}
// Accessibility (§13): QWidget accessibleName/Description surface via QAccessible (UIA on Windows,
// AT-SPI on Linux, NSAccessibility on macOS). Role/value/hidden derive from the widget type in
// Qt's stock interfaces, so a widget Day annotates with them gets DayAccessibleWidget instead.
void day_qt_set_accessible_name(void *w, const char *name) {
    auto *widget = static_cast<QWidget *>(w);
    widget->setAccessibleName(QString::fromUtf8(name));
    widget->setProperty("day_app_named", true);
}
void day_qt_set_accessible_description(void *w, const char *text) {
    static_cast<QWidget *>(w)->setAccessibleDescription(QString::fromUtf8(text));
}

// Day's role codes follow day_spec::Role declaration order (day-toolkit-qt-sys/src/lib.rs carries the
// same table): 0 none (the widget's own role stays), 1 Button, 2 Toggle, 3 Slider, 4 TextInput,
// 5 Heading (level in `day_a11y_level`), 6 Image, 7 Meter, 8 Group, 9 Tree, 10 TreeItem.
static QAccessible::Role day_qt_a11y_role(int role) {
    switch (role) {
    case 1: return QAccessible::Button;
    case 2: return QAccessible::CheckBox;
    case 3: return QAccessible::Slider;
    case 4: return QAccessible::EditableText;
    case 5: return QAccessible::Heading;
    case 6: return QAccessible::Graphic;
    case 7: return QAccessible::ProgressBar;
    case 8: return QAccessible::Grouping;
    case 9: return QAccessible::Tree;
    case 10: return QAccessible::TreeItem;
    case 11: return QAccessible::PageTab;
    case 12: return QAccessible::PageTabList;
    default: return QAccessible::NoRole;
    }
}

// The role Qt's stock interface reports for the widget class, kept for a widget that carries
// only a value or hidden flag and no explicit role. The controls Day realizes; anything else is
// Client, the plain-QWidget answer.
static QAccessible::Role day_qt_stock_role(QWidget *w) {
    if (qobject_cast<QCheckBox *>(w)) return QAccessible::CheckBox;
    if (qobject_cast<QAbstractButton *>(w)) return QAccessible::Button;
    if (qobject_cast<QLabel *>(w)) return QAccessible::StaticText;
    if (qobject_cast<QLineEdit *>(w) || qobject_cast<QTextEdit *>(w)) return QAccessible::EditableText;
    if (qobject_cast<QSlider *>(w)) return QAccessible::Slider;
    if (qobject_cast<QProgressBar *>(w)) return QAccessible::ProgressBar;
    if (qobject_cast<QComboBox *>(w)) return QAccessible::ComboBox;
    return QAccessible::Client;
}

// The accessible of a widget carrying `day_a11y_*` dynamic properties (docs/accessibility.md):
// an explicit role, a spoken value for a custom control, and hidden, which drops the node and
// its subtree from every bridge (`invisible` is what AT-SPI and NSAccessibility skip,
// `offscreen` what UIA reads; the children go with it so no bridge walks under it). The
// properties are read on every call, so a later trait change needs no new interface, only the
// event `day_qt_set_a11y_traits` posts. From Qt 6.8 the attributes interface carries a heading's
// level the way AT-SPI and UIA expect it.
class DayAccessibleWidget : public QAccessibleWidget
#if QT_VERSION >= QT_VERSION_CHECK(6, 8, 0)
    , public QAccessibleAttributesInterface
#endif
{
public:
    explicit DayAccessibleWidget(QWidget *w) : QAccessibleWidget(w, day_qt_stock_role(w)) {}

    QAccessible::Role role() const override {
        const QAccessible::Role r = day_qt_a11y_role(prop("day_a11y_role").toInt());
        return r == QAccessible::NoRole ? QAccessibleWidget::role() : r;
    }
    QString text(QAccessible::Text t) const override {
        if (t == QAccessible::Value) {
            const QVariant v = prop("day_a11y_value");
            if (v.isValid()) return v.toString();
        }
        const QString result = QAccessibleWidget::text(t);
        if (t == QAccessible::Name && result.isEmpty())
            if (auto *button = qobject_cast<QAbstractButton *>(widget())) return button->text();
        return result;
    }
    QAccessible::State state() const override {
        QAccessible::State s = QAccessibleWidget::state();
        if (hidden()) {
            s.invisible = true;
            s.offscreen = true;
        }
        // The selected state Day set (a tab, a row); unset leaves the widget's own answer.
        const QVariant selected = prop("day_a11y_selected");
        if (selected.isValid()) {
            s.selectable = true;
            s.selected = selected.toBool();
        }
        const QVariant expanded = prop("day_a11y_expanded");
        if (expanded.isValid()) {
            s.expandable = true;
            s.expanded = expanded.toBool();
            s.collapsed = !s.expanded;
        }
        return s;
    }
    QStringList actionNames() const override {
        auto names = QAccessibleWidget::actionNames();
        if (qobject_cast<QAbstractButton *>(widget()) && !names.contains(pressAction()))
            names.append(pressAction());
        return names;
    }
    void doAction(const QString &action) override {
        if (auto *button = qobject_cast<QAbstractButton *>(widget()); button && action == pressAction())
            button->click();
        else QAccessibleWidget::doAction(action);
    }
    int childCount() const override { return hidden() ? 0 : QAccessibleWidget::childCount(); }
    QAccessibleInterface *child(int index) const override {
        return hidden() ? nullptr : QAccessibleWidget::child(index);
    }
    int indexOfChild(const QAccessibleInterface *c) const override {
        return hidden() ? -1 : QAccessibleWidget::indexOfChild(c);
    }
#if QT_VERSION >= QT_VERSION_CHECK(6, 8, 0)
    void *interface_cast(QAccessible::InterfaceType t) override {
        if (t == QAccessible::AttributesInterface)
            return static_cast<QAccessibleAttributesInterface *>(this);
        return QAccessibleWidget::interface_cast(t);
    }
    QList<QAccessible::Attribute> attributeKeys() const override {
        QList<QAccessible::Attribute> keys;
        if (level() > 0) keys.append(QAccessible::Attribute::Level);
        return keys;
    }
    QVariant attributeValue(QAccessible::Attribute key) const override {
        if (key == QAccessible::Attribute::Level && level() > 0) return QVariant(level());
        return QVariant();
    }
#endif

private:
    // The widget is gone only in the window between its destruction and the cache dropping
    // this interface; an invalid QVariant then reads as "unset".
    QVariant prop(const char *name) const {
        QWidget *w = widget();
        return w ? w->property(name) : QVariant();
    }
    bool hidden() const { return prop("day_a11y_hidden").toBool(); }
    int level() const { return prop("day_a11y_level").toInt(); }
};

// Asked for every accessible query before Qt's own widget factory (the newest factory goes
// first); only a widget Day has given traits gets the interface above.
static QAccessibleInterface *day_qt_a11y_factory(const QString &, QObject *object) {
    auto *w = qobject_cast<QWidget *>(object);
    if (!w || !w->property("day_a11y").toBool()) return nullptr;
    return new DayAccessibleWidget(w);
}
static void day_qt_install_a11y_factory() { QAccessible::installFactory(day_qt_a11y_factory); }

// `role`/`level` per the table above (0 = none); `value` NULL = none; `hidden` is sticky;
// `selected` -1 = unset, else the selected state.
void day_qt_set_a11y_traits(void *w, int role, int level, const char *value, int hidden, int selected, int expanded) {
    auto *widget = static_cast<QWidget *>(w);
    if (role > 0) {
        widget->setProperty("day_a11y_role", role);
        widget->setProperty("day_a11y_level", level);
    }
    if (value) widget->setProperty("day_a11y_value", QString::fromUtf8(value));
    if (hidden) widget->setProperty("day_a11y_hidden", true);
    if (selected >= 0) widget->setProperty("day_a11y_selected", selected != 0);
    const QVariant previous = widget->property("day_a11y_expanded");
    const bool expansionChanged = expanded >= 0 && (!previous.isValid() || previous.toBool() != (expanded != 0));
    if (expansionChanged) widget->setProperty("day_a11y_expanded", expanded != 0);
    if (role <= 0 && !value && !hidden && selected < 0 && !expansionChanged) return;
    widget->setProperty("day_a11y", true);
    // A query made while the widget was still plain cached Qt's stock interface, which cannot
    // carry Day's role or value: drop it so the next query builds Day's. Not only when a bridge
    // is up: some Qt builds create and cache that stock interface for the name change
    // `set_a11y` makes just before this (`setAccessibleName`) even with no screen reader, and a
    // bridge that starts later, or `read_native`, would then be handed it (seen on Linux CI:
    // the showcase gauge's value read back empty).
    if (QAccessibleInterface *iface = QAccessible::queryAccessibleInterface(widget);
        iface && !dynamic_cast<DayAccessibleWidget *>(iface))
        QAccessible::deleteAccessibleInterface(QAccessible::uniqueId(iface));
    // Nothing is listening without a screen reader, so there is no one to tell what changed.
    if (!QAccessible::isActive()) return;
    if (value) {
        QAccessibleValueChangeEvent ev(widget, QString::fromUtf8(value));
        QAccessible::updateAccessibility(&ev);
    }
    if (hidden) {
        QAccessible::State changed;
        changed.invisible = true;
        changed.offscreen = true;
        QAccessibleStateChangeEvent ev(widget, changed);
        QAccessible::updateAccessibility(&ev);
    }
    if (expansionChanged) {
        QAccessible::State changed;
        changed.expandable = changed.collapsed = changed.expanded = true;
        QAccessibleStateChangeEvent ev(widget, changed);
        QAccessible::updateAccessibility(&ev);
    }
    if (selected >= 0) {
        QAccessible::State changed;
        changed.selected = true;
        QAccessibleStateChangeEvent ev(widget, changed);
        QAccessible::updateAccessibility(&ev);
    }
}

// --- native read-back (`Toolkit::read_native`, docs/testing.md) ---
// What the widget itself shows and reports, for `a11y_audit` and `assert_native`. Every field is
// taken from the widget, never from Day's props; a field the widget does not carry stays at its
// "not read" value (NULL, -1, 0 for `number_kind`/`frame_ok`). Strings are heap copies that
// `day_qt_native_free` releases.
struct DayQtNative {
    int found;          // the accessibility group (role, level, label, value, identifier) was read
    int role;           // Day's role code (table above), 0 when the native role maps to none
    int level;          // a heading's level
    char *label;        // QAccessible::Name
    char *value;        // QAccessible::Value
    char *identifier;   // objectName, where `set_a11y` puts `.id()`
    char *text;         // the displayed text, mnemonics stripped; NULL for a masked field
    int number_kind;    // 0 none, 1 slider ticks (0..1000), 2 progress ticks (0..1000)
    int number;         // the ticks
    int checked;        // a toggle's state, -1 when the widget is not checkable
    int enabled;        // isEnabled
    int visible;        // isVisible: shown, and every ancestor too
    int frame_ok;       // the frame below was read
    double x, y, w, h;  // geometry in the window content's coordinates
};

// The inverse of `day_qt_a11y_role`, for any widget's reported role: what the platform says
// rather than what Day asked for. A stock role with no Day counterpart (static text, a client
// area) is 0.
static int day_qt_role_code(QAccessible::Role role) {
    switch (role) {
    case QAccessible::Button: return 1;
    case QAccessible::CheckBox: return 2;
    case QAccessible::Slider: return 3;
    case QAccessible::EditableText: return 4;
    case QAccessible::Heading: return 5;
    case QAccessible::Graphic: return 6;
    case QAccessible::ProgressBar: return 7;
    case QAccessible::Grouping: return 8;
    case QAccessible::Tree: return 9;
    case QAccessible::TreeItem: return 10;
    case QAccessible::PageTab: return 11;
    case QAccessible::PageTabList: return 12;
    default: return 0;
    }
}

static char *day_qt_dup(const QString &s) {
    return s.isEmpty() ? nullptr : strdup(s.toUtf8().constData());
}

// A button title as drawn: Qt treats `&` as a mnemonic marker (hidden or underlined, never
// drawn) and `&&` as a literal ampersand.
static QString day_qt_strip_mnemonic(const QString &s) {
    QString out;
    out.reserve(s.size());
    for (qsizetype i = 0; i < s.size(); ++i) {
        if (s[i] == QLatin1Char('&')) {
            if (i + 1 < s.size() && s[i + 1] == QLatin1Char('&')) {
                out += QLatin1Char('&');
                ++i;
            }
            continue;
        }
        out += s[i];
    }
    return out;
}

// A widget's origin against its window's content widget (below any in-window menu bar and the
// toolbar strip), where Day's own coordinates start. A widget re-homed outside it maps through
// global coordinates instead. False for a window's own top widget.
static bool day_qt_content_origin(QWidget *widget, QPoint *origin) {
    QWidget *top = widget->window();
    if (auto *dw = dynamic_cast<DayWindow *>(top); dw && dw->content) top = dw->content;
    if (!top || top == widget) return false;
    *origin = top->isAncestorOf(widget) ? widget->mapTo(top, QPoint(0, 0))
                                        : top->mapFromGlobal(widget->mapToGlobal(QPoint(0, 0)));
    return true;
}

void day_qt_read_native(void *w, DayQtNative *out) {
    *out = DayQtNative{};
    out->checked = -1;
    QWidget *widget = static_cast<QWidget *>(w);
    if (!widget) return;

    // The accessibility group, through the same QAccessibleInterface a bridge would ask (Day's
    // own for a widget with traits, Qt's stock one otherwise). With no bridge active nothing
    // else holds the interface, and leaving it cached would keep a stock one in place after
    // `day_qt_set_a11y_traits` later asks for Day's (that function only evicts while a bridge
    // is up), so the read evicts what it built.
    QAccessibleInterface *iface = QAccessible::queryAccessibleInterface(widget);
    // A stock interface cached for a widget Day has since given traits cannot report them;
    // drop it and ask again, which builds Day's.
    if (iface && widget->property("day_a11y").toBool() && !dynamic_cast<DayAccessibleWidget *>(iface)) {
        QAccessible::deleteAccessibleInterface(QAccessible::uniqueId(iface));
        iface = QAccessible::queryAccessibleInterface(widget);
    }
    if (iface) {
        if (iface->isValid()) {
            out->found = 1;
            out->role = day_qt_role_code(iface->role());
            if (out->role == 5) out->level = std::max(1, widget->property("day_a11y_level").toInt());
            out->label = day_qt_dup(iface->text(QAccessible::Name));
            out->value = day_qt_dup(iface->text(QAccessible::Value));
        }
        if (!QAccessible::isActive())
            QAccessible::deleteAccessibleInterface(QAccessible::uniqueId(iface));
    }
    if (out->found) out->identifier = day_qt_dup(widget->objectName());

    // The displayed text, per class. A label in rich text shows its document's plain text; a
    // label holding only a picture shows none.
    if (auto *dl = dynamic_cast<DayLabel *>(widget)) {
        // The whole text Day gave the label, also when a line limit shows less of it.
        out->text = strdup(day_qt_label_full_text(dl).toUtf8().constData());
    } else if (auto *l = qobject_cast<QLabel *>(widget)) {
        const bool rich = l->textFormat() == Qt::RichText ||
                          (l->textFormat() == Qt::AutoText && Qt::mightBeRichText(l->text()));
        if (rich) {
            QTextDocument doc;
            doc.setHtml(l->text());
            out->text = strdup(doc.toPlainText().toUtf8().constData());
        } else if (!l->text().isEmpty() || l->pixmap().isNull()) {
            out->text = strdup(l->text().toUtf8().constData());
        }
    } else if (auto *e = qobject_cast<QLineEdit *>(widget)) {
        if (e->echoMode() == QLineEdit::Normal) out->text = strdup(e->text().toUtf8().constData());
    } else if (auto *pe = qobject_cast<QPlainTextEdit *>(widget)) {
        out->text = strdup(pe->toPlainText().toUtf8().constData());
    } else if (auto *te = qobject_cast<QTextEdit *>(widget)) {
        out->text = strdup(te->toPlainText().toUtf8().constData());
    } else if (auto *b = qobject_cast<QAbstractButton *>(widget)) {
        // A Day toggle is a bare QCheckBox whose label is a separate piece: no text of its own.
        if (!qobject_cast<QCheckBox *>(widget) || !b->text().isEmpty())
            out->text = strdup(day_qt_strip_mnemonic(b->text()).toUtf8().constData());
    }
    // A picker (a plain QWidget wrapping its combo or button group) is read by day-toolkit-qt's
    // `read_native` through shim-picker.cpp's `day_picker_selected_text`, so this file, which
    // the native tests link alone, does not depend on the picker unit.

    // A value in the tick range Day's sliders and progress bars use; any other range is not
    // one Day built, and a busy bar (0..0) has no value.
    if (auto *s = qobject_cast<QSlider *>(widget)) {
        if (s->minimum() == 0 && s->maximum() == 1000) {
            out->number_kind = 1;
            out->number = s->value();
        }
    } else if (auto *p = qobject_cast<QProgressBar *>(widget)) {
        if (p->minimum() == 0 && p->maximum() == 1000) {
            out->number_kind = 2;
            out->number = p->value();
        }
    }

    if (auto *b = qobject_cast<QAbstractButton *>(widget); b && b->isCheckable())
        out->checked = b->isChecked() ? 1 : 0;
    else if (b && b->property("daySelected").isValid())
        out->checked = 0; // a Day button never yet selected (`day_qt_button_set_selected`)
    out->enabled = widget->isEnabled() ? 1 : 0;
    out->visible = widget->isVisible() ? 1 : 0;

    QPoint origin;
    if (day_qt_content_origin(widget, &origin)) {
        out->frame_ok = 1;
        out->x = origin.x();
        out->y = origin.y();
        out->w = widget->width();
        out->h = widget->height();
    }
}

// What a widget shows now, mid-animation included (`Toolkit::read_displayed`): its DayEffect's
// opacity and translation (1 and 0,0 without one), its geometry against the window content,
// and the fill it paints. A run writes these on every tick, so they are the values on screen.
struct DayQtDisplayed {
    double opacity, tx, ty;
    int frame_ok;
    double x, y, w, h;
    int fill_ok;
    double r, g, b, a;
};

void day_qt_read_displayed(void *w, DayQtDisplayed *out) {
    *out = DayQtDisplayed{1.0, 0.0, 0.0, 0, 0.0, 0.0, 0.0, 0.0, 0, 0.0, 0.0, 0.0, 0.0};
    auto *widget = static_cast<QWidget *>(w);
    if (!widget) return;
    if (const auto *eff = dynamic_cast<DayEffect *>(widget->graphicsEffect())) {
        out->opacity = eff->opacity;
        out->tx = eff->tx;
        out->ty = eff->ty;
    }
    QPoint origin;
    if (day_qt_content_origin(widget, &origin)) {
        out->frame_ok = 1;
        out->x = origin.x();
        out->y = origin.y();
        out->w = widget->width();
        out->h = widget->height();
    }
    const QColor fill = day_qt_fill_shown(widget);
    if (fill.isValid() && fill.alpha() > 0) {
        out->fill_ok = 1;
        out->r = fill.redF();
        out->g = fill.greenF();
        out->b = fill.blueF();
        out->a = fill.alphaF();
    }
}

void day_qt_native_free(DayQtNative *n) {
    free(n->label);
    free(n->value);
    free(n->identifier);
    free(n->text);
    n->label = n->value = n->identifier = n->text = nullptr;
}

// Announce (docs/accessibility.md): QAccessibleAnnouncementEvent reaches every bridge from
// Qt 6.8; an older Qt has no announcement event at all, and `day_qt_can_announce` says so,
// so `Cap::Announce` answers for the Qt actually linked.
int day_qt_can_announce(void) {
#if QT_VERSION >= QT_VERSION_CHECK(6, 8, 0)
    return 1;
#else
    return 0;
#endif
}
void day_qt_announce(void *w, const char *text, int urgent) {
#if QT_VERSION >= QT_VERSION_CHECK(6, 8, 0)
    // Only while a screen reader is on: a bridge exists only then, and the event needs a live
    // object to hang off.
    if (!w || !QAccessible::isActive()) return;
    QAccessibleAnnouncementEvent ev(static_cast<QWidget *>(w), QString::fromUtf8(text));
    ev.setPoliteness(urgent ? QAccessible::AnnouncementPoliteness::Assertive
                            : QAccessible::AnnouncementPoliteness::Polite);
    QAccessible::updateAccessibility(&ev);
#else
    (void)w;
    (void)text;
    (void)urgent;
#endif
}

// --- misc ---
// --- navigation (docs/navigation.md): QSplitter host with three plain-widget panes, in the
// model's own order — sidebar, content list, detail. The list pane exists on every host and is
// hidden on one that declared no content list (`list_width` <= 0), so pane indices never move.
// The minimums are the drag limits day-spec shares with AppKit; QSplitter has no per-pane
// maximum, and the user's drag is not fought. ---
void *day_qt_splitter_new(double list_width, double sidebar_min, double list_min) {
    auto *s = new QSplitter(Qt::Horizontal);
    // Marked so the window's toolbar can find the panes its columns follow. A property, not
    // the object name: an app's `.id` on the host lands in the object name (dayscript's
    // lookup key) and would erase a name set here.
    s->setProperty("dayNavSplit", true);
    s->setChildrenCollapsible(false);
    for (int i = 0; i < 3; ++i)
        s->addWidget(new QWidget());
    s->setStretchFactor(0, 0);
    s->setStretchFactor(1, 0);
    s->setStretchFactor(2, 1);
    s->widget(0)->setMinimumWidth(static_cast<int>(sidebar_min));
    const bool has_list = list_width > 0.0;
    if (has_list)
        s->widget(1)->setMinimumWidth(static_cast<int>(std::min(list_min, list_width)));
    else
        s->widget(1)->hide();
    s->setSizes({240, has_list ? static_cast<int>(list_width) : 0, 480});
    return s;
}
// Give pane `index` a width, taking the difference from the last (stretching) pane. What the
// first reveal of a pane hidden since construction needs: QSplitter kept the constructor's
// placeholder for it, not the width the app asked for.
void day_qt_splitter_set_pane_width(void *w, int index, double width) {
    auto *s = qobject_cast<QSplitter *>(static_cast<QWidget *>(w));
    if (!s || index < 0 || index >= s->count())
        return;
    QList<int> sizes = s->sizes();
    const int last = s->count() - 1;
    if (index == last)
        return;
    const int want = static_cast<int>(width);
    const int delta = want - sizes[index];
    sizes[index] = want;
    sizes[last] = std::max(0, sizes[last] - delta);
    s->setSizes(sizes);
}
void *day_qt_splitter_pane(void *w, int index) {
    auto *s = qobject_cast<QSplitter *>(static_cast<QWidget *>(w));
    return s ? static_cast<void *>(s->widget(index)) : nullptr;
}
// --- inspector (docs/inspector.md): the same QSplitter family, panel pane TRAILING. Not a
// QDockWidget: DayWindow is a plain QWidget with hand-managed chrome (see the toolbar note
// above), and dock areas need QMainWindow. ---
void *day_qt_inspector_new(double panel_width, int leading) {
    auto *s = new QSplitter(Qt::Horizontal);
    s->setChildrenCollapsible(false);
    s->addWidget(new QWidget());
    s->addWidget(new QWidget());
    // Panes are positional; the LEADING arrangement (docs/inspector.md `.edge`) puts the
    // panel first, and day-toolkit-qt maps roles onto positions at realize.
    int content = leading ? 1 : 0;
    int panel = leading ? 0 : 1;
    s->setStretchFactor(content, 1);
    s->setStretchFactor(panel, 0);
    if (leading) {
        s->setSizes({static_cast<int>(panel_width), 640});
    } else {
        s->setSizes({640, static_cast<int>(panel_width)});
    }
    return s;
}
// --- split (docs/split.md): a QSplitter of two plain panes, either orientation, both
// stretching (proportionally, which keeps a dragged share through a resize), the first pane's
// share settable and readable. Positions are the pane widgets' sizes, as `sizes()` reports.
void day_qt_split_set_orientation(void *w, int vertical, double min_pane);

void *day_qt_split_new(int vertical, double min_pane) {
    auto *s = new QSplitter(vertical ? Qt::Vertical : Qt::Horizontal);
    s->setChildrenCollapsible(false);
    s->addWidget(new QWidget());
    s->addWidget(new QWidget());
    s->setStretchFactor(0, 1);
    s->setStretchFactor(1, 1);
    day_qt_split_set_orientation(s, vertical, min_pane);
    return s;
}

// Turn the split, and move the pane minimum onto the new axis (off the old one).
void day_qt_split_set_orientation(void *w, int vertical, double min_pane) {
    auto *s = qobject_cast<QSplitter *>(static_cast<QWidget *>(w));
    if (!s)
        return;
    s->setOrientation(vertical ? Qt::Vertical : Qt::Horizontal);
    const int m = static_cast<int>(min_pane);
    for (int i = 0; i < s->count(); ++i) {
        QWidget *pane = s->widget(i);
        if (!pane)
            continue;
        pane->setMinimumSize(vertical ? 0 : m, vertical ? m : 0);
    }
}

// Give the first pane `fraction` of the length the two share. `setSizes` divides what it is
// handed in proportion, so the handle width need not be subtracted here.
void day_qt_split_set_fraction(void *w, double fraction) {
    auto *s = qobject_cast<QSplitter *>(static_cast<QWidget *>(w));
    if (!s)
        return;
    const int total = (s->orientation() == Qt::Vertical ? s->height() : s->width()) - s->handleWidth();
    if (total <= 0)
        return;
    const int a = static_cast<int>(total * qBound(0.0, fraction, 1.0));
    s->setSizes({a, total - a});
}

// The first pane's share as the splitter holds it now; 0.5 before it has any size.
double day_qt_split_fraction(void *w) {
    auto *s = qobject_cast<QSplitter *>(static_cast<QWidget *>(w));
    if (!s)
        return 0.5;
    const QList<int> sizes = s->sizes();
    if (sizes.size() < 2)
        return 0.5;
    const int total = sizes[0] + sizes[1];
    return total > 0 ? static_cast<double>(sizes[0]) / total : 0.5;
}

/// Reports a splitter's pane geometry every time Qt lays the panes out. Day measures the panes
/// the moment content is inserted, which is before the window has laid the splitter out at all —
/// so what it reads then is the constructor's placeholder geometry (an unshown QWidget answers
/// 640x480, and `setSizes` divides that rather than the real width). Without this the panes keep
/// those numbers until something else happens to resize the host, and the content sits in a pane
/// far smaller than the space it was actually given.
///
/// The filter goes on the PANES, not on the splitter. A filter sees an event before its target
/// handles it, and a QSplitter gives its children their geometry inside its own resize handler —
/// so filtering the splitter reports the panes' old sizes, right only by the next resize. A
/// pane's own resize event arrives with its geometry already updated, which is the moment worth
/// reporting.

void day_qt_splitter_on_resized(void *w, void (*cb)(void *)) {
    auto *s = qobject_cast<QSplitter *>(static_cast<QWidget *>(w));
    if (!s)
        return;
    for (int i = 0; i < s->count(); ++i) {
        QWidget *pane = s->widget(i);
        if (!pane)
            continue;
        auto *f = new DayPaneResizeFilter(s, cb);
        // Ownership only — the filter is a plain QObject, so parenting it puts no widget in
        // the pane (contrast day_qt_set_context_menu, where the window flags matter).
        f->setParent(pane);
        pane->installEventFilter(f);
    }
}

void day_qt_splitter_on_moved(void *w, void (*cb)(void *)) {
    auto *s = qobject_cast<QSplitter *>(static_cast<QWidget *>(w));
    if (s) {
        QObject::connect(s, &QSplitter::splitterMoved, [s, cb](int, int) { cb(s); });
    }
}
// Stack-nav back header (docs/navigation.md): desktop has no system back affordance, so a
// pushed page gets a slim bar — back arrow + bold centered title — above the pages. Installed
// into the splitter's detail side; returns the NEW pages host (below the header), which the
// caller uses in place of the raw pane. Hidden until a page is pushed.
void *day_qt_nav_header_install(void *splitter, uint64_t id, void (*cb)(uint64_t)) {
    auto *s = qobject_cast<QSplitter *>(static_cast<QWidget *>(splitter));
    if (!s)
        return nullptr;
    QWidget *detail = s->widget(s->count() - 1);
    auto *header = new QWidget();
    header->setObjectName("day-nav-header");
    header->setFixedHeight(36);
    auto *hl = new QHBoxLayout(header);
    hl->setContentsMargins(4, 2, 8, 2);
    auto *back = new QToolButton();
    back->setArrowType(Qt::LeftArrow);
    back->setAutoRaise(true);
    QObject::connect(back, &QToolButton::clicked, [id, cb]() { cb(id); });
    auto *title = new QLabel();
    title->setObjectName("day-nav-title");
    title->setAlignment(Qt::AlignCenter);
    QFont f = title->font();
    f.setBold(true);
    title->setFont(f);
    // A right-side spacer the width of the back button keeps the title optically centered.
    auto *balance = new QWidget();
    balance->setFixedWidth(back->sizeHint().width());
    hl->addWidget(back);
    hl->addWidget(title, 1);
    hl->addWidget(balance);
    auto *pages = new QWidget();
    auto *vl = new QVBoxLayout(detail);
    vl->setContentsMargins(0, 0, 0, 0);
    vl->setSpacing(0);
    vl->addWidget(header);
    vl->addWidget(pages, 1);
    header->hide();
    return pages;
}
// Show/hide the back header and set its title; activates the layout so the pages host has its
// final size before the caller re-reports page frames.
void day_qt_nav_header_update(void *splitter, int visible, const char *title) {
    auto *s = qobject_cast<QSplitter *>(static_cast<QWidget *>(splitter));
    if (!s)
        return;
    if (auto *t = s->findChild<QLabel *>("day-nav-title"))
        t->setText(QString::fromUtf8(title));
    if (auto *h = s->findChild<QWidget *>("day-nav-header"))
        h->setVisible(visible != 0);
    if (QWidget *detail = s->widget(s->count() - 1); detail && detail->layout())
        detail->layout()->activate();
}
void day_qt_widget_size(void *w, double *out_w, double *out_h) {
    QWidget *q = static_cast<QWidget *>(w);
    *out_w = q->width();
    *out_h = q->height();
}
void day_qt_set_visible(void *w, int visible) {
    static_cast<QWidget *>(w)->setVisible(visible != 0);
}

// Opacity and transform ride the widget's DayEffect, which holds the values shown; each has its
// own run (channel), so a fade and a move never stop each other.
void day_qt_set_opacity(void *w, double opacity, const DayQtAnim *anim) {
    DayEffect *eff = day_qt_effect(static_cast<QWidget *>(w));
    const double from = eff->opacity;
    day_qt_run(
        eff, "dayOpacity", from == opacity ? nullptr : anim,
        [eff, from, opacity](double t) {
            eff->opacity = qBound(0.0, from + (opacity - from) * t, 1.0);
            eff->update();
        },
        [eff, opacity]() {
            eff->opacity = opacity;
            eff->update();
        });
}

void day_qt_set_transform(void *w, double tx, double ty, double sx, double sy, double rot,
                          const DayQtAnim *anim) {
    DayEffect *eff = day_qt_effect(static_cast<QWidget *>(w));
    const double fx = eff->tx, fy = eff->ty, fsx = eff->sx, fsy = eff->sy, fr = eff->rot;
    const bool same = fx == tx && fy == ty && fsx == sx && fsy == sy && fr == rot;
    // The padding follows the transform (boundingRectFor), so tell Qt when it changes.
    auto write = [eff](double x, double y, double scaleX, double scaleY, double r) {
        const bool spilled = eff->spills();
        eff->tx = x;
        eff->ty = y;
        eff->sx = scaleX;
        eff->sy = scaleY;
        eff->rot = r;
        if (spilled != eff->spills()) eff->boundsChanged();
        eff->update();
    };
    day_qt_run(
        eff, "dayTransform", same ? nullptr : anim,
        [=](double t) {
            auto mix = [t](double a, double b) { return a + (b - a) * t; };
            write(mix(fx, tx), mix(fy, ty), mix(fsx, sx), mix(fsy, sy), mix(fr, rot));
        },
        [=]() { write(tx, ty, sx, sy, rot); });
}

// A widget's frame in its parent, animated under `anim` from the geometry it shows (rounded to
// whole points on each tick, never below zero size). A null `anim` stops a run in flight and
// places the widget at once.
void day_qt_set_frame(void *w, int x, int y, int width, int height, const DayQtAnim *anim) {
    auto *widget = static_cast<QWidget *>(w);
    const QRect from = widget->geometry();
    const QRect to(x, y, width, height);
    day_qt_run(
        widget, "dayFrame", from == to ? nullptr : anim,
        [widget, from, to](double t) {
            auto mix = [t](int a, int b) { return int(std::lround(a + (b - a) * t)); };
            widget->setGeometry(mix(from.x(), to.x()), mix(from.y(), to.y()),
                                qMax(0, mix(from.width(), to.width())),
                                qMax(0, mix(from.height(), to.height())));
        },
        [widget, to]() { widget->setGeometry(to); });
}

// --- navigation menu (docs/navigation.md): QListWidget with a sidebar treatment ---

// A nav list item's index in DAY's flat row list. A section heading is an item of the
// QListWidget (see day_qt_navlist_set_items) but not one of Day's rows, so the widget's row
// number and Day's index part ways below the first heading. Everything that crosses that
// boundary — the selection reported out, the selection applied in, a row's context menu — goes
// through this role, which keeps the grouping private to the list: Rust addresses rows exactly
// as it does on a backend with no headings.
static constexpr int DAY_NAV_INDEX_ROLE = Qt::UserRole + 18;

// Day's index for the item at `listRow`, or -1 for a heading or no item at all.
static int day_qt_navlist_day_index(QListWidget *l, int listRow) {
    QListWidgetItem *it = l->item(listRow);
    if (!it) return -1;
    const QVariant v = it->data(DAY_NAV_INDEX_ROLE);
    return v.isValid() ? v.toInt() : -1;
}

// The widget row holding Day's row `dayIndex`, or -1.
static int day_qt_navlist_list_row(QListWidget *l, int dayIndex) {
    if (dayIndex < 0) return -1;
    for (int r = 0; r < l->count(); ++r) {
        const QVariant v = l->item(r)->data(DAY_NAV_INDEX_ROLE);
        if (v.isValid() && v.toInt() == dayIndex) return r;
    }
    return -1;
}

void *day_qt_navlist_new(uint64_t id, void (*cb)(uint64_t, int)) {
    auto *w = new QListWidget();
    w->setFrameShape(QFrame::NoFrame);
    w->setIconSize(QSize(18, 18));
    // Long entries (feed titles, file names) truncate with an ellipsis instead of running
    // under the sidebar's edge, and never widen the pane to fit.
    w->setTextElideMode(Qt::ElideRight);
    w->setHorizontalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
    w->setStyleSheet(
        "QListWidget{background:transparent;outline:0;}"
        "QListWidget::item{padding:6px 10px;border-radius:6px;margin:1px 4px;}"
        "QListWidget::item:selected{background:palette(highlight);"
        "color:palette(highlighted-text);}");
    // Reported as Day's index, not the widget's row. A heading carries no item flags, so it can
    // never become current; a row that maps to nothing is the list emptying, and Rust ignores -1.
    QObject::connect(w, &QListWidget::currentRowChanged, [w, id, cb](int row) {
        cb(id, row < 0 ? -1 : day_qt_navlist_day_index(w, row));
    });
    return w;
}
// Template glyphs are black-on-transparent; tint to the palette text color so they show
// in both light and dark mode (raw black is invisible on a dark sidebar).
// Load a glyph at a usable size. An SVG goes through Qt's SVG icon engine, which RENDERS at the
// size asked for instead of scaling a cached bitmap (docs/vectors.md).
static QPixmap day_qt_load_glyph(const QString &path, int px) {
    QPixmap pm;
    if (path.endsWith(QLatin1String(".svg"), Qt::CaseInsensitive)) {
        // Qt's SVG icon engine (the `libqsvg` imageformats plugin) RENDERS at the size asked for,
        // rather than scaling a cached bitmap — so a glyph stays sharp at any icon size and on
        // any display scale (docs/vectors.md).
        const qreal dpr = qApp ? qApp->devicePixelRatio() : 1.0;
        const int target = px > 0 ? px : 64;
        pm = QIcon(path).pixmap(QSize(target, target) * dpr);
        pm.setDevicePixelRatio(dpr);
    } else {
        pm = QPixmap(path);
    }
    return pm;
}

// Recolor a template glyph: keep the alpha, replace every color (docs/vectors.md "Tint").
static QPixmap day_qt_tint_glyph(const QPixmap &src, const QColor &color) {
    if (src.isNull()) return src;
    QPixmap tinted = src;
    QPainter p(&tinted);
    p.setCompositionMode(QPainter::CompositionMode_SourceIn);
    p.fillRect(tinted.rect(), color);
    p.end();
    return tinted;
}

static QIcon day_qt_tinted_icon(const QString &path, const QColor &color, int px = 0) {
    if (path.endsWith(QLatin1String(".svg"), Qt::CaseInsensitive))
        return day_qt_svg_icon(path, color);
    QPixmap pm = day_qt_load_glyph(path, px);
    if (pm.isNull()) return QIcon();
    return QIcon(day_qt_tint_glyph(pm, color));
}

// A toolbar glyph normalized to the bar: the glyph's INK (its alpha bounds, not its viewBox)
// scaled to fill `fill` of a `px`-point box and centered in it, from a LARGE render of it.
// Toolbar icons here come from four drawings that never agreed on a box — the platform's
// themed icons (SF Symbols on macOS, where Qt maps the freedesktop names it knows), Day's
// 24-unit symbol outlines, an app's own vectors (Material glyphs on a 960 box), and QStyle's
// bitmaps — and drawn as-is they land on one bar at three or four visual sizes. AppKit never
// sees this (every glyph there is an SF Symbol), so the bar is the place to even them out,
// not the assets. Every source is tinted to the palette's text color on the way, which is
// what the themed template icons would have got anyway.
static QIcon day_qt_fit_glyph(const QPixmap &big, const QColor &color, int px, qreal fill) {
    const qreal dpr = qApp ? qApp->devicePixelRatio() : 1.0;
    if (big.isNull()) return QIcon();
    const QImage img = big.toImage().convertToFormat(QImage::Format_ARGB32);
    int minx = img.width(), miny = img.height(), maxx = -1, maxy = -1;
    for (int y = 0; y < img.height(); ++y) {
        const QRgb *row = reinterpret_cast<const QRgb *>(img.constScanLine(y));
        for (int x = 0; x < img.width(); ++x) {
            if (qAlpha(row[x]) > 8) {
                minx = std::min(minx, x); maxx = std::max(maxx, x);
                miny = std::min(miny, y); maxy = std::max(maxy, y);
            }
        }
    }
    if (maxx < minx || maxy < miny) return QIcon();
    const QRect ink(minx, miny, maxx - minx + 1, maxy - miny + 1);
    const int box = static_cast<int>(px * dpr);
    const qreal target = box * fill;
    const qreal scale = target / std::max(ink.width(), ink.height());
    const QSize inkSize(std::max(1, static_cast<int>(ink.width() * scale)),
                        std::max(1, static_cast<int>(ink.height() * scale)));
    // Composed in DEVICE pixels throughout (a plain image, no ratio on it), so no coordinate
    // is scaled twice; the ratio goes on at the end, once.
    QImage out(box, box, QImage::Format_ARGB32_Premultiplied);
    out.fill(Qt::transparent);
    {
        QImage cropped = img.copy(ink);
        cropped.setDevicePixelRatio(1.0);
        cropped = cropped.scaled(inkSize, Qt::IgnoreAspectRatio, Qt::SmoothTransformation);
        QPainter p(&out);
        p.setRenderHint(QPainter::SmoothPixmapTransform);
        p.drawImage(QPoint((box - inkSize.width()) / 2, (box - inkSize.height()) / 2), cropped);
    }
    QPixmap pm = QPixmap::fromImage(out);
    pm.setDevicePixelRatio(dpr);
    return QIcon(day_qt_tint_glyph(pm, color));
}

// A nav row's trailing status glyph (docs/navigation.md). QListWidgetItem carries one icon, and
// that slot is the row's leading icon — so the badge rides a custom data role and a delegate
// paints it at the trailing edge after the stock item. Painting it rather than embedding a widget
// keeps the list's native row rendering, selection highlight and keyboard handling untouched.
static constexpr int DAY_NAV_BADGE_ROLE = Qt::UserRole + 17;
// A row's count (an unread number, docs/navigation.md `badge`), painted dim at the trailing edge
// ahead of the status glyph: what AppKit's source list and GTK's list box show.
static constexpr int DAY_NAV_COUNT_ROLE = Qt::UserRole + 19;

class DayNavBadgeDelegate : public QStyledItemDelegate {
public:
    using QStyledItemDelegate::QStyledItemDelegate;
    void paint(QPainter *painter, const QStyleOptionViewItem &option,
               const QModelIndex &index) const override {
        QStyledItemDelegate::paint(painter, option, index);
        // Trailing edge, mirrored under RTL like every other trailing affordance.
        const bool rtl = option.direction == Qt::RightToLeft;
        int edge = 6;  // distance of the next trailing thing from the row's trailing side
        const QVariant v = index.data(DAY_NAV_BADGE_ROLE);
        if (v.canConvert<QIcon>()) {
            const QIcon badge = v.value<QIcon>();
            const int sz = qMin(16, option.rect.height() - 6);
            if (!badge.isNull() && sz > 0) {
                const int x = rtl ? option.rect.left() + edge : option.rect.right() - sz - edge;
                const int y = option.rect.top() + (option.rect.height() - sz) / 2;
                badge.paint(painter, QRect(x, y, sz, sz));
                edge += sz + 6;
            }
        }
        const QString count = index.data(DAY_NAV_COUNT_ROLE).toString();
        if (!count.isEmpty()) {
            painter->save();
            const bool selected = option.state & QStyle::State_Selected;
            painter->setPen(option.palette.color(
                selected ? QPalette::HighlightedText : QPalette::PlaceholderText));
            QRect r = option.rect.adjusted(rtl ? edge : 0, 0, rtl ? 0 : -edge, 0);
            painter->drawText(r, Qt::AlignVCenter | (rtl ? Qt::AlignLeft : Qt::AlignRight), count);
            painter->restore();
        }
    }
};

// One row's title and decorations: shared by the full fill and an in-place update of the same
// rows (`day_qt_navlist_update_rows`), so both draw a row the same way.
static void day_qt_navlist_dress(QListWidget *l, QListWidgetItem *item, const QStringList &titles,
                                 const QStringList &iconPaths, const QStringList &tintStrs,
                                 const QStringList &badgePaths, const QStringList &badgeTintStrs,
                                 const QStringList &counts, int i) {
    const QColor textColor = l->palette().color(QPalette::Text);
    if (i < titles.size()) item->setText(titles.at(i));
    QIcon icon;
    if (i < iconPaths.size() && !iconPaths.at(i).isEmpty()) {
        // A row's own "#rrggbb" tint (docs/vectors.md) wins over the palette default.
        QColor rowColor = textColor;
        if (i < tintStrs.size() && !tintStrs.at(i).isEmpty()) {
            QColor c(tintStrs.at(i));
            if (c.isValid()) rowColor = c;
        }
        icon = day_qt_tinted_icon(iconPaths.at(i), rowColor);
    }
    item->setIcon(icon);
    QVariant badgeData;
    if (i < badgePaths.size() && !badgePaths.at(i).isEmpty()) {
        QColor badgeColor = textColor;
        if (i < badgeTintStrs.size() && !badgeTintStrs.at(i).isEmpty()) {
            QColor c(badgeTintStrs.at(i));
            if (c.isValid()) badgeColor = c;
        }
        QIcon badge = day_qt_tinted_icon(badgePaths.at(i), badgeColor);
        if (!badge.isNull()) badgeData = QVariant::fromValue(badge);
    }
    item->setData(DAY_NAV_BADGE_ROLE, badgeData);
    item->setData(DAY_NAV_COUNT_ROLE, i < counts.size() ? counts.at(i) : QString());
}

// New words or decorations for the listed rows of the same row set (NavMenuPatch::Items
// `rows_changed`): set on the items already shown, which keeps the selection and the scroll
// position that clearing and refilling the list would reset.
void day_qt_navlist_update_rows(void *w, const char *rows, const char *joined, const char *icons,
                                const char *tints, const char *badge_icons,
                                const char *badge_tints, const char *badges) {
    auto *l = qobject_cast<QListWidget *>(static_cast<QWidget *>(w));
    if (!l) return;
    const auto split = [](const char *s) {
        return QString::fromUtf8(s).split(QChar(0x1f), Qt::KeepEmptyParts);
    };
    const QStringList titles = split(joined), iconPaths = split(icons), tintStrs = split(tints),
                      badgePaths = split(badge_icons), badgeTintStrs = split(badge_tints),
                      counts = split(badges);
    const QStringList wanted = QString::fromUtf8(rows).split(QLatin1Char(','), Qt::SkipEmptyParts);
    for (const QString &r : wanted) {
        const int i = r.toInt();
        for (int row = 0; row < l->count(); ++row) {
            if (day_qt_navlist_day_index(l, row) != i) continue;
            day_qt_navlist_dress(l, l->item(row), titles, iconPaths, tintStrs, badgePaths,
                                 badgeTintStrs, counts, i);
            break;
        }
    }
}

void day_qt_navlist_set_items(void *w, const char *joined, const char *icons,
                              const char *tints, const char *badge_icons,
                              const char *badge_tints, const char *badges,
                              const char *sections) {
    auto *l = qobject_cast<QListWidget *>(static_cast<QWidget *>(w));
    if (!l) return;
    // Split titles without SkipEmptyParts so the icon list stays row-aligned; the icon
    // and tint lists are likewise split keep-empty (empty entry = no icon / no tint).
    const QStringList titles =
        QString::fromUtf8(joined).split(QChar(0x1f), Qt::KeepEmptyParts);
    const QStringList iconPaths =
        QString::fromUtf8(icons).split(QChar(0x1f), Qt::KeepEmptyParts);
    const QStringList tintStrs =
        QString::fromUtf8(tints).split(QChar(0x1f), Qt::KeepEmptyParts);
    const QStringList badgePaths =
        QString::fromUtf8(badge_icons).split(QChar(0x1f), Qt::KeepEmptyParts);
    const QStringList badgeTintStrs =
        QString::fromUtf8(badge_tints).split(QChar(0x1f), Qt::KeepEmptyParts);
    // A heading title per row (empty entry = the row continues the current group).
    const QStringList sectionTitles =
        QString::fromUtf8(sections).split(QChar(0x1f), Qt::KeepEmptyParts);
    const QStringList counts = QString::fromUtf8(badges).split(QChar(0x1f), Qt::KeepEmptyParts);
    // Installed once, tracked by a dynamic property: `qobject_cast` would need Q_OBJECT and
    // therefore moc, which this shim is deliberately built without (plain cc-rs, no code
    // generation step). The delegate is inert on rows carrying no badge data.
    if (!l->property("dayBadgeDelegate").toBool()) {
        l->setItemDelegate(new DayNavBadgeDelegate(l));
        l->setProperty("dayBadgeDelegate", true);
    }
    l->blockSignals(true);
    l->clear();
    for (int i = 0; i < titles.size(); ++i) {
        // The section heading that opens a group before this row (docs/navigation.md): small,
        // bold and dim, the group title AppKit's source list and GTK's list box draw. It is an
        // item of its own, because a QListWidgetItem has no header slot — but with no flags at
        // all, so it takes no click, no hover and no selection. DAY_NAV_INDEX_ROLE is what keeps
        // it out of Day's row numbering.
        if (i < sectionTitles.size() && !sectionTitles.at(i).isEmpty()) {
            auto *heading = new QListWidgetItem(sectionTitles.at(i), l);
            heading->setFlags(Qt::NoItemFlags);
            QFont font = l->font();
            font.setBold(true);
            font.setPointSizeF(font.pointSizeF() * 0.85);
            heading->setFont(font);
            heading->setForeground(l->palette().color(QPalette::PlaceholderText));
            heading->setTextAlignment(Qt::AlignLeading | Qt::AlignBottom);
            // Room above every heading but a first one at the top of the pane, so a group
            // reads as apart from the rows before it.
            const int gap = l->count() == 1 ? 10 : 16;
            heading->setSizeHint(QSize(0, QFontMetrics(font).height() + gap));
        }
        auto *item = new QListWidgetItem(titles.at(i), l);
        item->setData(DAY_NAV_INDEX_ROLE, i);
        day_qt_navlist_dress(l, item, titles, iconPaths, tintStrs, badgePaths, badgeTintStrs,
                             counts, i);
    }
    l->blockSignals(false);
}
void day_qt_navlist_set_selected(void *w, int idx) {
    auto *l = qobject_cast<QListWidget *>(static_cast<QWidget *>(w));
    if (!l) return;
    l->blockSignals(true);
    // `idx` is Day's row; the widget's row sits below every heading above it.
    l->setCurrentRow(day_qt_navlist_list_row(l, idx));
    l->blockSignals(false);
}

// The first QTabWidget above `w`, or null.
//
// The navigation suite (`NavPresentation::Tabs`) is a QTabWidget, and its bar's labels come from
// the host's nav menu — which arrives separately, nested however the page wrapped it. Walking Qt's
// own parent chain is what connects the two without Day tracking a parallel tree.
void *day_qt_enclosing_tabs(void *w) {
    for (QWidget *p = static_cast<QWidget *>(w); p != nullptr; p = p->parentWidget()) {
        if (auto *t = qobject_cast<QTabWidget *>(p)) {
            return t;
        }
    }
    return nullptr;
}
// The suite's sidebar page, whose rows BECAME the bar: kept under the QTabWidget, so the nav
// menu inside it still finds the suite through `day_qt_enclosing_tabs`, but never a page, so
// tab indices are destination indices with nothing to subtract. The hidden holder keeps it off
// screen whatever is later set on the page itself.
void day_qt_tabs_park(void *tabs, void *page) {
    auto *t = static_cast<QTabWidget *>(tabs);
    auto *holder = t->findChild<QWidget *>(QStringLiteral("dayParkedPage"), Qt::FindDirectChildrenOnly);
    if (!holder) {
        holder = new QWidget(t);
        holder->setObjectName(QStringLiteral("dayParkedPage"));
        holder->hide();
    }
    static_cast<QWidget *>(page)->setParent(holder);
}

// --- the navigation suite (docs/navigation.md): a QTabWidget owns its page widgets ---
void *day_qt_tabs_new(uint64_t id, void (*cb)(uint64_t, int)) {
    auto *t = new QTabWidget();
#ifdef Q_OS_MACOS
    // QMacStyle draws tab controls by rendering a live NSView, which needs a CGContext. Day's
    // window snapshot paints into an offscreen device that has none, and the style dereferences
    // it — a crash on capture, not a blank bar. Fusion draws the same bar in pure Qt and survives
    // it. macOS is a development target for this backend; every platform Qt actually ships to
    // keeps the native style.
    if (QStyle *fusion = QStyleFactory::create(QStringLiteral("Fusion"))) {
        fusion->setParent(t);
        t->tabBar()->setStyle(fusion);
    }
#endif
    QObject::connect(t, &QTabWidget::currentChanged, [id, cb](int index) {
        // Tab i is destination i (the sidebar page is parked, never a tab); an empty widget
        // reports -1, which is no destination.
        if (index >= 0) cb(id, index);
    });
    return t;
}
void day_qt_tabs_chrome(void *tabs, int native) {
    auto *t = static_cast<QTabWidget *>(tabs);
    t->tabBar()->setVisible(native != 0);
    if (auto *corner=t->cornerWidget()) corner->setVisible(native != 0);
}
void day_qt_tabs_documents(void *tabs, uint64_t id, const char *newLabel, const char *closeLabel, int canAdd, void (*cb)(uint64_t,int,int,int)) {
    auto *t = static_cast<QTabWidget *>(tabs);
    t->setDocumentMode(true);
    t->setTabsClosable(true);
    t->setMovable(true);
    t->setUsesScrollButtons(true);
    t->tabBar()->setAccessibleDescription(QString::fromUtf8(closeLabel));
    QObject::connect(t, &QTabWidget::tabCloseRequested, [id,cb](int i) { cb(id,1,i,0); });
    QObject::connect(t->tabBar(), &QTabBar::tabMoved, [id,cb](int from,int to) { cb(id,2,from,to); });
    if (canAdd) {
        auto *b = new QToolButton(t);
        b->setText(QStringLiteral("+"));
        b->setToolTip(QString::fromUtf8(newLabel));
        b->setAccessibleName(QString::fromUtf8(newLabel));
        QObject::connect(b, &QToolButton::clicked, [id,cb] { cb(id,0,0,0); });
        t->setCornerWidget(b);
    }
}
void day_qt_tabs_move_page(void *tabs, void *page, int index) {
    auto *t = static_cast<QTabWidget *>(tabs);
    const int from = t->indexOf(static_cast<QWidget *>(page));
    if (from < 0 || from == index) return;
    QSignalBlocker block(t);
    QSignalBlocker barBlock(t->tabBar());
    t->tabBar()->moveTab(from,index);
}
void day_qt_tabs_add_page(void *tabs, void *page, const char *title, int index) {
    auto *t = static_cast<QTabWidget *>(tabs);
    // Block signals during setup so insertion / initial selection do not echo back.
    bool b = t->blockSignals(true);
    t->insertTab(index, static_cast<QWidget *>(page), QString::fromUtf8(title));
    t->blockSignals(b);
}
// A tab's leading glyph (docs/navigation.md). QTabWidget draws an icon beside the label when one is
// set, so a bundled template vector shows here exactly as it does on the phones' tab bars —
// tinted to the palette text color like every other template glyph in this shim.
void day_qt_tabs_set_icon(void *tabs, int index, const char *path) {
    auto *t = static_cast<QTabWidget *>(tabs);
    if (index < 0 || index >= t->count()) {
        return;
    }
    if (path == nullptr || *path == '\0') {
        t->setTabIcon(index, QIcon());
        return;
    }
    t->setTabIcon(index, day_qt_tinted_icon(QString::fromUtf8(path),
                                            t->palette().color(QPalette::WindowText)));
}
// Data-driven tabs (docs/navigation.md): drop a page's tab; relabel a tab.
void day_qt_tabs_remove_page(void *tabs, void *page) {
    auto *t = static_cast<QTabWidget *>(tabs);
    int i = t->indexOf(static_cast<QWidget *>(page));
    if (i >= 0) {
        bool b = t->blockSignals(true);
        t->removeTab(i); // QTabWidget::removeTab does not delete the page widget (Day owns it)
        t->blockSignals(b);
    }
}
void day_qt_tabs_set_title(void *tabs, int index, const char *title) {
    auto *t = static_cast<QTabWidget *>(tabs);
    if (index >= 0 && index < t->count())
        t->setTabText(index, QString::fromUtf8(title));
}
void day_qt_tabs_set_current(void *tabs, int index) {
    auto *t = static_cast<QTabWidget *>(tabs);
    bool b = t->blockSignals(true);
    t->setCurrentIndex(index);
    t->blockSignals(b);
}
void day_qt_tabs_content_size(void *tabs, double *w, double *h) {
    auto *t = static_cast<QTabWidget *>(tabs);
    if (QWidget *cur = t->currentWidget()) {
        *w = cur->width();
        *h = cur->height();
    } else {
        *w = 0;
        *h = 0;
    }
}

void day_qt_post(void (*cb)(void *), void *data) {
    QMetaObject::invokeMethod(
        qApp, [cb, data]() { cb(data); }, Qt::QueuedConnection);
}
// General delayed work on the application thread (not the display-frame scheduler). Precise:
// Qt's default picks a coarse timer for delays of two seconds and more, which may fire up to
// five percent early, and day::sleep promises at least its delay.
void day_qt_post_delayed(int ms, void (*cb)(void *), void *data) {
    QTimer::singleShot(ms, Qt::PreciseTimer, qApp, [cb, data]() { cb(data); });
}

// One pump per native window: the platform's own vsync, through QWindow::requestUpdate. Qt owns
// any fallback, and Day never schedules a synthetic frame timer.
//
// The request comes back as an UpdateRequest, which QWidgetWindow takes for an order to repaint
// the whole window: every canvas and control in it, once per frame of an animation that may have
// changed none of them (27 ms a frame for a drawing of 5,000 rectangles standing still). So a
// request this pump made stops here. The top-level widget gets the same event instead, for which
// a QWidget paints exactly what was marked as changed. A request someone else made passes through.
class DayFramePump : public QObject {
public:
    QPointer<QWindow> window;
    // The top-level widget shown in the window, which can go first.
    QPointer<QWidget> host;
    unsigned long long token = 0;
    void (*callback)(unsigned long long, double) = nullptr;
    // A request is out, whether or not its frame is still wanted.
    bool asked = false;
    QElapsedTimer epoch;
    explicit DayFramePump(QWindow *w) : QObject(w), window(w) {
        epoch.start();
        w->installEventFilter(this);
    }
    void ask() {
        asked = true;
        window->requestUpdate();
    }
    bool eventFilter(QObject *, QEvent *event) override {
        if (event->type() == QEvent::UpdateRequest && asked) {
            asked = false;
            QPointer<QWindow> alive = window;
            if (token) {
                auto id = token;
                auto cb = callback;
                token = 0;
                cb(id, epoch.nsecsElapsed() / 1e9);
            }
            // A frame callback may close its window. Qt must not continue dispatching to it, and
            // this object went with it.
            if (!alive) return true;
            // A window some widget did not make paints itself, and wants the event.
            if (!host || host->windowHandle() != window || !window->inherits("QWidgetWindow")) return false;
            // Wayland paces requests by the frames it is given: with nothing new to show it
            // would answer the next one at once, over and over. One pixel is something to show.
            static const bool paced = !QGuiApplication::platformName().startsWith(QLatin1String("wayland"));
            if (!paced && token) host->update(0, 0, 1, 1);
            QEvent flush(QEvent::UpdateRequest);
            QCoreApplication::sendEvent(host, &flush);
            return true;
        }
        if (event->type() == QEvent::Expose && token && window && window->isExposed()) ask();
        return false;
    }
};
static std::map<QWindow*, QPointer<DayFramePump>> g_frame_pumps;
void day_qt_request_frame(void *host, unsigned long long token, void (*cb)(unsigned long long, double)) {
    auto *widget = static_cast<QWidget*>(host)->window();
    widget->winId(); // ensure a native handle even while the first page is being built
    auto *window = widget->windowHandle();
    if (!window) return;
    auto &pump = g_frame_pumps[window];
    if (!pump) {
        pump = new DayFramePump(window);
        QObject::connect(window, &QObject::destroyed, qApp, [window]() { g_frame_pumps.erase(window); });
    }
    pump->host = widget;
    pump->token = token;
    pump->callback = cb;
    pump->ask();
}
void day_qt_cancel_frame(unsigned long long token) {
    for (auto const &entry : g_frame_pumps) {
        auto pump = entry.second;
        if (pump && pump->token == token) pump->token = 0;
    }
}

// `scale` > 0 renders at that many pixels per point (a scripted run's stated capture scale,
// Day.toml [screenshots]); 0 keeps the widget's own device pixel ratio. The scaled path is what
// grab() does internally, with the ratio chosen rather than read off the screen, so a capture
// under a 1x xvfb measures the same pixels as one on a HiDPI display.
int day_qt_snapshot_png(void *widget, const char *path, double scale) {
    auto *w = static_cast<QWidget *>(widget);
    QPixmap pm;
    if (scale > 0.0) {
        pm = QPixmap((QSizeF(w->size()) * scale).toSize());
        pm.setDevicePixelRatio(scale);
        pm.fill(Qt::transparent);
        w->render(&pm);
    } else {
        pm = w->grab();
    }
    return pm.save(QString::fromUtf8(path), "PNG") ? 0 : 1;
}

// --- imperative presentation (docs/dialogs.md) ---
struct DayPresent { QDialog *dialog; std::vector<QAbstractButton *> buttons; };
static std::map<uint64_t, DayPresent> g_presents;
static void (*g_present_cb)(uint64_t, int, long long, const char *) = nullptr;

void day_qt_set_present_cb(void (*cb)(uint64_t, int, long long, const char *)) {
    g_present_cb = cb;
}

void day_qt_present_dialog(uint64_t req, const char *title, const char *message,
                           const char *buttons_joined, const char *roles_joined, void *parent) {
    auto *box = new QMessageBox(static_cast<QWidget *>(parent));
    box->setWindowTitle(QString::fromUtf8(title));
    box->setText(QString::fromUtf8(title));
    if (message && *message) box->setInformativeText(QString::fromUtf8(message));
    QStringList labels =
        QString::fromUtf8(buttons_joined).split(QChar(0x1f), Qt::SkipEmptyParts);
    QStringList roles = QString::fromUtf8(roles_joined).split(QChar(','), Qt::SkipEmptyParts);
    std::vector<QAbstractButton *> btns;
    for (int i = 0; i < labels.size(); i++) {
        int role = (i < roles.size()) ? roles[i].toInt() : 0;
        QMessageBox::ButtonRole r = QMessageBox::AcceptRole;
        if (role == 1) r = QMessageBox::RejectRole;
        else if (role == 2) r = QMessageBox::DestructiveRole;
        btns.push_back(box->addButton(labels[i], r));
    }
    g_presents[req] = {box, btns};
    QObject::connect(box, &QMessageBox::finished, [req, box](int) {
        auto it = g_presents.find(req);
        if (it == g_presents.end()) return;
        QAbstractButton *clicked = box->clickedButton();
        int idx = -1;
        for (size_t i = 0; i < it->second.buttons.size(); i++)
            if (it->second.buttons[i] == clicked) idx = (int)i;
        g_presents.erase(it);
        if (g_present_cb) {
            if (idx >= 0) g_present_cb(req, 1, idx, "");
            else g_present_cb(req, 0, 0, "");
        }
        box->deleteLater();
    });
    box->open();
}

void day_qt_present_prompt(uint64_t req, const char *title, const char *message,
                           const char *placeholder, const char *initial, const char *ok,
                           const char *cancel, void *parent) {
    auto *dlg = new QInputDialog(static_cast<QWidget *>(parent));
    dlg->setWindowTitle(QString::fromUtf8(title));
    dlg->setLabelText(QString::fromUtf8((message && *message) ? message : title));
    dlg->setTextValue(QString::fromUtf8(initial));
    dlg->setOkButtonText(QString::fromUtf8(ok));
    dlg->setCancelButtonText(QString::fromUtf8(cancel));
    dlg->setInputMode(QInputDialog::TextInput);
    (void)placeholder; // QInputDialog does not expose the line edit's placeholder portably
    g_presents[req] = {dlg, {}};
    QObject::connect(dlg, &QInputDialog::finished, [req, dlg](int result) {
        g_presents.erase(req);
        if (g_present_cb) {
            if (result == QDialog::Accepted) {
                QByteArray utf8 = dlg->textValue().toUtf8();
                g_present_cb(req, 2, 0, utf8.constData());
            } else {
                g_present_cb(req, 0, 0, "");
            }
        }
        dlg->deleteLater();
    });
    dlg->open();
}

// Convert Day's flattened filter string ("Name|ext1,ext2" joined by 0x1f) into a Qt name filter
// ("Name (*.ext1 *.ext2);;…"). Empty input → no filter.
static QString day_qt_name_filters(const char *filters_joined) {
    QString all = QString::fromUtf8(filters_joined);
    if (all.isEmpty()) return QString();
    QStringList out;
    for (const QString &f : all.split(QChar(0x1f), Qt::SkipEmptyParts)) {
        int bar = f.indexOf('|');
        QString name = bar >= 0 ? f.left(bar) : f;
        QString exts = bar >= 0 ? f.mid(bar + 1) : QString();
        QStringList globs;
        for (const QString &e : exts.split(',', Qt::SkipEmptyParts)) globs << ("*." + e);
        if (globs.isEmpty()) globs << "*";
        out << (name + " (" + globs.join(' ') + ")");
    }
    return out.join(";;");
}

// Report a file dialog result: tag 3 (files) with every chosen path joined by the unit
// separator (the `PresentResult::Files` wire form), or tag 0 (dismissed).
static void day_qt_finish_file(uint64_t req, QFileDialog *dlg, int result) {
    g_presents.erase(req);
    if (g_present_cb) {
        QStringList sel = dlg->selectedFiles();
        if (result == QDialog::Accepted && !sel.isEmpty()) {
            QByteArray paths = sel.join(QChar(0x1f)).toUtf8();
            g_present_cb(req, 3, 0, paths.constData());
        } else {
            g_present_cb(req, 0, 0, "");
        }
    }
    dlg->deleteLater();
}

void day_qt_present_file_open(uint64_t req, const char *title, const char *filters_joined,
                              int multiple, void *parent) {
    auto *dlg = new QFileDialog(static_cast<QWidget *>(parent), QString::fromUtf8(title));
    dlg->setFileMode(multiple ? QFileDialog::ExistingFiles : QFileDialog::ExistingFile);
    dlg->setAcceptMode(QFileDialog::AcceptOpen);
    QString nf = day_qt_name_filters(filters_joined);
    if (!nf.isEmpty()) dlg->setNameFilter(nf);
    g_presents[req] = {dlg, {}};
    QObject::connect(dlg, &QFileDialog::finished,
                     [req, dlg](int result) { day_qt_finish_file(req, dlg, result); });
    dlg->open();
}

// The folder chooser: a QFileDialog in Directory mode (the platform's own directory dialog
// where Qt has one). Its one selected path crosses back like a file (docs/files.md).
void day_qt_present_folder_open(uint64_t req, const char *title, void *parent) {
    auto *dlg = new QFileDialog(static_cast<QWidget *>(parent), QString::fromUtf8(title));
    dlg->setFileMode(QFileDialog::Directory);
    dlg->setOption(QFileDialog::ShowDirsOnly, true);
    dlg->setAcceptMode(QFileDialog::AcceptOpen);
    g_presents[req] = {dlg, {}};
    QObject::connect(dlg, &QFileDialog::finished,
                     [req, dlg](int result) { day_qt_finish_file(req, dlg, result); });
    dlg->open();
}

void day_qt_present_file_save(uint64_t req, const char *title, const char *suggested,
                              const char *filters_joined, void *parent) {
    auto *dlg = new QFileDialog(static_cast<QWidget *>(parent), QString::fromUtf8(title));
    dlg->setFileMode(QFileDialog::AnyFile);
    dlg->setAcceptMode(QFileDialog::AcceptSave);
    if (suggested && *suggested) dlg->selectFile(QString::fromUtf8(suggested));
    QString nf = day_qt_name_filters(filters_joined);
    if (!nf.isEmpty()) dlg->setNameFilter(nf);
    g_presents[req] = {dlg, {}};
    QObject::connect(dlg, &QFileDialog::finished,
                     [req, dlg](int result) { day_qt_finish_file(req, dlg, result); });
    dlg->open();
}

void day_qt_dismiss_present(uint64_t req) {
    auto it = g_presents.find(req);
    if (it != g_presents.end()) it->second.dialog->reject();
}

} // extern "C"

// --- canvas + image (day M8) ---
#include <QPaintEvent>
#include <QPainter>
#include <QLinearGradient>
#include <QRadialGradient>
#include <QPolygonF>
#include <QVector>

extern "C" {

// ---- canvas fonts (docs/fonts.md) ---------------------------------------------------------

/// The QFont canvas text draws and measures with: the requested family (else `base`, the
/// painter's — i.e. the application — font), a CSS weight (Qt 6 weights are 100 … 900), a
/// slant, and an absolute point size.
/// Decoded bitmaps (docs/images.md), keyed by the id day-core minted.
///
/// A `QImage` rather than a `QPixmap`: it is what `QImage::save` re-encodes from, it answers the
/// alpha question directly, and it is independent of any window's graphics context. Declared
/// ahead of the canvas widget so the image op can reach it.
static QHash<quint64, QImage> &day_qt_bitmaps() {
    static QHash<quint64, QImage> map;
    return map;
}

static QFont day_qt_canvas_font(const QFont &base, double size, int weight, bool italic,
                                const QString &family) {
    QFont font = family.isEmpty() ? base : QFont(family);
    if (weight > 0) font.setWeight(QFont::Weight(std::clamp(weight, 100, 900)));
    font.setItalic(italic);
    font.setPointSizeF(size);
    return font;
}

extern "C" {

/// Every family QFontDatabase knows, with its styles, in Day's list format (U+001E between
/// families, U+001F between fields: family, then (style, CSS weight, italic 0/1) per face).
/// Heap-allocated: release with `day_qt_string_free`.
char *day_qt_font_families(void) {
    QString out;
    const QChar fs(0x1f), rs(0x1e);
    bool first = true;
    for (const QString &family : QFontDatabase::families()) {
        if (family.isEmpty() || family.startsWith(QLatin1Char('.'))) continue;
        if (!first) out += rs;
        first = false;
        out += QString(family).replace(fs, QLatin1Char(' ')).replace(rs, QLatin1Char(' '));
        for (const QString &style : QFontDatabase::styles(family)) {
            out += fs;
            out += QString(style).replace(fs, QLatin1Char(' ')).replace(rs, QLatin1Char(' '));
            out += fs;
            out += QString::number(QFontDatabase::weight(family, style));
            out += fs;
            out += QFontDatabase::italic(family, style) ? QLatin1String("1") : QLatin1String("0");
        }
    }
    const QByteArray bytes = out.toUtf8();
    return strdup(bytes.constData());
}

/// Release a string returned by `day_qt_font_families`. Safe to call with null.
void day_qt_string_free(char *p) { free(p); }

/// Measure one line of canvas text with the font `day_qt_canvas_font` resolves: `out` receives
/// the advance width, the line height (ascent + descent) and the ascent, in points.
// out: advance, line height, ascent, cap height, then the INK box relative to the line box's
// top-leading corner (x, y, w, h) — eight slots (docs/fonts.md).
void day_qt_measure_text(const char *text, double size, int weight, int italic,
                         const char *family, double *out) {
    const QFont font = day_qt_canvas_font(QApplication::font(), size, weight, italic != 0,
                                          QString::fromUtf8(family ? family : ""));
    const QFontMetricsF fm(font);
    const QString s = QString::fromUtf8(text ? text : "");
    out[0] = fm.horizontalAdvance(s);
    out[1] = fm.height();
    out[2] = fm.ascent();
    out[3] = fm.capHeight();
    // tightBoundingRect is baseline-relative with y DOWN (top negative); the line box's top is
    // one ascent above the baseline.
    const QRectF ink = fm.tightBoundingRect(s);
    out[4] = ink.x();
    out[5] = ink.y() + fm.ascent();
    out[6] = ink.width();
    out[7] = ink.height();
}

} // extern "C"

// The outer block gives everything C linkage, which a template cannot have.
extern "C++" {

// ---- the canvas painter (docs/canvas.md) ----------------------------------------------------

// A cache that forgets what has not been asked for lately. Entries live in two generations: a
// look-up moves an entry to the young one, and when that has grown to `limit` it becomes the
// old one, taking the place of everything not used since the last time.
template <typename K, typename V>
class DayGenerations {
    QHash<K, V> young, old;
    qint64 size = 0;
    const qint64 limit;

public:
    explicit DayGenerations(qint64 most) : limit(most) {}
    // The entry for `key`, or the one `make` gives. `cost` is an entry's share of the limit.
    template <typename Make, typename Cost>
    V get(const K &key, Make make, Cost cost) {
        const auto hit = young.constFind(key);
        if (hit != young.constEnd()) return *hit;
        const auto kept = old.constFind(key);
        const V v = kept != old.constEnd() ? *kept : make();
        if (size >= limit) {
            old = young;
            young.clear();
            size = 0;
        }
        size += cost(v);
        young.insert(key, v);
        return v;
    }
    void clear() {
        young.clear();
        old.clear();
        size = 0;
    }
    template <typename Gone>
    void forget(Gone gone) {
        for (QHash<K, V> *map : {&young, &old})
            for (auto it = map->begin(); it != map->end();)
                it = gone(it.key()) ? map->erase(it) : ++it;
    }
};

// Paths by the encoder's content key (day_spec::geometry_key), so an entry can never go stale.
// A canvas keeps them from one drawing to the next: what usually changes is where a path is
// drawn. QPainterPath is copy-on-write and carries what Qt derived from it, so both are kept.
using DayCanvasPaths = DayGenerations<qint64, QPainterPath>;

// What the rarer operations hold beside their numbers.
struct DayCanvasExtra {
    QString text, family;             // a line of text and its font
    int weight = 0;
    bool italic = false;
    QRectF source;                    // the part of an image, in its own pixels
    bool part = false;
    QVector<QPointF> at;              // where a stamp's copies go
};

// A layer: how it is finished, and what decoding found out about what it holds.
struct DayCanvasLayer {
    double opacity = 1, blur = 0;
    bool mask = false, recolor = false;
    float colors[20] = {};
    int end = 0;                      // its Restore, or the end of the list
    QRectF ink;                       // where it can show, in points of the canvas
    int marks = 0;                    // how many things it paints
    bool pixels = false;              // it combines with its own pixels, so it needs some
};

// One operation with everything the records before it said about it: a gradient, a stroke
// style, a font, an image's part and a stamp's places have all been folded in.
struct DayCanvasOp {
    int kind = 0;                     // day_spec::OpCode; see `day_qt_canvas_decode`
    double a = 0, b = 0, c = 0, d = 0, e = 0, f = 0, g = 0;
    QColor color;
    QPen pen;
    QBrush brush;
    QPainterPath path;
    int extra = -1, layer = -1;
    QRectF rect() const { return QRectF(a, b, c, d); }
};

// A drawing, decoded once when it arrives and painted as often as the window asks.
struct DayCanvasList {
    QVector<DayCanvasOp> ops;
    QVector<DayCanvasExtra> extras;
    QVector<DayCanvasLayer> layers;
    // The drawing as a whole, for one that has to be composed apart from what is behind it: it
    // blends or masks outside any layer of its own.
    DayCanvasLayer whole;
    bool apart = false;
};

// The texts channel, one entry at a time: UTF-8 joined with U+001F, positional.
class DayCanvasTexts {
    const char *at;

public:
    explicit DayCanvasTexts(const char *joined) : at(joined) {}
    QByteArray next() {
        if (!at) return QByteArray();
        const char *end = strchr(at, 0x1f);
        const QByteArray out = end ? QByteArray(at, end - at) : QByteArray(at);
        at = end ? end + 1 : nullptr;
        return out;
    }
    QVector<double> numbers() {
        QVector<double> out;
        for (const QByteArray &v : next().split(' '))
            if (!v.isEmpty()) out << v.toDouble();
        return out;
    }
};

// The boxes and pictures a layer or a shadow may take: past this many pixels, none.
static const qint64 DAY_CANVAS_PIXELS = qint64(64) * 1024 * 1024;

// How far a stroke can reach from its line: half its width, or the longest miter, or a square
// cap's corner.
static double day_qt_pen_reach(const QPen &pen, bool corners) {
    const double miter = corners && pen.joinStyle() == Qt::MiterJoin ? pen.miterLimit() : 1.0;
    return pen.widthF() / 2.0 * qMax(miter, 1.4142135623730951);
}

static bool day_qt_is_stroke(int kind) {
    return kind == 1 || kind == 4 || kind == 6 || kind == 13 || kind == 16;
}

// The font a line of canvas text is drawn and measured with; `scale` is 1 wherever the device
// resolves points at the screen's DPI.
// Whether `text` may hold an emoji (day_spec::may_hold_emoji). Each of those outside the basic
// plane is a pair of surrogates, as are rarer letters, which cost nothing but the longer way.
static bool day_qt_may_hold_emoji(const QString &text) {
    for (const QChar c : text) {
        const ushort u = c.unicode();
        if (c.isSurrogate() || u == 0xa9 || u == 0xae || (u >= 0x203c && u <= 0x2bff) || u == 0x3030
            || u == 0x303d || u == 0x3297 || u == 0x3299 || u == 0xfe0f)
            return true;
    }
    return false;
}

static QFont day_qt_line_font(const DayCanvasOp &op, const DayCanvasExtra &x, double scale) {
    return day_qt_canvas_font(QApplication::font(), op.e * scale, x.weight, x.italic, x.family);
}

// From a line box's anchor to its top left corner, as TextAnchor::offset in day-spec.
static QPointF day_qt_anchor_offset(int anchor, double width, double height, double ascent) {
    const int h = anchor / 4, v = anchor % 4;
    return QPointF(h == 1 ? -width / 2.0 : h == 2 ? -width : 0.0,
                   v == 1 ? -height / 2.0 : v == 2 ? -ascent : v == 3 ? -height : 0.0);
}

// Where one operation can put ink, in the coordinates it is given in. Too large costs time and
// too small would cut a shadow or a layer, so it is generous.
static QRectF day_qt_op_ink(const DayCanvasList &list, const DayCanvasOp &op) {
    QRectF box;
    double grow = 1.0;
    switch (op.kind) {
        case 0: case 1: case 2: case 3: case 4: case 13: case 22: case 27:
            box = op.rect().normalized();
            break;
        case 6: box = QRectF(QPointF(op.a, op.b), QPointF(op.c, op.d)).normalized(); break;
        case 7: {
            const DayCanvasExtra &x = list.extras[op.extra];
            const QFontMetricsF fm(day_qt_line_font(op, x, 1.0));
            const double w = fm.horizontalAdvance(x.text);
            box = QRectF(QPointF(op.a, op.b) + day_qt_anchor_offset((int)op.f, w, fm.height(), fm.ascent()),
                         QSizeF(w, fm.height()));
            // A line box is not an ink box: slanted and swashed glyphs overhang it.
            grow = fm.height();
            break;
        }
        case 15: case 16: box = op.path.controlPointRect(); break;
        default: return QRectF();
    }
    if (day_qt_is_stroke(op.kind)) grow += day_qt_pen_reach(op.pen, op.kind == 16);
    box.adjust(-grow, -grow, grow, grow);
    if (op.kind == 7 || op.extra < 0 || list.extras[op.extra].at.isEmpty()) return box;
    QRectF all;
    for (const QPointF &p : list.extras[op.extra].at) all |= box.translated(p);
    return all;
}

// Fill in what the painter wants to know before it opens a layer: where the layer ends, where
// it shows, how much it holds, and whether it combines with its own pixels.
static void day_qt_canvas_survey(DayCanvasList &list) {
    struct Reach {
        QTransform ctm;
        QRectF clip = QRectF(-1e7, -1e7, 2e7, 2e7);
        DayShadow shadow;
        int layer = -1;
        // A mark that fills `e`, in points of the canvas, shadow included.
        QRectF shows(const QRectF &e) const {
            if (!shadow.on()) return e & clip;
            const double r = shadow.reach();
            return (e | e.translated(shadow.dx, shadow.dy).adjusted(-r, -r, r, r)) & clip;
        }
    };
    Reach now;
    QVector<Reach> saved;
    // The layer each save opened, or -1 for a plain one.
    QVector<int> opened;
    list.whole.end = (int)list.ops.size();
    for (int i = 0; i < list.ops.size(); i++) {
        const DayCanvasOp &op = list.ops[i];
        auto inside = [&]() -> DayCanvasLayer & { return now.layer < 0 ? list.whole : list.layers[now.layer]; };
        auto pixels = [&]() {
            inside().pixels = true;
            if (now.layer < 0) list.apart = true;
        };
        switch (op.kind) {
            case 8: saved << now; opened << -1; break;
            case 26:
                if (list.layers[op.layer].mask) pixels();
                saved << now;
                opened << op.layer;
                now.layer = op.layer;
                now.shadow = DayShadow();
                break;
            case 9: {
                if (saved.isEmpty()) break;
                now = saved.takeLast();
                const int was = opened.takeLast();
                if (was < 0) break;
                DayCanvasLayer &done = list.layers[was];
                done.end = i;
                // A mask only takes away.
                if (done.mask) break;
                const double r = std::ceil(done.blur * 1.5);
                inside().ink |= now.shows(done.ink.adjusted(-r, -r, r, r));
                inside().marks += now.shadow.on() ? 2 : 1;
                break;
            }
            case 10: now.ctm = QTransform(op.a, op.b, op.c, op.d, op.e, op.f) * now.ctm; break;
            case 17: now.clip &= now.ctm.mapRect(op.f == 0 ? op.rect() : op.path.controlPointRect()); break;
            case 24: now.shadow = DayShadow{op.color, op.c, op.a, op.b}; break;
            case 25: if (op.a != 0) pixels(); break;
            default: {
                inside().ink |= now.shows(now.ctm.mapRect(day_qt_op_ink(list, op)));
                const int copies = op.extra < 0 ? 1 : qMax(1, (int)list.extras[op.extra].at.size());
                inside().marks += now.shadow.on() ? 2 * copies : copies;
            }
        }
    }
    // A layer nothing closed runs to the end of the list.
    while (!opened.isEmpty()) {
        now = saved.takeLast();
        const int open = opened.takeLast();
        if (open < 0) continue;
        list.layers[open].end = (int)list.ops.size();
        DayCanvasLayer &outer = now.layer < 0 ? list.whole : list.layers[now.layer];
        outer.ink |= now.shows(list.layers[open].ink);
        outer.marks += 2;
    }
}

// A gradient over `bounds` as a brush, its conic form as a picture for a document, which has no
// conical fill: three pixels to the point.
static QBrush day_qt_canvas_brush(int kind, const double at[4], const QGradientStops &stops,
                                  const QRectF &bounds, bool vector) {
    const QBrush brush = day_qt_gradient_brush(kind, at[0], at[1], at[2], at[3], stops, bounds);
    if (kind != 2 || !vector) return brush;
    const double k = 3.0;
    const QSize px((int)std::ceil(bounds.width() * k), (int)std::ceil(bounds.height() * k));
    if (px.isEmpty() || px.width() > 4096 || px.height() > 4096) return QBrush(stops.first().second);
    QImage picture(px, QImage::Format_ARGB32_Premultiplied);
    picture.fill(Qt::transparent);
    {
        QPainter q(&picture);
        q.scale(k, k);
        q.translate(-bounds.topLeft());
        q.fillRect(bounds, brush);
    }
    QBrush textured(picture);
    textured.setTransform(QTransform::fromTranslate(bounds.x(), bounds.y()).scale(1.0 / k, 1.0 / k));
    return textured;
}

/// Decode an op list (day_spec::encode_ops_with_geometry): nine numbers to a record, the texts
/// joined with U+001F, and the points of every path and polygon as numbers. `paths` keeps paths
/// across drawings, or is null. The kinds that come out are the ones day-spec sends, but that an
/// arc and a polygon have become paths (15 and 16), and the records that only describe the next
/// one (14, 18 to 21, 23) are gone, folded into it. They come in any order and all of them count.
static DayCanvasList day_qt_canvas_decode(const double *nums, int n, const char *joined,
                                          const double *points, int count, DayCanvasPaths *paths,
                                          bool vector) {
    DayCanvasList list;
    if (!nums || n < 9) return list;
    list.ops.reserve(n / 9);
    DayCanvasTexts texts(joined);
    // What the records so far say about the next operation.
    int gradient = -1;
    double place[4] = {0, 0, 0, 0};
    QGradientStops stops;
    bool styled = false;
    int cap = 0, join = 0;
    double miter = 10.0, phase = 0.0;
    QVector<double> dash;
    DayCanvasExtra extra;
    bool hasExtra = false;
    int copies = 0;
    // The last flat brush and pen, for the runs of one color most drawings are made of.
    QBrush flat(Qt::black);
    QPen line;
    bool lineSet = false;
    // The run of the geometry channel a record names, or nothing if it is out of bounds.
    auto run = [&](double from, double many, int &size) -> const double * {
        size = 0;
        if (!points || !(from >= 0) || !(many > 0) || from + many > count) return nullptr;
        size = (int)many;
        return points + (qptrdiff)from;
    };
    // The path of a record whose key, offset and count are in slots a, b and c.
    auto pathOf = [&](const double *r, bool polygon, bool evenOdd) {
        int size = 0;
        const double *v = run(r[2], r[3], size);
        auto build = [&]() {
            QPainterPath path;
            path.setFillRule(evenOdd ? Qt::OddEvenFill : Qt::WindingFill);
            if (polygon) {
                path.reserve(size / 2 + 1);
                for (int i = 0; i + 1 < size; i += 2) {
                    if (i == 0) path.moveTo(v[0], v[1]);
                    else path.lineTo(v[i], v[i + 1]);
                }
                if (size >= 2) path.closeSubpath();
                return path;
            }
            path.reserve(size / 3 + 1);
            // day_spec::path_numbers: a command, then its points.
            static const int takes[5] = {2, 2, 4, 6, 0};
            for (int i = 0; i < size;) {
                const int cmd = (int)v[i++];
                if (cmd < 0 || cmd > 4 || i + takes[cmd] > size) break;
                switch (cmd) {
                    case 0: path.moveTo(v[i], v[i + 1]); break;
                    case 1: path.lineTo(v[i], v[i + 1]); break;
                    case 2: path.quadTo(v[i], v[i + 1], v[i + 2], v[i + 3]); break;
                    case 3: path.cubicTo(v[i], v[i + 1], v[i + 2], v[i + 3], v[i + 4], v[i + 5]); break;
                    default: path.closeSubpath(); break;
                }
                i += takes[cmd];
            }
            return path;
        };
        const qint64 key = (qint64)r[1];
        if (key == 0 || !paths) return build();
        return paths->get(key, build, [](const QPainterPath &p) { return (qint64)p.elementCount() + 8; });
    };
    bool layered = false;
    for (int i = 0; i + 8 < n; i += 9) {
        const double *r = nums + i;
        const int k = (int)r[0];
        const unsigned bits = (unsigned)r[8];
        const QColor color((bits >> 16) & 0xff, (bits >> 8) & 0xff, bits & 0xff, (bits >> 24) & 0xff);
        switch (k) {
            case 14: { // set-gradient (f = type): stops ride the texts channel as "offset,aarrggbb …"
                stops.clear();
                for (const QByteArray &pair : texts.next().split(' ')) {
                    const int comma = (int)pair.indexOf(',');
                    if (comma <= 0) continue;
                    const unsigned c = pair.mid(comma + 1).toUInt(nullptr, 16);
                    stops << QGradientStop(pair.left(comma).toDouble(),
                                           QColor((c >> 16) & 0xff, (c >> 8) & 0xff, c & 0xff, (c >> 24) & 0xff));
                }
                gradient = stops.isEmpty() ? -1 : (int)r[6];
                for (int j = 0; j < 4; j++) place[j] = r[1 + j];
                continue;
            }
            case 18: // stroke style: a cap, b join, c miter, d phase; the dashes in texts
                styled = true;
                cap = (int)r[1]; join = (int)r[2]; miter = r[3]; phase = r[4];
                dash = texts.numbers();
                continue;
            case 19: // font: a weight (0 default), b italic; the family in texts
                extra.weight = (int)r[1];
                extra.italic = r[2] > 0.5;
                extra.family = QString::fromUtf8(texts.next());
                hasExtra = true;
                continue;
            case 20: // stamp: a = how many places follow
                extra.at.clear();
                copies = qMax(0, (int)r[1]);
                extra.at.reserve(qMin(copies, n / 9 * 4));
                hasExtra = true;
                continue;
            case 21:
                // Four points per record, the last one's y in the color's slot. The last record of
                // a run is padded with zeros, so the header's count says where the real ones stop.
                for (int j = 0; j < 4 && extra.at.size() < copies; j++)
                    extra.at << QPointF(r[1 + 2 * j], r[2 + 2 * j]);
                continue;
            case 23: // image source: a,b origin · c,d size, in the image's pixels
                extra.source = QRectF(r[1], r[2], r[3], r[4]);
                extra.part = true;
                hasExtra = true;
                continue;
            default: break;
        }
        DayCanvasOp op;
        op.kind = k;
        op.a = r[1]; op.b = r[2]; op.c = r[3]; op.d = r[4]; op.e = r[5]; op.f = r[6]; op.g = r[7];
        QRectF bounds = op.rect();
        // Qt limits a corner's two radii separately, which makes an ellipse of a radius past half
        // the short side; everywhere else that is a capsule.
        if (k == 2 || k == 13 || (k == 17 && op.f == 1))
            op.e = qBound(0.0, op.e, qMin(qAbs(op.c), qAbs(op.d)) / 2.0);
        bool fills = false, strokes = false, known = true;
        switch (k) {
            case 0: case 2: case 3: fills = true; break;
            case 1: case 4: case 13: strokes = true; break;
            case 5: // arc: Day's angles run clockwise, Qt's the other way
                op.kind = 16;
                op.path.arcMoveTo(bounds, -op.e);
                op.path.arcTo(bounds, -op.e, -op.f);
                strokes = true;
                break;
            case 6:
                bounds = QRectF(QPointF(op.a, op.b), QPointF(op.c, op.d)).normalized();
                strokes = true;
                break;
            case 7:
                extra.text = QString::fromUtf8(texts.next());
                op.color = color;
                hasExtra = true;
                break;
            case 11: case 12: case 15: case 16:
                texts.next();
                op.path = pathOf(r, k <= 12, k == 15 && r[6] == 1);
                op.kind = k == 11 || k == 15 ? 15 : 16;
                bounds = op.path.boundingRect();
                fills = op.kind == 15;
                strokes = !fills;
                break;
            case 17: // clip: f names the shape, a..d geometry, e radius or fill rule
                if (op.f == 3 || op.f == 4) {
                    texts.next();
                    op.path = pathOf(r, op.f == 4, op.f == 3 && op.e == 1);
                } else if (op.f == 1) {
                    op.path.addRoundedRect(bounds, op.e, op.e);
                } else if (op.f == 2) {
                    op.path.addEllipse(bounds);
                }
                break;
            case 24: // set-shadow: a,b offset · c blur · the color slot; clear = no shadow
                op.color = color;
                op.c = qMax(0.0, op.c);
                break;
            case 26: { // layer: a opacity · b blur · c mask · d a matrix in texts
                DayCanvasLayer layer;
                layer.opacity = qBound(0.0, op.a, 1.0);
                layer.blur = qMax(0.0, op.b);
                layer.mask = op.c > 0.5;
                const QVector<double> m = texts.numbers();
                layer.recolor = m.size() == 20;
                for (int j = 0; layer.recolor && j < 20; j++) layer.colors[j] = (float)m[j];
                op.layer = (int)list.layers.size();
                list.layers << layer;
                layered = true;
                break;
            }
            case 25: layered |= op.a != 0; break;
            case 8: case 9: case 10: case 22: case 27: break;
            default: known = false; break;
        }
        if (fills || strokes) {
            QBrush ink;
            if (gradient >= 0) {
                ink = day_qt_canvas_brush(gradient, place, stops, bounds, vector);
            } else {
                if (flat.color() != color) flat = QBrush(color);
                ink = flat;
            }
            if (fills) {
                op.brush = ink;
            } else if (lineSet && !styled && gradient < 0 && line.widthF() == r[7] && line.color() == color) {
                op.pen = line;
            } else {
                // Day's defaults, a butt cap and a miter join, are not Qt's.
                QPen pen(ink, r[7]);
                pen.setCapStyle(!styled || cap == 0 ? Qt::FlatCap : cap == 1 ? Qt::RoundCap : Qt::SquareCap);
                pen.setJoinStyle(!styled || join == 0 ? Qt::MiterJoin : join == 1 ? Qt::RoundJoin : Qt::BevelJoin);
                pen.setMiterLimit(styled ? miter : 10.0);
                double total = 0, least = 0;
                for (double v : dash) { total += v; least = qMin(least, v); }
                if (styled && total > 0 && least >= 0) {
                    // Qt's dash pattern is in pen widths, and wants an even count: an odd one
                    // runs through twice, dashes and gaps changing places.
                    const double unit = r[7] > 0.0 ? r[7] : 1.0;
                    QList<qreal> pattern;
                    for (int turn = 0; turn < 1 + dash.size() % 2; turn++)
                        for (double v : dash) pattern << v / unit;
                    pen.setDashPattern(pattern);
                    pen.setDashOffset(phase / unit);
                }
                op.pen = pen;
                lineSet = !styled && gradient < 0;
                if (lineSet) line = pen;
            }
        }
        const bool draws = fills || strokes || k == 7 || k == 22 || k == 27;
        if (draws && hasExtra) {
            op.extra = (int)list.extras.size();
            list.extras << extra;
        }
        if (known) list.ops << op;
        // All of it belonged to this one operation, whichever kind that was.
        gradient = -1;
        styled = false;
        dash.clear();
        if (hasExtra) extra = DayCanvasExtra();
        hasExtra = false;
    }
    if (layered) day_qt_canvas_survey(list);
    return list;
}

// A line of canvas text laid out, with the box its anchor refers to.
struct DayCanvasLine {
    QFont font;
    QStaticText text;
    double width = 0, height = 0, ascent = 0;
};

// The lines laid out lately, by text, font and the DPI points are resolved at: shaping a line
// costs several times what drawing it does, and a label that moves is the same line.
static DayCanvasLine day_qt_canvas_line(const DayCanvasOp &op, const DayCanvasExtra &x, QPaintDevice *device) {
    using Key = std::pair<std::pair<QString, QString>, std::pair<double, int>>;
    // Never freed: fonts must not outlive the application object, which goes before statics do.
    static auto &lines = *new DayGenerations<Key, DayCanvasLine>(2048);
    static QFont &ui = *new QFont;
    const QFont now = QApplication::font();
    if (ui != now) {
        ui = now;
        lines.clear();
    }
    const int dpi = device ? device->logicalDpiY() : 0;
    const Key key{{x.text, x.family}, {op.e, dpi * 2048 + x.weight * 2 + (x.italic ? 1 : 0)}};
    return lines.get(key, [&]() {
        DayCanvasLine line;
        line.font = day_qt_line_font(op, x, 1.0);
        const QFontMetricsF fm = device ? QFontMetricsF(line.font, device) : QFontMetricsF(line.font);
        line.width = fm.horizontalAdvance(x.text);
        line.height = fm.height();
        line.ascent = fm.ascent();
        line.text.setTextFormat(Qt::PlainText);
        // One line, whatever it holds.
        line.text.setText(QString(x.text).replace(QLatin1Char('\n'), QLatin1Char(' ')));
        return line;
    }, [](const DayCanvasLine &) { return 1; });
}

// A copy of part of a bitmap at one size in pixels.
struct DayCopyKey {
    quint64 id;
    QRect part;
    QSize size;
    bool operator==(const DayCopyKey &o) const { return id == o.id && part == o.part && size == o.size; }
    friend size_t qHash(const DayCopyKey &k, size_t seed = 0) {
        return qHashMulti(seed, k.id, k.part.x(), k.part.y(), k.part.width(), k.part.height(),
                          k.size.width(), k.size.height());
    }
};
static DayGenerations<DayCopyKey, QImage> &day_qt_canvas_copies() {
    // 32 MB to a generation.
    static DayGenerations<DayCopyKey, QImage> copies(qint64(32) << 20);
    return copies;
}

// The part of a bitmap scaled to `size`, in the one pixel format QPainter draws without
// converting. Scaling down well means averaging, so a sprite drawn a hundred times, or on every
// frame, is averaged once and then laid down pixel for pixel.
static QImage day_qt_scaled_copy(quint64 id, const QImage &from, const QRect &part, const QSize &size) {
    return day_qt_canvas_copies().get(DayCopyKey{id, part, size}, [&]() {
        QImage copy = part == from.rect() ? from : from.copy(part);
        copy.setDevicePixelRatio(1.0);
        copy = std::move(copy).convertToFormat(QImage::Format_ARGB32_Premultiplied);
        return copy.size() == size ? copy
                                   : copy.scaled(size, Qt::IgnoreAspectRatio, Qt::SmoothTransformation);
    }, [](const QImage &copy) { return (qint64)copy.sizeInBytes(); });
}

// Recolor premultiplied pixels by a 4 × 5 matrix over straight color, clamped
// (day_spec::ColorMatrix::apply_premultiplied).
static void day_qt_recolor(QImage &picture, const float m[20]) {
    for (int y = 0; y < picture.height(); y++) {
        QRgb *row = reinterpret_cast<QRgb *>(picture.scanLine(y));
        for (int x = 0; x < picture.width(); x++) {
            const QRgb px = row[x];
            const float a = float(qAlpha(px));
            // Nothing drawn here, and nothing the matrix adds of its own.
            if (a == 0 && m[19] <= 0) continue;
            const float k = a > 0 ? 1.0f / a : 0.0f;
            const float in[4] = {qRed(px) * k, qGreen(px) * k, qBlue(px) * k, a / 255.0f};
            float out[4];
            for (int i = 0; i < 4; i++) {
                const float *w = m + i * 5;
                out[i] = qBound(0.0f, w[0] * in[0] + w[1] * in[1] + w[2] * in[2] + w[3] * in[3] + w[4], 1.0f);
            }
            const float t = out[3] * 255.0f;
            row[x] = qRgba(int(out[0] * t + 0.5f), int(out[1] * t + 0.5f), int(out[2] * t + 0.5f), int(t + 0.5f));
        }
    }
}

// Paints a decoded list, or one layer of it. The widget, the offscreen bitmap and every PDF page
// go through this one class, so an export matches the screen.
class DayCanvasPainter {
    QPainter &p;
    const DayCanvasList &list;
    // From points of the canvas to `p`'s own space. The offset and the blur of a shadow, and a
    // layer's blur, are in points of the canvas as a whole, so they take this and never the
    // current transform.
    const QTransform base;
    // Pixels to one unit of `p`'s own space: the screen's ratio, or the fineness chosen for the
    // pictures on a PDF page.
    const double density;
    // Multiplies text sizes: 1 wherever the device resolves points at the screen's DPI, and
    // screen DPI / 72 on a PDF page, where one unit is one PDF point.
    const double fontScale;
    // A PDF page, where shapes, text and images stay what they are.
    const bool vector;
    // The graphics state QPainter does not keep, or not in a form that can be asked for.
    struct State {
        DayShadow shadow;
        int blend = 0;
        QRectF clip; // the box round the clip, in pixels
    } now;

public:
    DayCanvasPainter(QPainter &painter, const DayCanvasList &ops, const QTransform &points,
                     double pixels, double fonts, bool document, const QRectF &clip)
        : p(painter), list(ops), base(points), density(pixels), fontScale(fonts), vector(document) {
        now.clip = clip;
        p.setRenderHints(QPainter::Antialiasing | QPainter::SmoothPixmapTransform);
    }

    // The whole drawing, onto something that holds other things too.
    void paint() {
        if (list.apart) layer(list.whole, 0);
        else run(0, (int)list.ops.size());
    }
    // The whole drawing, onto a clear picture of its own.
    void paintAlone() { run(0, (int)list.ops.size()); }

private:
    QTransform toPixels() const { return QTransform::fromScale(density, density); }
    double scale() const { return std::sqrt(std::abs(base.determinant())) * density; }

    static QPainter::CompositionMode composition(int blend) {
        switch (blend) { // day_spec::BlendMode::wire()
            case 1: return QPainter::CompositionMode_Multiply;
            case 2: return QPainter::CompositionMode_Screen;
            case 3: return QPainter::CompositionMode_Overlay;
            case 4: return QPainter::CompositionMode_Darken;
            case 5: return QPainter::CompositionMode_Lighten;
            case 6: return QPainter::CompositionMode_Plus;
            case 7: return QPainter::CompositionMode_DestinationOut;
            case 8: return QPainter::CompositionMode_ColorDodge;
            case 9: return QPainter::CompositionMode_ColorBurn;
            case 10: return QPainter::CompositionMode_HardLight;
            case 11: return QPainter::CompositionMode_SoftLight;
            case 12: return QPainter::CompositionMode_Difference;
            case 13: return QPainter::CompositionMode_Exclusion;
            default: return QPainter::CompositionMode_SourceOver;
        }
    }

    void run(int from, int to) {
        QVector<State> saved;
        for (int i = from; i < to; i++) {
            const DayCanvasOp &op = list.ops[i];
            switch (op.kind) {
                case 8: p.save(); saved.append(now); break;
                case 9: // one with no save to match would unwind the caller's own state
                    if (saved.isEmpty()) break;
                    p.restore();
                    now = saved.takeLast();
                    break;
                // QTransform(m11,m12,m21,m22,dx,dy) means what Day's affine does.
                case 10: p.setWorldTransform(QTransform(op.a, op.b, op.c, op.d, op.e, op.f), true); break;
                case 17: {
                    const bool plain = op.f == 0;
                    now.clip &= pixels(plain ? op.rect() : op.path.controlPointRect());
                    if (plain) p.setClipRect(op.rect(), Qt::IntersectClip);
                    else p.setClipPath(op.path, Qt::IntersectClip);
                    break;
                }
                case 24: now.shadow = DayShadow{op.color, op.c, op.a, op.b}; break;
                case 25:
                    now.blend = (int)op.a;
                    p.setCompositionMode(composition(now.blend));
                    break;
                case 26: {
                    const DayCanvasLayer &inner = list.layers[op.layer];
                    layer(inner, i + 1);
                    i = inner.end;
                    break;
                }
                default: mark(op); break;
            }
        }
        for (qsizetype k = saved.size(); k > 0; k--) p.restore();
    }

    // A box in the current coordinates, as pixels.
    QRectF pixels(const QRectF &box) const { return toPixels().mapRect(p.worldTransform().mapRect(box)); }

    // One operation, or each copy of a stamp: a mark of its own, with its own shadow.
    void mark(const DayCanvasOp &op) {
        const DayCanvasExtra *x = op.extra < 0 ? nullptr : &list.extras[op.extra];
        if (!x || x->at.isEmpty()) {
            one(op, pixelsOfMark(op));
            return;
        }
        const QTransform world = p.worldTransform();
        for (const QPointF &at : x->at) {
            p.setWorldTransform(QTransform::fromTranslate(at.x(), at.y()) * world);
            one(op, pixelsOfMark(op));
        }
        p.setWorldTransform(world);
    }
    // Where a mark can show. Only a shadow asks.
    QRectF pixelsOfMark(const DayCanvasOp &op) const {
        if (!now.shadow.on()) return QRectF();
        if (op.extra < 0 || list.extras[op.extra].at.isEmpty()) return pixels(day_qt_op_ink(list, op));
        DayCanvasOp single = op;
        // Text is never stamped, so nothing here needs the extra.
        single.extra = -1;
        return pixels(day_qt_op_ink(list, single));
    }
    void one(const DayCanvasOp &op, const QRectF &ink) {
        if (now.shadow.on()) {
            const QTransform world = p.worldTransform() * toPixels();
            cast(ink, [&](QPainter &q) {
                q.setWorldTransform(world, true);
                draw(q, op, 1.0);
            });
        }
        draw(p, op, density);
    }

    // An empty picture whose text comes out the size it does on the device itself.
    QImage picture(const QSize &size) const {
        QImage out;
        if (size.isEmpty() || (qint64)size.width() * size.height() > DAY_CANVAS_PIXELS) return out;
        out = QImage(size, QImage::Format_ARGB32_Premultiplied);
        if (out.isNull()) return out;
        out.fill(Qt::transparent);
        if (const QPaintDevice *device = p.device()) {
            out.setDotsPerMeterX(qRound(device->logicalDpiX() / 0.0254));
            out.setDotsPerMeterY(qRound(device->logicalDpiY() / 0.0254));
        }
        return out;
    }

    // Lay a picture down pixel on pixel with its corner at `at`, under the clip and mode in force.
    void lay(const QImage &img, const QPoint &at, double opacity) {
        const QTransform world = p.worldTransform();
        const qreal was = p.opacity();
        p.setWorldTransform(QTransform::fromScale(1.0 / density, 1.0 / density));
        p.setOpacity(was * opacity);
        p.drawImage(QPointF(at), img);
        p.setOpacity(was);
        p.setWorldTransform(world);
    }

    // Draw the shadow in force of what `ink` paints: QPainter has none. It is painted alone
    // onto a clear picture, already moved by the offset, and its blurred, tinted coverage is
    // laid under the clip. `box` is where it can show, in pixels.
    template <typename Ink>
    void cast(const QRectF &box, Ink ink) {
        const DayShadow &s = now.shadow;
        const double sigma = s.blur / 2.0 * scale();
        const double reach = std::ceil(sigma * 3.0) + 1.0;
        const QPointF off = (base.map(QPointF(s.dx, s.dy)) - base.map(QPointF(0, 0))) * density;
        const QRect area = (box.translated(off).adjusted(-reach, -reach, reach, reach)
                            & now.clip.adjusted(-reach, -reach, reach, reach)).toAlignedRect();
        QImage alone = picture(area.size());
        if (alone.isNull()) return;
        {
            QPainter q(&alone);
            q.setRenderHints(p.renderHints());
            q.translate(off - area.topLeft());
            ink(q);
        }
        const QImage shade = day_qt_shadow_image(alone, s.color, sigma);
        if (!shade.isNull()) lay(shade, area.topLeft(), 1.0);
    }

    void layer(const DayCanvasLayer &l, int from) {
        const State outside = now;
        const bool plain = !l.mask && !l.recolor && l.blur <= 0 && !l.pixels
                           && !now.shadow.on() && now.blend == 0;
        // Nothing to compose: what a single thing does under an opacity is what it does in a
        // layer with that opacity. Several things have to be opaque for that, and a layer
        // around this one may have been left out the same way and be fading them already.
        if (plain && (l.marks <= 1 || (l.opacity >= 1.0 && p.opacity() >= 1.0))) {
            p.save();
            p.setOpacity(p.opacity() * l.opacity);
            run(from, l.end);
            p.restore();
            now = outside;
            return;
        }
        const double sigma = l.blur / 2.0 * scale();
        const double spread = std::ceil(sigma * 3.0) + 1.0;
        // What can be seen of the finished layer: the part inside the clip, and the part whose
        // shadow falls inside it. The content that blurs into that part is wanted too.
        QRectF seen = now.clip;
        if (now.shadow.on() && !l.mask) {
            const DayShadow &s = now.shadow;
            const double r = std::ceil(s.blur * 1.5 * scale()) + 1.0;
            const QPointF off = (base.map(QPointF(s.dx, s.dy)) - base.map(QPointF(0, 0))) * density;
            seen |= now.clip.translated(-off).adjusted(-r, -r, r, r);
        }
        seen.adjust(-spread, -spread, spread, spread);
        // A matrix that adds alpha of its own colors what the content leaves empty as well.
        const QRectF ink = l.recolor && l.colors[19] > 0
            ? seen
            : toPixels().mapRect(base.mapRect(l.ink)).adjusted(-spread, -spread, spread, spread);
        const QRect area = (ink & seen).toAlignedRect();
        QImage held = picture(area.size());
        if (held.isNull()) {
            if (l.mask) {
                // A mask with nothing in it leaves nothing.
                emptyAround(QRect());
            } else if (!area.isEmpty()) {
                // More pixels than a picture may hold: the content as it is, unfiltered.
                p.save();
                run(from, l.end);
                p.restore();
                now = outside;
            }
            return;
        }
        {
            QPainter q(&held);
            const QTransform place = toPixels() * QTransform::fromTranslate(-area.x(), -area.y());
            q.setWorldTransform(p.worldTransform() * place);
            DayCanvasPainter inner(q, list, base * place, 1.0, fontScale, false, QRectF(held.rect()));
            inner.run(from, l.end);
        }
        if (l.recolor) day_qt_recolor(held, l.colors);
        day_qt_blur_bytes(held.bits(), held.width(), held.height(), (int)held.bytesPerLine(), 4, sigma);
        double opacity = l.opacity;
        // These two are not the same thing as a lighter picture under a painter's opacity.
        if (opacity < 1.0 && (l.mask || now.blend == 6)) {
            QPainter q(&held);
            q.setCompositionMode(QPainter::CompositionMode_DestinationIn);
            q.fillRect(held.rect(), QColor(0, 0, 0, qRound(opacity * 255.0)));
            opacity = 1.0;
        }
        if (l.mask) {
            p.setCompositionMode(QPainter::CompositionMode_DestinationIn);
            lay(held, area.topLeft(), 1.0);
            emptyAround(area);
            return;
        }
        if (now.shadow.on())
            cast(QRectF(area), [&](QPainter &q) {
                q.setOpacity(opacity);
                q.drawImage(QPointF(area.topLeft()), held);
            });
        lay(held, area.topLeft(), opacity);
    }

    // Clear what the clip leaves open outside `area`, which a mask's picture does not reach,
    // and go back to the mode in force.
    void emptyAround(const QRect &area) {
        const QTransform world = p.worldTransform();
        p.setWorldTransform(QTransform::fromScale(1.0 / density, 1.0 / density));
        p.setCompositionMode(QPainter::CompositionMode_Clear);
        for (const QRect &r : QRegion(now.clip.toAlignedRect()).subtracted(QRegion(area)))
            p.fillRect(r, Qt::black);
        p.setWorldTransform(world);
        p.setCompositionMode(composition(now.blend));
    }

    // Paint one operation once on `q`: the real painter, or a shadow's. `fine` is how many
    // pixels one unit of `q`'s own space takes.
    void draw(QPainter &q, const DayCanvasOp &op, double fine) const {
        switch (op.kind) {
            case 0: q.fillRect(op.rect(), op.brush); break;
            case 1: q.setPen(op.pen); q.setBrush(Qt::NoBrush); q.drawRect(op.rect()); break;
            case 2: q.setPen(Qt::NoPen); q.setBrush(op.brush); q.drawRoundedRect(op.rect(), op.e, op.e); break;
            case 13: q.setPen(op.pen); q.setBrush(Qt::NoBrush); q.drawRoundedRect(op.rect(), op.e, op.e); break;
            case 3: q.setPen(Qt::NoPen); q.setBrush(op.brush); q.drawEllipse(op.rect()); break;
            case 4: q.setPen(op.pen); q.setBrush(Qt::NoBrush); q.drawEllipse(op.rect()); break;
            case 6: q.setPen(op.pen); q.drawLine(QPointF(op.a, op.b), QPointF(op.c, op.d)); break;
            case 7: text(q, op); break;
            case 15: q.fillPath(op.path, op.brush); break;
            case 16: q.strokePath(op.path, op.pen); break;
            case 22: image(q, op, fine); break;
            case 27: tile(q, op, fine); break;
            default: break;
        }
    }

    void text(QPainter &q, const DayCanvasOp &op) const {
        const DayCanvasExtra &x = list.extras[op.extra];
        const QPointF at(op.a, op.b);
        // A pen's alpha does not reach an emoji's own colors, but the painter's opacity does.
        const double opacity = q.opacity();
        const auto restore = qScopeGuard([&] { q.setOpacity(opacity); });
        QColor ink = op.color;
        if (ink.alpha() < 255 && day_qt_may_hold_emoji(x.text)) {
            q.setOpacity(opacity * ink.alphaF());
            ink.setAlpha(255);
        }
        q.setPen(ink);
        if (vector || fontScale != 1.0) {
            // Onto a page, as text, so that a reader finds the words; or onto a picture for one.
            // A page resolves point sizes itself, so the metrics come from it.
            const QFont font = day_qt_line_font(op, x, fontScale);
            const QFontMetricsF fm(font, q.device());
            q.setFont(font);
            q.drawText(at + day_qt_anchor_offset((int)op.f, fm.horizontalAdvance(x.text), fm.height(), fm.ascent())
                           + QPointF(0, fm.ascent()), x.text);
            return;
        }
        const DayCanvasLine line = day_qt_canvas_line(op, x, q.device());
        q.setFont(line.font);
        q.drawStaticText(at + day_qt_anchor_offset((int)op.f, line.width, line.height, line.ascent), line.text);
    }

    // How many pixels `size` comes to along each of `q`'s current axes.
    static QSizeF pixelSize(const QPainter &q, const QSizeF &size, double fine) {
        const QTransform &m = q.worldTransform();
        return QSizeF(size.width() * std::hypot(m.m11(), m.m12()) * fine,
                      size.height() * std::hypot(m.m21(), m.m22()) * fine);
    }

    // An image, or a part of it (docs/images.md): a,b origin · c,d size · e the BitmapId · f
    // opacity. A released bitmap draws nothing rather than a placeholder: a canvas re-records on
    // every tracked read, so a handle can be dropped between record and replay.
    void image(QPainter &q, const DayCanvasOp &op, double fine) const {
        const quint64 id = (quint64)op.e;
        const auto it = day_qt_bitmaps().constFind(id);
        if (it == day_qt_bitmaps().constEnd()) return;
        const QImage from = *it;
        QRectF target = op.rect();
        QRectF src(QPointF(0, 0), QSizeF(from.size()));
        if (op.extra >= 0 && list.extras[op.extra].part) {
            // Clamped to the image with its mapping into the target kept
            // (day_spec::clamp_image_source); an empty intersection draws nothing.
            const QRectF want = list.extras[op.extra].source;
            const QRectF inside = want.intersected(src);
            if (want.isEmpty() || inside.isEmpty()) return;
            const double kx = op.c / want.width(), ky = op.d / want.height();
            target = QRectF(op.a + (inside.x() - want.x()) * kx, op.b + (inside.y() - want.y()) * ky,
                            inside.width() * kx, inside.height() * ky);
            src = inside;
        }
        if (target.isEmpty() || src.isEmpty()) return;
        const qreal was = q.opacity();
        q.setOpacity(was * qBound(0.0, op.f, 1.0));
        place(q, id, from, src, target, fine);
        q.setOpacity(was);
    }
    void place(QPainter &q, quint64 id, const QImage &from, const QRectF &src, const QRectF &target, double fine) const {
        const QSizeF want = pixelSize(q, target.size(), fine);
        // A page keeps every pixel, and something this large is drawn from the bitmap itself.
        if (vector || want.width() * want.height() > 4.0 * 1024 * 1024) {
            q.drawImage(target, from, src);
            return;
        }
        // Whole pixels of the bitmap, scaled so that the part of them wanted has the right size.
        const QRect part = src.toAlignedRect() & from.rect();
        const double kx = want.width() / src.width(), ky = want.height() / src.height();
        const QSize size(qMax(1, qRound(part.width() * kx)), qMax(1, qRound(part.height() * ky)));
        const QImage copy = day_qt_scaled_copy(id, from, part, size);
        const QTransform m = q.worldTransform();
        if (QRectF(part) == src && m.type() <= QTransform::TxScale && m.m11() > 0 && m.m22() > 0) {
            // Upright, so the copy's pixels are the device's.
            const QPointF at = m.map(target.topLeft()) * fine;
            q.setWorldTransform(QTransform::fromScale(1.0 / fine, 1.0 / fine));
            q.drawImage(at, copy);
            q.setWorldTransform(m);
            return;
        }
        const double cx = double(size.width()) / part.width(), cy = double(size.height()) / part.height();
        q.drawImage(target, copy, QRectF((src.x() - part.x()) * cx, (src.y() - part.y()) * cy,
                                         src.width() * cx, src.height() * cy));
    }

    // A rectangle covered with copies of an image from its corner (docs/images.md "Tiling"):
    // a..d the rectangle · e the BitmapId · f,g the size of one.
    void tile(QPainter &q, const DayCanvasOp &op, double fine) const {
        const quint64 id = (quint64)op.e;
        const auto it = day_qt_bitmaps().constFind(id);
        const QSizeF size(op.f, op.g);
        if (it == day_qt_bitmaps().constEnd() || size.isEmpty() || it->isNull()) return;
        QImage one = *it;
        const QSizeF want = pixelSize(q, size, fine);
        // The brush repeats a copy at the very size it is drawn, so each tile looks as the image
        // does on its own, with nothing of one running into the next.
        if (!vector && want.width() * want.height() <= 4.0 * 1024 * 1024)
            one = day_qt_scaled_copy(id, *it, it->rect(),
                                     QSize(qMax(1, qRound(want.width())), qMax(1, qRound(want.height()))));
        one.setDevicePixelRatio(1.0);
        QBrush brush(one);
        brush.setTransform(QTransform(size.width() / one.width(), 0, 0, size.height() / one.height(), op.a, op.b));
        q.fillRect(op.rect(), brush);
    }
};

class DayCanvasWidget : public QWidget {
public:
    DayCanvasList list;
    DayCanvasPaths paths{100000};
    using QWidget::QWidget;

protected:
    void paintEvent(QPaintEvent *event) override {
        QPainter p(this);
        // The pixels of what is really painted on, which a capture chooses for itself.
        const double k = p.deviceTransform().m11();
        const double density = k > 0 ? k : devicePixelRatioF();
        const QRectF open = QRectF(event->rect() & rect());
        DayCanvasPainter(p, list, QTransform(), density, 1.0, false,
                         QRectF(open.topLeft() * density, open.size() * density)).paint();
    }
};

} // extern "C++"

void *day_qt_canvas_new() { return new DayCanvasWidget(); }
void day_qt_canvas_set_ops(void *w, const double *nums, int n, const char *texts,
                           const double *points, int count) {
    DayCanvasWidget *c = static_cast<DayCanvasWidget *>(w);
    c->list = day_qt_canvas_decode(nums, n, texts, points, count, &c->paths, false);
    c->update();
}

// ---- canvas export (docs/canvas.md "Exporting") -------------------------------------------

/// Render an encoded op list into a new `pw`×`ph` pixel bitmap of `w`×`h` points and store it in
/// the bitmap registry under `id`, beside the decoded ones, so encode, the image widget and the
/// canvas image op all take it. Premultiplied ARGB32, filled transparent, with a device pixel
/// ratio of `scale` so the painter works in points exactly as the widget does. Returns 0 when the
/// image could not be allocated.
int day_qt_canvas_render_image(unsigned long long id, const double *nums, int n, const char *texts,
                               const double *points, int count, int pw, int ph, double scale) {
    try {
        QImage img(pw, ph, QImage::Format_ARGB32_Premultiplied);
        if (img.isNull()) return 0;
        img.setDevicePixelRatio(scale);
        img.fill(Qt::transparent);
        {
            QPainter p(&img);
            if (!p.isActive()) return 0;
            const DayCanvasList list = day_qt_canvas_decode(nums, n, texts, points, count, nullptr, false);
            // Nothing is behind it, so nothing has to be composed apart.
            DayCanvasPainter(p, list, QTransform(), scale > 0 ? scale : 1.0, 1.0, false,
                             QRectF(img.rect())).paintAlone();
        }
        day_qt_bitmaps().insert(id, img);
        return 1;
    } catch (...) {
        return 0;
    }
}

/// One page of `day_qt_canvas_render_pdf`: its size in PDF points and its encoded ops.
struct DayQtPdfPage {
    double w, h;
    const double *nums;
    int n;
    const char *texts;
    const double *points;
    int count;
};
// Pixels per point of what a PDF page can only hold as a picture (288 per inch): a shadow, a
// blurred, recolored or masked layer, one that fades several things together, and a drawing that
// blends, since QPdfWriter takes no blend mode. Everything else on a page is vector art.
static const double DAY_PDF_DENSITY = 4.0;

#if QT_VERSION < QT_VERSION_CHECK(6, 9, 0)
// An XMP packet naming the title and author, for a Qt whose QPdfWriter has no setAuthor.
static QByteArray day_qt_pdf_xmp(const QString &title, const QString &author) {
    auto esc = [](const QString &v) { return v.toHtmlEscaped().toUtf8(); };
    QByteArray x;
    x += "<?xpacket begin='' id='W5M0MpCehiHzreSzNTczkc9d'?>\n"
         "<x:xmpmeta xmlns:x='adobe:ns:meta/'>\n"
         "<rdf:RDF xmlns:rdf='http://www.w3.org/1999/02/22-rdf-syntax-ns#'>\n"
         "<rdf:Description rdf:about='' xmlns:dc='http://purl.org/dc/elements/1.1/'>\n";
    if (!title.isEmpty())
        x += "<dc:title><rdf:Alt><rdf:li xml:lang='x-default'>" + esc(title) +
             "</rdf:li></rdf:Alt></dc:title>\n";
    if (!author.isEmpty())
        x += "<dc:creator><rdf:Seq><rdf:li>" + esc(author) + "</rdf:li></rdf:Seq></dc:creator>\n";
    x += "</rdf:Description>\n</rdf:RDF>\n</x:xmpmeta>\n<?xpacket end='w'?>";
    return x;
}
#endif

/// Write `count` pages into one PDF through QPdfWriter: resolution 72 and zero margins, so one
/// painter unit is one PDF point and the origin is the page's top-left corner; each page takes
/// its own size. Shapes and text stay vector. Returns a malloc'd buffer of `*out_len` bytes to
/// release with `day_qt_bytes_free`, or null with `*err` set to a heap string (release with
/// `day_qt_string_free`).
unsigned char *day_qt_canvas_render_pdf(const DayQtPdfPage *pages, int count, const char *title,
                                        const char *author, int *out_len, char **err) {
    if (out_len) *out_len = 0;
    if (err) *err = nullptr;
    auto fail = [&](const char *why) -> unsigned char * {
        if (err) *err = strdup(why);
        return nullptr;
    };
    try {
        if (!pages || count <= 0) return fail("the document has no pages");
        QByteArray bytes;
        QBuffer buf(&bytes);
        if (!buf.open(QIODevice::WriteOnly)) return fail("could not open the PDF buffer");
        // Canvas text resolves its point sizes at the screen's DPI (the widget, the export
        // bitmap and day_qt_measure_text all do); a PDF page resolves them at 72. A fresh
        // QImage carries the default DPI QFontMetricsF uses, which is the one to match.
        const double screenDpi = QImage(1, 1, QImage::Format_ARGB32_Premultiplied).logicalDpiY();
        const double fontScale = screenDpi > 0 ? screenDpi / 72.0 : 1.0;
        {
            QPdfWriter pdf(&buf);
            pdf.setResolution(72);
            pdf.setCreator(QCoreApplication::applicationName());
            const QString t = QString::fromUtf8(title ? title : "");
            const QString a = QString::fromUtf8(author ? author : "");
            if (!t.isEmpty()) pdf.setTitle(t);
#if QT_VERSION >= QT_VERSION_CHECK(6, 9, 0)
            if (!a.isEmpty()) pdf.setAuthor(a);
#else
            if (!a.isEmpty()) pdf.setDocumentXmpMetadata(day_qt_pdf_xmp(t, a));
#endif
            auto layout = [](const DayQtPdfPage &pg) {
                // ExactMatch: a size near a standard one (A4, Letter) must not snap to it.
                return QPageLayout(QPageSize(QSizeF(pg.w, pg.h), QPageSize::Point, QString(),
                                             QPageSize::ExactMatch),
                                   QPageLayout::Portrait, QMarginsF(0, 0, 0, 0),
                                   QPageLayout::Point);
            };
            if (!pdf.setPageLayout(layout(pages[0]))) return fail("QPdfWriter refused the page size");
            QPainter p;
            if (!p.begin(&pdf)) return fail("QPainter could not begin on the PDF writer");
            for (int i = 0; i < count; i++) {
                if (i > 0) {
                    // The new layout applies from the next page on.
                    pdf.setPageLayout(layout(pages[i]));
                    if (!pdf.newPage()) {
                        p.end();
                        return fail("QPdfWriter could not start a new page");
                    }
                }
                // Saved and restored per page: a clip or transform a page leaves behind must
                // not carry over to the next one.
                p.save();
                const DayQtPdfPage &pg = pages[i];
                const DayCanvasList list =
                    day_qt_canvas_decode(pg.nums, pg.n, pg.texts, pg.points, pg.count, nullptr, true);
                DayCanvasPainter(p, list, QTransform(), DAY_PDF_DENSITY, fontScale, true,
                                 QRectF(0, 0, pg.w * DAY_PDF_DENSITY, pg.h * DAY_PDF_DENSITY)).paint();
                p.restore();
            }
            if (!p.end()) return fail("QPdfWriter could not finish the document");
        }
        buf.close();
        if (bytes.isEmpty()) return fail("QPdfWriter wrote no bytes");
        unsigned char *out = (unsigned char *)malloc(bytes.size());
        if (!out) return fail("out of memory");
        memcpy(out, bytes.constData(), bytes.size());
        if (out_len) *out_len = (int)bytes.size();
        return out;
    } catch (const std::exception &e) {
        return fail(e.what());
    } catch (...) {
        return fail("QPdfWriter failed");
    }
}

// Aspect-aware image widget (§18.3): paints the pixmap scaled per content mode
// (0 = fit / KeepAspectRatio, 1 = fill / KeepAspectRatioByExpanding + crop, 2 = stretch).
//
// A glyph's tint rides the "dayGlyphTint" property: "#aarrggbb" recolors it (the tint's alpha
// scales the glyph's own, as on every other toolkit), "currentColor" marks a TEMPLATE glyph
// painted in the palette's text color (docs/vectors.md "Template") — re-rendered when the
// palette changes, so a theme switch recolors it — and "" keeps the authored art. A
// template stays one across tint patches: the realize-time flag is kept in "dayGlyphTemplate",
// and an empty patch lands back on the palette color rather than on the authored art.
class DayImageLabel : public QLabel {
public:
    QPixmap orig;
    std::unique_ptr<QSvgRenderer> svg;
    QString svgPath;
    int mode;
    explicit DayImageLabel(int m) : mode(m) {}
    // The raster as decoded, before any tint: `orig` is what is painted.
    QPixmap source;
    void setImage(const QPixmap &p) {
        svg.reset(); svgPath.clear();
        setProperty("dayGlyphPath", QString());
        source = p;
        retint();
    }
    // Recolor the raster through the tint the widget carries (docs/images.md "Tinting"):
    // every pixel takes the tint and keeps its own alpha, whatever the source was: a staged
    // file, encoded bytes or a decoded bitmap. `currentColor` is a staged template glyph's
    // palette tint; a raster from bytes or a bitmap has no template form and draws as authored.
    void retint() {
        QPixmap pm = source;
        const QString tint = property("dayGlyphTint").toString();
        if (tint == QLatin1String("currentColor")) {
            if (!property("dayGlyphPath").toString().isEmpty())
                pm = day_qt_tint_glyph(pm, palette().color(QPalette::WindowText));
        } else if (!tint.isEmpty()) {
            const QColor c(tint);
            if (c.isValid()) pm = day_qt_tint_glyph(pm, c);
        }
        orig = pm;
        update();
    }
    // An SVG handed over as bytes (an app's own document): kept
    // as a renderer and painted like a staged glyph, so a template follows the palette.
    void setSvgBytes(const QByteArray &data) {
        setProperty("dayGlyphPath", QString());
        svg = std::make_unique<QSvgRenderer>(data);
        svgPath = QStringLiteral("<bytes>");
        orig = QPixmap();
        source = QPixmap();
        update();
    }
    // Re-render the glyph from its recorded source, through whatever tint it carries.
    void repaintGlyph() {
        const QString file = property("dayGlyphPath").toString();
        if (file.isEmpty()) {
            if (svg) update();
            else retint();
            return;
        }
        if (file.endsWith(QLatin1String(".svg"), Qt::CaseInsensitive)) {
            if (svgPath != file) {
                svg = std::make_unique<QSvgRenderer>(file);
                svgPath = file;
            }
            orig = QPixmap();
            source = QPixmap();
            update();
            return;
        }
        svg.reset(); svgPath.clear();
        source = QPixmap(file);
        retint();
    }
protected:
    void changeEvent(QEvent *e) override {
        QLabel::changeEvent(e);
        if (e->type() == QEvent::PaletteChange
            && property("dayGlyphTint").toString() == QLatin1String("currentColor"))
            repaintGlyph();
    }
    void paintEvent(QPaintEvent *) override {
        QPainter painter(this);
        if (svg) {
            const QString spec = property("dayGlyphTint").toString();
            QColor ink = spec == QLatin1String("currentColor")
                ? palette().color(QPalette::WindowText) : QColor(spec);
            day_qt_paint_svg(&painter, *svg, rect(), ink, mode);
            return;
        }
        if (orig.isNull()) return;
        if (mode == 2) { // stretch
            painter.drawPixmap(rect(), orig);
            return;
        }
        Qt::AspectRatioMode arm = (mode == 1) ? Qt::KeepAspectRatioByExpanding : Qt::KeepAspectRatio;
        QPixmap scaled = orig.scaled(size(), arm, Qt::SmoothTransformation);
        if (mode == 1) painter.setClipRect(rect()); // fill: crop the overflow
        int x = (width() - scaled.width()) / 2;
        int y = (height() - scaled.height()) / 2;
        painter.drawPixmap(x, y, scaled);
    }
};

void *day_qt_image_new(const char *path, int mode, const char *tint) {
    DayImageLabel *l = new DayImageLabel(mode);
    const QString file = QString::fromUtf8(path); // ":/day/images/<name>" or a file path
    const QString tintSpec = tint ? QString::fromUtf8(tint) : QString();
    // Keep the SVG document; paint at the widget's current size and device transform.
    l->setProperty("dayGlyphPath", file);
    l->setProperty("dayGlyphTint", tintSpec);
    l->setProperty("dayGlyphTemplate", tintSpec == QLatin1String("currentColor"));
    l->repaintGlyph();
    return l;
}

// `ImagePatch::Tint`: repaint the realized glyph from its source, so a tint that follows a signal
// never rebuilds the view. An empty tint restores the authored colors — or, on a template glyph,
// the palette's text color.
void day_qt_image_set_tint(void *w, const char *tint) {
    auto *l = dynamic_cast<DayImageLabel *>(static_cast<QWidget *>(w));
    if (!l) return;
    QString tintSpec = tint ? QString::fromUtf8(tint) : QString();
    if (tintSpec.isEmpty() && l->property("dayGlyphTemplate").toBool())
        tintSpec = QStringLiteral("currentColor");
    l->setProperty("dayGlyphTint", tintSpec);
    l->repaintGlyph();
}

/// Point a realized image widget at a different staged file (an `ImageSource::Named` swap).
///
/// The path is recorded the way realize records it, so a later tint still re-renders from the
/// right source — and the tint it carries now applies to the new glyph, so a recycled row
/// shows the icon it was rebound to in the same color.
void day_qt_image_set_path(void *w, const char *path) {
    auto *l = dynamic_cast<DayImageLabel *>(static_cast<QWidget *>(w));
    if (!l) return;
    l->setProperty("dayGlyphPath", QString::fromUtf8(path));
    l->repaintGlyph();
}

/// Decode `bytes` into the bitmap registry under `id` (docs/images.md). Returns 1 and fills `out`
/// with width, height and 1/0 for an alpha channel; 0 when the bytes are not an image Qt reads.
int day_qt_image_decode(unsigned long long id, const unsigned char *bytes, int len, double *out) {
    // No bytes is no image. Asked anyway, a format plugin may sniff past the end of the empty
    // span (KDE's EXR handler reads four bytes of magic from whatever pointer it is given, and
    // an empty Rust slice's pointer is not one to read).
    if (!bytes || len <= 0) return 0;
    QImage img;
    // `fromRawData` does not copy, and `loadFromData` decodes into its own storage, so the
    // borrowed span never outlives this call.
    if (!img.loadFromData(QByteArray::fromRawData(reinterpret_cast<const char *>(bytes), len)))
        return 0;
    day_qt_bitmaps().insert(id, img);
    if (out) {
        out[0] = img.width();
        out[1] = img.height();
        out[2] = img.hasAlphaChannel() ? 1.0 : 0.0;
    }
    return 1;
}

/// Re-encode the bitmap `id` as `format` ("png"/"jpeg"/"tiff"/"bmp"), optionally scaled to fit
/// `fitW`×`fitH` (0 = no fit), at `quality` (-1 = the format's default). Returns a malloc'd buffer
/// of `*out_len` bytes to release with `day_qt_bytes_free`, or null.
unsigned char *day_qt_image_encode(unsigned long long id, const char *format, int quality,
                                   double fitW, double fitH, int *out_len) {
    if (out_len) *out_len = 0;
    auto it = day_qt_bitmaps().constFind(id);
    if (it == day_qt_bitmaps().constEnd()) return nullptr;
    QImage img = *it;
    // `fit` scales the longest side down first. A box LARGER than the original is ignored:
    // upscaling on an export path inflates the bytes without adding any detail.
    if (fitW > 0.0 && fitH > 0.0 && img.width() > 0 && img.height() > 0) {
        const double s = qMin(qMin(fitW / img.width(), fitH / img.height()), 1.0);
        if (s < 1.0)
            img = img.scaled(qMax(1, (int)qRound(img.width() * s)),
                             qMax(1, (int)qRound(img.height() * s)), Qt::KeepAspectRatio,
                             Qt::SmoothTransformation);
    }
    QByteArray out;
    QBuffer buf(&out);
    buf.open(QIODevice::WriteOnly);
    if (!img.save(&buf, format, quality)) return nullptr;
    buf.close();
    unsigned char *p = (unsigned char *)malloc(out.size());
    if (!p) return nullptr;
    memcpy(p, out.constData(), out.size());
    if (out_len) *out_len = out.size();
    return p;
}

/// Release a buffer returned by `day_qt_image_encode`.
void day_qt_bytes_free(unsigned char *p) { free(p); }

/// Drop a decoded bitmap; day-core calls this when the app's last handle goes.
void day_qt_image_release(unsigned long long id) {
    day_qt_bitmaps().remove(id);
    day_qt_canvas_copies().forget([id](const DayCopyKey &key) { return key.id == id; });
}

/// An image widget showing a DECODED bitmap rather than a staged file (docs/images.md).
void *day_qt_image_new_bitmap(unsigned long long id, int mode, const char *tint) {
    DayImageLabel *l = new DayImageLabel(mode);
    l->setProperty("dayGlyphTint", tint ? QString::fromUtf8(tint) : QString());
    auto it = day_qt_bitmaps().constFind(id);
    if (it != day_qt_bitmaps().constEnd()) l->setImage(QPixmap::fromImage(*it));
    return l;
}

/// An image widget showing raw encoded bytes the app already holds.
// Whether encoded bytes are an SVG document (checked on the first bytes, where the root is).
static bool day_qt_is_svg(const QByteArray &data) {
    return data.left(512).contains("<svg");
}

void *day_qt_image_new_bytes(const unsigned char *bytes, int len, int mode, const char *tint) {
    DayImageLabel *l = new DayImageLabel(mode);
    const QByteArray data(reinterpret_cast<const char *>(bytes), len);
    // A vector from bytes takes the tint a staged glyph would: `currentColor` for a
    // template, which then follows the palette like any other. A raster takes a color
    // (docs/images.md "Tinting"), and keeps it across a later source swap.
    const QString tintSpec = tint ? QString::fromUtf8(tint) : QString();
    l->setProperty("dayGlyphTint", tintSpec);
    l->setProperty("dayGlyphTemplate", tintSpec == QLatin1String("currentColor"));
    if (day_qt_is_svg(data)) {
        l->setSvgBytes(data);
        return l;
    }
    QImage img;
    if (!data.isEmpty() && img.loadFromData(data)) l->setImage(QPixmap::fromImage(img));
    return l;
}

/// Point a realized image widget at a decoded bitmap (an `ImageSource::Decoded` swap).
void day_qt_image_set_bitmap(void *w, unsigned long long id) {
    auto *l = dynamic_cast<DayImageLabel *>(static_cast<QWidget *>(w));
    if (!l) return;
    auto it = day_qt_bitmaps().constFind(id);
    if (it != day_qt_bitmaps().constEnd()) l->setImage(QPixmap::fromImage(*it));
}

/// Point a realized image widget at raw encoded bytes (an `ImageSource::Bytes` swap).
void day_qt_image_set_bytes(void *w, const unsigned char *bytes, int len) {
    auto *l = dynamic_cast<DayImageLabel *>(static_cast<QWidget *>(w));
    if (!l) return;
    const QByteArray data(reinterpret_cast<const char *>(bytes), len);
    if (day_qt_is_svg(data)) {
        l->setSvgBytes(data);
        return;
    }
    QImage img;
    if (!data.isEmpty() && img.loadFromData(data)) l->setImage(QPixmap::fromImage(img));
}

// App icon (§18.2): the window icon doubles as the Dock icon on macOS and the taskbar icon on
// Linux/Windows for an unbundled binary.
void day_qt_set_app_icon(const char *path) {
    QApplication::setWindowIcon(QIcon(QString::fromUtf8(path)));
}

// --- native Qt Resource System packing (§18.3) ---
// Register the app's compiled .rcc blob; then data reads are zero-copy from QResource::data().
void day_qt_register_resource(const char *path) {
    QResource::registerResource(QString::fromUtf8(path));
}
const void *day_qt_resource_data(const char *respath, size_t *out_len) {
    QResource r{ QString::fromUtf8(respath) };
    if (!r.isValid()) return nullptr;
    *out_len = (size_t)r.size();
    return (const void *)r.data(); // points into the registered (uncompressed) blob — app lifetime
}
int day_qt_resource_exists(const char *respath) {
    QResource r{ QString::fromUtf8(respath) };
    return r.isValid() ? 1 : 0;
}

// --- gestures (docs/gestures.md) ---
// kind: 0 = tap, 1 = drag, 2 = pinch, 3 = pan, 4 = hover, 5 = rotate, 6 = press, 7 = long
// press, 8 = double tap, 9 = touches.
// phase: 0 = tap; 1/2/3 = drag began/changed/ended; 4/5/6 = pinch began/changed/ended
// (tx = cumulative scale); 7/8/9 = pan began/changed/ended (tx/ty = incremental delta);
// 10/11/12 = hover; 13/14/15 = rotate began/changed/ended (tx = cumulative radians, clockwise);
// 16 = long press (at the press point); 17 = double tap; 18 = press in; 19 = press out.
typedef void (*DayGestureCb)(uint64_t node, int phase, double x, double y, double tx, double ty);
// Every contact on a node (docs/gestures.md "Touches"): six numbers per contact, valid for the
// call: id, phase (0 began, 1 moved, 2 stationary, 3 ended, 4 cancelled), x, y, pressure (0 to
// 1), kind (0 touch, 1 mouse, 2 stylus).
typedef void (*DayTouchesCb)(uint64_t node, const double *touches, int count);
static DayTouchesCb day_touches_cb = nullptr;
void day_qt_set_touches_cb(DayTouchesCb cb) { day_touches_cb = cb; }

/// How far a press may wander and still count as a tap rather than a drag.
static constexpr double kTapSlop = 4.0;

// The device behind a pointer event, as Day names it (docs/gestures.md "Input kind"): 0 touch,
// 1 mouse (a trackpad, a tablet puck), 2 stylus.
static int day_qt_device_kind(const QInputDevice *d) {
    if (!d) return 1;
    switch (d->type()) {
        case QInputDevice::DeviceType::TouchScreen: return 0;
        case QInputDevice::DeviceType::Stylus:
        case QInputDevice::DeviceType::Airbrush: return 2;
        default: return 1;
    }
}

// The area a widget takes pointer input in, in its own coordinates: its rect grown by its hit
// slop (`day_qt_set_hit_slop`). Leading and trailing follow Day's layout direction.
static QRectF day_qt_hit_rect(const QWidget *w) {
    const QRectF r(w->rect());
    const QVariantList m = w->property("dayHitSlop").toList();
    if (m.size() != 4) return r;
    const double top = m[0].toDouble(), leading = m[1].toDouble();
    const double bottom = m[2].toDouble(), trailing = m[3].toDouble();
    return g_rtl ? r.adjusted(-trailing, -top, leading, bottom)
                 : r.adjusted(-leading, -top, trailing, bottom);
}

// Focus the way Qt does on a click it delivers itself: the first enabled widget up from `w`
// that takes focus by click. For a press Day routes by hand (a hit slop, a pass-through, a
// touch forwarded as the mouse), which Qt's own click-to-focus never saw.
static void day_qt_click_focus(QWidget *w) {
    for (; w; w = w->parentWidget()) {
        if (w->isEnabled() && (w->focusPolicy() & Qt::ClickFocus)) {
            if (!w->hasFocus()) w->setFocus(Qt::MouseFocusReason);
            return;
        }
        if (w->isWindow()) return;
    }
}

// End the kinetic scroll of any `QScroller` above `w` (docs/gestures.md "Gestures inside a
// scroll view"): a drag that has begun is the node's until it ends.
static void day_qt_stop_scrollers(QWidget *w) {
    for (QWidget *p = w ? w->parentWidget() : nullptr; p; p = p->parentWidget()) {
        if (!QScroller::hasScroller(p)) continue;
        QScroller *s = QScroller::scroller(p);
        if (s->state() != QScroller::Inactive) s->stop();
    }
}

// The recognizers that answer for one pointer sequence together, one filter per widget
// (property "dayPointer"): tap, double tap, long press, press, and the contact list. They share
// it because each decides with the others: a press that fired its long press is no tap, the
// second press of a double click is no tap, and a single tap waits out the double-click
// interval only where a double tap is wanted too. Qt's own timings throughout: a double click
// is Qt's `MouseButtonDblClick` (its interval and distance), the long-press delay is the style
// hint `mousePressAndHoldInterval` and its slop `startDragDistance`. An observer: no mouse
// event is consumed, so the widget's own handling and every other filter still run.
//
// Touches (`WA_AcceptTouchEvents`): a widget that takes Qt's touch events must accept
// `TouchBegin` to hear the rest of the sequence, and Qt then synthesizes no mouse events for
// it. So the filter forwards the first contact as the mouse itself, the way Qt would have
// (a press, moves, the release, a double click by Qt's own rule), and the tap, drag and press
// recognizers on the widget keep working under a finger.
class DayPointerFilter : public QObject {
public:
    uint64_t node; DayGestureCb cb;
    bool want_tap = false, want_double = false, want_long = false, want_press = false,
         want_touches = false;
    DayPointerFilter(QWidget *w, uint64_t n, DayGestureCb c) : QObject(w), node(n), cb(c), widget(w) {
        long_timer.setSingleShot(true);
        tap_timer.setSingleShot(true);
        QObject::connect(&long_timer, &QTimer::timeout, this, [this] { longPressDue(); });
        QObject::connect(&tap_timer, &QTimer::timeout, this,
                         [this] { this->cb(node, 0, pending.x(), pending.y(), 0.0, 0.0); });
    }

protected:
    bool eventFilter(QObject *, QEvent *ev) override {
        switch (ev->type()) {
            case QEvent::MouseButtonPress:
            case QEvent::MouseButtonDblClick: {
                auto *me = static_cast<QMouseEvent *>(ev);
                if (me->button() == Qt::LeftButton)
                    down(me->position(), ev->type() == QEvent::MouseButtonDblClick,
                         day_qt_device_kind(me->pointingDevice()));
                break;
            }
            case QEvent::MouseMove: {
                auto *me = static_cast<QMouseEvent *>(ev);
                if (me->buttons() & Qt::LeftButton) move(me->position());
                // A press whose release never came: a drag session (QDrag) took it.
                else if (tracking) cancel();
                break;
            }
            case QEvent::MouseButtonRelease: {
                auto *me = static_cast<QMouseEvent *>(ev);
                if (me->button() == Qt::LeftButton) up(me->position());
                break;
            }
            case QEvent::TouchBegin:
            case QEvent::TouchUpdate:
            case QEvent::TouchEnd:
            case QEvent::TouchCancel:
                return touch(static_cast<QTouchEvent *>(ev));
            // The platform took the sequence away: the view went, the window lost the
            // keyboard and the pointer, or the grab ended.
            case QEvent::Hide:
            case QEvent::WindowDeactivate:
            case QEvent::UngrabMouse:
                cancel();
                break;
            // A disabled subtree: day-core ends the press under way itself (docs/forms.md
            // "Disabling a group"), so the sequence is dropped here without a report, which
            // would be a second `false`.
            case QEvent::EnabledChange:
                if (widget && !widget->isEnabled()) {
                    long_timer.stop();
                    tap_timer.stop();
                    press_down = tracking = second = armed = false;
                }
                break;
            default:
                break;
        }
        return false;
    }

private:
    QPointer<QWidget> widget;
    QTimer long_timer, tap_timer;
    QPointF start, last, pending;
    bool tracking = false;   // a primary press is down on the widget
    bool moved = false;      // past the tap slop: no tap for this press
    bool long_fired = false; // the long press fired: no tap for this press
    bool second = false;     // the second press of a double tap: no tap for it
    bool armed = false;      // the last press was a tap, so a double click completes a double tap
    bool press_down = false; // `Event::Press` reported true and not yet false
    bool cancelling = false; // the release in flight ends a cancelled contact
    // The mouse as one contact (id 0) of the contact list.
    bool mouse_contact = false; int mouse_kind = 1;
    // Touch contacts that went down on the widget, by id, at their last position.
    QHash<int, QPointF> live;
    // The contact forwarded as the mouse, and Qt's double-click bookkeeping for it.
    int primary = -1; QPointF primary_at, primary_scene, primary_global;
    bool forwarding = false;
    QElapsedTimer last_forward; QPointF last_forward_at; bool forward_was_double = false;

    void emitContact(int id, int phase, QPointF at, int kind) {
        if (!day_touches_cb) return;
        const double t[6] = {double(id), double(phase), at.x(), at.y(), 1.0, double(kind)};
        day_touches_cb(node, t, 1);
    }
    void pressOut(QPointF at) {
        press_down = false;
        cb(node, 19, at.x(), at.y(), 0.0, 0.0);
    }
    void down(QPointF at, bool dbl, int kind) {
        if (press_down) pressOut(last);
        long_timer.stop();
        start = last = at;
        tracking = true;
        moved = long_fired = false;
        second = dbl && armed && want_double;
        armed = false;
        if (second) {
            tap_timer.stop(); // the held single tap was the first half
            cb(node, 17, at.x(), at.y(), 0.0, 0.0);
        } else if (want_long) {
            long_timer.start(QGuiApplication::styleHints()->mousePressAndHoldInterval());
        }
        if (want_press) {
            press_down = true;
            cb(node, 18, at.x(), at.y(), 0.0, 0.0);
        }
        if (want_touches && !forwarding) {
            mouse_contact = true;
            mouse_kind = kind;
            emitContact(0, 0, at, kind);
        }
    }
    void move(QPointF at) {
        last = at;
        if (want_touches && mouse_contact && !forwarding) emitContact(0, 1, at, mouse_kind);
        if (!tracking) return;
        const QPointF d = at - start;
        const double dist2 = d.x() * d.x() + d.y() * d.y();
        if (dist2 > kTapSlop * kTapSlop) moved = true;
        const double slop = QGuiApplication::styleHints()->startDragDistance();
        if (dist2 > slop * slop) long_timer.stop();
        // Leaving the hit area ends the press; coming back does not press again.
        if (press_down && widget && !day_qt_hit_rect(widget).contains(at)) pressOut(at);
    }
    void up(QPointF at) {
        long_timer.stop();
        last = at;
        if (press_down) pressOut(at);
        if (want_touches && mouse_contact && !forwarding) {
            mouse_contact = false;
            emitContact(0, 3, at, mouse_kind);
        }
        if (tracking && !moved && !long_fired && !second && !cancelling && widget &&
            day_qt_hit_rect(widget).contains(at)) {
            armed = want_double;
            if (want_tap) {
                if (want_double) {
                    pending = at;
                    tap_timer.start(QApplication::doubleClickInterval());
                } else {
                    cb(node, 0, at.x(), at.y(), 0.0, 0.0);
                }
            }
        }
        tracking = second = false;
    }
    void cancel() {
        long_timer.stop();
        if (press_down) pressOut(last);
        if (want_touches && mouse_contact) {
            mouse_contact = false;
            emitContact(0, 4, last, mouse_kind);
        }
        tracking = second = armed = false;
    }
    void longPressDue() {
        if (!tracking || moved) return;
        long_fired = true;
        cb(node, 16, start.x(), start.y(), 0.0, 0.0);
    }

    bool touch(QTouchEvent *te) {
        if (!want_touches) return false;
        // A trackpad's fingers are not contacts on the screen (docs/gestures.md "Touches").
        const QPointingDevice *dev = te->pointingDevice();
        if (dev && dev->type() != QInputDevice::DeviceType::TouchScreen) return false;
        const bool cancelled = te->type() == QEvent::TouchCancel;
        const bool hasPressure = dev && dev->capabilities().testFlag(QInputDevice::Capability::Pressure);
        QVector<double> out;
        QSet<int> listed;
        for (const QEventPoint &p : te->points()) {
            int phase;
            switch (p.state()) {
                case QEventPoint::State::Pressed: phase = 0; break;
                case QEventPoint::State::Stationary: phase = 2; break;
                case QEventPoint::State::Released: phase = 3; break;
                default: phase = 1; break;
            }
            if (cancelled) phase = 4;
            const double pressure = hasPressure ? std::clamp(double(p.pressure()), 0.0, 1.0) : 1.0;
            out << double(p.id()) << double(phase) << p.position().x() << p.position().y()
                << pressure << 0.0;
            listed.insert(p.id());
            if (phase >= 3) live.remove(p.id());
            else live.insert(p.id(), p.position());
        }
        // Qt leaves out the contacts that did not change (and a cancel may carry none): every
        // contact still down is listed, as stationary, or as cancelled with a cancel.
        for (auto it = live.constBegin(); it != live.constEnd(); ++it)
            if (!listed.contains(it.key()))
                out << double(it.key()) << (cancelled ? 4.0 : 2.0) << it.value().x()
                    << it.value().y() << 1.0 << 0.0;
        if (cancelled) live.clear();
        if (day_touches_cb && !out.isEmpty()) day_touches_cb(node, out.constData(), int(out.size() / 6));
        forwardPrimary(te, cancelled);
        te->accept();
        return true;
    }
    void sendMouse(QEvent::Type t, QPointF at, QPointF scene, QPointF global,
                   Qt::MouseButtons buttons, const QTouchEvent *te) {
        if (!widget) return;
        // On the primary pointing device: a mouse event writes its position into its device's
        // point 0, which on the touch screen is a finger's.
        const Qt::MouseButton button = t == QEvent::MouseMove ? Qt::NoButton : Qt::LeftButton;
        QMouseEvent me(t, at, scene, global, button, buttons, te->modifiers(),
                       QPointingDevice::primaryPointingDevice());
        me.setTimestamp(te->timestamp());
        QPointer<DayPointerFilter> self(this);
        forwarding = true;
        QCoreApplication::sendEvent(widget, &me);
        if (self) forwarding = false;
    }
    void forwardPrimary(QTouchEvent *te, bool cancelled) {
        if (cancelled) {
            if (primary < 0) return;
            primary = -1;
            cancelling = true;
            sendMouse(QEvent::MouseButtonRelease, primary_at, primary_scene, primary_global,
                      Qt::NoButton, te);
            cancelling = false;
            return;
        }
        for (const QEventPoint &p : te->points()) {
            if (primary < 0 && p.state() == QEventPoint::State::Pressed) primary = p.id();
            if (p.id() != primary) continue;
            primary_at = p.position();
            primary_scene = p.scenePosition();
            primary_global = p.globalPosition();
            switch (p.state()) {
                case QEventPoint::State::Pressed: {
                    // Qt's rule for a double click: a second press within the interval and the
                    // distance of the first, and never a third in a row.
                    const QPointF d = p.globalPosition() - last_forward_at;
                    const double reach = QGuiApplication::styleHints()->mouseDoubleClickDistance();
                    const bool dbl = !forward_was_double && last_forward.isValid() &&
                                     last_forward.elapsed() < QApplication::doubleClickInterval() &&
                                     d.x() * d.x() + d.y() * d.y() <= reach * reach;
                    forward_was_double = dbl;
                    last_forward.start();
                    last_forward_at = p.globalPosition();
                    day_qt_click_focus(widget);
                    sendMouse(dbl ? QEvent::MouseButtonDblClick : QEvent::MouseButtonPress,
                              primary_at, primary_scene, primary_global, Qt::LeftButton, te);
                    break;
                }
                case QEventPoint::State::Released:
                    primary = -1;
                    sendMouse(QEvent::MouseButtonRelease, primary_at, primary_scene,
                              primary_global, Qt::NoButton, te);
                    break;
                case QEventPoint::State::Stationary:
                    break;
                default:
                    sendMouse(QEvent::MouseMove, primary_at, primary_scene, primary_global,
                              Qt::LeftButton, te);
                    break;
            }
            break;
        }
    }
};

// The widget's pointer filter, made on first use.
static DayPointerFilter *day_qt_pointer_filter(QWidget *widget, uint64_t node, DayGestureCb cb) {
    QVariant held = widget->property("dayPointer");
    if (held.isValid()) return reinterpret_cast<DayPointerFilter *>(held.value<quintptr>());
    auto *f = new DayPointerFilter(widget, node, cb); // freed with the widget
    widget->installEventFilter(f);
    widget->setProperty("dayPointer", QVariant::fromValue(reinterpret_cast<quintptr>(f)));
    return f;
}

class DayGestureFilter : public QObject {
public:
    uint64_t node; int kind; DayGestureCb cb;
    bool pressed = false; bool engaged = false; QPointF start; QPointF last;
    double pinch_scale = 1.0;
    // Pinch and rotate share one filter per widget (kind 2), because one trackpad gesture
    // brackets both with a single Begin/End pair and a filter that consumed it would hide it
    // from a second one. These say which of the two the widget asked for.
    bool want_pinch = false, want_rotate = false;
    double rotation = 0.0;
    QWidget *pan_host = nullptr;
    DayGestureFilter(uint64_t n, int k, DayGestureCb c) : node(n), kind(k), cb(c) {}
protected:
    bool eventFilter(QObject *obj, QEvent *ev) override {
        if (pan_host) {
            if (ev->type() != QEvent::Wheel) return false;
            QWidget *target = qobject_cast<QWidget *>(obj);
            if (!target || (target != pan_host && !pan_host->isAncestorOf(target))) return false;
            for (QWidget *p = target; p && p != pan_host; p = p->parentWidget())
                if (p->property("dayPanHost").toBool()) return false;
            auto *wheel = static_cast<QWheelEvent *>(ev);
            QPointF d = wheel->pixelDelta();
            if (d.isNull()) d = wheel->angleDelta();
            if (std::abs(d.x()) <= std::abs(d.y())) return false;
        }
        bool is_drag = kind == 1;
        // Hover: entry, each move, then exit — phases 10/11/12 (day_spec::Event::Hover).
        if (kind == 4) {
            switch (ev->type()) {
                case QEvent::Enter: {
                    QEnterEvent *ee = static_cast<QEnterEvent *>(ev);
                    cb(node, 10, ee->position().x(), ee->position().y(), 0.0, 0.0);
                    break;
                }
                case QEvent::MouseMove: {
                    QPointF p = static_cast<QMouseEvent *>(ev)->position();
                    cb(node, 11, p.x(), p.y(), 0.0, 0.0);
                    break;
                }
                case QEvent::Leave:
                    // No position on a Leave event, so the last point seen inside stands — which
                    // is what the contract promises a handler on exit.
                    cb(node, 12, last.x(), last.y(), 0.0, 0.0);
                    break;
                default:
                    break;
            }
            if (ev->type() == QEvent::MouseMove)
                last = static_cast<QMouseEvent *>(ev)->position();
            else if (ev->type() == QEvent::Enter)
                last = static_cast<QEnterEvent *>(ev)->position();
            return false;
        }
        switch (ev->type()) {
            case QEvent::MouseButtonPress: {
                if (!is_drag) break;
                QMouseEvent *me = static_cast<QMouseEvent *>(ev);
                start = me->position();
                pressed = true;
                engaged = false;
                // No Began here. A press that never travels is a TAP, and announcing a drag
                // for it would hand the app both gestures for one press — which is how a
                // shift-click used to lose a selection: the press replaced it, then the tap
                // toggled the pressed item straight back out.
                break;
            }
            case QEvent::MouseMove: {
                if (is_drag && pressed) {
                    QPointF p = static_cast<QMouseEvent *>(ev)->position();
                    QPointF d = p - start;
                    if (!engaged) {
                        // A drag along one axis (`day_qt_set_drag_axis`, 1 horizontal,
                        // 2 vertical) decides at the platform's drag distance: one that sets
                        // off across the axis is not this node's, so nothing is reported for
                        // it and an enclosing scroller may take it.
                        QWidget *w = qobject_cast<QWidget *>(obj);
                        const int axis = w ? w->property("dayDragAxis").toInt() : 0;
                        const double slop = axis ? QGuiApplication::styleHints()->startDragDistance()
                                                 : kTapSlop;
                        if (d.x() * d.x() + d.y() * d.y() <= slop * slop) break;
                        if ((axis == 1 && std::abs(d.x()) < std::abs(d.y())) ||
                            (axis == 2 && std::abs(d.y()) < std::abs(d.x()))) {
                            pressed = false;
                            break;
                        }
                        // Began carries the ORIGINAL press point, not the point that crossed
                        // the slop, so the app's drag starts where the finger went down. From
                        // here the sequence is the node's (the claim rule): no kinetic
                        // scroller above it keeps moving.
                        engaged = true;
                        day_qt_stop_scrollers(w);
                        cb(node, 1, start.x(), start.y(), 0.0, 0.0);
                    }
                    cb(node, 2, p.x(), p.y(), d.x(), d.y());
                }
                break;
            }
            case QEvent::MouseButtonRelease: {
                // A tap is `DayPointerFilter`'s: past the same 4px slop a press is a drag and
                // never also a tap, so the two are mutually exclusive on every backend.
                if (!is_drag) break;
                QMouseEvent *me = static_cast<QMouseEvent *>(ev);
                QPointF p = me->position();
                if (engaged) cb(node, 3, p.x(), p.y(), p.x() - start.x(), p.y() - start.y());
                pressed = false;
                engaged = false;
                break;
            }
            case QEvent::NativeGesture: {
                // Trackpad pinch and rotate (macOS always; Linux where the platform plugin
                // synthesizes native gestures). Zoom values are per-event percentage deltas and
                // rotate values per-event degrees, clockwise positive; the callback contract
                // wants the cumulative scale, and the cumulative radians, since Begin.
                if (kind != 2) break;
                QNativeGestureEvent *ge = static_cast<QNativeGestureEvent *>(ev);
                QPointF p = ge->position();
                switch (ge->gestureType()) {
                    case Qt::BeginNativeGesture:
                        pinch_scale = 1.0;
                        rotation = 0.0;
                        if (want_pinch) cb(node, 4, p.x(), p.y(), 1.0, 0.0);
                        if (want_rotate) cb(node, 13, p.x(), p.y(), 0.0, 0.0);
                        return true;
                    case Qt::ZoomNativeGesture:
                        if (!want_pinch) break;
                        pinch_scale *= 1.0 + ge->value();
                        cb(node, 5, p.x(), p.y(), pinch_scale, 0.0);
                        return true;
                    case Qt::RotateNativeGesture:
                        if (!want_rotate) break;
                        rotation += ge->value() * 3.14159265358979323846 / 180.0;
                        cb(node, 14, p.x(), p.y(), rotation, 0.0);
                        return true;
                    case Qt::EndNativeGesture:
                        if (want_pinch) cb(node, 6, p.x(), p.y(), pinch_scale, 0.0);
                        if (want_rotate) cb(node, 15, p.x(), p.y(), rotation, 0.0);
                        pinch_scale = 1.0;
                        rotation = 0.0;
                        return true;
                    default: break;
                }
                break;
            }
            case QEvent::Wheel: {
                // Two-finger trackpad scroll / mouse wheel as a pan. Consumed so an enclosing
                // scroll area doesn't also move.
                if (kind != 3) break;
                QWheelEvent *we = static_cast<QWheelEvent *>(ev);
                QPointF p = we->position();
                QPointF d = we->pixelDelta();
                if (d.isNull()) {
                    // Classic wheel: notches only. Scale to a usable content step.
                    d = QPointF(we->angleDelta().x() / 120.0 * 40.0,
                                we->angleDelta().y() / 120.0 * 40.0);
                }
                int phase;
                switch (we->phase()) {
                    case Qt::ScrollBegin: phase = 7; break;
                    case Qt::ScrollEnd: phase = 9; break;
                    default: phase = 8; break; // updates and phase-less classic wheels
                }
                cb(node, phase, p.x(), p.y(), d.x(), d.y());
                return true;
            }
            default: break;
        }
        return false; // never consume: let normal widget behavior proceed
    }
};

void day_qt_enable_gesture(void *w, uint64_t node, int kind, DayGestureCb cb) {
    QWidget *widget = static_cast<QWidget *>(w);
    // A recognizer of any kind makes the view take pointer input (docs/gestures.md
    // "Pass-through").
    widget->setProperty("dayInput", true);
    if (kind == 0 || kind >= 6) {
        DayPointerFilter *f = day_qt_pointer_filter(widget, node, cb);
        switch (kind) {
            case 0: f->want_tap = true; break;
            case 6: f->want_press = true; break;
            case 7: f->want_long = true; break;
            case 8: f->want_double = true; break;
            default:
                f->want_touches = true;
                widget->setAttribute(Qt::WA_AcceptTouchEvents);
                break;
        }
        return;
    }
    // Hover (kind 4) needs tracking on: without it Qt delivers MouseMove only while a button is
    // down, which is precisely the case hover is NOT.
    if (kind == 4) widget->setMouseTracking(true);
    // Pinch (2) and rotate (5) are one filter, found again through a widget property: the
    // filter is the widget's child, so the pointer lives exactly as long as the widget.
    if (kind == 2 || kind == 5) {
        QVariant held = widget->property("dayTwoFinger");
        DayGestureFilter *f = held.isValid()
            ? reinterpret_cast<DayGestureFilter *>(held.value<quintptr>())
            : nullptr;
        if (!f) {
            f = new DayGestureFilter(node, 2, cb);
            f->setParent(widget);
            widget->installEventFilter(f);
            widget->setProperty("dayTwoFinger", QVariant::fromValue(reinterpret_cast<quintptr>(f)));
        }
        if (kind == 2) f->want_pinch = true; else f->want_rotate = true;
        return;
    }
    DayGestureFilter *f = new DayGestureFilter(node, kind, cb);
    f->setParent(widget); // freed with the widget
    widget->setProperty("dayPanHost", kind == 3 || widget->property("dayPanHost").toBool());
    if (kind == 3 && !dynamic_cast<DayCanvasWidget *>(widget)) {
        f->pan_host = widget;
        qApp->installEventFilter(f); // QObject removes its filters when the host dies.
    } else widget->installEventFilter(f);
}

// The axis a node's drag follows (docs/gestures.md "Gestures inside a scroll view"): 0 any,
// 1 horizontal, 2 vertical. Read by the drag filter at its first movement.
void day_qt_set_drag_axis(void *w, int axis) {
    static_cast<QWidget *>(w)->setProperty("dayDragAxis", axis);
}

// --- pointer routing: hit slop and pass-through (docs/gestures.md) ---
// Qt hands a press to the deepest widget under the pointer and then up its parents; it has no
// per-widget hit test to override. Two of Day's rules need one, so an application filter judges
// each press where Qt delivers it and, when Day's answer is another widget, sends the press
// there instead and keeps the sequence (moves, the release) going to it until the buttons are
// up:
// - Hit slop: a view's grown area (`day_qt_hit_rect`) takes the press where the view is in
//   front of what Qt picked; the grown area reaches past the parent's bounds, except where a
//   scroll area's viewport clips the view.
// - Pass-through: a passive Day view (one with no recognizer, menu, drag, drop or focus, and
//   no native interaction of its own) lets a press, a double click and the wheel reach the view
//   behind it, exactly as if it were not there. Qt already passes them on to its PARENTS; only
//   a view behind it in another branch (an overlay's base, a lower zstack layer) needs this.
//   Hover and the cursor stay with the passive view.
// Only spontaneous events are judged: the ones Day forwards itself are already where Day
// wants them.
static QList<QPointer<QWidget>> g_slop_views;

// Whether a Day view takes no pointer input of its own (docs/gestures.md "Pass-through").
static bool day_qt_passive(const QWidget *w) {
    if (!w->property("dayPassive").toBool() || w->property("dayInput").toBool()) return false;
    if (w->acceptDrops() || w->property("dayTransferSource").toBool()) return false;
    if (w->contextMenuPolicy() != Qt::DefaultContextMenu && w->contextMenuPolicy() != Qt::NoContextMenu)
        return false;
    if (const QLabel *l = qobject_cast<const QLabel *>(w))
        if (l->textInteractionFlags() != Qt::NoTextInteraction) return false;
    return true;
}

// The deepest widget under `p` (in `w`'s coordinates) the way `QWidget::childAt` finds it,
// passing over the widgets in `skip` as if they were transparent for the mouse; null if none.
static QWidget *day_qt_pick_at(QWidget *w, QPoint p, const QSet<const QWidget *> &skip) {
    const QObjectList &kids = w->children();
    for (int i = int(kids.size()) - 1; i >= 0; --i) {
        QWidget *c = qobject_cast<QWidget *>(kids.at(i));
        if (!c || c->isWindow() || !c->isVisible() || c->testAttribute(Qt::WA_TransparentForMouseEvents))
            continue;
        const QPoint cp = p - c->pos();
        if (!c->rect().contains(cp) || (!c->mask().isEmpty() && !c->mask().contains(cp))) continue;
        if (QWidget *deeper = day_qt_pick_at(c, cp, skip)) return deeper;
        if (!skip.contains(c)) return c;
    }
    return nullptr;
}

// Whether `a` is drawn in front of `b` in one window: a descendant is in front of its
// ancestors, and of two branches the later sibling (Qt keeps children in stacking order).
static bool day_qt_in_front(const QWidget *a, const QWidget *b) {
    if (a == b || a->isAncestorOf(b)) return false;
    if (b->isAncestorOf(a)) return true;
    const QWidget *ca = a;
    while (ca->parentWidget() && !ca->parentWidget()->isAncestorOf(b)) ca = ca->parentWidget();
    const QWidget *common = ca->parentWidget();
    if (!common) return false;
    const QWidget *cb = b;
    while (cb->parentWidget() && cb->parentWidget() != common) cb = cb->parentWidget();
    const QObjectList &kids = common->children();
    return kids.indexOf(const_cast<QWidget *>(ca)) > kids.indexOf(const_cast<QWidget *>(cb));
}

// Whether `p` (in `top`'s coordinates) is inside every scroll area viewport around `w`: a
// view scrolled out of sight takes nothing through its slop.
static bool day_qt_unclipped(const QWidget *w, const QWidget *top, QPoint p) {
    for (const QWidget *a = w->parentWidget(); a && a != top; a = a->parentWidget()) {
        const auto *area = qobject_cast<const QAbstractScrollArea *>(a->parentWidget());
        if (area && area->viewport() == a && !a->rect().contains(a->mapFrom(top, p))) return false;
    }
    return true;
}

typedef void (*DayPointerKindCb)(int kind);

class DayInputRouter : public QObject {
public:
    DayPointerKindCb kind_cb = nullptr;
    int kind = 1; // the kind last reported; a desktop starts with the mouse

    // Where Day sends a press Qt delivered to `hit` at `p` (in `top`'s coordinates).
    static QWidget *pick(QWidget *top, QWidget *hit, QPoint p, bool slop) {
        QWidget *front = hit;
        QSet<const QWidget *> skip;
        while (front && front != top && day_qt_passive(front)) {
            skip.insert(front);
            QWidget *next = day_qt_pick_at(top, p, skip);
            front = next ? next : top;
        }
        if (!slop) return front;
        QWidget *best = nullptr;
        for (const QPointer<QWidget> &s : g_slop_views) {
            if (!s || s->window() != top || !s->isVisible() || !s->isEnabled()) continue;
            if (s == front || s->isAncestorOf(front)) continue;
            if (!day_qt_hit_rect(s).contains(s->mapFrom(top, QPointF(p)))) continue;
            if (!day_qt_unclipped(s, top, p)) continue;
            if (day_qt_in_front(s, best ? best : front)) best = s;
        }
        return best ? best : front;
    }

protected:
    bool eventFilter(QObject *obj, QEvent *ev) override {
        const QEvent::Type t = ev->type();
        // The input kind (docs/gestures.md "Input kind"), from the raw event the window gets
        // once: a press, a hovering move, a touch, a pen coming near.
        if (kind_cb && obj->isWindowType() && ev->spontaneous()) {
            switch (t) {
                case QEvent::MouseButtonPress:
                case QEvent::MouseMove:
                case QEvent::TouchBegin:
                case QEvent::TabletPress:
                case QEvent::TabletEnterProximity: {
                    const int k = day_qt_device_kind(static_cast<QPointerEvent *>(ev)->pointingDevice());
                    if (k != kind) {
                        kind = k;
                        kind_cb(k);
                    }
                    break;
                }
                default:
                    break;
            }
        }
        if (!obj->isWidgetType() || !ev->spontaneous()) return false;
        switch (t) {
            case QEvent::MouseButtonPress:
            case QEvent::MouseButtonDblClick:
            case QEvent::MouseMove:
            case QEvent::MouseButtonRelease:
                return routeMouse(static_cast<QWidget *>(obj), static_cast<QMouseEvent *>(ev));
            case QEvent::Wheel:
                return routeWheel(static_cast<QWidget *>(obj), static_cast<QWheelEvent *>(ev));
            default:
                return false;
        }
    }

private:
    QPointer<QWidget> captured;
    // The event last judged. Qt offers a mouse event to the filters once per widget as it
    // passes it up the parents, each time as a copy: judge it at the first.
    quint64 seen_ts = 0; QEvent::Type seen_type = QEvent::None; QPointF seen_at;

    bool seen(const QSinglePointEvent *e) {
        if (e->timestamp() == seen_ts && e->type() == seen_type && e->globalPosition() == seen_at)
            return true;
        seen_ts = e->timestamp();
        seen_type = e->type();
        seen_at = e->globalPosition();
        return false;
    }

    bool routeMouse(QWidget *w, QMouseEvent *me) {
        const QEvent::Type t = me->type();
        const bool press = t == QEvent::MouseButtonPress || t == QEvent::MouseButtonDblClick;
        if (captured && !press && captured->window() == w->window()) {
            QWidget *to = captured;
            if (t == QEvent::MouseButtonRelease && me->buttons() == Qt::NoButton) captured = nullptr;
            deliver(to, me);
            return true;
        }
        if (!press || seen(me)) return false;
        captured = nullptr; // a stale capture: a drag session ate its release
        QWidget *top = w->window();
        const QPoint p = w->mapTo(top, me->position().toPoint());
        QWidget *target = pick(top, w, p, !g_slop_views.isEmpty());
        if (!target || target == w || target->isAncestorOf(w)) return false;
        if (t == QEvent::MouseButtonPress) day_qt_click_focus(target);
        captured = target;
        deliver(target, me);
        return true;
    }

    bool routeWheel(QWidget *w, QWheelEvent *we) {
        if (seen(we)) return false;
        QWidget *top = w->window();
        const QPoint p = w->mapTo(top, we->position().toPoint());
        QWidget *target = pick(top, w, p, false);
        if (!target || target == w || target->isAncestorOf(w)) return false;
        QWheelEvent copy(target->mapFromGlobal(we->globalPosition()), we->globalPosition(),
                         we->pixelDelta(), we->angleDelta(), we->buttons(), we->modifiers(),
                         we->phase(), we->inverted(), we->source(), we->pointingDevice());
        copy.setTimestamp(we->timestamp());
        QCoreApplication::sendEvent(target, &copy);
        we->setAccepted(true);
        return true;
    }

    static void deliver(QWidget *to, QMouseEvent *me) {
        QMouseEvent copy(me->type(), to->mapFromGlobal(me->globalPosition()), me->scenePosition(),
                         me->globalPosition(), me->button(), me->buttons(), me->modifiers(),
                         me->pointingDevice());
        copy.setTimestamp(me->timestamp());
        QCoreApplication::sendEvent(to, &copy);
        me->setAccepted(true);
    }
};

static DayInputRouter *g_input_router = nullptr;

// Install the router once the QApplication exists; `cb` hears the input kind change.
void day_qt_install_input_router(DayPointerKindCb cb) {
    if (!g_input_router) {
        g_input_router = new DayInputRouter;
        g_input_router->setParent(qApp);
        qApp->installEventFilter(g_input_router);
    }
    g_input_router->kind_cb = cb;
}

// A Day view that takes no pointer input until something asks for it (docs/gestures.md
// "Pass-through"): the router lets presses through it.
void day_qt_set_passive(void *w) {
    static_cast<QWidget *>(w)->setProperty("dayPassive", true);
}

// Grow (or with zeros restore) the area `w` takes pointer input in, in points per edge
// (docs/gestures.md "Hit slop"). Layout, drawing and the accessible frame keep the bounds.
void day_qt_set_hit_slop(void *w, double top, double leading, double bottom, double trailing) {
    QWidget *widget = static_cast<QWidget *>(w);
    g_slop_views.removeAll(QPointer<QWidget>());
    g_slop_views.removeAll(QPointer<QWidget>(widget));
    if (top == 0.0 && leading == 0.0 && bottom == 0.0 && trailing == 0.0) {
        widget->setProperty("dayHitSlop", QVariant());
        return;
    }
    widget->setProperty("dayHitSlop", QVariantList{top, leading, bottom, trailing});
    g_slop_views.append(widget);
}

// Enable or disable everything under `w` (docs/forms.md "Disabling a group"). Qt's enabled
// state cascades: the descendants dim, leave the focus chain (focus inside moves on), take no
// input and read as disabled to assistive technology, and a child disabled on its own stays so
// when the group comes back. Counted, so a view two disabled groups reach stays disabled until
// both are enabled; a view that was disabled on its own before the first call stays disabled.
void day_qt_subtree_enabled(void *w, int enabled) {
    QWidget *q = static_cast<QWidget *>(w);
    int held = q->property("daySubtreeOff").toInt();
    if (!enabled) {
        if (held++ == 0) {
            q->setProperty("dayOwnOff", q->testAttribute(Qt::WA_ForceDisabled));
            q->setEnabled(false);
        }
    } else {
        if (held == 0) return;
        if (--held == 0) q->setEnabled(!q->property("dayOwnOff").toBool());
    }
    q->setProperty("daySubtreeOff", held);
}

// --- the list (docs/list.md): a QListView over a count-only model ---
// The view is Qt's: selection and its painting, the keyboard walker (↑ ↓ Home End, shift
// ranges), focus and the tab stop, the scroll bar, and the drag-and-drop machinery. The model
// holds a row COUNT and, for a self-sizing list, the heights Day has laid rows at; it carries no
// per-row objects, so a million-row source costs the model nothing. The delegate paints only
// the item chrome (selection, focus, alternate rows, the separator) and answers each row's
// height; it never paints row content and never calls into Day, because Qt runs it inside
// `QWidget::render` and snapshots.
//
// Day's rows are plain QWidgets placed over their items as children of the viewport — never
// index widgets: `setIndexWidget` hands the widget to the view, which deletes it when the row
// goes or another widget takes the slot, and day-core's cell map would dangle. Positioned from
// `visualRect` on every scroll, resize and relayout (the scheme the tree uses), a cell can move
// from one row to another, which is what lets the Rust side keep a bounded pool and recycle
// cells as rows leave the viewport (`Cap::ListRecycling` is `Native`).
//
// Everything here that could re-enter Day — a window change, a viewport resize — is reported
// through a callback the Rust side POSTS to the next loop turn: Qt delivers scroll, resize and
// layout synchronously inside its own handlers (DESIGN.md §10).
typedef void (*DayListSelectionCb)(uint64_t node, const int *rows, int count);
typedef int (*DayListCanMoveCb)(uint64_t node, int from, int to);
typedef void (*DayListMoveCb)(uint64_t node, int from, int to);
typedef void (*DayListWindowCb)(uint64_t node);

static const char kDayListRowMime[] = "application/x-day-list-row";

class DayListModel : public QAbstractListModel {
public:
    int n = 0;
    // The height of a row Day has not measured: the pitch of a `Uniform` list, and for an
    // `Automatic` one the running average of the rows it has laid (`day_qt_list_set_estimate`).
    int estimate;
    // row → the height Day laid it at (`Automatic` lists, and a sectioned list's header rows;
    // empty for an unsectioned `Uniform` list).
    QHash<int, int> heights;
    bool reorderable;
    // A sectioned list's header rows, ascending (docs/list.md "Sections"; empty otherwise). A
    // header is neither enabled nor selectable, so the view's selection, hover, activation and
    // click handling pass it by; the walker skips it in `DayListView::moveCursor`.
    std::vector<int> headers;
    // The height of a header row Day has not laid yet: the last one it did lay (headers size to
    // their content even in a `Uniform` list, and a list's headers are usually alike).
    int headerEstimate;
    // The list's supplementary rows, ascending (docs/list.md "Header, footer and empty state":
    // its header, footer, empty state and content padding; empty otherwise). Plain content
    // that scrolls with the rows: no flags at all, so the view never selects, activates,
    // hovers, focuses or drags one, and the delegate paints no chrome under it.
    std::vector<int> supplements;
    DayListModel(int pitch, bool reorder, QObject *parent)
        : QAbstractListModel(parent), estimate(pitch > 0 ? pitch : 1), reorderable(reorder),
          headerEstimate(pitch > 0 ? pitch : 1) {}

    int rowCount(const QModelIndex &parent = QModelIndex()) const override { return parent.isValid() ? 0 : n; }
    bool isHeader(int row) const { return !headers.empty() && std::binary_search(headers.begin(), headers.end(), row); }
    bool isSupplement(int row) const {
        return !supplements.empty() && std::binary_search(supplements.begin(), supplements.end(), row);
    }
    // A row the user never selects, activates or lands on with the keyboard: a section header
    // or a supplementary row.
    bool isInert(int row) const { return isHeader(row) || isSupplement(row); }
    // The header of the section holding `row` (the nearest at or before it), or -1.
    int headerFor(int row) const {
        auto it = std::upper_bound(headers.begin(), headers.end(), row);
        return it == headers.begin() ? -1 : *(it - 1);
    }
    // The first header after `row`, or -1.
    int headerAfter(int row) const {
        auto it = std::upper_bound(headers.begin(), headers.end(), row);
        return it == headers.end() ? -1 : *it;
    }
    int heightOf(int row) const {
        const auto it = heights.constFind(row);
        if (it != heights.constEnd()) return *it;
        return isHeader(row) ? headerEstimate : estimate;
    }
    QVariant data(const QModelIndex &ix, int role) const override {
        if (role == Qt::SizeHintRole && ix.isValid()) return QSize(0, heightOf(ix.row()));
        return {};
    }
    Qt::ItemFlags flags(const QModelIndex &ix) const override {
        // Drops land BETWEEN rows (the view's above/below positions), never on one, so no item
        // takes ItemIsDropEnabled; the root does, which is what the view's drag-move checks.
        if (!ix.isValid()) return reorderable ? Qt::ItemIsDropEnabled : Qt::NoItemFlags;
        if (isSupplement(ix.row())) return Qt::NoItemFlags;
        if (isHeader(ix.row())) return Qt::ItemNeverHasChildren;
        Qt::ItemFlags f = Qt::ItemIsEnabled | Qt::ItemIsSelectable | Qt::ItemNeverHasChildren;
        if (reorderable) f |= Qt::ItemIsDragEnabled;
        return f;
    }
    Qt::DropActions supportedDropActions() const override { return Qt::MoveAction; }
    Qt::DropActions supportedDragActions() const override { return Qt::MoveAction; }
    QStringList mimeTypes() const override { return {QString::fromLatin1(kDayListRowMime)}; }
    QMimeData *mimeData(const QModelIndexList &idx) const override {
        auto *m = new QMimeData();
        QByteArray rows;
        for (const QModelIndex &ix : idx) rows.append(QByteArray::number(ix.row())).append(',');
        m->setData(QString::fromLatin1(kDayListRowMime), rows);
        return m;
    }
    // The drop commits through Day's own model (`DayListView::dropEvent`), never through Qt's.
    bool dropMimeData(const QMimeData *, Qt::DropAction, int, int, const QModelIndex &) override { return false; }

    // Bring the count to `m` with one insert or one remove of the difference. Rows keep their
    // positions, so measured heights stay where they are; the trailing ones of a shrink go.
    void setCount(int m) {
        m = std::max(0, m);
        if (m > n) {
            beginInsertRows(QModelIndex(), n, m - 1);
            n = m;
            endInsertRows();
        } else if (m < n) {
            beginRemoveRows(QModelIndex(), m, n - 1);
            for (int r = m; r < n; ++r) heights.remove(r);
            n = m;
            endRemoveRows();
        }
    }
    // One sequential row delta (docs/list.md `ListPatch::Splice`): the rows shift, so the
    // measured heights no longer belong to their rows and are dropped; the Rust side re-seeds
    // the bound window from its token-keyed cache in the same call.
    void insertAt(int at) {
        at = std::clamp(at, 0, n);
        heights.clear();
        beginInsertRows(QModelIndex(), at, at);
        ++n;
        endInsertRows();
    }
    void removeAt(int at) {
        if (at < 0 || at >= n) return;
        heights.clear();
        beginRemoveRows(QModelIndex(), at, at);
        --n;
        endRemoveRows();
    }
    void moveRow(int from, int to) {
        if (from < 0 || from >= n || to < 0 || to >= n || from == to) return;
        heights.clear();
        // beginMoveRows wants the destination as the slot the row lands BEFORE, in the
        // pre-move numbering: moving down, that is one past the target.
        const int dest = to > from ? to + 1 : to;
        if (!beginMoveRows(QModelIndex(), from, from, QModelIndex(), dest)) return;
        endMoveRows();
    }
    // Start over at `count` rows: the model reset behind a splice that does not fit the rows
    // the view was told about (`day_qt_list_splice_all`). Every per-row fact goes with it;
    // the Rust side gives back the headers, the supplementary rows and the bound heights in
    // the sync that follows.
    void resetTo(int count) {
        beginResetModel();
        n = std::max(0, count);
        heights.clear();
        headers.clear();
        supplements.clear();
        endResetModel();
    }
    void heightsChanged(int lo, int hi) {
        if (n == 0) return;
        lo = std::clamp(lo, 0, n - 1);
        hi = std::clamp(hi, lo, n - 1);
        emit dataChanged(index(lo), index(hi), {Qt::SizeHintRole});
    }
};

// The band behind a section header (docs/list.md "Sections"), the header row and its pinned
// copy alike: the window color shaded a step toward its text, so it reads as a group header in
// light and dark palettes, OPAQUE so rows scrolling under the pinned copy never show through,
// with a hairline along the bottom edge like the row separator's. Always the WIDGET's palette:
// a header row is a disabled item, and the item option's palette is in the Disabled group,
// whose paler text would shade the row lighter than its pinned copy.
static void dayListPaintHeader(QPainter *p, const QRect &r, const QPalette &pal) {
    const QColor base = pal.color(QPalette::Window);
    const QColor ink = pal.color(QPalette::WindowText);
    const double t = 0.07;
    const QColor band = QColor::fromRgbF(base.redF() + (ink.redF() - base.redF()) * t,
                                         base.greenF() + (ink.greenF() - base.greenF()) * t,
                                         base.blueF() + (ink.blueF() - base.blueF()) * t);
    p->fillRect(r, band);
    QColor line = pal.color(QPalette::Mid);
    line.setAlpha(110);
    p->fillRect(QRect(r.left(), r.bottom(), r.width(), 1), line);
}

// Paints the item chrome under a transparent cell: the selection, focus and alternate-row
// treatment the platform style gives a list item, with the (empty) text and icon left out, and
// the row separator when the list asked for one. A header row gets the header band instead,
// and never any item state: it cannot be selected, hovered or focused.
class DayListDelegate : public QStyledItemDelegate {
public:
    QListView *view; DayListModel *model; bool separators;
    DayListDelegate(QListView *v, DayListModel *m, bool sep) : QStyledItemDelegate(v), view(v), model(m), separators(sep) {}
    // Every row spans the viewport; its height is the model's (`Uniform` lists ask once).
    QSize sizeHint(const QStyleOptionViewItem &, const QModelIndex &index) const override {
        return QSize(view->viewport()->width(), model->heightOf(index.row()));
    }
    void paint(QPainter *p, const QStyleOptionViewItem &option, const QModelIndex &index) const override {
        // A supplementary row is the list's own content (docs/list.md "Header, footer and empty
        // state"): no highlight, hover, focus or separator, nothing under Day's cell at all.
        if (model->isSupplement(index.row())) return;
        if (model->isHeader(index.row())) {
            dayListPaintHeader(p, option.rect, view->viewport()->palette());
            return;
        }
        QStyleOptionViewItem opt(option);
        initStyleOption(&opt, index);
        opt.text.clear();
        opt.icon = QIcon();
        opt.features &= ~(QStyleOptionViewItem::HasDisplay | QStyleOptionViewItem::HasDecoration);
        const QWidget *w = option.widget;
        (w ? w->style() : QApplication::style())->drawControl(QStyle::CE_ItemViewItem, &opt, p, w);
        // The row above a header leaves the edge to the header's own hairline, and the row
        // above a supplementary row draws none: nothing separates the list from its footer.
        if (separators && index.row() + 1 < model->n && !model->isInert(index.row() + 1)) {
            QColor line = opt.palette.color(QPalette::Mid);
            line.setAlpha(110);
            p->fillRect(QRect(opt.rect.left(), opt.rect.bottom(), opt.rect.width(), 1), line);
        }
    }
};

// The pinned copy of the current section's header (docs/list.md "Sections",
// `Cap::ListSections` = Emulated): QListView has no sticky group rows, so a sectioned list keeps
// ONE extra cell of its own over the top of the viewport, bound by the Rust side to the header
// of the section the topmost row belongs to and placed by `DayListView::placePin`. It paints
// the header band under Day's content, so the rows scrolling beneath it never show through, and
// it takes the presses that land on it: a click on the pinned header must not select the row
// it covers. Wheel events still reach the view.
class DayListPin : public QWidget {
public:
    explicit DayListPin(QWidget *parent) : QWidget(parent) { hide(); }
protected:
    void paintEvent(QPaintEvent *) override {
        QPainter p(this);
        dayListPaintHeader(&p, rect(), palette());
    }
    void mousePressEvent(QMouseEvent *e) override { e->accept(); }
    void mouseReleaseEvent(QMouseEvent *e) override { e->accept(); }
    void mouseDoubleClickEvent(QMouseEvent *e) override { e->accept(); }
    void mouseMoveEvent(QMouseEvent *e) override { e->accept(); }
};

class DayListView;
// The list whose viewport took the last left press, until the button is released or a drag
// begins — see `DayListDragWatcher`.
static DayListView *g_list_pressed = nullptr;
static QPoint g_list_press_global;

class DayListView : public QListView {
public:
    uint64_t node;
    DayListModel *m;
    DayListSelectionCb onSelect = nullptr;
    DayListCanMoveCb can = nullptr;
    DayListMoveCb commit = nullptr;
    DayListWindowCb onWindow = nullptr;
    // The reader started a scroll (docs/list.md "Following the end"): `readerScrolled`.
    void (*onReader)(uint64_t node) = nullptr;
    // A programmatic selection sync (or a model delta) must not echo back as a report.
    bool syncing = false;
    // The row under the last left press, and the row a drag in flight carries. A reorderable
    // list need not be selectable (docs/list.md), and a non-selectable view has no selection
    // to drag, so the pressed row is what the drag takes.
    int pressedRow = -1;
    int dragRow = -1;
    // The cells currently placed over rows, both ways: the pool on the Rust side decides which
    // row a cell shows; the view only keeps each where its row is.
    QHash<int, QWidget *> placed;
    QHash<QWidget *, int> rowOfCell;
    // Height changes are coalesced into one relayout per loop turn: every change is a full
    // `doItemsLayout` on a non-uniform view, and a fill lays out a whole window of rows.
    int dirtyLo = -1, dirtyHi = -1;
    bool flushPosted = false;
    // A sectioned list's pinned header (`DayListPin`), made on the Rust side's first ask; the
    // header row it was last bound to and the height Day laid it at.
    DayListPin *pin = nullptr;
    int pinRow = -1;
    int pinHeight = 0;
    // The last programmatic row scroll (docs/list.md "Programmatic scrolling"): its row (-1 =
    // the end of the content), alignment and animation. `scrollQueued` holds it behind a height
    // relayout still to come, so it lands on the rows as they will be laid; `settling` keeps
    // re-aiming it while the rows it brought into view are measured (`Automatic` rows and
    // supplementary ones change height once Day lays them), until the user scrolls, a newer
    // request arrives, or `settleTimer` runs out with nothing left to measure. Re-aiming stops
    // too once the row count moves away from `scrollCount`, the count the request was made
    // for: a glide to the end does not chase an end that rows appended meanwhile pushed away
    // (an `on_end_reached` that appends would never let it stop; `follow_end` asks again).
    int scrollRow = -1;
    int scrollCount = 0;
    int scrollAlign = 0;
    bool scrollAnimated = false;
    bool scrollQueued = false;
    bool settling = false;
    QTimer settleTimer;
    DayScrollGlide glide;

    DayListView(uint64_t n, int rowH, bool reorderable, bool separators) : node(n) {
        m = new DayListModel(rowH, reorderable, this);
        setModel(m);
        setFrameShape(QFrame::NoFrame);
        setItemDelegate(new DayListDelegate(this, m, separators));
        setUniformItemSizes(true);
        setSpacing(0);
        setHorizontalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
        setVerticalScrollMode(QAbstractItemView::ScrollPerPixel);
        setResizeMode(QListView::Adjust);
        // SinglePass: Batched lays the rows out across timer ticks and the scroll range is wrong
        // until it finishes. A full pass over a million rows measured ~30 ms.
        setLayoutMode(QListView::SinglePass);
        // Transparent like the scroll piece (day_qt_scroll_new): content behind the list shows
        // through, and — the same rule — never a stylesheet, or the bars stop being native.
        viewport()->setAutoFillBackground(false);
        viewport()->setBackgroundRole(QPalette::NoRole);
        connect(selectionModel(), &QItemSelectionModel::selectionChanged, this,
                [this](const QItemSelection &, const QItemSelection &) {
                    paintSelection();
                    if (syncing || !onSelect) return;
                    std::vector<int> rows = selectedRows();
                    onSelect(node, rows.data(), static_cast<int>(rows.size()));
                });
        settleTimer.setSingleShot(true);
        settleTimer.setInterval(150);
        connect(&settleTimer, &QTimer::timeout, this, [this] { settling = false; });
        // Every scroll the user drives through the bar (a wheel step, a key, a thumb drag, a
        // page click) is an action; a programmatic value change is not. The user wins. The
        // action comes with the slider already where it goes and the value not yet there, so
        // one that moves the list is the reader's own scroll (a wheel step at the end is not).
        connect(verticalScrollBar(), &QAbstractSlider::actionTriggered, this, [this](int) {
            userScrolled();
            if (verticalScrollBar()->sliderPosition() != verticalScrollBar()->value()) readerScrolled();
        });
    }

    // The user took over the scrolling: a running glide stops where it is, and a settling
    // request stops re-aiming.
    void userScrolled() {
        glide.stop();
        settling = false;
        scrollQueued = false;
        settleTimer.stop();
    }

    // The reader moved the list themselves: a wheel, the scroll bar (both through the bar's
    // `actionTriggered`), or a key that scrolled (`keyPressEvent`).
    void readerScrolled() {
        if (onReader) onReader(node);
    }

    // The scroll value that puts the requested row where its alignment says, with the rows as
    // they are laid now (a pending item layout runs first). The end of the content is the
    // bottom of the range, past a footer or a bottom padding row, which are rows.
    int scrollTarget() {
        executeDelayedItemsLayout();
        QScrollBar *sb = verticalScrollBar();
        if (scrollRow < 0) return sb->maximum();
        if (scrollRow >= m->n) return sb->value();
        const QRect r = visualRect(m->index(scrollRow));
        // A row under a pinned section header is covered by the header's copy (docs/list.md
        // "Sections"): the row lands below it.
        int inset = 0;
        if (!m->headers.empty() && !m->isHeader(scrollRow)) {
            const int h = m->headerFor(scrollRow);
            if (h >= 0) inset = m->heightOf(h);
        }
        return day_qt_aligned_offset(r.top() + sb->value(), r.height(), viewport()->height(), sb->value(),
                                     sb->maximum(), scrollAlign, inset);
    }
    // Scroll to the request now: a glide for an animated one that has somewhere to go, a jump
    // otherwise. Either way it ends with a window report, which the Rust side turns into the
    // viewport report a scroll owes (docs/list.md "Visible rows").
    void runScroll() {
        scrollQueued = false;
        const int to = scrollTarget();
        QScrollBar *sb = verticalScrollBar();
        if (scrollAnimated && to != sb->value()) {
            glide.start(sb, to, [this] {
                // Rows laid during the glide may have moved the target: land on it, unless
                // the rows themselves changed (see `scrollCount`).
                if (m->n == scrollCount) {
                    const int again = scrollTarget();
                    if (again != verticalScrollBar()->value()) verticalScrollBar()->setValue(again);
                    settleTimer.start();
                } else {
                    settling = false;
                }
                notifyWindow();
            });
            return;
        }
        glide.stop();
        if (to != sb->value()) sb->setValue(to);
        notifyWindow();
    }
    // A row scroll (`Toolkit::list_scroll`): replaces any earlier one, and waits for a height
    // relayout already queued this turn, so it aims at the rows as they will be laid.
    void requestScroll(int row, int align, bool animated) {
        glide.stop();
        scrollRow = row;
        scrollCount = m->n;
        scrollAlign = align;
        scrollAnimated = animated;
        settling = true;
        settleTimer.start();
        if (flushPosted) {
            scrollQueued = true;
            return;
        }
        runScroll();
    }

    // A splice that does not fit the rows the view holds (`day_qt_splice_fits`): reload to
    // `count` rows instead, keeping the scroll position and, by index, the selection and the
    // current row, which is what a reload (`day_qt_list_set_count`) keeps too.
    void resetTo(int count) {
        QScrollBar *sb = verticalScrollBar();
        const int value = sb->value();
        const std::vector<int> selected = selectedRows();
        const int current = currentIndex().isValid() ? currentIndex().row() : -1;
        syncing = true;
        m->resetTo(count);
        executeDelayedItemsLayout();
        QItemSelection sel;
        for (int r : selected)
            if (r < m->n) sel.select(m->index(r), m->index(r));
        selectionModel()->select(sel, QItemSelectionModel::ClearAndSelect);
        if (current >= 0 && current < m->n)
            selectionModel()->setCurrentIndex(m->index(current), QItemSelectionModel::NoUpdate);
        syncing = false;
        sb->setValue(value);
        paintSelection();
        placeAll();
    }

    // Run a pending item layout now, so geometry questions answer for the current rows.
    void layoutNow() { executeDelayedItemsLayout(); }

    // A section header or a supplementary row is never part of the selection Day hears about,
    // whatever a range swept over.
    std::vector<int> selectedRows() const {
        std::vector<int> rows;
        for (const QModelIndex &ix : selectionModel()->selectedRows())
            if (!m->isInert(ix.row())) rows.push_back(ix.row());
        std::sort(rows.begin(), rows.end());
        return rows;
    }

    // A selected row's cell reads in the highlighted text color: the delegate paints the
    // highlight behind the cell, and the cell's own labels would otherwise keep the plain text
    // color over it (black on blue in light mode). Only the placed cells, never the source.
    // The fill comes from the Active color group only while the list has the keyboard focus in
    // the active window (QAbstractItemView drops State_Active from an item's option otherwise),
    // so the text is chosen for the group the fill is painted from, and `focusInEvent`,
    // `focusOutEvent` and `changeEvent` choose it again when that changes. On macOS the style
    // paints the unfocused selection in the system's unemphasized grey whatever the palette's
    // Inactive highlight says, and AppKit's own rows keep their text colors on it, so the cell
    // keeps its plain colors there. A group whose highlighted text does not read on its own
    // highlight (both light or both dark) keeps them too.
    void paintOne(int row, QWidget *w) {
        if (!selectionModel()->isSelected(m->index(row))) {
            w->setPalette(QPalette());
            return;
        }
        const QPalette base = palette();
        const QPalette::ColorGroup cg =
            hasFocus() && isActiveWindow() ? QPalette::Active : QPalette::Inactive;
        const QColor on = base.color(cg, QPalette::HighlightedText);
        const QColor fill = base.color(cg, QPalette::Highlight);
        bool plain = std::abs(on.lightness() - fill.lightness()) < 96;
#ifdef Q_OS_MACOS
        if (cg == QPalette::Inactive) plain = true;
#endif
        if (plain) {
            w->setPalette(QPalette());
            return;
        }
        QPalette p = w->palette();
        p.setColor(QPalette::WindowText, on);
        p.setColor(QPalette::Text, on);
        w->setPalette(p);
    }
    void paintSelection() {
        for (auto it = placed.cbegin(); it != placed.cend(); ++it) paintOne(it.key(), it.value());
    }

    // Put `cell` over `row` (a cell coming from another row leaves it). The palette reset
    // matters: a cell recycled from a selected row must not keep the highlighted text color.
    void place(int row, QWidget *cell) {
        if (cell->parentWidget() != viewport()) cell->setParent(viewport());
        const auto old = rowOfCell.constFind(cell);
        if (old != rowOfCell.constEnd()) placed.remove(old.value());
        placed.insert(row, cell);
        rowOfCell.insert(cell, row);
        cell->setGeometry(visualRect(m->index(row)));
        paintOne(row, cell);
        cell->show();
    }
    // The cell left its row for the pool: hidden, parented where it is, never deleted.
    void park(QWidget *cell) {
        const auto it = rowOfCell.constFind(cell);
        if (it != rowOfCell.constEnd()) {
            placed.remove(it.value());
            rowOfCell.erase(it);
        }
        cell->hide();
    }
    void placeAll() {
        for (auto it = placed.cbegin(); it != placed.cend(); ++it)
            it.value()->setGeometry(visualRect(m->index(it.key())));
        placePin();
    }
    // Keep the pinned header where the section it heads wants it: hidden while its own row is
    // fully in view at or below the top (the real header shows), else at the top of the
    // viewport, pushed up by the next section's header as that one arrives, so the two never
    // overlap. Everything is measured from the row the pin is BOUND to, so a pin the Rust side
    // has not rebound yet after a scroll is always either right or out of sight.
    void placePin() {
        if (!pin) return;
        if (pinRow < 0 || pinRow >= m->n || !m->isHeader(pinRow) || pinHeight <= 0) {
            pin->hide();
            return;
        }
        if (visualRect(m->index(pinRow)).top() >= 0) {
            pin->hide();
            return;
        }
        int y = 0;
        const int next = m->headerAfter(pinRow);
        if (next >= 0 && next < m->n) y = std::min(0, visualRect(m->index(next)).top() - pinHeight);
        if (y <= -pinHeight) {
            pin->hide();
            return;
        }
        pin->setGeometry(0, y, viewport()->width(), pinHeight);
        pin->raise();
        pin->show();
    }
    void notifyWindow() {
        if (onWindow) onWindow(node);
    }

    // Row `row` is `h` tall: queue the relayout (see `dirtyLo`). A header's height is also
    // the guess for the headers not laid yet.
    void noteHeight(int row, int h) {
        if (row < 0 || row >= m->n || h <= 0) return;
        if (m->isHeader(row) && m->headerEstimate != h) {
            m->headerEstimate = h;
            markDirty(0, m->n - 1);
        }
        const auto it = m->heights.constFind(row);
        if (it != m->heights.constEnd() && *it == h) return;
        m->heights.insert(row, h);
        markDirty(row, row);
    }
    void markDirty(int lo, int hi) {
        dirtyLo = dirtyLo < 0 ? lo : std::min(dirtyLo, lo);
        dirtyHi = std::max(dirtyHi, hi);
        if (flushPosted) return;
        flushPosted = true;
        QTimer::singleShot(0, this, [this] { flushHeights(); });
    }
    // One relayout for every height that changed this turn, keeping the row at the top of the
    // viewport where it was: Qt keeps the pixel offset, so a row above the viewport growing
    // would otherwise slide the content under the pointer.
    //
    // A row scroll waiting on this relayout runs right after it; one still settling is aimed
    // again instead of anchoring the top row (its row, not the top one, is what must stay put),
    // and a running glide is left alone: it lands on the re-aimed target when it ends. The
    // window report afterwards carries the new content height to the viewport report.
    void flushHeights() {
        flushPosted = false;
        if (dirtyLo < 0) {
            if (scrollQueued) runScroll();
            return;
        }
        const QModelIndex top = indexAt(QPoint(1, 1));
        const int anchorRow = top.isValid() ? top.row() : -1;
        const int anchorY = anchorRow >= 0 ? visualRect(top).top() : 0;
        const int lo = dirtyLo, hi = dirtyHi;
        dirtyLo = dirtyHi = -1;
        m->heightsChanged(lo, hi);
        doItemsLayout();
        if (scrollQueued) {
            runScroll();
        } else if (settling && !glide.running() && m->n == scrollCount) {
            const int to = scrollTarget();
            if (to != verticalScrollBar()->value()) verticalScrollBar()->setValue(to);
            settleTimer.start();
        } else if (!glide.running() && anchorRow >= 0 && anchorRow < m->n) {
            const int ny = visualRect(m->index(anchorRow)).top();
            if (ny != anchorY) verticalScrollBar()->setValue(verticalScrollBar()->value() + (ny - anchorY));
        }
        placeAll();
        notifyWindow();
    }

    // Where a drop at `pos` lands, as the index Day's `move_row(from, to)` wants: the row the
    // dragged one ends up AT after it is removed and re-inserted (Vec::remove + insert).
    int dropTarget(const QPoint &pos, int from) {
        const int n = m->n;
        QModelIndex ix = indexAt(pos);
        if (!ix.isValid()) return n - 1;
        const int r = ix.row();
        const QRect rc = visualRect(ix);
        const bool below = pos.y() >= rc.center().y();
        if (r > from) return below ? r : r - 1;
        if (r < from) return below ? r + 1 : r;
        return from;
    }

    // Begin the reorder drag of the current row (from `DayListDragWatcher`).
    void beginDrag() { startDrag(Qt::MoveAction); }

    // A row scrolled to the top of a sectioned list lands under the pinned header of its
    // section: scroll on until it clears the pin (docs/list.md "Sections"). The covered height
    // is the header row's own, which the pin copies. Every reveal comes through here: the
    // keyboard walker's, `day_qt_list_scroll_to_row`'s, a click's. And so does Qt's own reveal of
    // a new current row (`QAbstractItemView::currentChanged` under `autoScroll`), which a model
    // delta or the app's selection sync (`syncing`) causes without the reader asking to see that
    // row: an insert above a selected row, or a selection re-applied at its row's new index, would
    // otherwise scroll the list to the selection (docs/list.md "Selection").
    void scrollTo(const QModelIndex &ix, ScrollHint hint = EnsureVisible) override {
        if (syncing) return;
        QListView::scrollTo(ix, hint);
        if (m->headers.empty() || !ix.isValid() || hint == PositionAtBottom) return;
        const int h = m->headerFor(ix.row());
        if (h < 0 || h == ix.row()) return;
        const QRect head = visualRect(m->index(h));
        if (head.top() >= 0) return; // the header row itself is in view: no pin
        const int top = visualRect(ix).top();
        if (top < head.height())
            verticalScrollBar()->setValue(verticalScrollBar()->value() - (head.height() - top));
    }

protected:
    // The selection's fill follows the list's focus and the window's activation, and the
    // selected cells' text follows the fill (paintOne).
    void focusInEvent(QFocusEvent *e) override {
        QListView::focusInEvent(e);
        paintSelection();
    }
    void focusOutEvent(QFocusEvent *e) override {
        QListView::focusOutEvent(e);
        paintSelection();
    }
    void changeEvent(QEvent *e) override {
        QListView::changeEvent(e);
        if (e->type() == QEvent::ActivationChange) paintSelection();
    }

    // The keyboard walker passes over header rows and supplementary rows the way it was going
    // (docs/list.md "Sections", "Header, footer and empty state"); one with nowhere to go that
    // way — Up from a section's first row under the list's first header — stays on the row it
    // is on.
    QModelIndex moveCursor(CursorAction action, Qt::KeyboardModifiers mods) override {
        const QModelIndex ix = QListView::moveCursor(action, mods);
        if (!ix.isValid() || !m->isInert(ix.row())) return ix;
        const bool back = action == MoveUp || action == MoveLeft || action == MovePrevious ||
                          action == MovePageUp || action == MoveEnd;
        for (int step : {back ? -1 : 1, back ? 1 : -1}) {
            int r = ix.row();
            while (r >= 0 && r < m->n && m->isInert(r)) r += step;
            if (r >= 0 && r < m->n) {
                // The reverse walk is only for Home and End, which name a place, not a way.
                if (step != (back ? -1 : 1) && action != MoveHome && action != MoveEnd) break;
                return m->index(r);
            }
        }
        return currentIndex();
    }
    void scrollContentsBy(int dx, int dy) override {
        QListView::scrollContentsBy(dx, dy);
        placeAll();
        notifyWindow();
    }
    void resizeEvent(QResizeEvent *e) override {
        QListView::resizeEvent(e);
        placeAll();
        notifyWindow();
    }
    // After every relayout (a count change, a height change, a resize): the rows moved.
    void updateGeometries() override {
        QListView::updateGeometries();
        placeAll();
    }
    // A wheel step stops a programmatic glide where it is (docs/scroll.md "Animated
    // scroll_to"), before the step itself moves the bar; so do a press and a key.
    void wheelEvent(QWheelEvent *e) override {
        userScrolled();
        QListView::wheelEvent(e);
    }
    // A key that moves the cursor scrolls it into view through `scrollTo`, a programmatic
    // value change; one that moved the list is the reader's own scroll.
    void keyPressEvent(QKeyEvent *e) override {
        userScrolled();
        const int before = verticalScrollBar()->value();
        QListView::keyPressEvent(e);
        if (verticalScrollBar()->value() != before) readerScrolled();
    }
    void mousePressEvent(QMouseEvent *e) override {
        userScrolled();
        QListView::mousePressEvent(e);
        // The press lands on the row's cell first and propagates here; Qt's click-to-focus
        // walk does not reach this view through the cell, so the list takes focus itself —
        // the keyboard walker and the focused selection color depend on it.
        if (!hasFocus()) setFocus(Qt::MouseFocusReason);
        // Arm the drag watcher: the moves that follow this press will not reach this view
        // (a QLabel in the row swallows them), so the watcher starts the drag for it. A section
        // header or a supplementary row never starts one (docs/list.md).
        const QModelIndex pressed = indexAt(e->position().toPoint());
        pressedRow = pressed.isValid() && !m->isInert(pressed.row()) ? pressed.row() : -1;
        if (dragEnabled() && e->button() == Qt::LeftButton && pressedRow >= 0) {
            g_list_pressed = this;
            g_list_press_global = e->globalPosition().toPoint();
        }
    }
    void mouseReleaseEvent(QMouseEvent *e) override {
        g_list_pressed = nullptr;
        QListView::mouseReleaseEvent(e);
    }
    // The drag pixmap is the row's own cell: the delegate paints nothing over it, so the
    // view's default pixmap would be blank.
    void startDrag(Qt::DropActions supported) override {
        // The pressed row leads: it is the row under the pointer when the drag began, and the
        // only row there is when the list is not selectable.
        QModelIndexList idx;
        if (pressedRow >= 0 && pressedRow < m->n) idx.append(m->index(pressedRow));
        for (const QModelIndex &ix : selectionModel()->selectedRows())
            if (ix.row() != pressedRow) idx.append(ix);
        if (idx.isEmpty()) return;
        dragRow = idx.first().row();
        QMimeData *mime = m->mimeData(idx);
        QDrag *drag = new QDrag(this);
        drag->setMimeData(mime);
        if (QWidget *w = placed.value(dragRow, nullptr)) drag->setPixmap(w->grab());
        drag->exec(supported, Qt::MoveAction);
        dragRow = -1;
        setState(NoState);
    }
    // Every hovered slot is vetted synchronously through the app's guard (docs/list.md):
    // a denied slot shows Qt's no-drop cursor and no indicator.
    void dragMoveEvent(QDragMoveEvent *e) override {
        QListView::dragMoveEvent(e);
        const int from = dragRow;
        if (from < 0 || !can || can(node, from, dropTarget(e->position().toPoint(), from)) < 0)
            e->ignore();
    }
    // The drop commits through Day's own model, never through the view's internal move: Day's
    // rows rebind into the placed cells in the new order on the reload that follows.
    void dropEvent(QDropEvent *e) override {
        const int from = dragRow;
        const int accepted = (from >= 0 && can) ? can(node, from, dropTarget(e->position().toPoint(), from)) : -1;
        if (accepted >= 0 && accepted != from && commit) {
            commit(node, from, accepted);
            e->acceptProposedAction();
        } else {
            e->ignore();
        }
        stopAutoScroll();
        setState(NoState);
        viewport()->update();
    }
};

// Starts a list's reorder drag once a press on one of its rows travels past the platform's
// drag distance. An application-level filter, because the moves that follow the press are
// delivered to the widget under the press — a QLabel in the row — which swallows them, so the
// view's own drag detection (in its mouseMoveEvent) never runs. The press itself propagates
// to the view, which is where the watcher is armed.
class DayListDragWatcher : public QObject {
protected:
    bool eventFilter(QObject *o, QEvent *ev) override {
        if (!g_list_pressed) return false;
        if (ev->type() == QEvent::MouseButtonRelease) {
            g_list_pressed = nullptr;
            return false;
        }
        if (ev->type() != QEvent::MouseMove || !qobject_cast<QWidget *>(o)) return false;
        auto *me = static_cast<QMouseEvent *>(ev);
        if (!(me->buttons() & Qt::LeftButton)) {
            g_list_pressed = nullptr;
            return false;
        }
        const QPoint gp = me->globalPosition().toPoint();
        if ((gp - g_list_press_global).manhattanLength() < QApplication::startDragDistance())
            return false;
        DayListView *l = g_list_pressed;
        g_list_pressed = nullptr;
        l->beginDrag();
        return false;
    }
};

// `separators`: -1 = the platform default (none on a desktop), 0 = off, 1 = on.
void *day_qt_list_new(uint64_t node, int row_h, int selectable, int multi, int reorderable, int separators,
                      DayListSelectionCb on_select, void (*on_activate)(uint64_t, int), DayListCanMoveCb can,
                      DayListMoveCb mv, DayListWindowCb on_window) {
    static bool watching = false;
    if (!watching) {
        watching = true;
        qApp->installEventFilter(new DayListDragWatcher());
    }
    auto *l = new DayListView(node, row_h, reorderable != 0, separators == 1);
    l->onSelect = on_select;
    l->onWindow = on_window;
    QObject::connect(l, &QAbstractItemView::activated, l, [node, on_activate](const QModelIndex &ix) {
        if (on_activate && ix.isValid()) on_activate(node, ix.row());
    });
    l->can = can;
    l->commit = mv;
    l->setSelectionMode(!selectable ? QAbstractItemView::NoSelection
                        : multi     ? QAbstractItemView::ExtendedSelection
                                    : QAbstractItemView::SingleSelection);
    if (reorderable) {
        l->setDragEnabled(true);
        l->setAcceptDrops(true);
        l->setDropIndicatorShown(true);
        l->setDragDropMode(QAbstractItemView::InternalMove);
        l->setDefaultDropAction(Qt::MoveAction);
    }
    return l;
}

// Bring the row count to `n`: one insert or one remove of the difference, no per-row work.
// A row Qt drops that was selected fires no selection report (`syncing`).
void day_qt_list_set_count(void *w, int n) {
    auto *l = static_cast<DayListView *>(w);
    if (n == l->m->n) return;
    l->syncing = true;
    l->m->setCount(n);
    l->syncing = false;
}

// One sequential row delta (`ListPatch::Splice`): kind 0 = insert at `a`, 1 = remove `a`,
// 2 = move `a` to `b`. Selection and the current row follow their rows. Returns the count after.
int day_qt_list_splice(void *w, int kind, int a, int b) {
    auto *l = static_cast<DayListView *>(w);
    l->syncing = true;
    switch (kind) {
    case 0: l->m->insertAt(a); break;
    case 1: l->m->removeAt(a); break;
    case 2: l->m->moveRow(a, b); break;
    default: break;
    }
    l->syncing = false;
    return l->m->n;
}

// A whole `ListPatch::Splice` (docs/list.md "Keyed updates"): `count` sequential `kind, a, b`
// triples, as `day_qt_list_splice` takes one, after which the source holds `final_len` rows.
// Applied delta by delta through beginInsertRows / beginRemoveRows / beginMoveRows when they
// fit the rows the view holds now and end at `final_len` (`day_qt_splice_fits`); otherwise the
// view is told nothing about them and reloads to `final_len` rows with a model reset that keeps
// the scroll position. Returns 1 when the deltas were applied, 0 for the reload.
int day_qt_list_splice_all(void *w, const int *triples, int count, int final_len) {
    auto *l = static_cast<DayListView *>(w);
    if (!day_qt_splice_fits(l->m->n, triples, count, final_len)) {
        l->resetTo(final_len);
        return 0;
    }
    l->syncing = true;
    for (int i = 0; i < count; ++i) {
        const int kind = triples[3 * i], a = triples[3 * i + 1], b = triples[3 * i + 2];
        switch (kind) {
        case 0: l->m->insertAt(a); break;
        case 1: l->m->removeAt(a); break;
        default: l->m->moveRow(a, b); break;
        }
    }
    l->syncing = false;
    return 1;
}

// The list's supplementary rows (docs/list.md "Header, footer and empty state"), in display rows
// (any order; duplicates and rows past the count are dropped). They take no flags and no chrome,
// and size to what Day lays them at even in a `Uniform` list, so the view stops assuming
// uniform rows once there is one.
void day_qt_list_set_supplements(void *w, const int *rows, int n) {
    auto *l = static_cast<DayListView *>(w);
    std::vector<int> supplements;
    supplements.reserve(n > 0 ? n : 0);
    for (int i = 0; i < n; ++i)
        if (rows[i] >= 0 && rows[i] < l->m->n) supplements.push_back(rows[i]);
    std::sort(supplements.begin(), supplements.end());
    supplements.erase(std::unique(supplements.begin(), supplements.end()), supplements.end());
    if (supplements == l->m->supplements) return;
    l->m->supplements = std::move(supplements);
    if (!l->m->supplements.empty()) l->setUniformItemSizes(false);
    l->syncing = true;
    for (int r : l->m->supplements) l->selectionModel()->select(l->m->index(r), QItemSelectionModel::Deselect);
    l->syncing = false;
    if (l->m->n > 0) l->markDirty(0, l->m->n - 1);
}

// What the list shows (docs/list.md "Visible rows"): the first and last rows with any part in
// the viewport, in the view's own rows, and the distance from the viewport's bottom edge to the
// content's (the vertical bar's `maximum() - value()`: the list scrolls per pixel), after any
// pending item layout. Returns 0, reporting nothing, with no rows or before the view has a
// height.
int day_qt_list_viewport(void *w, int *first, int *last, double *end_distance) {
    auto *l = static_cast<DayListView *>(w);
    *first = 0;
    *last = 0;
    *end_distance = 0.0;
    const int n = l->m->n;
    const int h = l->viewport()->height();
    if (n == 0 || h <= 0) return 0;
    l->layoutNow();
    const QModelIndex a = l->indexAt(QPoint(1, 0));
    const QModelIndex b = l->indexAt(QPoint(1, h - 1));
    *first = a.isValid() ? a.row() : 0;
    *last = b.isValid() ? b.row() : n - 1;
    if (*last < *first) *last = *first;
    QScrollBar *sb = l->verticalScrollBar();
    *end_distance = std::max(0, sb->maximum() - sb->value());
    return 1;
}

// Scroll to row `row` (-1: the end of the content) aligned as `align` says (`RowAlign`: 0 =
// Nearest, 1 = Start, 2 = Center, 3 = End), gliding when `animated` (docs/list.md
// "Programmatic scrolling"). Waits for a height relayout queued this turn; ends with a window
// report.
void day_qt_list_scroll(void *w, int row, int align, int animated) {
    auto *l = static_cast<DayListView *>(w);
    if (row >= l->m->n) row = l->m->n - 1;
    l->requestScroll(row < 0 ? -1 : row, align, animated != 0);
}

// Rows of different heights (`RowHeight::Automatic`): the view stops assuming every row is as
// tall as the first, and each row takes the height `day_qt_list_set_row_height` gives it.
void day_qt_list_set_automatic(void *w) {
    static_cast<DayListView *>(w)->setUniformItemSizes(false);
}

// Row `row` is `height` tall: Day laid its content at that height. Coalesced into one relayout
// per loop turn; the cells below move with their rows.
void day_qt_list_set_row_height(void *w, int row, int height) {
    static_cast<DayListView *>(w)->noteHeight(row, height);
}

// The height of a row Day has not measured yet (the running average of the ones it has).
void day_qt_list_set_estimate(void *w, int height) {
    auto *l = static_cast<DayListView *>(w);
    if (height <= 0 || height == l->m->estimate) return;
    l->m->estimate = height;
    if (l->m->n > 0) l->markDirty(0, l->m->n - 1);
}

// Forget every measured height (a reload reorders the rows under them); the window is
// re-seeded from the Rust side's token-keyed cache right after.
void day_qt_list_clear_heights(void *w) {
    auto *l = static_cast<DayListView *>(w);
    if (l->m->heights.isEmpty()) return;
    l->m->heights.clear();
    if (l->m->n > 0) l->markDirty(0, l->m->n - 1);
}

// Show Day's cell over row `row`; the view keeps it there through every scroll and relayout.
void day_qt_list_place_cell(void *w, int row, void *cell) {
    auto *l = static_cast<DayListView *>(w);
    if (row < 0 || row >= l->m->n) return;
    l->place(row, static_cast<QWidget *>(cell));
}

// The cell went back to the pool: hidden, kept.
void day_qt_list_park_cell(void *w, void *cell) {
    static_cast<DayListView *>(w)->park(static_cast<QWidget *>(cell));
}

// How many cells sit over rows right now (tests).
int day_qt_list_placed_count(void *w) {
    return static_cast<DayListView *>(w)->placed.size();
}

// The row's frame in viewport coordinates — what the cell is laid out to.
void day_qt_list_cell_frame(void *w, int row, int *x, int *y, int *width, int *height) {
    auto *l = static_cast<DayListView *>(w);
    *x = *y = *width = *height = 0;
    if (row < 0 || row >= l->m->n) return;
    const QRect r = l->visualRect(l->m->index(row));
    *x = r.x(); *y = r.y(); *width = r.width(); *height = r.height();
}

// The rows on screen, so the ones coming into view get built before they are looked at.
void day_qt_list_visible_rows(void *w, int *first, int *last) {
    auto *l = static_cast<DayListView *>(w);
    *first = 0; *last = -1;
    const int n = l->m->n;
    if (n == 0) return;
    const int h = l->viewport()->height();
    if (h <= 0) return;
    QModelIndex a = l->indexAt(QPoint(1, 1));
    QModelIndex b = l->indexAt(QPoint(1, std::max(0, h - 1)));
    *first = a.isValid() ? a.row() : 0;
    *last = b.isValid() ? b.row() : n - 1;
}

double day_qt_list_viewport_width(void *w) {
    return static_cast<DayListView *>(w)->viewport()->width();
}

// The scrolls the reader starts (docs/list.md "Following the end", `DayListView::readerScrolled`).
void day_qt_list_on_reader_scroll(void *w, void (*cb)(uint64_t node)) {
    static_cast<DayListView *>(w)->onReader = cb;
}

void day_qt_list_on_viewport_resized(void *w, void (*cb)(void *)) {
    auto *l = static_cast<DayListView *>(w);
    auto *f = new DayPaneResizeFilter(l, cb);
    f->setParent(l->viewport());
    l->viewport()->installEventFilter(f);
}

// Programmatic selection sync (docs/list.md): no echo, and the cells repaint. Contiguous rows
// go as one range, so a thousand selected rows are a handful of ranges, not a thousand selects.
void day_qt_list_set_selected(void *w, const int *rows, int n) {
    auto *l = static_cast<DayListView *>(w);
    const int count = l->m->n;
    std::vector<int> sorted;
    for (int i = 0; i < n; ++i) if (rows[i] >= 0 && rows[i] < count) sorted.push_back(rows[i]);
    std::sort(sorted.begin(), sorted.end());
    sorted.erase(std::unique(sorted.begin(), sorted.end()), sorted.end());
    QItemSelection sel;
    for (size_t i = 0; i < sorted.size();) {
        size_t j = i;
        while (j + 1 < sorted.size() && sorted[j + 1] == sorted[j] + 1) ++j;
        sel.select(l->m->index(sorted[i]), l->m->index(sorted[j]));
        i = j + 1;
    }
    l->syncing = true;
    l->selectionModel()->select(sel, QItemSelectionModel::ClearAndSelect);
    if (!sorted.empty()) l->selectionModel()->setCurrentIndex(l->m->index(sorted.back()), QItemSelectionModel::NoUpdate);
    l->syncing = false;
    l->paintSelection();
}

// Scroll `row` into view (docs/list.md), the least distance that shows it: a row already on
// screen stays exactly where it is. PositionAtTop moved even a fully visible row to the top, so
// an app that follows its own selection (Day News reveals the selected article) yanked the list
// out from under every click. AppKit's scrollRowToVisible behaves the same way as this.
void day_qt_list_scroll_to_row(void *w, int row) {
    auto *l = static_cast<DayListView *>(w);
    if (row >= 0 && row < l->m->n) l->scrollTo(l->m->index(row), QAbstractItemView::EnsureVisible);
}

void day_qt_list_scroll_to_end(void *w) { static_cast<DayListView *>(w)->scrollToBottom(); }

// --- list sections (docs/list.md "Sections") ---
// The header rows of a sectioned list, in display rows (any order; duplicates and rows past the
// count are dropped). They lose ItemIsEnabled and ItemIsSelectable, paint the header band, and
// size apart from the item rows: the view stops assuming uniform rows, since even a `Uniform`
// list's headers are as tall as their content. A changed set re-lays every row, and a pinned
// header whose row is no longer a header hides until it is rebound.
void day_qt_list_set_headers(void *w, const int *rows, int n) {
    auto *l = static_cast<DayListView *>(w);
    std::vector<int> headers;
    headers.reserve(n > 0 ? n : 0);
    for (int i = 0; i < n; ++i)
        if (rows[i] >= 0 && rows[i] < l->m->n) headers.push_back(rows[i]);
    std::sort(headers.begin(), headers.end());
    headers.erase(std::unique(headers.begin(), headers.end()), headers.end());
    if (headers == l->m->headers) return;
    l->m->headers = std::move(headers);
    l->setUniformItemSizes(false);
    // A row that turned into a header leaves the selection (an item held it before the
    // reload); quietly, as every model-side change here is.
    l->syncing = true;
    for (int h : l->m->headers) l->selectionModel()->select(l->m->index(h), QItemSelectionModel::Deselect);
    l->syncing = false;
    if (l->m->n > 0) l->markDirty(0, l->m->n - 1);
    l->placePin();
}

// The header of the section holding display row `row`: the nearest header at or before it, or
// -1 (no headers, or none that early).
int day_qt_list_header_for(void *w, int row) {
    return static_cast<DayListView *>(w)->m->headerFor(row);
}

// The pinned header's cell (`DayListPin`), made on the first ask: a viewport child the Rust side
// binds the current section's header into. Lives as long as the view.
void *day_qt_list_pin_cell(void *w) {
    auto *l = static_cast<DayListView *>(w);
    if (!l->pin) l->pin = new DayListPin(l->viewport());
    return l->pin;
}

// The pinned cell now shows header row `row` (-1: none), laid `height` tall; place it.
void day_qt_list_pin_bound(void *w, int row, int height) {
    auto *l = static_cast<DayListView *>(w);
    l->pinRow = row;
    l->pinHeight = height;
    l->placePin();
}

// --- focus (docs/focus.md) ---
// kind: 1 = gained, 0 = lost, 2 = submitted (line-edit return key).
typedef void (*DayFocusCb)(uint64_t node, int kind);

class DayFocusFilter : public QObject {
public:
    uint64_t node; DayFocusCb cb;
    DayFocusFilter(uint64_t n, DayFocusCb c) : node(n), cb(c) {}
protected:
    bool eventFilter(QObject *, QEvent *ev) override {
        if (ev->type() == QEvent::FocusIn) {
            cb(node, 1);
        } else if (ev->type() == QEvent::FocusOut) {
            // Popup grabs (menus, combo dropdowns) are transient — focus returns when they
            // close — so they are not reported as a loss.
            if (static_cast<QFocusEvent *>(ev)->reason() != Qt::PopupFocusReason) cb(node, 0);
        }
        return false; // observe only: never consume
    }
};

void day_qt_enable_focus(void *w, uint64_t node, DayFocusCb cb) {
    QWidget *widget = static_cast<QWidget *>(w);
    if (widget->property("dayFocusEnabled").toBool()) return;
    widget->setProperty("dayFocusEnabled", true);
    DayFocusFilter *f = new DayFocusFilter(node, cb);
    f->setParent(widget); // freed with the widget
    widget->installEventFilter(f);
    if (QLineEdit *e = qobject_cast<QLineEdit *>(widget))
        QObject::connect(e, &QLineEdit::returnPressed, [node, cb]() { cb(node, 2); });
}

// The keyboard focus indicator of a focusable Day view (docs/focus.md): Qt draws one for its
// own controls only. Shown when focus arrives from the keyboard (Tab, Backtab, a shortcut) and
// gone with the focus. On macOS a `QFocusFrame`, through which the style draws the system
// focus ring around the view; elsewhere a mouse-transparent overlay the style paints its focus
// rectangle on (`PE_FrameFocusRect`, which the style draws only after a keyboard focus change).
class DayFocusOverlay : public QWidget {
public:
    explicit DayFocusOverlay(QWidget *w) : QWidget(w) {
        setAttribute(Qt::WA_TransparentForMouseEvents);
        setFocusPolicy(Qt::NoFocus);
        setGeometry(w->rect());
        raise();
        show();
    }

protected:
    void paintEvent(QPaintEvent *) override {
        QWidget *w = parentWidget();
        if (!w) return;
        QPainter p(this);
        QStyleOptionFocusRect opt;
        opt.initFrom(w);
        opt.rect = rect();
        opt.state |= QStyle::State_HasFocus | QStyle::State_KeyboardFocusChange;
        opt.backgroundColor = w->palette().color(QPalette::Window);
        w->style()->drawPrimitive(QStyle::PE_FrameFocusRect, &opt, &p, w);
    }
};

class DayFocusRing : public QObject {
public:
    using QObject::QObject;

protected:
    bool eventFilter(QObject *o, QEvent *ev) override {
        QWidget *w = qobject_cast<QWidget *>(o);
        if (!w) return false;
        switch (ev->type()) {
            case QEvent::FocusIn: {
                const Qt::FocusReason r = static_cast<QFocusEvent *>(ev)->reason();
                if (ring || (r != Qt::TabFocusReason && r != Qt::BacktabFocusReason &&
                             r != Qt::ShortcutFocusReason))
                    break;
#ifdef Q_OS_MACOS
                auto *frame = new QFocusFrame(w);
                frame->setWidget(w);
                ring = frame;
#else
                ring = new DayFocusOverlay(w);
#endif
                break;
            }
            case QEvent::FocusOut:
                if (ring) ring->deleteLater();
                ring = nullptr;
                break;
            case QEvent::Resize:
                if (ring && ring->parentWidget() == w) ring->setGeometry(w->rect());
                break;
            default:
                break;
        }
        return false; // observe only
    }

private:
    QPointer<QWidget> ring;
};

// `.focusable()` (docs/focus.md): the view takes pointer input (it focuses on a press) and
// shows the focus indicator when the keyboard brings focus to it. The focus policy and the
// keys come with `day_qt_enable_keys`, the focus reports with `day_qt_enable_focus`.
void day_qt_set_focusable(void *w) {
    QWidget *widget = static_cast<QWidget *>(w);
    widget->setProperty("dayInput", true);
    if (widget->property("dayFocusRing").toBool()) return;
    widget->setProperty("dayFocusRing", true);
    auto *ring = new DayFocusRing(widget); // freed with the widget
    widget->installEventFilter(ring);
}

// --- the non-text keys, for a widget that can hold focus (docs/menus.md) ---
// `code`: 0 left, 1 right, 2 up, 3 down, 10–19 the digits 0–9; `modifiers` is a day KeyEvent
// mask (1 shift, 2 primary, 4 alt). The callback answers whether the app CLAIMED the key — an
// unclaimed one falls through, so a scroll area around the widget still scrolls with the
// keyboard.
//
// Every key callback carries the key's phase (docs/menus.md "Keys"): 0 down, 1 repeat (Qt's
// `isAutoRepeat`), 2 up. An up is reported only for a key whose down the node claimed, while
// it held focus; the filter claims that release itself, and drops the releases Qt sends
// between the repeats of a held key (X11 pairs each repeat with one).
typedef int (*DayKeyCb)(uint64_t node, int code, int modifiers, int phase);
// The full route (`Decorate::keyboard`, docs/menus.md "The full route"): every key, by its day
// name, with the text it typed (`text`, UTF-8, or null for a key that typed nothing). Both are
// valid for the call. The query says whether the node took the whole keyboard.
typedef int (*DayTextKeyCb)(uint64_t node, const char *name, const char *text, int modifiers,
                            int phase);
typedef int (*DayTextKeyQuery)(uint64_t node);
static DayTextKeyCb day_text_key_cb = nullptr;
static DayTextKeyQuery day_text_key_query = nullptr;

void day_qt_set_text_keys(DayTextKeyQuery query, DayTextKeyCb cb) {
    day_text_key_query = query;
    day_text_key_cb = cb;
}

// The day modifier mask: 1 shift, 2 primary, 4 alt, 8 control. Qt's ControlModifier is ⌘ on a
// Mac and Ctrl elsewhere (the primary key either way); its MetaModifier is a Mac's Control.
static int day_qt_key_modifiers(Qt::KeyboardModifiers m) {
    int mods = 0;
    if (m & Qt::ShiftModifier) mods |= 1;
    if (m & Qt::ControlModifier) mods |= 2;
    if (m & Qt::AltModifier) mods |= 4;
#ifdef Q_OS_MAC
    if (m & Qt::MetaModifier) mods |= 8;
#else
    if (m & Qt::ControlModifier) mods |= 8;
#endif
    return mods;
}

// The short route's modifier mask (docs/menus.md): 1 shift, 2 primary (Qt's Control, ⌘ on a
// Mac), 4 alt.
static int day_qt_short_modifiers(Qt::KeyboardModifiers m) {
    int mods = 0;
    if (m & Qt::ShiftModifier) mods |= 1;
    if (m & Qt::ControlModifier) mods |= 2;
    if (m & Qt::AltModifier) mods |= 4;
    return mods;
}

// The web name for a key that types nothing, or empty for one that types.
static QByteArray day_qt_named_key(int key) {
    switch (key) {
        case Qt::Key_Left: return "ArrowLeft";
        case Qt::Key_Right: return "ArrowRight";
        case Qt::Key_Up: return "ArrowUp";
        case Qt::Key_Down: return "ArrowDown";
        case Qt::Key_Return: case Qt::Key_Enter: return "Enter";
        case Qt::Key_Tab: case Qt::Key_Backtab: return "Tab";
        case Qt::Key_Escape: return "Escape";
        case Qt::Key_Backspace: return "Backspace";
        case Qt::Key_Delete: return "Delete";
        case Qt::Key_Home: return "Home";
        case Qt::Key_End: return "End";
        case Qt::Key_PageUp: return "PageUp";
        case Qt::Key_PageDown: return "PageDown";
        case Qt::Key_Insert: return "Insert";
        default: break;
    }
    if (key >= Qt::Key_F1 && key <= Qt::Key_F12)
        return QByteArray("F") + QByteArray::number(key - Qt::Key_F1 + 1);
    return QByteArray();
}

// Whether a press is the menu's, not the app's: a ⌘ chord on a Mac. Elsewhere every chord is
// the focused piece's (the filter also answers ShortcutOverride for it, below).
static bool day_qt_menu_chord(Qt::KeyboardModifiers m) {
#ifdef Q_OS_MAC
    return (m & Qt::ControlModifier) != 0;
#else
    (void)m;
    return false;
#endif
}

// A key press on the full route, for a widget whose node took the whole keyboard. Answers
// whether the app claimed it, and puts in `name` the key's day name when the app claimed a key
// it can later hear released (a single named key or character). The order is the policy: a ⌘
// chord is the menu's; a key that types nothing is named; a Control or Alt chord names its key
// and types nothing (`text()` would carry the control code, so the key's own character names
// it, cased by Shift: Ctrl+C is "c"); an AltGr chord (Ctrl+Alt on Windows, Qt's spelling of it)
// that typed a character is that text; what is left typed `text()`, and is text. A dead key or
// an input method's keys never get here: Qt composes them and delivers the commit as an input
// method event. A repeat that types still carries its text (holding `a` types `aaaa`).
static bool day_qt_full_route_key(uint64_t node, const QKeyEvent *ke, int phase, QByteArray *name) {
    const Qt::KeyboardModifiers m = ke->modifiers();
    const int mods = day_qt_key_modifiers(m);
    if (day_qt_menu_chord(m)) return false;
    auto report = [&](const QByteArray &key, const char *text, int mask) {
        const bool claimed = day_text_key_cb(node, key.constData(), text, mask, phase) != 0;
        if (claimed) *name = key;
        return claimed;
    };
    const QByteArray named = day_qt_named_key(ke->key());
    if (!named.isEmpty()) return report(named, nullptr, mods);
    const QString t = ke->text();
    bool printable = !t.isEmpty();
    for (const QChar &c : t) if (c.unicode() < 0x20 || c.unicode() == 0x7f) printable = false;
#ifdef Q_OS_MAC
    const bool chord = (m & Qt::MetaModifier) || (m & Qt::AltModifier);
#else
    const bool chord = (m & Qt::ControlModifier) || (m & Qt::AltModifier);
    const bool altgr = (m & Qt::ControlModifier) && (m & Qt::AltModifier) && printable;
    if (altgr) {
        const QByteArray utf8 = t.toUtf8();
        return report(t.size() == 1 ? utf8 : QByteArray(), utf8.constData(), mods & 1);
    }
#endif
    if (chord) {
        const int k = ke->key();
        if (k >= Qt::Key_Space && k <= Qt::Key_AsciiTilde) {
            QChar c(k);
            if (!(m & Qt::ShiftModifier)) c = c.toLower();
            return report(QString(c).toUtf8(), nullptr, mods);
        }
        // A lone modifier, or a key with no character of its own: claimed, types nothing.
        return true;
    }
    if (!printable) return true;
    const QByteArray utf8 = t.toUtf8();
    return report(t.size() == 1 ? utf8 : QByteArray(), utf8.constData(), mods);
}

// The phase of a key press: 1 for Qt's auto-repeat, else 0.
static int day_qt_key_phase(const QKeyEvent *ke) { return ke->isAutoRepeat() ? 1 : 0; }

// The keys a node claimed the down of and has not yet heard released, by Qt key code, with
// what each was reported as (the short route's code, or the day name), so its release reaches
// the node as the same key (docs/menus.md "Keys").
struct DayHeldKeys {
    QHash<int, QPair<int, QByteArray>> held;

    void claimed(const QKeyEvent *ke, int code, const QByteArray &name) {
        if (!ke->isAutoRepeat()) held.insert(ke->key(), qMakePair(code, name));
    }
    // A release: 0 for a key the node does not hold, 1 for one Qt sends between the repeats of
    // a held key (claimed and dropped), 2 for the real release, with what the down was. The
    // real release forgets the key.
    int released(const QKeyEvent *ke, int *code, QByteArray *name) {
        auto it = held.find(ke->key());
        if (it == held.end()) return 0;
        if (ke->isAutoRepeat()) return 1;
        *code = it->first;
        *name = it->second;
        held.erase(it);
        return 2;
    }
};

class DayKeyFilter : public QObject {
public:
    uint64_t node; DayKeyCb cb;
    DayKeyFilter(uint64_t n, DayKeyCb c) : node(n), cb(c) {}
protected:
    bool eventFilter(QObject *watched, QEvent *ev) override {
        const bool full = day_text_key_query && day_text_key_cb && day_text_key_query(node);
        // A key that went down while the node held focus and comes up after it lost it is
        // not the node's: no up for it (the app stops held-key movement at the loss).
        if (ev->type() == QEvent::FocusOut) keys.held.clear();
        // The full route (docs/menus.md "The full route"). Input methods address a widget
        // that says it takes them, and Qt asks at focus time, so the attribute is set as the
        // focus arrives; a composition's commit (a dead key's accent, a Japanese phrase) is
        // an input method event, delivered once as text; and a chord the app claims must
        // win over an application shortcut, which Qt asks about first (ShortcutOverride).
        if (full) {
            QWidget *w = qobject_cast<QWidget *>(watched);
            if (ev->type() == QEvent::FocusIn && w) w->setAttribute(Qt::WA_InputMethodEnabled, true);
            if (ev->type() == QEvent::InputMethod) {
                const QString commit = static_cast<QInputMethodEvent *>(ev)->commitString();
                if (!commit.isEmpty()) {
                    const QByteArray utf8 = commit.toUtf8();
                    const QByteArray name = commit.size() == 1 ? utf8 : QByteArray();
                    day_text_key_cb(node, name.constData(), utf8.constData(), 0, 0);
                }
                return true;
            }
            if (ev->type() == QEvent::ShortcutOverride) {
                const QKeyEvent *ke = static_cast<QKeyEvent *>(ev);
                if (!day_qt_menu_chord(ke->modifiers())) { ev->accept(); return true; }
                return false;
            }
        }
        if (ev->type() == QEvent::KeyRelease) {
            const QKeyEvent *ke = static_cast<QKeyEvent *>(ev);
            int code = -1;
            QByteArray name;
            const int r = keys.released(ke, &code, &name);
            if (r == 0) return false;
            if (r == 2 && code >= 0) cb(node, code, day_qt_short_modifiers(ke->modifiers()), 2);
            else if (r == 2 && day_text_key_cb)
                day_text_key_cb(node, name.constData(), nullptr, day_qt_key_modifiers(ke->modifiers()), 2);
            return true;
        }
        if (ev->type() != QEvent::KeyPress) return false;
        QKeyEvent *ke = static_cast<QKeyEvent *>(ev);
        const int phase = day_qt_key_phase(ke);
        if (full) {
            QByteArray name;
            const bool claimed = day_qt_full_route_key(node, ke, phase, &name);
            if (claimed && !name.isEmpty()) keys.claimed(ke, -1, name);
            return claimed;
        }
        int code = -1;
        switch (ke->key()) {
            case Qt::Key_Left:      code = 0; break;
            case Qt::Key_Right:     code = 1; break;
            case Qt::Key_Up:        code = 2; break;
            case Qt::Key_Down:      code = 3; break;
            // Not the delete keys: Qt draws a menu bar, whose shortcuts own them.
            default: break;
        }
        if (code < 0) {
            // A digit, main row or keypad, named by what it types. Never under Ctrl, Alt, or
            // Meta (on a Mac, Qt's names for ⌘, ⌥ and ⌃): those belong to shortcuts, and
            // claiming one would starve the menu the same way.
            const Qt::KeyboardModifiers m = ke->modifiers();
            const bool held = (m & Qt::ControlModifier) || (m & Qt::AltModifier) || (m & Qt::MetaModifier);
            const QString t = ke->text();
            const char16_t c = t.size() == 1 ? t.at(0).unicode() : 0;
            if (!held && c >= u'0' && c <= u'9') code = 10 + (c - u'0');
        }
        if (code < 0) return false;
        const bool claimed = cb(node, code, day_qt_short_modifiers(ke->modifiers()), phase) != 0;
        if (claimed) keys.claimed(ke, code, QByteArray());
        return claimed;
    }

private:
    DayHeldKeys keys;
};

// The keys a line edit with a key handler claims (docs/textfield.md "Keys"): Up, Down and
// Escape. The callback answers whether the node claims the key; `deliver` 0 only asks (for
// ShortcutOverride, so a claimed Escape beats a sheet's Escape shortcut), 1 also reports it,
// with its phase (0 down, 1 repeat, 2 up). A claimed press never reaches the QLineEdit, and
// neither does its release.
typedef int (*DayFieldKeyCb)(uint64_t node, const char *name, int modifiers, int deliver, int phase);

class DayFieldKeyFilter : public QObject {
public:
    uint64_t node; DayFieldKeyCb cb;
    DayFieldKeyFilter(uint64_t n, DayFieldKeyCb c) : node(n), cb(c) {}
protected:
    bool eventFilter(QObject *, QEvent *ev) override {
        if (ev->type() == QEvent::FocusOut) keys.held.clear();
        if (ev->type() == QEvent::KeyRelease) {
            const QKeyEvent *ke = static_cast<QKeyEvent *>(ev);
            int code = -1;
            QByteArray name;
            const int r = keys.released(ke, &code, &name);
            if (r == 0) return false;
            if (r == 2) cb(node, name.constData(), day_qt_key_modifiers(ke->modifiers()), 1, 2);
            return true;
        }
        if (ev->type() != QEvent::KeyPress && ev->type() != QEvent::ShortcutOverride) return false;
        QKeyEvent *ke = static_cast<QKeyEvent *>(ev);
        const char *name = nullptr;
        switch (ke->key()) {
            case Qt::Key_Up: name = "ArrowUp"; break;
            case Qt::Key_Down: name = "ArrowDown"; break;
            case Qt::Key_Escape: name = "Escape"; break;
            default: return false;
        }
        const int mods = day_qt_key_modifiers(ke->modifiers());
        const int phase = day_qt_key_phase(ke);
        if (ev->type() == QEvent::ShortcutOverride) {
            if (cb(node, name, mods, 0, phase) == 0) return false;
            ev->accept();
            return true;
        }
        const bool claimed = cb(node, name, mods, 1, phase) != 0;
        if (claimed) keys.claimed(ke, 0, QByteArray(name));
        return claimed;
    }

private:
    DayHeldKeys keys;
};

void day_qt_lineedit_enable_field_keys(void *w, uint64_t node, DayFieldKeyCb cb) {
    QWidget *widget = static_cast<QWidget *>(w);
    DayFieldKeyFilter *f = new DayFieldKeyFilter(node, cb);
    f->setParent(widget); // freed with the widget
    widget->installEventFilter(f);
}

// Select characters `start..end` (docs/textfield.md "Selection"): Day counts Unicode scalar
// values, QString UTF-16 units, so each end walks the text, a surrogate pair at a time, and
// stops at its end. The caret lands on `end`. A line edit keeps the selection while unfocused.
static int day_qt_utf16_offset(const QString &s, int chars) {
    int i = 0;
    while (chars > 0 && i < s.size()) {
        const bool pair = s.at(i).isHighSurrogate() && i + 1 < s.size() && s.at(i + 1).isLowSurrogate();
        i += pair ? 2 : 1;
        --chars;
    }
    return i;
}

void day_qt_lineedit_select(void *w, int start, int end) {
    QLineEdit *e = qobject_cast<QLineEdit *>(static_cast<QWidget *>(w));
    if (!e)
        return;
    const QString text = e->text();
    const int a = day_qt_utf16_offset(text, start);
    const int b = day_qt_utf16_offset(text, end);
    e->setSelection(a, b - a);
}

// StrongFocus, because a canvas has no other way in: click or tab, the same as a line edit.
void day_qt_enable_keys(void *w, uint64_t node, DayKeyCb cb) {
    QWidget *widget = static_cast<QWidget *>(w);
    widget->setFocusPolicy(Qt::StrongFocus);
    if (widget->property("dayKeysEnabled").toBool()) return;
    widget->setProperty("dayKeysEnabled", true);
    DayKeyFilter *f = new DayKeyFilter(node, cb);
    f->setParent(widget); // freed with the widget
    widget->installEventFilter(f);
}

// Drive focus: request it, or clear it only while this widget still owns it (a stale
// release must not blur a sibling).
void day_qt_widget_focus(void *w, int focused) {
    QWidget *widget = static_cast<QWidget *>(w);
    if (focused) {
        // Qt only delivers focus events inside the ACTIVE window; an inactive one just
        // records the focus widget for later. Day's duty is window-local (AppKit's
        // makeFirstResponder, GTK's grab_focus) — so activate: politely via the OS, then
        // app-locally (the scripted/background-launch path, where the OS says no).
        QWidget *win = widget->window();
        if (win && !win->isActiveWindow()) {
            win->activateWindow();
            if (QApplication::activeWindow() != win) {
                QT_WARNING_PUSH
                QT_WARNING_DISABLE_DEPRECATED
                // Deprecated for user code (it bypasses the window manager) — that bypass is
                // the point here, and Qt keeps it for exactly this embedding/driving case.
                QApplication::setActiveWindow(win);
                QT_WARNING_POP
            }
        }
        widget->setFocus(Qt::OtherFocusReason);
    } else if (widget->hasFocus()) {
        widget->clearFocus();
    }
}

// ---- Menus (docs/menus.md) -------------------------------------------------
// A flat builder mirrored from the day-neutral MenuItem tree: Rust walks the tree and issues
// add_submenu / add_action / add_role / add_separator calls. Custom actions fire g_menu_cb(id);
// standard roles map to Qt's native affordances (QAction::menuRole on macOS moves About/Preferences/
// Quit into the app menu; clipboard/undo roles dispatch to the focused editing widget).

static void (*g_menu_cb)(uint64_t) = nullptr;

void day_qt_set_menu_cb(void (*cb)(uint64_t)) { g_menu_cb = cb; }

void day_qt_set_lifecycle_cb(void (*cb)(int)) { g_lifecycle_cb = cb; }

// Invoke a QLineEdit/QTextEdit public slot on whatever widget currently has focus.
static void day_qt_edit_dispatch(const char *slot) {
    if (QWidget *w = QApplication::focusWidget())
        QMetaObject::invokeMethod(w, slot, Qt::DirectConnection);
}

void *day_qt_window_menubar(void *win) {
    auto *window = static_cast<DayWindow *>(win);
    QMenuBar *bar = window->menubar;
    if (!bar) {
        bar = new QMenuBar(window); // native global bar on macOS; top-of-window elsewhere
        bar->setNativeMenuBar(true);
        bar->show();
        window->menubar = bar;
    }
    bar->clear();
    return bar;
}

// Called by day-toolkit-qt after the menus are populated: an in-window bar now has its real height,
// so reserve its strip and shrink day's content area under it.
void day_qt_window_menubar_done(void *win) {
    static_cast<DayWindow *>(win)->relayoutChrome();
}

void *day_qt_menubar_add_menu(void *bar, const char *label) {
    return static_cast<QMenuBar *>(bar)->addMenu(QString::fromUtf8(label));
}

// --- window toolbar (docs/toolbars.md) ---------------------------------------------------
// A real QToolBar under the menu bar, populated with QActions so the style decides icon size
// and whether labels show — the KDE convention, and what the user's Qt settings expect.
// Buttons ride the same g_menu_cb rail as menu items; values (toggle, search) go through
// g_toolbar_cb.

// kind 0 = toggle (`on`), kind 1 = search text (`text`), kind 2 = segment index (`on`),
// kind 3 = search submitted with Return (`text`).
static void (*g_toolbar_cb)(uint64_t, int, int, const char *) = nullptr;
void day_qt_set_toolbar_cb(void (*cb)(uint64_t, int, int, const char *)) { g_toolbar_cb = cb; }

// One window's toolbar items (docs/toolbars.md), by id: the widget that goes in and out of its
// group, and the handles the targeted patches reach through. Per window, because two windows
// show the same ids.
//
// QPointer, not a raw pointer: a patch that arrives after the item was removed (its widget is
// `deleteLater`d) must read null rather than a freed QObject.
struct DayToolbarItems {
    std::map<std::string, QPointer<QWidget>> widgets;
    // A segmented item's exclusive button group, so a patch can move the selection without the
    // echo — the group emits for the button going off as well as the one coming on.
    std::map<std::string, QPointer<QButtonGroup>> groups;
    std::map<std::string, QPointer<QAction>> actions;
    // Every item in Day's order, with the column (0 sidebar, 1 list, 2 detail) and group
    // (0 leading, 1 principal, 2 trailing) it asked for: what a change of layout re-places the
    // widgets by.
    struct Slot {
        std::string id;
        int col;
        int group;
    };
    std::vector<Slot> order;
};
static std::map<QWidget *, DayToolbarItems> g_toolbars;
static void day_qt_toolbar_sync_columns_for(DayWindow *win);
static void day_qt_toolbar_ensure_layout(DayWindow *window);

// The edit in progress (Qt main thread only): the window's items, and where the next item goes —
// a group's row layout, at this index.
static DayToolbarItems *g_tb_items = nullptr;
static QHBoxLayout *g_tb_row = nullptr;
static int g_tb_at = 0;
// The item being inserted: its id and slot, recorded in the window's order once it is placed.
static DayToolbarItems::Slot g_tb_slot;
static size_t g_tb_index = 0;

static void day_qt_toolbar_forget(QWidget *win) { g_toolbars.erase(win); }

static DayToolbarItems *day_qt_toolbar_items_of(void *win) {
    auto it = g_toolbars.find(static_cast<QWidget *>(win));
    return it == g_toolbars.end() ? nullptr : &it->second;
}

// Put a new item widget where the edit in progress says: into its group, after its predecessor.
static void day_qt_toolbar_place(QToolBar *tb, QWidget *w) {
    if (g_tb_row) {
        g_tb_row->insertWidget(g_tb_at++, w);
        // Now, not on Qt's next layout pass: `done` sizes the column tracks from what their
        // groups hold, and a group's cached size would still be the one it had before this item.
        if (QWidget *group = g_tb_row->parentWidget()) group->updateGeometry();
    } else if (QAction *a = tb->addWidget(w)) {
        a->setProperty("dayItem", true);
    }
}

// Remember a new item's widget under its id, for removal and for the patches.
static void day_qt_toolbar_keep(const char *id, QWidget *w) {
    if (!g_tb_items) return;
    g_tb_items->widgets[std::string(id)] = w;
    auto &order = g_tb_items->order;
    const size_t at = std::min(g_tb_index, order.size());
    order.insert(order.begin() + at, DayToolbarItems::Slot{std::string(id), g_tb_slot.col, g_tb_slot.group});
}

static QIcon day_qt_fitted_file(const QString &path, const QColor &color, int px, qreal fill) {
    if (path.endsWith(QLatin1String(".svg"), Qt::CaseInsensitive))
        return day_qt_svg_icon(path, color, nullptr, fill);
    // Render large, measure, then scale down: the measurement is what the fit is built on.
    return day_qt_fit_glyph(day_qt_load_glyph(path, px * 4), color, px, fill);
}

static QIcon day_qt_toolbar_icon(const char *theme, int standard_pixmap, int px) {
    QString spec = QString::fromUtf8(theme);
    // The ink fills this much of the bar's icon box — SF Symbols' proportion on an NSToolbar.
    constexpr qreal kFill = 0.72;
    const QString &name = spec;
    if (!name.isEmpty() && QFileInfo(name).isFile()) {
        QColor fg = QApplication::palette().color(QPalette::WindowText);
        QIcon tinted = day_qt_fitted_file(name, fg, px, kFill);
        if (!tinted.isNull()) return tinted;
    }
    if (!name.isEmpty()) {
        QIcon themed = QIcon::fromTheme(name);
        if (!themed.isNull()) {
            // The platform's own glyph, through the same fit as everything else on the bar.
            const qreal dpr = qApp ? qApp->devicePixelRatio() : 1.0;
            QPixmap big = themed.pixmap(QSize(px * 4, px * 4) * dpr);
            big.setDevicePixelRatio(dpr);
            QColor fg = QApplication::palette().color(QPalette::WindowText);
            QIcon fitted = day_qt_fit_glyph(big, fg, px, kFill);
            if (!fitted.isNull()) return fitted;
            return themed;
        }
    }
    if (standard_pixmap >= 0 && QApplication::style())
        return QApplication::style()->standardIcon(
            static_cast<QStyle::StandardPixmap>(standard_pixmap));
    return QIcon();
}

// A heap `QIcon` resolved exactly as a toolbar item's (a bundled
// vector path, or a QStyle standard pixmap), for a piece's own shim to draw where it hosts a
// list or a button of its own (the settings piece's page list). Freed with `day_qt_icon_delete`.
void *day_qt_icon_new(const char *spec, int standard_pixmap, int px) {
    return new QIcon(day_qt_toolbar_icon(spec ? spec : "", standard_pixmap, px));
}
void day_qt_icon_delete(void *icon) { delete static_cast<QIcon *>(icon); }

// The bar's fixed layout (docs/toolbars.md), built once per bar: a TRACK per column, each a row
// of three GROUP boxes — leading, principal, trailing — that items go in and out of. A window
// with a navigation splitter gets three tracks whose widths follow its panes (the sidebar's, the
// list's, and the detail's, which also carries the window's own items), so a column's commands sit
// over the pane they act on. A window without one gets a single track across the whole bar.
//
// Stretches between the groups do the packing the model asks for: leading items at the left,
// trailing ones at the right edge, a principal item between them. The sidebar track instead packs
// everything against its divider, where Notes and Xcode put their sidebar commands.
static QWidget *day_qt_toolbar_track(QToolBar *tb, int col);
static QSplitter *day_qt_nav_split_of(QWidget *win);

static void day_qt_toolbar_add_track(QToolBar *tb, int col, bool columns) {
    auto *track = new QWidget(tb);
    track->setProperty("dayToolbarCol", col);
    auto *row = new QHBoxLayout(track);
    row->setContentsMargins(0, 0, 0, 0);
    const int spacing = tb->layout() ? tb->layout()->spacing() : 4;
    row->setSpacing(spacing);
    if (col == 2) {
        // The detail column (or the whole bar) takes what the panes leave.
        track->setSizePolicy(QSizePolicy::Expanding, QSizePolicy::Preferred);
    } else {
        // Sized by `sync_columns` once the splitter has laid its panes out; until then the
        // model's own default keeps the first paint close.
        track->setFixedWidth(col == 0 ? 240 : 300);
    }
    (void)columns;
    const bool against_divider = col == 0;
    if (against_divider) row->addStretch(1);
    for (int g = 0; g < 3; ++g) {
        auto *group = new QWidget(track);
        group->setProperty("dayToolbarGroup", g);
        auto *items = new QHBoxLayout(group);
        items->setContentsMargins(0, 0, 0, 0);
        items->setSpacing(spacing);
        row->addWidget(group);
        // A box layout centers a fixed-size widget in leftover space, which is why the stretch
        // after the leading group is unconditional.
        if (!against_divider && g < 2) row->addStretch(1);
    }
    if (QAction *a = tb->addWidget(track)) a->setProperty("dayItem", true);
}

// The group box items of column `col`, group `group` go into on this bar (column 2 on a bar
// without columns).
static QHBoxLayout *day_qt_toolbar_group(QToolBar *tb, int col, int group) {
    QWidget *track = day_qt_toolbar_track(tb, col);
    if (!track) track = day_qt_toolbar_track(tb, 2);
    if (!track) return nullptr;
    for (QWidget *w : track->findChildren<QWidget *>(QString(), Qt::FindDirectChildrenOnly)) {
        const QVariant g = w->property("dayToolbarGroup");
        if (g.isValid() && g.toInt() == group) return qobject_cast<QHBoxLayout *>(w->layout());
    }
    return nullptr;
}

// Lay the bar out for the window as it is now: columns while it has a navigation splitter, one
// track across the bar otherwise. A change of layout moves every item widget into its group in
// the new one, in Day's order; the widgets themselves (a search field's text and caret) are kept,
// and the keyboard focus goes back to the one that had it. Called at every edit and whenever the
// splitter lays its panes out, so a split that arrives or leaves after the bar has items is
// followed rather than missed.
static void day_qt_toolbar_ensure_layout(DayWindow *window) {
    QToolBar *bar = window ? window->toolbar : nullptr;
    if (!bar) return;
    const int columns = day_qt_nav_split_of(window) ? 1 : 0;
    const QVariant laid = bar->property("dayColumns");
    if (laid.isValid() && laid.toInt() == columns) return;
    DayToolbarItems &items = g_toolbars[window];
    QPointer<QWidget> focused = QApplication::focusWidget();
    // The item widgets leave their old groups first: the tracks holding them are deleted below.
    for (auto &kv : items.widgets) {
        if (QWidget *w = kv.second.data()) {
            if (QWidget *parent = w->parentWidget())
                if (parent->layout()) parent->layout()->removeWidget(w);
            w->setParent(bar);
        }
    }
    // `clear()` only REMOVES the actions; they and the widgets they carry stay the bar's
    // children. Release the ones DAY added (marked `dayItem` — the bar owns a QAction of its
    // own, its toggle-view action, and deleting that one crashed the next Show event), deferred,
    // since this can run from one of their own triggered slots, and take the old tracks out of
    // the lookup at once.
    bar->clear();
    for (QObject *child : bar->children()) {
        auto *action = qobject_cast<QAction *>(child);
        if (!action || !action->property("dayItem").toBool()) continue;
        if (auto *wa = qobject_cast<QWidgetAction *>(action)) {
            if (QWidget *w = wa->defaultWidget()) {
                w->setProperty("dayToolbarCol", QVariant());
                w->hide();
            }
        }
        action->deleteLater();
    }
    if (columns) {
        for (int col = 0; col < 3; ++col) day_qt_toolbar_add_track(bar, col, true);
    } else {
        day_qt_toolbar_add_track(bar, 2, false);
    }
    bar->setProperty("dayColumns", columns);
    for (const auto &slot : items.order) {
        QWidget *w = items.widgets.count(slot.id) ? items.widgets[slot.id].data() : nullptr;
        QHBoxLayout *row = day_qt_toolbar_group(bar, columns ? slot.col : 2, slot.group);
        if (!w || !row) continue;
        row->addWidget(w);
        if (QWidget *group = row->parentWidget()) group->updateGeometry();
        w->show();
    }
    if (focused) focused->setFocus(Qt::OtherFocusReason);
}

// The window's bar, created on first use, with its layout for the window as it is now. An
// empty bar re-reads the window (a navigation splitter can arrive after the first bar), so the
// columns always match the panes by the time items are on it.
void *day_qt_window_toolbar(void *win) {
    auto *window = static_cast<DayWindow *>(win);
    QToolBar *bar = window->toolbar;
    if (!bar) {
        bar = new QToolBar(window);
        // No explicit tool-button style or icon size on the Linux desktops: inheriting them
        // is what makes the bar match the rest of the user's Qt desktop. macOS has no such
        // setting, and QMacStyle's toolbar metric is the old 32-point large-icon bar; an
        // NSToolbar glyph is a 24-point box, so that is the box here.
#ifdef Q_OS_MACOS
        bar->setIconSize(QSize(24, 24));
#endif
        bar->setMovable(false);
        bar->setFloatable(false);
        bar->setVisible(false);
        window->toolbar = bar;
    }
    DayToolbarItems &items = g_toolbars[window];
    day_qt_toolbar_ensure_layout(window);
    g_tb_items = &items;
    return bar;
}

int day_qt_toolbar_has_columns(void *bar) {
    auto *tb = static_cast<QToolBar *>(bar);
    return tb->property("dayColumns").toInt();
}

// Aim the next `add_*` at group `group` (0 leading, 1 principal, 2 trailing) of column `col`
// (0 sidebar, 1 list, 2 detail), right after the item `after` (first in the group when it is
// empty or not there). `index` is the item's place in Day's order.
void day_qt_toolbar_begin_insert(void *bar, int index, int col, int group, const char *after) {
    auto *tb = static_cast<QToolBar *>(bar);
    g_tb_slot = DayToolbarItems::Slot{std::string(), col, group};
    g_tb_index = static_cast<size_t>(std::max(index, 0));
    g_tb_at = 0;
    g_tb_row = day_qt_toolbar_group(tb, tb->property("dayColumns").toInt() ? col : 2, group);
    if (!g_tb_row || !after || !*after || !g_tb_items) return;
    auto prev = g_tb_items->widgets.find(std::string(after));
    if (prev == g_tb_items->widgets.end() || !prev->second) return;
    const int at = g_tb_row->indexOf(prev->second.data());
    if (at >= 0) g_tb_at = at + 1;
}

// Take item `id` off window `win`'s bar. Nothing else on the bar moves.
void day_qt_toolbar_remove(void *win, const char *id) {
    DayToolbarItems *items = day_qt_toolbar_items_of(win);
    if (!items) return;
    const std::string key(id);
    auto w = items->widgets.find(key);
    if (w != items->widgets.end()) {
        if (QWidget *widget = w->second.data()) {
            if (QWidget *parent = widget->parentWidget()) {
                if (parent->layout()) parent->layout()->removeWidget(widget);
                parent->updateGeometry(); // as in `place`: the track is sized from it at `done`
            }
            widget->hide();
            // Deferred: a removal can run from the widget's own signal (a toolbar button whose
            // command changes the page, and with it the bar).
            widget->deleteLater();
        }
        items->widgets.erase(w);
    }
    auto a = items->actions.find(key);
    if (a != items->actions.end()) {
        if (a->second) a->second->deleteLater();
        items->actions.erase(a);
    }
    items->groups.erase(key);
    auto &order = items->order;
    order.erase(std::remove_if(order.begin(), order.end(),
                               [&](const DayToolbarItems::Slot &o) { return o.id == key; }),
                order.end());
}

// The edit is complete: show the bar only while it carries something, and lay the window out.
void day_qt_window_toolbar_done(void *win) {
    auto *window = static_cast<DayWindow *>(win);
    g_tb_items = nullptr;
    g_tb_row = nullptr;
    DayToolbarItems *items = day_qt_toolbar_items_of(win);
    if (window->toolbar) window->toolbar->setVisible(items && !items->widgets.empty());
    window->relayoutChrome();
    day_qt_toolbar_sync_columns_for(window);
}

void day_qt_toolbar_add_action(void *bar, const char *id, const char *label, const char *theme,
                               int standard_pixmap, const char *tooltip, uint64_t action,
                               int enabled, int checkable, int checked) {
    auto *tb = static_cast<QToolBar *>(bar);
    // A QAction shown through a tool button of the bar's own style, so the style still decides
    // icon size and whether the label shows, and the patches by action (checked, enabled) reach
    // it directly.
    auto *a = new QAction(QString::fromUtf8(label), tb);
    auto *button = new QToolButton(tb);
    button->setDefaultAction(a);
    button->setAutoRaise(true);
    button->setToolButtonStyle(tb->toolButtonStyle());
    button->setIconSize(tb->iconSize());
    QIcon icon = day_qt_toolbar_icon(theme, standard_pixmap, tb->iconSize().width());
    if (!icon.isNull()) a->setIcon(icon);
    a->setToolTip(QString::fromUtf8(tooltip));
    a->setEnabled(enabled != 0);
    const uint64_t aid = action;
    if (checkable) {
        a->setCheckable(true);
        a->setChecked(checked != 0);
        QObject::connect(a, &QAction::toggled, [aid](bool on) {
            if (g_toolbar_cb) g_toolbar_cb(aid, 0, on ? 1 : 0, "");
        });
    } else if (aid) {
        QObject::connect(a, &QAction::triggered, [aid]() {
            if (g_menu_cb) g_menu_cb(aid);
        });
    }
    day_qt_toolbar_place(tb, button);
    day_qt_toolbar_keep(id, button);
    if (g_tb_items) g_tb_items->actions[std::string(id)] = a;
}

// A segmented control: Qt has no such widget, so it is what Qt apps build — a row of checkable
// QToolButtons in an EXCLUSIVE QButtonGroup, hosted in one widget so the toolbar treats it as a
// single item. `titles` and `icons` are unit-separated lists, one entry per segment.
void day_qt_toolbar_add_segmented(void *bar, const char *id, const char *titles, const char *icons,
                                  int selected, uint64_t action, int enabled) {
    auto *tb = static_cast<QToolBar *>(bar);
    auto *host = new QWidget(tb);
    auto *lay = new QHBoxLayout(host);
    lay->setContentsMargins(0, 0, 0, 0);
    lay->setSpacing(0);
    auto *group = new QButtonGroup(host);
    group->setExclusive(true);
    const QStringList ts = QString::fromUtf8(titles).split(QChar(0x1f));
    const QStringList is = QString::fromUtf8(icons).split(QChar(0x1f));
    for (int i = 0; i < ts.size(); ++i) {
        auto *b = new QToolButton(host);
        b->setCheckable(true);
        QIcon ic = (i < is.size() && !is[i].isEmpty()) ? day_qt_toolbar_icon(is[i].toUtf8().constData(), -1, 22) : QIcon();
        if (!ic.isNull()) {
            b->setIcon(ic);
        } else {
            b->setText(ts[i]);
        }
        b->setToolTip(ts[i]);
        b->setEnabled(enabled != 0);
        b->setChecked(i == selected);
        group->addButton(b, i);
        lay->addWidget(b);
    }
    const uint64_t aid = action;
    QObject::connect(group, &QButtonGroup::idToggled, [aid](int which, bool on) {
        // Only the segment coming ON is the choice; the one going off is its other half.
        if (on && g_toolbar_cb) g_toolbar_cb(aid, 2, which, "");
    });
    day_qt_toolbar_place(tb, host);
    day_qt_toolbar_keep(id, host);
    if (g_tb_items) g_tb_items->groups[std::string(id)] = group;
}

// A pull-down: a QToolButton in InstantPopup mode, which is how Qt draws a menu button on a
// toolbar (with the little chevron). Returns the QMenu for day-toolkit-qt to fill.
void *day_qt_toolbar_add_menu(void *bar, const char *id, const char *label, const char *theme,
                              int standard_pixmap, const char *tooltip, int enabled) {
    auto *tb = static_cast<QToolBar *>(bar);
    auto *button = new QToolButton(tb);
    auto *menu = new QMenu(button);
    button->setText(QString::fromUtf8(label));
    QIcon icon = day_qt_toolbar_icon(theme, standard_pixmap, tb->iconSize().width());
    if (!icon.isNull()) button->setIcon(icon);
    button->setToolTip(QString::fromUtf8(tooltip));
    button->setEnabled(enabled != 0);
    button->setMenu(menu);
    button->setPopupMode(QToolButton::InstantPopup);
    button->setToolButtonStyle(tb->toolButtonStyle());
    button->setAutoRaise(true);
    button->setIconSize(tb->iconSize());
    day_qt_toolbar_place(tb, button);
    day_qt_toolbar_keep(id, button);
    return menu;
}

void day_qt_toolbar_add_search(void *bar, const char *id, const char *text,
                               const char *placeholder, uint64_t action, int enabled) {
    auto *tb = static_cast<QToolBar *>(bar);
    auto *edit = new QLineEdit(QString::fromUtf8(text), tb);
    edit->setPlaceholderText(QString::fromUtf8(placeholder));
    edit->setClearButtonEnabled(true);
    edit->addAction(QIcon::fromTheme(QStringLiteral("edit-find")), QLineEdit::LeadingPosition);
    edit->setEnabled(enabled != 0);
    // Wide enough to read a query in, however crowded its column is; capped so it does not
    // swallow a whole bar.
    edit->setMinimumWidth(120);
    edit->setMaximumWidth(240);
    const uint64_t aid = action;
    if (aid) {
        QObject::connect(edit, &QLineEdit::textChanged, [aid](const QString &s) {
            QByteArray ba = s.toUtf8();
            if (g_toolbar_cb) g_toolbar_cb(aid, 1, 0, ba.constData());
        });
        // Return submits (docs/search.md). Every edit has already reported through
        // `textChanged` — synchronously, including a completion the popup's Return just
        // applied — so the submit comes after the last text, carrying the same string.
        QObject::connect(edit, &QLineEdit::returnPressed, [aid, edit]() {
            QByteArray ba = edit->text().toUtf8();
            if (g_toolbar_cb) g_toolbar_cb(aid, 3, 0, ba.constData());
        });
    }
    day_qt_toolbar_place(tb, edit);
    day_qt_toolbar_keep(id, edit);
}

void day_qt_toolbar_add_label(void *bar, const char *id, const char *text) {
    auto *tb = static_cast<QToolBar *>(bar);
    auto *label = new QLabel(QString::fromUtf8(text), tb);
    day_qt_toolbar_place(tb, label);
    day_qt_toolbar_keep(id, label);
}

void day_qt_toolbar_add_separator(void *bar, const char *id) {
    auto *tb = static_cast<QToolBar *>(bar);
    auto *line = new QFrame(tb);
    line->setFrameShape(QFrame::VLine);
    line->setFrameShadow(QFrame::Sunken);
    day_qt_toolbar_place(tb, line);
    day_qt_toolbar_keep(id, line);
}

// --- toolbar columns (docs/toolbars.md): the bar laid out as three tracks whose widths follow
// the navigation splitter's panes, so a column's items sit over the pane they act on. ---

// The window's navigation splitter, if it has one: the columns have something to follow.
static QSplitter *day_qt_nav_split_of(QWidget *win) {
    if (!win)
        return nullptr;
    for (QSplitter *s : win->findChildren<QSplitter *>()) {
        if (s->property("dayNavSplit").toBool())
            return s;
    }
    return nullptr;
}

// The column track for `col` on this bar.
static QWidget *day_qt_toolbar_track(QToolBar *tb, int col) {
    for (QWidget *w : tb->findChildren<QWidget *>()) {
        const QVariant c = w->property("dayToolbarCol");
        if (c.isValid() && c.toInt() == col)
            return w;
    }
    return nullptr;
}

// Size the sidebar and list tracks to their panes: each track ends where its pane's divider
// does, in the bar's own coordinates. The bar's item spacing sits between tracks, so it comes
// off each width to keep the edges lined up.
static void day_qt_toolbar_sync_columns_for(DayWindow *win) {
    if (!win || !win->toolbar)
        return;
    day_qt_toolbar_ensure_layout(win);
    QSplitter *s = day_qt_nav_split_of(win);
    if (!s)
        return;
    QToolBar *tb = win->toolbar;
    const int spacing = tb->layout() ? tb->layout()->spacing() : 0;
    const int hw = s->handleWidth();
    int prev = tb->layout() ? tb->layout()->contentsMargins().left() : 0;
    for (int i = 0; i < 2; ++i) {
        QWidget *track = day_qt_toolbar_track(tb, i);
        if (!track)
            continue;
        QWidget *pane = s->widget(i);
        if (!pane || pane->isHidden()) {
            // A collapsed LIST pane takes its items off the bar with it (they are gated on
            // the pane), so its track goes to nothing. A collapsed SIDEBAR keeps the one item
            // that brings it back: the track shrinks to what it holds, and the toggle stays
            // at the window's leading edge, where AppKit keeps its own.
            track->setFixedWidth(i == 0 ? track->sizeHint().width() : 0);
            continue;
        }
        const int edge = tb->mapFrom(win, pane->mapTo(win, QPoint(pane->width() + hw, 0))).x();
        // Never narrower than what it holds: a column with more items than its pane is wide
        // keeps them legible and lets the detail column start late, rather than squeezing a
        // search field under a segmented control.
        const int fit = track->layout() ? track->layout()->minimumSize().width() : 0;
        const int width = std::max(std::max(0, edge - prev - spacing), fit);
        track->setFixedWidth(width);
        prev = prev + width + spacing;
    }
}

// Called by day-toolkit-qt every time the splitter lays its panes out (the same hook that re-lays the
// pages), and by `toolbar_done` once a new bar is built.
void day_qt_toolbar_sync_columns(void *splitter) {
    auto *s = qobject_cast<QSplitter *>(static_cast<QWidget *>(splitter));
    if (!s)
        return;
    day_qt_toolbar_sync_columns_for(dynamic_cast<DayWindow *>(s->window()));
}

// --- targeted patches (docs/toolbars.md): one live item's value, found by id on its window ---

static QWidget *day_qt_toolbar_widget(void *win, const char *id) {
    DayToolbarItems *items = day_qt_toolbar_items_of(win);
    if (!items) return nullptr;
    auto it = items->widgets.find(std::string(id));
    return it == items->widgets.end() ? nullptr : it->second.data();
}

static QAction *day_qt_toolbar_action(void *win, const char *id) {
    DayToolbarItems *items = day_qt_toolbar_items_of(win);
    if (!items) return nullptr;
    auto it = items->actions.find(std::string(id));
    return it == items->actions.end() ? nullptr : it->second.data();
}

void day_qt_toolbar_focus(void *win, const char *id) {
    if (auto *edit = qobject_cast<QLineEdit *>(day_qt_toolbar_widget(win, id))) {
        edit->setFocus(Qt::ShortcutFocusReason);
        edit->selectAll();
    }
}

void day_qt_toolbar_set_text(void *win, const char *id, const char *text) {
    if (auto *edit = qobject_cast<QLineEdit *>(day_qt_toolbar_widget(win, id))) {
        QString next = QString::fromUtf8(text);
        if (edit->text() == next) return;
        // textChanged fires on a programmatic set too, which would echo into the signal.
        const bool blocked = edit->blockSignals(true);
        edit->setText(next);
        edit->blockSignals(blocked);
    }
}

// Completions for a toolbar search field (docs/search.md): Qt's own QCompleter, so the popup, the
// keyboard handling and the inline completion are the ones every Qt app has. An empty list drops
// the completer rather than leaving an empty popup armed.
void day_qt_toolbar_set_suggestions(void *win, const char *id, const char *joined) {
    auto *edit = qobject_cast<QLineEdit *>(day_qt_toolbar_widget(win, id));
    if (!edit) return;
    QString all = QString::fromUtf8(joined);
    QStringList items = all.isEmpty() ? QStringList{} : all.split(QLatin1Char('\n'));

    // One completer and one model per field, for the life of the field: only the string list is
    // replaced. The previous version built a new QCompleter on every keystroke and `deleteLater`d
    // the one the QLineEdit was still wired to — and clearing the query took that branch while the
    // very same edit was being torn down, because emptying the search also un-filters the sidebar,
    // which re-lowers the toolbar and `bar->clear()`s the widget out from under the pending
    // deletion. The process died with no Qt diagnostic at all.
    //
    // Reusing the model removes the whole class of problem: nothing is destroyed on a patch, so
    // there is no lifetime to get wrong, and it stops allocating two objects per keystroke.
    auto *c = edit->completer();
    if (!c) {
        auto *model = new QStringListModel(edit);
        c = new QCompleter(model, edit);
        c->setCaseSensitivity(Qt::CaseInsensitive);
        c->setCompletionMode(QCompleter::PopupCompletion);
        edit->setCompleter(c);
    }
    if (auto *model = qobject_cast<QStringListModel *>(c->model())) {
        model->setStringList(items);
    }
}

void day_qt_toolbar_set_checked(void *win, const char *id, int on) {
    QAction *a = day_qt_toolbar_action(win, id);
    if (!a || !a->isCheckable() || a->isChecked() == (on != 0)) return;
    const bool blocked = a->blockSignals(true);
    a->setChecked(on != 0);
    a->blockSignals(blocked);
}

void day_qt_toolbar_set_selected(void *win, const char *id, int index) {
    DayToolbarItems *items = day_qt_toolbar_items_of(win);
    if (!items) return;
    auto it = items->groups.find(std::string(id));
    if (it == items->groups.end() || !it->second) return;
    QAbstractButton *b = it->second->button(index);
    if (!b || b->isChecked()) return;
    const bool blocked = it->second->blockSignals(true);
    b->setChecked(true);
    it->second->blockSignals(blocked);
}

void day_qt_toolbar_set_enabled(void *win, const char *id, int on) {
    if (QAction *a = day_qt_toolbar_action(win, id)) a->setEnabled(on != 0);
    if (QWidget *w = day_qt_toolbar_widget(win, id)) w->setEnabled(on != 0);
}

// An item's words (a language change): the action's text, which the overflow menu and assistive
// technology read even when the button shows only its icon, and its tooltip.
void day_qt_toolbar_set_words(void *win, const char *id, const char *label, const char *tooltip) {
    const QString text = QString::fromUtf8(label);
    const QString tip = QString::fromUtf8(tooltip);
    if (QAction *a = day_qt_toolbar_action(win, id)) {
        a->setText(text);
        a->setToolTip(tip);
    }
    if (QWidget *w = day_qt_toolbar_widget(win, id)) {
        w->setToolTip(tip);
        w->setAccessibleName(text);
        if (auto *b = qobject_cast<QAbstractButton *>(w); b && !b->text().isEmpty()) b->setText(text);
        // A label item is its words: show the new ones.
        if (auto *l = qobject_cast<QLabel *>(w)) l->setText(text);
    }
}

void day_qt_toolbar_set_placeholder(void *win, const char *id, const char *text) {
    if (auto *edit = qobject_cast<QLineEdit *>(day_qt_toolbar_widget(win, id)))
        edit->setPlaceholderText(QString::fromUtf8(text));
}

void *day_qt_menu_new() { return new QMenu(); }

void *day_qt_menu_add_submenu(void *menu, const char *label) {
    return static_cast<QMenu *>(menu)->addMenu(QString::fromUtf8(label));
}

void day_qt_menu_add_separator(void *menu) {
    static_cast<QMenu *>(menu)->addSeparator();
}

/// Bind a shortcut string to an action, pairing the two delete keys.
///
/// Qt::Key_Delete is the FORWARD delete (⌦), a key most Mac keyboards do not have — while the
/// key macOS itself labels "delete" is ⌫, which Qt calls Backspace. So a plain `Delete`
/// shortcut, correct on Windows and Linux, reaches nothing a Mac user is likely to press.
/// Binding both makes it fire on whichever key the platform means by Delete, and matches
/// appkit, which folds the two names onto one key equivalent.
///
/// Done here rather than by shipping two sequences through the FFI: the pairing needs the KEY,
/// and any separator that encodes a list of sequences in one string can also appear inside one
/// (⌘, is Preferences, ⌘; is a real binding too).
static void day_qt_apply_shortcut(QAction *a, const char *shortcut) {
    if (!shortcut || !*shortcut)
        return;
    QKeySequence seq(QString::fromUtf8(shortcut));
    QList<QKeySequence> seqs{seq};
    if (seq.count() == 1) {
        QKeyCombination kc = seq[0];
        if (kc.key() == Qt::Key_Delete)
            seqs.append(QKeySequence(kc.keyboardModifiers() | Qt::Key_Backspace));
        else if (kc.key() == Qt::Key_Backspace)
            seqs.append(QKeySequence(kc.keyboardModifiers() | Qt::Key_Delete));
    }
    a->setShortcuts(seqs);
}

void day_qt_menu_add_action(void *menu, const char *label, uint64_t id,
                            const char *shortcut, int enabled, const char *icon,
                            int icon_fallback, int checked) {
    QAction *a = static_cast<QMenu *>(menu)->addAction(QString::fromUtf8(label));
    day_qt_apply_shortcut(a, shortcut);
    a->setEnabled(enabled != 0);
    // checked: -1 a plain command, 0/1 a checkable action sitting off/on. Qt toggles a checkable
    // action itself on trigger; day's rule is that the app owns the state and the next menu
    // install carries it, so that flip is undone below and the mark only ever comes from here.
    if (checked >= 0) {
        a->setCheckable(true);
        a->setChecked(checked != 0);
    }
    // The item's glyph, resolved exactly like a toolbar item's (docs/menus.md): theme name,
    // Day's own outline, then the QStyle standard set.
    if ((icon && *icon) || icon_fallback >= 0) {
        const int px = QApplication::style()
                           ? QApplication::style()->pixelMetric(QStyle::PM_SmallIconSize)
                           : 16;
        QIcon ic = day_qt_toolbar_icon(icon ? icon : "", icon_fallback, px);
        if (!ic.isNull()) a->setIcon(ic);
    }
    uint64_t aid = id;
    QObject::connect(a, &QAction::triggered, [a, aid, checked]() {
        if (checked >= 0) {
            const QSignalBlocker block(a);
            a->setChecked(checked != 0);
        }
        if (g_menu_cb) g_menu_cb(aid);
    });
}

// The top-level window a window-scoped menu role (Close/Minimize/Fullscreen) targets.
// Layered because each Qt-side answer goes stale in a state the macOS global menu bar can
// reach: focusWidget() is null whenever no child widget holds keyboard focus, and after a
// secondary window closes (hides) and the app is re-activated from outside, activeWindow()
// And focusWidget() are both null while AppKit considers the primary key. So: Qt's answer
// if it names a visible window, else the platform's key window mapped back to its widget,
// else — when exactly one candidate remains — that window. Never a hidden one: close() on
// an already-hidden window is a silent no-op, which is how "File ▸ Close does nothing"
// looked to the user.
static QWidget *day_qt_role_target() {
    if (QWidget *w = QApplication::activeWindow()) {
        if (w->isVisible()) return w;
    }
    if (QWidget *f = QApplication::focusWidget()) {
        QWidget *t = f->window();
        if (t->isVisible()) return t;
    }
    if (QWindow *fw = QGuiApplication::focusWindow()) {
        for (QWidget *tl : QApplication::topLevelWidgets())
            if (tl->windowHandle() == fw && tl->isVisible()) return tl;
    }
    QWidget *only = nullptr;
    for (QWidget *tl : QApplication::topLevelWidgets()) {
        if (!tl->isVisible() || tl->windowType() != Qt::Window) continue;
        if (only) return nullptr; // two candidates and no focus info — refuse to guess
        only = tl;
    }
    return only;
}

// role codes match day_spec::MenuRole order.
void day_qt_menu_add_role(void *menu, const char *label, int role, const char *shortcut) {
    QAction *a = static_cast<QMenu *>(menu)->addAction(QString::fromUtf8(label));
    day_qt_apply_shortcut(a, shortcut);
    switch (role) {
        case 0: QObject::connect(a, &QAction::triggered, []() { day_qt_edit_dispatch("cut"); }); break;
        case 1: QObject::connect(a, &QAction::triggered, []() { day_qt_edit_dispatch("copy"); }); break;
        case 2: QObject::connect(a, &QAction::triggered, []() { day_qt_edit_dispatch("paste"); }); break;
        case 3: QObject::connect(a, &QAction::triggered, []() { day_qt_edit_dispatch("selectAll"); }); break;
        case 4: QObject::connect(a, &QAction::triggered, []() { day_qt_edit_dispatch("undo"); }); break;
        case 5: QObject::connect(a, &QAction::triggered, []() { day_qt_edit_dispatch("redo"); }); break;
        case 6: QObject::connect(a, &QAction::triggered, []() { day_qt_edit_dispatch("del"); }); break;
        case 7: a->setMenuRole(QAction::AboutRole); break;
        case 8:
            a->setMenuRole(QAction::QuitRole);
            QObject::connect(a, &QAction::triggered, []() { qApp->quit(); });
            if (s_default_quit) s_default_quit->setShortcut(QKeySequence());
            break;
        case 9: a->setMenuRole(QAction::PreferencesRole); break;
        case 10:
            QObject::connect(a, &QAction::triggered, []() {
                if (QWidget *w = day_qt_role_target()) w->showMinimized();
            });
            break;
        case 11:
            QObject::connect(a, &QAction::triggered, []() {
                if (QWidget *w = day_qt_role_target()) w->close();
            });
            break;
        case 12:
            QObject::connect(a, &QAction::triggered, []() {
                if (QWidget *w = day_qt_role_target()) {
                    if (w->isFullScreen()) w->showNormal();
                    else w->showFullScreen();
                }
            });
            break;
        default: break;
    }
}

// Attach `menu` as `widget`'s context menu (secondary-click / long-press). A null menu clears it.
// Per-row context menus for the nav list (docs/menus.md): `menus` is a parallel array of
// QMenu* (null = no menu for that row). Menus are reparented to the list (freed with it /
// on the next set), and a custom-context request maps the click to its row's menu.
void day_qt_navlist_set_row_menus(void *w, void *const *menus, int32_t n) {
    auto *l = qobject_cast<QListWidget *>(static_cast<QWidget *>(w));
    if (!l) return;
    // Drop the previous set (tracked by object name, the day_ctx_menu pattern).
    for (QMenu *old : l->findChildren<QMenu *>(QStringLiteral("day_nav_row_menu"),
                                               Qt::FindDirectChildrenOnly)) {
        old->setObjectName(QString());
        old->deleteLater();
    }
    QObject::disconnect(l, &QWidget::customContextMenuRequested, nullptr, nullptr);
    auto *rows = new QVector<QMenu *>();
    for (int32_t i = 0; i < n; ++i) {
        QMenu *m = static_cast<QMenu *>(menus[i]);
        if (m) {
            m->setObjectName(QStringLiteral("day_nav_row_menu"));
            // Reparent KEEPING the window flags. A QMenu is a `Qt::Popup` top-level; the
            // one-argument `setParent` clears that, turning it into an ordinary child widget of
            // the list — which Qt then shows with its parent, drawing the menu's entries inline
            // over the top-left of the sidebar. The list is only its owner for lifetime, never
            // its layout parent.
            m->setParent(l, m->windowFlags());
            // Belt and braces: a child that has never been explicitly hidden is shown with its
            // parent, so say it once here.
            m->hide();
        }
        rows->append(m);
    }
    l->setContextMenuPolicy(Qt::CustomContextMenu);
    QObject::connect(l, &QWidget::customContextMenuRequested, l, [l, rows](const QPoint &pos) {
        QListWidgetItem *item = l->itemAt(pos);
        if (!item) return;
        // The menus are indexed by Day's rows; a heading maps to -1 and opens nothing.
        int row = day_qt_navlist_day_index(l, l->row(item));
        if (row >= 0 && row < rows->size() && (*rows)[row])
            (*rows)[row]->popup(l->mapToGlobal(pos));
    });
    // The vector dies with the connection's context object (the list) — leak-free enough for
    // a widget that lives as long as the sidebar; the menus themselves are children of `l`.
    QObject::connect(l, &QObject::destroyed, [rows]() { delete rows; });
}

/// The modifier keys held RIGHT now (docs/menus.md): shift 1, primary 2, alt 4 — the
/// `KeyEvent::SHIFT`/`PRIMARY`/`ALT` bits. Qt::ControlModifier is the platform's command key
/// (⌘ on macOS, where Qt swaps it with Meta; Ctrl elsewhere), which is what "primary" means.
/// queryKeyboardModifiers() asks the window system rather than reading the last event's
/// cached state, so it is right even when no event is in flight.
int day_qt_modifiers() {
    Qt::KeyboardModifiers k = QGuiApplication::queryKeyboardModifiers();
    int mods = 0;
    if (k & Qt::ShiftModifier) mods |= 1;
    if (k & Qt::ControlModifier) mods |= 2;
    if (k & Qt::AltModifier) mods |= 4;
    return mods;
}

// Summon-time context menus (docs/menus.md "Dynamic context menus"): the callback builds a
// fresh QMenu per right-click, so the items reflect the state under the pointer. Ownership
// mirrors day_qt_set_context_menu — parented to the widget with window flags kept — and each
// summon drops the previous menu.
void day_qt_context_menu_fn(void *w, uint64_t node,
                            void *(*cb)(uint64_t, double, double)) {
    QWidget *widget = static_cast<QWidget *>(w);
    QObject::disconnect(widget, &QWidget::customContextMenuRequested, nullptr, nullptr);
    widget->setContextMenuPolicy(Qt::CustomContextMenu);
    QObject::connect(widget, &QWidget::customContextMenuRequested,
                     [widget, node, cb](const QPoint &pos) {
                         void *raw = cb(node, double(pos.x()), double(pos.y()));
                         if (!raw) return;
                         if (QMenu *old = widget->findChild<QMenu *>(
                                 QStringLiteral("day_ctx_menu_fn"), Qt::FindDirectChildrenOnly)) {
                             old->setObjectName(QString());
                             old->deleteLater();
                         }
                         QMenu *m = static_cast<QMenu *>(raw);
                         m->setObjectName(QStringLiteral("day_ctx_menu_fn"));
                         m->setParent(widget, m->windowFlags());
                         m->popup(widget->mapToGlobal(pos));
                     });
}

// Menu buttons (docs/menus.md "Menu buttons"): the button's click (pointer, Space, the
// accessibility press) asks `cb` for a fresh QMenu and pops it under the button, where
// QPushButton::showMenu puts a menu it owns. The button reads as pressed while the menu is up.
// Ownership mirrors day_qt_context_menu_fn: parented to the button with window flags kept, and
// each open drops the previous menu.
void day_qt_button_menu_fn(void *w, uint64_t key, void *(*cb)(uint64_t, double, double)) {
    QPushButton *b = qobject_cast<QPushButton *>(static_cast<QWidget *>(w));
    if (!b || b->property("dayMenuButton").toBool()) return;
    b->setProperty("dayMenuButton", true);
    QObject::connect(b, &QPushButton::clicked, [b, key, cb]() {
        void *raw = cb(key, 0.0, 0.0);
        if (!raw) return;
        if (QMenu *old = b->findChild<QMenu *>(QStringLiteral("day_btn_menu"),
                                              Qt::FindDirectChildrenOnly)) {
            old->setObjectName(QString());
            old->deleteLater();
        }
        QMenu *m = static_cast<QMenu *>(raw);
        m->setObjectName(QStringLiteral("day_btn_menu"));
        m->setParent(b, m->windowFlags());
        b->setDown(true);
        QObject::connect(m, &QMenu::aboutToHide, b, [b]() { b->setDown(false); });
        m->popup(b->mapToGlobal(b->rect().bottomLeft()));
    });
}

void day_qt_set_context_menu(void *w, void *menu) {
    QWidget *widget = static_cast<QWidget *>(w);
    // Drop any previously attached context menu + its connection (tracked by object name).
    if (QMenu *old = widget->findChild<QMenu *>(QStringLiteral("day_ctx_menu"),
                                                Qt::FindDirectChildrenOnly)) {
        old->setObjectName(QString()); // so it isn't re-found before deleteLater runs
        old->deleteLater();
    }
    QObject::disconnect(widget, &QWidget::customContextMenuRequested, nullptr, nullptr);
    if (!menu) {
        widget->setContextMenuPolicy(Qt::DefaultContextMenu);
        return;
    }
    QMenu *m = static_cast<QMenu *>(menu);
    m->setObjectName(QStringLiteral("day_ctx_menu"));
    // Freed with the widget — but keep the menu's own window flags. The one-argument
    // setParent() clears them, which turns a Qt::Popup into a plain child widget: the menu
    // then lays out inside its parent and shows on screen permanently instead of popping up
    // on secondary-click.
    m->setParent(widget, m->windowFlags());
    widget->setContextMenuPolicy(Qt::CustomContextMenu);
    QObject::connect(widget, &QWidget::customContextMenuRequested,
                     [widget, m](const QPoint &pos) { m->popup(widget->mapToGlobal(pos)); });
}

// Status items (docs/status-item.md): a QSystemTrayIcon, which speaks StatusNotifierItem +
// dbusmenu on Linux (and falls back to XEmbed), Shell_NotifyIcon on Windows, NSStatusItem on
// macOS. Whether any host shows it is QSystemTrayIcon::isSystemTrayAvailable().
int day_qt_tray_available(void) { return QSystemTrayIcon::isSystemTrayAvailable() ? 1 : 0; }

void *day_qt_tray_new(void) {
    auto *tray = new QSystemTrayIcon(qApp);
    QObject::connect(tray, &QSystemTrayIcon::activated, tray,
                     [tray](QSystemTrayIcon::ActivationReason reason) {
        if (reason != QSystemTrayIcon::Trigger) return;
        const uint64_t activate = tray->property("dayActivate").toULongLong();
        if (activate) {
            if (g_menu_cb) g_menu_cb(activate);
        } else if (QMenu *menu = tray->contextMenu()) {
            // No action of its own: any click opens the menu.
            menu->popup(QCursor::pos());
        }
    });
    return tray;
}

// Apply a spec: the icon (the toolbar's icon spec, drawn as a mask when `mask`), the hover text,
// the menu (a QMenu built by the day_qt_menu_* builder; the tray takes it over and deletes the
// previous one) and the click action (0 = a click opens the menu).
void day_qt_tray_update(void *t, const char *icon, int fallback, int mask, const char *tooltip,
                        void *menu, uint64_t activate) {
    auto *tray = static_cast<QSystemTrayIcon *>(t);
    QIcon qi = day_qt_toolbar_icon(icon, fallback, 22);
    if (qi.isNull()) qi = QApplication::windowIcon();
    qi.setIsMask(mask != 0);
    tray->setIcon(qi);
    tray->setToolTip(QString::fromUtf8(tooltip));
    tray->setProperty("dayActivate", QVariant::fromValue<qulonglong>(activate));
    QMenu *old = tray->contextMenu();
    tray->setContextMenu(static_cast<QMenu *>(menu));
    if (old && old != menu) old->deleteLater();
    tray->show();
}

void day_qt_tray_delete(void *t) {
    auto *tray = static_cast<QSystemTrayIcon *>(t);
    if (QMenu *menu = tray->contextMenu()) menu->deleteLater();
    tray->hide();
    tray->deleteLater();
}

// Native hierarchy, with independently owned viewport cells. Model rebuilds never own or
// delete Day's row anchors; collapsed/offscreen cells are hidden and recycled on the Rust side.
class DayTreeDelegate : public QStyledItemDelegate {
public:
    using QStyledItemDelegate::QStyledItemDelegate;
    void paint(QPainter *p, const QStyleOptionViewItem &option, const QModelIndex &index) const override {
        QStyleOptionViewItem opt(option); initStyleOption(&opt,index); opt.text.clear();
        const auto *w=option.widget;
        (w ? w->style() : QApplication::style())->drawControl(QStyle::CE_ItemViewItem,&opt,p,w);
    }
};
class DayTreeWidget : public QTreeWidget {
public:
    uint64_t node;
    int rowHeight;
    std::map<uint64_t, QTreeWidgetItem *> nodes;
    std::map<uint64_t, QWidget *> cells;
    void (*viewportChanged)(void *);
    DayTreeWidget(uint64_t n, int h, void (*v)(void *)) : node(n), rowHeight(h), viewportChanged(v) {}
    QRect cellRect(QTreeWidgetItem *it) const {
        QRect r = visualItemRect(it);
        if (r.isEmpty() || it->isHidden()) return {};
        for (auto *p = it->parent(); p; p = p->parent()) if (!p->isExpanded()) return {};
        int depth = 1;
        for (auto *p = it->parent(); p; p = p->parent()) ++depth;
        r.setLeft(depth * indentation());
        r.setRight(viewport()->width());
        return r;
    }
    void sync() {
        for (auto const &entry : cells) {
            auto found = nodes.find(entry.first);
            const QRect r = found == nodes.end() ? QRect() : cellRect(found->second);
            const bool visible = !r.isEmpty() && r.intersects(viewport()->rect());
            entry.second->setVisible(visible);
            if (visible) entry.second->setGeometry(r);
        }
        if (viewportChanged) viewportChanged(this);
    }
protected:
    void resizeEvent(QResizeEvent *e) override { QTreeWidget::resizeEvent(e); sync(); }
    void scrollContentsBy(int dx, int dy) override { QTreeWidget::scrollContentsBy(dx, dy); sync(); }
};
void *day_qt_tree_new(uint64_t id, double height, double indent, int selectable, int multi,
    void (*expanded)(uint64_t,uint64_t,int), void (*selected)(uint64_t,const uint64_t *,int),
    void (*viewport)(void *)) {
    auto *t = new DayTreeWidget(id, std::max(1, int(height)), viewport);
    t->setItemDelegate(new DayTreeDelegate(t));
    t->setHeaderHidden(true); t->setFrameShape(QFrame::NoFrame);
    t->setIndentation(std::max(0, int(indent))); t->setUniformRowHeights(true);
    t->setHorizontalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
    t->setSelectionMode(!selectable ? QAbstractItemView::NoSelection : multi ? QAbstractItemView::ExtendedSelection : QAbstractItemView::SingleSelection);
    QObject::connect(t, &QTreeWidget::itemExpanded, t, [t,expanded](QTreeWidgetItem *i) { t->sync(); expanded(t->node, i->data(0,Qt::UserRole).toULongLong(),1); });
    QObject::connect(t, &QTreeWidget::itemCollapsed, t, [t,expanded](QTreeWidgetItem *i) { t->sync(); expanded(t->node, i->data(0,Qt::UserRole).toULongLong(),0); });
    QObject::connect(t, &QTreeWidget::itemSelectionChanged, t, [t,selected]() {
        std::vector<uint64_t> tokens;
        for (auto *i : t->selectedItems()) tokens.push_back(i->data(0,Qt::UserRole).toULongLong());
        selected(t->node,tokens.data(),int(tokens.size()));
    });
    return t;
}
void day_qt_tree_begin(void *w) {
    auto *t = static_cast<DayTreeWidget *>(w); t->blockSignals(true);
    for (auto const &c : t->cells) c.second->hide();
    t->clear(); t->nodes.clear();
}
void day_qt_tree_add(void *w, uint64_t token, uint64_t parent, int hasParent, const char *text, int expandable, int header, int open) {
    auto *t = static_cast<DayTreeWidget *>(w);
    auto *i = new QTreeWidgetItem();
    i->setData(0,Qt::UserRole,QVariant::fromValue<qulonglong>(token));
    i->setText(0,QString::fromUtf8(text));
    // Text supplies native type-ahead/accessibility; Day paints its row above this.
    i->setSizeHint(0,QSize(0,t->rowHeight));
    i->setFlags(header ? Qt::ItemIsEnabled : Qt::ItemIsEnabled | Qt::ItemIsSelectable);
    i->setChildIndicatorPolicy(expandable ? QTreeWidgetItem::ShowIndicator : QTreeWidgetItem::DontShowIndicator);
    auto p = t->nodes.find(parent);
    if (hasParent && p != t->nodes.end()) p->second->addChild(i); else t->addTopLevelItem(i);
    i->setExpanded(open != 0); t->nodes[token] = i;
}
void day_qt_tree_end(void *w) {
    auto *t = static_cast<DayTreeWidget *>(w); t->doItemsLayout(); t->blockSignals(false); t->sync();
}
void *day_qt_tree_cell(void *w, uint64_t token) {
    auto *t = static_cast<DayTreeWidget *>(w);
    auto &cell = t->cells[token];
    if (!cell) { cell = new QWidget(t->viewport()); }
    t->sync(); return cell;
}
int day_qt_tree_frame(void *w, uint64_t token, double *width) {
    auto *t = static_cast<DayTreeWidget *>(w); auto i = t->nodes.find(token);
    if (i == t->nodes.end()) return 0;
    const QRect r = t->cellRect(i->second); *width = r.width();
    return !r.isEmpty() && r.intersects(t->viewport()->rect());
}
void day_qt_tree_expand(void *w, uint64_t token, int open) {
    auto *t = static_cast<DayTreeWidget *>(w); auto i = t->nodes.find(token);
    if (i == t->nodes.end()) return;
    const QSignalBlocker blocked(t); i->second->setExpanded(open != 0); t->sync();
}
void day_qt_tree_select(void *w, const uint64_t *tokens, int len) {
    auto *t = static_cast<DayTreeWidget *>(w); const QSignalBlocker blocked(t); t->clearSelection();
    for (int n=0; n<len; ++n) { auto i=t->nodes.find(tokens[n]); if(i!=t->nodes.end() && (i->second->flags() & Qt::ItemIsSelectable)) i->second->setSelected(true); }
}
void day_qt_tree_reveal(void *w, uint64_t token) {
    auto *t = static_cast<DayTreeWidget *>(w); auto i=t->nodes.find(token);
    if(i!=t->nodes.end()) t->scrollToItem(i->second);
    t->sync();
}

} // extern "C"
