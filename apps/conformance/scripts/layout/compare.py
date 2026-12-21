#!/usr/bin/env python3
# Copyright © The Daybrite Project
# SPDX-License-Identifier: MPL-2.0
"""Compare a built Day conformance app with SwiftUI or Jetpack Compose on the same host."""

import argparse
import json
import math
import os
from pathlib import Path
import platform
import plistlib
import re
import shutil
import subprocess
import tempfile
import time

HERE = Path(__file__).resolve().parent
APP = HERE.parents[1]
DAY = "dev.daybrite.conformance"
NATIVE = "dev.daybrite.layoutreference"
NAMES = ("body", "gap", "lead", "captionOffset", "wrapped", "span", "decoratedGap", "capped")


def run(*args, **kwargs):
    return subprocess.check_output(args, text=True, timeout=300, **kwargs).strip()


def product(toolkit):
    record = APP / f"build/day/artifacts/{toolkit}-debug.path"
    if not record.exists():
        raise RuntimeError(f"Build apps/conformance for {toolkit} first")
    return Path(record.read_text().strip())


def read_stable(read, previous=None):
    """Allow relayout and activity recreation. Never accept the last setting's file."""
    deadline = time.monotonic() + 40
    last = None
    while time.monotonic() < deadline:
        time.sleep(0.4)
        try:
            values = json.loads(read())
        except (FileNotFoundError, json.JSONDecodeError, subprocess.CalledProcessError):
            continue
        if len(values) != len(NAMES) or not all(map(math.isfinite, values)):
            raise ValueError(values)
        if values != previous and last == values:
            return values
        last = values
    raise TimeoutError(f"Expected fresh layout measurements, previous={previous}, last={last}")


def swift(directory, mobile):
    executable = directory / "Reference"
    sdk_name = "iphonesimulator" if mobile else "macosx"
    args = ["xcrun", "--sdk", sdk_name, "swiftc", "-parse-as-library", HERE / "Reference.swift"]
    if mobile:
        app = directory / "Reference.app"
        app.mkdir()
        executable = app / "Reference"
        args += ["-target", f"{platform.machine()}-apple-ios17.0-simulator"]
        info = dict(CFBundleIdentifier=NATIVE, CFBundleExecutable="Reference",
                    CFBundleName="Reference", CFBundlePackageType="APPL", CFBundleVersion="1",
                    MinimumOSVersion="17.0", UILaunchScreen={}, UIDeviceFamily=[1, 2],
                    UIApplicationSceneManifest={"UIApplicationSupportsMultipleScenes": False})
        (app / "Info.plist").write_bytes(plistlib.dumps(info))
    run(*args, "-o", executable)
    if mobile:
        run("codesign", "--force", "--sign", "-", app)
        return app
    return executable


def macos(directory):
    day = product("macos-appkit") / "Contents/MacOS/Conformance"
    for name, binary in (("reference", swift(directory, False)), ("day", day)):
        env = dict(os.environ, TMPDIR=str(directory) + "/", DAY_LAYOUT_PROBE="1")
        process = subprocess.Popen([binary], env=env)
        try:
            yield name, "default", read_stable((directory / f"{name}-layout.json").read_text)
        finally:
            process.terminate()
            process.wait(timeout=20)


def sweep(name, settings, configure, start, read, stop):
    # Change settings in the foreground, including a return to the starting size.
    previous = None
    try:
        for index, value in enumerate(settings):
            configure(value)
            if index == 0:
                start()
            previous = read_stable(read, previous)
            key = "return" if index == len(settings) - 1 else str(value)
            yield name, key, previous
    finally:
        stop()
    # A fresh mount must make the same decisions for the same environment.
    if name == "day":
        for value in settings[1:-1]:
            configure(value)
            try:
                start()
                yield "cold", str(value), read_stable(read)
            finally:
                stop()


def ios(directory, device):
    if not re.fullmatch(r"[a-fA-F0-9-]{36}", device):
        raise ValueError("Supply the UDID of a disposable booted simulator")
    sim = ("xcrun", "simctl")
    ui = (*sim, "ui", device, "content_size")
    original = run(*ui).lower()
    settings = ["large", "extra-small", "extra-extra-extra-large",
                "accessibility-extra-large", "accessibility-extra-extra-extra-large", "large"]

    def configure(value):
        run(*ui, value)
        if run(*ui).lower() != value:
            raise RuntimeError(value)

    try:
        for name, bundle, app in (("reference", NATIVE, swift(directory, True)),
                                  ("day", DAY, product("ios-uikit"))):
            run(*sim, "install", device, app)
            path = Path(run(*sim, "get_app_container", device, bundle, "data")) / "tmp" / f"{name}-layout.json"

            def start():
                path.unlink(missing_ok=True)
                run(*sim, "launch", "--terminate-running-process", device, bundle,
                    env=dict(os.environ, SIMCTL_CHILD_DAY_LAYOUT_PROBE="1"))

            def stop():
                run(*sim, "terminate", device, bundle)

            yield from sweep(name, settings, configure, start, path.read_text, stop)
    finally:
        run(*ui, original)


