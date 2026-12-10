// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

import XCTest

// Drags the rows of the conformance app's sidebar fixtures (DAY_NATIVE_NAV_DRAG_TEST) with real
// touches. The rows move only when UIKit's own drag and drop reports the drop.
class NavDragCase: XCTestCase {
    var app: XCUIApplication!

    /// The fixture to launch: the value of DAY_NATIVE_NAV_DRAG_TEST.
    var fixture: String { "1" }

    override func setUp() {
        continueAfterFailure = false
        app = XCUIApplication(bundleIdentifier: "dev.daybrite.conformance")
        app.launchEnvironment["DAY_NATIVE_NAV_DRAG_TEST"] = fixture
        app.launch()
        XCTAssertTrue(row("Alpha").waitForExistence(timeout: 20))
    }

    func row(_ title: String) -> XCUIElement {
        app.cells.containing(.staticText, identifier: title).firstMatch
    }

    /// A row or a heading by its words. A grouped list shows its headings in capitals, and
    /// keeps a heading it has stopped showing for reuse, so the one on screen is the one that
    /// can be touched.
    func text(_ title: String) -> XCUIElement {
        let found = app.staticTexts.matching(NSPredicate(format: "label ==[c] %@", title))
        let all = found.allElementsBoundByIndex
        return all.first { $0.isHittable } ?? found.firstMatch
    }

    /// Those of `titles` on screen, from the top down.
    func shown(_ titles: [String]) -> [String] {
        titles
            .filter { text($0).exists }
            .sorted { text($0).frame.minY < text($1).frame.minY }
    }

    /// The feeds from the top of the screen down.
    func feeds() -> [String] {
        shown(["Alpha", "Beta", "Gamma", "Delta"])
    }

    func expect(_ order: [String], _ what: String) {
        let settled = XCTNSPredicateExpectation(
            predicate: NSPredicate { _, _ in self.shown(order) == order }, object: nil)
        XCTAssertEqual(
            XCTWaiter.wait(for: [settled], timeout: 5), .completed, "\(what): \(shown(order))")
    }

    func photograph(_ name: String) {
        let shot = XCTAttachment(screenshot: app.screenshot())
        shot.name = name
        shot.lifetime = .keepAlways
        add(shot)
    }

    /// Press a row until it lifts, then carry it to a point in the row `over`. The press ends
    /// as the lift begins: held longer, a row with a menu opens the menu and a finger moving
    /// over it chooses from it.
    func drag(_ title: String, over: String, dy: CGFloat) {
        let start = row(title).coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5))
        let end = row(over).coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: dy))
        start.press(
            forDuration: 0.6, thenDragTo: end, withVelocity: .slow, thenHoldForDuration: 0.5)
    }

}

final class NavDragTests: NavDragCase {
    func testRowsDragWithinTheirRun() {
        XCTAssertEqual(feeds(), ["Alpha", "Beta", "Gamma", "Delta"])
        photograph("Before")

        // Down: Alpha lands below Gamma.
        drag("Alpha", over: "Gamma", dy: 0.9)
        expect(["Beta", "Gamma", "Alpha", "Delta"], "Alpha dropped below Gamma")
        photograph("Alpha below Gamma")

        // Up: Delta lands above Beta, at the top of the run.
        drag("Delta", over: "Beta", dy: 0.1)
        expect(["Delta", "Beta", "Gamma", "Alpha"], "Delta dropped above Beta")
        photograph("Delta first")

        // A row that carries a menu drags too: Gamma lands below Alpha, at the run's end.
        drag("Gamma", over: "Alpha", dy: 0.9)
        expect(["Delta", "Beta", "Alpha", "Gamma"], "Gamma dropped below Alpha")
        XCTAssertFalse(app.buttons["Mark Read"].exists, "A drag opens no menu")

        // A row outside the run is no place to drop: the order stays.
        drag("Beta", over: "Starred", dy: 0.9)
        expect(["Delta", "Beta", "Alpha", "Gamma"], "Beta dropped on a fixed row")

        // A fixed row does not lift.
        drag("Starred", over: "Alpha", dy: 0.5)
        expect(["Delta", "Beta", "Alpha", "Gamma"], "Starred dragged")
        XCTAssertGreaterThan(row("Starred").frame.minY, row("Gamma").frame.minY)
        photograph("After")

        // The rows still open their pages.
        row("Delta").tap()
        XCTAssertTrue(app.staticTexts["Page Delta"].waitForExistence(timeout: 5))
    }

    func testLongPressStillOpensTheRowMenu() {
        XCTAssertTrue(app.staticTexts["Today 0"].exists)
        row("Beta").press(forDuration: 1.2)
        let command = app.buttons["Mark Read"].firstMatch
        XCTAssertTrue(command.waitForExistence(timeout: 5), "A long press opens the row's menu")
        photograph("Row menu")
        command.tap()
        XCTAssertTrue(app.staticTexts["Today 1"].waitForExistence(timeout: 5))
        XCTAssertEqual(feeds(), ["Alpha", "Beta", "Gamma", "Delta"])
    }
}

// The same feeds in two sections that rows drag between (the fixture's `regroup` mode).
final class NavRegroupTests: NavDragCase {
    override var fixture: String { "regroup" }

    func testRowsDragBetweenSections() {
        let start = ["Inbox", "Alpha", "Beta", "Later", "Gamma", "Delta", "Kept", "Starred"]
        XCTAssertEqual(shown(start), start)

        // Into the next section, between its rows.
        drag("Alpha", over: "Gamma", dy: 0.9)
        expect(
            ["Inbox", "Beta", "Later", "Gamma", "Alpha", "Delta", "Kept", "Starred"],
            "Alpha dropped into Later")
        photograph("Alpha in Later")

        // Back up to the end of the first section: UIKit gives a row's own place to a row
        // carried onto it from below, so the end of a section is the space under its last row.
        drag("Delta", over: "Beta", dy: 1.25)
        expect(
            ["Inbox", "Beta", "Delta", "Later", "Gamma", "Alpha", "Kept", "Starred"],
            "Delta dropped at the end of Inbox")

        // To the top of a section, right under its heading.
        drag("Alpha", over: "Beta", dy: 0.1)
        expect(
            ["Inbox", "Alpha", "Beta", "Delta", "Later", "Gamma", "Kept", "Starred"],
            "Alpha dropped at the top of Inbox")
        photograph("Alpha first in Inbox")

        // A section that holds a fixed row takes no drop.
        drag("Beta", over: "Starred", dy: 0.9)
        expect(
            ["Inbox", "Alpha", "Beta", "Delta", "Later", "Gamma", "Kept", "Starred"],
            "Beta dropped into Kept")

        // The rows still open their pages.
        row("Gamma").tap()
        XCTAssertTrue(app.staticTexts["Page Gamma"].waitForExistence(timeout: 5))
    }
}
