#!/usr/bin/env bash
# Copyright © The Daybrite Project
# SPDX-License-Identifier: MPL-2.0
# Scaffold a project the way a new user's first command does, then check it end to end.
#
#     scripts/ci/scaffold-check.sh [path/to/day] [<platform-toolkit>]
#
# `day new app` is the CLI's largest single output and nothing else in CI runs it end to end: it
# writes Day.toml, the sample sources, a website/, and then per locale a resource/locales/<tag>/
# catalog, a store/<tag>/ listing, an Xcode localization and a site.toml locales row. Those
# four surfaces have to agree, and `day lint` is what checks that they do, so a scaffold that
# lints clean is the cheapest proof the whole `day new` → `day localize add` path still works.
#
# With a combo argument the check keeps going: `day build` builds the scaffold the way a user's
# first build does, `day pack` packs it into a release artifact from that built tree, `day
# rebuild --from-dir` packs the same tree again from a scratch copy that carries nothing a build
# left behind and compares the two (§20.3; the scaffold is not in git, which is exactly what
# --from-dir is for), and on a desktop combo the demo dayscript then drives the rebuilt copy and
# must leave its screenshot behind. Without a combo the check stops after the lint, as it always
# did.
#
# The locale list is the one daysite's CI scaffolds with (daysite/.github/workflows/ci.yml), which
# is what the language picker there renders. `en` is the template's own default and is left out:
# passing en-US would stand up a second en-US/ tree beside en/.
set -euo pipefail
cd "$(dirname "$0")/../.."
ROOT="$PWD"

DAY="${1:-$ROOT/target/release/day}"
COMBO="${2:-}"
[ -x "$DAY" ] || DAY="$DAY.exe" # windows-msvc
[ -x "$DAY" ] || {
    echo "no day binary at ${1:-$ROOT/target/release/day}" >&2
    exit 1
}
# Absolutize after the existence check: the scaffold happens in a scratch dir outside the
# checkout, where a relative target/<triple>/release/day silently stops resolving; bash then
# fails with 127 on Linux and "No such file or directory" (exit 1) on macOS's bash 3.2, which is
# exactly how this bug shipped twice-disguised.
DAY="$(cd "$(dirname "$DAY")" && pwd)/$(basename "$DAY")"

# Outside the checkout: a Day.toml inside it would sit in the cargo workspace, and
# scripts/ci/assert-pristine.sh would see the tree as dirty. The directory name holds a space, so
# every step below (cargo, xcodebuild, Gradle, hvigor, the packagers, the rebuild) runs against a
# project path containing one, the way a project kept in a user's "My Projects" folder would.
WORK="$ROOT/../Day Project Root"
rm -rf "$WORK"
mkdir -p "$WORK"
cd "$WORK"

# No --toolkit: `day new --no-input` already defaults to every target pair, which is what this
# check wants: the scaffold materializes every host project (Xcode, gradle, ohos, …) and any of
# them can be the pack target below. Naming them here instead pinned the list at the eight that
# existed when it was written, so the three added since went unexercised and the default itself
# was never the thing under test. --local points the day deps at this checkout: the pack stage
# builds the app, and it has to build the framework under test, not git main.
"$DAY" new app ci-sample --no-input --local "$ROOT" \
    --locales zh-Hans-CN,es-ES,pt-BR,fr-FR,de-DE,ja-JP,ko-KR,it-IT,ru-RU,ar-SA \
    --locales id-ID,tr-TR,vi-VN,th-TH,pl-PL,nl-NL,zh-Hant-TW,uk-UA,cs-CZ,ms-MY
cd ci-sample

# 20 requested + the catalogs the template ships itself (en, and fr since the starter took a
# second language), none of which the list above repeats. Counted rather than trusted: `day new`
# reports each `localize add` as it goes, and a tag that silently no-ops would still print a
# green summary.
shipped=$(find "$ROOT/crates/day-cli/templates/app/resource/locales" -mindepth 1 -maxdepth 1 -type d | wc -l | tr -d ' ')
want=$((20 + shipped))
n=$(find resource/locales -mindepth 1 -maxdepth 1 -type d | wc -l | tr -d ' ')
[ "$n" = "$want" ] || {
    echo "expected $want locale catalogs (20 requested + $shipped shipped), found $n" >&2
    exit 1
}
# A starter key, and translated rather than copied: `day localize add` writes the table in
# starter_l10n.rs for the handful of scaffold strings the CLI knows the meaning of, and everything
# else lands as an English copy under a translate-me header. Naming the key explicitly is what
# ties this check to the current template: the previous one (`home_greeting`) belonged to a
# template two rewrites ago, and a bare `grep -q` under `set -e` fails with no output at all,
# which is how it read as a
# mysterious exit 1 rather than "that key is gone".
grep -q '^nav_welcome = ' resource/locales/ja-JP/app.ftl || {
    echo "resource/locales/ja-JP/app.ftl has no nav_welcome — is it still a scaffold key?" >&2
    echo "  keys the CLI translates: crates/day-cli/src/starter_l10n.rs KEYS" >&2
    exit 1
}

