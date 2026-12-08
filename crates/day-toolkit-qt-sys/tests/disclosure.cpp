// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0
#include <QApplication>
#include <QAccessible>
#include <QToolButton>
#include <QImage>
#include <QStyleFactory>
#include <cassert>
#include <cstdint>

extern "C" {
void day_qt_open_file(const char *) {}
void *day_qt_app_new(const char *);
void day_qt_set_a11y_traits(void *, int, int, const char *, int, int, int);
void *day_qt_disclosure_new(const char *, int, int, uint64_t, void (*)(uint64_t, int));
void day_qt_disclosure_expanded(void *, int);
void day_qt_widget_set_direction(void *, int);
}

int main() {
    day_qt_app_new("Day disclosure fixture");
    static int events = 0;
    auto *button = static_cast<QToolButton *>(day_qt_disclosure_new("Fixture", 0, 1, 42,
        [](uint64_t node, int on) { assert(node == 42 && on); ++events; }));
    assert(button->isRightToLeft() && button->arrowType() == Qt::LeftArrow);
    day_qt_set_a11y_traits(button, 0, 0, nullptr, 0, -1, 0);
    auto *ax = QAccessible::queryAccessibleInterface(button);
    assert(ax && ax->state().expandable && ax->state().collapsed && !ax->state().expanded);
    assert(ax->text(QAccessible::Name) == "Fixture");
    auto *actions = ax->actionInterface();
    assert(actions && actions->actionNames().contains(QAccessibleActionInterface::pressAction()));
    actions->doAction(QAccessibleActionInterface::pressAction());
    assert(events == 1 && button->arrowType() == Qt::DownArrow);
    day_qt_set_a11y_traits(button, 0, 0, nullptr, 0, -1, 1);
    assert(ax->state().expanded && !ax->state().collapsed);
    day_qt_widget_set_direction(button, 0);
    assert(button->arrowType() == Qt::DownArrow);
    day_qt_disclosure_expanded(button, 0);
    assert(events == 1 && button->arrowType() == Qt::RightArrow);
    day_qt_widget_set_direction(button, 1);
    assert(button->arrowType() == Qt::LeftArrow);
    // The style must move the indicator to the leading side in both directions.
    // A checked bevel or a shifting title would change pixels outside the indicator.
    button->setStyle(QStyleFactory::create("Fusion"));
    button->resize(button->sizeHint());
    const auto pixels = [&] {
        QImage frame(button->size(), QImage::Format_ARGB32_Premultiplied);
        frame.fill(Qt::transparent);
        button->render(&frame);
        return frame;
    };
    for (bool rtl : {false, true}) {
        day_qt_widget_set_direction(button, rtl);
        day_qt_disclosure_expanded(button, 0);
        const auto closed = pixels();
        day_qt_disclosure_expanded(button, 1);
        const auto opened = pixels();
        QRect changed;
        for (int y = 0; y < closed.height(); ++y)
            for (int x = 0; x < closed.width(); ++x)
                if (closed.pixel(x,y) != opened.pixel(x,y)) changed |= QRect(x,y,1,1);
        assert(!changed.isEmpty());
        assert(rtl ? changed.left() >= button->width()/2 : changed.right() < button->width()/2);
    }
    delete button;
}