def android(directory, device):
    if not re.fullmatch(r"emulator-\d+", device):
        raise ValueError("Supply the serial of a disposable emulator")
    project = directory / "compose"
    shutil.copytree(HERE / "compose", project)
    subprocess.run(["gradle", "-p", project, "assembleDebug"], check=True, timeout=600)
    reference = project / "build/outputs/apk/debug/reference-debug.apk"
    adb = ("adb", "-s", device)

    def shell(*args, **kwargs):
        return run(*adb, "shell", *args, **kwargs)

    def density():
        return re.findall(r"density: (\d+)", shell("wm", "density"))

    original = shell("settings", "get", "system", "font_scale")
    densities = density()
    dpi = int(densities[-1])
    dense = round(1.2 * dpi)
    settings = [(1.0, dpi), (0.85, dpi), (1.3, dpi), (2.0, dpi),
                (2.0, dense), (1.0, dense), (1.0, dpi)]

    def configure(value):
        scale, target = value
        shell("wm", "density", str(target))
        shell("settings", "put", "system", "font_scale", str(scale))
        time.sleep(1)
        if int(density()[-1]) != target or float(shell("settings", "get", "system", "font_scale")) != scale:
            raise RuntimeError(value)

    try:
        for name, package, activity, apk in (
            ("reference", NATIVE, ".Reference", reference),
            ("day", DAY, "dev.daybrite.day.bridge.DayActivity", product("android-material")),
        ):
            run(*adb, "install", "-r", apk)
            path = f"cache/{name}-layout.json"

            def start():
                shell("run-as", package, "rm", "-f", path)
                result = shell("am", "start", "-W", "-n", f"{package}/{activity}",
                               "--es", "day.env.DAY_LAYOUT_PROBE", "1")
                if "Status: ok" not in result:
                    raise RuntimeError(result)

            def read():
                return shell("run-as", package, "cat", path, stderr=subprocess.DEVNULL)

            def stop():
                shell("am", "force-stop", package)

            stop()
            yield from sweep(name, settings, configure, start, read, stop)
    finally:
        if original == "null":
            shell("settings", "delete", "system", "font_scale")
        else:
            shell("settings", "put", "system", "font_scale", original)
        shell("wm", "density", densities[-1] if len(densities) > 1 else "reset")


def verify(data):
    failures = []
    for name, readings in data.items():
        if name != "cold" and "return" in readings:
            normal = next(iter(readings.values()))["body"]
            heights = [v["body"] for v in readings.values()]
            if not min(heights) < normal < max(heights):
                failures.append(f"{name} body did not shrink and grow")
        for setting, values in readings.items():
            # SwiftUI can overlap line boxes by a point at the largest Dynamic Type
            # size. Check that the next line advances, then compare the signed gap.
            if (min(values["body"], values["lead"], values["span"]) <= 0 or
                    values["body"] + values["gap"] <= 0 or values["wrapped"] < values["body"]):
                failures.append(f"{name} {setting} invalid bounds")
            if abs(values["gap"] - values["decoratedGap"]) > 1.0:
                failures.append(f"{name} {setting} decoration changed text spacing")
            default = next(iter(data["day" if name == "cold" else name].values()))
            target = min(values["body"], default["body"])
            if abs(values["capped"] - target) > 0.5:
                failures.append(f"{name} {setting} capped height {values['capped']} vs {target}")
            if setting == "return" or name == "cold":
                expected = next(iter(readings.values())) if setting == "return" else data["day"][setting]
                for key in NAMES:
                    if abs(values[key] - expected[key]) > 0.5:
                        failures.append(f"{name} {setting} {key} {values[key]} vs {expected[key]}")
    for setting, day in data["day"].items():
        native = data["reference"][setting]
        delta = {key: round(day[key] - native[key], 2) for key in NAMES}
        print(f"Day minus reference {setting} {delta}")
        # Allow small rounding differences per line. A missing line should still fail.
        for key in NAMES:
            lines = native["wrapped"] / max(native["body"], 1) if key == "wrapped" else 1
            if abs(day[key] - native[key]) > max(2, lines):
                failures.append(f"{setting} {key} difference {delta[key]}")
    if failures:
        raise SystemExit("\n".join(failures))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("host", choices=["macos", "ios", "android"])
    parser.add_argument("--device", default="")
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    if args.host == "ios":
        NAMES += ("symbol", "switchRow")
    results = {}
    args.output.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory() as tmp:
        samples = macos(Path(tmp)) if args.host == "macos" else (
            ios if args.host == "ios" else android)(Path(tmp), args.device)
        for variant, setting, values in samples:
            print(variant, setting, values, flush=True)
            results.setdefault(variant, {})[setting] = dict(zip(NAMES, values))
            args.output.write_text(json.dumps(results, indent=2) + "\n")
    verify(results)