# The scaffold's own Rust must be rustfmt-clean. A user's first `cargo fmt` should be a no-op,
# and for the Day-Rise reference it is stronger than that: its drift check diffs the checkout
# against fresh `day new` output, so a template that formats differently from rustfmt reports as
# drift the moment anyone formats the generated tree.
cargo fmt --all -- --check || {
    echo "the scaffold's Rust is not rustfmt-clean — format the TEMPLATE:" >&2
    echo "  cd day/crates/day-cli/templates/app && rustfmt --edition 2024 src/**/*.rs" >&2
    echo "  (src/main.rs holds {{ident}} in identifier position: substitute, format, restore)" >&2
    exit 1
}

# …and clippy-clean, on the same reasoning: a user's first `cargo clippy` should be quiet, and
# every app scaffolded from this template runs nearly this command in its own CI; the shared
# `dayapp` preflight is `cargo clippy --workspace --all-targets -- -D warnings`. Without
# this gate the template's lints are found by the generated repositories rather than here, which
# is how `tr(*k)` (an explicit deref clippy does for you) reached Day-Rise's preflight.
#
# `--features mock` where that preflight passes none. The scaffold now declares `default =
# ["mock"]`, so this is the same backend the default would have selected and the flag is
# redundant, kept explicit because it is what makes this command work on every host regardless
# of that default. With no backend the `day` facade has no `launch`, which is fine on Linux, where
# the entry macro expands to nothing, and a `cannot find function launch` error on macOS, where it
# does not. The app's own code is backend-independent, so the lints are the same either way.
#
# Exactly one backend, note: `mock` and a real one together trip day's `enable exactly one
# backend feature`, which is why the scratch-app build in ci.yml pairs its `--features` with
# `--no-default-features`.
#
# It compiles the framework, which the pack stage below then reuses from the same target dir, so
# the real added cost is the lint pass rather than a second build.
cargo clippy --workspace --all-targets --features mock -- -D warnings || {
    echo "the scaffold's Rust is not clippy-clean — fix the TEMPLATE:" >&2
    echo "  day/crates/day-cli/templates/app/src/…" >&2
    echo '  (every app `day new` emits runs this exact command in its own preflight)' >&2
    exit 1
}

# store-placeholder is the one finding a fresh scaffold is meant to have: the listing text stays a
# TODO until a human writes it, and the lint exists to stop that text reaching a store. Every other
# code has to be clear, and --strict turns any of them into a failure.
"$DAY" lint --strict --allow store-placeholder

# The host projects come out of `day new` on a diet (docs/icons.md): the Xcode catalogs, the
# Android mipmaps and the harmony media dirs are derived from resource/icons/icon.svg into
# build/day/host/ by `day prepare`, and the checked-in projects point there. A derived file
# reappearing in the template would put the two side by side, which is exactly the drift this
# layout was made to end: Gradle refuses duplicate resources, and Xcode would ship whichever
# catalog it resolved first. `find` rather than `git`: the scaffold is not a repository yet.
STRAY="$(find platform -not -path '*/build/*' \( -name '*.xcassets' -o -name 'mipmap-*' -o -name '*.icon' \) -print)"
[ -z "$STRAY" ] || {
    echo "the scaffold carries derived icon files; they belong under build/day/host:" >&2
    echo "$STRAY" >&2
    exit 1
}
# …and the derivation itself must work from a fresh scaffold: prepare renders every family, and
# --check is the CI drift gate the generated apps run, so both are exercised here first.
"$DAY" prepare
"$DAY" prepare --check
for f in build/day/host/ios/Assets.xcassets/AppIcon.appiconset/Contents.json \
    build/day/host/macos/Assets.xcassets/AppIcon.appiconset/Contents.json \
    build/day/host/android/res/mipmap-anydpi-v26/ic_launcher.xml \
    build/day/host/harmony/media/startIcon.png; do
    [ -f "$f" ] || {
        echo "day prepare left no $f" >&2
        exit 1
    }
done

