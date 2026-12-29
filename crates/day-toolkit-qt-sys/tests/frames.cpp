// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0
//
// The frame pump behind `day::frame` (docs/frames.md): a frame paints what the callback changed
// and nothing else, a request for a whole repaint still gets one, a cancelled frame never
// arrives, and a window may close inside its own frame or with one on the way.
#include <QApplication>
#include <QElapsedTimer>
#include <QPointer>
#include <QWidget>
#include <QWindow>
#include <cstdio>
#include <cstdlib>
#include <functional>

extern "C" {
void day_qt_open_file(const char *) {}
void day_qt_request_frame(void *, unsigned long long, void (*)(unsigned long long, double));
void day_qt_cancel_frame(unsigned long long);
void day_qt_window_destroy(void *);
}

#define CHECK(cond)                                                                              \
    do {                                                                                         \
        if (!(cond)) {                                                                           \
            std::fprintf(stderr, "%s:%d: CHECK failed: %s\n", __FILE__, __LINE__, #cond);        \
            std::abort();                                                                        \
        }                                                                                        \
    } while (0)

struct Counted : QWidget {
    int paints = 0;
    using QWidget::QWidget;
    void paintEvent(QPaintEvent *) override { paints++; }
};

// What the next frame does; the token it came with goes to `last`.
static std::function<void()> on_frame;
static unsigned long long last = 0;
static void frame(unsigned long long token, double) {
    last = token;
    if (on_frame) on_frame();
}

static bool wait_for(const std::function<bool()> &done, int ms = 5000) {
    QElapsedTimer clock;
    clock.start();
    while (!done() && clock.elapsed() < ms) QApplication::processEvents(QEventLoop::AllEvents, 5);
    return done();
}
static void settle() {
    wait_for([] { return false; }, 100);
}

int main(int argc, char **argv) {
    QApplication app(argc, argv);
    auto *top = new QWidget;
    top->resize(200, 100);
    auto *moving = new Counted(top);
    auto *still = new Counted(top);
    moving->setGeometry(0, 0, 100, 100);
    still->setGeometry(100, 0, 100, 100);
    top->show();
    CHECK(wait_for([&] { return moving->paints > 0 && still->paints > 0; }));
    settle();

    // Ten frames, each changing one of the two.
    const int moved = moving->paints, stood = still->paints;
    unsigned long long token = 1;
    on_frame = [&] {
        moving->update();
        if (token < 10) day_qt_request_frame(still, ++token, frame);
    };
    day_qt_request_frame(still, token, frame);
    CHECK(wait_for([&] { return last == 10; }));
    settle();
    CHECK(moving->paints >= moved + 10);
    CHECK(still->paints == stood);

    // Someone else's request for the window is still an order to paint all of it.
    on_frame = nullptr;
    top->windowHandle()->requestUpdate();
    CHECK(wait_for([&] { return still->paints > stood; }));

    // A cancelled frame never arrives, and the next one does.
    day_qt_request_frame(top, 11, frame);
    day_qt_cancel_frame(11);
    settle();
    CHECK(last == 10);
    day_qt_request_frame(top, 12, frame);
    CHECK(wait_for([] { return last == 12; }));

    // The window closes for good inside its own frame, the way Day closes one: Qt looks at the
    // window again once the frame is delivered, so it may not be deleted on the spot.
    QPointer<QWidget> gone = top;
    on_frame = [&] { day_qt_window_destroy(top); };
    day_qt_request_frame(top, 13, frame);
    CHECK(wait_for([&] { return gone.isNull(); }));
    CHECK(last == 13);
    settle();

    // Or with a frame on the way, which goes with it.
    on_frame = nullptr;
    auto *brief = new QWidget;
    brief->show();
    day_qt_request_frame(brief, 14, frame);
    delete brief;
    settle();
    CHECK(last == 13);
    std::puts("frames ok");
    return 0;
}
