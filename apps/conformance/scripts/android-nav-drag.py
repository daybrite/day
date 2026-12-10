#!/usr/bin/env python3
# Copyright © The Daybrite Project
# SPDX-License-Identifier: MPL-2.0

"""Native touch regression tests for the Material sidebar's row drag.

Build the conformance app for android-material first. Name the device with --serial or
ANDROID_SERIAL: the script never picks one itself. Every gesture goes through the OS input
pipeline (`adb shell input`), and every reading comes from the accessibility tree
(`uiautomator dump`).
"""

import argparse
import os
import re
import subprocess
import time
from pathlib import Path


ROOT = Path(__file__).resolve().parents[3]
APP = ROOT / "apps/conformance"
NODE = re.compile(r'<node[^>]*?text="([^"]+)"[^>]*?bounds="\[(\d+),(\d+)\]\[(\d+),(\d+)\]"')


class Harness:
    def __init__(self, day, adb, serial):
        self.day = [day, "--project", str(APP)]
        self.adb = [adb, "-s", serial]
        self.env = dict(os.environ, ANDROID_SERIAL=serial)
        self.passed = []

    def run(self, args, timeout=60):
        result = subprocess.run(
            args, text=True, capture_output=True, timeout=timeout, env=self.env)
        if result.returncode:
            raise AssertionError(f"{' '.join(args)}\n{result.stdout}\n{result.stderr}")
        return result.stdout

    def shell(self, *args):
        return self.run(self.adb + ["shell", *args])

    def launch(self, mode):
        self.run(self.adb + ["shell", "am", "force-stop", "dev.daybrite.conformance"])
        self.run(self.day + ["launch", "-t", "android-material", "--skip-build",
                             "--env", f"DAY_NATIVE_NAV_DRAG_TEST={mode}", "--detach"],
                 timeout=180)
        self.wait(lambda rows: "Starred" in rows, "the sidebar")

    def nodes(self):
        """Every text on screen with its vertical extent, top to bottom."""
        for _ in range(5):
            path = "/sdcard/day-native-nav-drag.xml"
            self.shell("uiautomator", "dump", path)
            found = [(int(m[3]), int(m[5]), int(m[2]), int(m[4]), m[1])
                     for m in NODE.finditer(self.shell("cat", path))]
            if found:
                return sorted(found)
            time.sleep(0.5)
        raise AssertionError("the accessibility tree is empty")

    def rows(self):
        return [node[4] for node in self.nodes()]

    def wait(self, ready, what, timeout=10):
        deadline = time.monotonic() + timeout
        while True:
            rows = self.rows()
            if ready(rows):
                return rows
            if time.monotonic() > deadline:
                raise AssertionError(f"waited for {what}, found {rows}")
            time.sleep(0.3)

    def expect(self, rows, what):
        self.wait(lambda found: found == rows, f"{what}: {rows}")

    def point(self, title):
        for top, bottom, left, right, text in self.nodes():
            if text == title:
                return (left + right) // 2, (top + bottom) // 2
        raise AssertionError(f"no {title!r} on screen")

    def gap(self, title, above=None, below=None):
        """Where the finger carries the row `title` to open the gap above the row or heading
        `above`, or below `below`. The toolkit judges the lifted row's middle against the
        other rows as they stand once it has left its place, so this does the same."""
        nodes = self.nodes()
        middles = {text: (top + bottom) / 2 for top, bottom, _, _, text in nodes}
        titles = [node[4] for node in nodes]
        rows = [text for text in titles if text in ROWS]
        at = rows.index(title)
        step = middles[rows[at + 1]] - middles[title] if at + 1 < len(rows) \
            else middles[title] - middles[rows[at - 1]]
        rest = [text for text in titles if text != title]
        stood = {text: middles[text] - (step if middles[text] > middles[title] else 0)
                 for text in rest}
        if above is not None:
            lower = rest.index(above)
            upper = stood[rest[lower - 1]] if lower else stood[above] - step
            return (upper + stood[above]) / 2
        upper = rest.index(below)
        lower = stood[rest[upper + 1]] if upper + 1 < len(rest) else stood[below] + step
        return (stood[below] + lower) / 2

    def drag(self, title, above=None, below=None):
        """A long press on the row's middle, then a carry to the gap, in one OS gesture."""
        x, y = self.point(title)
        to = self.gap(title, above=above, below=below)
        self.shell("input", "draganddrop", str(x), str(y), str(x), str(round(to)), "1500")

    def record(self, name):
        self.passed.append(name)
        print(f"ok  {name}")


ROWS = ("Alpha", "Beta", "Gamma", "Delta", "Starred")


def feeds(harness):
    return [row for row in harness.rows() if row in ROWS[:4]]