if [ -n "$COMBO" ]; then
    case "$COMBO" in
        # The combos `day pack` supports (pack/mod.rs); only these can go on to the rebuild.
        macos-appkit | ios-uikit | android-material | linux-gtk | linux-qt | windows-winui | harmony-arkui) ;;
        *)
            echo "day pack does not support $COMBO yet — stopping after the lint"
            cd "$ROOT"
            rm -rf "$WORK"
            exit 0
            ;;
    esac

    # ios-uikit only: keep `[package.metadata.day.ios] swift-packages` exercised end to end. The
    # piece that introduced that key (day-piece-lottie) lives in its own repository now, so this
    # tree needs a fixture of its own: a native piece scaffolded beside the app that declares one
    # small, stable public SwiftPM package and a Swift shim importing it. `day pack` below then
    # generates the DayPieces package, xcodebuild resolves swift-collections, and the shim links:
    # the whole path a real third-party package takes, in the job that already builds for iOS.
    # The piece is never drawn; being in the app's dependency closure with the uikit feature is
    # what puts its metadata in front of the aggregator.
    if [ "$COMBO" = ios-uikit ]; then
        mkdir -p pieces
        # --no-demo: the fixture only has to sit in the app's dependency closure; nothing runs it.
        ( cd pieces && "$DAY" new piece ci-swiftpm --toolkits uikit --local "$ROOT" --no-input --no-demo )
        cat >> pieces/ci-swiftpm/Cargo.toml <<'TOML'

# The scaffold-check fixture: one real SwiftPM package, resolved and linked by `day pack`.
[package.metadata.day.ios]
swift = ["platform/ios/swift"]
swift-packages = [
    { url = "https://github.com/apple/swift-collections", from = "1.1.0", products = ["Collections"] },
]
TOML
        # The template already carries an (empty) [package.metadata.day.ios]; the append above must
        # be the only one, or cargo refuses the duplicate table.
        python3 - <<'PY'
import re, pathlib
p = pathlib.Path("pieces/ci-swiftpm/Cargo.toml"); s = p.read_text()
first = s.find("[package.metadata.day.ios]")
last = s.rfind("[package.metadata.day.ios]")
if first != last:
    # Drop the template's block: from its header up to the next table header or the append.
    end = s.find("\n[", first + 1)
    s = s[:first] + s[end + 1:]
p.write_text(s)
PY
        mkdir -p pieces/ci-swiftpm/platform/ios/swift
        cat > pieces/ci-swiftpm/platform/ios/swift/CiSwiftpm.swift <<'SWIFT'
import Collections