def reorder(h):
    h.launch("1")
    start = ["Today 0", "Feeds", "Alpha", "Beta", "Gamma", "Delta", "Kept", "Starred"]
    h.expect(start, "the fixture")

    # Down, a row without a menu: Alpha lands below Gamma.
    h.drag("Alpha", below="Gamma")
    h.expect(["Today 0", "Feeds", "Beta", "Gamma", "Alpha", "Delta", "Kept", "Starred"],
             "Alpha below Gamma")
    h.record("a row drags down within its run")

    # Up: Delta lands above Beta, at the top of the run.
    h.drag("Delta", above="Beta")
    h.expect(["Today 0", "Feeds", "Delta", "Beta", "Gamma", "Alpha", "Kept", "Starred"],
             "Delta above Beta")
    h.record("a row drags up within its run")

    # Past the run's end the gap stays at the end: Beta lands last among the feeds.
    h.drag("Beta", below="Starred")
    h.expect(["Today 0", "Feeds", "Delta", "Gamma", "Alpha", "Beta", "Kept", "Starred"],
             "Beta past the end of its run")
    h.record("a drop past the run lands at its end")

    # A fixed row does not lift.
    h.drag("Starred", above="Gamma")
    h.expect(["Today 0", "Feeds", "Delta", "Gamma", "Alpha", "Beta", "Kept", "Starred"],
             "Starred dragged")
    h.record("a fixed row stays")

    # A long press on a row with a menu opens the menu, and the menu works.
    x, y = h.point("Gamma")
    h.shell("input", "swipe", str(x), str(y), str(x), str(y), "900")
    h.wait(lambda rows: "Mark Read" in rows, "the row menu")
    mx, my = h.point("Mark Read")
    h.shell("input", "tap", str(mx), str(my))
    h.expect(["Today 1", "Feeds", "Delta", "Gamma", "Alpha", "Beta", "Kept", "Starred"],
             "the menu command")
    h.record("a long press still opens the row menu")

    # The same row drags once the finger moves on: the menu closes and the row lands.
    x, y = h.point("Gamma")
    to = round(h.gap("Gamma", below="Beta"))
    h.shell("input", "motionevent", "DOWN", str(x), str(y))
    h.wait(lambda rows: "Mark Read" in rows, "the row menu under a held finger")
    for step in range(1, 9):
        h.shell("input", "motionevent", "MOVE", str(x), str(y + (to - y) * step // 8))
    h.shell("input", "motionevent", "UP", str(x), str(to))
    h.expect(["Today 1", "Feeds", "Delta", "Alpha", "Beta", "Gamma", "Kept", "Starred"],
             "Gamma below Beta")
    h.record("a row with a menu drags when the finger moves on")

    # The rows still open their pages.
    x, y = h.point("Delta")
    h.shell("input", "tap", str(x), str(y))
    h.wait(lambda rows: "Page Delta" in rows, "the page of a moved row")
    h.record("a moved row opens its page")


def regroup(h):
    h.launch("regroup")
    start = ["Today 0", "Inbox", "Alpha", "Beta", "Later", "Gamma", "Delta", "Kept", "Starred"]
    h.expect(start, "the fixture")

    # Into the next section, between its rows.
    h.drag("Alpha", above="Delta")
    h.expect(["Today 0", "Inbox", "Beta", "Later", "Gamma", "Alpha", "Delta", "Kept", "Starred"],
             "Alpha into Later")
    h.record("a row drags into another section")

    # Back up to the end of the first section: the gap above the next heading.
    h.drag("Delta", above="Later")
    h.expect(["Today 0", "Inbox", "Beta", "Delta", "Later", "Gamma", "Alpha", "Kept", "Starred"],
             "Delta to the end of Inbox")
    h.record("a row drags to the end of the section above")

    # To the top of a section: the gap right under its heading.
    h.drag("Alpha", above="Beta")
    h.expect(["Today 0", "Inbox", "Alpha", "Beta", "Delta", "Later", "Gamma", "Kept", "Starred"],
             "Alpha to the top of Inbox")
    h.record("a row drags under another section's heading")

    # A section that holds a fixed row takes no drop.
    h.drag("Beta", below="Starred")
    h.expect(["Today 0", "Inbox", "Alpha", "Beta", "Delta", "Later", "Gamma", "Kept", "Starred"],
             "Beta into Kept")
    h.record("a section with a fixed row takes no drop")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--day", default=str(ROOT / "target/debug/day"))
    parser.add_argument("--adb", default="adb")
    parser.add_argument("--serial", default=os.environ.get("ANDROID_SERIAL"))
    args = parser.parse_args()
    if not args.serial:
        parser.error("name the device with --serial or ANDROID_SERIAL")
    harness = Harness(args.day, args.adb, args.serial)
    reorder(harness)
    regroup(harness)
    print(f"{len(harness.passed)} native sidebar drag checks passed")


if __name__ == "__main__":
    main()