/// Reached by nothing; its existence is the test. `import Collections` fails to compile unless
/// `day pack` resolved the swift-collections package this piece declares in Cargo.toml.
@_cdecl("day_ci_swiftpm_probe")
public func day_ci_swiftpm_probe() -> Int {
    var deque = Deque<Int>()
    deque.append(1)
    return deque.count
}
SWIFT
        printf '\n[dependencies.ci-swiftpm]\npath = "pieces/ci-swiftpm"\n' >> Cargo.toml
    fi

    # Build before packing, the order a user's tree meets: by the time anyone packs, `day build`
    # has staged everything it stages under build/. The pack below then runs in a tree carrying
    # all of it, while the rebuild after it packs a copy carrying none of it (`copy_project`
    # leaves build/ behind), so anything `day pack` takes from a build's leftovers instead of
    # staging for itself shows up as the two artifacts disagreeing. It did: the iOS DayPieces
    # catalog was generated from a vector cache only a build wrote, so a pack after `day prepare`
    # (whose HarmonyOS staging happened to fill the cache) carried the glyphs and the rebuild's
    # pack carried none (2026-09). Without this step that class of bug is only caught by luck.
    "$DAY" build -t "$COMBO"
    if [ "$COMBO" = android-material ]; then
        python3 "$ROOT/scripts/ci/check-android-manifest-overlay.py" "$PWD"
    fi

    "$DAY" pack -t "$COMBO" --profile release --no-version-in-name

    if [ "$COMBO" = android-material ]; then
        # AGP only warns when its strip tool is missing. A rebuild can coincidentally match even
        # then, so explicitly check both published formats using the CI runner's selected NDK.
        for PACKAGE in build/day/dist/*.apk build/day/dist/*.aab; do
            python3 "$ROOT/scripts/ci/check-android-symbols.py" "$PACKAGE" "$ANDROID_NDK_HOME"
        done
    fi

    # The installable containers, not the SBOM/buildinfo sidecars beside them (which are named
    # `<artifact>.sbom-cdx.json` / `.buildinfo.json` / `.buildinfo.deb822`, so matching the
    # container's extension is what separates them). One per target, except Linux: a .flatpak and
    # a .appimage are separate downloads that fail in different places, so both get rebuilt.
    # android's .aab and windows' -setup.exe are absent because they come from the same
    # payload as the .apk / .msix beside them, and `day rebuild` extracts those.
    case "$COMBO" in
        macos-appkit) EXTS="dmg" ;;
        ios-uikit) EXTS="ipa" ;;
        android-*) EXTS="apk" ;;
        linux-*) EXTS="flatpak appimage" ;;
        windows-*) EXTS="msix" ;;
        harmony-*) EXTS="hap" ;;
        *)
            echo "no container extension known for $COMBO" >&2
            exit 1
            ;;
    esac

    # `day rebuild` scratches in ${TMPDIR:-/tmp}/day-rebuild-<artifact stem>; clear leftovers so
    # the find below cannot pick up a copy some earlier run kept. Once, before the loop: the
    # stems differ per artifact, so the runs do not collide with each other.
    TMP="${TMPDIR:-/tmp}"
    rm -rf "$TMP"/day-rebuild-*
    for EXT in $EXTS; do
        ART="$(find build/day/dist -maxdepth 1 -type f -name "*.$EXT" | head -1)"
        [ -n "$ART" ] || {
            echo "day pack left no .$EXT in build/day/dist" >&2
            ls -la build/day/dist >&2 || true
            exit 1
        }
        if [ "$COMBO" = ios-uikit ]; then
            # Two equivalent GOT slots can happen to get the same assignment in both
            # builds. Check the final device binary as well as comparing the rebuild.
            unzip -p "$ART" Payload/CiSample.app/CiSample > "$WORK/CiSample.macho"
            if [ "$(uname -s)" = Linux ]; then
                # x86Sim's toolchain has no dyld_info; LLVM prints the same table.
                objdump="${X86SIM_DEV_HOME:-$HOME/.local/share/x86sim-dev}/swift/usr/bin/llvm-objdump"
                slots=$("$objdump" --macho --dyld-info "$WORK/CiSample.macho" |
                    awk '$2 == "__got" && $NF == "_objc_msgSend" { n++ } END { print n+0 }')
            else
                slots=$(xcrun dyld_info -fixups "$WORK/CiSample.macho" |
                    awk '$2 == "__got" && $NF == "libobjc/_objc_msgSend" { n++ } END { print n+0 }')
            fi
            [ "$slots" = 1 ] || {
                echo "expected one _objc_msgSend GOT slot in the iOS scaffold, found $slots" >&2
                exit 1
            }
        fi
        echo "== rebuilding $(basename "$ART")"
        "$DAY" rebuild --from-dir "$PWD" --keep --strict "$ART"
    done

    case "$COMBO" in
        macos-appkit | macos-gtk | macos-qt | linux-gtk | linux-qt | windows-winui)
            # Desktop: run the demo dayscript against the rebuilt copy (--keep left it in the
            # scratch), so the thing that gets driven is the tree the rebuild packed.
            # find is scoped to the scratch dirs (never the whole temp dir: macOS's is full of
            # unreadable app dirs, and under pipefail find's exit 1 would kill the script even
            # after a successful match); `|| true` keeps a no-match answered by the check below.
            TOML="$(find "$TMP"/day-rebuild-* -maxdepth 3 -path '*/src/*/Day.toml' 2>/dev/null | head -1 || true)"
            [ -n "$TOML" ] || {
                echo "no kept rebuild under $TMP/day-rebuild-*/src — did rebuild --keep run?" >&2
                exit 1
            }
            REBUILT="$(dirname "$TOML")"
            (cd "$REBUILT" && "$DAY" launch -t "$COMBO" --script dayscript/demo.yaml)
            SHOT="$(find "$REBUILT/build/day/screenshots/$COMBO" -name welcome.png 2>/dev/null | head -1 || true)"
            [ -n "$SHOT" ] || {
                echo "the demo dayscript left no build/day/screenshots/$COMBO/*/welcome.png under $REBUILT" >&2
                exit 1
            }
            echo "demo screenshot: $SHOT"
            # Scripted launches can leave the app running; drop the session before cleanup.
            (cd "$REBUILT" && "$DAY" stop --all) || true
            ;;
        *)
            echo "skipping the demo walkthrough: $COMBO needs a device, emulator, or browser driver this check does not manage"
            ;;
    esac
    rm -rf "$TMP"/day-rebuild-*
fi

cd "$ROOT"
rm -rf "$WORK"
