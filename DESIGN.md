<!--
Copyright © The Daybrite Project
SPDX-License-Identifier: CC-BY-SA-4.0
-->

# Day — Design Document

**An industry-strength Rust framework for cross-platform application development with native toolkits.**

> [!IMPORTANT]
> Status: **implemented and shipping.** This document began as the pre-implementation design
> (adversarially reviewed 2026-07-01); the framework has since been built. Seven native targets
> plus the headless mock toolkit run today; the showcase app passes its 200+-step scripted
> walkthrough on macOS (AppKit, GTK, Qt), iOS, and Android; the `day` CLI builds, launches,
> scripts, and packs for every target; CI exercises all of it. The document is now the
> **architecture overview and rationale**:
>
> - **Part I ([§0](#0-vision-lineage-and-non-goals)–[§20](#20-continuous-integration))** describes the system as built. Where the shipped design differs from
>   the original text, a status alert at the top of the section says exactly how.
> - **[Part II](#part-ii--historical-record) ([§21](#21-mvp-definition-and-milestone-plan)–[§24](#24-adversarial-review-findings-and-resolutions))** is the preserved historical record — the milestone plan, decision
>   points, and adversarial-review findings. It is complete; nothing in it is open. It stays
>   because it documents *why* the architecture is shaped this way.
>
> Subsystem detail lives in `docs/*.md` (normative — see the index below); this document is the
> map and the rationale. Section numbers are stable: hundreds of source comments cite them
> (`§4.4`, `§8.3`, …). Never renumber a section; add subsections or addenda instead.

## Reading this document

Sections carry a status alert whose type says how far to trust the text below it:

- A **Note** alert — the section matches the code (or is an outcome/context note). This
  includes "shipped as written" stamps and sections whose body was rewritten to the current
  design.
- An **Important** alert — the goal survived but the mechanism changed, or only part shipped;
  the alert says exactly how, and where the real design is documented.
- A **Warning** alert — the design below was never built or was superseded. It is kept as a
  recorded design; don't build against it.
- Unannotated sections describe concepts and rationale that are accurate as written.

Part I still names milestones (M0–M9) in places; those refer to [§21.2](#212-milestones-each-lands-green-ci--tests-forward-dependencies-eliminated)'s historical plan — all
of it is complete. Read "an M5 acceptance item" as "verified when that milestone landed".

### macOS sandbox policy and persistent file access

AppKit builds and packaging derive a single profile-specific entitlement plan from
`[sandbox.macos-appkit]` in `Day.toml`, merged with custom signing entitlements. Conflicts fail
explicitly; build and packaging verify the signed product. Debug can authorize Day’s loopback
automation listener without adding that grant to Release. Sandboxed Release builds disable
Xcode’s base entitlement injection and reject debugger grants in the signed product.
Qt/GTK development executables are
not covered by this AppKit bundle policy. See [macOS sandboxing](docs/sandbox.md).

Native panels grant user-selected file access. `FileUrl::bookmark` persists macOS app-scoped
bookmark bytes; `FileUrl::resolve_bookmark` returns a `FileAccess` guard whose lifetime balances
security-scoped access. Stale bookmarks are refreshed explicitly while access is held; cloned
paths do not retain it. Other platforms return `Unsupported`. App-private storage remains in
the OS container, and old unsandboxed data requires explicit migration/import. Entitlement
policy and malformed-bookmark regression tests live in `day-cli::sandbox` and
`day-pieces::file_access`; Showcase demonstrates reopening a persisted bookmark.

### Foldable support proposal

The [foldable support plan](docs/foldable-support-plan.md) proposes window and local layout
geometry, division and occlusion regions, adaptive pane placement, durable window restoration,
and optional hinge/display sessions for iPhone Duo, Android, and future HarmonyOS support.
It includes the current implementation audit, native API mappings, migration work, and
acceptance criteria. These additions are proposed, not implemented; the shipped contracts
remain in the subsystem references below.

### Subsystem index

The normative reference for each shipped subsystem is its `docs/` file; the section here gives
the architecture-level view and the rationale.

| subsystem | normative doc | overview here |
|---|---|---|
| navigation — `routes!`, `nav`, `nav_stack`, deep links, predictive back, `on_back` guards and the app-level `on_system_back` handler | [docs/navigation.md](docs/navigation.md) | [§10.5](#105-navigation-and-presentation) |
| native recycling lists — platform row metrics, and `list_item`, the platform's own row content (`Cap::ListItem`); keyed updates that splice (`diff_rows`, `list_sync`), `follow_end`, `on_end_reached`, `visible_rows`, the header, footer and empty-state rows, aligned row scrolls | [docs/list.md](docs/list.md) | [§10](#10-native-list-integration), [§5.3](#53-built-in-pieces-mvp-set) |
| scrolling — the scroll piece and its preferences (indicators, bounce, paging and snapping, keyboard dismissal, content padding, zoom), the tracked offset and phase, programmatic `ScrollTarget`, dayscript `scroll_to` | [docs/scroll.md](docs/scroll.md) | [§7.6](#76-scroll) |
| column lanes and weighted grow — `lanes`, which deals children into as many columns as fit during layout, and `Dimension::weight` | [docs/size-classes.md](docs/size-classes.md#lanes) | [§5.3](#53-built-in-pieces-mvp-set), [§7.3](#73-alignment-frames-and-modifiers) |
| baseline alignment — form rows and `VAlign::FirstBaseline` sitting text on one line | [docs/baseline.md](docs/baseline.md) | [§7.10](#710-baseline-alignment) |
| Toolkit duty conformance — which backend implements which duty (generated, CI-gated) | [docs/duty-matrix.md](docs/duty-matrix.md) | [§8.1](#81-the-toolkit-trait) |
| Piece-vocabulary coverage — which kinds each backend renders, which piece ships which arm, every `Cap` answer (generated, CI-gated) | [docs/coverage-matrix.md](docs/coverage-matrix.md) | [§8.2](#82-the-open-renderer-registry) |
| Dayscript recorder coverage — the step the recorder writes for every `Event` (generated, CI-gated) | [docs/recorder-matrix.md](docs/recorder-matrix.md) | [§14.6](#146-recording) |
| menus — app menu, context menus, menu buttons (`menu_button`), roles, shortcuts | [docs/menus.md](docs/menus.md) | [§8.1](#81-the-toolkit-trait) |
| deep links — scheme registration, cold/warm delivery, per-platform intake, desktop single-instance forwarding, `[[shortcuts]]` and run-time launcher shortcuts (iOS, Android, HarmonyOS, web, macOS Dock menu, Windows jump list, Linux `.desktop` actions) | [docs/deep-links.md](docs/deep-links.md) | [§10.5](#105-navigation-and-presentation) |
| toolbars — `Decorate::toolbar`, placement and column, the item vocabulary, app-defined symbols, per-backend realization | [docs/toolbars.md](docs/toolbars.md) | [§8.1](#81-the-toolkit-trait) |
| search — `.searchable(Search)` on a navigation surface or a `nav_stack` page, placement as a preference, scopes, completions and submission | [docs/search.md](docs/search.md) | [§8.1](#81-the-toolkit-trait) |
| cursor — `.cursor()`, the CSS vocabulary as `Cursor`, per-toolkit realization and `Cap::Cursor`, the `day::cursor::<toolkit>` extras | [docs/cursor.md](docs/cursor.md) | [§5.3](#53-built-in-pieces-mvp-set), [§8.1](#81-the-toolkit-trait) |
| size classes — window width/height buckets, per-window signal, re-presenting a nav host on a breakpoint; resizable windows on ios-uikit and android-material and what each platform requires; the `RowFit` row fit policies and the debug overflow diagnostic | [docs/size-classes.md](docs/size-classes.md) | [§5.3](#53-built-in-pieces-mvp-set), [§10.5](#105-navigation-and-presentation) |
| app icons — `day prepare`, the layered master, the generated `build/day/host` tree the host projects reference, `--check` gate | [docs/icons.md](docs/icons.md) | [§16.5](#165-subcommands) |
| build flavors — `Day-<name>.toml`, `--flavor`, the merged manifest, the `[cargo]`/`[env]`/resource/store overlays, the per-flavor build subtree and artifact names | [docs/flavors.md](docs/flavors.md) | [§16.6](#166-build-flavors) |
| vector images — `resource/vectors/`, the `vector` piece, per-backend staging + tint | [docs/vectors.md](docs/vectors.md) | [§18.3](#183-images-and-data) |
| raster images from bytes — `day::decode_image`, the `Bitmap` handle, `ImageSource`, `Draw::image`, per-backend decode/encode/metadata | [docs/images.md](docs/images.md) | [§8.1](#81-the-toolkit-trait), [§11](#11-canvas) |
| canvas export — `Drawing::record`, `to_bitmap`/`to_png`/`to_pdf`, `PdfDocument`, `canvas_exports()`, `Cap::CanvasBitmap`/`Cap::CanvasPdf`, per-toolkit painters and PDF writers | [docs/canvas.md](docs/canvas.md) "Exporting" | [§8.1](#81-the-toolkit-trait), [§11](#11-canvas) |
| window image — `day::window_image()`, content vs `.chrome()`, per-backend capture, dayscript precedence | [docs/window-image.md](docs/window-image.md) | [§8.1](#81-the-toolkit-trait), [§14](#14-scripting-dayscript) |
| contextual feedback — reactive tooltips, anchored Day content, and transient window messages | [Tooltips, popovers, and toasts](docs/dialogs.md#tooltips) | [§8.1](#81-the-toolkit-trait) |
| dialogs & presentation — alert/confirm/prompt/sheets, file pickers | [docs/dialogs.md](docs/dialogs.md), [docs/files.md](docs/files.md) | [§8.1](#81-the-toolkit-trait) |
| fullscreen cover — `cover`, `defers_system_gestures`, `interactive_dismiss_disabled`, `status_bar_hidden` (`Cap::StatusBarHidden`) | [docs/cover.md](docs/cover.md) | [§10.5](#105-navigation-and-presentation) |
| inspector — `inspector(visible, content, panel)`, native trailing pane vs composed pane + compact sheet, `Cap::Inspector`; `.edge(PaneEdge::Leading)` for a leading utility pane | [docs/inspector.md](docs/inspector.md) | [§5.3](#53-built-in-pieces-mvp-set), [§8.1](#81-the-toolkit-trait) |
| split — `split(first, second)`, two panes and a dragged divider, `.axis(..)` side by side or stacked, `.fraction(share)` two-way; the toolkit's splitter where `Cap::Split` is Native, Day's layout and a drawn divider elsewhere | [docs/split.md](docs/split.md) | [§5.3](#53-built-in-pieces-mvp-set), [§8.1](#81-the-toolkit-trait) |
| tree — `tree(source, row)` hierarchical rows: native tree views where `Cap::Tree` is Native, the composed list-backed tree elsewhere; token identity, app-owned expansion, drag-to-reparent | [docs/tree.md](docs/tree.md) | [§5.3](#53-built-in-pieces-mvp-set), [§8.1](#81-the-toolkit-trait) |
| collapsible sidebar sections — stable `section_id`, one `Sections` value (`collapsible(binding)` / `restored(key)` with `on_change`); native AppKit/UIKit/GTK/Qt/WinUI trees and Android two-level groups, composed DOM/ArkUI disclosure. Native cell heights are fed back into layout; destination rows fill that height and center their content within the selection. Selection survives hiding its section | [section contract](docs/navigation.md#collapsible-sidebar-sections), [native adapters](docs/tree.md#collapsible-sections) | [§10.5](#105-navigation-and-presentation) |
| forms — `form`/`section`/`labeled` | [docs/forms.md](docs/forms.md) | [§5.3](#53-built-in-pieces-mvp-set) |
| grids and collections — eager `grid` and virtual `collection` with shared `Columns` | [docs/grid.md](docs/grid.md) | [§5.3](#53-built-in-pieces-mvp-set), [§7.2](#72-the-protocol-parent-proposes-child-chooses) |
| keyboard focus — `.focused()`, `on_submit`, dayscript focus steps | [docs/focus.md](docs/focus.md) | [§4.4](#44-events-and-controlled-inputs), [§8.3](#83-events) |
| app state — `Ambient` (per-window `scoped`, app-wide `app`, `ambient`/`focused`), the ambient environment | [docs/state.md](docs/state.md) | [§4.3](#43-scopes-and-disposal) |
| canvas, shapes, gradients, gestures | [docs/shapes.md](docs/shapes.md) | [§11](#11-canvas) |
| gestures and pointer input — tap, double tap, long press, press, drag with velocity and an axis, raw touches, hit slop, pass-through, `day::primary_pointer()`, `InteractionState`; the shared recognizers in `day-core/src/gesture.rs` that derive what a toolkit has no recognizer for | [docs/gestures.md](docs/gestures.md) | [§5.3](#53-built-in-pieces-mvp-set), [§8.1](#81-the-toolkit-trait), [§8.3](#83-events) |
| keys — typed `Key`, `Modifiers`, `KeyPhase` (down, repeat, up), `.on_key` / `.on_key_up`, `Cap::KeyPhases` | [docs/menus.md](docs/menus.md) "Keys" | [§5.3](#53-built-in-pieces-mvp-set), [§8.3](#83-events) |
| disabling a group — `.enabled(reactive)` on any piece: day-core patches the controls and drops the subtree's input, the toolkit disables the rest | [docs/forms.md](docs/forms.md) "Disabling a group" | [§5.3](#53-built-in-pieces-mvp-set), [§8.1](#81-the-toolkit-trait) |
| canvas conic gradients, shadows, blend modes and layers — `ConicGradient`, `Draw::shadowed`, `Draw::blended`, `Draw::layer`, `OpCode::SetShadow`/`SetBlend`/`Layer` | [docs/canvas.md](docs/canvas.md) "Conic gradients", "Shadows", "Blend modes", "Layers" | [§11](#11-canvas) |
| styled native surfaces — `.surface(Surface)`: any `Paint` fill, per-corner rounding, `Radius` tokens and frame-relative corners, a border over the content, a shadow, all reactive, carried by `ContainerProps` and `ContainerPatch::{Fill, Surface}` | [docs/surfaces.md](docs/surfaces.md) | [§5.3](#53-built-in-pieces-mvp-set) |
| colors — `Ink` (a fixed `Color`, a light/dark pair, a `SystemColor` role) accepted by every color parameter and followed natively across appearance switches; the sixteen roles; `Paint` as the one fill vocabulary; `day::resolve`, `day::palette` and `Palette::current` | [docs/color.md](docs/color.md) | [§6.3](#63-semantic-theme-tokens), [§8.1](#81-the-toolkit-trait) |
| frame-driven motion — `day::motion`: `Animated` values, `Animation::{timing, tween, spring, decay, drive, delay, sequence, parallel, stagger}` with `.repeat`/`.looped`, the awaitable `Playing` handle, `Interpolation`; easing curves, a velocity-carrying spring, decay | [docs/tween.md](docs/tween.md) | [§8.4](#84-animation-and-display-frames) |
| the `AnimSpec` contract — delay, cycle, repeat, autoreverse, physical springs, `AnimSpec::sample`/`keyframes`, `Toolkit::read_displayed`, the `assert_displayed` step | [docs/tween.md](docs/tween.md) "The animation contract" | [§8.4](#84-animation-and-display-frames), [§14](#14-scripting-dayscript) |
| text & typography — semantic fonts, the tracked text scale and `max_text_scale`, line limits and truncation, letter spacing and line height, decorations, font features, selection reports | [docs/text.md](docs/text.md), [docs/text-runs.md](docs/text-runs.md) | [§6.4](#64-typography) |
| Markdown view — `markdown(text)`, a self-sizing read-only document composed from labels; `MarkdownDocument` block parsing that resumes at the last block boundary | [docs/markdown-view.md](docs/markdown-view.md) | [§5.3](#53-built-in-pieces-mvp-set) |
| localization — Fluent, `res::str` typed keys, locales | [docs/localization.md](docs/localization.md) | [§12](#12-localization-fluent), [§18.5](#185-typed-resource-constants-docsresourcesmd) |
| resources — images, data assets, custom fonts, typed constants | [docs/resources.md](docs/resources.md) | [§18](#18-resources-icons-and-theming) |
| accessibility & the a11y audit | [docs/accessibility.md](docs/accessibility.md) | [§13](#13-accessibility) |
| app directories — `day::storage`: each app's data, cache and configuration folders, per platform | [docs/fs.md](docs/fs.md) | [§8.6](#86-app-directories) |
| app lifecycle | [docs/lifecycle.md](docs/lifecycle.md) | [§8.1](#81-the-toolkit-trait), [§9](#9-the-eight-toolkits-and-the-extra-combinations) |
| async — `day::task`/`TaskHandle`, `AsyncData`/`LoadState`, the runtime-quarantine policy | [docs/async.md](docs/async.md) | [§4.5](#45-async) |
| observable model — per-property `Store`/`Keyed`/`Elem`/`Field`, `#[derive(Observable)]`, the change log | [docs/model.md](docs/model.md) | [Addendum](#addendum-2026-08-22--day-model-per-property-observation) |
| persistence — `ModelContainer`, `#[derive(Model)]`, SQLite drivers/engines, migrations, codecs; a crate beside the facade, with its derive and its web scripts | [docs/persistence.md](docs/persistence.md) | [Addendum](#addendum-2026-08-22--day-persistence-sqlite-storage-for-the-model) |
| tweaks — per-toolkit configuration of built-ins | [docs/tweaks.md](docs/tweaks.md) | [Addendum](#addendum-2026-07-09--tweaks-per-toolkit-configuration-of-built-in-pieces) |
| extension packages — pieces, parts, `[package.metadata.day.*]` | [docs/extending.md](docs/extending.md) | [§15](#15-extensibility-pieces-parts-and-tweaks) |
| daybridge — foreign-language implementations of a Rust API (Swift/Kotlin/Java/ArkTS/JS/C/C++) | [docs/bridge.md](docs/bridge.md) | [§15.6](#156-daybridge-foreign-language-implementations-of-a-rust-api) |
| Android JNI bindings — `java_class!`, the startup check, generated R8 keep rules | [docs/android-jni.md](docs/android-jni.md) | [§15.7](#157-typed-jni-bindings) |
| keychain — `Secret`, `Protection::{WhenUnlocked, AfterFirstUnlock, UserPresence}`, `set`/`get`/`get_async`/`entries`, the platform store per target and the `backend()` report | [docs/keychain.md](docs/keychain.md) | [§15](#15-extensibility-pieces-parts-and-tweaks) |
| biometrics — `Prompt`, `availability()`/`biometry()`, `authenticate`/`authenticate_future`, the one-prompt guard, the HarmonyOS token the keychain consumes | [docs/biometrics.md](docs/biometrics.md) | [§15](#15-extensibility-pieces-parts-and-tweaks) |
| scripting & agents — dayscript, recording (`day::record`, `--record`), `day drive`, MCP | [docs/agent.md](docs/agent.md), website dayscript reference | [§14](#14-scripting-dayscript) |
| platform services ("parts": device identity and battery (`day-part-device::{info,battery}`), connectivity, sensors, clipboard, prefs, haptics, sound, wakelock, deviceinfo, http, downloads, permissions, location, fs) | [docs/battery.md](docs/battery.md), [docs/network.md](docs/network.md), [docs/sensors.md](docs/sensors.md), [docs/clipboard.md](docs/clipboard.md), [docs/prefs.md](docs/prefs.md), [docs/haptics.md](docs/haptics.md), [docs/sound.md](docs/sound.md), [docs/wakelock.md](docs/wakelock.md), [docs/deviceinfo.md](docs/deviceinfo.md), [docs/http.md](docs/http.md), [docs/downloads.md](docs/downloads.md), [docs/permissions.md](docs/permissions.md), [docs/location.md](docs/location.md), [docs/fs.md](docs/fs.md) | [§15](#15-extensibility-pieces-parts-and-tweaks) |
| core controls (searchfield, combobox, color picker, …) and optional pieces (media, lottie, webview) | [docs/media.md](docs/media.md), [day-piece-lottie](https://github.com/daybrite/day-piece-lottie), [day-piece-webview](https://github.com/daybrite/day-piece-webview), [Web view scripting](docs/webview.md#javascript-interaction), [docs/searchfield.md](docs/searchfield.md), [docs/combobox.md](docs/combobox.md), [docs/colorpicker.md](docs/colorpicker.md) | [§15](#15-extensibility-pieces-parts-and-tweaks) |
| color — the `Color`/`Paint` currency, what a native picker can hand back, and a proposal to widen it | [docs/color.md](docs/color.md) | [§6.3](#63-semantic-theme-tokens), [§11](#11-canvas) |
| SwiftUI embedding — local SwiftPM packages, generated `crate::swiftui::*` bindings + hosting glue, the macOS Swift build leg | [docs/swiftui.md](docs/swiftui.md) | [§15.2](#152-package-layout-and-aggregation) |
| app extensions — `[[extensions]]` kind presets, generated targets, staged Info.plist/entitlements, per-extension signing, `day project add-extension` | [docs/app-extensions.md](docs/app-extensions.md) | [§17.4](#174-the-build-callback-flutters-pattern-exactly--including-the-details-flutter-learned-the-slow-way) |
| reusable application commands — shared metadata, scope ownership, guarded invocation | [docs/commands.md](docs/commands.md) | [§5.1](#51-authoring-surface-functions-and-builders-no-macros) |
| built-in controls — button styles and icons, picker, toggle styles, text field, text area | [docs/buttons.md](docs/buttons.md), [docs/picker.md](docs/picker.md), [docs/toggle.md](docs/toggle.md), [docs/textfield.md](docs/textfield.md), [docs/textarea.md](docs/textarea.md) | [§5.3](#53-built-in-pieces-mvp-set) |
| styled text editing — `StyledText`, its Markdown/HTML/RTF codecs, and the editor piece over them | [docs/texteditor.md](docs/texteditor.md) | [B.5](#b5-richtext-tier-2--deep-native-control) |
| HarmonyOS / OpenHarmony | [docs/harmonyos.md](docs/harmonyos.md) | [§9](#9-the-eight-toolkits-and-the-extra-combinations) |
| web — the `web-dom` backend (wasm32 + DOM) | [docs/web.md](docs/web.md) | [§9](#9-the-eight-toolkits-and-the-extra-combinations) |
| day-lite — JS/TS miniapps, superapp embedding, a headless miniapp test runner (in its own repository since 2026-09); the dyn piece registry it drives stays in day-pieces | [daybrite/day-lite](https://github.com/daybrite/day-lite) (its `docs/lite.md`) | [§15](#15-extensibility-pieces-parts-and-tweaks) |
| logging — the `log` facade every day crate emits through, the auto-installed default logger, per-platform sinks (stderr / logcat / the browser console), `DAY_LOG` | [docs/logging.md](docs/logging.md) | [§8.5](#85-panics-and-crashes) |
| day-piece-crash-reporter — consent-first crash reporting (panic hook + signal handlers, next-launch report, pluggable upload) | [docs/break.md](docs/break.md) | [§8.5](#85-panics-and-crashes) |
| document tabs — stable keys, resident pages, native window groups, and live chrome switching | [docs/navigation.md](docs/navigation.md#document-tabs), [docs/windows.md](docs/windows.md#document-window-tabs) | [§5.3](#53-built-in-pieces-mvp-set), [§8.1](#81-the-toolkit-trait) |
| secondary windows — `open_window`, the Preferences window + auto menu item, `WindowKind`, the cover fallback, the debug title tag; window properties (`state()`, content protection, frame, level, monitors, remembered frames, macOS tab groups) | [docs/windows.md](docs/windows.md) | [§8.1](#81-the-toolkit-trait) |
| settings and About — `day-piece-settings`: presentation over `day-part-preferences::Pref<T>`, groups/sections/rows, the Settings and About windows + menu items, the mobile navigation presentation, provider groups from other crates (the self-updater, the App Fair group), featured groups, live sections, group and row pictures | [docs/settings.md](docs/settings.md) | [§8.1](#81-the-toolkit-trait), [§15](#15-extensibility-pieces-parts-and-tweaks), [§17.1](#171-project-layout-day-new-output) |
| window chrome — `WindowChrome` (frameless, overlay title bar), transparent and material backgrounds, placement, `.window_drag_region()` | [docs/window-chrome.md](docs/window-chrome.md) | [§5.3](#53-built-in-pieces-mvp-set), [§8.1](#81-the-toolkit-trait) |
| status items — menu-bar / tray items, Dock and taskbar progress, menu-bar apps, `KeepRunning`, `day::quit` | [docs/status-item.md](docs/status-item.md) | [§8.1](#81-the-toolkit-trait) |
| toolchain & environment discovery | [docs/environment.md](docs/environment.md) | [§16](#16-the-day-cli) |
| API design conventions | [docs/api-style.md](docs/api-style.md) | [§5.1](#51-authoring-surface-functions-and-builders-no-macros) |

**Maintenance rule (binding):** any change that alters what this document describes — day-spec
duties or events, the built-in piece vocabulary, CLI commands, dayscript steps, the extension
mechanisms, the crate set, or the repository layout — must update the affected section (or its
pointer table) in the same change, so this document always reflects the current reality. When a
section would restate something a `docs/*.md` file owns, point to it instead of duplicating it.

---

## Table of contents

**Part I — the architecture as built**

- [§0 Vision, lineage, and non-goals](#0-vision-lineage-and-non-goals)
- [§1 Glossary and naming](#1-glossary-and-naming)
- [§2 The four pillars](#2-the-four-pillars)
- [§3 Architecture overview and crate graph](#3-architecture-overview-and-crate-graph)
- [§4 Reactive core (`day-reactive`)](#4-reactive-core-day-reactive)
- [§5 The Piece model (`day-core`)](#5-the-piece-model-day-core)
- [§6 Styling and per-target variation](#6-styling-and-per-target-variation)
- [§7 Layout](#7-layout)
- [§8 The Toolkit specification (`day-spec`)](#8-the-toolkit-specification-day-spec)
- [§9 The eight toolkits (and the extra combinations)](#9-the-eight-toolkits-and-the-extra-combinations)
- [§10 Native list integration](#10-native-list-integration)
- [§11 Canvas](#11-canvas)
- [§12 Localization (Fluent)](#12-localization-fluent)
- [§13 Accessibility](#13-accessibility)
- [§14 Scripting (dayscript)](#14-scripting-dayscript)
- [§15 Extensibility: pieces, parts, and tweaks](#15-extensibility-pieces-parts-and-tweaks)
- [§16 The `day` CLI](#16-the-day-cli)
- [§17 The Conventional Day Project and `Day.toml`](#17-the-conventional-day-project-and-daytoml)
- [§18 Resources, icons, and theming](#18-resources-icons-and-theming)
- [§19 Repository layout, examples, and docs site](#19-repository-layout-examples-and-docs-site)
- [§20 Continuous integration](#20-continuous-integration)

**[Part II — historical record (complete; kept for rationale)](#part-ii--historical-record)**

- [§21 MVP definition and milestone plan](#21-mvp-definition-and-milestone-plan)
- [§22 Decision points for review](#22-decision-points-for-review)
- [§23 Risks](#23-risks)
- [§24 Adversarial review findings and resolutions](#24-adversarial-review-findings-and-resolutions)
- [Addendum (2026-07-09): Tweaks](#addendum-2026-07-09--tweaks-per-toolkit-configuration-of-built-in-pieces)
- [Addendum (2026-08-22): day-model — per-property observation](#addendum-2026-08-22--day-model-per-property-observation)
- [Addendum (2026-08-22): day-persistence — SQLite storage for the model](#addendum-2026-08-22--day-persistence-sqlite-storage-for-the-model)

**Appendices**

- [Appendix A: The showcase app (pointer to the live app)](#appendix-a--the-showcase-app-end-to-end)
- [Appendix B: Extension examples — design-era sketches with shipped outcomes](#appendix-b--extension-examples)
- [Appendix C: dayscript reference (v1)](#appendix-c--dayscript-reference-v1)
- [Appendix D: `day` CLI transcripts (illustrative)](#appendix-d--day-cli-transcripts)
- [Appendix E: Implementation notes for the builder (historical)](#appendix-e--implementation-notes-for-the-builder-historical)

---

## §0 Vision, lineage, and non-goals

### §0.1 What Day is

**Day** is a Rust framework for building applications that look, feel, and behave like native
applications on every platform — because they *are* native applications. UI is authored once, in
idiomatic Rust, as a declarative tree of **Pieces** (what SwiftUI calls a View and Flutter calls a
Widget). Each Piece is realized by **real native components** — `UILabel`, a Material `MaterialButton`,
`NSTextField`, `GtkEntry`, `QSlider`, WinUI `TextBox`, a DOM `<input>` — through a per-platform
**toolkit** backend. Day owns layout, reactivity, localization, accessibility policy, and scripting;
the platform owns pixels, text input, scrolling physics, and assistive technology.

Seven **primary targets** (OS–toolkit combinations), all shipped:

| target | OS | toolkit | status |
|---|---|---|---|
| `macos-appkit` | macOS | AppKit | shipped; walkthrough + pack (`.dmg`) in CI |
| `ios-uikit` | iOS | UIKit | shipped; Simulator walkthrough + pack (`.ipa`) in CI. Builds, runs on a Simulator and packs unsigned from Linux as an experiment ([§17.4](#174-the-build-callback-flutters-pattern-exactly--including-the-details-flutter-learned-the-slow-way)) |
| `android-material` | Android | Material Components (M3 Expressive) / android.view | shipped; emulator walkthrough + pack (`.apk`/`.aab`) in CI |
| `linux-gtk` | Linux | GTK 4 | shipped; headless walkthrough + pack (flatpak + appimage) in CI |
| `linux-qt` | Linux | Qt 6 Widgets | shipped; headless walkthrough + pack (flatpak + appimage) in CI |
| `windows-winui` | Windows | WinUI 3 (`Microsoft.UI.Xaml`, Windows App SDK 2.5.1, hosted in a Win32 window by `DesktopWindowXamlSource`) | shipped; Showcase walkthrough passes; self-contained pack (`.msix` + installer); CI legs written, not yet run on GitHub ([docs/winui.md](docs/winui.md)) |
| `harmony-arkui` | HarmonyOS | ArkUI (NDK C API) | shipped; cross-compile through cargo-ohos in CI, `.hap` pack, `day devices boot -t harmony-arkui` emulator helpers ([docs/harmonyos.md](docs/harmonyos.md)) |
| `web-dom` | any modern browser | the DOM (semantic HTML + ARIA) | experimental (2026-07); wasm32 cdylib + JS shim, `day launch` dev server ([docs/web.md](docs/web.md)) |

`windows-xaml` is the same Windows backend built against system XAML (`Windows.UI.Xaml` in XAML
Islands) instead of WinUI 3. It was the Windows target until `windows-winui` replaced it; it is
now **deprecated** (Tier 5): it still builds, packs and runs for projects that have not moved
(`day project add-target windows-winui`), and new projects do not get it. Since 2026-10 nothing
builds or drives it in CI: the `windows-xaml` legs (scaffold check, conformance, Showcase,
`doctor-verify`) are gone, the sample apps, piece demos and the shared `dayapp.yml` no longer
know the target, and only the toolkit crate, the CLI target and `day pack` keep it alive.

An eighth backend, **`day-mock`**, is headless: it records toolkit ops and answers deterministic
measurements, so the whole pipeline is unit-testable without a display ([§3.2](#32-crates)). A ninth,
**`web-dom`** (`crates/day-toolkit-dom`: wasm32 + the browser DOM as the toolkit), landed 2026-07 as an
**experimental** target — build/serve via `day build|launch -t web-dom`, subset capabilities;
[docs/web.md](docs/web.md) is the reference. It descends from the original `web-html` sketch, whose record is
preserved in [§9](#9-the-eight-toolkits-and-the-extra-combinations).

Because GTK and Qt are themselves portable, the **non-default combinations** `macos-gtk` and
`macos-qt` are also valid targets — a target is just an (OS, toolkit) pair whose toolkit supports
that OS and Day builds. (`windows-gtk` and `windows-qt` existed until 2026-10; a Windows host runs
`linux-gtk` and `linux-qt` under WSL 2 instead, see [§9](#9-the-eight-toolkits-and-the-extra-combinations).) Day's own development loop runs six targets
on a single macOS host: `macos-appkit`, `macos-gtk`, `macos-qt`, `ios-uikit` (Simulator),
`android-material` (emulator), and `harmony-arkui` (cross-compile; emulator via `day devices boot -t harmony-arkui`).

A `day` command-line tool — deliberately modeled on the architecture of `flutter_tools`
(`flutter/packages/flutter_tools`) — creates, builds, signs, launches, packs, lints, scripts,
and drives Day projects, and is designed for use by humans, CI, IDEs, and AI agents alike
(`day drive` and `day mcp-server` are the agent surface — [docs/agent.md](docs/agent.md), [§16](#16-the-day-cli)).

### §0.2 Lineage — what each ancestor contributes

Day is not a greenfield guess. It consolidates several years of prior art in this workspace:

| ancestor | what Day inherits | what Day changes |
|---|---|---|
| **pane/** (Rust, 6 native backends running) | The `Backend`-trait shape with an associated `Handle`; one-toolkit-per-binary monomorphization; the open, link-time component registry (`linkme`); descriptor-carried value bindings (signal + `on_change` closure, per-widget callback tables keyed by id); the C++ shim pattern for Qt and XAML; the JNI + Java-shim pattern for Android; the objc2 patterns for AppKit/UIKit; the headless mock toolkit for unit testing the whole pipeline | pane re-renders observing views and reconciles; Day builds the tree **once** and binds attributes reactively ([§4](#4-reactive-core-day-reactive)) — no tree diffing on state change |
| **hop/** (Swift, 4 desktop toolkits) | The parent-proposes/child-chooses layout engine and the lessons it banked (text height-for-width measurement, GTK window shrink, scroll/split interactions); AX-tree diff validation; the CI screenshot pipeline (content-validated captures, `GITHUB_STEP_SUMMARY` galleries); `hoppack`'s per-OS packaging Stage pipeline | Day's layout engine is a from-scratch Rust design informed by hop's, with an open `Layout` trait |
| **skip/ + skipstone/** (Swift↔Kotlin app tooling) | The Conventional Project shape (a normal language-native project plus per-platform scaffolds); metadata conveyance via generated files (`Skip.env` → xcconfig); the discipline of gradle/xcodebuild orchestration; emulator/simulator management; polyglot bridging scar tissue (skip-bridge) | Day's polyglot boundary is a small stable C ABI ([§15](#15-extensibility-pieces-parts-and-tweaks)), not transpilation or generated JNI bridging |
| **floem/** (Rust, GPU-rendered) | The authoring surface: plain functions and builder methods, **no required macros**; `Copy` signals in a scope-owned arena; `create_updater`-style bind-to-setter effects; keyed `dyn_stack` and virtualized `virtual_stack` decomposition; `canvas(|cx, size| …)`; Fluent-based localization proven in this exact API style | floem renders its own pixels (vello/vger + taffy); Day drives native widgets and owns a native-measurement-aware layout engine |
| **flutter/** (Dart; tool studied at `flutter/packages/flutter_tools`) | CLI architecture: DI'd services behind a context for testability; the `Command` envelope (`validate → run`); `doctor` + per-platform workflows; templates for `create`; **the platform-shell callback build pattern** (the Xcode/Gradle project calls back into the tool for the framework part, so native IDE builds are never stale); `gradle_errors`-style failure translation; the machine/daemon protocol for IDEs | Day has no VM: no hot reload in v1 (fast recompile + relaunch + dayscript replay instead, [§16.9](#169-the-inner-loop-no-hot-reload--the-honest-story)); Day's platform shells host native widgets, not a rendering engine |

### §0.3 Non-goals

- **Not a renderer.** Day never rasterizes text or widgets itself (the Canvas piece delegates to the
  platform's native 2D API). No skia, no vello, no embedded web view for core UI.
- **Not pixel-identical across platforms.** A Day app looks like a Mac app on macOS and a Material
  app on Android. Cross-platform *consistency of behavior and information architecture*, native
  *look and feel*.
- **Not a Dart/JS-style VM platform.** Rust compiles ahead of time. No hot reload in v1 ([§16.9](#169-the-inner-loop-no-hot-reload--the-honest-story)
  explains the mitigation and the roadmap position).
- **Not a widget-toolkit abstraction of lowest common denominator.** Where platforms diverge, the
  Piece API exposes capability flags and per-target styling rather than pretending divergence away;
  where a platform lacks a control, the toolkit composes one from primitives (as hop did for GTK's
  missing date picker).

---

## §1 Glossary and naming

| term | meaning |
|---|---|
| **Piece** | Day's unit of UI composition (SwiftUI "View", Flutter "Widget"). Also the brand for UI extension packages: "a Day Piece" (`crates/day-piece-*`). |
| **Part** | A headless platform-service package — battery, network, clipboard, sensors, prefs, haptics, sound effects, keeping the screen on, device info, HTTP, OS permissions, location, app-local files, local notifications, wall clock & time zones — exposing signals/functions with per-OS native halves (`crates/day-part-*`, [§15](#15-extensibility-pieces-parts-and-tweaks)). |
| **Tweak** | A per-toolkit configuration of the native widget behind an existing built-in piece (`Decorate::tweak`, `crates/day-tweak-*`; [Addendum](#addendum-2026-07-09--tweaks-per-toolkit-configuration-of-built-in-pieces), [docs/tweaks.md](docs/tweaks.md)). |
| **Toolkit** | A native widget system: UIKit, Android Material, AppKit, GTK 4, Qt 6 Widgets, WinUI 3, ArkUI (+ the headless mock). |
| **Target** | An (OS, toolkit) pair, written `<os>-<toolkit>`: `macos-appkit`, `macos-gtk`, `ios-uikit`, … One binary is built per target. |
| **Backend crate** | The Rust crate implementing `day-spec` for one toolkit (`crates/day-toolkit-appkit`, `crates/day-toolkit-gtk`, …). One backend is linked per binary. |
| **Realized tree** | The runtime tree of mounted pieces: each node owns a native handle (or is layout-only), a reactive scope, and layout state. |
| **Signal / Memo / Effect / Scope** | The reactive primitives ([§4](#4-reactive-core-day-reactive)). |
| **Route** | A typed navigation destination declared with the `routes!` macro; what `nav`/`nav_stack`, deep links, and dayscript `navigate` speak ([docs/navigation.md](docs/navigation.md)). |
| **dayffi** | *(superseded)* The C ABI designed for polyglot extensions; never shipped. The shipped mechanism is `[package.metadata.day.<platform>]` ([§15](#15-extensibility-pieces-parts-and-tweaks)). |
| **dayscript** | The Maestro-inspired YAML UI-scripting language and its embedded engine ([§14](#14-scripting-dayscript)); a project's scripts live in `dayscript/` and the showcase's main script is "the walkthrough". |
| **Day.toml** | The project manifest ([§17.3](#173-daytoml)). |
| **Porcelain / plumbing** | User-facing CLI commands vs. stable hidden commands invoked by build systems (`day xcode-backend build`, `day gradle-backend build`) ([§16](#16-the-day-cli), [§17.4](#174-the-build-callback-flutters-pattern-exactly--including-the-details-flutter-learned-the-slow-way)). |

**Crate naming.** All crates are prefixed `day-` (`day-core`, `day-reactive`, `day-toolkit-appkit`, …); the
umbrella facade crate that apps depend on is the package `day-app`, whose library is named `day`,
with the binary tool in `day-cli` producing a binary named `day`. An app writes
`day = { package = "day-app", … }`, so its code says `use day::prelude::*` and its features say
`day/appkit`; the macros' literal `day::` paths rely on that library name.

> [!NOTE]
> **Changed 2026-10-25.** The umbrella was the package `day` until crates.io, where kan-tools
> owns `day`, became a release target. Every crate name was reserved on crates.io on 2026-10-25,
> and from 0.6.1 every workspace member publishes on a semver tag ([§20](#20-continuous-integration)).
> Apps, pieces and parts depend on the published crates by version, which is what `day new`
> writes (`--git` takes the git remote instead). External pieces and parts publish too, from
> their own repositories, through the shared `daylib.yml` workflow ([§20](#20-continuous-integration)). CI builds a push against the
> head of every Day repository's default branch (`day patch --main`) and a nightly run against
> the newest release ([§15](#15-extensibility-pieces-parts-and-tweaks), [§20](#20-continuous-integration)).

**Workspace versions.** Every framework crate inherits `[workspace.package].version` through
`version.workspace = true`. Before 1.0, internal dependencies carry the explicit requirement
`version = "0.*"`, including dependencies on sibling crates declared in member manifests.
A release moves the shared package version and every committed `Cargo.lock` together while
preserving those wildcard requirements. An untagged version preparation can be corrected
with the same script without reverting source changes:
`scripts/release/bump-version.py <x.y.z>` updates the versions and holds each lock to
`cargo metadata --locked`, and `--check` reports anything behind. The documentation names no
release (`cargo add`, `--day-version latest`, docs.rs `latest`), which the website's docs check
enforces, so a release leaves it alone. Internal dev-dependencies are
plain paths with no version, so `cargo publish` drops them; that is what lets `day-model` test
against `day-pieces`, which depends on it.

Repeated third-party dependencies also share version requirements in `[workspace.dependencies]`,
including the Apple bindings, GTK/Windows bindings, serialization, database, and build helpers.
Members inherit with `workspace = true` while retaining their feature, optional, and target
settings. The native shims share `cc = "1"`; `day-build` retains its documented, explicit
`cc = "1.4"` minimum. Standalone apps and generated app templates have independent workspaces
and therefore declare their own dependency versions.

**Target strings** are the canonical identifiers everywhere: `Day.toml` `targets:`, `day launch
--target`, CI job names, screenshot directory names, `PerTarget` style values. The toolkit half
also exists alone (`uikit`, `material`, `appkit`, `gtk`, `qt`, `winui`, `xaml`, `arkui`, `mock`) for
cases where OS doesn't matter (styling varies by toolkit far more often than by OS). The `winui`
feature implies `xaml`, and a dayscript gate naming `xaml` also matches `windows-winui`, the
same backend.

---

## §2 The four pillars

Every Day app must be **1. localizable, 2. accessible, 3. scriptable, and 4. extensible** — and the
pillars deliberately build on each other:

1. **Localizable ([§12](#12-localization-fluent)).** Mozilla Fluent throughout. Every user-facing string in a Piece is a
   Fluent key by convention — enforced in practice by the `res::str` typed keys ([§18.5](#185-typed-resource-constants-docsresourcesmd)), which
   make a missing key a compile error, with `day lint` covering cross-locale coverage. The
   current locale is a *signal*, so locale switches are just another fine-grained update.
2. **Accessible ([§13](#13-accessibility)).** Accessibility rides the platform's native accessibility tree — Day uses
   native widgets, so baseline accessibility is inherited rather than reimplemented. Day adds a
   uniform annotation API and, critically, **stable identifiers**.
3. **Scriptable ([§14](#14-scripting-dayscript)).** dayscript targets elements by those same accessibility identifiers — the
   accessibility pillar is the scripting pillar's addressing scheme. Scripts run against localized
   builds (`day launch --locale fr-FR --script …`), so pillar 1 × pillar 3 = automated per-locale
   screenshots and e2e tests in CI.
4. **Extensible ([§15](#15-extensibility-pieces-parts-and-tweaks)).** Pieces, parts, and toolkit renderers are registered through open
   registries, so external crates (with native halves where needed) participate as equals of
   the built-ins — including in accessibility (they annotate through the same API) and
   scripting (their elements are addressable like any other). Lint rules and dayscript steps
   are *not* extension points in the shipped system (built-in sets only).

---

## §3 Architecture overview and crate graph

### §3.1 Layers

```
┌─────────────────────────────────────────────────────────────────────┐
│ app crate (user code: pieces as plain Rust functions)               │
├─────────────────────────────────────────────────────────────────────┤
│ day-app, library `day` (umbrella: prelude, launch(), re-exports)    │
├───────────────┬─────────────────────┬───────────────────────────────┤
│ day-pieces    │ pieces/ · parts/ ·  │ day-localization-ui → day-localization         │
│ (built-ins,   │ tweaks/ (external   │ (localization)    day-script  │
│  canvas, nav) │ extension crates)   │                   (engine)    │
├───────────────┴─────────────────────┴───────────────────────────────┤
│ day-core: Piece model · realized tree · mounter · layout · events · │
│           focus · navigation · lists · menus · presentation         │
├─────────────────────────────────────────────────────────────────────┤
│ day-reactive (signals/memos/effects/scopes)   day-geometry (values) │
├─────────────────────────────────────────────────────────────────────┤
│ day-spec: Toolkit trait · renderer registry · events · a11y · DrawOp│
├─────────────────────────────────────────────────────────────────────┤
│ day-process: app id · directories · startup services · route buffer │
│       · FFI panic guard · Support · codecs (no UI; parts link this) │
├────────┬───────┬────────┬───────┬───────┬───────┬────────┬──────────┤
│ appkit │ uikit │ android│  gtk  │  qt   │ xaml │ arkui  │   mock   │
└────────┴───────┴────────┴───────┴───────┴───────┴────────┴──────────┘
           each backend crate drives ONE native toolkit
```

Beside the runtime graph sit the build-time crates: `day-build` (an app's `build.rs` dependency —
typed resource constants, [§18.5](#185-typed-resource-constants-docsresourcesmd)), `day-fonts` (font name-table parsing shared by the CLI and the
runtimes), `day-toolchain` (host SDK/toolchain discovery shared by the CLI and the `-sys` build
scripts), `day-script-protocol` (the shared dayscript protocol and document format, with no
Day runtime dependencies), and `day-cli` (the `day` binary).

### §3.2 Crates

Every workspace crate under `crates/` has a package-local `README.md` for Cargo and crates.io.
These short introductions explain the crate's role, link to the public guides and API reference
or source, and identify consumers when a crate is normally an indirect dependency. Detailed setup
and platform contracts remain in the linked documentation.

> [!IMPORTANT]
> **Status: shipped differently.** This table reflects the crates as they exist. Relative to the
> original design: `day-canvas` was folded into `day-pieces`/`day-spec` (the `DrawOp` types live
> in the spec, the `canvas()`/shape pieces in day-pieces); `day-script-protocol` shares serde wire
> types and the YAML document grammar between the CLI and embedded engine; `day-meta` became a `day-cli`
> module plus the published `day-build` crate; `day-web` was never built; and `day-localization`,
> `day-build`, `day-fonts`, `day-toolchain` were added.

| crate | contents | depends on |
|---|---|---|
| `day-reactive` | `Signal<T>`, `Memo<T>`, `Effect`, `Trigger`, `Scope`, `bind`/`watch`, batching, `Setter`, `Binding` (the two-way binding trait: `read`/`write`/`peek`; re-exported by day-pieces), `on_main` scheduler hook | — |
| `day-model` | the per-property observable store ([docs/model.md](docs/model.md)): `Store`/`Keyed`/`Elem`/`Field`, path interning + trigger reclamation, integer/`Uuid`/`String` keys behind `ModelId<M>`, the change log, background transactions; opt-in via the facade's `model` feature | day-reactive, uuid |
| `day-persistence` | SQLite storage for the model ([docs/persistence.md](docs/persistence.md)); an app depends on it directly, beside the facade, and nothing in the framework depends on it: `ModelContainer`, the `Model` trait with its derive re-exported under the same name, a `prelude`, the change-log→SQL fold, typed live queries (`Query`/`LiveSet`, FTS5 + R*Tree through the derive), `SqliteDriver` with the rusqlite `Sqlite` and `Recorder` built-ins (engine features `bundled`/`system`/`cipher`), migrations, codecs, maintenance, external-change detection (`check_external` over `PRAGMA data_version`), relations (`One`/`Many`, delete rules, ordered to-many, generated join tables), attached external databases (`attach_database`, `external = "alias"` models over tables the container never migrates, swapped in place for a downloaded update) and value links across them (`link(…)`, relations without a key), `container.undo(levels)`; independently versioned in [daybrite/day-persistence](https://github.com/daybrite/day-persistence) | day-model, day-reactive (+ day-pieces under `pieces`) |
| `day-persistence-macros` | `#[derive(Model)]` (same no-syn construction as day-macros): the `#[model(…)]` grammar and the schema half; it expands to day-macros' `observable_impls!` for the observable half | — (proc-macro) |
| `day-sqlite-worker` | The web engine behind day-persistence ([docs/persistence.md](docs/persistence.md)): the vendored SQLite amalgamation compiled to wasm with no libc and no wasm-bindgen, a VFS over the day-sql worker page's synchronous OPFS access-handle imports (plus an in-RAM default VFS for `:memory:`), the statement protocol the main thread speaks over the SharedArrayBuffer channel, and the browser half itself: `web/day-sql.js` and `web/day-sql-worker.js`, declared in `[package.metadata.day.web]` ([§15.2](#152-package-layout-and-aggregation)) so the host page carries no SQL; unit-tests natively against an in-memory OPFS fake | (vendored C only) |
| `day-geometry` | `Point`, `Size`, `Rect`, `Insets`, `Color`, `Affine` — plain `Copy` value types shared by layout, canvas, and the spec | — |
| `day-spec` | `Toolkit` + `Platform` traits, renderer `Registry`, `Event`, typed props/patches, `A11yProps`, `DrawOp` + `Paint`/gradients, `MenuItem`, presentation types, `Cap`/`Support`, `Lifecycle`, `WindowOptions`, piece `kinds` | day-geometry, day-process |
| `day-core` | `Piece` trait + `AnyPiece`, `BuildCx`, the realized tree, the mounter, the layout engine (+ measure cache) and `Layout` trait, the event pump, focus, navigation host, list plumbing, menus, presentation, lifecycle, the `resource()` runtime | day-reactive, day-geometry, day-spec, day-process |
| `day-pieces` | the built-in vocabulary ([§5.3](#53-built-in-pieces-mvp-set)), the `Decorate` modifier set, `routes!`, forms, `nav`/`nav_stack` navigation, dialogs, canvas + shape pieces, the prelude | day-core, day-localization-ui |
| `day-localization-ui` | the app-facing Fluent API: `install`, `tr()`, `set_locale`, `LocalizedText` | day-core, day-localization |
| `day-localization` | the core localization engine — low in the graph so day-pieces' own strings (dialog buttons, menu roles) localize too; also the `res::str` typing rules ([§18.5](#185-typed-resource-constants-docsresourcesmd)) | — |
| `day-script-protocol` | shared `Step`/`Request`/`Reply`/`DialogMode`/`ShotPolicy` types, the YAML `Script` document and its validation; a publishable leaf crate with no UI, localization or transport dependencies | serde, serde_json, serde_norway |
| `day-script` | the embedded dayscript engine: step executor, element index, recorder, localhost-TCP transport (token-gated, newline-delimited JSON); re-exports the shared protocol at its existing public paths | day-script-protocol, day-core, day-localization-ui |
| `day-vector` | the vector-graphics engine ([docs/icons.md](docs/icons.md), [docs/vectors.md](docs/vectors.md)): SVG parse/raster (resvg, text shaping off), SF Symbol template handling, VectorDrawable/.ico/.icns/.symbolset writers, the seeded icon generator (`icongen`) — consumed by day-cli (`day prepare`, `day icon new`, `resource/vectors/` staging) | resvg, tiny-skia, roxmltree |
| `day-mock` | headless toolkit for tests (records ops, deterministic measurement, synthetic events) | day-spec |
| `day-process` | what a process has without a user interface: `storage` (the app id and its data, cache and configuration directories, [§8.6](#86-app-directories)), `services` (the link-time registry of startup services and native notification delivery), `routes` (the buffer a notification tap or shortcut requests a route through before any window exists), `ffi_guard` (panic containment for every foreign entry point) and `Support`. It also holds the two codecs the crates above it share, `base64` and `sha256`, each a few dozen lines with its test vectors, so no Day crate links a codec or hashing crate for them. A part that runs headless (background work, push, the bridged parts) depends on it and on no UI crate. Its manifest declares `links`, so Cargo refuses a graph that would build two copies and split the registries, as long as both copies declare the key: the framework taken from two git refs, or from a checkout and a pinned release. It is no guard when one side is an open `0.*` requirement on crates.io, which is what every Day crate writes. The resolver then steps that side back to 0.7.5, the last release before this crate existed, and the graph resolves with two copies of `day-core`. The `day` commands catch that case, refusing a doubled graph before compiling ([§15.2](#152-package-layout-and-aggregation)) | log, linkme |
| `day-async` | the std-only async support parts ([docs/async.md](docs/async.md)): a `oneshot` future any executor can await, the `TokenRegistry` a platform completion resolves through, and the process's one timer thread (`schedule`/`unschedule`) — no runtime, no reactor, no pool | — |
| `day-bridge` | daybridge's runtime half ([§15.6](#156-daybridge-foreign-language-implementations-of-a-rust-api), [docs/bridge.md](docs/bridge.md)): the body-discarding `bridge!` macro, `Error`, the `Support` it re-exports from day-process, the callback tier's `Done<T>`, `Registry<T>` and `Completion<T>`, and the stream tier's `Emit<T>`, `Streams<T>` and `Item<T>` | day-process, day-async |
| `day-platform-linux` | a std-only session-bus client for the freedesktop backends: the wire format, SASL `EXTERNAL` over a unix socket, one reader thread per `Connection` (calls with a timeout, signals, exported objects); `sni`, a `StatusNotifierItem` + `com.canonical.dbusmenu` server for the Linux status item; `launcher`, the Unity `LauncherEntry` badge/progress signal; `instance`, single-instance claim + argument forwarding for backends without `GApplication`. Compiles everywhere; off unix `Connection::session()` returns `Unsupported` | — |
| `day-build` | `build.rs` codegen for apps: typed resource constants `res::{images,assets,fonts,str}` plus the `res::locales` catalog ([§18.5](#185-typed-resource-constants-docsresourcesmd)); the single source of the name-sanitization and Fluent-parsing rules the CLI stagers share | day-fonts, day-localization |
| `day-fonts` | sfnt name-table parsing ([§18.4](#184-bundled-custom-fonts-docsresourcesmd)), shared by the CLI stagers and the runtimes | — |
| `day-toolchain` | one place that knows where host toolchains/SDKs live — used by the CLI, the `-sys` build scripts, and generated scaffolds | — |
| `day-app` (library `day`) | umbrella: `prelude`, `day::launch`, feature-gated re-export of the selected backend, plus `day::prefs` (day-part-preferences, default-on `prefs` feature — [docs/prefs.md](docs/prefs.md)) | all of the above |
| `day-platform-windows` | shared Windows services, including the URL share UI used by WinUI, GTK, and Qt | windows; no Day UI dependencies |
| `crates/day-toolkit-appkit`, `day-toolkit-uikit`, `day-toolkit-gtk`, `day-toolkit-qt` (+`day-toolkit-qt-sys`), `day-toolkit-material`, `day-toolkit-winui` (+`day-toolkit-xaml-sys`), `day-toolkit-arkui`, `day-toolkit-dom` (whose JS shim ships in `crates/day-cli/resources/web/`) | backend crates | day-spec; day-core for native frame tickets and toolkit-access hooks |
| `day-canvas-apple` | the canvas painters `day-toolkit-uikit` and `day-toolkit-appkit` share ([§11](#11-canvas), [docs/canvas.md](docs/canvas.md) "How Apple platforms draw"): one Core Graphics painter for still drawings and exports, and one GPU painter that replays the same list through SwiftUI's `GraphicsContext`. Its Swift half (`swift/DayCanvasGpu.swift`) is staged by `day build` through `[package.metadata.day.ios]`/`[…macos]`; without it, as in a plain `cargo test`, everything draws with Core Graphics | day-spec, objc2; Apple targets only |
| `crates/day-platform-macos` | Qt macOS window-tab bridge; forwards the toolkit delegate and routes document add/close requests | day-core, day-reactive, day-spec; macOS-only Objective-C bindings |
| `day-cli` | the `day` binary ([§16](#16-the-day-cli)) | day-build, day-toolchain, day-fonts, day-script-protocol (+ clap, serde, `serde_norway` YAML, fluent-syntax) |

Two structural rules carried over from pane. The first has been narrowed as the backends grew;
the second is enforced.

> [!NOTE]
> **Revised 2026-11.** Rule 1 first read "backends depend only on `day-spec`", sized at about
> 2–4k lines per backend. Backends now also call a few `day-core` and `day-reactive` hooks,
> listed below, and run 8–28k lines of Rust each, plus a native shim where the toolkit needs one.

1. **Backends implement `day-spec` and never build pieces.** A backend implements the
   `Toolkit` and `Platform` traits and never sees the Piece model in `day-pieces` (AppKit uses it
   only in its tests). It reaches `day-core` through a narrow set of hooks: frame tickets
   (`day_core::frame`), the grouped thread-local root (`tls_group`), window and menu bookkeeping,
   launch arguments, and environment notices such as text size, motion, appearance and keyboard
   overlap. From `day-reactive` it uses the thread-local slots and `on_main`. Keeping the contract
   in `day-spec` is what lets the mock toolkit stand in for every backend.
2. **One backend per binary.** The active toolkit is selected by cargo feature at app link time
   (`day launch -t macos-gtk` builds with `--features day/gtk`). The running `ToolkitId` is a
   process constant, which [§6](#6-styling-and-per-target-variation) exploits for zero-cost per-target styling. Cross-toolkit code paths
   (e.g. a Day Piece with per-toolkit renderers) select at link time via the registry, not at
   runtime via dynamic dispatch across toolkits. The `day` umbrella crate emits a
   `compile_error!` when more than one backend feature is enabled, and CI enumerates backend
   features explicitly (never `--all-features`).

### §3.3 Threading model and the turn state machine

- The **UI thread** is the toolkit's main thread. The reactive arena, the realized tree, and all
  `Signal` handles are **`!Send`** and live there — enforced by the type system (a compile-fail
  test in M0 asserts `Signal: !Send`), not convention.
- **Crossing threads is done with `Setter<T>`**, a `Send` (for `T: Send`) *write-only* handle
  obtained via `sig.setter()`. It holds only the generational arena key; `Setter::set(v)`
  re-enters through the backend's main-loop scheduling, checks generation liveness, and silently
  no-ops (with a once-per-callsite debug log) if the signal's scope has been disposed — async
  results racing disposal are an expected, defined event. `Signal` itself never crosses threads.
- Background work is a `day::spawn_blocking(job)` awaited from a `day::task` flow (a `Send`
  job on day-async's bounded pool, its value delivered back on the UI thread; §4.5), or a plain
  thread (`std::thread::spawn`, or whatever executor the app brings) whose results re-enter via
  `Setter` or `day_reactive::on_main(f)` where `f: FnOnce() + Send` (so it cannot capture a
  `Signal`; capture a `Setter`). Backends implement the main-loop post (`Platform::post`) over
  `dispatch_async` / `Handler.post` / `g_idle_add` / `QMetaObject::invokeMethod` /
  `DispatcherQueue.TryEnqueue` / `uv_async_send`, and the timer door behind `day::sleep`
  (`Platform::post_delayed`) over the same loop's timer (`dispatch_after` /
  `Handler.postDelayed` / `g_timeout_add` / `QTimer::singleShot` / `SetTimer` /
  `setTimeout`), so neither a post nor a sleep costs a thread. (The designed `day::task::spawn`
  async executor shipped later as `day::task`, §4.5.) Both Windows backends check a monotonic deadline
  before completing a delayed post and rearm early Win32 timer signals for the remaining delay.
- **One turn state machine**, referenced by every other section (ratification: DP-17):

  1. A native callback (event, timer, `on_main` delivery) opens a **batch**; handler closures run;
     signal writes coalesce.
  2. At batch close, the **reactive drain** runs *synchronously*: memos are pull-based and
     glitch-free; effects and bindings drain from the pending queue **to fixpoint** — writes made
     during the drain extend the current drain. Queue order is (priority class: structural
     bindings first, then plain effects; scope depth ascending, so owners run before descendants;
     creation sequence). A per-drain re-run cap (~100 re-runs of one effect) panics in debug with
     the effect's `#[track_caller]` creation site and warns-and-defers in release.
  3. Size-affecting applies only *mark* layout dirty. **Layout, paint, and the release-queue drain
     run in one coalesced posted main-loop callback** — the *turn boundary*. `Setter` deliveries
     arriving outside any batch open one and schedule the posted drain.
  4. Turn boundaries are not frame-aligned: the frame clock ([§8.4](#84-animation-and-display-frames)) is a
     separate, opt-in consumer loop, and aligning the drain itself to CVDisplayLink /
     Choreographer / GdkFrameClock remains post-MVP.

  `day_reactive::flush_sync()` runs steps 2–3 immediately — used by day-mock tests and dayscript's
  `wait_idle`; its scoped form `Scope::flush_now(scope)` serves the RowHost's sanctioned
  `bind_row` exception ([§10.2](#102-realization-the-rowhost-protocol)).
- **Native events are never dispatched re-entrantly.** The backend event sink may be *invoked*
  re-entrantly (Qt/GTK/Android text setters fire change notifications synchronously) but its
  contract is enqueue-only ([§8.3](#83-events)); day-core drains queued events at safe points, each as a fresh
  batch.

---

## §4 Reactive core (`day-reactive`)

### §4.1 The model: build once, bind forever

> [!NOTE]
> **Status: shipped as written**, with three deltas: the `piece_dyn` escape hatch was never
> needed and does not exist — reactive structure is `when`/`each` (plus the navigation
> containers); the advisory `day lint` heuristic for signal-reads-outside-bindings was not
> built (the shipped lint rule set is smaller, [§16.5](#165-subcommands)); and the debug-build
> runtime warning for a tracked read during `Piece::build`, described below, was not built
> either — day-core keeps no build-phase flag and day-reactive emits no such diagnostic, so a
> signal read in a component body that can never re-run is today caught by review, not by the
> runtime.

This is Day's central architectural decision and its largest departure from pane.

**Pieces are built exactly once.** A component function runs one time, creating realized nodes and
native handles. It never "re-renders". Reactivity lives in the *bindings*: every dynamic attribute
(a label's text, a toggle's state, a style property, a canvas draw closure) is an **updater
effect** — a closure that reads signals, computes a value, and writes it directly to the native
handle through the toolkit. When a signal changes:

```
signal write → (batch) → the ONE updater effect that read it re-runs
             → one native setter call (e.g. setText)
             → if the attribute affects size: mark node needs-measure, bubble dirty (§7.4)
             → incremental relayout of the smallest affected subtree
```

There is **no tree diffing** for ordinary state changes. Structural change happens only at explicit
dynamic points — `when` (conditional subtree), `each` (keyed collection), `piece_dyn` (arbitrary
swap) — and reconciliation there is local to that node and keyed. This is the SolidJS/floem model,
and it is the strongest possible answer to the requirement that *"a dependent piece of data that
changes should invalidate as little of the realized view tree as possible"*: the invalidation unit
is a single attribute of a single node.

Consequences worth internalizing (they answer most "but how does…" questions):

- Component functions run once, so they are *constructors*, not render functions. Passing data to a
  child means passing a value (static forever) or a `Signal`/`impl Fn() -> T` (live). There is no
  "props changed, child re-renders" — there are only bindings.
- There is no `@State`-by-structural-identity machinery (pane needed it because it re-rendered;
  Day does not). State is just signals created where you need them; dynamic pieces own their
  state's `Scope`, so removal disposes it ([§4.3](#43-scopes-and-disposal)).
- `if`/`for` in plain Rust run once at build time — correct for static structure. *Reactive*
  structure must use `when`/`each`/`piece_dyn`. Day catches the classic SolidJS footgun — a signal
  read in a component body that can never re-run — **at runtime in debug builds**: a tracked read
  during `Piece::build` with no live observer emits a once-per-callsite `#[track_caller]` warning
  ("this read at src/lib.rs:41 will never re-run — wrap it in a binding or use `get_untracked`"),
  asserted by day-mock tests from M1. `day lint` additionally ships a lexical heuristic for the
  same pattern (direct `.get()` in `fn … -> impl Piece` bodies), explicitly labeled *advisory* — a
  fast source-level lint cannot be sound without type information ([§16.5](#165-subcommands)).

### §4.2 Primitives

Evolved from `pane-graph` (Copy generational handles over a thread-local slotmap arena, push-pull
Clean/Check/Dirty invalidation, `set_if_changed`) with floem/leptos-style **scope ownership** added:

```rust
// all handles are Copy + !Send; all creation is attributed to the current Scope
let count: Signal<i32> = Signal::new(0);
count.get();                    // tracked read (inside a binding/effect/memo)
count.get_untracked();
count.set(5); count.update(|c| *c += 1); count.set_if_changed(5);
count.try_get();                // Option<i32> — the blessed form in closures that can outlive their scope
let tx = count.setter();        // Setter<i32>: Send write-only handle (§3.3)

let doubled: Memo<i32> = Memo::new(move || count.get() * 2);   // cached; T: PartialEq
                                                               // (Memo::new_with_eq for float-tolerance etc.)

Effect::new(move || log::info!("count is {}", count.get()));   // re-runs on change

// derive-state without effect-write loops: source is TRACKED, the callback is UNTRACKED
watch(move || count.get(), move |new, old| history.update(|h| h.push((*new, old.copied()))));

let ping: Trigger = Trigger::new();  // data-less invalidation source

// the binding primitive used by day-core (floem's create_updater):
// compute (tracked) + apply (untracked, side-effecting) — apply receives the new value.
// bind requires V: PartialEq (all day-spec attribute types implement it; DrawOp's PartialEq
// doubles as §11's skip-replay check); bind_always exists for incomparable payloads.
bind(move || count.get().to_string(),
     move |text| node.patch(|p: &mut LabelProps| p.text = text));   // sparse typed patch → Toolkit::update
```

- **Batching and ordering:** exactly the [§3.3](#33-threading-model-and-the-turn-state-machine) turn state machine — synchronous fixpoint drain,
  (priority, scope-depth, creation-seq) queue order, re-run cap with `#[track_caller]`
  attribution, one posted layout turn. Applies are equality-gated so no-op recomputes never touch
  the toolkit. (No `PartialEq`-"where available" specialization — that isn't stable Rust; the
  bound is explicit, with `bind_always`/`Memo::new_with_eq` as the escape hatches.)
- **Scheduler hook:** `install_scheduler(fn)` — each backend installs "post a callback on the main
  loop". Identical to pane's proven design.
- **Sync signals** (cross-thread reads, floem's `SyncStorage` analogue) are deliberately **out of
  scope for v1**; `Setter` and `day::task::on_main` are the only cross-thread doors. Revisit if
  real apps demand it (recorded as DP-12).

### §4.3 Scopes and disposal

Every signal/memo/effect/binding is owned by the `Scope` current at its creation. Reactive
computations re-enter that scope for initial runs and reruns, including lazy memo refreshes.
The caller's scope and observer stack are restored on return or panic. Context reads, state
allocated during a computation, and registered cleanups therefore belong to its owner. Allocated
state lasts until owner disposal, rather than being reset on each run. Disposed owners are skipped.
Event handlers run under their registration scope. Ordinary callbacks and async tasks do not
implicitly enter a scope; existing task cancellation and lifetime rules still apply.
`day-reactive::owner_scope_tests` covers nested contexts, lazy reads, watch allocation, cleanup,
and unwinding. day-core enters a child scope for each dynamic region:

- `each(items, key, build)` — one child scope **per key**; when a key disappears, its scope is
  disposed: effects unsubscribed, signals dropped, native handles released.
- `when(cond, build)` — child scope per active arm.
- App teardown disposes the root scope.

Escape hatches for state that must outlive its creation site: `Signal::new_in(scope)` attributes a
signal to an explicit scope, and `Scope::detached()` creates a manually-disposed scope (the
idiom real apps use for page-outliving state — e.g. a settings page whose signals feed a
long-lived fetcher). The designed **`Store<K, T>`** keyed-state container was **not
implemented** — `each`'s `ItemSlot` projections plus plain signals have covered every real
collection so far.

**Disposal semantics (all M0 unit/property tests):**

- *Disposal during a drain* is legal: disposing a scope removes its pending effects from the queue
  (generational liveness check at pop — pane's mechanism, promoted to a documented invariant); the
  (priority, scope-depth, seq) order guarantees owners run before descendants.
- *Native release is deferred*: day-core queues all `toolkit.release` calls and drains them at the
  turn boundary; the [§8.1](#81-the-toolkit-trait) contract lets backends defer further (Qt `deleteLater`) and requires
  them to tolerate release at any main-loop-safe point.
- *Disposed-handle access*: **writes are silent no-ops** with a once-per-callsite debug warning
  (`Setter` inherits this — async deliveries racing disposal are expected); **reads panic in every
  build** — DP-18 answer (A), shipped — naming the handle's `#[track_caller]` creation location;
  `try_get`/`try_with` are the blessed forms in any closure that can outlive its scope. Event
  handlers on nodes disposed in the current drain are unregistered before their scope's signals
  drop.

`Scope::provide::<T>(value)` / `Scope::use_context::<T>()` give dependency injection down the
build tree (theme, locale handle, navigation). Computations resolve context from their creation
scope on each run, so an update from another window cannot change the environment they read.

### §4.4 Events and controlled inputs

Native events (button press, text change, slider drag) enter through the backend's **event
trampoline** (per-widget callback table keyed by node id — pane's proven design). The sink is
enqueue-only ([§3.3](#33-threading-model-and-the-turn-state-machine), [§8.3](#83-events)); day-core dispatches each queued event as a fresh batch.

Two-way controls are **controlled**, with an IME-safe protocol (pane's value-equality guard is
proven for ASCII only — it breaks CJK composition and autocorrect):

- The **native widget is the source of truth while it has focus**. Signal→native writes apply only
  when (a) the write did not originate from this widget's own change event (**origin-tagged
  writes**, not value comparison) and (b) **composition is not active** (`markedTextRange` /
  composing spans / `GtkIMContext` preedit / `QInputMethodEvent` / DOM
  `compositionstart`–`compositionend`). Programmatic writes during composition are queued until
  composition ends; mutating the buffer mid-composition is documented as unsupported.
- Echo suppression is additionally a backend duty (compare the native value before applying, with
  a per-control post-roundtrip `f64` tolerance rule for sliders), with `set_if_changed` as the
  second layer so divergent echoes survive as real events.
- Manual Japanese-IME checks are acceptance items in M2 (AppKit) and M5 (iOS Simulator); the mock
  toolkit's reentrancy test (apply triggers a synchronous synthetic echo; assert no double-borrow,
  no lost divergent value) lands in M0–M1.

High-frequency events (slider drag) apply value writes per event; layout coalesces to the turn
boundary ([§3.3](#33-threading-model-and-the-turn-state-machine)).

### §4.5 Async

> [!NOTE]
> **Status: shipped 2026-07** ([docs/async.md](docs/async.md) is the normative reference) with three divergences
> from the recorded design below. (1) The executor is day-core's existing main-loop `day::task`
> (§3.3's `present().await` executor, now with `TaskHandle`/abort), reached from day-reactive
> through an installed `install_spawner` hook returning an abort closure — not a generic
> `spawn(F: Future + MaybeSend)`; the `MaybeSend` cfg-alias collapsed because the futures run
> on the UI thread, where `S` needs only `Clone + PartialEq` and the fetcher may touch signals
> after its awaits. (2) Results are therefore plain signal writes guarded by the generation
> check — no `Setter` in the delivery path. (3) The fetcher's output is
> `Result<T, E>` with a typed error and no `Error`, `Send` or `Sync` requirement;
> the infallible constructor accepts `T` directly. Superseded and
> disposed fetches ARE aborted — dropping the task's future cancels any
> `day_part_http::FetchFuture` inside (the cancel matrix in [docs/http.md](docs/http.md)). The pre-`AsyncData`
> idiom (thread + `Setter`) remains valid for callback-style parts; [docs/async.md](docs/async.md) carries the
> full policy, including the app-private tokio-quarantine rule the Matrix client models.
>
> **Revised 2026-10:** two additions, both std-only. `day::spawn_blocking(job)` (day-async's
> bounded pool, re-exported through day-core and the facade) runs a `Send` job on a worker
> thread and resolves on the awaiting side, cancelling a job its future drops before it
> starts; it replaces the thread-plus-oneshot helpers the apps had each written, and
> day-part-filesystem's thread-per-operation. And `day::sleep` stopped costing a thread: every
> backend overrides `Platform::post_delayed` with the loop's own timer (`dispatch_after`,
> `Handler.postDelayed`, `g_timeout_add`, `QTimer::singleShot`, `SetTimer`, `setTimeout`), the
> trait default (thread + sleep + post) remaining a logged fallback. The mock runs both inline.
> The conformance app's headless cases `sleep-*`, `*-blocking-*` and
> `an-aborted-task-never-wakes-from-its-sleep` prove them on every toolkit ([docs/testing.md](docs/testing.md)).

```rust
let stations = AsyncData::new(
    move || region.get(),
    |region| async move { fetch_stations(region).await },
);
// stations.state(): LoadState<Vec<Station>, FetchError>, read-only and cheap to clone.
// Values/errors are shared with Rc; neither needs Clone or Send.
// Refreshing and failed refreshes keep the last value; a new source clears it by default.
```

`AsyncData<T, E>` is the prelude's async-data handle; `Resource` remains the bundled-file
handle. Its implementation is `day-reactive/src/async_data.rs`. The public contract and
constructor/read APIs are in [async data](docs/async.md#async-data). One snapshot contains
state and source provenance; readers cannot write it. Explicit refetches keep values, source
changes clear them unless `keep_previous` is selected, and an absent optional source clears
all data. Errors remain typed. Cancellation restores the last settled state, invalidating
its generation before dropping a future; scope disposal and eager completion cannot install
obsolete abort handles. `load` retains the content subtree when data exists and exposes a
replacement opt-in. `Loaded::with` borrows without copying the payload. The Skies and Trader
caches own child scopes; eviction releases cache ownership, and mounted views retain leases
until they close. The last owner disposes the scope. Regression coverage lives in `async_data_tests` and
`day-pieces/tests/async_data_mock.rs`.

Latest wins by fetch generation: a source change (or `refetch()`) supersedes the in-flight
fetch — its task is aborted, and a completion that slips through writes nothing; scope disposal
aborts the same way. The source's value moves into the future, so no `!Send` `Signal` ever
crosses a thread boundary *by construction* — exactly as designed, just with the thread
boundary gone.

Orderly exit stops the main-loop executor before app `WillTerminate` handlers close their
dependencies (or at `DidExit` for a returning loop). Pending futures are detached and dropped
outside the task-map borrow while reactive TLS is alive. Shutdown rejects new tasks, ignores
late wakes, and contains destructor panics individually so remaining tasks still clean up.
Task handles remain safe to abort/query after executor TLS destruction. This prevents pending
futures with signal-writing destructors from surviving until TLS destruction; it does not
join arbitrary background threads or replace database write draining. Abrupt OS kills have
no cleanup guarantee. See [docs/async.md](docs/async.md) and the executor shutdown regressions
in `crates/day-core/src/present.rs`.

On Android, the last activity can finish and a later activity can launch on the same UI
thread. After the old tree is disposed, `prepare_remount` reopens the executor and resets
exit delivery for the new launch. Task IDs keep increasing, so old handles and late wakes
cannot reach new work. The lifecycle test in
[day-core](crates/day-core/src/lifecycle.rs) exercises both launches.

---

## §5 The Piece model (`day-core`)

### §5.1 Authoring surface: functions and builders, no macros

Per the project mandate (and floem's demonstration that it works at scale), the API is **plain Rust
functions returning piece values, configured by builder methods**. There is no required macro
anywhere in the framework. (No `view!{}`, no `#[component]`. Optional future sugar must lower to
this API.)

```rust
use day::prelude::*;

pub fn counter() -> impl Piece {
    let count = Signal::new(0);

    column((
        label(res::str::counter_value(count)),
        row((
            button(res::str::decrement()).action(move || count.update(|c| *c -= 1)),
            button(res::str::increment()).action(move || count.update(|c| *c += 1)),
        ))
        .spacing(8.0),
    ))
    .spacing(12.0)
    .padding(16.0)
}
```

Components are **plain functions** (any `fn(…) -> impl Piece`). Refactoring is ordinary Rust
refactoring. Children are **tuples** (`PieceSeq` implemented for tuples up to arity 16, plus
`column_iter`/`row_iter` for static iterators, plus `each` for reactive collections).

Authoring-surface edges, specified now so they don't accrete ad hoc:

- **`PieceSeq` flattens recursively** — a tuple containing a `PieceSeq` contributes its children
  in place with no extra node — and a `Vec<P>`, an `[P; N]` and an `Option<P>` are child
  sequences too (`row(stars)`, `row((icon, cond.then(|| badge)))`; `None` builds nothing), so
  a runtime-sized list is a `Vec` and only a list whose elements differ in type is a
  `Vec<AnyPiece>` (the `PieceVec` wrapper is gone, 2026-10). `Option<P>` is also a `Piece` in
  its own right. A build-time heterogeneous branch takes `Either<A, B>`
  (`if compact { Either::Left(a) } else { Either::Right(b) }`), which keeps both arms concrete;
  `Decorate::any` erases when a single `AnyPiece` is what's actually needed. `AnyPiece::any` is
  inherent and returns `self`, so re-erasing an erased piece costs nothing.
- **Deferring is not erasing.** A piece whose body must run at BUILD time (it reads an ambient
  `environment`, a scope, or the laid-out size) defers into `piece_fn`, which returns the
  concrete `PieceFn<F>` — so `canvas`, `shape_group`, `shape_group_fn`, `each`
  and `with_environment` all return `impl Piece` and stay unboxed in the caller's type. The two
  form constructors are the deliberate exception: `form` and `labeled` erase, because their
  results are collected far more often than consumed inline, and a flat row type keeps a
  form — the densest surface an app has — from nesting one closure type per row.
- **Closure capture rules**: the builder closures of `when`/`each` are `Fn` (they may
  run more than once); non-`Copy` captures must be cloned per activation
  (`let items = items.clone();` inside the closure, or capture a `Signal` — signals are `Copy`,
  which is why the idiomatic Day style keeps shared state in signals). The M2 template and
  showcase demonstrate one non-`Copy` capture deliberately.

#### Reusable application commands

> [!NOTE]
> **Revised 2026-10.** The named-field `Command { id, label, action }.build()` → `CommandHandle`
> pair became one type, `Command`, built by `Command::new(id, label, action)`: three positional,
> type-distinct arguments ([docs/api-style.md](docs/api-style.md) rule 3), so the two-type split
> and the `.build()` step were removed.

`day::Command::new(id, label, action)` builds the command in `day-pieces`, converting its inputs
and capturing `Scope::current()` as the owner; the value is cloneable and UI-thread. Captured
signals still have their own lifetimes. Factory functions return `Command` without exposing
closure types. The type is exported by `day` and the prelude. It owns a shared `Rc<dyn Fn()>`,
reactive title/availability/optional check state, icon, menu shortcut, default presentation id,
and the scope captured at construction. `invoke()` rechecks availability untracked on every path
and refuses invocation after scope disposal. Clones do not extend the reactive scope's life and
builder changes do not mutate existing presentations.

Adapters lower to the existing Button, MenuEntry, and ToolbarEntry APIs; there is no new
backend protocol or global command lookup. Buttons bind titles/availability; menus are snapshots
used in reactive/per-summon builders; toolbar titles require derived contributions, while
availability/check state bind live. A checked toolbar command invokes the handler only when the
native requested state differs from its current check, then restores the resulting app-owned
check, including rejected native flips. The boolean payload is intent, not a direct assignment
into app state. Standard edit roles retain their native responder-chain path.
A command captures its target explicitly; it neither chooses a window nor installs a global key
handler. The command keeps `.enabled()`, `.checked()`, and presentation adapters. Unsupported
menu/toolbar surfaces remain unsupported. See [commands](docs/commands.md) for examples, platform
limits, the sample audit, and linked regression tests.

Named fields are reserved for same-typed arguments: the generated `res::str` argument structs
for messages with two or more variables ([docs/localization.md](docs/localization.md)). The
[component assessment](docs/commands.md#assessment-named-definitions-for-other-components)
records how the 2026-09 proposal for named-field wrappers resolved into the API style rules
(feature values with their own builders, items as values) instead.

### §5.2 The `Piece` trait

> [!NOTE]
> **Status: shipped as written**, with two revisions. (2026-08-24) `form` and `labeled` were the
> last built-in constructors returning `AnyPiece`. They now return `Form<C>` and `Labeled<P>`, so
> no constructor in day-pieces erases and `.any()` is always the caller's explicit choice. That
> erasure had been justified as bounding monomorphization; measured on Day-Showcase (116 `labeled`
> rows) for a macos-appkit release build, removing it cost +90 KB of machine code (+0.81% of
> `__text`, +0.40% of the stripped executable) and +10% on that crate's compile time.
> (2026-10) The hand-written `*Builder` traits are generated by `#[day::builder(FooBuilder)]` on
> the piece's inherent impl, modifiers are classified (identity / wrapping / outer-layout facts)
> so `.id` and the grid facts are position-free, and two-way builders take `impl Binding<T>`
> erased into `AnyBinding<T>` inside the piece. The `Option`/`Vec`/array child impls and the
> generated traits are to be measured the same way as the 2026-08 figure; no number is recorded
> yet.

A Piece value is a *description consumed once*:

```rust
pub trait Piece: 'static {
    fn build(self, cx: &mut BuildCx) -> NodeId;   // realize into the tree, return the root node
}
pub struct AnyPiece(Box<dyn FnOnce(&mut BuildCx) -> NodeId>);  // for heterogeneous/dynamic cases
pub trait IntoPiece { fn into_piece(self) -> …; }              // &str → label, etc. (sparingly)
```

`BuildCx` provides: the current parent node, the current `Scope`, the toolkit (via `day-spec`),
context lookup, and locale/theme handles. `build` for a leaf: create native handle through the
renderer registry, create updater-effect bindings for each dynamic attribute, insert into parent.
`build` for a container: create the container node (native container view), enter it, build
children. Concrete piece structs (`Label`, `Button`, `Column`…) are public so builder methods are
inherent methods (good rustdoc, good autocomplete) — the modifiers that apply to ANY piece
(`padding`, `id`, `a11y`, `background`, `on_tap`…) come from a blanket `Decorate` extension trait,
while a modifier only some pieces can honor stays an inherent method on those pieces: `style` is
typed per piece (`Picker::style` takes a `PickerStyle`), and `enabled` needs a control to gray out
(`Button::enabled`, `Toggle::enabled`).

A realized node can remain unattached when an application-owned service needs a native engine
without window content (for example `day-piece-media::AudioSession`). Removing such a node
releases its native handle and handlers without calling native removal against the primary
window: a null parent is not a window attachment. Its owner must retain and dispose the
reactive scope. This does not preserve nodes across a whole-host remount; Android media
sessions retain an application-context player outside the activity tree instead. The regression
`removing_an_unattached_node_releases_without_native_detach` in `day-core/src/tree.rs` checks
the native-detachment boundary.

**Modifiers do not erase.** Each `Decorate` method returns `Decorated<Self>` — the piece plus an
ordered op list — so the concrete piece type survives a chain; inherent methods on `Decorated<P>`
shadow the trait's, keeping the chain flat rather than nesting. A piece's own builders are also
reachable after a modifier through a `*Builder` trait (`LabelBuilder`, `ButtonBuilder`,
`ColumnBuilder`, `RowBuilder`) that `#[day::builder(..)]` generates from the inherent impl, with
its forwarding impl for `Decorated<P>`, so `label(…).padding(8.0).font(…)` resolves and there is
no "typed modifiers must come first" ordering rule. Toolkit and `day-tweak-*` extension traits
follow the same signature ([docs/tweaks.md](docs/tweaks.md), [docs/api-style.md](docs/api-style.md) "Typed builders and erasure").
`Decorate::modifier` is the one erasing modifier, because `Modifier` is defined over `AnyPiece`.
Modifiers fall into three classes ([docs/api-style.md](docs/api-style.md) "Modifier classes"):
identity (`id`, `id_of`) names the piece's own node wherever it sits in the chain;
wrapping modifiers (`padding`, `frame`, `background`, `grow`, `a11y`, …) each apply to the node
built so far, in call order; outer-layout facts (`grid_span`, `grid_align`) describe the piece to
its container and land on the outermost node whatever follows. `wrapper_id` names the outermost
wrapper deliberately. Two-way builders take `impl Binding<T>` (a `Signal<T>` still works) and
store an `AnyBinding<T>`, so a piece needs no type parameter per bound value.

**Constructors do not erase either.** A constructor returns its own concrete piece — `label()` →
`Label`, `column()` → `Column<C>`, `labeled()` → `Labeled<P>` — or, where the body must wait for
the build to read an ambient `environment` or a laid-out size, an `impl Piece` over `PieceFn<F>`
(`canvas`, `each`, `with_environment`). A deferred piece worth naming defers inside its own
`build` instead: `Labeled` reads the enclosing form's shared label column there and stays a plain
struct. `AnyPiece` appears only where a boundary needs ONE type — a stored `Rc<dyn Fn() ->
AnyPiece>` (nav destinations, `when` arms, window and preferences builders), a `Vec<AnyPiece>`
of differently typed children, or a build-time branch between two piece types that does not use
`Either<A, B>`. Erasure is the
caller's `.any()`, never the constructor's.

### §5.3 Built-in pieces (MVP set)

> [!NOTE]
> **Status: shipped and outgrown.** The design-era "MVP set" grew into the full vocabulary
> below, which reflects the prelude as it exists in day-pieces. Deltas from the original text:
> `stack_z` shipped as `zstack`; `piece_dyn` was never needed (structure is `when`/`each` plus
> the navigation containers); the gesture decorators shipped as `.on_tap`/`.on_drag` (context
> menus are declarative — `.context_menu(items)`, [docs/menus.md](docs/menus.md)). Three modifiers the design-era
> §5.2 text listed as `Decorate` members never shipped there: `disabled` is spelled `enabled` and
> was per-piece (`Button`, `Toggle`) because it needs a native control to gray out (since 2026-11
> `Decorate::enabled` disables any subtree, [docs/forms.md](docs/forms.md)), and `visible`
> and `on_key` did not exist at all — hide a subtree with `when`. `on_key` shipped later, as the
> focus-scoped key route in the modifier list below. `Decorate` did instead grow the
> transform family (`.opacity()`, `.rotation()`, `.scale()`, `.translation()`, `.transform()`) and
> `.animation()`. Per-subsystem detail lives in the docs/ files named in the subsystem index.
>
> **Refined 2026-10** ([docs/api-style.md](docs/api-style.md) rules 6–11): coupled
> configuration became one value with its own builder — `Search`/`SearchReveal`, `ContentList`,
> `Sections` on `nav`, `Reorder`/`Delete`/`ReorderVerdict` on `list`, `Move` on `tree` — in
> place of the `search_*`, `content_list_*`, `on_reorder`/`reorder_guard` method families; nav
> items are values (`item(..).icon(..).badge(..).page(..)`, `nav_items(reader, map)`,
> `Option<NavItem>`, tuples) and `.section(title, content)` takes its content; the structure
> idioms every app re-derived shipped as `keyed`, `switch`, `load`/`Loaded` and `adaptive`;
> `.card()` is the platform's grouped surface; `picker(binding, [(value, title)])` is typed by
> value (`picker_optional` for `Option<T>`); `Space` and `TextPreset` are the tokens; menu and
> toolbar `enabled`/`checked` take a constant or a reactive `bool`, `app_menu`/`dock_menu` are
> live and take a list or a closure, `context_menu` takes a list or a summon-time closure;
> `open_window(options, build)` reads key and kind from `WindowOptions` builders
> (`res::window_options()` is generated); `Command::new(id, label, action)`; `Shortcut::primary`;
> the `Insets` constructors. The vocabulary below is the current one.
>
> **Grown 2026-11.** The label's paragraph and decoration builders, `markdown`, the list's
> `follow_end`/`on_end_reached`/`visible_rows`/header/footer/empty/`scroll_to_row` with a
> `RowTarget`, the scroll view's preferences and observers, the pager's `progress`, the pointer
> vocabulary (`on_double_tap`, `on_long_press`, `on_pressed`, `on_touches`, `on_drag_along`,
> `hit_slop`, `interaction`), `enabled` on any piece, `.surface(..)` and inks for every color
> shipped on all eight toolkits. What each toolkit does natively, emulates or leaves out is in
> the "Toolkit support" tables of [docs/text.md](docs/text.md),
> [docs/text-runs.md](docs/text-runs.md), [docs/list.md](docs/list.md),
> [docs/scroll.md](docs/scroll.md), [docs/pager.md](docs/pager.md),
> [docs/gestures.md](docs/gestures.md), [docs/forms.md](docs/forms.md),
> [docs/surfaces.md](docs/surfaces.md) and [docs/color.md](docs/color.md). Tooltips, anchored
> popovers and toasts (`.tooltip`, `.popover`, `toast`) joined the vocabulary the same month on
> all eight toolkits and retired the tooltip tweak ([docs/dialogs.md](docs/dialogs.md#tooltips)).

`TabSet<K>` owns ordered document keys and selection. `document_tabs` keeps each document
resident across reorder and `.native(...)` presentation changes; `.on_close` separates a close
request from accepted removal. `.chrome` supplies shared `TabActions`, and `.layout` places that
chrome around the content. See [document tabs](docs/navigation.md#document-tabs).

```rust
// text & controls — two-way controls take `impl Binding<T>` (Signal<T>, or a projection):
label(text)                        // text: impl IntoText — value, Signal<String>, closure, or
                                   //   LocalizedText; styled via .font(Font::Headline) / .color(c)
    .monospace().runs(runs)        //   .runs()/.runs_from(TextBuilder): styled runs in ONE label,
                                   //   so it wraps, selects and reads as one (docs/text-runs.md)
    .markdown().on_link(f)         //   inline markdown parsed at RUN TIME — the case a macro
                                   //   cannot serve, since the string is a translation or typed
                                   //   (docs/text-runs.md); a link run reports through on_link
    .balanced()                                  // prefer even heading lines on Material
    .max_lines(n).truncation(Truncation::Middle)   // reactive; a duty on all eight (docs/text.md)
    .letter_spacing(0.05).line_height(1.4)         // multiples of the font size, reactive
    .underline(Decoration::wavy().color(c))        // whole-label decoration; .strikethrough(d)
    .small_caps().oldstyle_figures()               // font features, beside .tabular()
    .font_scale(s).max_text_scale(1.3)             // reactive scale; a cap on Dynamic Type growth
    .on_selection(f)                               // selectable + selection reports (Cap::LabelSelection)
link(text, url)                    // a Label whose whole text is a link, so every label builder
                                   //   applies → #route navigates in-app; other targets open in
                                   //   the default handler
markdown(text)                     // block Markdown as a self-sizing column of labels: headings,
    .code_accessory(|code| …)      //   lists, quotes, fenced code, rules; a streamed text re-parses
    .on_link(f).selectable_text()  //   only the block being written (docs/markdown-view.md)
open_link(target)                  // shared default for link(), markdown and TextBuilder links:
                                   //   strip a leading # and call navigate; otherwise open_url
button(text).action(f)             // .bordered() / .prominent() / .tint(color) / .selected(on)
                                   //   (docs/buttons.md)
    .destructive()                 //   the platform's destructive colors within the style
    .icon(res::vectors::play_fill.symbol())            // native symbol; reactive symbol sources are supported
    .icon_only()                   // hide the visible title, retain its accessible name
button(name).image(asset).icon_only().plain().icon_tint(ink).selected(saved) // asset can be reactive
                                   // reactive template, one native control and accessible title
button(name).content(artwork)      // Button::content measures the artwork, one native action
button(text).image(res::vectors::mark) // bundled image/vector instead of a symbol
menu_button(text, entries | || entries) // a native pull-down: the press opens the MenuEntry
    .icon(res::vectors::ellipsis.symbol()).icon_only()    //   list, built when it opens; button looks (.plain(),
                                       //   .enabled(e), …); docs/menus.md "Menu buttons"
toggle(on)                         // two-way bool; .enabled(e) on toggle, slider, text_field and
                                   //   picker too, constant or reactive (as on button)
    .style(ToggleStyle::Checkbox)  //   a check box, not a switch (docs/toggle.md "Styles")
slider(value).range(0.0..=100.0)   // two-way f64; .step(…)
text_field(text).placeholder(p).on_submit(f)   // two-way String; focus via .focused(…) (docs/focus.md)
text_field(text).outlined().leading_icon(icon).trailing_icon(icon)
                                               // decorative symbols or generated vectors
search_field(query).bar(active).back(title, f).on_submit(submit).trailing(avatar)
                                               // focus binding, persistent editor and app-owned results
text_field(text).plain()                      // omit the border inside an app-drawn surface
    .secure(s).read_only(r)                    // reactive: hidden characters, no edits (docs/textfield.md)
    .input_purpose(InputPurpose::Email)        // keyboard, capitalization, autofill
    .submit_label(SubmitLabel::Go).max_length(64)
    .select(trigger, move || typed.get_untracked()..)  // select chars (or place the caret)
                                               //   each time the Trigger fires, after the
                                               //   turn's text lands (docs/textfield.md)
    .on_key(f)                                 // with a handler, the field hands plain ↑ ↓ Esc
                                               //   to the app instead of acting on them
secure_field(text)                             // a password field: text_field + secure + Password purpose
text_area(text).min_lines(3).max_lines(8)      // two-way String, multi-line (docs/textarea.md)
    .editable(e).selectable(s).spellcheck(sc)  // reactive attrs; Cap::Text{Editable,Selectable,SpellCheck}
    .font(Font::Title3)                        // the text's semantic style (default Body)
picker(value, [(v, title), …])     // one-of-N typed by value (T: Clone + PartialEq), options fixed or
    .segmented()                   //   a derived closure; .menu()/.segmented()/.inline() (docs/picker.md)
picker_optional(opt_value, opts)   // Option<T>: None = nothing chosen
progress(fraction)   spinner()     // docs/progress.md
image(res::images::logo)           // typed resource constants (§18.5)
image(res::vectors::star_fill.symbol()).symbol_font(Font::Body).tint(SystemColor::Favorite)
                                   // inline system symbol, UIKit follows the semantic text style
image(res::vectors::person_crop_circle.symbol()) // prefer person.crop.circle on UIKit and AppKit
image(source).resizable().fill()   // Image::resizable takes proposed bounds, fill crops inside
image(bytes)   image(&bitmap)      // encoded bytes / a `day::decode_image` handle (docs/images.md);
                                   // a canvas draws the handle with `d.image(&bitmap, rect)`
vector(res::vectors::home)         // resource/vectors/ glyph + .tint(color) / .template() (docs/vectors.md)
divider()   divider().vertical()   spacer()   // a rule across a column, or down a row

// layout containers
column(children)   row(children)         // toolkit spacing between neighbors (§7.2)
column(children).spacing(8.0).align(HAlign::Leading)
row(children).spacing(8.0).align(VAlign::Center)
    .fit(RowFit::Wrap { run_spacing })   // what happens when the row outgrows its width
    .fit(RowFit::WrapColumns { run_spacing })     //   (docs/size-classes.md "Row fit
    .fit(RowFit::Scroll)                 //   policies"); Wrap is ragged, WrapColumns
adaptive(children).spacing(..)           //   uniform (a grow_w cell stretches it to the
                                         //   width); default Clip logs overflow in debug
lanes(children).lane_width(320.0)  // column lanes: as many as fit, children dealt into them
    .max_lanes(3).balanced()       //   during layout, so a resize moves the same children
                                   //   (docs/size-classes.md "Lanes")
x.grow(Dimension::Width.weight(2.0))  // a weighted share of spare space among growing
                                   //   siblings, in a row, a column and each line of a Wrap row
zstack(children)                   // overlay
grid((grid_row((…)), …)).spacing(8.0)   // SwiftUI-style eager grid (docs/grid.md): columns
                                   //   infer from cells; .grid_span(n)/.grid_align(a) per cell
scroll(child)                      // the platform's scroll view (docs/scroll.md)
    .hide_indicators().no_bounce() //   preferences a toolkit applies where it can
    .paging().snap_interval(292.0) //   Cap::ScrollSnap
    .keyboard_dismiss(mode).keyboard_taps(taps)   // Cap::ScrollKeyboardDismiss
    .content_padding(insets)       //   laid out by Day, scrolls with the content
    .scroll_state(memory)          //   ScrollState restores position and tracks edges and direction
    .scroll_offset(binding)        //   the tracked offset (Cap::ScrollOffset)
    .scroll_phase(binding)         //   Idle/Dragging/Coasting (Cap::ScrollPhases)
    .zoom(1.0..=4.0).zoom_scale(binding)          // Cap::ScrollZoom
    .scroll_target(binding)        //   a consumed command, animated
adaptive((label, control, result)) // a row that stacks on a compact width without rebuilding
    .spacing(Space::S).stack_at(c) //   its children (docs/size-classes.md)
form((section((…)).title(t), …)).inset() // platform page margins (docs/forms.md)
symbol_label(res::vectors::clock.symbol(), label(duration)) // aligned accessory and title
                                   //   UIKit separates the visible rows, including each keyed item
labeled(caption, control)          //   a settings row per platform (Cap::FormTrailing /
                                   //   Cap::FieldLabel); a field claims the label through
                                   //   RowLabel::offered().claim() (docs/forms.md "Rows by platform")
x.card()                           // the platform's grouped surface: its card corner and content inset
x.card_flush()                     //   the same surface with no inset, for full-width rows
x.padded()                             // toolkit content inset, resolved when the piece mounts
x.padding(Space::L).spacing(Space::S)  // tokens: Space::{XS,S,M,L,XL} beside raw points,
x.corner_radius(Radius::M)         //   Radius::{XS,S,M,L,XL}, Corner::CAPSULE beside raw points;
x.background(SystemColor::Surface) //   any Ink: Color, Ink::adaptive(light, dark), a role (docs/color.md)
cover(open_bool, |_| editor())     // a cover bound to a Signal<bool> (docs/cover.md)
label(t).preset(&TextPreset::material(MaterialType::TITLE_MEDIUM, Some(res::fonts::heading)))
label(t).preset(&CAPTION)          //   const CAPTION: TextPreset = TextPreset::new(Font::Caption).secondary()

// structure
when(cond_fn, build_fn)            // reactive conditional subtree
    .otherwise(build_fn)           //   optional else arm; without it, false builds nothing
keyed(key_fn, build_fn)            // one subtree per Option<K>: rebuilt when the key changes,
                                   //   None builds nothing (docs/state.md)
switch(selector_fn, arm_fn)        // one tracked read, one arm per value (a `match` inside)
load(resource, ready_fn)           // Loading/Ready/Failed as subtrees; ready gets a Loaded<T>
    .loading(f).failed(f)          //   whose .get() follows a refetch in place (docs/async.md)
each(items_fn, key_fn, build_fn)   // reactive keyed collection (§5.4)
test_host(content_fn)              // a test build's root: the content, or the case `day test`
                                   //   drives shown alone, built fresh (docs/testing.md)
collection(items(items_fn, key_fn), cell_fn) // Day-managed pool in a native scroller
list(items(items_fn, key_fn), row_fn) // native recycling list (§10, docs/list.md)
    .row_insets(Insets::ZERO)      // edge-to-edge item content, native minimum height
    .on_navigate(open)             // activation with native push affordance when available
    .row_background(color_for_slot) // reactive item fill, behind the native selection
                                   // label(title).separator_anchor() inside the custom body
    .scroll_state(memory)          //   restore the first visible key or clamp its old index
    .reorderable(Reorder::new(f).guard(g).enabled(e))  // a list reorders exactly when it carries one
    .deletable(Delete::new(f).label(t).guard(g))       // ReorderVerdict::{Allow,Deny,Retarget(i)}
    .multi_select().separators()/.no_separators()
    .follow_end(40.0)              // follow new rows while the end is within 40 pt
    .on_end_reached(400.0, f)      // once per approach: the moment to load more
    .visible_rows(binding)         // the visible items, a Range<usize> (Cap::ListViewport)
    .header(f).footer(f).empty(f)  // edge-to-edge content around or in place of the items
    .leading_row(f).trailing_row(f) // static controls with row margins, outside the item indices
    .content_padding(insets)
    .scroll_to_row(binding)        // a consumed command: an index, or a RowTarget with
                                   //   .align(RowAlign::…) and .instant()
    .selection(binding)            // a store list's selected key, two-way; reveals app writes
    .sections(key_fn, header_fn)   // section headers the platform pins (Cap::ListSections)
list_item(title)                   // a row's standard content, the platform's own row: NATIVE where
    .subtitle(t).detail(t)         //   Cap::ListItem says so (UIListContentView, a Material list
    .icon(vector).icon_tint(c)     //   item, an image-and-text table cell, a GTK row box), COMPOSED
    .checked(on)                   //   elsewhere; each part reactive, patched in place
                                   //   (docs/list.md "List items")
tree(source, row_fn)               // hierarchical tree (docs/tree.md): token-addressed rows,
    .movable(Move::new(f).guard(g))//   app-owned expansion, drag-to-reparent; sources are
                                   //   branches(items, key, parent) or store.tree(children_of);
                                   //   NATIVE where Cap::Tree says so (appkit/gtk/uikit/qt/xaml),
                                   //   COMPOSED onto list() everywhere else (web-dom, qt)

// navigation & presentation (docs/navigation.md, docs/cover.md, docs/dialogs.md, docs/menus.md, docs/files.md)
nav(section)                       // sidebar / tabs / segmented, per NavStyle
    .items((item(k, t).icon(i).badge(b).page(f), nav_items(reader, map), prefs.nav_item(k)))
                                   //   items are values: one, a tuple, an Option, a Vec, a
                                   //   data-driven block; .item(k, t, f) is the shorthand
    .section(title, content)       //   a header over any of the above; .section_id(id, t, c)
    .sections(Sections::restored(key).on_change(f))   // collapsible headings, one value
    .reorder_items(eligible, moved) // drag rows within runs (Cap::NavReorder); or
    .regroup_items(drag, dropped)  //   across headers: NavDrag per row, NavDrop { moved,
                                   //   section, before } back; the later of the two wins
    .searchable(Search::new(q).prompt(p).reveal(SearchReveal::OnPull))   // docs/search.md
    .refreshable(busy, refresh)    //   native UIKit/Android sidebar pull; app-owned busy state
    .content_list(ContentList::new(build)   // the Mail shape's middle column (2026-08): a
        .width(w)                  //   resident Pane::List page — a real contentList split item
        .only_for(pred)            //   on appkit, the uikit triple-column supplementary column,
        .detail_visible(sig)       //   composed beside the detail elsewhere (Cap::NavContentList);
        .detail_title(text))       //   only_for collapses it per destination, detail_visible
                                   //   gates the compact push flow two-way (detail_for(sel) gates
                                   //   it on an Option selection), detail_title names the detail
                                   //   layer's bar, live
    .no_sidebar_toggle()           //   drop the platform's show/hide-sidebar affordance
    .group(content)                //   a section with no heading; item(k, t).divider() in a mapper
    .home(key)                     //   the destination opened when no link or restore decides;
                                   //   back returns here under Cap::NavDrawer (docs/navigation.md)
list_detail(selection, list, detail) // stack or split from the same optional selection
    .empty(preview).list_width(w)  //   preview in a split, no implicit push in a stack
    .split_when(condition)         //   choose the layout from a reactive condition
    .page_style(style)             //   PageStyle for the root (None) or a destination (Some(key))
nav_stack(path, root)              // push/pop navigation bound to a Vec<Route> signal
    .page_style(style)             //   content_only, title_mode and background at page creation
    .on_back(guard)                //   a page's own back policy: Proceed / Handled + proceed()
piece.on_system_back(enabled, f)   // app-level back (Compose's BackHandler): the back no cover
                                   //   or pushed page takes; Android/HarmonyOS system back,
                                   //   nav_back(), dayscript nav_back. Topmost cover, then the
                                   //   deepest in the piece tree, then the newest wins; armed
                                   //   as its enabled or tab selection changes (docs/navigation.md)
page.searchable(Search::new(q).on_submit(f).available(v))   // a nav_stack page's own field:
                                   //   day::search on the page's chrome, drawn where the platform
                                   //   puts a page's search (docs/search.md "Page search")
cover(open, build)                 // fullscreen modal surface bound to a Signal<Option<Route>>
inspector(visible, content, panel) // trailing properties pane bound to a Binding<bool>; native
                                   //   split where Cap::Inspector is Native, composed pane +
                                   //   compact-width sheet elsewhere (docs/inspector.md);
                                   //   hidden composed panes and compact sheets leave content at full width;
                                   //   .edge(PaneEdge::Leading) makes it a leading utility
                                   //   pane (a layer panel, docs/tree.md)
split(first, second)               // two panes and the divider the user drags (docs/split.md):
    .axis(SplitAxis::Vertical)     //   side by side or stacked, live from a signal or closure;
    .fraction(share)               //   the first pane's share two-way; the toolkit's own
                                   //   splitter where Cap::Split is Native, Day's layout and
                                   //   a drawn, dragged divider elsewhere
nav_link(…)   navigate_to(…)   current_route()   route_param(…)
alert(…)   confirm(…)   prompt(…)   open_file(…)   open_files(…)   open_folder(…)   save_file(…)
x.tooltip(text)   x.popover(open, build)   toast(text)   // contextual feedback (docs/dialogs.md)
app_menu(entries | derive_fn)   dock_menu(…)   // live: titles, enabled, checked re-read
menu_item(t).enabled(e).checked(c)   sub_menu(t, …)   menu_role(…)   menu_separator()
open_window(res::window_options().key(k).kind(WindowKind::X).size(w, h), build)
Command::new(id, title, action).enabled(e)   // one value for button/menu/toolbar (docs/commands.md)

// drawing (§11, docs/shapes.md)
canvas(draw_fn)
    .renderer(CanvasRenderer::Gpu)                // or Cpu; a request (docs/canvas.md "Choosing a renderer")
    d.text(s, at, TextStyle { size, color, anchor, font })   // one line, in a CanvasFont (docs/fonts.md)
font_families()   measure_text(s, size, &font)    // the platform font list (Cap::FontList), text metrics
Drawing::record(size, draw_fn)                    // the same draw fn, recorded once for export
    .to_bitmap(scale) / .to_png(scale) / .to_pdf()  // the toolkit's own painter (docs/canvas.md)
PdfDocument::new().title(t).page(drawing).render()  canvas_exports()   // Cap::CanvasBitmap / CanvasPdf
announce(text)    announce_urgent(text)           // speak through the screen reader (Cap::Announce, docs/accessibility.md)
rectangle()  rounded_rectangle(r)  circle()  capsule()  ellipse()  arc(start, sweep)
line(a, b)  polygon(points)        // unit-point kinds over the existing Line/Polygon ops
    .fill(paint) / .stroke(ink, w)                // one fill vocabulary: any Paint (docs/color.md)
    .rotation(angle) / .scale(s) / .translation(x, y) / .inset(v)   // reactive; a view's names
    .at(fx, fy, fw, fh)            // fractional sub-rect placement (glyph composition)
shape_group(shapes)  shape_group_fn(size_fn)      // many shapes, ONE canvas leaf (§3.6 there)

// app state (§4.3, docs/state.md): the ambient environment, and the per-window /
// app-wide state idiom over it
with_environment(value, build_fn)   environment::<T>()
focused_environment::<T>()          app_environment::<T>(make)
trait Ambient { create; scoped(content); app(); ambient(); try_ambient(); focused() }
```

Link activation is shared in `day-pieces::open_link`: `#route` delegates to the existing
navigation registry, including paths, percent escapes and query parameters; `#` alone pops to
root. Unknown routes stay in-app and do nothing. URLs with fragments remain external unless
the target begins with `#`. Markdown and `TextBuilder` labels use the same default; their
`.on_link()` override receives the original target and can call `open_link` to delegate.
Reactive markdown updates replace text and runs together while retaining the activation handler.
Inline activation still depends on the backend's `Cap::TextLinks` support
([docs/text-runs.md](docs/text-runs.md)); standalone `link()` uses its ordinary tap handler.
The starter handles desktop `#settings` with `open_preferences`, because its Settings surface
is a separate window. On mobile it uses the registered navigation route. Regression coverage
lives in the link tests in [mock_e2e.rs](crates/day-pieces/tests/mock_e2e.rs), including bold
markdown links, reactive targets, handler overrides, external URL fragments, and route paths.
Absolute route activation also feeds remaining segments to already-mounted destination stacks
when switching tabs; those surfaces do not re-register on selection. Resident-page route gates
read the selection signal directly, so the newly selected page can receive its nested route
within the same event batch, before its native presentation updates.
Newly mounted navigation surfaces also reset their remembered path before consuming pending
absolute-route segments. Reopening a Settings cover at `settings/general` therefore replaces
its previous group rather than appending General above it; a bare `settings` reopen retains
that group. The `absolute_route_replaces_remembered_path_in_newly_mounted_stack` regression
in [mock_e2e.rs](crates/day-pieces/tests/mock_e2e.rs) covers replacement, preservation on a
bare reopen, and returning to the root with one Back action on every toolkit.

`reserving(sample)` accepts `IntoText`, including localized messages and reactive samples. It
builds the visible content first, finds its label through single-child wrappers, and measures a
hidden sample using that label's final `FontSpec` from `NodeProbe`. Multi-child/nonlabel content
falls back to Body; inline runs and padding are not copied. `ReserveLayout` takes children in
`[content, sample]` order, measures their maximum size, forwards the content baseline, and places
the sample at zero size. The sample is transparent, decorative, and accessibility-hidden. Text
updates invalidate measurement without rebuilding content. Regression tests in
`day-pieces/tests/api_refinements.rs` check font parity, hidden samples, identity and live updates;
the `text-reservation` conformance case checks native measured sizes.

WinUI's native frame probe reads `UIElement.ActualSize` before transforming its bounds into the
content canvas. `TextBlock.ActualWidth` and `ActualHeight` report the text extent rather than
the arranged control's size, so they cannot verify a label's reserved or explicitly framed space.
The probe still reads native layout geometry; it does not substitute Day's expected frame.

`min_height` mirrors `min_width`: it floors the offered and measured height, preserves the
width, and permits overflow rather than silently violating its minimum. Its baseline uses
the size assigned to the child. A conflicting outer maximum caps the proposal but does not
cancel an inner minimum.

`width`, `height`, and `frame` accept `IntoReactive<f64>` sources. `ReactiveFrameLayout` holds
sanitized values in a `Cell`; scoped seeded bindings update those values and invalidate
measurement without remounting native children. Negative/non-finite extents become zero.
A constant two-axis frame remains a boundary; reactive frames are not boundaries, so size
changes invalidate ancestors and reposition siblings. Layout never reads signals while the
tree is borrowed. Bindings are disposed with the wrapper's scope. Regression coverage lives
in `reactive_frame_*`, `reactive_size_bindings_*`, and `minimum_height_*` mock tests.

`day::resolve(ink)` and `day::palette()` read a cached reactive app-wide `Palette` (every
`SystemColor` role); views never need them, since every color parameter takes the `Ink` itself
([docs/color.md](docs/color.md)). The toolkit supplies
colors through `Toolkit::system_color`; its default is a fixed light/dark fallback. Tree
installation seeds the palette outside draw callbacks and refreshes it on remount. Appearance
notifications refresh colors even when dark mode is unchanged. AppKit resolves NSColors in
the app's effective appearance and watches system-color changes; UIKit resolves its semantic
colors against the app's light/dark style; Material resolves the theme's Material 3 roles
(`colorPrimary`, `colorOnSurface`, `colorOnSurfaceVariant`, `colorSurface` (the window and the
status bar behind it), `colorSurfaceContainer`); DOM resolves Day CSS variables to sRGB. Other
backends use the documented fallback. Per-window appearance, control-specific tints, and
UIKit contrast traits are not included. An app's own accent is `Day.toml [app] tint`
([docs/color.md](docs/color.md#the-app-tint)): `day build` generates it into the themes that
are build products (a Material 3 color scheme in the Android host, the asset catalog's global
accent color for UIKit and AppKit, the accent variables of the web stylesheet) and exports it as
`DAY_APP_TINT`, which `day_core::app_tint()` reads and the GTK, Qt, WinUI and ArkUI backends
apply to their theme at startup; `SystemColor::Accent` then answers with it on every toolkit. The existing semantic native text/surface APIs remain
unchanged. See [styling](website/src/content/docs/styling.md#platform-colors-for-custom-artwork).

Sizing and placement have separate modifiers. `Dimension::{Width, Height, Both}` selects
expansion through `.grow(dimension)`; `Axis` still describes one direction. The previous
zero-argument `.grow()` becomes `.grow(Dimension::Both)`. `.grow_w()` and `.grow_h()` are
deprecated migration shims. There are no `center`, `leading`, or `trailing` aliases.

`.aligned(alignment)` creates a single-child `AlignmentLayout` with default `Flex` and
`Boundary::No`. It measures the child with the available proposal and reports that size.
Placement measures again for the assigned bounds and offsets the child within nonnegative
free space. It preserves intrinsic size, overflow, and the child's baseline plus its vertical
offset. `LayoutOps::place_child` performs the existing RTL mirror. The wrapper adds no native
view, focus stop, or accessibility role. A greedy child still fills its proposal; alignment
cannot make it intrinsic-sized. Unbounded measurement reports the child’s natural size. Scroll placement still grants at least
the viewport size, so a growing child can use that space during placement.

Modifiers wrap in call order: `button(...).aligned(Alignment::Center).grow(Dimension::Width)`
centers a natural-width button inside an expanding wrapper. Reversing those modifiers aligns
an already expanded child. Fixed frames, padding, and backgrounds retain the same order rules.
`.id` identifies the underlying piece; `.wrapper_id` identifies an outer layout box when needed.
Repeated alignment modifiers nest rather than replacing one another. Container `.align` and
text alignment retain their existing meanings. See the alignment regressions in
[tests/mock_e2e.rs](crates/day-pieces/tests/mock_e2e.rs).
The `aligned-intrinsic-frame` conformance case checks the child's position relative to an
explicitly sized native container. Both Day and native geometry remain checked, without
assuming that mobile safe-area content begins at the window's origin.

The **`Decorate`** extension trait carries the universal modifiers: `.id(id!(name))` / `.id(id!(family, key))`,
`.padding()`, `.frame()` / `.width()` / `.height()`, `.max_width()` / `.max_height()` /
`.min_width()` (caps that let content shrink to a smaller screen), `.aspect_ratio()`,
`.grow(Dimension::Width)` (or `Height` / `Both`), `.aligned(Alignment::…)`, `.background()`,
`.corner_radius()`, `.surface(Surface)` (any `Paint` fill, per-corner rounding, border
over the content and shadow on one native view, with `.border()` / `.shadow()` for the square
case; [docs/surfaces.md](docs/surfaces.md)). Every modifier that can change takes a constant, a
signal or a closure (`IntoReactive`): `.background`, `.corner_radius` (points, a `Radius` token,
or a frame-relative `Corner`), `.border`, `.shadow`, `.surface`, `.padding` (so
`.padding(move || day::safe_area())` follows a rotation), the size limits and `.aspect_ratio`;
a constant costs nothing after realize. `.rotation` takes an `Angle`, the one angle type of
`Affine`, `Transform`, arcs, conic gradients and `on_rotate`, `.overlay()` / `.overlay_aligned()`, `.grid_span()` / `.grid_align()`
([docs/grid.md](docs/grid.md); inert outside a grid), `.a11y()`, `.on_tap()` / `.on_drag()` /
`.on_pinch()` / `.on_pan()` / `.on_rotate()` (the continuous zoom/scroll/turn gestures, [docs/canvas.md](docs/canvas.md)),
`.on_double_tap()` / `.on_double_tap_at()` / `.on_long_press()` / `.on_pressed()` / `.on_touches()` /
`.on_drag_along(axis, f)` / `.hit_slop()` (the rest of the pointer vocabulary: `Drag` and `Pan`
carry a velocity, a drag can keep to one axis inside a scroll view, and a piece can take input
beyond its bounds — [docs/gestures.md](docs/gestures.md)), `.interaction(InteractionState)`
(tracked hovered / pressed / focused state for reactive modifiers to read), `.enabled()` (a
constant or a reactive source; disables the whole subtree — [docs/forms.md](docs/forms.md)
"Disabling a group"), `.drag_source()` / `.drop_target(DropTarget)` / `.on_files_dropped()`
([docs/drag-and-drop.md](docs/drag-and-drop.md)), `.focused()`,
`.on_key()` / `.on_key_up()` (the non-text keys as a typed `Key` with `Modifiers` and a phase,
delivered only while THIS piece has focus — [docs/menus.md](docs/menus.md) "Keys"),
`.keyboard()` (a canvas takes the whole keyboard while focused: every key, the text a press
typed kept apart from the key's name, and the soft keyboard on a phone — "The full route" in
[docs/menus.md](docs/menus.md)),
`.focusable()` (opt a composed container into the focus system — the canvas contract behind
`Toolkit::set_focusable`, [docs/focus.md](docs/focus.md); `Cap::Focusable` says where it is honored),
`.selectable()` (make text user-selectable — routed to `Toolkit::set_selectable`, [docs/text.md](docs/text.md)),
`.layout_direction()` (one reading direction for the piece's subtree: day-core mirrors its
placement per node and tells each widget through `Toolkit::set_layout_direction`,
[docs/localization.md](docs/localization.md) "Direction of a subtree"),
`.cursor()` (the pointer's shape over the piece, a constant or a reactive source — routed to
`Toolkit::set_cursor` with `Cap::Cursor` saying how faithfully; [docs/cursor.md](docs/cursor.md)),
`.window_drag_region()` (the piece moves its window when dragged, like a title bar — routed to
`Toolkit::set_drag_region`, `Cap::DragRegion`; [docs/window-chrome.md](docs/window-chrome.md)),
`.tooltip(text)` (reactive hover or touch help), `.popover(open, content)` (an anchored panel controlled by a boolean binding),
`.context_menu()`, `.toolbar()` (declare toolbar items on the chrome this piece sits under —
one item, a list, or a closure that derives one, [docs/toolbars.md](docs/toolbars.md)),
`.defers_system_gestures()` / `.interactive_dismiss_disabled()` / `.status_bar_hidden()` (a
constant or a reactive source; routed to `Toolkit::set_status_bar_hidden`)
([docs/cover.md](docs/cover.md)), `.tweak()` / `.native_ref()` ([docs/tweaks.md](docs/tweaks.md)), `.modifier(impl Modifier)`,
and `.any()`.

Call `toast(text)` from a UI action for a transient message in the current window. See
[contextual feedback](docs/dialogs.md#tooltips) for all three presentations.

Beyond the vocabulary above, day-pieces also ships `combo_box`, `search_field`, `async_image`,
`color_picker` ([docs/colorpicker.md](docs/colorpicker.md)) and `stepper` (a numeric field with
increment/decrement arrows, [docs/stepper.md](docs/stepper.md)). Optional widgets are ordinary
crates: in this workspace `day-piece-settings`, `day-piece-text-editor` and `day-piece-swiftui`
(hosted SwiftUI views, [docs/swiftui.md](docs/swiftui.md)); in their own repositories the web
view, media, map, Lottie, camera and charts pieces. Headless services are the in-tree
`crates/day-part-*` crates (device identity and battery (`day-part-device::{info,battery}`),
connectivity, sensors, clipboard, preferences, haptics, sound, wakelock, http, filesystem,
keychain, biometrics, location, local notifications, permissions, downloads) and external parts
such as auth, push and Bluetooth. [§15](#15-extensibility-pieces-parts-and-tweaks) has the extension model.

On Android a settings choice row opens a native single-choice dialog. Its DayScript
ID reports the zero-based selected index on creation and whenever the preference changes,
so `assert_value` can verify both a saved choice and a subsequent `select`.

A page can put optional content in `disclosure_group(title, || content)`. It starts
collapsed, or takes a two-way boolean binding with `.expanded(binding)`. Opening
builds the body in a child scope. Closing disposes it and releases its layout space.
Store drafts and other values that should survive closing in the enclosing scope.
The group's ID addresses its header for scripted activation. AppKit places its native
push-disclosure button after a clickable caption, with the system down/up states. For sibling sections,
`.grouped()` places an AppKit disclosure triangle before the caption.
UIKit renders a full-width settings row with an independently laid-out title and
trailing SF Symbol. One chevron rotates in place, mirrors its closed direction in RTL,
and respects Reduce Motion. The row reports expanded state to VoiceOver on iOS 18
and later. GTK and WinUI host the body inside their native expanders. Qt uses a
flat checkable tool button whose arrow follows the widget’s reading direction.
HTML uses a summary inside details. Material uses a text button with a
toolkit-owned trailing chevron. TalkBack actions and expanded state are applied
independently of the button’s content. UIKit and Material report emulated support
because their standalone disclosure headers are composed from native buttons.
ArkUI, legacy XAML and mock use the shared button composition. GTK reports the
settled expander property after native activation. Binding-driven patches do
not echo as new user input. See [disclosure groups](docs/disclosure.md).

The native stepper accepts committed values only from its `stepper:value` custom event
(or the legacy bridge's empty tag) and `TextChanged`/`ValueCommitted`. Synthetic typing
sends `day:synthesized-text` before `TextChanged`; the paint notification must not commit
the binding a second time, or one inspector edit creates two undo units. The native and
composed paths are covered by `day-pieces`'s `scripted_typing_commits_once_in_both_idioms`
regression test; see [docs/stepper.md](docs/stepper.md).
The stepper's `.id()` names its interactive field in both idioms, wherever it sits in the chain.
Both idioms are tested using the public `.id()` API, including range clamping and the
preview/commit boundary.

`Stepper::format_with(display, parse)` adds application-defined display text and committed-input
parsing. The formatter accepts `Into<String>` results, including generated Fluent messages,
and runs inside the text field's tracked read so locale dependencies refresh the display.
The parser returns `Option<f64>`; rejected or non-finite results do not write the binding,
while finite results clamp to its range. Typing remains uncommitted until Return or focus loss.
The field restores canonical text on either event even when the number did not change.
Custom formatting always uses the composed control, overriding idiom and decimal settings;
native numeric stepper renderers have no application formatter/parser callback contract.
Numeric events and arrow increments retain the binding's units. The `formatted_*` stepper
tests cover rejected edits, commit counts, range clamping, reactive formatter dependencies,
and numeric events. `Stepper::format(NumberFormat)` uses day-localization's shared decimal/
percent format. `number_field` uses the same committed-input binding without step buttons.
Both preserve drafts until commit, reject malformed/non-finite input and clamp valid values.
`StepperBuilder` and `NumberFieldBuilder` forward numeric builders through `Decorated`, so layout
modifiers may precede numeric configuration. The composed stepper records its editable field as
its element target: a later `.id(...)` addresses that field while `.wrapper_id(...)` addresses the
layout wrapper. `number_field` forwards placeholder, reactive enabled/read-only state, input
purpose, submit label, and submit callback to its native text field. The callback runs after the
numeric commit and canonical text restoration; focus-loss commits do not invoke it.
Locale/value changes refresh the display even during editing. `NumberFormat` derives digits,
separators and grouping from the existing ICU formatter, validates grouped input against that
locale, accepts ASCII digits and percent notation, and exposes tracked and explicit-locale
format/parse methods. Fraction precision affects display only; currency and exponent parsing
are outside this API. See [docs/localization.md](docs/localization.md#editable-numbers).

Example — the shipped composition idiom (from the showcase's Controls page; the live app is the
complete reference, [Appendix A](#appendix-a--the-showcase-app-end-to-end)):

```rust
fn basics_section() -> impl Piece {
    let name = Signal::new(String::new());
    let volume = Signal::new(40.0f64);
    let subscribed = Signal::new(false);

    section((
        text_field(name)
            .placeholder(res::str::name_placeholder())
            .id(id!(name_field)),
        when(
            move || !name.with(|s| s.is_empty()),
            move || label(res::str::greeting(name)).id(id!(greeting_label)),
        ),
        labeled(
            res::str::volume_label(),
            row((
                slider(volume).range(0.0..=100.0).id(id!(volume_slider)),
                label(move || format!("{:.0}", volume.get())).id(id!(volume_value)),
            ))
            .spacing(8.0),
        ),
        labeled(res::str::subscribe_label(), toggle(subscribed).id(id!(subscribe_toggle))),
    ))
    .title(res::str::controls_basics())
}
```

Button activation uses `.action(...)`, which handles native `Event::Pressed` and gates the
callback on enabled state. Generic `.on_tap(...)` handles `Event::Tap` from an additional
gesture recognizer; it is not a substitute for the native control action. In particular,
AppKit's click recognizer delays primary mouse events by default and can interfere with
button highlighting; UIKit also attaches a separate tap recognizer. Apps should use
`.action(...)` on buttons, including decorated buttons, to retain native activation behavior.
The shared tree logs a warning when enabling a `Tap` on a native `BUTTON`, after resolving
single-child layout wrappers. This catches both `.on_tap(...)` and `.on_tap_at(...)` on every
toolkit without changing existing event routing. The button gesture diagnostic regression
in `crates/day-pieces/tests/button_gesture_warning.rs` covers direct and wrapped buttons,
ordinary label gestures, and the native action path.

`Button::plain()` and its decorated builder request `ButtonStyleSpec::Plain`, a native
borderless action style for toolbars and list accessories. AppKit removes the bezel,
UIKit retains the plain system button, Material supplies text-button state colors and
compact horizontal insets, and GTK uses its flat style. Other backends may retain their
automatic native appearance (see [buttons](docs/buttons.md)). Styling never replaces the
native button or its activation path. Android retains the original foreground/icon colors
alongside background and metrics so a later style patch restores all state lists.

[Custom button content](docs/buttons.md#custom-content) keeps a single native action.
`Button::content` measures the visual child and gives an empty plain button the same
bounds. `ButtonProps::custom_content` identifies that overlay. GTK and WinUI clear native
hover and press fills because the artwork dims on press. The DOM drops the overlay's insets
and preserves them on ordinary plain buttons. Qt uses a flat button. The hidden visual
subtree contributes no second accessibility name. The outer element forwards its ID,
accessibility properties and interaction state to the button. The same forwarding rule
targets a composed disclosure's header and a composed stepper's field.
The button's name and accessible selection follow the bindings,
while the artwork owns the selected appearance. This prevents UIKit from painting an opaque
selected configuration over the artwork. Use sibling controls for independent actions.

`Inspector::not_scrollable()` omits its automatic scrolling wrapper in native panes,
composed panes, and compact sheets. Panels owning a recycling list receive the finite
viewport directly; the default remains scrollable for existing property forms. See
[inspector](docs/inspector.md).

The `has_tree()` presence probe treats a borrowed tree as installed. Native resize and
layout callbacks may query it while a toolkit call holds the tree; probing must not
reborrow or panic. The native-button mock regression exercises the nested probe.

Android RecyclerView may request a row while DayFixed measures it inside Day's layout
borrow. The adapter defers that bind to the next UI turn, retaining its JNI cell reference
and checking list lifetime and the row token before retrying. Otherwise RecyclerView can
cache an empty holder indefinitely on the first presentation of a modal library. The
Skipjack `dayscript/library.yaml` first-open flow exercises this path without warming up
another list or forcing a search reload first.

Android runs Day's layout inside its own layout pass whenever a root, a navigation page or a
cover takes its size, and `DayFixed` places each view itself there. A view that asks for a
layout while Day measures it in that pass (a Material button group gives its buttons new
margins as it measures) marks the containers above it that Day has already placed, and Android
runs no second pass for them, because the view that asked has been laid out by the end. A
marked container passes no later request on, so nothing placed in it afterwards was laid out:
a list rebuilt in a sheet kept a zero frame and its rows drew nothing. `DayFixed` notes each
container marked during a pass and, once the pass is over, asks again from above the ones
still marked. `crates/day-toolkit-material/tests/android/FixedLayoutInstrumentation.java`
exercises it natively.

AppKit shares one application-menu builder between startup defaults and reactive custom bars.
It supplies About, optional Settings, native Services, Hide App (⌘H), Hide Others (⌥⌘H),
Show All, and Quit. Hide targets `NSApplication`, so it hides the app without closing windows
or stopping a status monitor. About/Preferences/Quit roles move recursively from the model
into the leading application menu; first declaration wins, callbacks and shortcuts survive,
and empty submenus and dangling separators disappear. App menus start at File rather than
repeating the app name. Generated private catalog accessors localize this AppKit-only chrome.
See [menus](docs/menus.md) and `crates/day-toolkit-appkit/tests/native_main_menu.rs` for native
startup/replacement, selector, shortcut, Services, and role-relocation coverage.

AppKit installs a process-local Escape event monitor with the app menu. An enabled, explicitly
registered menu key equivalent is offered Escape before the text field editor's cancellation
handling; native modal windows and sheets keep their own cancellation behavior. The monitor
reads the current native menu after reactive replacements, consumes only matched accelerators,
and is removed when the backend drops. This lets a browser's Escape-to-Stop command work
while its address field retains focus.

Qt's fallback application Quit shortcut belongs only to the primary window. Secondary
windows do not register competing application shortcuts or replace the primary action. A
`QPointer` guards that action through deferred window destruction, so reactive menu installs
can safely transfer the Quit shortcut to a declared menu role after a secondary window closes.
The native `qt-menu-lifetime` regression exercises disposal before rebuilding the menu.

Native URL sharing is an imperative toolkit operation (`share_support` / `share`), exposed
to apps as day-pieces' `Share` builder (`Share::url(…).title(…).action(…).anchor(…).present()`).
Invoke it directly from user activation; `true` means that a chooser started, not that a
target received data. A request may carry the app's own actions (`ShareSpec::actions`,
`Cap::ShareActions`): day-core registers each handler as a menu action, and the toolkit reports
a choice as `Event::MenuAction` once the chooser has closed; the next chooser retires the
previous one's ids. AppKit adds an `NSSharingService` per action from the
`NSSharingServicePicker`'s delegate, UIKit a `UIActivity` subclass per action (it finishes at
once, and the sheet's `completionWithItemsHandler`, called after dismissal, reports the choice),
Android 14+ a `ChooserAction` whose `PendingIntent` reaches a not-exported receiver; other
toolkits leave the actions out. The duty receives the anchor
control's handle, which the AppKit picker and UIKit's iPad popover point at. AppKit and macOS
GTK use `NSSharingServicePicker`, retained by the backend until replacement/teardown; macOS Qt
uses an Objective-C++ picker. UIKit presents `UIActivityViewController` from the current
controller. Android launches an `ACTION_SEND` chooser.
The two Windows targets share a DataTransferManager adapter; its previous DataRequested registration
is removed before a new payload is installed. Missing active windows and missing event arguments
return explicit `E_HANDLE` / `E_POINTER` errors; neither condition reads stale thread error state. Web Share checks user activation and suppresses
cancellation rejection. Desktop Linux and the OpenHarmony SDK report Unsupported because
there is no universal share chooser in those SDKs. Applications own any visibly labeled
fallback. See [docs/sharing.md](docs/sharing.md).

Buttons remain native controls when displaying icons. `ButtonProps` carries an optional
`Icon` and an `icon_only` flag. UIKit clears the legacy UIButton state title before
installing configured content, so an empty icon-only title cannot fall back to the previous
visible label. The localized title remains the accessibility label; style changes reapply
stored button content. Icon buttons send `ButtonPatch::Content` when their title or
symbol changes; the binding is seeded from the realized content, so mounting does not trigger
an extra update. Plain buttons retain `ButtonPatch::Title`. Toolkits use the title as the
accessible name and add automatic tooltips only when it is hidden. The existing toolbar
resource loaders resolve symbols and bundled images; no additional build metadata is needed.
See [docs/buttons.md](docs/buttons.md) for platform behavior and backend implementation notes.

UIKit lowers a principal toolbar label to a native `UILabel` in `UINavigationItem.titleView`;
a plain label bar item has no `customView` and cannot fill that slot. Removing the contribution
clears `titleView` so the native page title returns. This follows the existing toolbar scope
lifetime and is exercised by Stanza Redux’s mobile catalog navigation tests. See
[toolbars](docs/toolbars.md).

### §5.4 Keyed collections: `each`

> [!IMPORTANT]
> **Status: shipped with deltas.** The unified `ItemSlot` contract is real (`ItemSlot<T, K>`:
> tracked `get()`/`with()`, `field()` projections, `key()`; keyed diff with per-key scopes,
> slot writes for surviving keys, debug key-uniqueness assertion), and `each` and `list` share
> it as designed. The `slot.rw(get, set)` two-way projection and the `.on_edit` write-back hook
> were **not implemented**, and day-model superseded them (2026-08, [docs/model.md](docs/model.md)):
> `each`/`list` take a **`RowSource`** — plain data wrapped as `items(closure, key_of)`, or a
> day-model store passed directly (`store.rows(projection)` for display order) — and a store
> source's rows receive a **`ModelSlot`**, itself a day-model `Source`, so `slot.done()` binds
> two-way and follows the row across recycling. The sample below is the shipped shape; plain
> collections keep `ItemSlot` with one-way `item.field()` projections.

**Resolved (DP-16: unified).** `each` and the native-recycling `list` ([§10](#10-native-list-integration)) share **one item
contract**: the builder receives an **`ItemSlot<T>`**, never the item by value. The same row
function serves both, so moving a collection from `each` to `list` is a one-word change.

```rust
#[derive(Observable, Clone, Default, PartialEq)]
struct Todo { #[obs(key)] id: u64, title: String, done: bool }

let todos: Store<Keyed<Todo>> = Store::new(Keyed::default());   // per-property (docs/model.md)

column((
    each(todos, move |item: ModelSlot<Todo>| {
        row((
            toggle(item.done()),                       // two-way: a day-model Field IS a Binding (§5.3)
            label(move || item.title().read()),        // wakes only for THIS row's `title`
            spacer(),
            button(icon("close"))
                .action(move || { todos.remove(item.key()); })
                .a11y(|a| a.label(res::str::todo_remove()))
                .id(id!(todo_remove, item.key())),  // stable per-item id (§5.5)
        )).spacing(6.0)
    }),
))
// The store's SHAPE is the tracked row set: a field edit re-runs no items closure and rebuilds
// no rows — only the one control bound to the edited field patches. Plain data reads
// `each(items(closure, key_of), row)` instead.
```

Semantics (identical for `list`):

- `each` re-runs only its *items* closure when the source changes, then performs a **keyed diff**
  (order + set; longest-increasing-subsequence move minimization, as floem's `dyn_stack` does).
  Only inserted/removed/moved keys touch native children; **surviving keys are not rebuilt** —
  their slot receives the new value in place.
- `ItemSlot<T>` is `Copy`. `slot.get()` is a tracked read of the whole item; `slot.field(f)` is a
  per-field memoized projection (`V: PartialEq` — its bindings re-run only when *that field's*
  value actually changed); `slot.key()` is the key. Slot writes on surviving keys are
  unconditional; the field projections are the equality gate (no `T: PartialEq` bound on items,
  no specialization).
- Value changes therefore **propagate automatically**: mutate the source
  (`todos.update(…)`) and every affected row updates fine-grained — the silent-staleness hole of
  a captured-by-value item cannot exist.
- Two-way controls bind through a day-model field accessor
  (`toggle(todos.elem(slot.key()).done())`, [docs/model.md](docs/model.md)): the write lands in the store,
  the change log carries it, and every reader — this row's control included — follows from the
  store's own notification. The designed `slot.rw(get, set)` + `.on_edit(key, &T)` write-back
  protocol was never needed and did not ship.
- Debug builds **assert key uniqueness** per diff, panicking with the duplicate key and `each`'s
  creation site (floem's `dyn_stack` corrupts silently on duplicates).
- Reactive *structure* inside a row still uses `when`/`piece_dyn` — deriving structure from
  `slot.get()` in plain Rust freezes at first bind (the [§10.1](#101-api--the-shared-itemslot-contract-unified-with-each--dp-16-resolved) trap; same rule here, same lint).
- The keyed model-layer container that shipped is day-model's `Store<Keyed<T>>`
  ([docs/model.md](docs/model.md)) — the design-era `Store<K, T>`/`each_store` adapter pair never did
  ([§4.3](#43-scopes-and-disposal)). Items whose `T` carries `Signal` handles remain legal, and plain data + slots
  stays the blessed default for view-local collections.

### §5.5 Node identity, ids, and the element index

Every realized node has a `NodeId` (slotmap key). Application-owned element identities are
**declared values**, never freeform string setters:

```rust
button(res::str::save()).id(id!(account::save))
row(content).id_of(move || id!(query_row, slot.item().key()))
```

`id!` accepts exact ASCII snake_case identifier segments, optionally namespaced with `::`,
and returns `ElementId`. Const validation rejects keywords, raw identifiers, uppercase,
Unicode, and leading/trailing/doubled underscores. The macro stringifies each segment
separately; there is no snake/kebab case conversion. `IntoElementKey` explicitly accepts
integers, text, and application-defined canonical keys; there is no blanket `Display`
conversion. Key expressions run once. A keyed locator is `family:key`; key UTF-8 bytes
outside ASCII unreserved characters are percent-encoded with uppercase hex. Thus a key
beginning with `:` cannot collide with a namespace. Integer `42` and text `"42"` intentionally
identify the same instance. Borrowed text keys such as a settings group's `&str` ID pass
directly to `id!`; the resulting locator owns its encoded key. `ElementId` is Clone,
not Copy; helpers accept it by value.

`.id`, `.id_of`, `.wrapper_id`, menu/toolbar builders, command presentation identities,
tree `.row_id`, settings rows, steppers, and color pickers accept typed IDs only. The old
keyed modifier and string adapters do not exist. Document tabs name their strip with
`.strip_id(id!(documents))` independently of the piece's `.id`; chart legends use
`.entry_id(|key| id!(legend, key))`.
Route keys, model keys, OS identifiers, and external-document DOM identities remain separate.

Each macro expansion registers its family, static/keyed shape, and package/version. Native
builds use a linkme distributed slice; wasm32 emits framed, versioned byte records in a
`day_ids` custom section, including a sentinel for empty catalogs. The web shim reads all
sections from the final compiled module and installs them before app startup. Missing or
malformed metadata fails script validation rather than becoming an empty successful catalog.
WASM records and the sentinel also emit unique inert export anchors through a small hidden
`day-macros` attribute. This keeps their archive members linked even for unused generic helpers;
`#[used]` alone does not guarantee that. The `id!` call surface remains a declarative macro,
with no build scanner or separate declaration list. Native registration already uses linkme's
procedural attribute. Debug and stripped-LTO retention are regression-tested in CI.
The element-ID and conformance retention fixtures are standalone Cargo workspaces with separate
lockfiles. The shared host lint gate validates both with Cargo's locked resolver, including
target-specific dependencies, before running Clippy.
A compiled but wholly unlinked dependency contributes nothing; ordinary unused helpers in
linked crates still declare IDs. Registry normalization sorts and deduplicates matching
records and rejects conflicting shape or package ownership. Debug native records include
source locations; release and web records retain family/shape/owner. No source scanner,
build-script generation, resource catalog, or mount-time registration defines the denominator.

The tree, native accessibility identifiers, and DOM attributes continue storing the canonical
full string. The verified platform identifier channels remain those in [§13](#13-accessibility).
Script validation queries the compiled app's vocabulary before the first applicable step.
Offline `day lint` reads macro tokens for shape conflicts and source locations, with explicit
cfg/macro-expansion limits. IDs must never be copied into accessibility labels.

Coverage measures declared families, with separate successful interaction/assertion sets and
their union (exercised). Mounting, waits, screenshots, negative assertions, failed operations,
and optional absent actions do not earn exercised credit. The tree retains cumulative mounted
families for diagnostics, including recycled/disposed nodes. Reports retain the registry and
family-only step evidence. `[dayscript.coverage]` enables reports and optional per-target
minimums/exclusions. `day coverage check --manifest suite.json` consumes an explicit complete
suite, rejects missing/failed/mixed reports, and unions families rather than averaging scores.
Zero eligible families are not 100%; enabled minimum gates fail on an empty denominator.
See [element IDs and coverage](docs/element-ids.md) for migration, commands, limitations, and
regression tests. This is a coordinated breaking API migration; other apps must migrate before
building against this framework version.

When the same id is mounted in several windows (for example Settings in both a sidebar and
a floating panel), `find_by_id` prefers the focused window's subtree. Cover-backed windows
are separate lookup roots even though they are children of the primary root; a dismissing
cover no longer wins over the primary. Ids absent from the focused window still resolve
globally. This keeps scripted input and Save actions in the same form rather than mixing
copies according to slot allocation order. Regression:
`duplicate_form_ids_resolve_in_the_focused_window_or_cover` in
`crates/day-pieces/tests/mock_e2e.rs`, plus Day-Skies' web weather walkthrough.

---

## §6 Styling and per-target variation

### §6.1 Style as a value, applied through a builder closure

> [!IMPORTANT]
> **Status: shipped differently.** The designed `Style` struct + `.style(|s| …)` closure never
> shipped. Styling is **direct builder methods** on the piece and on `Decorate`, reactive like
> every other attribute:

```rust
label(res::str::title())
    .font(Font::Title)                        // semantic text style (§6.4)
    .color(Color::hex(0x2E6FB8))              // or a closure: .color(move || if err.get() { … } else { … })
column((…))
    .padding(12.0)
    .background(Color::hex(0xF4F4F6))
    .corner_radius(6.0)
```

The named-`Style`-value layer can be added later as sugar over these methods without breaking
anything; nothing has needed it. `ButtonStyle` (`.bordered()`/`.prominent()`/custom impls) and
`NavStyle` (sidebar/tabs/segmented) are the two piece-specific style enums that did ship.

Style properties remain **honest about native limits**: each documents its per-toolkit mapping
(e.g. `corner_radius` → CALayer / GTK CSS provider / QSS / drawable), and the surface is a
curated set every backend implements or explicitly declines — not a CSS engine. Grouped-surface
styling (the [§5.3](#53-built-in-pieces-mvp-set) `form`/`section` cards) travels as a semantic `SurfaceRole`, which each backend
resolves to its platform's own material (e.g. `quaternarySystemFill` on macOS 14+); the `Window`
role is the window's own background, the card of a composed modal sheet.

### §6.2 Per-target variation: `PerTarget<T>` values (no macros)

> [!IMPORTANT]
> **Status: shipped differently.** The `per_toolkit()`/`PerTarget` value combinators and
> `style_on` never shipped. Per-target variation in practice is **plain Rust over compile-time
> constants** — one backend per binary means `cfg` and feature flags resolve everything
> statically:

```rust
// OS-level branches: ordinary cfg (the map page exists only on Apple targets)
#[cfg(any(target_os = "macos", target_os = "ios"))]
let nav = nav.items(item(Section::Map, …).icon(…).page(map_page));

// toolkit-level branches: the backend cargo feature (one per binary, §3.2)
let pad = if cfg!(feature = "qt") { 8.0 } else { 12.0 };
```

In practice per-target styling has barely been needed: semantic fonts ([§6.4](#64-typography)), semantic surface
roles ([§6.1](#61-style-as-a-value-applied-through-a-builder-closure)), and native controls absorb most platform variation by construction. The value-
combinator design (from the `platform!{}` exploration in `pane/DESIGN.md` [§4](#4-reactive-core-day-reactive)b) is kept here as
the recorded shape sugar could take if branching ever becomes common.

### §6.3 Semantic theme tokens

> [!IMPORTANT]
> **Status: shipped differently.** There is no `theme::` token module. Native fidelity comes
> from a different split: **default appearance is native by construction** — text, controls,
> separators, form cards, and window grounds take the platform's own dynamic colors inside each
> backend (`NSColor.labelColor`, `?attr/colorOnSurface`, QPalette roles, WinUI theme resources),
> so dark/light tracking needs no app-side tokens at all. Apps state only *deliberate* colors
> (`Color::hex(…)` brand values, shape fills, gradients). Semantic *roles* that must cross the
> spec do so as typed values: `SurfaceRole` for grouped-card surfaces, `Font` for typography.
> Forced schemes for screenshots/CI ride the `DAY_THEME=light|dark` launch environment, which
> every backend honors (per-element on the WinUI root, palette on Qt ≤6.7, color-scheme
> elsewhere). An app-wide token module remains possible later; no real app has needed one.

> [!NOTE]
> **Update (2026-11): app colors became values that follow the appearance.** Apps that drew
> their own surfaces kept a palette of functions reading `day::dark_mode()`, wrapped every use in
> a closure, and lost the switch wherever a parameter took a plain `Color`. Every color parameter
> now takes `impl Into<Ink>`: a fixed `Color`, `Ink::adaptive(light, dark)`, or a `SystemColor`
> role (sixteen of them, from `Separator` and `ControlFill` to `Destructive` and `Selection`).
> The ink crosses the spec unresolved and the toolkit follows the appearance natively (dynamic
> `NSColor`/`UIColor`, CSS custom properties and `light-dark()`, re-application on GTK, Qt,
> WinUI, ArkUI and Android); Day keeps `Palette::current` for the toolkits that resolve as they
> apply. `day::resolve(ink)` is the tracked read for code that needs numbers. `Color` stays the
> concrete sRGB value. Normative reference: [docs/color.md](docs/color.md).

### §6.4 Typography

> [!NOTE]
> **Status: shipped as written** (as an enum rather than constructor fns). Scaling is applied
> inside the backends. Since 2026-11 the factor is also readable: `day::text_scale()` is a
> tracked read of `Toolkit::text_scale`, re-read after `note_text_size_changed`, and
> `Label::max_text_scale(cap)` holds one label under a cap by scaling its `FontSpec` in
> day-pieces ([docs/text.md](docs/text.md) "Text scale").
> Material passes the original sp size and the relative multiplier separately.
> [Android's nonlinear conversion](https://developer.android.com/about/versions/14/features#non-linear-font-scaling)
> applies to the style size. The multiplier acts on the resulting pixel size, as on UIKit.

`Font` is **semantic-first**: an enum of the platform text styles — `LargeTitle`, `Title`,
`Title2`, `Title3`, `Headline`, `Subheadline`, `Body` (default), `Callout`, `Footnote`,
`Caption`, `Caption2` — resolving to the platform's text-style system
(`UIFont.preferredFont(forTextStyle:)`, Android textAppearance-class scaled sizes,
`NSFont.preferredFont`, documented ramps on gtk/qt) so **Dynamic Type / system font scaling
works by default**. `Font::System(pt)` is the raw-size escape hatch, still scaled by the
platform's accessibility text factor (UIFontMetrics / `sp` / GTK text-scaling-factor);
`Font::Custom(family, pt)` selects a bundled font by family name ([§18.4](#184-bundled-custom-fonts-docsresourcesmd)). `FontWeight` and
italic ride the same spec ([docs/text.md](docs/text.md)). A points-first API would have made Dynamic Type
unfixable later; this one has been semantic-first from the start.

A label's paragraph attributes travel beside its font: `LabelProps::{max_lines, truncation,
letter_spacing, line_height}` at realize and one `LabelPatch::Paragraph(LabelParagraph)` when a
reactive one changes. Letter spacing (ems) and line height (a multiple) are both relative to
the resolved font size, so they follow Dynamic Type with the font. `FontSpec` carries the
font features (`tabular`, `small_caps`, `oldstyle_figures`), and a run's underline and
strikethrough are each an `Option<Decoration { style, color }>`. `TextAlign` (with
`Justified`) is the one alignment enum for labels, canvas anchors and styled documents.

Android maps semantic fonts to the shared `MaterialType` scale. A label keeps the
font's natural ascent above the first baseline and descent below the last. Between
baselines it distributes the role's extra leading proportionally and makes room
for taller fallback glyphs. `DayLabel` computes this at line breaking time, so width
and text changes need no second measurement pass. An explicit positive line height
keeps centered, full boxes even for one line. Clearing it restores the role.
`TextPreset::material` uses those explicit boxes and the role's weight and tracking
with a system or bundled face on any toolkit. `base_font()` supplies the matching
font to inline text builders. `LabelProps::balanced` requests Android's balanced
break strategy for a wrapping heading. Other toolkits retain native wrapping.
See [typography](docs/text.md) and [native measurements](crates/day-toolkit-material/tests/android/TypographyInstrumentation.java).

A plain Material editor without a floating label leaves the insets to its parent,
with a 48 dp minimum. Adding a form label restores the native padding and minimum
without replacing the editor. The docked search bar reserves the same 48 dp for
its magnifier and back button so a focus change keeps the query in place.

Android whole-label `.monospace()` resolves to `Typeface.MONOSPACE` before bundled-font
lookup, preserving the system fixed-pitch face for selectable protocol text as well as ordinary
labels. It must not fall through an absent `R.font.monospace` resource to the default sans face.

---

## §7 Layout

### §7.1 Day owns layout

Native components are *placed* by day. Every backend exposes two core geometry duties:
`measure(handle, proposal) -> Size` (native intrinsic measurement — text, control chrome) and
`set_frame(handle, rect, anim)` (absolute placement, in points; the backend multiplies by
scale/density). Containers are dumb native panels (`NSView`/`PaneFixed`-style absolute
`ViewGroup`/`GtkFixed`+custom layout manager/bare `QWidget`/`Canvas` panel/absolutely-positioned
`<div>`) — all six proven in pane/hop, including the GTK shrink fix (custom `GtkLayoutManager`
reporting min 0) and Qt child-clipping caveats.

**Coordinate spaces, precisely:** `set_frame` rects are expressed in the **nearest realized
*native* ancestor's** coordinate space. Layout-only wrapper nodes ([§7.3](#73-alignment-frames-and-modifiers) decorators, alignment
wrappers) have no native handle; day-core accumulates their offsets when emitting frames. This
rule is what permits a later optimization — flattening pure-layout containers out of the native
tree entirely — as a non-breaking day-core change.

Exceptions where the native container drives: `scroll` ([§7.6](#76-scroll) — Day measures content, native owns
the viewport) and `list` ([§10](#10-native-list-integration) — native recycling owns the viewport).

### §7.2 The protocol: parent proposes, child chooses

A default belongs to the toolkit. An explicit value belongs to the app. A piece can
be constructed before Day installs a tree, so `.padded()` resolves through
`BuildCx::metrics()` when it mounts. `.padding(Space::L)` and `.padding(16.)` keep
the requested value. The same rule covers a stack's optional gap. Measurement and
placement read the same toolkit defaults. See [the synthetic toolkit tests](crates/day-pieces/tests/toolkit_metrics.rs).

SwiftUI's model, as implemented twice in this lineage (hop's engine for the four desktop toolkits;
pane's re-implementation):

```rust
pub struct Proposal { pub width: Option<f64>, pub height: Option<f64> }  // None = unconstrained

pub trait Layout: 'static {
    fn measure(&self, cx: &mut MeasureCx, children: &[ChildRef], p: Proposal) -> Size;
    fn place(&self, cx: &mut PlaceCx, children: &[ChildRef], bounds: Rect);
}
```

- Leaves answer `measure` by asking the toolkit; **text is height-for-width** (measure(width=W)
  returns wrapped height). Desktop incantations are hop-proven (`cellSize(forBounds:)`,
  GTK/Qt height-for-width shims). The mobile incantations are specified here and validated in M5
  (hop has no mobile backends): Android width-bounded probes use
  `View.measure(AT_MOST(w·density), UNSPECIFIED)` — **not** `EXACTLY`, which would force the child
  to report width=w and break child-chooses; UIKit uses `sizeThatFits(CGSize(w, .greatestFiniteMagnitude))`
  / `systemLayoutSizeFitting`. M5 acceptance includes a wrapping-label reflow test on both
  Simulator and emulator.
- `column`/`row` implement the SwiftUI-style flexible-space negotiation (rigid children first,
  remaining space divided among flexibles by priority; `spacer()` is a maximally-flexible child).
- Stack spacing defaults to the toolkit's preferred gap. UIKit and AppKit use 8 points
  between ordinary views. A flexible spacer supplies its own 8-point minimum in place
  of both adjacent gaps. A column reads the label's current font for the gap
  above and below it, with tighter leading between labels. The layout protocol's
  `forwards_label_spacing` receives the adjacent edge. A width constraint
  passes both edges through. Padding masks only the padded edge, so top
  padding on a heading preserves its font-dependent gap below. A height
  constraint masks both. These approximate SwiftUI
  defaults on either side of the Liquid Glass transition. Other toolkits default to zero.
  Stacks resolve gaps after expanding transparent groups, before distributing space,
  and use the same calculation for measurement, baseline offsets and placement.
  Explicit spacing (including zero) fixes every gap and removes the spacer minimum.
  The [streaming Markdown case](crates/day-pieces/src/markdown.rs) uses equal-width
  columns with zero spacing above its markers to compare the height of a document
  reduced to one paragraph with a plain label at the same text size. The separate
  [layout fixture](apps/conformance/src/layout_metrics.rs) tests automatic gaps.
  Wrapped rows use the ordinary gap between cells and keep their explicit run spacing.
- **Child layout facts:** a parent cannot see into a child's wrappers, so `ChildRef` exposes a
  read-only facts surface — `priority()`, `is_spacer()`, `flexibility(axis)` — populated by
  decorator wrappers and leaves and forwarded through wrappers unless overridden (hop's
  `greedyAlong` precedent). (An earlier draft put `priority(child)` on the `Layout` trait itself;
  that is dead API — the parent's impl has no way to know a child's `layout_priority` wrapper.)
  *Shipped form:* the facts surface is the `Flex` struct (`grow_w`/`grow_h`/`is_spacer`/
  `is_group`), read via `LayoutOps::flex_of`; it grew a `grid: GridFacts` field (row marker,
  span, cell alignment) for `GridLayout` — the grid's cell metadata rides the same channel
  ([docs/grid.md](docs/grid.md)) — and a `yields_h` flag: a column sizes such a child after
  its rigid siblings, against the height they leave, without itself filling its proposal
  (what `.max_height()` sets, so a capped scroll gives way to the button under it on a short
  screen). Numeric `priority()` remains unimplemented. Since 2026-11 `Flex` also carries
  `grow_weight`: growing siblings divide a stack's spare space in proportion to it
  (`.grow(Dimension::Width.weight(2.0))`; unset counts as 1), and `FlowLayout` hands each
  wrapped line's leftover width to that line's growing children the same way, where growing
  in a wrapping row was inert before. `LanesLayout` (the `lanes` piece) is the masonry case:
  it solves the lane count from the proposed width in `measure`/`place` and deals the same
  child nodes into lanes, so a width change is a relayout and never a rebuild
  ([docs/size-classes.md](docs/size-classes.md#lanes)).
- **The `Layout` trait is public and open** — a custom container (flow layout, masonry) is a piece
  whose node carries a user `Layout` impl. Built-ins use the same trait (no private privileges).
  This satisfies "flexible and extensible" without adopting Taffy; the web-flexbox model fights
  native height-for-width measurement and proposal negotiation (DP-11 records the Taffy
  alternative and why we recommend against it).

### §7.3 Alignment, frames, and modifiers

`frame(width, height, min_*, max_*, align)`, `padding`, `offset`, `fixed_size()`, `layout_priority(n)`
are layout-affecting decorators implemented as wrapper nodes with trivial `Layout` impls — no
special cases in the engine. Alignment and insets are **logical by default** (`HAlign::Leading`/
`Trailing`, `Insets::leading/trailing`), resolved against the layout direction at place time
([§7.8](#78-rtl-and-bidi)).

### §7.4 Incremental relayout and the measurement cache

Proposal negotiation multiplies measure probes down the tree, and on Android/UIKit every leaf
measure is an FFI round-trip — so the cache is not an optimization, it is part of the design
(floem gets this from taffy; neither hop nor pane solved it, and both simply re-ran full layout):

- Each node caches up to four sizes keyed by quantized proposal and one first baseline keyed
  by the allocated size. The baseline slot also records an answer of `None`. Invalidating
  measurements clears both caches together, even when the next measure returns the same size.
  The label's native spacing, including an absent preference, expires at the same
  time. It is independent of the width proposal. The cost of reading the native font
  is shared by measurement and placement. [The cache tests](crates/day-core/src/tree.rs)
  cover a change in leading without a change in the label's size.
  This applies to individual edits, a recycled row changing width and a system text change.
  Evicting old proposals to make space for the next one leaves the baseline valid.
- A system text notification received during a toolkit call waits for the tree borrow to end.
  Day then updates text-scale readers, refreshes list metrics and lays out the affected windows
  and bound rows. The shared [layout fixture](apps/conformance/src/layout_metrics.rs) checks
  that growing and restoring one font leaves neighboring metrics intact. The
  [reference tests](apps/conformance/README.md#layout-comparisons) compare the same views
  against SwiftUI and Jetpack Compose.
- **Measure-call counts are part of the M1 day-mock golden tests** — the fine-grained claim is a
  regression test for layout too.

When a binding changes a size-affecting attribute:

1. The node is marked `needs_measure`; the dirt bubbles to the nearest **layout boundary** — a
   node whose size is externally fixed **on both axes** (explicit two-axis `frame`, the window
   root, a scroll node, a `RowHeight::Uniform` list cell). One-axis frames are *not* boundaries
   under height-for-width. `RowHeight::Automatic` list cells are boundaries **with notification**
   ([§10.2](#102-realization-the-rowhost-protocol)).
2. Placement dirt (`needs_layout`) continues through measure boundaries to the subtree root.
   At the turn boundary, window roots and dirty detached list/tree cell roots run placement;
   clean measurements answer from the proposal-keyed cache. If a parent queried a fixed
   frame's baseline, measurement also continues past that frame. A changed ascent can change
   the height of the enclosing row. Otherwise, a fixed frame stops measurement while still
   allowing placement of newly inserted descendants. This matters for
   an asynchronously loaded image inside a framed recycled row: otherwise it keeps its initial
   zero frame until the next native bind. The `list_async_content_inside_fixed_frame` and
   `tree_async_content_inside_fixed_frame` regressions in `day-pieces/tests/mock_e2e.rs` cover
   that transition without a scroll callback. A scroll boundary re-runs its *content* layout
   and emits a content-size update ([§7.6](#76-scroll)).
3. `set_frame` is diffed with a half-device-pixel epsilon ([§7.9](#79-pixel-snapping-and-density)), so a text change that moves
   nothing results in exactly one native `set_text` and zero frame calls.

Note the soundness subtlety the naive version misses (and which is an M1 mock test): "unchanged
size stops propagation" is only valid **because the pass re-entered at a boundary whose own
proposal is unchanged** — a dirty child's size change alters its *siblings'* proposals inside a
negotiated stack, so propagation stops at negotiation scopes, not at arbitrary nodes.

On WinUI, a control's template can become ready after Day's initial synchronous measure.
The shim applies control templates before measuring and invalidates WinUI's own measure cache
before retrying a zero result after forced layout. Built-in controls also report `Loaded`:
the backend batches these reports on the next UI turn, invalidates each live node's measured
path, and runs placement. Deferral avoids re-entering the tree from native layout; generational
node ids make reports for disposed controls harmless. A zero measured before template loading
must not remain cached when a resident tab becomes visible. Day-Showcase's dynamic-tabs
walkthrough exercises first selection and return visits; native confirmation requires Windows
for both `windows-xaml` and `windows-winui`.

### §7.5 Window sizing

- **Minimum size** comes from measuring the root under `Proposal { width: Some(0), height: Some(0) }`
  (what is the smallest you can be?), clamped up to a small platform default, overridable via
  `WindowOptions::min_size`. `measure(unconstrained)` provides only the *initial/ideal* size.
  (Deriving min from the unconstrained ideal produces unshrinkable windows — the exact hop lesson
  [§7.1](#71-day-owns-layout) cites, reintroduced at the window level.)
- Relayout runs with the actual size on every native resize, so text reflows.
- **Locale switches** recompute the minimum; the window grows if it is below the new minimum and
  never auto-shrinks. A locale-switch relayout benchmark is an M6 acceptance item.

### §7.6 Scroll

Opt in with [scroll memory](docs/scroll.md#return-to-the-same-place). Construct one
`ScrollState` per viewport in the enclosing scope. Its edge and direction signals update
independently of the offset. After layout a weak, scope-checked callback reads the native
extent, restores a bounded offset and ignores the new host's initial position. For a vertical
scroll it compares the old and new top coordinates of the nearest preceding outer element
ID. Nested viewports own their own IDs. This scan runs on layout, outside the movement
callback. Horizontal scrolls retain the physical offset. In a right-to-left subtree the
initial position is the right edge. Zero restores the left edge. The DOM keeps the viewport
in physical coordinates even under an RTL ancestor. WinUI reveals the target rectangle
on both axes. The [horizontal RTL conformance case](crates/day-pieces/src/containers.rs)
checks the reported edges, the restored picture and the direction of travel.

A recycling list records the first visible row token, restores it at the start on remount
and falls back to a bounded index when the key disappears. It has no intra-row measurement.
The replacement host's initial viewport still reaches visible-row observers. Scroll memory
holds its saved row until the deferred seek and preserves direction on arrival. A reported
reader gesture cancels a pending seek. Memory lasts for the lifetime of the owning reactive
scope. See [mobile composition tests](crates/day-pieces/tests/mobile_composition.rs).

Scroll is in day-spec **v1** (it is M2 and the showcase root; pane has zero scroll precedent and
hop needed a dedicated protocol — this cannot be retrofitted after the spec freeze):

- Day measures the content subtree (unconstrained on the scroll axis), calls
  `set_scroll_content(handle, content_size)`, and lays out content children inside the native
  content coordinate space. Per-toolkit mapping: `NSScrollView.documentView` frame /
  `UIScrollView.contentSize` / `GtkScrolledWindow` child min-size / `QScrollArea` widget resize /
  Android content-`ViewGroup` that stores the size and reports it from `onMeasure` under
  `UNSPECIFIED` / DOM overflow element.
- **Axis.** Scroll defaults to the vertical axis; `scroll(child).horizontal()` (or
  `.axis(Axis::Horizontal)`) flips it. The axis rides `realize` as
  `day_spec::props::ScrollProps { horizontal }`, and each backend maps it to its native scroller:
  `NSScrollView` horizontal/vertical scrollers, `GtkScrolledWindow` per-axis policy, `QScrollArea`
  bar policy, Android `HorizontalScrollView` vs `ScrollView`, WinUI `ScrollViewer` scroll modes,
  ArkUI `Scroll` direction. Content is measured unconstrained on the chosen axis.
- The native side owns the viewport, physics and indicators.
  `Toolkit::scroll_to(handle, target_rect, animated)` and `scroll_offset(handle)` complete the
  surface. Shipped riders (2026-07, [docs/scroll.md](docs/scroll.md)): the app-side
  `scroll(child).scroll_target(signal)` builder (a `Signal<Option<ScrollTarget>>` of
  Top/Bottom/Leading/Trailing/Offset/Id), `TreeOps::{scroll_to_target, scroll_reveal}` composing
  reveal-rects in core, and the dayscript `scroll_to` step — one rail, every backend.
- Native navigation menus own their content extent outside Day's scroll layout. For a
  `NAV_MENU` node, `Top` and `Bottom` use `Toolkit::nav_scroll_to_edge`; other targets are
  rejected. UIKit reveals the first or last collection-view item without animation, including
  the first section heading when returning to the top;
  Material scrolls the navigation view's recycler to its first or last row after layout,
  revealing the title and search bar at the top and collapsing them at the bottom.
  Selection and route stay unchanged. Other toolkits return unsupported. Dayscript addresses
  the menu as `nav_menu`, with platform gates; see [docs/scroll.md](docs/scroll.md).
- **Preferences and observation (2026-11, [docs/scroll.md](docs/scroll.md)).** `ScrollProps`
  carries the scroll view's behavior beside its axis: `indicators`, `bounce`, `snap`
  (`ScrollSnap::{None, Page, Interval}`), `keyboard_dismiss`, `keyboard_taps`, `zoom`
  (`ZoomRange`), and the two opt-in observers `track_offset` and `track_phase`. Every field
  past the axis is a preference a backend applies where its scroll view has it; the caps
  `ScrollSnap`, `ScrollZoom`, `ScrollKeyboardDismiss`, `ScrollOffset` and `ScrollPhases` say
  which. A tracking scroll sends `Event::ScrollChanged(Point)` at most once per display frame
  and once more at rest, whatever moved the content, and `Event::ScrollPhase` for user-driven
  scrolling; `ScrollPatch::Zoom` and `Event::ScrollZoomed` carry the zoom scale both ways.
  Two things are done once in the shared layers: content padding is `ScrollLayout` arithmetic
  (the padding is part of the content size), and where a toolkit reports offsets but no
  phases, the `scroll` piece derives `Dragging` and `Idle` from the offset reports and, for
  `Cap::ScrollKeyboardDismiss` `Emulated`, resigns focus when a drag begins.
- On content relayout the offset is preserved, clamped to the new extent.
- **v1 restrictions, linted:** same-axis nested scrolls and `list`-inside-`scroll` are
  unsupported (`day lint` rule); cross-axis gesture arbitration is documented post-MVP work.

### §7.7 Safe areas, insets, and the keyboard

Window size class, safe area and fold reports share [one dispatch path](crates/day-core/src/ambient.rs).
A notification received during a native call waits for the tree borrow to end before
looking up the window and updating its signal. A report for a closed window or an
unchanged value has no effect. Bindings mark the affected nodes and Day flushes
pending layout even if the window does not resize. A forced size class still records
the last reported class for restoration. [The combined regression](crates/day-pieces/tests/toolkit_metrics.rs)
changes all three values and the text scale from inside a callback.

> [!IMPORTANT]
> **Status: partially shipped.** Safe-area insets are applied at the window root by the mobile
> backends (UIKit pins the root inside the window's `safeAreaInsets`; Android is edge-to-edge
> with the root held in a margin-inset wrapper), and on every backend the root's size changes —
> late inset passes, rotation, bar changes — flow to Day as `Event::WindowResized`, the same rail
> AppKit uses, so layout follows the safe area instead of a launch-time snapshot. UIKit's rail is
> the holder view's layout pass (`DayHolderView.layoutSubviews`, fixed 2026-07: rotation used to
> leave the root at its launch frame). **Keyboard avoidance shipped (2026-07,
> [docs/focus.md](docs/focus.md)):** each mobile backend consumes the keyboard natively and resizes the Day root
> through the `WindowResized` rail — Android folds `WindowInsetsCompat.ime()` into the root
> margins, UIKit observes `UIKeyboardWillChangeFrame` (clamping the root to the keyboard top,
> giving a presented cover or sheet the keyboard's overlap as `additionalSafeAreaInsets`, and
> revealing the focused field via `scrollRectToVisible`), ArkUI uses `KeyboardAvoidMode.RESIZE`
> plus the host's `onAreaChange` → `resized()` NAPI. The
> soft keyboard is raised/dismissed through the focus system ([docs/focus.md](docs/focus.md)).
> Android also reconciles window-local editor loss after the UI turn: switching between editors
> preserves the IME, while a removed, hidden, disabled or unfocused editor without a successor
> releases it through `WindowInsetsControllerCompat`. Dismissal intent survives late IME-show
> completion and is reconciled after inset layout until a new editor takes focus. Navigation/cover departure ends editing
> before detachment. UIKit ends editing in departing page/cover controllers and removed subtrees.
> Ordinary button taps and backgrounding do not blanket-dismiss editing; callers can still
> explicitly clear `.focused(...)` when submitting a form that stays onscreen. The
> `env::safe_area()` / `env::keyboard_insets()` *signals* and `.ignore_safe_area(edges)` are
> **not implemented** — no app has needed to read the values directly yet. The policy below
> remains the design of record for when one does. **UIKit safe-area layout.**
> A window-level navigation, split or tab controller fills the window.
> UIKit positions its bars and passes the remaining safe area to each page. A nested navigation
> controller, table or web view extends to the display edge when the page reports the window's
> side inset. This lets UIKit place bars on the side of iPhone Duo without each nested page
> subtracting the same space. UIKit insets table cells, so Day applies only the remaining
> margin inside the cell. WebKit handles the viewport, and pages using `viewport-fit=cover`
> must protect their own text and controls with CSS safe-area insets.
> A scroll view fills its page vertically and uses UIKit’s adjusted content insets to clear
> the bars. While a page hosts navigation search, its controller extends under the opaque
> navigation bar. UIKit therefore includes the expanded search field in the top inset on
> the first presentation, including for inline titles. Removing the field restores the
> page’s previous layout setting. A side inset larger than the window's, such as an
> overlapping iPad sidebar, still narrows the page. Other scroll views clear both side
> insets. A form or canvas stays inside all four safe-area edges.
> The window and its pages apply these rules
> again when their content changes (`content_leaf`, `reask_content_frame`).
>
> **Immersive navigation pages.** `NavStack::immersive(predicate)` receives `None` for the
> root and `Some(&key)` for a pushed destination, once per created native page. A merged root
> inherits its enclosing page. The existing `NavItem::immersive` lowers to the same page props.
> UIKit makes the navigation bar transparent and disables the root scroll view’s iOS 26 top
> scroll-edge frosting for immersive pages. The window and navigation controllers forward
> status-bar color to the visible page, which requests light content over immersive artwork.
> It retains the native Back button and gestures,
> and restores standard chrome when a normal page appears, including after a pop. Its page
> layout removes only the top safe-area restriction; a root scroll view uses explicit bottom
> content insets and safe scroll-indicator insets. Non-scrolling content keeps bottom and side
> safe areas. Material still requires the manifest edge-to-edge opt-in, and keeps each page's
> scrim/opaque choice plus the root's choice through native and programmatic back navigation.
> Its native Back arrow and title use the same contrasting color as toolbar action icons,
> including when there are no app-owned toolbar actions.
> Its reported top inset remains available for normal page padding. Desktop chrome is unchanged.
> See [navigation](docs/navigation.md) and
> `stack_immersive_is_per_page_and_survives_path_replacement` in the mock acceptance suite;
> Day Travel's mobile walkthrough covers native photo, form, saved-trip and settings navigation.
>
> **AppKit (2026-09-10).** A Day window's content view is full-size (`FullSizeContentView`,
> for the unified toolbar), so the root ran under the title bar and only a root-level
> `NSScrollView` — which AppKit insets on its own — looked right; a canvas at the top of a
> window, and every presented cover, drew its first rows under the window title (Games Fair's
> Breakout HUD). The backend now pins the content view's coordinate space below
> `contentLayoutRect` (`pin_below_title_bar`: the bounds origin moves up by the bar's height,
> re-applied on every resize and whenever a toolbar comes or goes) and reports that layout
> size as `WindowResized`; a cover keeps its background edge to edge by starting above the
> pinned origin while its own bounds origin lays the content out below the bar, the same
> shape as UIKit's safe area. The `env::safe_area()` signal is still not exposed.

Android 15 (target-sdk 35, which `Day.toml` defaults to) makes edge-to-edge mandatory, and iOS
adjusts scroll insets behind frameworks' backs — so inset policy is v1, not polish:

- The **window root applies safe-area insets as padding by default**; a root-level `scroll`
  instead converts them to native content insets so content underflows the bars;
  `.ignore_safe_area(edges)` opts out per subtree. `env::safe_area(): Signal<Insets>` exposes the
  raw values.
- Backends **neutralize native auto-adjustment** so Day's layout is the only inset authority
  (`contentInsetAdjustmentBehavior = .never` on iOS; `setDecorFitsSystemWindows(false)` + a
  `ViewCompat` inset listener on Android).
- `env::keyboard_insets(): Signal<Insets>` (from `keyboardLayoutGuide`/willShow-notifications and
  `WindowInsetsCompat.ime()`; zero on desktop). `scroll` applies it as bottom inset and reveals
  the focused field via `scroll_to`. Scoped into M5; a manual keyboard check is an M5 acceptance
  item (dayscript cannot see the native keyboard — [§14.2](#142-the-embedded-engine)).

### §7.8 RTL and BiDi

> [!NOTE]
> **Status: shipped**, with one delta: the `ar-XB` RTL *pseudolocale* was not built — the
> showcase ships a real Arabic locale instead, and the walkthrough + an `rtl-check` dayscript
> run against it (`en-XA` expansion pseudolocalization did ship, [§12.2](#122-api)). `layout_direction()` /
> `set_layout_direction` live in day-core; backends set per-widget native direction at realize.
> The per-subtree override of item 1 shipped in 2026-11 as `Decorate::layout_direction`: the
> tree keeps the overrides by node, the place pass mirrors with the direction in force at each
> node (`EngineCx::direction`), and `Toolkit::set_layout_direction` tells each widget in an
> overridden subtree ([docs/localization.md](docs/localization.md) "Direction of a subtree").
> The app-wide direction is still fixed at launch.

Day owns absolute placement, so **no native mirroring applies automatically** — RTL is the
engine's job:

1. `env::layout_direction(): Signal<LayoutDirection>` derives from the active locale, overridable
   per subtree.
2. Leading/Trailing alignment and logical insets resolve at **place** time.
3. Mirroring is a single x-flip applied by `PlaceCx` within the parent's bounds when RTL —
   **`Layout` impls stay direction-naive** (they always compute in LTR logical space); `MeasureCx`/
   `PlaceCx` carry the direction so direction-aware customs remain possible.
4. Backends set per-view native direction at realize (`semanticContentAttribute` /
   `setLayoutDirection` / `gtk_widget_set_direction` / `Qt::RightToLeft` / `dir=rtl`) so native
   text alignment, cursors, and a11y agree with Day's mirroring.
5. An **`ar-XB`** RTL pseudolocale ships beside `en-XA`, with one RTL screenshot CI leg post-M6.
   `day lint` flags physical left/right styling when Day.toml declares an RTL locale.

### §7.9 Pixel snapping and density

- Backends convert rects to device pixels by **rounding edges** (`round(x·s)`, `round((x+w)·s)`)
  so adjacent frames tile without hairline gaps on fractional densities (2.625, 1.25, …).
- Measure results are ceiled to the device grid, then converted back to points.
- The `set_frame` diff uses a half-device-pixel epsilon.
- A toolkit that converts frames to pixels must refresh the conversion when the display
  density changes. Android rebuilds the view hierarchy and tree with the new density
  ([§9](#9-the-eight-toolkits-and-the-extra-combinations)). A density-only change can
  leave the window's pixel dimensions unchanged.

### §7.10 Baseline alignment

> [!NOTE]
> Shipped 2026-08. Normative detail: **[docs/baseline.md](docs/baseline.md)**.

Rows align text on its **baseline**, not on the middle of its box. The two agree only when both
children put their text at the same height inside their own boxes, which real controls do not: a
bordered field insets its text, an `NSDatePicker` is taller than the text it shows, and a
Title-size number has a taller ascent than the Caption beside it.

- One new duty, `Toolkit::first_baseline(handle, kind, size) -> Option<f64>` ([§8.1](#81-the-toolkit-trait)), reporting
  the distance from the top of the widget's frame to its first text baseline. Defaulted to
  `None`, which means "no baseline" and falls back to box alignment — so a backend that never
  implements it renders exactly as it did before.
- A **measurement**, not a layout mode. Day places every frame itself ([§7.1](#71-day-owns-layout)) and never hands a
  row to a native baseline-aligning container, so what it needs is where the text sits inside the
  box. That is also why nearly every toolkit can answer: AppKit, GTK and Android publish a
  baseline directly; UIKit, Qt, WinUI, ArkUI and the DOM derive one from the widget's font.
- GTK temporarily clears the size request left by the last placement while reading the
  widget's natural baseline. Otherwise shrinking text can leave the old minimum height
  in force and make GTK report no baseline. The `layout-metrics-round-trip` case covers it.
- `Layout::baseline` lets a container answer for its content, and every single-child wrapper
  forwards its child's. Without that, `.width(90)` on a label would silently remove it from the
  alignment — decorators are invisible at the call site.
- A horizontal stack reports its first text child's baseline after applying the row's top,
  center, or bottom alignment offset. A `FirstBaseline` row reports the shared deepest baseline.
  This keeps a form label aligned with a value label centered beside a taller native slider;
  `nested_rows_report_their_placed_text_baseline` covers all four alignments in the mock suite.
- `labeled()` rows are baseline-aligned by default; `row(..).align(VAlign::FirstBaseline)` is the
  explicit opt-in. `Cap::BaselineAlignment` reports where it is real.
- Deliberately not done: baseline alignment between grid cells ([docs/grid.md](docs/grid.md)), and last-baseline
  alignment — `labeled` uses the FIRST baseline, matching AppKit and CSS.

---

## §8 The Toolkit specification (`day-spec`)

### §8.1 The `Toolkit` trait

**Layout and appearance defaults.** [ToolkitMetrics](crates/day-spec/src/metrics.rs)
groups dimensions that the engine or composed pieces consume. Each toolkit defines
its own overrides in `src/metrics.rs` alongside its semantic font mapping and
toolkit-specific dimensions. A change to one platform belongs there. The shared
defaults cover ordinary spacing, content insets, list rows, form sections, search,
steppers and expanders. A native height estimate serves only until measurement.
List and form row heights are separate minima.

`Toolkit::metrics()` selects an immutable profile for a mount. The tree forwards
the reference to piece builders. No global mutable theme, string lookup or
per-node copy of the table is needed. Keep dynamic quantities out of this profile.
A grouped form takes its heading typography, note gap, section spacing,
optional outer insets and symbol column from `FormMetrics`. UIKit uses uppercase
footnotes on classic systems and mixed-case headlines on Liquid Glass.
`symbol_label` marks its text as a separator anchor. The section maps each
anchor to its row after placement, including logical leading edges in RTL.
Rules lie inside the preceding row and the toolkit chooses their thickness.
A list's `row_insets` replaces just the item margins, before content padding.
Supplementary views and the platform's minimum height keep their own rules.

`label_spacing` reads the current font. `grouped_row_metrics` and `list_row_metrics`
start with the profile and can read native controls. UIKit measures a stock cell's
content view so the table's separator never inflates the minimum. It refreshes that
measurement on Dynamic Type changes and reads table margins at the available width.
Classic inset sections keep their own vertical insets around taller content.
From iOS 26 grouped sections use the measured vertical margins too.
In a list or grouped form a labeled switch can own its row's vertical sizing.
`FormMetrics::switch_row` selects ordinary content insets by default. UIKit uses
the touch minimum for a short label before iOS 26 and the native row minimum
from iOS 26. Text can wrap and grow the row in either case. The switch shares
the vertical margins and sits at the trailing edge by its alignment rectangle. Desktop scrollbars and safe areas also remain live queries.

- [UIKit](crates/day-toolkit-uikit/src/metrics.rs) selects the grouped section shape
  at runtime, with a 10 pt radius before iOS 26 and 26 pt from iOS 26. Weighted
  semantic fonts and the scale calculation share UIKit's preferred point size at
  the Large category. [AppKit](crates/day-toolkit-appkit/src/metrics.rs) uses the
  Mac's semantic styles and rounds optical gaps to whole points for 1× displays.
- [Material](crates/day-toolkit-material/src/metrics.rs) maps Day fonts to Material
  type roles. Its [48 dp target](https://developer.android.com/develop/ui/compose/accessibility/api-defaults)
  applies to the search action, trailing controls and tree items. The JNI bridge
  supplies it at mount. Java converts dp to pixels using the control's display
  density. A one-line list item has a separate 56 dp minimum.
- [GTK](crates/day-toolkit-gtk/src/metrics.rs) and [Qt](crates/day-toolkit-qt/src/metrics.rs)
  keep their existing Day type scales and native font scaling. Check changes against
  [GNOME's scaling guidance](https://developer.gnome.org/hig/guidelines/adaptive.html)
  and [Qt style metrics](https://doc.qt.io/qt-6/qstyle.html). The Day estimates
  apply to composed pieces. Native controls still measure themselves.
- [WinUI](crates/day-toolkit-winui/src/metrics.rs) follows the
  [Windows type ramp](https://learn.microsoft.com/en-us/windows/apps/design/signature-experiences/typography).
  [ArkUI](crates/day-toolkit-arkui/src/metrics.rs) uses vp for layout and fp for text.
  [Web](crates/day-toolkit-dom/src/metrics.rs) uses rem for fonts and a 44 CSS pixel
  minimum for touch-oriented list items, following the
  [W3C enhanced target size](https://www.w3.org/WAI/WCAG22/Understanding/target-size-enhanced.html).

When changing defaults, run [the layout comparisons](apps/conformance/README.md#layout-comparisons)
at multiple sizes. Record intentional changes separately from rounding and confirm that
returning to the original settings restores the original layout.

The [duty matrix](docs/duty-matrix.md) is generated from the trait and backend implementations.
Before reporting changes ready, `scripts/ci/check-ready.sh` checks this table and the coverage
and recorder matrices against working-tree source, then verifies Rust formatting and host
Clippy. The generators' `--check` mode compares content without rewriting files or depending
on Git staging. CI uses the same check mode. The installed pre-commit hook also checks a
complete temporary snapshot of the Git index, including piece manifests used to discover
renderers, so missing snapshot inputs cannot invent drift and a correct unstaged table cannot
mask a stale commit. The hook checks matrices and formatting only; host Clippy runs in
`check-ready.sh` and CI, not at commit time. Backend Clippy remains a separate platform check;
unavailable SDKs must be reported.
`scripts/ci/test-readiness.py` exercises drift, staged/unstaged mismatches, scaffold-generation
failures, and lint failures. Both CI and `check-ready.sh` run this suite. Its synthetic Cargo
fixture creates the minimal scaffold consumed by the real generator; it also verifies that a
failed suite stops the completion gate before Cargo runs. Only temporary fixture copies replace
the nested suite invocation, so the production gate has no self-test bypass.
`check-platform-runtimes.py` rejects service dependencies on widget backends and references to
Material Components' Java bridge, including Java embedded in Rust. It also holds the layers below the
user interface ([§3.2](#32-crates)): `day-process` depends on no Day crate, `day-bridge` and every
part stay clear of `day-core` and `day-pieces` (a part reaches `day-spec` or `day-reactive` only when
listed as an exception), the CLI stays clear of the UI crates, and no backend reaches `day-pieces`, directly or through another crate. Regression tests inject forbidden Rust and
Java dependencies and require rejection.
Its synthetic Cargo records the shared host-Clippy script's command sequence independently,
then checks that readiness runs formatting followed by that entire sequence, including scaffold generation, and stops at each
injected failure. New host lint combinations automatically join this test; it does not assume
a fixed invocation count or duplicate the script's feature combinations.

The completion gate also runs `scripts/ci/check-website-source.sh`, shared with website CI.
It checks documentation sources, publishing symlinks, generated strings, route architecture,
and documentation-related tests, then rebuilds Rustdoc and checks API-reference coverage.
New public callable names can invalidate existing prose, so this runs for Rust changes too.
CI runs it before compiling examples and building the site. Rendered pages, API destinations,
internal links, and the live demo remain separate website checks described in the
[authoring workflow](website/authoring/authoring.md). Readiness regression tests require a
website-check failure to fail the gate and require API coverage to follow Rustdoc generation.

> [!NOTE]
> **Status: shipped and grown, exactly as the evolution policy intended.** The original v1
> surface froze, and every later subsystem arrived as a defaulted duty. The listing below is
> the **current** surface (crates/day-spec/src/lib.rs is normative — read the trait there for
> exact signatures and doc comments).
>
> The 2026-11 duties arrived the same way, each with a default: `gesture_support`,
> `set_hit_slop`, `set_drag_axis`, `set_subtree_enabled` and `primary_pointer` for input,
> `text_scale` and `set_layout_direction` for text, `list_scroll` for lists, and
> `read_displayed` for motion, beside the caps `ListViewport`, `ListScrollAlign`,
> `ScrollOffset`, `ScrollPhases`, `ScrollSnap`, `ScrollZoom`, `ScrollKeyboardDismiss`,
> `PagerProgress`, `Focusable`, `KeyPhases`, `HitSlop`, `LabelSelection` and `ListReaderScroll`. The
> [duty matrix](docs/duty-matrix.md) shows which backend overrides which (ArkUI alone keeps the
> default `read_displayed`), and the "Toolkit support" tables of
> [docs/gestures.md](docs/gestures.md), [docs/text.md](docs/text.md),
> [docs/list.md](docs/list.md), [docs/scroll.md](docs/scroll.md) and
> [docs/tween.md](docs/tween.md) say what each does natively and what it emulates.
>
> The 2026-12 phone look-and-feel work added three caps and no duties. `NavDrawer` (Native on
> android-material) makes a sidebar host a menu host that always shows a destination, docks its
> rows from `SizeClass::EXPANDED_MIN_WIDTH` (840) for single-pane destinations and raises
> that threshold for content lists. Below it, the rows occupy a modal drawer. This introduced `NavPatch::SectionBack`, `SidebarYields` and `RowActivated`, and the
> `NAV_BAR_MAX_DESTINATIONS` (5) rule that sends a larger host to the menu form
> ([docs/navigation.md](docs/navigation.md) "The navigation menu"). `FormTrailing` (Native on
> UIKit and Material) ends a labeled row in its control at a touch-target height, and
> `FieldLabel` (Native on Material) lets a field draw the row's label itself, carried by
> `TextFieldProps::label`, `TextFieldPatch::Label` and `PickerProps::label`
> ([docs/forms.md](docs/forms.md) "Rows by platform"). `ButtonProps::destructive` is read by
> UIKit and Material ([docs/buttons.md](docs/buttons.md)). UIKit gained native `Stepper` and
> `ComboBox` renderers, so `ComboBox` is Native on every toolkit. Folds arrived as data, not a
> duty: `day_spec::Fold`, set through `day_core::set_window_fold` and read with `day::fold()`
> ([docs/size-classes.md](docs/size-classes.md) "Folds"); Android reports them from Jetpack
> WindowManager and UIKit from the display's division region and `UIHingeInteraction` (iOS 27.1,
> looked up at runtime). One defaulted duty followed:
> `origin_in_window(view) -> Option<Point>` (Material answers), which a layout reads through
> `LayoutOps::origin_in_window` to place a split on the fold wherever its page sits.
> `TextFieldProps::align` carries `TextField::align` to every toolkit
> ([docs/textfield.md](docs/textfield.md) "Alignment"). `TextFieldProps::plain` is a
> creation-time preference for an editor without its own border, including a secure field.
> It defaults to false. Input traits, subscriptions and focus stay on the ordinary field
> path. AppKit and WinUI preserve the choice when changing security replaces the control.
> Material removes both stroke widths while retaining the floating label. Native fills,
> insets and focus cues can differ. See [Plain fields](docs/textfield.md#plain-fields).
> `ToggleProps::style` (`ToggleStyle`:
> `Switch`, `Checkbox`) draws a toggle as a check box on every toolkit with one
> ([docs/toggle.md](docs/toggle.md)).

Evolution of pane's `Backend` (proven across six toolkits), extended for Day's pillars:

```rust
pub trait Toolkit: Sized + 'static {
    type Handle: Clone + 'static;

    // capabilities — feature detection for pieces (§10; Cap: ListRecycling, ListSections,
    // ListViewport, ListReaderScroll, ListScrollAlign, ScrollOffset, ScrollPhases, ScrollSnap, ScrollZoom,
    // ScrollKeyboardDismiss, PagerProgress, Lottie,
    // NativeSymbols, Snapshot, NavSplit, NavRepresent, NavContentList, NavHeader, Appearance,
    // Dialogs, FileDialogs, FolderDialog, Animation, Cover, TextEditable, TextSelectable, TextSpellCheck,
    // …, Cursor, FontList, Announce, ReduceMotion, CanvasBitmap, CanvasPdf)
    fn capability(&self, cap: Cap) -> Support { Support::Unsupported }

    // node lifecycle — typed props in, sparse typed patches on update
    fn realize(&mut self, kind: PieceKind, props: &dyn Any, id: NodeId) -> Self::Handle;
    fn update(&mut self, h, kind, patch: &dyn Any, anim: Option<&AnimSpec>);
    fn release(&mut self, h: Self::Handle);   // turn-boundary release queue; Qt defers further

    // tree
    fn insert(&mut self, parent, child, index);
    fn remove(&mut self, parent, child);
    fn move_child(&mut self, parent, child, to);

    // geometry (§7)
    fn measure(&mut self, h, kind: PieceKind, p: Proposal) -> Size;
    fn first_baseline(&mut self, h, kind: PieceKind, size: Size) -> Option<f64> { None } // §7.10
    fn set_frame(&mut self, h, frame: Rect, anim: Option<&AnimSpec>);

    // scroll (§7.6)
    fn set_scroll_content(&mut self, h, content: Size) {}
    fn scroll_to(&mut self, h, target: Rect, animated: bool) {}
    fn scroll_offset(&mut self, h) -> Point { … }
    fn list_scroll(&mut self, h, to: ListScroll) -> bool { false } // a row scroll with its
                                   // alignment and animation; false falls back to the plain
                                   // ListPatch::ScrollToRow/ScrollToEnd (docs/list.md, 2026-11)

    // events: one enqueue-only trampoline, node-id keyed (contract below)
    fn set_event_sink(&mut self, sink: EventSink);

    // gestures + focus (docs/shapes.md, docs/focus.md)
    fn enable_gesture(&mut self, h, node: NodeId, kind: GestureKind) {}
    fn gesture_support(&self, kind: GestureKind) -> Support;         // Unsupported for LongPress /
                                   // DoubleTap / Press / Touches ⇒ day-core derives the gesture
                                   // from taps and drags and never asks for it (docs/gestures.md)
    fn set_hit_slop(&mut self, h, node: NodeId, slop: Insets) {}     // Decorate::hit_slop —
                                   // grow the view's input area, not its frame (Cap::HitSlop)
    fn set_drag_axis(&mut self, h, node: NodeId, axis: Option<DragAxis>) {} // on_drag_along —
                                   // a cross-axis pointer sequence goes to the scroll view
    fn set_subtree_enabled(&mut self, h, node: NodeId, enabled: bool) {} // Decorate::enabled —
                                   // the native half of a disabled group (docs/forms.md)
    fn primary_pointer(&self) -> PointerKind;                        // the opening input kind;
                                   // changes arrive as Event::PointerKindChanged
    fn focus(&mut self, h, node: NodeId, focused: bool) {}
    fn set_input_traits(&mut self, h, traits: &InputTraits) -> Option<Handle>; // text_field's
                                                                      // secure / read-only /
                                                                      // purpose / action key /
                                                                      // length; required. Some =
                                                                      // the widget was rebuilt
                                                                      // as its secure class and
                                                                      // day-core re-points the
                                                                      // node (docs/textfield.md)
    fn set_layout_direction(&mut self, h, kind, direction: LayoutDirection) {} // one widget's
                                                                      // reading direction in a
                                                                      // `.layout_direction()`
                                                                      // subtree; never moves a
                                                                      // placed child (§7.8)
    fn set_cursor(&mut self, h, cursor: Cursor) {}                    // Decorate::cursor — the
                                                                      // pointer's shape over the
                                                                      // node; idempotent, called
                                                                      // again on a reactive change
                                                                      // (docs/cursor.md)
    fn set_focusable(&mut self, h, node: NodeId, focusable: bool) {}  // Decorate::focusable —
                                   // the canvas contract for composed containers (2026-08)

    // layout defaults and live measurements (§7.2)
    fn metrics(&self) -> &'static ToolkitMetrics // defaults for this toolkit and OS generation
    fn label_spacing(&self, label: &Handle) -> Option<LabelSpacing> // text edges in a column
    fn grouped_row_metrics(&mut self) -> RowMetrics // eager grouped sections, no table required
    fn set_section_separators(&mut self, card, rules) // current row boundaries, empty clears

    // native recycling lists (§10, docs/list.md)
    fn attach_list(&mut self, host, source: ListSource) {}
    fn style_list_cell(&mut self, cell, navigate, background) // item cells only
    fn align_list_separator(&mut self, cell, target) // after placement, reset on target removal
    fn list_row_metrics(&mut self, list) -> RowMetrics { self.metrics().list_row } // the platform's row margins
                                   // and minimum height; day-core lays each row inside them
                                   // (docs/list.md "Row metrics", 2026-10)

    // native hierarchical trees (docs/tree.md): the same row-pull seam, token-addressed
    fn attach_tree(&mut self, host, source: TreeSource) {}

    // routes (docs/navigation.md): the current route, mirrored to a backend with a native
    // notion of location (web-dom: the URL hash); the reverse direction arrives as
    // Event::RouteRequested
    fn set_route(&mut self, route: &str) {}

    // undo bridge (2026-08, docs/persistence.md): mirror the app's one undo stack into the
    // platform's own undo object where one exists (Cap::UndoBridge — NSUndoManager fronts on
    // appkit/uikit, so the stock Edit menu retitles/enables itself and ⌘Z / the three-finger
    // gestures land); the user's invocation returns as Event::Undo { redo }. Everywhere else
    // the app's own affordances call the stack and this duty stays a no-op.
    fn set_undo_state(&mut self, state: &UndoState) {}

    // edit bridge (2026-08, docs/menus.md): mirror what the app's Cut/Copy/Paste handlers
    // can do (Cap::EditBridge — the responder chain's cut:/copy:/paste: on appkit/uikit, the
    // browser's clipboard events on web-dom, standing menu-item dispatch elsewhere); the
    // invocation returns as Event::Edit(EditOp). Transport is the system clipboard
    // (day-part-clipboard), so validation greys Paste until it holds text.
    fn set_edit_state(&mut self, state: &EditState) {}

    // ambient modifiers + non-text keys (2026-08, docs/menus.md): `modifiers()` answers the
    // keys held right now (shift-click multi-select; pull-based — NSEvent.modifierFlags, the
    // web shim's tracked mask, Qt's queryKeyboardModifiers; a backend with no live query keeps
    // the all-false default, which is right for touch and wrong for a desktop toolkit — see
    // the `modifiers` row of docs/duty-matrix.md for who answers), and `Event::Key`
    // (the dormant variant, now live) carries the arrows and the digits — plus Delete/Backspace
    // where no menu bar owns them — to the FOCUSED node's
    // `Decorate::on_key`. Keys follow focus, so there is no window-level route and nothing runs
    // ahead of the platform's dispatch: appkit's canvas answers `acceptsFirstResponder` and
    // reports from its own `keyDown:`, web-dom's carries a tabindex and its own keydown, and a
    // key nobody claimed (`day_spec::keys::handled`) keeps walking the chain. This shipped as a
    // global NSEvent monitor first, which took the arrows away from every focused list and
    // sidebar in the process. `EditOp::SelectAll` joined the edit bridge with the same
    // responder-first routing as the clipboard trio. A focused single-line text field is the
    // one text widget on this route (2026-11, docs/textfield.md "Keys"): with a handler
    // (`keys::field_claims`) it hands the plain ArrowUp, ArrowDown and Escape to the app and
    // keeps them from the field (AppKit's field-editor delegate, GTK's capture-phase key
    // controller, Qt's event filter, WinUI's PreviewKeyDown, the web's keydown), the address
    // bar's suggestion walk; `TextFieldPatch::Select(TextSelection)` sets its selection in
    // characters, which each backend converts to its own unit.
    fn modifiers(&mut self) -> Modifiers { Modifiers::default() }

    // menus (docs/menus.md)
    fn set_app_menu(&mut self, items: &[MenuItem]) {}
    fn set_context_menu(&mut self, h, node: NodeId, items: &[MenuItem]) {}
    // Summon-time context menu (docs/menus.md "Dynamic context menus"): the provider
    // is called when the click lands, with the local point, and its result is shown —
    // natively (appkit/gtk/uikit/qt/material), or via `Event::ContextMenu` + the composed
    // presentation on a backend with no native menu (web-dom). AppKit's recycling list
    // resolves a provider in the clicked visible cell, including layout wrappers. It does
    // not change the selection, retain a row index, or evaluate providers on reload. Empty
    // results suppress presentation; blank list space uses the native fallback. Containers
    // and plain labels resolve the nearest dynamic ancestor at summon time; selectable
    // text keeps its native menu. Providers are never copied onto recycled children. The
    // tree resolves layout-only padding/frame wrappers to the first native descendant,
    // as for static menus (mock_e2e::dynamic_context_menu_survives_padding_and_uses_live_state). See
    // crates/day-toolkit-appkit/tests/native_list_menus.rs and docs/menus.md for coverage.
    // Material calls the provider synchronously from View's long-click listener and builds a
    // fresh PopupMenu. A shared touch listener observes local coordinates without replacing
    // declared tap gestures; Rust converts pixels to dp. Keyboard/accessibility summons use
    // the origin. Normal taps still forward to the owning list row. Replacing or releasing
    // a menu dismisses its popup and releases the provider; reentrant removal and empty
    // results suppress presentation. WinUI and ArkUI still use the default dynamic-menu no-op.
    fn set_context_menu_fn(&mut self, h, node: NodeId, f: ContextMenuFn) {}
    // Menu buttons (2026-11, docs/menus.md "Menu buttons"): the BUTTON node's primary press
    // asks the provider then and shows the menu under the button instead of reporting
    // `Pressed` (an NSMenu popped from the button, UIButton.menu as its primary action with
    // an uncached deferred element, a PopoverMenu, a QMenu, a PopupMenu, a MenuFlyout, the
    // web toolbar pull-down popover). ArkUI reports `Event::ContextMenu` at the button's
    // bottom-leading corner and the composed presentation shows it. day-core keeps the
    // provider per node, so the dayscript `context_menu` step chooses from it.
    fn set_button_menu(&mut self, h, node: NodeId, f: ContextMenuFn) {}

    // toolbars (docs/toolbars.md): `h` is the window root's handle, so the backend walks from
    // it to the window. ONE bar per window, already composed from the window's own items and
    // whichever page chromes are showing — a backend draws what it has always drawn and never
    // has to know that a page contributed any of it. The bar arrives as EDITS, the way the view
    // tree arrives as insert/remove: `ToolbarOp::Remove`s, then `ToolbarOp::Insert`s in
    // ascending position, and an item no op names keeps its native widget (and a search field
    // its focus). A backend keeps a `ToolbarMirror` and puts each new item right after its
    // predecessor in the same group. Each item carries a `ToolbarPlacement` (its role on the
    // bar) and a `ToolbarColumn` (which pane of a split it came from); a backend honors what it
    // can express and DROPS the rest, never the item. `update_toolbar` is the targeted path a
    // value takes — a toggle, a search's text, and since 2026-10 an item's words and a search's
    // prompt (`ToolbarPatch::Label`/`Placeholder`, a language change). Defaulted no-ops.
    fn edit_toolbar(&mut self, h, ops: &[ToolbarOp]) {}
    fn update_toolbar(&mut self, h, patch: &ToolbarPatch) {}
    // Show/hide the window's `nav(Sidebar)` pane — what the reserved
    // `day_spec::SIDEBAR_TOGGLE_ID` item drives. A DUTY rather than a dispatch id, because that
    // item carries no app closure: the native button and dayscript's `toolbar:` step both land
    // here, so a walkthrough exercises the path a click takes. `false` = no sidebar in this
    // window. Defaulted, so a backend without one needs no code.
    fn toggle_sidebar(&mut self, host: &Self::Handle) -> bool { false }
    // Press the platform's own back affordance on the innermost host with a page to pop —
    // the native path a real tap runs (the bar's shouldPop, the pop, the backend's report to
    // Day), which `nav_back()`, Day's rail, never reaches. dayscript's
    // `nav_back: { native: true }` drives it (2026-09, docs/navigation.md). Defaulted.
    fn native_back(&mut self) -> bool { false }
    // Take or release the platform's system back for the app's `on_system_back` handlers:
    // day-core arms it while one is enabled, and a back no native container consumed arrives
    // as `NavBack` on WINDOW_NODE. Android: an OnBackPressedCallback beneath all of Day's;
    // HarmonyOS: the entry page's onBackPress (2026-11, docs/navigation.md). Defaulted.
    fn set_system_back(&mut self, armed: bool) {}

    // Contextual feedback (docs/dialogs.md). Each anchored popup mounts Day content in a
    // scope under its trigger. Its parentless native container is a separate layout root.
    // The toolkit supplies the presentation and sends PopoverDismissed to the unique
    // content node on outside dismissal. When content or window bounds change, the tree
    // remeasures the existing panel and resizes its native host without rebuilding its scope.
    // Programmatic close detaches the native host before releasing the content. A late event
    // addresses only the retired node generation.
    // Tooltips follow IntoText and survive native backing replacements. Touch help uses the
    // same anchored surface where a toolkit has no long-press tooltip. Toasts resolve
    // their text once and follow the current window and the toolkit's dismissal timer.
    // AppKit places the toast in a click-through overlay that tracks the content view's
    // bounds as title bars, toolbars and document tabs shift the client origin.
    // presentation (docs/dialogs.md, docs/files.md): alerts/confirm/prompt/sheets/pickers
    fn present(&mut self, req: u64, spec: &present::PresentSpec) {}
    fn dismiss(&mut self, req: u64) {}
    fn open_url(&mut self, url: &str) {}   // system browser/handler for the `link` piece (§5.3)
    // Current OS associations and explicit-handler opening (docs/applications.md).
    fn application_handlers(&mut self, query: &HandlerQuery) -> Result<ApplicationHandlers, ApplicationError>;
    fn open_url_with_application(&mut self, url: &str, application: &str, completion: OpenApplicationCompletion);
    fn defer_system_gestures(&mut self, edges: Edges) {}   // the shield union (docs/cover.md)
    fn set_status_bar_hidden(&mut self, hidden: bool) {}   // any mounted status_bar_hidden (Cap::StatusBarHidden)
    fn dark_mode(&mut self) -> bool {}     // current appearance, for app-painted opaque surfaces
    // UIKit host trait changes coalesce note_appearance_changed onto the main queue.
    // Read settled window traits (screen traits for a per-window override), not the
    // callback-scoped ambient collection, so reactive palettes follow system changes.
    fn reduce_motion(&mut self) -> bool { false } // the user's reduce-motion setting; a flip calls
                                                  // day_core::note_motion_changed (Cap::ReduceMotion, §8.4)
    fn text_scale(&mut self, style: Font) -> f64 { 1.0 } // the system text-size factor for a style;
                                                  // a change calls day_core::note_text_size_changed
                                                  // (day::text_scale(), Label::max_text_scale, §6.4)
    fn set_appearance(&mut self, dark: Option<bool>) {}  // runtime light/dark/system override (Cap::Appearance)

    // pillars
    fn set_a11y(&mut self, h, a11y: &A11yProps) {}                    // §13
    fn announce(&mut self, text: &str, urgent: bool) {}               // day::announce — speak through
                                                                      // the screen reader without
                                                                      // moving its focus
                                                                      // (Cap::Announce, docs/accessibility.md)
    fn read_native(&self, h) -> NativeSnapshot { … }                  // the widget's own state read
                                                                      // back (a11y group, text,
                                                                      // value, checked, enabled,
                                                                      // visible, frame) for
                                                                      // a11y_audit + assert_native
    fn read_displayed(&self, h) -> Displayed { … }                    // what the widget shows NOW,
                                                                      // mid-animation included
                                                                      // (opacity, frame, translation,
                                                                      // background) for
                                                                      // assert_displayed (§8.4)
    fn replay(&mut self, h, ops: &[DrawOp], size: Size) {}            // canvas §11 — `DrawOp::Stamp`
                                                                      // is ONE op for many copies
                                                                      // of a shape (docs/canvas.md
                                                                      // "Stamping")
    fn replay_shared(&mut self, h, ops: &Rc<Vec<DrawOp>>, size) { … } // what day-core calls: the
                                                                      // same list, kept without a
                                                                      // copy by a toolkit that
                                                                      // paints from the ops later;
                                                                      // defaults to `replay`
    fn font_families(&mut self) -> Vec<FontFamilyInfo> { … }          // the platform font list (Cap::FontList, docs/fonts.md)
    fn measure_text(&mut self, text, size, font: &CanvasFont) -> Option<TextMetrics> { … } // canvas text metrics
                                                                      // — the LINE box, the cap
                                                                      // height and the INK box;
                                                                      // memoized above the seam
                                                                      // (pure in text/size/font),
                                                                      // docs/fonts.md
    // raster images from bytes (docs/images.md) — Cap::ImageDecode /
    // Cap::ImageEncode / Cap::ImageProperties. The defaults are no-ops rather than refusals: a
    // default body cannot reach the per-backend event sink, so day-core probes the Cap and
    // answers `Unsupported` itself.
    fn decode_image(&mut self, req: u64, id: BitmapId, bytes: &[u8]) {}   // → Event::ImageDecoded
    fn image_info(&mut self, id: BitmapId) -> Option<BitmapInfo> { None } // pixels, scale, format, alpha
    fn image_properties(&mut self, id: BitmapId) -> Option<ImageProperties> { None } // EXIF & co.
    fn encode_image(&mut self, req: u64, id: BitmapId, spec: &EncodeSpec) {} // → Event::ImageEncoded
    fn encode_formats(&mut self) -> Vec<ImageFormat> { Vec::new() }       // every platform reads
                                                                          // more than it writes
    fn release_image(&mut self, id: BitmapId) {}                          // the handle's last drop
    // canvas export (docs/canvas.md "Exporting") — Cap::CanvasBitmap / Cap::CanvasPdf. The
    // painter `replay` uses, pointed at an offscreen surface; day-core validates the size,
    // enforces 16,384 px a side and 64 MP, and probes the Cap before calling either.
    fn render_bitmap(&mut self, req, id: BitmapId, ops: &[DrawOp], size, scale) {} // → Event::BitmapRendered;
                                                                          // stored like a decode
    fn render_pdf(&mut self, req, pages: &[PdfPage], info: &PdfInfo) {}  // → Event::PdfRendered;
                                                                          // native writers only
    fn snapshot_window(&mut self) -> Result<Vec<u8>, String> { … }    // dayscript §14, docs/window-image.md
    fn snapshot_window_chrome(&mut self) -> Result<Vec<u8>, String> { … } // + titlebar/status bar
    fn snapshot_origin(&mut self, root: &Self::Handle) -> Option<Point> { None } // root's place in the capture
    fn ui_idle(&mut self) -> bool { true }                            // transitions settled? (screenshots)

    // app lifecycle (docs/lifecycle.md)
    fn supports_lifecycle(&self, phase: Lifecycle) -> bool { … }
    fn on_suspend(&mut self) {}  fn on_resume(&mut self) {}  fn on_memory_warning(&mut self) {}

    // adoption of foreign native handles (external piece renderers, §15)
    fn adopt(&mut self, raw: RawHandle) -> Self::Handle { … }
}

pub trait Platform: Toolkit {
    const TARGET: &'static str;    // "macos-appkit" — a process constant
    const TOOLKIT: &'static str;   // "appkit"
    fn run(self, options: WindowOptions, ready: Box<dyn FnOnce(Self, Self::Handle, Size)>);
    fn post(f: Box<dyn FnOnce() + Send>);          // the one cross-thread door (§3.3)
    fn post_delayed(ms: u32, f: Box<dyn FnOnce() + Send>) { … } // the timer door behind
                                                   // `day::sleep(ms)` (docs/async.md): every
                                                   // backend overrides it with the loop's own
                                                   // timer; the default (thread + sleep + post)
                                                   // is a logged fallback for backends without one.
    fn locale_hints(&self) -> Vec<String> { … }    // ORDERED OS preference list (fluent-langneg)
}
```

One deliberate simplification against the original design: the `AppCx`/`create_window`
multi-window seam was **not** built for v1 — `day::launch(root)` + `WindowOptions` stayed the
whole windowing surface, and dialogs/menus arrived as their own duties instead of flowing
through window creation.

> [!NOTE]
> Revised 2026-08: **secondary windows shipped** ([docs/windows.md](docs/windows.md)) as the evolution policy
> below prescribes — five defaulted `Toolkit` duties (`open_window` answering
> `WindowOpenReply::{Open, Pending, Unsupported}`, `close_window`, `focus_window`,
> `set_window_title`, `snapshot_window_of`), `Cap::MultiWindow`, and
> `Event::{WindowClosed, WindowFocused}` on the window's root node. The tree stayed
> SINGULAR: a second window's content container is adopted as an additional boundary root
> (multi-ROOT, not the once-sketched tree-per-window), so `with_tree`, `find_by_id`, and
> dayscript work across windows unchanged. `day::open_window(options, build)` (key and kind on the options) is the app API
> (open-or-focus singletons), `day::register_preferences*`/`open_preferences` the settings
> paradigm behind the auto Settings…/⌘, menu item, `register_new_window` the File ▸ New
> Window / macOS tab-bar "+" builder. Native on the desktop backends AND the
> mobile ones — iPad UIScenes (day-toolkit-uikit runs the scene lifecycle), Android document-style
> activity instances, OHOS multiton ability instances; iPhone, the Preferences kind on
> mobile, and web present the content as a fullscreen cover in the primary window.
>
> Revised 2026-10: **About and the updater command** joined the same registration family
> ([docs/settings.md](docs/settings.md)): `WindowKind::About` (the panel chrome of
> `Preferences`, `WindowKind::is_panel`), `day::register_about`/`register_about_window`/
> `open_about` behind `MenuRole::About` (AppKit's stock Info.plist panel only until an app
> registers), and `MenuRole::CheckForUpdates` behind `day::register_check_for_updates`,
> placed under About in the macOS App menu and in Help elsewhere. day-core injects both into
> the default bar and an installed `app_menu` the way it injects Settings…. Apps reach all of
> it through `day-piece-settings`, which also chooses the mobile navigation presentation.
>
> Revised 2026-10: on GTK the panel kinds are **dialogs over the app window**, not windows
> (`AdwPreferencesDialog` for `Preferences`, an `AdwDialog` with a header bar for `About`),
> which is what GNOME does with them. The duties keep their meaning on that host: the
> `open_window` reply is still a content container, `close_window` closes the dialog and its
> `closed` signal is the `WindowClosed` confirm, `fit_window` is the dialog's content size,
> `snapshot_window_of` renders the dialog, and `apply_window` is ignored
> ([docs/windows.md](docs/windows.md)). The settings piece fills the preferences dialog with
> its own pages (`day_toolkit_gtk::preferences_dialog_of`) and pushes navigate rows' pages into it.
> On macOS the same dialogs are presented as windows of their own (where a Mac keeps
> Preferences, and where a piece's Cocoa view in the GTK window would cover an in-window
> sheet); on Linux they are the sheet.
> GTK settings action rows keep a nonzero DayScript target while idle. For an action with a
> busy signal, the suffix that carries its element ID retains a 1×1 minimum when the spinner
> is absent; native row activation and scripted taps run the same guarded action.

> [!NOTE]
> Revised 2026-10: **window properties, chrome and the app's presence outside its windows
> shipped** (the Desktop Shell work) as defaulted duties: `apply_window(host, &WindowChange)`
> (display state, content protection, frame, limits, level, workspaces, taskbar, title-bar
> controls, visibility, per-window appearance, attention), `window_frame`, `monitors`,
> `set_drag_region` (per node), `set_dock_menu`, `set_status_items`, `set_app_progress`,
> `set_dock_visible`, `set_keep_running` and `set_launcher_shortcuts`, plus
> `Event::WindowStateChanged` (bridge kind 34) and `WindowOptions::{tabbing, chrome,
> background, shadow, resizable, placement, max_size, remember_frame}`. Caps: `WindowStates`,
> `WindowFullscreen`, `ContentProtection`, `WindowTabbing`, `DockMenu`, `WindowGeometry`,
> `WindowPosition`, `WindowLevel`, `WindowAppearance`, `RequestAttention`, `FramelessWindow`,
> `OverlayTitleBar`, `TransparentWindow`, `WindowMaterial`, `DragRegion`, `StatusItem`,
> `AppProgress`, `DockVisibility`, `Monitors`, `DynamicShortcuts`. A window's `state()` is a
> two-way signal the platform settles; the primary window took the same per-window path as the
> others. Linux talks to its tray host and launcher through the std-only `day-platform-linux` crate.
> Normative docs: [docs/windows.md](docs/windows.md), [docs/window-chrome.md](docs/window-chrome.md),
> [docs/status-item.md](docs/status-item.md), [docs/menus.md](docs/menus.md#dock-menu),
> [docs/deep-links.md](docs/deep-links.md).

> [!NOTE]
> Revised 2026-10: document tabs add defaulted `Toolkit::{native_window_tabs,
> native_document_tabs, group_windows, window_tab_order}` duties. AppKit and macOS Qt can
> group OS windows; GTK uses its in-window AdwTabView, including on macOS. `NavPatch::Reorder`
> permutes resident pages; `DocumentTabsPatch` changes chrome without replacing content.
> `TreeOps::reparent` preserves the document subtree and scope while rejecting cycles and
> window roots. `DocumentWindow` follows its toolbar contributions; `set_content_scope`
> makes commands resolve in the focused document. Focused ambient lookup invalidates reactive
> menus on window activation and content-scope changes. Explicit focus requests update command
> routing even if the OS omits a key-window notification. Dedicated document hosts can opt into
> `hide_when_empty(true)` to remain hidden after the final document closes, preserving their
> scopes for later New Window/New Tab actions without revealing an empty owner window. Native order sync runs on focus and close,
> without a frame-clock subscription. The Qt bridge lives in `crates/day-platform-macos`, so
> day-core has no AppKit dependencies. `ButtonProps::selected` / `ButtonPatch::Selected` carry
> a button's native selected state (the strip's current tab is a selected button, not a
> disabled one), `Role::{Tab, TabList}` and `A11yProps::selected` name it to assistive tech,
> and `NativeSnapshot::checked` reads it back. Qt parks the nav host's sidebar page under its
> `QTabWidget` instead of hiding it at tab 0, so native tab indices are destination indices.
> AppKit pins secondary-window client coordinates below the native title/toolbar at creation,
> then re-pins all members and reports usable sizes after grouping adds the tab strip.
> These transitions cannot depend on a subsequent `windowDidResize` notification: otherwise
> live document controls remain focusable but draw underneath the native chrome.
> Key lookup excludes native windows with a pending close: reopening the same key builds a
> new window, and the old window's eventual close confirmation disposes only its own content.
> This lets repeated composed/native tab switches remount resident document content instead
> of returning a closing window whose focus request is ignored. Dismissing fallback covers
> remain reusable: reopening reverses their hide transition. Regression coverage includes
> `native_key_reopened_before_close_confirmation_builds_a_new_window`,
> `cover_reopened_mid_dismiss_reverses_instead_of_going_blank`, and the native conformance case
> `document-tabs-presentation-switch-keeps-content`.
> `native_document_layout` checks the client origin before and after native grouping.
> Its 60-second watchdog allows for Foundation's main-bundle discovery scanning Cargo's
> cached `deps` directory during startup; CI runs the test directly through Cargo.
> See [navigation](docs/navigation.md#document-tabs)
> and [document-window lifecycle](docs/windows.md#document-window-tabs).

`WindowOptions::start_hidden` defaults to false. AppKit honors it for both the initial host and
secondary windows: native creation and root mounting still happen, but the window is not
ordered front and a hidden initial launch does not activate the app. The root, timers and
status items remain live, and `initial_window().set_visible(true)` can reveal the host later.
Keep-running policy and window ownership are unchanged; this is hidden startup, not a
window-free tree. Preferences should use separate default-visible options. Other backends
currently ignore the flag. See [docs/status-item.md](docs/status-item.md#menu-bar-apps-on-macos)
and the AppKit `native_window_visibility` regression for native launch/show behavior.

AppKit status menus bracket native tracking with day-core's `begin_menu_tracking` and
`end_menu_tracking`. Core retains the installed spec and action ids while tracking, coalesces
rebuilds to the latest pending spec, and reclaims superseded pending handlers. The native
delegate defers the end hook to the next main-loop turn: `menuDidClose:` precedes the selected
item's action, so releasing handlers in that callback would lose the click. The entire status
item (including its raster/title) waits until tracking ends; other status items keep updating.
Generation tokens reject delayed close callbacks from an earlier session or a removed item.
Removal discards pending work. Other backends retain their existing update behavior. The pieces'
mock regressions `status_menu_tracking_preserves_selection_and_reclaims_superseded_handlers`
and `status_menu_delayed_close_cannot_end_a_new_tracking_session` cover selection, coalescing,
closure lifetime, reopening and removal; see [docs/status-item.md](docs/status-item.md).

Status items also accept an owned runtime raster through `StatusItem::raster(StatusImage)`.
`StatusImage::rgba` validates tightly packed top-down straight-alpha sRGB RGBA8 bytes and a
positive finite pixels-per-point scale, rejecting inconsistent dimensions, buffers over 16 MiB
and logical dimensions over 4096 points. The spec retains shared bytes independently of any
window or decoded-bitmap registry. AppKit copies them into an sRGB `NSBitmapImageRep` owned by
an `NSImage`, preserving width/aspect ratio and fitting only heights above 18 points. Pixel
changes replace the native image; menu/tooltip-only changes reuse it; removal releases both
source and native storage. The tooltip labels the native accessibility element. Other backends
ignore the optional raster and continue to use the existing glyph/title fallback, so
`Cap::StatusItem` is not a runtime-image capability claim. Contracts and fallback guidance are
in [status-item.md](docs/status-item.md#runtime-status-images-on-macos); regression coverage is
`status_image_tests` in day-spec, `status_raster_updates_preserve_fallback_and_outlive_the_source_buffer`
in the pieces' mock suite, and `runtime_raster_keeps_wide_retina_size_and_straight_alpha_pixels`
in AppKit.

**Evolution policy (held in practice):** every duty added after the freeze ships with a default
no-op/`Unsupported` body — gestures, focus, lists, menus, presentation, lifecycle, `read_a11y`
(since widened into `read_native`), and `ui_idle` all arrived that way, and no backend broke.

`Props` is `&dyn Any` downcast to the piece's typed descriptor (e.g. `LabelProps`) — **zero
serialization between Rust and Rust-implemented backends**; patches are sparse (only changed
fields). The native boundaries that must encode (JNI, the C++ shims) use small packed frames
and primitives, never text formats.

### §8.2 The open renderer registry

> [!IMPORTANT]
> **Status: shipped as the linkme layer.** Each backend exposes a `RENDERERS` distributed
> slice (`#[distributed_slice(day_toolkit_appkit::RENDERERS)] …`) that external piece crates populate;
> the `day-spec` `Registry` folds them in at toolkit init. The layered hardening below — the
> generated Rust registrant and the required-kinds startup completeness check — was **not
> built**; release builds (including the packed iOS app) had not hit the dead-strip problem —
> until the windows-gnu dev combos did (2026-07): MinGW ld drops a piece's registration static
> when its codegen unit exports nothing else referenced, so on `windows-qt`/`windows-gtk` several
> external pieces render placeholder leaves (which crates survive is link-order luck; MSVC keeps
> `#[used]` statics via `/INCLUDE`, so `windows-winui` and `windows-xaml` are unaffected). The
> showcase walkthrough's `assert_no_placeholders` ledger records the affected kinds per target; the layered hardening
> below is the designed fix and is now motivated by a real failure, not a hypothetical.
> **Outcome (2026-10):** the MinGW targets were removed (see the note at the end of this section),
> so no target Day builds links with GNU `ld` on COFF any more.
>
> **web-dom is the exception (2026-07):** `linkme`'s `#[distributed_slice]` refuses to compile for
> `wasm32-unknown-unknown` ("distributed_slice is not implemented for this platform", 0.3.36 and
> 0.3.37), so `day-toolkit-dom` carries a runtime registry instead — a `thread_local` `Registry<Dom>` plus
> `day_toolkit_dom::register_renderer(fn() -> Renderer<Dom>)`, idempotent per kind and consulted at all
> three dispatch points (realize, update, measure) before the placeholder leaf. Pieces call it from
> their own constructor, which necessarily runs before the node they return is realized. That is
> layer 1 above (the idempotent `register()`) arriving on the one backend that had no choice, and it
> needs no link-time trick because a wasm module has a single deterministic init path. First
> consumer: `day-piece-media` ([docs/media.md](docs/media.md)).

> [!NOTE]
> **Built-in kinds are an enum, extension kinds stay strings (2026-08).** `PieceKind` is still the
> interned `&'static str` the registry keys on, but the kinds Day itself defines are now generated —
> together with their string keys and the `kinds::*` constants — from one `builtin_kinds!` table in
> day-spec, which emits a plain (deliberately NOT `#[non_exhaustive]`) `Builtin` enum. Every backend
> dispatches `match Builtin::from_key(kind)`, so the built-in arms are checked for exhaustiveness and
> the `None` arm is exactly the extension path described above. Adding a built-in kind is therefore a
> compile error in all eight backends until each one decides how to realize it, instead of silently
> degrading to a placeholder leaf at runtime. `Builtin::ListCell` shares the `None` arm: a recycled
> row's anchor is ADOPTED from the native list (`Toolkit::adopt`), never realized. The enum is plain
> because the guarantee is the point — a new built-in kind genuinely is a new duty for every backend,
> so it should break the build rather than pass semver-quietly.

Registration was designed **layered** so that `linkme` is a convenience, not a correctness mechanism (the
bare `use crate as _;` anchor is a link-time gamble under iOS `-dead_strip` + LTO, and a
startup-time completeness check is impossible if the registry itself is the only source of truth):

1. Every piece API crate exposes an idempotent `pub fn register()` and contributes a **required
   kinds** manifest entry, making the startup check — required kinds minus available renderers —
   implementable in **all** profiles: debug panics listing the missing (kind, toolkit) pairs;
   release logs loudly and shows an error surface. Never a mid-session surprise.
2. For app targets built by `day build`, tier-1 registration calls are folded into the
   **generated Rust registrant** (the same generated-registrant pattern as dayffi, [§15.3](#153-dayffi-the-c-abi-superseded--never-built)) — fully
   deterministic, dead-strip-proof.
3. The `linkme` distributed slice remains for zero-setup unit tests and pure-cargo development
   (pane's proven mechanism, kept as the ergonomic layer).

CI includes a release+LTO ios-uikit build of showcase + day-pieces that asserts via
dayscript that the externally-registered piece actually rendered ([§20](#20-continuous-integration)).

> [!NOTE]
> **Where the gamble bit (2026-09):** the MinGW targets (windows-qt, windows-gtk). A
> registration is a `#[used]` static in the slice's link section, referenced by nothing the app
> calls. ELF and Mach-O objects carry a retain flag the linker's dead-strip honors and MSVC gets
> an `/INCLUDE` directive, but COFF linked by GNU `ld` has none, so rustc's `--gc-sections`
> discards the section — which pieces rendered was luck, moving between commits (the stepper
> joined the missing after 30575556). `day build` now links those two targets with
> `--no-gc-sections` (`day-cli/src/ops.rs`, `apply_mingw_registration_guard`) at the cost of a
> larger binary; `#[used(linker)]` would be the precise answer and is nightly-only. The Xcode
> host projects `-force_load` the Rust archive on Apple for the selective-loading half of the
> same problem. The generated registrant (item 2 above) remains the design; this is the
> mitigation shipped ahead of it.
>
> **Outcome (2026-10): the MinGW targets are gone.** The guard was not enough: the
> `host-test (windows-gnu)` job, which linked day's own tests the same way, still lost whole
> modules of `#[day::test]` cases between runs of the same code. Rather than keep chasing a linker
> no shipped target needed, `windows-gtk` and `windows-qt` were removed with the guard, the
> windows-gnu job and every MSYS2 setup step; a Windows developer who wants GTK or Qt runs
> `linux-gtk` or `linux-qt` under WSL 2.

### §8.3 Events

Qt pane and list-viewport resize filters defer and coalesce their notifications through
a context-bound `QTimer::singleShot`. Qt can deliver pending resize events from inside
`QGraphicsEffect::sourcePixmap`, while a backing store is being painted. Entering Day's event
pump there can drain unrelated actions, replace native WebViews and destroy that backing
store mid-paint. The notification reads the latest geometry after the native event returns;
disposing the filter cancels delivery, and a weak host pointer protects independently
disposed hosts. The [native resize regression](crates/day-toolkit-qt-sys/tests/resize.cpp) runs in
the Qt toolkit CI job and covers coalescing and both disposal paths.

> [!NOTE]
> The numeric event-kind wire table for the trampoline backends (Android JNI, ArkUI C-FFI)
> lives in `day_spec::bridge::BridgeKind`; the Java/C++ constants mirror it and parity tests
> hold them together (2026-07 — after a kind collision silently swallowed the resize rail).
> Additions since: `BridgeKind::SafeArea = 19` (2026-07) feeds `day_core::set_safe_area` from an
> edge-to-edge backend — px insets in `text`, no `Event` emitted — and `NavPatch::Pushed` gained
> an `immersive: bool`. `NavPageProps::immersive` now also carries the choice at page creation
> (including a standalone stack root). UIKit and edge-to-edge Material keep native navigation
> controls over the content; desktop backends retain standard chrome. The layout reference and
> [docs/navigation.md](docs/navigation.md) are normative. The built-in facts that rode `Event::Custom` tags became
> typed variants (2026-08): `ListReorder`/`ListDelete` (the list piece's deferred commit echoes,
> [docs/list.md](docs/list.md)), `Event::Undo { redo }` with `BridgeKind::UndoInvoked = 28` (the undo bridge's
> up direction, 2026-08 — emitted only by native fronts), `Event::Edit(EditOp)` (the edit
> bridge's up direction, 2026-08 — the platform's Cut/Copy/Paste route, [docs/menus.md](docs/menus.md)) and `CoverHidden` ([docs/cover.md](docs/cover.md); `BridgeKind::CoverHidden = 26` on the
> trampoline wire), while warm deep links now arrive as the existing `RouteRequested` — leaving
> `Custom` purely piece-defined. `BridgeKind::ListActivated = 31` carries the activated row
> index as `Event::ListActivated`; recording and replay use the `activate` step.
> `BridgeKind::FoldChanged = 38` (2026-12) feeds `day_core::set_window_fold` from Android's
> WindowManager: px bounds against the Day root, the window size and the posture flags in
> `text`, empty for no fold, node 0 for the primary window; no `Event` is emitted
> ([docs/size-classes.md](docs/size-classes.md) "Folds").
> `BridgeKind::ToolbarChanged = 30` (2026-09) carries a phone
> toolbar item's toggle state or chosen segment up as `Event::ToolbarChanged`, now that the window
> toolbar rides the mobile navigation chrome — the navigation bar on UIKit, the app bar on Android,
> in both cases the bar the page already has rather than a second one below it. A window whose
> content has no navigation host supplies its own bar. UIKit hosts the content in a single-page
> `UINavigationController` so the system can position its navigation and bottom toolbar items.
> Android adds a `MaterialToolbar` above the content: the app's
> `Cap::Toolbar` probe ran before the window was built, so answering `Native` and then placing
> nothing left a canvas app with no commands at all (2026-09; `Cap::Toolbar` is Native on six
> backends; [docs/toolbars.md](docs/toolbars.md)). `LinkActivated(String)` joined them for styled text runs (2026-08,
[docs/text-runs.md](docs/text-runs.md)): `Cap::TextRuns` is Native on all eight backends,
`Cap::TextLinks` on seven; ArkUI remains unwired. The generated
[coverage matrix](docs/coverage-matrix.md) records these answers; regenerate it with
`scripts/ci/coverage-matrix.sh` whenever a backend's capability support changes.
AppKit's `DayLabel` subclasses `NSTextField`
and implements the field editor's `textView:clickedOnLink:atIndex:` callback directly. A separate
control delegate does not receive that callback and lets macOS try to open `#route` as an external
URL (system error -50). The subclass reports `LinkActivated` and returns handled, retaining
native layout, selection and hit testing. Every label uses it, so reactive links work without
replacing the native handle; link removal restores the explicit selection setting. The
[native field-editor regression](crates/day-toolkit-appkit/tests/native_links.rs) exercises initial and
reactively added links on the process main thread without Accessibility automation.

```rust
pub enum Event {
    Pressed,                                  // button
    TextChanged(String), Submitted,
    ToggleChanged(bool),
    ValueChanged(f64),                        // slider et al.
    SelectionChanged(i64),                    // pickers, tabs, nav lists
    SelectionSet(Vec<i64>),                   // multi-select lists (docs/list.md)
    ListActivated(usize),                     // invoke a row independently of selection
    FocusChanged(bool),                       // docs/focus.md
    Tap(Point), LongPress(Point), DoubleTap(Point),
    Press { pressed, location },              // press-in / press-out (docs/gestures.md)
    Touches(Vec<Touch>),                      // raw contacts: id, phase, location, pressure, kind
    GestureVelocity { kind, velocity },       // a recognizer's own release velocity, sent
                                              //   before the drag's or pan's `Ended`
    PointerKindChanged(PointerKind),          // on WINDOW_NODE → day::primary_pointer()
    ContextMenu { local, window },            // a reported summon — the composed menu
                                              // presents at `window` (docs/menus.md)
    Drag { phase, location, translation },    // docs/shapes.md gestures
    Pinch { phase, scale, location },         // trackpad/touch zoom (docs/canvas.md)
    Rotate { phase, rotation, location },     // trackpad/touch turn, radians (docs/canvas.md)
    Pan { phase, delta, location },           // two-finger scroll/pan (docs/canvas.md)
    ScrollChanged(Point),                     // §7.6: a tracking scroll's content offset
    ScrollPhase(ScrollPhase),                 // §7.6: Idle/Dragging/Coasting, user-driven only
    ScrollZoomed(f64),                        // §7.6: a zooming scroll's scale
    ListViewport { rows, end_distance },      // raised by day-core from ListSource::viewport:
                                              // the visible items and the distance to the end
    ListReaderScrolled,                       // raised by day-core from ListSource::reader_scroll:
                                              // the reader took the list (ends follow_end)
    FrameChanged(Size),                       // canvas re-record; nav pane size reports
    NavBack { already_popped: bool },         // native back (docs/navigation.md); on
                                              //   WINDOW_NODE, the app handlers' system back
    Key(KeyEvent),                            // typed Key + Modifiers + KeyPhase (docs/menus.md)
    WindowResized(Size),
    PresentResult { req, result },            // modal answers (docs/dialogs.md)
    ImageDecoded { req, result },             // a decode answered (docs/images.md); in-process
    ImageEncoded { req, result },             // only — neither crosses a BridgeKind, because
                                              // bytes never ride the event wire
    BitmapRendered { req, result },           // a canvas export answered (docs/canvas.md);
    PdfRendered { req, result },              // in-process only, like the two above
    MenuAction(u64),                          // docs/menus.md
    Lifecycle(Lifecycle),                     // docs/lifecycle.md; DidExit is the last phase,
                                              // after which day-core writes its exit line
    ListReorder { from: usize, to: usize },   // committed native row drag (docs/list.md)
    NavRegroup { from, section, before },     // a regrouping sidebar's drop across headers,
                                              // item indices (docs/navigation.md)
    ListDelete(usize),                        // committed swipe-delete (docs/list.md)
    ListSwipe { index, edge, action },        // activated swipe action (docs/list.md)
    TreeExpanded { token, expanded },         // native disclosure (docs/tree.md)
    TreeMove { token, parent, index },        // committed native tree drag (docs/tree.md)
    TreeSelection(Vec<u64>),                  // tree selection, full token set (docs/tree.md)
    CoverHidden,                              // cover hide transition finished (docs/cover.md)
    LinkActivated(String),                    // a styled run's link (docs/text-runs.md)
    TextSelected { start, end },              // a selectable label's selection, bytes into the
                                              // displayed text (Cap::LabelSelection, docs/text.md)
    InspectorChanged(bool),                   // native pane show/hide (docs/inspector.md)
    Custom { tag: &'static str, num: f64, text: String },  // open piece-defined channel (§8.2)
}
```

(`Custom` shipped with a primitive `num`/`text` payload rather than the designed
`DayValue` tree — [§15](#15-extensibility-pieces-parts-and-tweaks) explains; `tag` is empty for events crossing a native boundary.)

> [!NOTE]
> `Rotate { phase, rotation, location }` (2026-11) is the pinch's twin, for a canvas that turns
> what it shows (a map's bearing): radians, cumulative within a gesture, clockwise positive on
> screen, with a trackpad's lone rotate tick as a `Changed` carrying its own angle. It comes with
> `GestureKind::Rotate`, `Decorate::on_rotate` and the dayscript `rotate` step; every backend
> runs it alongside the pinch rather than competing with it ([docs/canvas.md](docs/canvas.md) "Zoom and pan").

> [!NOTE]
> The input events grew in 2026-11 ([docs/gestures.md](docs/gestures.md), [docs/menus.md](docs/menus.md) "Keys").
> `KeyEvent` is `{ key: Key, modifiers: Modifiers, text, phase: KeyPhase }`: a typed key in
> place of the web-name string, a modifier set in place of the `u8` mask, and a phase so a
> release and an auto-repeat are told from a press (`Cap::KeyPhases`). The names stay text at
> the wire (`BridgeKind::Key`), in a menu `Shortcut` and in a dayscript `key:` step, and convert
> there. `DoubleTap`, `Press`, `Touches`, `GestureVelocity` and `PointerKindChanged` are new;
> the unused `Pointer(PointerEvent)` is gone. Every event passes through
> `day_core::gesture::route` before its handlers run: it measures drag and pan velocity,
> derives press, long press, double tap and a one-contact touch list where
> `Toolkit::gesture_support` answers `Unsupported`, withholds the cross-axis drags of
> `on_drag_along`, and drops the input of a subtree under `.enabled(false)`. The numeric wire
> carries the new gestures as further `BridgeKind::Gesture` codes (`bridge::gesture`), so no
> kind number was added.

The single sink keeps the backend ignorant of closures/lifetimes (day-core owns the `NodeId →
handlers` table) — this is the shape that made pane's six backends small. The sink contract is
enqueue-only ([§8.1](#81-the-toolkit-trait)); handlers run under their registration scope ([§4.3](#43-scopes-and-disposal)).

<a id="84-animation-reserved-hooks--still-unimplemented"></a>

### §8.4 Animation and display frames

> [!NOTE]
> **Status: shipped (2026-07; XAML 2026-08; the whole `AnimSpec` contract on every toolkit
> 2026-11), except the `.transition` enter/exit surface.** `with_animation(spec, || …)` exists
> (day-core `anim.rs`) and threads `AnimSpec` through
> `set_frame`/`set_opacity`/`set_transform`/`update`; the backends execute opacity and
> transform changes natively (the showcase Animation page drives every channel at once).
> An animated background-color `update` interpolates on UIKit and XAML: `UIView.backgroundColor`
> is a CALayer property that UIKit's own animator tweens on the render server, and XAML's
> fill is a `SolidColorBrush` Day owns, which a `ColorAnimation` tweens given
> `EnableDependentAnimation` (brush color is not GPU-composited, unlike opacity and the
> `CompositeTransform` channels). The AppKit backend paints its fill in `drawRect` (so
> dynamic system colors re-resolve per appearance), which Core Animation cannot interpolate
> — and per §0.3 Day does not tick its own animations for native widgets — so there, and on
> the remaining backends, the color applies at commit. The `.transition` enter/exit surface
> remains unimplemented.
>
> **The `AnimSpec` contract and `day::motion` (2026-11).** The spec's fields were carried to
> every toolkit but read by few: delay, repeat and autoreverse only by ArkUI (and delay by the
> web), and a spring was a fixed-duration overshoot curve everywhere. The contract is now
> written down (below, and on `day_spec::AnimSpec`), a spring is its closed-form response with
> its settle time as the cycle's duration (`AnimSpec::spring(0.4, 0.8)` lasts about 0.59 s where
> it lasted 0.4 s), `AnimSpec::sample`/`keyframes` and `Curve::spring_constants` give every
> toolkit the same timeline to play, and `Toolkit::read_displayed` with the `assert_displayed`
> step lets the `animation-*` conformance cases read a property mid-flight. An animated
> background color is part of the contract on every toolkit, which supersedes the paragraph
> above about UIKit and XAML being the only two. All eight toolkits play the contract: Core
> Animation layer animations on AppKit and UIKit, `ValueAnimator` on Android, Qt's animation
> framework, XAML storyboards, ArkUI's `animateTo`, Web Animations in the browser, and on GTK,
> which has no property animator, Day stepping each property on the frame clock. Every toolkit
> but ArkUI reads a value mid-flight. The per-toolkit detail is the "Toolkit support" table of
> [docs/tween.md](docs/tween.md). On the frame-driven side `day::motion` gained
> `Animated`, `Animation` and `Playing`, which replaced `day::tween`'s `Tweened`, `animate` and
> `Timing`; the legacy `frame_clock` piece and `add_frame_consumer` were removed.
>
> **AppKit transforms (2026-10).** The transform channel wrote the view's layer
> `affineTransform`, which AppKit re-syncs from the view for layer-backed views, so on current
> macOS no scale, rotation or offset ever showed (the conformance cases
> `translation-moves-*`, `scale-grows-drawing`, `rotation-turns-clockwise` caught it). It is now
> the view's own geometry (`apply_geometry`): the laid-out frame scaled about its center and
> moved by the translation, the bounds kept at the laid-out size so the content draws scaled,
> and `frameCenterRotation` for the rotation. Hit-testing therefore follows the drawing, as on
> UIKit. UIKit had the mirror-image fault: `set_frame` set `frame` on a transformed view, where
> `frame` is undefined, and UIKit fitted the transformed box back into the rect, cancelling the
> scale and offset; a transformed view now takes `bounds` size and `center` instead.
>
> **XAML (2026-08, shipped on windows-xaml; windows-winui runs the same code).**
> `set_opacity`/`set_transform` were the trait's defaulted no-ops until now, so scale, rotation, offset and opacity did nothing at all on Windows
> (the color still applied, which made the page look half-alive). Both are implemented as
> XAML `Storyboard`s: opacity on `UIElement.Opacity` and the transform channels on a
> `CompositeTransform` about the element's center — the same anchor AppKit's layer and Qt's
> painter transform use. Storyboards are kept per (element, property) and stopped before
> re-animating, since two live storyboards on one property fight and a stopped one snaps its
> property back; `FillBehavior::HoldEnd` keeps the settled value.
>
> **Generic frame scheduling (2026-09).** `day::frame` is the shared, window-scoped primitive
> for one-shot requests and continuous subscriptions, independent of canvas and piece mounting.
> `FrameClock` captures a window; RAII `FrameHandle`s cancel, pause, resume, or bind lifetime to a
> reactive scope. `Toolkit::request_frame(host, callback) -> CancelFrame` replaces the global
> `Platform::request_frame` seam so schedulers can associate a native window/view with the source.
> The driver coalesces clients per window, batches reactive writes, cancels when idle, suspends on
> backgrounding, resets delta on resume, and removes registrations on window close. Requests from
> callbacks start on a later frame; cancellation during dispatch suppresses the cancelled client.
> Native integer tickets reject late callbacks without dereferencing freed Rust closures.
> Handle cancellation/drop uses fallible TLS access during thread shutdown: native Quit may
> retain page or callback captures until the core root itself is being destroyed (notably GTK).
> Once that root is unavailable, cancellation is a no-op and registry destruction releases the
> remaining captures; ordinary runtime cancellation still removes demand and cancels the native
> source. The subprocess regression `handles_drop_during_core_tls_teardown` exercises active
> and paused handles owned by the dying root without depending on TLS key destruction order.
> On macOS 14 and later, AppKit's display-link table can be destroyed while the core driver
> and reactive scopes are still alive. Each table entry invalidates its link on drop. A later
> scope cancellation removes the core callback and only looks up the native link if the table
> is still available. The AppKit `native_motion` test quits with a scoped frame pending.
>
> Native sources are CADisplayLink (AppKit 14+/UIKit), Core Video (AppKit 13), Choreographer
> (Android), CompositionTarget.Rendering (XAML), requestAnimationFrame (DOM), GTK widget
> tick callbacks, QWindow update requests (Qt), and OH_NativeVSync (ArkUI, marshaled to the UI
> loop). Day has no 16 ms frame timer fallback. Qt itself may use its internal timer where its
> platform plugin lacks vsync; Harmony uses a system source without an OS window-ID association.
> Hidden-window behavior follows native scheduling; retained offscreen pages must pause explicitly.
> Raw timestamps and unclamped per-client deltas are exposed, with zero delta at first/resumed
> delivery and optional presentation targets. (The `frame_clock` piece, which kept a legacy
> first-step/100 ms clamp over this driver, was removed in 2026-11: subscribe to the
> `FrameClock`.) See [docs/frames.md](docs/frames.md), core
> `frame.rs` regression tests, and the Showcase rainbow ball's fixed-step simulation and dayscript.

Native-widget animation stays **backend-executed**: Day passes intent through `AnimSpec` on
`set_frame`, `set_opacity`, `set_transform` and `update` ([§8.1](#81-the-toolkit-trait)), and the
toolkit plays it on its own animator.

**The `AnimSpec` contract** ([docs/tween.md](docs/tween.md) "The animation contract"; the
normative text is the doc comment on `day_spec::AnimSpec`). Every field means the same thing on
every toolkit: `delay_ms` holds the start value once before the first cycle; one cycle lasts
`duration_ms` and follows `curve`; the cycle plays `repeat + 1` times (`u32::MAX`: until the
property is next changed); `autoreverse` plays every second cycle backwards; a finite run rests
on the target whatever its last cycle did; a change to a property in flight starts from the value
on screen, and a change with no animation cancels the run. `Curve::Spring { response, damping }`
is a physical spring, the closed-form unit-step response `Curve::fraction` evaluates
(`response` = the period of the undamped oscillation, `damping` = the damping ratio), and
`AnimSpec::spring` sets `duration_ms` to its settle time (`Curve::settle_secs`), so a repeat or
an autoreverse of a spring has a definite length. `AnimSpec::sample(elapsed)` is the whole
timeline as a function. A toolkit with a spring animator takes `Curve::spring_constants`; every
other toolkit plays `AnimSpec::keyframes()`, the cycle sampled sixty times a second, so all of
them draw one curve. A container's solid fill (`ContainerPatch::Fill`) animates
like the other channels. `Toolkit::read_displayed` reports what a widget shows mid-flight and
the `assert_displayed` step ([§14](#14-scripting-dayscript), Appendix C) checks it;
the `animation-*` conformance cases compare it with `AnimSpec::sample` at the time really
elapsed, and a day-script test proves on the mock (whose animator is the contract, with an
`AnimFlaw` switch for each shortfall) that each case fails an animator that ignores the delay,
the repeat, the autoreverse, flattens a spring, or snaps a background.

**Frame-driven motion** ([docs/tween.md](docs/tween.md)) is the other path: `day::motion` steps
`Animated` values on the window's `FrameClock` and views or a canvas read them. `Animation`
composes timing, `AnimSpec` tweens, springs and decays that carry a value's velocity, delays,
sequences, parallels, staggers, repeats and loops; `start()` answers a `Playing` handle with
`stop`, `reset`, `on_end`, and an awaitable `Outcome`. The driver handles reduced motion and
scope disposal once, gives the unused part of a frame to the next step so sequences and loops
keep exact time, and resolves contention by ownership (the latest step or `set` to touch a value
owns it). All of a window's animations advance inside the frame clock's one batch per frame, so
a view bound to several animated values receives one `set_transform` per frame. It replaced the
earlier `Tweened`/`animate`/`Timing` trio of `day::tween`, which keeps `Lerp`, `stagger` and
`Pairs`. Handing a finite frame-driven animation of opacity or transform to the platform's
animator (so no per-frame signal write happens at all) is not done; measure before adding it.

General display scheduling is independent of both and shares the same native frame service. `.transition(anim)` for
`when`/`each` enter/exit remains a design sketch, not an implemented API.

**Reduced motion** ([docs/accessibility.md](docs/accessibility.md)): one gate in day-core,
`reduce_motion_now()`, decides for every animation Day drives. It is the user's system setting
(`Toolkit::reduce_motion`, re-read through `note_motion_changed` when a backend's observer
reports a flip; `Cap::ReduceMotion`) OR a launch that forced it: `DAY_REDUCE_MOTION=1`, and
`DAY_TEST_FAST=1` (`day launch --fast`), whose fast mode is nothing but this setting forced on.
Under it `resolve_anim` answers `None` so every property and frame transition lands at its
destination, a finite `day::motion` animation puts every value on its end state when it is
started (and on its next frame when the setting flips mid-flight), and programmatic scrolls
stop animating; an animation that never ends by itself (`repeat == u32::MAX`, `.looped()`: a
spinner) keeps going, since indeterminate motion is the only sign of work. Motion an app steps
by hand from `day::frame` is the app's own; `day::reduce_motion()` is the reactive
read it opts down with.

### §8.5 Panics and crashes

Crash reporting is an external compose Piece, [`day-piece-crash-reporter`](https://github.com/daybrite/day-piece-crash-reporter),
with independent releases and crates.io dependencies on Day. Its default `ui` feature
provides a localized consent banner with report review, Send, and Discard; disabling it leaves
the capture/storage/transport APIs available. The framework supplies public lifecycle and
contained-panic observer hooks, and `day_core::VERSION` identifies the linked runtime in reports.
The Android Java shim is discovered through the dependency's `[package.metadata.day.android]`.
Extraction preserves the schema-1 report format, `day-break` storage directory, `DAY_BREAK_*`
environment variables, Java/JNI names, and `dbreak-*` UI IDs. Day CLI diagnosis still reads
those legacy paths without depending on the optional reporter. Tests now live in the external
repository; Day-Showcase consumes it as a crates.io dependency.

> [!IMPORTANT]
> **Status: partially shipped.** The event pump runs handler dispatch under `catch_unwind`
> (day-core), which covers the main native-callback surface. The release panic hook, native
> signal handlers, and the crash-reporter hook now ship in the **optional** `day-piece-crash-reporter` crate
> ([docs/break.md](docs/break.md)) — the hook is `day_piece_crash_reporter::on_crash` (the `day` umbrella crate can't depend on an
> optional reporter), and day-core notifies it of contained panics via
> `set_contained_panic_observer`. day-core now contains panics at three backend-agnostic
> trampoline boundaries — the event pump, posted main-thread tasks, and lifecycle dispatch (a
> panicking lifecycle handler, e.g. an `eprintln!` on a stderr pipe the parent has closed during
> teardown, no longer aborts the process); framework diagnostics on those paths use a
> non-panicking stderr writer. **Backend trampolines are guarded (2026-08):** day-spec ships
> `ffi_guard::contain` (a `catch_unwind` wrapper with a recovery hook day-core points at
> `day_reactive::recover_from_panic` at boot), and every backend wraps its `extern "C"` / ObjC
> method / JNI entry points in it — event callbacks, list-source trampolines, posted-closure
> deliveries, window/lifecycle callbacks. Two gaps remain: ObjC **block**-based callbacks on
> day-toolkit-uikit (UIAction handlers, some completion blocks) still dispatch unguarded, and the in-app
> debug error surface is unimplemented — those remain the design of record. (On wasm, panics trap
> the instance rather than unwind, so day-toolkit-dom's guards are defense-in-depth.)

> [!NOTE]
> **The reactive runtime is unwind-safe (2026-08).** Containment only pays off if what survives is
> coherent, and day-reactive used to restore its state *after* the user callback returned — a line
> an unwind skips. Four sites now restore through an RAII guard instead, so a contained panic can no
> longer strand runtime state: `Scope::enter` (a stranded `current_scope` left every later
> `Signal::new` parented to a disposed scope, so its first read failed as "read of disposed
> Signal" — a wrong diagnosis of a corrupt runtime), `untrack` (a stranded `None` observer silently
> disabled dependency tracking process-wide), `batch` (a stranded depth stopped writes from ever
> scheduling a drain), and the signal/memo read path. `recover_from_panic` additionally re-roots
> `current_scope`, since a panic raised between scopes never reaches a guard. A second pass
> (2026-08) extended the same RAII rule to the reaction and memo compute paths (an effect's own
> panic pops its observer frame during unwind) and to `flush_now`'s batch-depth restore, made the
> batch guard's decrement saturating, and fixed the release re-run cap to re-arm the capped
> effect on its next source write instead of silently disabling it for the process lifetime.
>
> A node's value is now held in a shared cell (`Rc<RefCell<…>>`) rather than being moved out for the
> duration of a `with`/`try_with` closure. That removes the last way a panic could destroy state — an
> unwind used to lose the value permanently, killing that signal for the rest of the process — and it
> makes **re-entrant reads work**: reading a signal inside its own closure returns the value instead
> of finding the hole. Writing a signal while a read of it is in flight was previously silent data
> loss (the read's restore clobbered the write) and is now a panic that names the cause. Measured at
> ~4.6 ns per `with()` read, so the shared cell is not a hot-path regression.

A panic unwinding out of an `extern "C"` / ObjC / JNI frame aborts the process with no useful
report, so this policy was specified up front:

- Every trampoline entry (events, timers, `on_main` deliveries, dayffi callbacks) wraps user
  closures in `catch_unwind`. day-core closures carry the `UnwindSafe` bounds from M0 —
  retrofitting bounds later is a breaking change.
- Debug: a caught panic renders a Day error surface (message + location) and keeps the app alive
  where sane (the offending subtree is quarantined).
- Release: a panic hook writes message + backtrace to the platform log (os_log / logcat /
  journald / Windows Event Log) and then aborts. Per-platform symbolication is documented, and a
  crash-reporter hook (`day::on_crash(fn)`) exists for integrating external reporters.

---

### §8.6 App directories

`day_process::storage` (re-exported as `day::storage`) is the one place a Day crate learns where
the app keeps its files: `data_dir()`, `cache_dir()` and `config_dir()`, each a folder named
after the app id (`app_id()`: `DAY_APP_ID`, else the baked-in id, else the executable's name)
in the platform's own place for that kind of file. Application Support and Caches on Apple
platforms (inside the container when sandboxed, because `HOME` is the container there),
`%LOCALAPPDATA%` for data and caches and the roaming `%APPDATA%` for settings on Windows, the
XDG base directories on Linux and the BSDs, and the directories the Android and HarmonyOS hosts
provide. Android also resolves the application's files and cache directories from its application
context before starting process services, including when WorkManager starts the process before
its first Activity. Explicit `DAY_DATA_DIR` and `DAY_CACHE_DIR` overrides take precedence.
XDG variables count only where they are the
convention, so a Finder or Start-menu launch and a terminal launch open the same files.
`DAY_DATA_DIR` relocates all three for tests. `data_dir_for(app_id)` resolves another app's,
for a host of several apps (the crash reporter's store, a day-lite superapp) and for
`day launch`'s crash diagnosis. day-part-filesystem (`day-fs/`), day-persistence's
`Sqlite::app_data` (the directory itself, `.db` files), the preferences file store, the Windows
keychain and remembered window frames all resolve through it; the per-target table is
[docs/fs.md](docs/fs.md) §Where files live.

> [!NOTE]
> **Status: shipped 2026-10.** Before it, the filesystem part and day-persistence shared one
> `day/` folder (`day-fs/`, `day-db/`) between every app on a desktop, and apps hand-rolled
> their own paths. Nothing migrates the old locations.

## §9 The eight toolkits (and the extra combinations)

> [!IMPORTANT]
> **Status: all eight shipped** (seven native + mock), and a ninth — **`day-toolkit-dom`**, the
> `web-dom` backend — landed 2026-07 as experimental ([docs/web.md](docs/web.md); it grew out of the
> `web-html` sketch recorded below). The Windows backend is **WinUI 3** (`Microsoft.UI.Xaml`
> from the Windows App SDK, hosted in a Win32 window by WinUI's `DesktopWindowXamlSource`), the
> `windows-winui` target ([docs/winui.md](docs/winui.md)). It first shipped against system XAML
> (`Windows.UI.Xaml` in XAML Islands) as `windows-xaml`; that build of the same backend remains
> as a deprecated (Tier 5) target.

Native pieces' `winui` feature enables both `day-toolkit-winui/winui` and `day-toolkit-xaml-sys/winui`,
including pieces generated by `day new piece`. The Rust toolkit and C++ shim must select
the same WinUI implementation when a piece is built independently of an app. The canvas
keyboard callbacks share the canvas renderer's `winui` feature gate; the system-XAML build
does not compile those callbacks. `windows_piece_scaffolds_share_xaml_glue` checks the
generated feature forwarding, and the WinUI toolkit CI job builds a standalone piece and demo.

> [!NOTE]
> **Home screen (2026-09).** The web-dom dist is an installable web app: `day build` writes
> `manifest.webmanifest`, `icons/`, the head metas, and a content-versioned service worker
> (`sw.js`, network-first offline shell) beside `index.html` ([docs/web.md](docs/web.md) "Home
> screen and offline"); `[web]` in Day.toml ([§17.3](#173-daytoml)) holds the colors and display
> mode, the store listing the name.

Shared mechanics came from pane's working code; every FFI choice below now runs in this repo:

| backend | FFI mechanism | container | status |
|---|---|---|---|
| `day-toolkit-appkit` | `objc2` (`objc2-app-kit`) | `NSView` (flipped `DayFlipped`) | shipped; CI walkthrough + pack |
| `day-toolkit-uikit` | `objc2` (`objc2-ui-kit`) | `UIView` | shipped; Simulator walkthrough + pack in CI |
| `day-toolkit-gtk` | `gtk4-rs` | `gtk4::Fixed` | shipped (Linux + macOS host); headless CI walkthrough |
| `day-toolkit-qt` | `cc`-built C++ shim (`day-toolkit-qt-sys`) | bare `QWidget` | shipped (Linux + macOS host); headless CI walkthrough |
| `day-toolkit-material` | `jni` + a Java shim (`DayBridge`/`DayFixed`/`DayActivity`) | absolute-layout `ViewGroup` (`DayFixed`) | shipped; emulator walkthrough + pack in CI |
| `day-platform-android` | JVM, class loader, JNI bindings, context and main-thread handler | shared by Android backends and services | independent of widget backends |
| `day-toolkit-winui` | C++/WinRT shim (`day-toolkit-xaml-sys`; a projection generated from the Windows App SDK's metadata under `winui`, the Windows SDK's cppwinrt headers otherwise) | WinUI `Canvas` in a `DesktopWindowXamlSource` | shipped; Showcase walkthrough + self-contained pack on `windows-winui` ([docs/winui.md](docs/winui.md)); CI-verified build/walkthrough/pack as the deprecated `windows-xaml` |
| `day-toolkit-arkui` | ArkUI **NDK C API** through openharmony-rs's `ohos-sys` bindings + ohos-rs's `napi-ohos` for the ArkTS module (`aarch64-unknown-linux-ohos`; no C++) | ArkUI stack node | shipped; cross-compile in CI, emulator via `day devices boot -t harmony-arkui` ([docs/harmonyos.md](docs/harmonyos.md)) |
| `day-toolkit-dom` | plain `extern "C"` imports to an ES-module JS shim (`crates/day-cli/resources/web/shim.js`, embedded in the CLI; `wasm32-unknown-unknown`, no wasm-bindgen) | `<div id="day-root">` | experimental ([docs/web.md](docs/web.md)); `day build\|launch -t web-dom` |
| `day-mock` | — | — | shipped; the headless test double ([§3.2](#32-crates)) |

Apple binding versions (`objc2`, the `objc2-*` framework crates, `block2`, and
`dispatch2`) are declared once in the root `Cargo.toml` under `[workspace.dependencies]`.
Toolkits, native pieces, parts, and tweaks inherit them with `workspace = true`, keeping
features, optional dependencies, and platform conditions in each consuming crate. Bindings
whose consumers disable default features also disable them at workspace scope; consumers
that need defaults explicitly enable them. `Cargo.lock` records the versions validated together.

Per-toolkit notes beyond pane's baseline (the day-new duties):

- **a11y ([§13](#13-accessibility)):** UIKit/AppKit: `NSAccessibility`/`UIAccessibility` protocols (mostly free on
  native controls; Day sets labels/identifiers/traits). Android: `contentDescription`,
  `AccessibilityNodeInfo`, `importantForAccessibility`. GTK 4: `GtkAccessible` roles/properties
  (AT-SPI on Linux; off-Linux, GTK 4.18's **AccessKit backend** is the forward path but default
  and Homebrew builds don't enable it — `macos-gtk` currently exposes **no a11y tree at all**,
  which is exactly why it is a *secondary* combination; `day doctor` probes the installed GTK for
  AccessKit and the build/env recipe is documented, not hidden). Qt: `QAccessible` (bridges to
  NSAccessibility/UIA/AT-SPI on all three OSes — Qt is the strongest cross-OS a11y story of the
  portable toolkits). WinUI: UIA, mostly free. Web: ARIA attributes.
- **canvas ([§11](#11-canvas)):** CGContext in `drawRect:`/`draw(_:)`, and a hosted SwiftUI
  `Canvas` for drawings that are large, or that animate and are not small and simple, or that ask
  for it (`day-canvas-apple`); `android.graphics.Canvas` in `onDraw`
  (display list crosses JNI once per redraw as a packed buffer); `GtkDrawingArea` + cairo;
  `QPainter` in `paintEvent`; Win2D or Direct2D via the shim; DOM `<canvas>` 2D.
- **snapshot ([§14](#14-scripting-dayscript)):** `CALayer`/`NSView` bitmap render; `UIGraphicsImageRenderer`; `PixelCopy` /
  `View.draw(Canvas)`; `gtk_widget_snapshot` → cairo surface; `QWidget::grab`;
  Windows.Graphics.Capture of the window on WinUI (`RenderTargetBitmap` where it is
  unavailable); `<canvas>` composite (web: best-effort).
  UIKit's in-process renderer explicitly uses standard-range sRGB, independent of the display
  gamut, so PNG consumers and pixel assertions receive the same color values as AppKit's
  sRGB conversion. External simulator screenshots retain the platform's capture format.
  If `simctl io screenshot` times out, the CLI kills and reaps that capture and retries
  the same screen once before falling back to the in-process renderer. A command that
  returns an error follows the usual display selection and fallback path immediately.
- **list hosts ([§10](#10-native-list-integration)):** `UICollectionView` / `RecyclerView` / `NSTableView` / `GtkListView` /
  `ItemsRepeater` / virtualized DOM / `QListView` over a count-only model. Qt's view recycles
  *delegate paintings*, not live `QWidget` rows, so the recycling there is Day's: cells are
  viewport children placed from `visualRect` and pooled to the viewport plus overscan, bound
  and recycled through the same RowHost protocol and reported `Native` (DP-19's outcome).

Two lifecycle realities that shape backends beyond pane's baseline:

- **Android configuration changes.** The scaffold registers for configuration changes.
  A resize alone runs layout at the new root size. When night mode, locale, font scale or
  density changes, `DayActivity` recreates itself once for that configuration. This refreshes
  the Material theme, text sizes, native controls and the conversion between dp and pixels.
  The process and app scope survive. The new activity mounts a fresh tree and restores the
  route behind a crossfade ([docs/settings.md](docs/settings.md), “Appearance on Android”).
  The suspend/resume/memory hooks ([§8.1](#81-the-toolkit-trait)) map to the Activity callbacks. Process-death state
  restoration (`onSaveInstanceState`) is **DP-25** — v1 documents cold restart.
- **Windows runtime choice.** The backend is WinUI 3 on the Windows App SDK (release 2.5.1),
  as designed. It first shipped against system XAML Islands instead (`Windows.UI.Xaml` ships in
  Windows, so nothing needed bootstrapping), at the cost of system XAML's older control set; the
  WinUI build then came as the same backend and the same C++/WinRT shim compiled with
  `DAY_WINUI`, with the stack's differences behind `#ifdef` (bootstrap, hosting, dispatch,
  resources, capture — [docs/winui.md](docs/winui.md)). Development builds are
  framework-dependent: an unpackaged app puts the Windows App Runtime (2.5.1 or newer) on its
  package graph with `MddBootstrapInitialize2`, and `day doctor` checks the runtime is
  installed. `day pack` ships self-contained instead — the runtime's DLLs beside the exe and a
  registration-free WinRT manifest — so the `.msix` and the NSIS installer chain nothing. The
  build fetches the SDK's NuGet packages itself; nothing from them is linked. The system-XAML
  build stays as the deprecated `windows-xaml` target. Both force `DAY_THEME` per-element on the
  root.

On mobile, the [§8.1](#81-the-toolkit-trait) "window" maps to the scene / activity content view; multi-window remains
future, additive work ([§8.1](#81-the-toolkit-trait)'s status note).

**Extra combinations** (`macos-gtk`, `macos-qt`) need no extra code in the backend crates —
GTK/Qt are portable; the *target* differs only in build/packaging ([§16](#16-the-day-cli), [§17](#17-the-conventional-day-project-and-daytoml):
where the toolkit libraries come from and whether `day pack` can bundle them; bundling GTK/Qt into
a redistributable macOS app is real work and is explicitly **post-MVP**, DP-7). They exist so
GTK and Qt can be developed on a Mac, which has no other way to run them. The `Day.toml`
`targets:` list and `day doctor` gate which combinations a project claims.

> [!NOTE]
> **`windows-gtk` and `windows-qt` were removed (2026-10).** They built with the windows-gnu
> toolchain against MSYS2's MinGW libraries, since MSVC cannot link those, and the GNU linker
> kept dropping link-time registrations ([§8.2](#82-the-open-renderer-registry)). Few developers would
> use them, and Windows already has a better way to run GTK and Qt locally: `linux-gtk` and
> `linux-qt` under WSL 2. Day now uses only the MSVC toolchain on Windows.

**Support tiers.** Every target carries a tier saying how much testing and maintenance it gets:
**Tier 1 — Supported** (`ios-uikit`, `android-material`, `macos-appkit`), **Tier 2 — Demi-supported**
(`linux-gtk`, `linux-qt`, `windows-winui`), **Tier 3 — Experimental** (`harmony-arkui`,
`web-dom`), **Tier 4 — Development** (`macos-gtk`, `macos-qt`),
**Tier 5 — Deprecated** (`windows-xaml`: superseded by `windows-winui`; still builds, packs and
runs for existing projects, not for new apps, and due for removal). The
tier is independent of backend completeness — a Tier 4 target runs the same backend crate as its
Tier 2 sibling on another OS, and differs in the attention it gets, not in what it renders. The
definitions are normative on the website's Platform support page, "Support tiers"
(`website/src/content/docs/platforms.md`); the per-target assignment lives once in
`website/src/lib/platforms.mjs`, and `website/plugins/tier-badge.mjs` renders it as a badge
wherever the docs name a target's support level. A target moves up a tier when contributors and
maintainers commit to keeping it there (CONTRIBUTING.md).

**web-html sketch → `web-dom`, shipped experimental (2026-07):** the sketch read: wasm32 binary;
pieces map to semantic elements (`<button>`, `<input>`, `<label>`); Day layout emits
`position:absolute` placements; text measurement via a hidden measurement element or
`canvas.measureText` (cached); events via `wasm-bindgen` closures; scripting transport is a
`WebSocket` ([§14.5](#145-transport-and-rendezvous)). The open question — whether absolute placement forfeits too much of
the browser — was recorded as DP-8 with a proposed hybrid (Day layout, but `scroll` maps to
overflow scrolling). The shipped `day-toolkit-dom` follows the sketch with two changes: no wasm-bindgen
(a hand-written ES-module shim owns the DOM, the day-toolkit-arkui trampoline shape with JS in place of
C), and DP-8 resolved to exactly the proposed hybrid — absolute placement inside
`overflow:auto` scroll containers, with nav/tab panes CSS-framed and reporting size back via
ResizeObserver. The WebSocket dayscript transport shipped as sketched ([§14.5](#145-transport-and-rendezvous)):
the page speaks WebSocket to the dev server, which bridges to the runner's TCP protocol — CI
drives the full walkthrough this way, including the HTTP demo against the dev server's
`/day-http-ok` echo (day-part-http reaches `fetch` through its JavaScript bridge arm, [docs/http.md](docs/http.md)). [docs/web.md](docs/web.md)
is the reference. DOM's virtual list reports its first visible row after releasing the list
registry's mutable borrow and defers delivery to the next event-loop turn. Qt uses the same
boundary. The callback may recompose a floating section header and update layout; delivery
must wait until both the toolkit registry and the core layout tree are free. Day-News's
long-reader and grouped-feed scripts exercise the resulting list/header interaction.
The CLI's loopback static server supports single HTTP byte ranges for browser media seeking:
bounded, open-ended, and suffix requests return `206` with `Content-Range`, while valid
unsatisfiable ranges return `416`. HEAD returns full-file headers without a body; malformed,
multipart, unknown-unit, and conditional `If-Range` requests fall back to the complete file.
Static responses retain the WebAssembly isolation headers. The offline worker caches only
complete `200` responses, preserving its precached asset when an online seek returns `206`.
Socket-level regression tests live in `day-cli/src/web.rs`; the media demo's Chromium
walkthrough checks paused seeks and natural completion after seeking near the end.
Two hardenings for dependency graphs (2026-08): `day build` compiles every
web app with `--cfg getrandom_backend="custom"` and day-toolkit-dom answers getrandom v0.3's
custom-backend hook from the shim's `crypto.getRandomValues` import (entropy for uuid/rand
without wasm-bindgen), and the shim + day-sql worker satisfy import modules besides `env`
(a dependency's UNREACHED wasm-bindgen placeholders — chrono's default `wasmbind`, dragged in
by feed parsers) with throw-on-call stubs, so instantiation survives and only an actual call
into the missing runtime fails, diagnosably. A crate that needs the runtime for real asks for a
wasm-bindgen run (2026-12, [§15.2](#152-package-layout-and-aggregation)). One known limit: a DEBUG persistence app can
exhaust WebKit's machine stack opening its store (unoptimized SQLite frames; Chromium copes,
release fits everywhere) — scripted WebKit runs build `--profile release`, as CI always has.

**harmony-arkui — shipped.** The "speculative sketch" bet paid off: ArkUI's C node API
(`ArkUI_NativeNodeAPI_1`) matched day-spec's shape and the backend is now first-class — full
walkthrough support, native drawing, focus, dialogs, rawfile resources, `.hap` packing, and
`day devices boot -t harmony-arkui` emulator helpers. [docs/harmonyos.md](docs/harmonyos.md) is the reference.

---

### Shared Windows runtime

`day-toolkit-winui` implements the Windows widget backend. Its `winui` feature selects WinUI 3
for `windows-winui`; the same backend retains the deprecated `windows-xaml` build.
`Xaml`, the `xaml_raw` tweak adapter, the `xaml`/`winui` feature names, and both target identifiers remain
compatible. `day-toolkit-xaml-sys` keeps its name because its C ABI still serves both XAML stacks.

`day-platform-windows` owns toolkit-independent Windows services. The URL share UI,
previously included as source by WinUI, GTK, and Qt, now lives in this crate and has one
thread-local registration per UI thread. Each presentation replaces the previous payload.
The caller supplies an initialized UI apartment and an active window. The runtime has no
Day tree or widget dependencies; other Windows services can use it without selecting a
toolkit. Raw Win32/WinRT bindings continue to come from the `windows` crate.

The platform-runtime CI gate checks runtime and headless-part dependency graphs and rejects
widget dependencies, including dependencies introduced through other workspace crates.
Its regression suite exercises both Windows shim/backend and Day tree dependencies.
The Windows CI job runs Clippy and the backend/runtime unit tests with the `winui` feature.

### Shared Android runtime

`crates/day-platform-android` owns process-wide JVM attachment, the app class loader, typed
`java_class!` registration and startup checks, exception handling, JNI string conversion,
logcat forwarding, the bridge envelope, and generic R8 native-symbol keep rules. Its Java sources provide `DayRuntime.ctx`, the
main-thread handler, app data/cache directory helpers, and `DayEnvelope`. It depends on JNI,
logging, linkme, and procedural macros, with no dependency on day-core, day-pieces, or a toolkit.

`crates/day-toolkit-material` owns Material widgets, view handles, renderer registration, DayActivity,
DayBridge, and the current Android Gradle plugin. Its startup initializes the shared runtime
before registering resources and mounting views. DayBridge inherits the shared context and
handler, so UI and service code observe the same current activity across recreations and
secondary-window resumes. A future Compose or OpenGL backend supplies its own host and view
bridge while initializing this same runtime. The target name remains `android-material`.

Services and generated bridge calls depend directly on the runtime. External view pieces name
both crates, and `day new piece`/`day new part` generate those dependencies. See
[Android JNI bindings](docs/android-jni.md) for the host contract. Runtime initialization retains
the first JVM and app class loader for the process lifetime; switching class loaders in one
process is not supported.

### Virtual collections

The [collection](docs/grid.md#collections) shares the list's keyed source and reactive slot
contract. The host owns a native scroll view, clipping, input and scroll physics. Day owns
content extent, the geometry query and exactly one pool per viewport. Layout publishes
viewport size. A reactive binding consumes offset, size, data and layout revisions outside
the tree borrow. It queries visible and overscan intervals, reserves surviving keys by
template, rebinds compatible departing slots and disposes the excess. A focused cell
leaving the pool relinquishes focus before disposal. Geometry changes retain a visible
key and its relative offset where possible.

The adaptive grid computes the visible range arithmetically. An indexed source tracks
count and revision without allocating a full vector of tokens. It can supply a reverse
lookup for anchoring across revisions. Custom layouts can cache geometry and must locate
an arbitrary index without mounting it. The eager grid retains intrinsic sizing and
spans, with optional equal-width wrapping for flat children. Platform list editing,
swipe and section behavior remain on the native list.

A section snapshot maps model indices to display positions using sorted group
boundaries. Its header and footer templates have separate keys. Keyboard movement
queries layout geometry and skips supplementary views. The application forwards
keys while focused and owns selection.

Geometry changes update content extent, origin and document frames together.
AppKit scales surviving layers from their prior viewport rectangles. A single
full-canvas bitmap can supply layer contents directly. Other toolkits interpolate
frames on the Day clock. A viewport-bounded reserve avoids remounting on reversal.

Section layouts cache pinned heading positions and resolve the leading heading by
binary search. It remains in the pool outside the margin, above the body, until
the next heading displaces it. The viewport anchor uses an uncovered item.
Reactive layout transitions interpolate retained frames relative to the new
scroll origin. Scroll, resize or source changes can interrupt the transition.
Native drags carry only an opaque identifier. A live collection validates the
session, revision, locality and both positions before reporting a move to its
model. The host must provide local drag and drop. The model owns persistence.
See [collection tests](crates/day-pieces/tests/collection.rs).

On AppKit a page-filling inspector on a pushed stack page extends its split
above the page, keeping the content wraps below the window title strip.
This keeps the system scroll pocket clear of captions below the back header.

## §10 Native list integration

> [!NOTE]
> **Status: shipped** ([docs/list.md](docs/list.md) is normative). The duty landed as
> `Toolkit::attach_list(host, ListSource)` rather than the sketched `ListHost` object — the
> host pulls `len`/`bind_row` through the `ListSource`, and the mock/walkthrough tests assert
> recycled cells rebind with a slot write, not a rebuild. Qt's emulated recycling shipped as
> designed (DP-19). The `rw`/`.on_edit` two-way projections did not ship ([§5.4](#54-keyed-collections-each));
> day-model field accessors are the shipped two-way path ([docs/model.md](docs/model.md)).
> **Drag-to-reorder shipped** (2026-08): `ListProps::reorderable` + the `ListSource::reorder`
> sync seam (`can_move` guard verdict / `move_row` commit), the piece API
> (`.reorderable(Reorder::new(f).guard(g))` since 2026-10; the `.on_reorder`/`.reorder_guard` method family before), `Cap::ListReorder`, and the dayscript `reorder`
> step — native mechanisms on AppKit (`.gap` drop style), UIKit (drag delegates), Android
> (ItemTouchHelper on the list, which **migrated from framework ListView to RecyclerView** in
> the same change), GTK (DragSource/DropTarget), Qt (QDrag), ArkUI (SetNodeDraggable +
> NODE_ON_DROP), the WinRT drag pipeline over XAML's still-emulated list (a real-ListView
> migration via ContainerContentChanging remains a candidate follow-up), and a pointer-tracked
> emulation on web-dom. Recycled-row ids gained the reactive `.id_of` decorator (a build-time
> keyed id goes stale when a cell rebinds); since 2026-09 a pooled cell's ids are **parked** on
> recycle and **restored** on its next bind, because a rebind to unchanged row content writes
> no signal and so re-set nothing (`day-pieces/tests/list_recycled_ids.rs`). UIKit pairs
> `didEndDisplaying` recycling with `willDisplay` rebinding for table lists, so removed rows
> stop answering element-id lookups and redisplayed cells regain their ids. Table reloads run
> outside the tree borrow so synchronous retirement can park ids. Day-Hub's iOS
> `dayscript/hub.yaml` exercises repository addition/removal and the corresponding row ids.
> A recycled list cell also leaves the layout work set. Its scope and measurement dirt remain
> available for reuse, but divider resizing and dirty-cell sweeps only place active cells;
> the next bind reactivates and lays out the row at the current width. This prevents a long
> reading/scrolling session from resizing hundreds of parked cells on every mouse movement
> (`pooled_list_cells_skip_resize_and_dirty_layout_until_rebound` in `mock_e2e.rs`).
> **Programmatic row scrolling** followed
> (`ListPatch::ScrollToRow` + `.scroll_to_row(Signal<Option<usize>>)`, all backends), and a
> same-set/new-order Reload animates as native row moves on AppKit ([docs/list.md](docs/list.md)).
> **Keyed updates, the viewport, and supplementary rows (2026-11).** A source that reports no
> row events no longer reloads on every change: the piece hands day-core the old and new key
> tokens and `list_sync` diffs them (`diff_rows`: removals, then inserts and the fewest moves,
> at most 512 deltas) into the `ListPatch::Splice` the hosts already apply, sectioned lists
> included, since header rows are diffed with the items. An append-only snapshot checks unique
> keys in one pass and inserts the new suffix bottom-up, skipping move detection. It then rebinds the bound rows by
> token (`list_refresh_rows`), which is how a changed value reaches a plain-data row without a
> native reload. `ListSource::viewport` reports the first and last visible rows and the
> distance to the end (`Cap::ListViewport`); `.visible_rows`, `.follow_end(threshold)` (which
> replaced `.stick_to_bottom()`) and `.on_end_reached` are derived from it in day-pieces.
> `ListSource::reader_scroll` (`Cap::ListReaderScroll`) tells a scroll the reader starts from
> one the app asked for, so `.follow_end` stops the moment the reader takes the list.
> Day-core maps `.header`, `.leading_row`, the items or `.empty`, `.trailing_row` and
> `.footer` between the two ends of `.content_padding`. `ListSource::is_supplement` keeps
> all these additions outside data selection, navigation, swipe and item indices.
> `is_static_row` identifies the two rows that retain list margins. UIKit reuses
> separate cells for those controls, with a separator and no disclosure accessory. A row scroll is the
> duty `Toolkit::list_scroll(ListScroll { row, align, animated })`, and `.scroll_to_row` is a
> consumed command like `scroll_target`. The `first_visible` report and the plain scroll
> patches remain in day-spec until every toolkit answers the new report and duty.
> On GTK a glide checks the final offset after native layout. A `GtkListView` can
> round its row anchor one logical unit short of the bottom. If the last row fits
> and the exact bottom request came back short, GTK 4.12 and later get one
> `gtk_list_view_scroll_to` request for that row. Day waits for the new allocation
> and keeps the bottom anchor when it holds. The [native list test](crates/day-toolkit-gtk/tests/native_list_selection.rs)
> checks both instant and animated scrolling.
> Native AppKit drops also schedule a table reload and retile after the drop callback,
> because the matching app-data echo deliberately skips Reload. This reconciles the document
> scroll extent while retaining the viewport and selection; cell realization runs outside the
> tree borrow. The deferred task resolves live handles again so disposal during the reorder handler
> is safe (`day-toolkit-appkit/tests/native_list_scroll.rs`).
> UIKit also queues programmatic row/end scrolling after pending table splices and reloads,
> outside the tree and list-state borrows. It resolves the live table at execution time and
> clamps to UIKit's committed row count; an empty or disposed list is a no-op. A source snapshot
> can already include an inserted row while UIKit still has its previous count, so scrolling
> synchronously can raise an Objective-C exception. The `list-append-then-scroll` conformance
> case covers insertion into an empty list and subsequent scrolling beyond the viewport.
> **Swipe actions shipped** (2026-08): app-declared reveal-as-you-swipe buttons on either
> semantic edge, offers pulled per gesture so labels track row state — the pieces API
> (`swipe_action(label).destructive/.tint/.symbol/.action` + `.swipe_leading/.swipe_trailing`), the
> `ListSource::swipe` seam (`actions_at` offer / `perform` commit, handlers held app-side and
> re-resolved at the event drain), `Event::ListSwipe`, `Cap::ListSwipeActions` (Native on
> AppKit via `tableView:rowActionsForRow:edge:` and UIKit via `UISwipeActionsConfiguration`,
> sharing the delete pipeline; affordance simply absent elsewhere), and the dayscript
> `swipe_row` step, whose `label:`/`key:` pins which button a state-dependent offer held
> ([docs/list.md](docs/list.md)). The AppKit table then moved to `NSTableViewStyle::Plain`
> (2026-08): the FullWidth style's ~6pt cell inset had been countered by a custom
> `NSTableRowView` pinning cells to the row bounds, and that pin also clobbered the cell-frame
> slide AppKit performs for row-action swipes — actions revealed behind a motionless row.
> Plain has no inset, so the custom row view is gone and the swipe slides whole rows natively.
> **Host-drawn separators** joined in the same change (`ListProps::separators`,
> `.separators()`/`.no_separators()`, tri-state over each platform's default): the row boundary line belongs
> to the host, where it aligns with the native selection and holds still under a swipe —
> lowered on AppKit (grid mask), UIKit (`separatorStyle`), GTK (row CSS) and web (cell
> border); the docs matrix tracks the rest.
> **Editing mode** (2026-10): `.editing(reactive bool)` puts a list in the platform's own
> editing mode (`ListProps::editing`, `ListPatch::Editing`, `Cap::ListEditing`). Only UIKit has
> one: `UITableView` editing shows the delete control on rows the delete seam offers and the
> reorder grip on rows the reorder seam moves, with taps still activating. Its rows are
> `DayListCell`s, which report the content view's narrower width through
> `ListSource::layout_cell` so the row stays clear of both controls. The other toolkits answer
> `Unsupported` and ignore it ([docs/list.md](docs/list.md#editing-mode)).
> **Content-sized rows** (2026-10): `RowHeight::Automatic`, the default, used to size every
> row at a fixed 44 points on most backends. Each backend now gives a row the height day-core
> laid it at (`ListSource::cell_height`), and day-core sends
> `ListPatch::RowSizeInvalidated { cell, height }` when a bound row is re-laid at another
> height, applied by the backend after the layout pass. `day_core::note_text_size_changed()`
> re-measures everything when the system text size changes under a running app (UIKit's
> Dynamic Type notification and trait changes; Android recreates the activity on
> `fontScale`). The `list-rows-size-to-content` conformance case guards it
> ([docs/list.md](docs/list.md#row-heights)).
> **Platform rows** (2026-10): a row reads at the platform's size without the app padding
> it. On UIKit the list and composed form share a stock cell measurement. A text
> size change drops that measurement and refreshes adopted and pooled cells without
> replacing the controls inside them. The list owns its side margins. Forms keep
> section headers, footers and the outer page margin separate from row padding.
> `Toolkit::list_row_metrics` answers the margins and minimum height the platform's own
> list gives a row (UIKit measures a stock cell; Material, AppKit, GTK, Qt, web, ArkUI and WinUI
> answer their list-item values), and day-core lays every row inside them; a fixed-height row
> too short for them centers instead. The `list_item` piece (`kinds::LIST_ITEM`,
> `Cap::ListItem`) is the platform's row content itself — `UIListContentView`, a Material list
> item, an image-and-text table cell, a GTK row box, composed elsewhere — and marks itself the
> whole row (`Flex::whole_row`), so it keeps the list's side margins and sizes its own height
> ([docs/list.md](docs/list.md#row-metrics)).
> **Sections** (2026-10): `.sections(key, header)` groups rows under section headers that the
> platform pins at the top of the list (`ListProps::sections`, `ListSource::is_header`,
> `ListSource::bind_pinned`, `Cap::ListSections`). The host sees display rows with the headers
> among them; day-core's `SectionMap` translates between display rows and the app's rows for
> the source closures, the selection and scroll patches, and the toolkit's selection events
> (the event sink drops an event that names a header). AppKit maps headers to `NSTableView`
> group rows with `floatsGroupRows`, and UIKit to plain-table section headers; Android, GTK,
> Qt, WinUI, web and ArkUI keep headers as inert rows and pin a copy, bound without element
> ids, over the top of the list. A row drags only within its own section (day-core clamps the
> drop to the section and never lifts a header), and a sectioned list offers no native delete
> gesture, since deleting a section's last row takes its header with it
> ([docs/list.md](docs/list.md#sections)).

The requirement: Day's `list` must use the platform's recycling list (`UICollectionView`,
`RecyclerView`, `NSTableView`, `GtkListView`, `QListView`) so large collections get native
virtualization, scroll physics, and platform behaviors.

### §10.1 API — the shared `ItemSlot` contract (unified with `each` — DP-16 resolved)

Because cells are **recycled**, the row builder cannot receive the item by value (a moved value
can never be swapped later — recycling would be a rebuild). The builder receives the same
**`ItemSlot<T>`** as `each` ([§5.4](#54-keyed-collections-each) — one contract, one row function serves both; migrating a
collection from `scroll(column(each(…)))` to `list` is a one-word change):

```rust
// `messages` is a day-model store (docs/model.md); `ordered_keys` its display projection.
list(messages.rows(ordered_keys), move |row: ModelSlot<Message>| {
    column((
        label(move || row.sender().read()),    // wakes only for THIS row's `sender`
        label(move || row.preview().read()),
        toggle(row.starred()),                 // two-way; follows the row across recycles (§5.3)
    ))
})
.row_height(RowHeight::Uniform(56.0))          // or ::Automatic (self-sizing, slower)
.on_activate(move |it: Elem<Message>| open(it.key()))
```

Slot semantics are as specified in [§5.4](#54-keyed-collections-each): plain-data rows get `ItemSlot` (Copy handle,
tracked `get()`, equality-gated `field()` projections, the structure-from-`get()` trap and its
lint); store rows get `ModelSlot` (a day-model `Source` whose accessors bind two-way and follow
the recycle). Key uniqueness is asserted per diff in debug builds. A designed `.row_kind`
(native reuse-identifier pools) has not shipped; every list runs one pool.

`List::on_activate` invokes a row independently of selection, resolving the event index
against the current row source. `ListProps::activatable` identifies lists with an activation
callback; custom Enter handlers leave the key unhandled without a callback or selected row.
Desktop lists use their activation gesture or Enter; touch
lists use a tap. Dayscript records and replays this as `activate: { id, index }`. See
[docs/list.md](docs/list.md#selection-and-activation).

### §10.2 Realization: the RowHost protocol

The backend's list host owns scrolling and recycling; Day owns row *content*:

1. Day gives the host a **data source**: `len()`, `key_at(index)`, `kind_at(index)`, and change
   notifications derived from the same keyed diff as `each`. Hosts declare their change-batch
   capabilities and Day **normalizes**: moves are lowered to remove+insert where unsupported
   (`GListModel` has no move), illegal same-index combinations are split (`UICollectionView`
   batch-update constraints), and diffs above a size threshold collapse to reload-all.
2. When the host needs a cell it calls `bind_row(cell_container_handle, key, kind)`. Day either
   **builds** the row piece into that container (first use per pool) or **rebinds** a recycled
   row: one slot write. Because hosts measure cells synchronously after binding, `bind_row` runs
   `Scope::flush_now(row_scope)` and row layout **before returning** — the sanctioned exception to
   turn batching ([§3.3](#33-threading-model-and-the-turn-state-machine)); without it, recycled cells would display stale content and `Automatic`
   mode would cache wrong heights.
3. Row layout runs Day's engine inside the cell bounds. `RowHeight::Uniform` cells are true layout
   boundaries ([§7.4](#74-incremental-relayout-and-the-measurement-cache)); `::Automatic` cells are boundaries **with notification** — when a row's
   content size changes, Day calls `host.row_size_invalidated(key)`, mapping to
   `reconfigureItems`/preferred-attributes (UICollectionView), `noteHeightOfRows` (NSTableView),
   `requestLayout` (RecyclerView), `InvalidateMeasure` (ItemsRepeater).
   > [!NOTE]
   > **Outcome (2026-09-12): "inside the cell bounds" is now true on GTK too** (day#35). day-core
   > lays a row at the LIST's width first, which holds wherever the cell IS the row; GtkListView
   > instead wraps each cell in a themed `row` node that pads it (4pt under Adwaita), and a row laid
   > at the list's width inflated the cell, which reported that width back as its minimum and
   > dragged the whole list 4pt past its frame, over the pane alongside. Three changes closed it,
   > each the GTK-native answer rather than a measurement of the chrome:
   > 1. day-toolkit-gtk's list cell is `DayCell`, that backend's first custom container: a `GtkWidget`
   >    subclass (not a `GtkFixed` — GTK never calls the `measure`/`size_allocate` of a widget that
   >    has a layout manager, and `GtkFixed` installs one) that asks for zero width, owns its
   >    children, and on `size_allocate` lays Day's row at the width the row actually granted,
   >    through `ListSource::layout_cell` — the seam `TreeSource` already carried for indentation —
   >    before placing the children from the frames Day recorded. Nothing under it goes through
   >    `set_size_request`.
   > 2. day-core remembers that width per cell (`BoundCell::native_width`), and every later
   >    layout of the row — a rebind, the dirty-cell sweep, a data change — uses it, so the
   >    first-approximation pass can no longer undo the correction. A re-lay at a NEW width
   >    invalidates the row subtree's measurement cache (a `grow` child would otherwise keep its
   >    old size); a re-lay at the same width keeps it, because the sweep re-lays every bound
   >    cell on every pass, and re-measuring each row's text each time cost whole seconds on a
   >    500-row list (`BoundCell::laid_width`).
   > 3. day-toolkit-gtk measures a native leaf with its size request cleared: `gtk_widget_measure` never
   >    reports less than the current request, so a shape or canvas placed once RATCHETED and
   >    nothing containing it could ever measure narrower — the defect the LABEL arm was already
   >    dodging by measuring Pango, and one a narrowing window resize hit just the same.
   >
   > Measured on macos-gtk in a 300pt slot: the list's right edge moved from 304 to 300, and a
   > 20pt trailing marker in each row renders at its full 20pt, ending exactly at the cell's edge.
   >
   > Follow-ups, same day: GTK's tree cell is a `DayCell` too, laid at the width its expander
   > leaves after the indentation through `TreeSource::layout_cell` (it used to be laid at the
   > host's width and left to overflow); a *filling* `DayCell` — asks for nothing, hands its child
   > the whole allocation — replaced the three `External`-policy scroll windows that broke
   > minimum-size propagation around the nav split's content pane, the inspector's panes and the
   > window root; a placed cell clears its anchor's dirty flag, so the per-pass sweep re-lays only
   > rows that changed rather than every bound cell of every list; and Day's `RowHeight` is the
   > row's height — the themed `row` node's vertical padding is zeroed for Day lists and trees
   > (`day-list`), so a 36pt row draws 36, not 40.
4. Selection, separators, swipe actions, section headers are host-native features exposed as list
   options gated on `Toolkit::capability` ([§8.1](#81-the-toolkit-trait)); Qt reports `Emulated` recycling (DP-19).
   Outcome (2026-09): DP-19's premise held (a `QListView` cannot recycle a widget-hosted row)
   but the scroll-area emulation it justified never recycled either, so the Qt list became a
   real `QListWidget` with Day's cells attached as index widgets — native selection, keyboard
   walking, focus and drag — and keeps the append-only cell pool and the `Emulated` answer.
   Qt can deliver viewport-resize and scroll signals synchronously while Day queries visible
   rows or attaches cells. These callbacks queue their registry access onto the event loop,
   after the current list-state borrow ends; scroll fills remain coalesced. Deferred work
   rechecks that the list is still registered before accessing its native host. This avoids
   reentrant `RefCell` panics with Linux's scrollbar/layout behavior.
   Outcome (2026-10): the `QListWidget` gave way to a `QListView` over a count-only
   `QAbstractListModel` with a delegate that paints only the item chrome. Day's cells are
   viewport children placed from `visualRect` — never index widgets, which the view deletes on
   removal — and recycle through a pool bounded by the viewport plus overscan, so Qt answers
   `Native` for `Cap::ListRecycling`. Measured heights ride a token-keyed cache, the height
   changes of one turn land as one relayout that keeps the top row anchored, `ListPatch::Splice`
   lands as model deltas so selection follows its rows, and the delegate draws forced
   separators. A million-row source costs the model one count ([docs/list.md](docs/list.md)).
   Outcome (2026-10, cell release): `ListSource` gained `release(cell)`, the host's goodbye to
   a cell it discarded for good (GTK's factory `teardown`, a `UITableViewCell` deallocating);
   day-core disposes the row built there as it does for every cell when the list goes. Pools
   discard cells on far jumps, and before this each discarded cell left a dead row behind in
   day-core; GTK and UIKit answer `Native` for `Cap::ListRecycling` on the strength of it, and
   the recycling conformance cases count rows alive rather than rows built.

WinUI serializes list bring-into-view requests across XAML rendering frames. `ItemsRepeater`
retains the current target as its layout anchor until `CompositionTarget.Rendering`; a new
request arriving before that frame replaces the queued target and runs after the old anchor
is released. A request is complete only when the target's bounds reach the requested viewport
alignment; a rendering callback alone does not confirm that the scroll offset changed. Pending
requests retry on subsequent frames. The one-shot callback only posts list work and is revoked
when the host is disposed. This preserves the latest jump during rapid scrolling, shrinking,
regrowth, and reordering, covered by `list-releases-discarded-rows` in
`crates/day-pieces/src/structure.rs`.

This was the single hardest backend feature, deferred past the MVP by design — and the
pre-reserved spec hooks did their job: it landed later as a defaulted duty with no breaking
change. `scroll(column(each(…)))` remains the honest choice for small collections.

### §10.5 Navigation and presentation

`NavStyle::Tabs` pins the tab bar at every width. Like a direct presentation pin,
it clears `NavProps::adaptive` when Day builds the host. UIKit uses this bit to
choose between tab-only and sidebar-adaptable modes on controllers supporting
`setMode:`. A tab can therefore contain its own list and detail panes without
offering a second sidebar for choosing tabs. Automatic navigation keeps the adaptive
mode. Older systems retain the classic tab controller and the same selection and
page lifetimes. See `automatic_is_the_default_style` and
`a_pinned_tab_bar_still_draws_on_a_desktop_idiom` in the
[mock navigation suite](crates/day-pieces/tests/mock_e2e.rs).

The [root title preference](docs/navigation.md#navigation-title-size) belongs to the
navigation host. `Nav::title_mode` and `NavStack::title_mode` accept a constant, a signal or a
closure. `NavProps::title_mode` seeds the native host. A host-scoped binding sends
`NavPatch::TitleMode` only on a change. The host retains the preference while a detail covers
its root. It never changes the path, title text or identity of the page. A merged stack has
no root bar of its own. See the `nav_title_mode` tests in
[the mock navigation suite](crates/day-pieces/tests/mock_e2e.rs).

`Cap::NavLargeTitle` describes support for a collapsing title on the root. UIKit enables
large titles on the bar and sets the display mode on its root item. It associates the top
vertical scroll view after layout, skipping horizontal carousels. Pushed pages default to
inline. `NavStack::page_style` resolves a `PageStyle` at creation for the root and each
typed route. UIKit and Material support a large pushed title, a page background, and a
content-only page with app-owned controls. UIKit applies the background to the controller,
safe area and navigation item, keeping its scroll edge transparent on iOS 26 and later.
Material uses the visible title depth during a native pop while the old fragment still exists.
Other backends retain their ordinary page chrome.
Automatic preserves the searchable sidebar's large title. Material pins the toolbar inside
a collapsing app bar over the root of a stack or a drawer destination. Its edge-to-edge
overlay keeps the existing toolbar. ArkUI changes the root Navigation title mode between
Mini and Free. Pushed NavDestinations retain their own title bars. Other backends keep their
existing presentation.

[List and detail](docs/navigation.md#list-and-detail) belongs inside a destination.
`list_detail` projects a binding to an optional route into a zero or one entry stack. A
completed Back writes through the binding once. A split can use its empty view for a preview
without selecting it. A native split uses a sidebar and a secondary page including a
placeholder for no selection. Composed columns use the fold-aware layout with a preferred
width or an even division. A mode change remounts the builders. Selection, drafts and scroll
memory live above that boundary. Existing `ContentList` and stack paths remain supported.

`Nav::refreshable(busy, action)` is an app-owned refresh request/state contract on native
UIKit and Android sidebar menus. Their UIRefreshControl/SwipeRefreshLayout owns the pull
gesture; state patches only render the indicator and do not request work. Busy requests
are suppressed, declined requests explicitly end the indicator, and scope disposal removes
the handler. Other presentations/toolkits retain explicit commands. Compact content-list
activation always presents the resident list, even for an already-selected route after
initial UIKit collapse or native Back. UIKit coalesces pending requests, waits for transitions,
and checks native controller ownership before presenting, preventing duplicate pushes during
rapid Back/selection. Pending work is invalidated by a newer request or host disposal; this
does not duplicate native stack ownership.
See [sidebar refresh and activation](docs/navigation.md#sidebar-pull-to-refresh) and
[the regression tests](crates/day-pieces/tests/nav_refresh.rs).

Android navigation-suite menu items use `View.generateViewId()`, with an explicit mapping back
to Day row indices. Material copies item IDs onto row views; using raw indices collides with
fragment-container IDs and can insert a pushed page into the permanent drawer instead of its
content pane. IDs remain stable across bar/rail/drawer changes. Stanza Redux's `book-info`
dayscript exercises the failure on an expanded Android window: the library list must have a
visible frame after selecting a folder, before opening its book overview.

Relative route dispatch ignores controllers in inactive resident tabs. Presented covers and
navigation inside them have a presentation-order layer above the underlying window; Back
pops the cover's inner stack before dismissing the cover, leaving the covered stacks intact.
The layer is scope context so reactive content rebuilds retain it. Mock coverage exercises
hidden tabs, nested reader navigation, and dismissal over an existing stack.

`nav_stack` observes the current route's title independently of route equality. A page can
therefore push before an asynchronous load and acquire its final title without being rebuilt.
Only the stack owning the host's top page may retitle a merged host. The mock regression
`nav_stack_updates_loaded_titles_without_rebuilding_the_page` covers this contract.
On Android, native Back probes visible navigation hosts rather than the last constructed host
(inactive tabs may already exist). Title patches on a tab/rail suite have no native title bar
to update and are ignored; the selected destination's navigation host owns its title.

> [!NOTE]
> **Status: shipped** ([docs/navigation.md](docs/navigation.md), [docs/dialogs.md](docs/dialogs.md), and [docs/menus.md](docs/menus.md) are normative).
> The DP-23 "native containers" resolution held, delivered through a richer surface than the
> sketch below:
>
> - **Typed routes.** `day::routes! { enum Section { Controls => "controls", … } }` declares
>   the destinations; deep links, dayscript `navigate`, and `current_route()` all speak the
>   same keys, compile-checked.
>   A `.local()` selector puts its pages in a reactive scope that excludes descendant
>   controllers from the app route. Each window still owns its selection, drill-down history,
>   and native Back behavior. Links can address the primary routed window while a secondary
>   window contains a stack with the same route keys.
> - **`nav(signal)`** — one signal of the active destination, presented per platform and
>   `NavStyle` (desktop sidebar + detail split, mobile list-push, tabs, segmented);
>   `Cap::NavSplit`/`Cap::NavHeader` let pages adapt to what the toolkit provides.
> - **Adaptive navigation** *(2026-08)* — `NavStyle::Automatic` is now the DEFAULT, and
>   `NavPresentation` gained `Tabs` and `Rail` beside `Split`/`Stack`. One host wears all four:
>   `build_tabs` is gone and `nav(sel).style(Tabs)` lowers to `kinds::NAV`, so a tab bar is a
>   presentation rather than a second host kind ([docs/navigation.md](docs/navigation.md) records the
>   retirement). The ladder is `Split` ≥ 840pt, `Rail` at 600–839, and when compact either `Tabs`
>   or `Stack` — `Cap::NavTabsAdaptive` decides, separately from `Cap::NavTabs` ("can draw one"),
>   because every desktop can draw a tab bar and none should GROW one from a narrowed window.
>   Pages are RESIDENT while the rows are chrome and single while they are not, switched by
>   `NavPatch::Select`, so a morph only ever disposes pages that are off screen or lazily builds
>   ones not built yet. `NavProps::adaptive` carries the app's intent to the `Emulated` backends,
>   which four presentations can no longer encode in a lowered `Split`. Drawn today by
>   macos-appkit and web-dom; the rest answer `Cap::NavTabs = Unsupported` and take the
>   pre-adaptive sidebar ladder ([docs/navigation.md](docs/navigation.md) is normative).
>   Outcome (2026-09-12): the desktop `Tabs` presentation had never drawn its bar — AppKit
>   built it from the rows page's menu before that menu existed, GTK's foot switcher fell
>   below the pane's clipped edge — so both now use the toolkit's own tab control (an
>   `NSTabView` owning the pages; an `AdwViewSwitcher` over the `AdwViewStack`, pages in
>   filling `DayCell`s), labeled when the `NAV_MENU` is inserted; Qt's `QTabWidget` now
>   honors a programmatic `NavPatch::Select` too (its suite branch was unreachable).
> - **Section headers in a derived sidebar** *(2026-09)* — `nav(…).section(title, content)` (content-taking since 2026-10) and
>   `Nav::retain_selection_when` lets filtered sidebars keep the selected destination alive
>   when its row disappears. The native row selection becomes empty; the document and toolbar
>   remain resident. The predicate runs when items change and can reject deleted records,
>   preserving the default fallback. See `nav_can_hide_the_selected_row_without_disposing_its_detail`.
>   `item(…).section(title)` open a group header over the content's first row, so a data-driven,
>   search-filtered sidebar (the showcase's eight groups) keeps its grouping through the derive;
>   flat-list backends ignore it. Qt, Web, Windows and HarmonyOS draw them too since
>   2026-09-14 — a flagless `QListWidgetItem`, a heading element between the rows, a
>   `NavigationViewItemHeader` in the pane, a title node above the group's rows. The tab and rail
>   presentations are still flat. The AppKit outline used the row's NSString as its item
>   identity and `NSOutlineView` matches items with `isEqual:`, so a header titled like an item
>   collapsed onto it and wore its icon; rows are keyed by index (an `NSNumber`) now.
>   Sidebar icons supplied as absolute local paths retain their authored colors; bundled
>   glyphs remain templates (with optional row tint). Composed tree/list cells rebuild the
>   image when reuse or asynchronous discovery switches between these source classes,
>   because template rendering is established when the image is realized. This also applies
>   to trailing badge images; explicit tints still request monochrome rendering.
> - **Sidebar footer** — `nav(…).footer(build)` places a piece below the sidebar's
>   scrolling menu, with the menu taking the remaining height. The footer belongs to the
>   resident root page and disappears with that page when a compact navigation host pushes
>   its list or detail. Its reactive contents may follow window size classes without rebuilding
>   navigation. Like `header`, it is a sidebar slot, not tab/rail chrome; no native backend API
>   is required. See [navigation](docs/navigation.md) and `day-pieces/tests/nav_refresh.rs`.
>
> - **The content list** *(2026-08)* — `nav(…).content_list(build)` adds the Mail shape's
>   middle column as a third pane role: `Pane::List`, one resident page whose content follows
>   the app's signals. `Cap::NavContentList` carries where it lands — `Native` on macos-appkit
>   (a real `contentList` `NSSplitViewItem` that persists through every presentation),
>   `Emulated` on ios-uikit (`UISplitViewController` triple-column, merged into the stack at
>   compact width, interposed by `NavPatch::ListInStack` and gated by the app's
>   `ContentList::detail_visible(sig)` binding), composed by the nav host everywhere else.
>   Adaptive UIKit and Material sidebar hosts give the list and detail priority over a
>   permanent sidebar. `day_spec::nav_list_dock_width` reserves a 320-point sidebar, the
>   clamped list preference and 360 points of detail. Below that width UIKit uses
>   `OneBesideSecondary` with `Displace` and Material uses its modal drawer. A row activation,
>   including reselection, dismisses the temporary sidebar. A width change preserves the
>   route and open detail. UIKit changes display modes on the same split controller.
>   Material measures its host to dock and its allocated page to place the pair. An
>   adaptive menu page uses the gated stack below 600dp. Other composed layouts still
>   require the preferred list width plus 200 points. A separating fold can move the
>   divider. See the mobile resize and reselection tests in `day-pieces/tests/mock_e2e.rs`.
>   `ContentList::only_for(pred)` collapses the pane per destination (`NavPatch::ListVisible`;
>   the pane's options are one `ContentList` value since 2026-10).
>   Outcome (2026-09): Qt answers `Native` too — the middle pane of its three-pane
>   navigation `QSplitter`, and its toolbar packs columns over the panes. On ios-uikit a
>   destination without a list gets a double-column host and one with a list a triple-column
>   host: the split's column count is init-only and it never shows the primary without the
>   supplementary, so a change between the two on a wide window rebuilds the host with fresh
>   column controllers, as SwiftUI rebuilds a `NavigationSplitView` whose column count
>   changes ([docs/navigation.md](docs/navigation.md)).
  Since 2026-09 the composed compact flow's list is a merge target: a `nav_stack` built inside it
  pushes onto the tab's navigation controller (a drill-down with a native back), while the
  native resident pane stays a barrier.
>   Outcome (2026-09-12): GTK answers `Native` as well, and its sidebar split is no longer
>   libadwaita's. `AdwOverlaySplitView` pinned the sidebar width by the GNOME idiom and sized
>   its content pane from Day's own frame, so the desktop's adjustable columns were never
>   reachable and every relayout fought it; day-toolkit-gtk now builds a `Sidebar` host as two nested
>   `GtkPaned`s (sidebar | list | detail, every divider draggable, each pane a filling `DayCell`
>   carrying its honest minimum) and folds the sidebar AppKit-style when the window has no
>   room for it. The Adw split is gone from the backend with no flag to restore it, and the
>   inspector's `AdwOverlaySplitView` went with it (a `GtkPaned` there too);
>   [docs/navigation.md](docs/navigation.md)'s GTK backend notes record the decision.
>   The keyboard half rides `Decorate::focusable` — the canvas focus contract generalized to
>   containers through the new `Toolkit::set_focusable` duty (appkit today).
>   [docs/navigation.md](docs/navigation.md) and [docs/focus.md](docs/focus.md) are normative.
> - **The composed gated detail is real push navigation** *(2026-08)* — where the pane is
>   composed (`Cap::NavContentList` Unsupported, and every tabs presentation), a list-backed
>   destination with `detail_visible` no longer swaps list and detail in place. In a chrome
>   presentation the destination's page is a NESTED nav host — a `UINavigationController`
>   inside the tab, a Material toolbar over the fragment back stack — carrying the nav host's
>   bar actions (a tabs chrome draws none of its own); stacked, the detail pushes onto the
>   enclosing host, the same merge a nested `nav_stack()` performs. The native back writes the
>   signal `false`; a pop-only route surface lets `nav_back()` close the layer first. The new
>   `ContentList::detail_title(text)` names the detail layer's bar, reactively, on the native pane shapes
>   too. To keep a mid-build inner push ordered, a stacked destination page is now PRESENTED
>   (`NavPatch::Pushed`) before its content builds, not after.
> - **Back closes a side-by-side detail first** *(2026-09)* — a detail open beside its content
>   list (`detail_visible` true in a split) is now the innermost layer: `nav_back()` closes it
>   before leaving the section. Where the list is composed into the destination's page, the
>   nav host arms `NavPatch::GuardTop` while the detail is open, so the Android and HarmonyOS
>   system back closes it too, where it used to pop the page holding list and detail. A host
>   counts the requests to arm it, so a guarded `nav_stack()` merged into it and an open detail
>   never disarm each other. [docs/navigation.md](docs/navigation.md) is normative.
> - **A pushed detail closes with its section** *(2026-12)* — clearing a collapsed sidebar's
>   selection while a detail is pushed over the content list writes `detail_visible` `false`,
>   and `navigate("")` reaches the sidebar rows in one step on both phone shapes. Before, the
>   interposed-list shape (UIKit) left the signal `true` with the detail gone, and the composed
>   shape (Android, HarmonyOS) stopped at the list. Inside a tab the route still stops at the
>   list, the root of the tab's own stack.
> - **Superseded (2026-09) by toolbar contributions.** `bar_action`/`list_action`, `NavBarAction`
>   and `NavBarScope` are gone: a command on the chrome is a toolbar item declared on the piece it
>   acts on, and which bar it rides — and when it leaves — follows from that
>   ([docs/toolbars.md](docs/toolbars.md)). The note below is kept as the record of what it
>   replaced.
> - **Nav bar actions, plural and scoped** *(2026-08)* — `NavProps::bar_action: Option<_>` became
>   `bar_actions: Vec<NavBarAction>`, and each action carries a `NavBarScope`. `bar_action` appends
>   an `EveryPage` action (the old behavior, unchanged for existing callers); `list_action` appends
>   a `RootPage` one, for commands that act on the LIST rather than on whatever page is open — on a
>   phone the detail covers the list, so an "add to the list" button pushed over the detail acts on
>   something the user cannot see. iOS draws them through `setRightBarButtonItems` (reversed, since
>   that API fills from the trailing edge inward), Android as `MaterialToolbar` menu actions tinted
>   from the bar's OWN background luminance rather than a fixed white, HarmonyOS as `.menus()`
>   items with a root-scoped action bringing out the otherwise-hidden root title bar. A MERGED
>   `nav_stack()` has no bar of its own and warns rather than dropping them silently.
>   [docs/navigation.md](docs/navigation.md) is normative.
> - **Size-class presentation** *(2026-08)* — the split-vs-stack choice moved off `Cap::NavSplit`
>   alone and onto the WINDOW: `SizeClass` (Android's breakpoints, one table for every backend)
>   rides a per-window reactive signal that day-core derives from `Event::WindowResized` (with
>   the soft keyboard's share of a shrink added back, which android-material, ios-uikit and
>   harmony-arkui report through `day_core::note_keyboard_overlap`, 2026-11), and
>   `NavProps::presentation` is re-resolved on every change. A `nav` re-presents in place
>   through `NavPatch::Presentation` — the toolkit rebuilds its chrome and RE-HOMES the pages it
>   already has, keyed by `NavPageProps::pane` (`Sidebar`/`Detail`, a model fact rather than a
>   drawing one), so scroll offsets, focus, and the search query survive a morph that a rebuild
>   would lose. The one page a morph rebuilds is one holding a `nav_stack()` built for the
>   other presentation (own header beside a split, merged under a stack, 2026-12); its path
>   survives. `Cap::NavRepresent` gates it per backend and expresses the split policy: desktop
>   and web are TOLD their presentation, while the mobile containers that already morph natively
>   (`UISplitViewController`, `SlidingPaneLayout`, `Navigation.mode(Auto)`) are meant to be
>   OBSERVED instead — `Cap::NavRepresent = Emulated`, with the toolkit reporting through
>   `Event::NavPresentationChanged`. Shipped: web-dom, macos-appkit and Qt (told); ios-uikit
>   (`UISplitViewController`) and android-material (`SlidingPaneLayout`) (observed). GTK and XAML keep
>   the pre-size-class behavior; ArkUI is untouched. `safe_area` moved to the same per-window
>   signal in the same change. [docs/size-classes.md](docs/size-classes.md) is normative.
> - **Interactive mobile pager** — `day-pieces::pager(state, busy, pages, settled)`
>   hosts fixed-identity child slots in UIKit `UIPageViewController`, AndroidX `ViewPager`,
>   or ArkUI `Swiper`. `PagerState` supplies logical slot order, selected slot and presentation
>   epoch. Native dragging owns frame-by-frame movement; the callback reports a settled slot,
>   including the original slot when cancelled. The app freezes slot contents while `busy`
>   and commits selection only on settlement. Epoch validation rejects obsolete completions.
>   UIKit defers reconciliation beyond the animation completion stack and preserves native
>   edge Back. Android retains slot Views across adapter reorder and leaves system edges to
>   Back. ArkUI defers callbacks beyond native event delivery and checks node/gesture lifetime
>   before querying its index. All retain the supplied pages until the piece is disposed;
>   apps bound their own window (Day-News uses three) and control prefetch side effects.
>   Non-mobile builds have a static selected-page fallback, not an interactive renderer.
>   Standard `SelectionChanged` addresses logical positions for automation/accessibility;
>   it is not a gesture simulation. See `crates/day-pieces/tests/pager_paging.rs` for commit,
>   stale-callback and retained-child contracts. Native gesture tests live in Day-News;
>   Harmony is compile-checked locally and requires CI runtime acceptance.
>   Since 2026-11 `.progress(binding)` follows the position in reading-order pages: a native
>   pager realized with `PagerProps::track_progress` reports it continuously on the custom
>   channel (`progress <epoch> <position>`, `Cap::PagerProgress`), and everywhere the
>   binding rests on the selected page's position ([docs/pager.md](docs/pager.md#progress)).
> - **`nav_stack(path, root)`** — push/pop navigation bound to a `Vec<Route>` signal; native back
>   (iOS swipe/button, Android system + predictive back) arrives as
>   `Event::NavBack { already_popped }` so the path signal reconciles without double-popping. A
>   `nav_stack` nested inside a page of an enclosing push-stack host (mobile) **merges** into that
>   host — pushing its pages onto the one native container for a single back button — instead of
>   nesting a second controller; under a SPLIT host it stays standalone in the detail pane, and
>   its host is lowered `presentation: Stack` — literal *(2026-08)*: the backend realizes it as a
>   plain navigation container (a bare `UINavigationController` on iOS, a single-pane host on
>   Android) because nesting an adaptive split container inside a pane re-runs the tiling
>   decision at pane width and breaks ([docs/navigation.md](docs/navigation.md), [docs/size-classes.md](docs/size-classes.md)).
> - **Presentation** shipped as the `present`/`dismiss` duties (`PresentSpec` →
>   `PresentResult`): alert/confirm/prompt/sheets and the open/save file pickers, all native,
>   all scriptable (`assert_presented` / `respond`). Windows uses HWND-parented
>   WinRT `FileOpenPicker`/`FileSavePicker` and advertises native file dialogs. Picker
>   requests register before native setup; setup/result failures and cancellation resolve
>   as dismissed, with duplicate completion suppressed. Chosen local paths feed the same
>   `FileUrl::read` byte API as other desktop backends. WinRT picker titles cannot be
>   customized. See [docs/files.md](docs/files.md) for contracts and Windows validation.
> - **`cover(open, build)`** *(2026-07)* — a fullscreen modal Day subtree bound to a
>   `Signal<Option<Route>>` (the SwiftUI `fullScreenCover(item:)` shape): `kinds::COVER` +
>   `CoverPatch`, native modal VC on iOS, window overlay on Android, topmost root child on
>   ArkUI; registers a route adapter so `navigate`/`nav_back` present and dismiss it. Ships
>   with the system-gesture shield modifiers `defers_system_gestures(edges)` (the
>   `defer_system_gestures` duty + `Edges`) and `interactive_dismiss_disabled()`.
>   [docs/cover.md](docs/cover.md) is normative.
>   *Frame rule (2026-09-11):* the COVER node's own frame is the backend's; the core never
>   applies the parent's placement to it (it measures zero where it sits), so a relayout of
>   the parent — a window resize — cannot collapse a presented cover ([docs/cover.md](docs/cover.md)).
>   *Android touch boundary:* `DayCover.onTouchEvent` consumes touches left unhandled by its
>   descendants, including passive headers, padding and safe-area margins. Drawing an opaque
>   background does not prevent Android from dispatching a rejected DOWN to the sibling below.
>   Normal child dispatch runs first, preserving buttons, scrolling and canvas gestures; the
>   shell neither intercepts them nor advertises a dummy accessibility click action. Once GONE,
>   the shell no longer participates in hit testing and the underlying page is interactive again.
>
> The paragraphs below are the design-era rationale, kept because the trade-offs still explain
> the shape.

Navigation is where native-widget frameworks live or die (React Native spent a decade converging
on react-native-screens because a JS-composed stack never felt native). Day's resolved
position (**DP-23**: native containers): the stack maps to native navigation hosts (back-swipe,
titles, transitions for free) with a predictive-back-compatible host on Android; desktop
composes split-pane or day-driven stacks with native-style transitions. The iOS/Android
scaffolds host Day's root inside a view controller / fragment (not a bare view), which is what
made native nav containers possible without a scaffold migration.

---

## §11 Canvas

> [!NOTE]
> **Status: shipped** ([docs/shapes.md](docs/shapes.md) is normative), and extended beyond the sketch: the
> unified **shape pieces** (`rectangle()`, `rounded_rectangle(r)`, `circle()`, `capsule()`,
> `ellipse()`, `arc(start, sweep)`) record through the same display list with path-precise
> hit-testing for gestures, and fills take a **`Paint`** (a solid ink, `LinearGradient` with
> unit-space start/end points, `RadialGradient` with a unit-space center and radius, stretched
> elliptically to non-square bounds, or, since 2026-11, `ConicGradient`), replayed as native
> gradient primitives on every backend (NSGradient / CGGradient / cairo / QGradient / android
> Shader / XAML brushes / ArkUI shader effects). Live transforms (`.rotation`/`.scale`/
> `.translation`/`.inset` taking closures) re-record just the node. Later additions, still with zero backend work: `line(a, b)` / `polygon(points)` shape
> kinds (unit-point geometry over the already-replayed `Shape::Line`/`Shape::Polygon` ops),
> fractional placement via `.at(fx, fy, fw, fh)`, and `shape_group` / `shape_group_fn` — many
> shape descriptions flattened into ONE canvas leaf ([docs/shapes.md](docs/shapes.md) §3.6; Day Skies' weather
> glyphs and range bars are the reference consumers).
>
> **2026-09 — canvas fonts.** `DrawOp::Text` carries a `CanvasFont` (family, weight, slant) and
> the wire gained `OpCode::SetFont`; both anchors now position the line box on every backend
> (five backends drew `Leading` at the baseline before). GTK moved from cairo's toy text API to
> PangoCairo as this section always prescribed, and WinUI text rotates with the CTM. Two
> defaulted duties arrived with it — `font_families()` (`Cap::FontList`) and `measure_text()` —
> so a drawing app can offer the platform's font list and frame its text
> ([docs/fonts.md](docs/fonts.md); Day Sketch's Text node is the reference consumer).
>
> WinUI canvas images and image widgets share the encoded-byte registry and `BitmapImage`
> loader in `day-toolkit-xaml-sys` ([docs/images.md](docs/images.md)). Each consumer creates its own
> UI-thread image; releasing the bitmap removes its registry entry, so subsequent canvas replay
> skips it. The shared helpers are declared before canvas replay in the same `extern "C"`
> block as their definitions; Windows compiles this shim as one C++ translation unit.
>
> **2026-09 — decoded geometry is kept.** The two ops whose geometry rides a side channel, path
> and polygon, now carry a `day_spec::geometry_key` — a hash of the geometry, masked to the 53
> bits an `f64` wire slot holds exactly — in the record slot those kinds leave empty (`a`; for
> `OpCode::Clip` only its path and polygon sub-kinds, the other three having real geometry
> there). Backends keep the native geometry they decoded under that key, so a path is parsed
> once rather than once a frame. It is keyed by CONTENT, not identity, because canvas consumers
> rebuild their `PathBuilder` chains inside the draw closure on every frame — an identity would
> miss every time, and a content key hits. Purely additive: `0` means "no key" and a decoder
> that ignores the slot behaves exactly as before. Every backend now takes it: android keeps an
> `android.graphics.Path`, qt a `QPainterPath` / `QPolygonF` (copy-on-write, so a hit hands back
> a cheap copy), Web a `Path2D`, arkui an `OH_Drawing_Path` whose OWNERSHIP moves into the
> cache — the per-draw `OH_Drawing_PathDestroy` now runs only for the uncached case — and xaml
> the parsed `PathGeometry`, plus the bounding box of a clip payload, that backend clipping to
> rectangles. A stamped template is parsed once rather than once per stamped position, since the
> replay loop re-enters the same record and now hits the cache.
>
> What is verified where: android, qt, gtk and Web were RUN, drawing correctly. The arkui arm
> compiles for the OHOS target but was not run — no runtime here, and this machine's hvigor cannot
> assemble a HAP. The xaml arm is written BLIND; nothing here can build it. Both stand on CI. GTK also stopped re-encoding the whole display list
> on every expose — it encodes once in `replay` — and the web shim keeps its `Path2D`s, its
> payload now length-prefixed so a hit can jump the geometry rather than walk it.
>
> **2026-11 — image regions.** `DrawOp::Image` carries `source: Option<Rect>`, the region of
> the bitmap to draw in the bitmap's own pixels (`Draw::image_region`, [docs/images.md](docs/images.md)), so one
> decoded sprite sheet serves every icon of the vector map piece. The wire gained
> `OpCode::ImageSource`, a prefix record consumed by the image record after it, like `SetFont`,
> and the web encoder its own op 9; a whole-image draw emits neither and encodes exactly as
> before. `day_spec::clamp_image_source` is the one definition of an out-of-range region: the
> part inside the bitmap draws where its mapping into the rect puts it, an empty intersection
> draws nothing, and the C++/Java/JS decoders repeat its arithmetic. The native sub-rect draw is
> used where it is one call — AppKit `drawInRect:fromRect:` (the image's bottom-left space), Qt
> `drawImage(target, image, source)`, android `drawBitmap(bitmap, src, dst)`, Win2D
> `DrawImage(bitmap, dest, source)`, arkui `DrawPixelMapRect`, the web's 9-argument
> `drawImage` — and UIKit and GTK clip to the rect and draw the whole image scaled, which is
> exact and keeps a `UIImage`'s orientation.
>
> **2026-11: conic gradients, shadows, blend modes and inks.** `ConicGradient`,
> `Draw::shadowed` and `Draw::blended` (with `OpCode::SetShadow` and `OpCode::SetBlend` on the
> wire) draw on all eight backends, and every canvas color is an `Ink` resolved as the drawing
> records, so a drawing that reads a role or a light/dark pair records again when the
> appearance changes ([docs/canvas.md](docs/canvas.md) "Colors"). Where a backend draws one of
> them differently (a wedge fan for a conic gradient, an offscreen pass for a shadow, a blend
> mode drawn as `Normal` in PDF export) is the "Toolkit support" table of
> [docs/canvas.md](docs/canvas.md). The ArkUI arm now runs too: the conformance suite passes on
> an OpenHarmony emulator.
>
> **2026-12: layers, tiling, more blend modes, and one picture everywhere.** `DrawOp::Layer`
> composes a group separately, then recolors, blurs, fades or masks with it; it counts as a save,
> and its `Restore` ends it. `DrawOp::Tile` repeats an image over a rectangle. `BlendMode` gained
> color dodge, color burn, hard light, soft light, difference and exclusion. Wrapped text
> (`Draw::text_in`), `Draw::clip_out`, repeated gradients and hit testing (`Shape::contains`) are
> shared code over the existing operations. A `Stamp` is now defined as drawing each copy
> separately, and `day_spec::visible_ops` drops operations outside the canvas once, before any
> toolkit sees them. `Draw::text` is one line everywhere: a line break in it records as a space
> (`day_spec::one_line`). The conformance cases `canvas-same-picture-everywhere` and
> `canvas-layers-filters-and-modes` compare the result against fixed colors on screen and in
> export. On Apple platforms both toolkits now draw through `day-canvas-apple`, which moves a
> canvas to the GPU when it holds 1,000 shapes, or animates and is not small and simple.
> `CanvasProps::renderer` (`CanvasRenderer::{Automatic, Gpu, Cpu}`) asks for one or the other. It
> is read at realize; the Apple toolkits follow both requests, Android follows `Cpu` with a
> software layer, and the rest have one renderer and ignore it.

```rust
pub fn gauge(value: Signal<f64>) -> impl Piece {
    canvas(move |d, size| {
        let r = Rect::from_size(size).inset(8.0);
        d.stroke(arc_path(r, 135.0, 270.0), Color::rgba(0.5, 0.5, 0.55, 0.35), 6.0);
        d.stroke(arc_path(r, 135.0, 270.0 * value.get() / 100.0), Color::hex(0x2F6FDE), 6.0);
        d.text(&format!("{:.0}", value.get()), r.center(),
               TextStyle { size: 22.0, color: Color::hex(0x2F6FDE), anchor: TextAnchor::CENTERED, ..Default::default() });
    })
    .frame(120.0, 120.0)
    .a11y(|a| a.role(Role::Meter))
}
```

- The closure is a **binding**: reads are tracked; any signal change re-records and re-replays just
  this node.
- A canvas has no intrinsic content size. GTK accepts each proposed axis and reports zero for
  an unproposed axis, independent of prior native allocations. In particular,
  `.grow(Dimension::Width).aspect_ratio(1.0)` must keep the square's proposed height; measuring the
  `GtkDrawingArea`'s zero natural height would collapse its drawing. The native regression
  [canvas layout test](crates/day-toolkit-gtk/tests/native_canvas_layout.rs) checks square proposals,
  shrinking, and unconstrained axes (requires a display; use `xvfb-run` on headless Linux).
- `Draw` **records** into a `Vec<DrawOp>` (fill/stroke path, rect, rounded-rect, ellipse, line,
  text run, image, clip, transform, save/restore — types from `day-geometry`); the backend
  **replays natively** (`replay()` in [§8.1](#81-the-toolkit-trait)) — CoreGraphics, android Canvas, cairo, QPainter,
  Direct2D, `<canvas>`. One FFI hop per redraw (the op buffer is a packed, pod-friendly encoding),
  not one per op — this matters on Android/JNI.
- Display lists make canvas **unit-testable on `day-mock`** (assert ops) and diffable —
  `DrawOp: PartialEq` is the [§4.2](#42-primitives) binding equality gate, so an unchanged recording skips the
  replay entirely.
- Text on canvas uses the toolkit's text engine via `DrawOp::Text` (native fonts, shaping, BiDi) —
  Day never rasterizes text. Per-toolkit shaping engines are pinned in the design because the
  defaults are traps: **PangoCairo** on GTK (cairo's "toy" text API has no shaping or BiDi),
  CoreText on apple targets, `QPainter::drawText` (harfbuzz underneath) on Qt,
  `android.graphics.Canvas.drawText` (minikin), a `TextBlock` in the WinUI shim. The op carries a
  `CanvasFont` — a family from the platform list (`font_families()`, [docs/fonts.md](docs/fonts.md)),
  a weight, a slant — at an absolute size, and `measure_text()` answers the line box the anchors
  position, from the same engine.
- **Export** ([docs/canvas.md](docs/canvas.md) "Exporting"): `Drawing::record(size, draw_fn)` runs
  the same draw function once, untracked, and `to_bitmap(scale)` / `to_png(scale)` / `to_pdf()` /
  `PdfDocument` hand the recorded ops to two more request-shaped duties, `render_bitmap` and
  `render_pdf`, which replay them with the painter `replay` uses, pointed at an offscreen surface.
  A rendered bitmap is an ordinary `Bitmap` in the decode table. Bitmaps render on every toolkit
  but WinUI, whose canvas builds XAML shapes and has no painter to retarget; PDF only where the
  platform ships a writer (Core Graphics, cairo, `QPdfWriter`, android `PdfDocument`).
- Pointer/key events opt in: `.on_pointer(f)`. Accessibility of canvas content: MVP = the canvas
  node is one a11y element (label/value/role as above); **virtual child elements**
  (`UIAccessibilityElement` / `AccessibilityNodeProvider` / … ) are specified as a post-MVP
  extension of `A11yProps` so drawing-heavy pieces are not a11y holes forever.

---

## §12 Localization (Fluent)

For repeated localized searches, `SearchIndex<T>` in day-localization stores one folded label
and its word starts in folded byte offsets per item. Building the index tracks whichever locale
and labels the caller reads. Each query folds once and yields items in source order. Showcase
shares one memoized index between sidebar filtering and whole-label prefix completions.
See [Searching](docs/localization.md#searching-localized-match).

### §12.1 Files and keys

```
resource/locales/           # under the project's resource/ tree (§18.3)
  en/app.ftl                # default locale
  fr/app.ftl
  ar/app.ftl
  zh-CN/app.ftl
```

```ftl
# locales/en/app.ftl
app-title = Showcase
controls-title = Controls
name-placeholder = Your name
greeting = Hello, { $name }!
volume-label = Volume
counter-value = { $count ->
    [one] { $count } click
   *[other] { $count } clicks
}
increment = Increment
decrement = Decrement
```

Crate-owned catalogs are an opt-in alternative to the app-global catalog above.
`day_build::generate_locales()` writes `day_locales.rs`; `day_localization_ui::locales!()` exposes
`res::str` for `app.ftl` and `res::<file>::str` for other `<locale>/<file>.ftl` files.
Each file imports the crate's `app.ftl` messages and terms; duplicate imported names are
build errors, while sibling files and independent crates may reuse keys. The legacy
`generate_resources()` generator retains its global `res::str` behavior unchanged.

Generated private accessors bind a `day_localization::Catalog` static to `LocalizedText`. Its address
identifies the namespace, independently of message names. Thread-local parsed bundle caches
are loaded on first accessor use and survive app-catalog reinstallation. Resolution stays
inside that catalog (requested locale → catalog default), with shared reactive locale and
argument signals, numeric formatting, attributes and pseudolocales. Libraries do not change
the selected app locale or leak keys into the app/core fallback chain. They read their own
resource trees, never the application's flavor overlay. Root app resources still declare
launch languages and platform metadata. No native initializer or linker registry is needed,
so the lifecycle is identical on native backends and WebAssembly; layout direction remains
chosen at launch.

Dayscript accepts explicit `package::key` / `package::file::key` names after first accessor
use or explicit generated `register()`. Duplicate diagnostic names fail closed for scripts;
static identity still isolates typed calls from two versions of a crate. `day lint` handles
private workspace catalogs separately from app-global references. The
[website guide](https://daybrite.dev/docs/how-to/localization) documents setup, migration, and
translation review. The CLI's starter translation table covers navigation labels and the
Items empty-state and untitled-item text in all twenty supported starter locales. Only keys
present in the source locale are translated; app-specific text remains available for review.
`day localize add/remove` updates the app root's locale surfaces. Its optional `--workspace`
flag also maintains existing Fluent catalog trees of Cargo workspace members, including siblings of the app package.
Each catalog retains its own default language and namespace. Add fills missing files from that
default without overwriting translations. Remove protects every affected default.
`day localize list --workspace` reports drift and `day localize check --workspace` enforces
locale, file and message coverage. External dependencies and explicit CI locale lists are
maintained independently. Structural lint does not
track source-text revisions or determine whether a translation's wording is current. See
[Private catalogs](docs/localization.md#private-catalogs-for-reusable-crates-and-source-modules),
`day-build/src/scoped_locales.rs` and `day-localization`'s `scoped_tests` for contracts and regressions.

### §12.2 API

> [!IMPORTANT]
> **Status: shipped with deltas** ([docs/localization.md](docs/localization.md) is normative). The engine is
> `day-localization` with `day-localization-ui` as the app-facing API (`install_locales(default, &[(locale,
> ftl_source)])` compiles the bundles in via `include_str!` — normally through the generated
> `res::locales::install()`, [§18.5](#185-typed-resource-constants-docsresourcesmd); `set_locale`
> switches live). **Registration moved into `launch` (2026-08)**: `WindowOptions::locales`
> carries `(DEFAULT, CATALOG)` and `day::start` installs it immediately after the backend's
> `locale_hints` reach day-localization — the only ordering that resolves against the device's
> languages, and early enough for `WindowOptions::title_fn` to take a window title from the
> catalog. An app installing its own catalog before `launch` resolved against an empty hint
> list and opened in `DEFAULT`. `day::resources!()` surfaces the generated module in the same
> spirit: one line where the app used to write the `include!` itself. The
> **preferred authoring surface is now the generated `res::str::key(args…)` functions**
> ([§18.5](#185-typed-resource-constants-docsresourcesmd)) — typed, autocompleted, compile-checked keys. Keys are therefore **snake_case** (they must be Rust
> identifiers), not kebab-case as first sketched. **Revised 2026-10-21:** they are the only
> surface. Code never names a string by its key in a literal: `day lint` reports a `tr("…")` as
> `string-key`, and a table of choices holds accessors (`[fn() -> LocalizedText; N]`), not keys.
> Day's core catalog follows the same rule: its keys are `day_*` identifiers (`day_cancel`, once
> `day-cancel`), day-localization's build script generates `day_localization::key::<key>` and the typed
> `day::res::str::<key>()` from `catalog/en.ftl`, and every generated `res::str` re-exports the
> core accessors, so an app writes `res::str::day_about_website()` ([docs/localization.md](docs/localization.md)
> "Core strings the framework provides"). The ICU4X-backed `NUMBER`/`DATETIME` Fluent functions **shipped** (2026-07):
> `day-localization` registers them — plus a bundle-wide number formatter, so plain `{ $n }`
> interpolations localize too — on every bundle via icu4x 2.x (in-tree, not fluent-datetime),
> with locale-aware collation (`compare`/`sort_localized`) and a standalone decimal formatter
> (`format_decimal`, 2026-09, for the numbers that have no message to hang on — an axis label, a
> table column) alongside ([docs/localization.md](docs/localization.md)
> "Formatted values"/"Numbers outside a message"/"Sorting"/"Locale data" are normative). Apps embed icu4x's all-locale
> `compiled_data`: the CLI's per-app thinning was removed in 2026-08, having cost more in the
> CLI's own graph than it saved in an app's binary ([docs/localization.md](docs/localization.md) "Locale data").
> Plural/`select` rules work (exercised by every locale in CI), and the `res::str` typing
> forces numeric arguments where CLDR plural selection needs them. `en-XA` pseudolocalization
> shipped; `ar-XB` did not (a real `ar` locale covers RTL, [§7.8](#78-rtl-and-bidi)).

```rust
label(res::str::greeting(name))               // generated, typed (name: Signal<String> — live)
button(res::str::increment())
label(res::str::day_cancel())                 // a core string, re-exported beside the app's
```

- `res::str::<key>(…) -> LocalizedText` implements `IntoText`. Its arguments (and the `.arg(k, v)`
  the generated body passes them to) accept values, signals, and closures; Fluent handles
  plurals/genders/selection. The `tr(key)` it is built on is for generated code only.
- **Number/date formatting is NOT free**: fluent-rs registers no default `NUMBER`/`DATETIME`
  functions and does no locale-aware number rendering. `day-localization` registers **ICU4X-backed
  functions** (`icu_decimal`, `icu_datetime` — in-tree, `crates/day-localization/src/intl.rs`) into every
  bundle, plus a `set_formatter` hook so plain number interpolations localize; fr/de
  digit-grouping and plural-rules conformance is pinned by `crates/day-localization/tests/intl.rs`, and
  `day lint` flags `.ftl` references to unregistered functions and invalid format options.
- ICU4X runtime requirements accept 2.1 and newer compatible 2.x releases so an optional
  embedded Servo engine can resolve SpiderMonkey's ICU 2.1 constraints. Day has no Servo
  dependency; details and locale-data behavior are in [docs/localization.md](docs/localization.md).
- `IntoText` is a two-level design (a naive flat impl set is uncompilable — two closure blankets
  distinguished only by `Fn::Output` overlap): a sealed `TextValue` (String, `&'static str`, Cow,
  `LocalizedText`) plus exactly one closure blanket `impl<F: Fn() -> T, T: TextValue> IntoText for F`,
  plus concrete impls for `Signal<String>`/`LocalizedText`/`String`/`&str` (bare literals
  discouraged for user-facing text). The same pattern serves Fluent `.arg` values; compile-pass
  tests for all call shapes land in M1.
- `day lint` covers fluent coverage — keys missing from locales, unused keys, unknown key
  references, and a `tr("…")` naming a string by its key (`string-key`) (strict mode for CI); the bare-literal warning was not built (`res::str` makes
  keyed strings the path of least resistance instead).
- The **current locale is a `Signal<LanguageIdentifier>`** in `day-localization-ui`, initialized from
  (1) `--locale` launch override → (2) OS preference list (`Platform::locale_hints`, negotiated
  via fluent-langneg) → (3) default. Every `tr` binding reads it, so a locale change updates every
  visible string fine-grained, then one incremental relayout ([§7.5](#75-window-sizing)'s grow-never-shrink window
  policy; German is long). Each binding captures its resolved message reference once per locale —
  the per-locale parsed-bundle cache is the only cache (no (key, args) memo: Fluent args include
  `f64`, and applies are already equality-gated).
- **Per-target locale plumbing** (`--locale` must move the *whole app*, not just Day's strings):
  iOS Simulator launches pass `-AppleLanguages` via simctl; Android applies the intent-extra
  locale via `Locale.setDefault` + `createConfigurationContext` (per-app locale API on 33+) and
  routes `onConfigurationChanged` → locale signal; apple backends set `accessibilityLanguage`
  from the locale signal. Residual mixed-locale surfaces (out-of-process dialogs) are documented
  honestly.
- Fluent sources compile into the binary (the `.ftl` files under `resource/locales/` are the
  source of truth for the codegen, the lint, and the runtime alike), with per-message fallback
  to the default bundle. The `include_str!` list is generated too since 2026-07:
  `res::locales::install()` ([§18.5](#185-typed-resource-constants-docsresourcesmd)) registers
  every locale directory, so adding a language is adding a directory; `install_locales(default,
  &[(locale, ftl_source)])` remains public for app-assembled lists. Fluent's `use_isolating` stays
  **on** (FSI/PDI isolation marks around placeables); dayscript text comparison normalizes
  U+2068/U+2069 ([§14](#14-scripting-dayscript), [Appendix C](#appendix-c--dayscript-reference-v1)).
- **Native-side metadata** localization (generated `InfoPlist.strings` / `strings.xml` display
  names from reserved Fluent keys) was **not built** — the display title comes from
  `Day.toml [app] title` un-localized. The design stands for when a store submission needs it.
- Pseudolocales ship built-in: **`en-XA`** (expansion + accents) and **`ar-XB`** (RTL, [§7.8](#78-rtl-and-bidi)).
  Pseudolocalization parses messages with `fluent-syntax` and transforms only `TextElement`s
  (naive string transforms corrupt placeables and nav hosts), and pseudolocales bypass negotiation
  (an explicit pre-negotiation check — otherwise `en-XA` silently negotiates to `en`):
  `day launch --locale en-XA`.

---

## §13 Accessibility

**Native-first**: because every interactive Piece is a real native control, screen readers, switch
access, and keyboard navigation work at the level the platform provides *before Day adds anything*.
Day's job is to (a) not break it, (b) provide the uniform annotation API, (c) enforce policy.

```rust
button(icon("trash"))
    .a11y(|a| a.label(res::str::delete_item()).hint(res::str::delete_item_hint()))
    .id(id!(delete_button))

image(res::images::chart)
    .a11y(|a| a.label(res::str::q3_chart_summary()))   // or .decorative()

canvas(…).a11y(|a| a.role(Role::Meter).value(move || format!("{:.0}%", level.get())))
```

- `A11yProps { label, hint, value, role, selected, hidden, identifier }` — the three strings are
  `IntoText` on the builder (a11y strings are localized like any other, and a closure updates
  reactively: the string is re-sent alone and merged onto the node's set); `selected` is the
  platform's selected state for one item among peers, reactive the same way.
- Roles map to native: `Role::Button/Toggle/Slider/TextInput/Heading(level)/Image/Meter/Group/
  Tree/TreeItem/Tab/TabList` — most built-ins set their role automatically; `role` matters for
  canvas, custom pieces and composed chrome (the document strip's tabs).
  AppKit maps every heading level to `AXHeading` and keeps the label text as its value.
  Day uses the role identifier directly so apps can link and launch on systems predating
  the `NSAccessibilityHeadingRole` export in macOS 26.
- **Reduced motion**: `day::reduce_motion()` is the user's setting as a reactive read, and the
  gate Day's own animations already honor ([§8.4](#84-animation-and-display-frames)).
- **Announcements**: `day::announce(text)` / `announce_urgent(text)` speak a sentence through the
  screen reader without moving its focus (`Toolkit::announce`, `Cap::Announce`), for the change a
  user cannot otherwise learn about. The per-toolkit mechanism table is in
  [docs/accessibility.md](docs/accessibility.md).
- **Identifiers** ([§5.5](#55-node-identity-ids-and-the-element-index)): the verified per-toolkit truth table — no pretending:

  | toolkit | native automation-id channel |
  |---|---|
  | UIKit / AppKit | `accessibilityIdentifier` ✓ |
  | WinUI | `AutomationId` ✓ |
  | Qt | `QObject::setObjectName` (surfaces as UIA AutomationId on Windows) ✓ |
  | Android | `uniqueId` via `AccessibilityDelegate` on **API 33+** (shipped; the compat call keeps it in the node's extras below 33) — **no external automation id below 33** (`setTag` is invisible to UiAutomator/Appium; abusing `contentDescription` for ids is forbidden by lint because TalkBack reads it aloud) |
  | GTK | widget *name* is GtkInspector-only — **no public settable AT-SPI accessible-id today** (tracked upstream) |
  | web | DOM `id` ✓ |

  dayscript is unaffected by the gaps (its element index reads day-core, [§14.2](#142-the-embedded-engine)); the table
  matters for *external* tools (Appium, UIA scrapers) and is documented per target.
- Policy: `day lint` a11y rules — interactive piece without a derivable label (icon-only button,
  unlabeled image) is a warning, `--strict` error; ids leaking into a11y labels is an error
  ([§5.5](#55-node-identity-ids-and-the-element-index)). Focus order follows layout order; programmatic keyboard focus is its own shipped
  subsystem (`.focused()`, [docs/focus.md](docs/focus.md)); `.focus_group` and `.a11y_sort_priority` remain
  unimplemented.
- **Verification is automated**: the dayscript `a11y_audit` step ([§14](#14-scripting-dayscript), [Appendix C](#appendix-c--dayscript-reference-v1)) walks the
  *native* accessibility tree in-process and diffs it against day-core's expectations — nothing in
  CI trusts `set_a11y` blindly. The audit skips nodes explicitly reported hidden by the native
  backend, because retained navigation panes may omit accessibility metadata while offscreen.
  Unknown visibility still audits; `assert_native` checks visibility itself. The day-script
  regression covers hidden, visible, unknown-visibility, and unreadable snapshots.
- Reality check per toolkit lives in [§9](#9-the-eight-toolkits-and-the-extra-combinations); the honest summary: primary combinations have first-class
  native a11y; `macos-gtk` currently has none (GTK's AccessKit backend exists as of 4.18 but
  isn't in default builds), which is precisely why it's secondary. Qt is solid on both desktop
  OSes it targets.

---

## §14 Scripting (dayscript)

### §14.1 A script

> [!NOTE]
> **Status: shipped** — the showcase's real `dayscript/walkthrough.yaml` runs 200+ steps on
> every scripted target; [Appendix C](#appendix-c--dayscript-reference-v1) lists the shipped step catalog exactly.

```yaml
# dayscript/walkthrough.yaml
name: showcase-walkthrough
description: Exercise every control and take localized screenshots.
flow:
  - wait_for: { id: controls_title }
  - screenshot: home
  - input: { id: name_field, text: "Ada" }
  - assert_visible: { id: greeting_label }
  - assert_text: { id: greeting_label, key: greeting, args: { name: "Ada" } }
  - set_value: { id: volume_slider, value: 80 }
  - assert_text: { id: volume_value, text: "80" }
  - tap: { id: subscribe_toggle }
  - assert_value: { id: subscribe_toggle, value: true }   # typed per piece kind (§C): toggle=bool
  - tap: { id: increment_button, repeat: 3 }
  - assert_text: { id: counter_label, key: counter-value, args: { count: 3 } }
  - screenshot: after-actions
```

Note `assert_text` with `key:` — assertions can reference **Fluent keys**, so one script passes in
every locale (the engine resolves the key in the app's active locale). This is what makes
`day launch --locale fr-FR --script walkthrough.yaml` a per-locale test *and* a per-locale
screenshot generator with zero per-locale script maintenance.

The shipped step catalog — waiting (`wait_for`, `wait_idle`, `pause`), acting (`tap`, `input`,
`set_value`, `toggle`, `select`, `activate`, `focus`), navigation (`navigate`, `deep_link`, `nav_back`, `assert_route`),
asserting (`assert_visible`, `assert_missing`, `assert_text`, `assert_value`, `assert_focused`), dialogs
(`assert_presented`, `respond`), evidence (`screenshot`, `a11y_audit`), and termination
(`expect_exit` — the one step that tolerates the app dying, for crash-reporting flows,
[docs/break.md](docs/break.md)) — is specified in
[Appendix C](#appendix-c--dayscript-reference-v1), with `day drive` exposing the same vocabulary to agents ([docs/agent.md](docs/agent.md)).

The wire types and on-disk grammar live in the publishable leaf crate `day-script-protocol`.
`Script::from_yaml` validates the entire `flow` before execution: each entry has exactly one
operation key, the operation and its parameter types must match `Step`, and parameters cannot
replace the operation with an embedded `op`. Duplicate YAML keys and non-finite numbers are rejected. The scalar
shorthands `screenshot: name`, `pause: 1.5`, and `resize: auto`, bare null operations, UTF-8 BOMs,
and comments are handled identically by the CLI and in-process playback. `on_failure` is
`continue` (the default) or `stop`; `expect_exit` must be terminal. Host sleeps must fit a finite,
non-negative duration. Parse errors identify the one-based flow position where applicable.

A `ScriptStep` carries a typed `Step` plus annotations. Platform gates (`only_on`/`skip_on`),
`animation`, screenshot gallery metadata, and unknown future fields survive document round trips;
only the typed operation enters a wire `Request`. Gates must be string sequences and `animation`
a boolean. Document metadata such as `name` and `description` is retained too. Unknown wire
fields remain ignored by serde for forward compatibility, and omitted optional fields retain
the existing defaults for older peers. The CLI owns `${project}` expansion and all host/device
operations; the embedded engine owns main-thread execution and transport. `day drive` accepts
both flattened JSON operations and single-key entries through the same normalizer.

Compatibility paths remain: `day_script::{Step, Request, Reply, DialogMode, DEFAULT_TIMEOUT_SECS}`,
`day_script::conformance::ShotPolicy`, and `day_script::record::{steps_to_yaml, steps_from_yaml}`
re-export the shared definitions. Format/catalog and old-peer compatibility tests live in
`crates/day-script-protocol/tests`; CLI transport and recorder/executor integration tests remain
with their consumers. The leaf crate builds on native and wasm targets without a toolkit SDK.

### §14.2 The embedded engine

`day-script` compiles **into the app** through the facade's ordinary dependency. Native launch
entry points call `init`, which starts the TCP listener only when `DAYSCRIPT_PORT` and
`DAYSCRIPT_TOKEN` invite it; web launch arms the WebSocket transport with the serving session's
token. Re-exporting the shared types does not initialize either transport. The engine:

- maintains the **element index**: id → NodeId (from [§5.5](#55-node-identity-ids-and-the-element-index)), plus role/text/value accessors that
  read day-core's cached last-applied props (not platform a11y trees — one implementation, all
  toolkits; the `a11y_audit` step below is the deliberate exception that reads the native tree);
- executes steps **as synthesized Day events** (tap = the button's action path; input = the
  controlled-text path), on the main thread, between flushes (`flush_sync`, [§3.3](#33-threading-model-and-the-turn-state-machine)) — deterministic
  and toolkit-uniform. (Driving *native* input synthesis instead is deliberately rejected for v1:
  per-toolkit event forgery is flaky and permission-gated. DP-13.)
- before `tap`, flushes reactive changes and waits for `Toolkit::ui_idle`, a nonzero frame,
  and the control's enabled probe. A pending precondition retries without dispatching an action;
  once dispatched, an action is never replayed by the step. Native occlusion/hit testing and
  automatic scrolling remain outside this contract; scripts scroll explicitly where needed.
- is honest about **what it cannot verify**: the native keyboard and IME, native hit-testing,
  native animations, and out-of-process UI. Manual checks in M2/M5/M6 acceptance carry that load.
- serves the **transport** ([§14.5](#145-transport-and-rendezvous)), implements `screenshot` via `Toolkit::snapshot_window` (on a
  device or simulator the runner prefers the platform's own screen capture, so it asks the
  engine to SKIP its render — `in_process: false` — and re-asks only if that capture fails;
  rendering one per shot and discarding it cost 33.6s of a single iOS walkthrough variant —
  [docs/window-image.md](docs/window-image.md)), and
  implements **`a11y_audit`**: walk the *native* accessibility tree in-process
  (NSAccessibility/UIAccessibility — hop's proven recipe; `AccessibilityNodeInfo` on Android;
  GtkAccessible/QAccessibleInterface where present), diff role/label/identifier against day-core's
  expectations for every node with an `.id()`, and report through the normal step-result path.
  Required in M6 acceptance and the CI walkthrough on apple targets.

### §14.3 Waits and flakiness

Every retryable step has an implicit bounded wait (5 s default) — element not found yet and
pending assertions poll rather than fail instantly. `wait_idle` flushes the reactive drain
and waits on `Toolkit::ui_idle`; `tap` and `screenshot` also wait on `Toolkit::ui_idle` (native
transitions settled), which is what keeps captures from showing half-dismissed dialogs, and
`screenshot` then has `Toolkit::prepare_snapshot(host, revision)` establish the selected window's
render checkpoint. Asynchronous checkpoints are bounded and revisioned; toolkits with synchronous
native captures can delegate freshness to capture itself. The optional `capture_revision` reply
lets the runner skip Harmony's legacy fixed delay without changing whole-device framing
([docs/window-image.md](docs/window-image.md#screenshot-render-checkpoints)). (The designed richer idle definition —
in-flight `AsyncData` loads, `busy_scope()` — remains unbuilt even now that `AsyncData` shipped
([§4.5](#45-async)): the bounded-retry asserts absorb async gaps, as the showcase's async data
walkthrough steps show.) No sleeps in
well-written scripts; `pause` exists for demos. Text assertions normalize Fluent's FSI/PDI
isolation marks ([§12.2](#122-api)).

On macOS, `day screenshot ios-session [--ios-simulator UDID] -- COMMAND …` starts one
XCTest runner on a booted simulator for all the DayScript launches in COMMAND. Each screenshot
still waits for the app's render checkpoint, then requests a fresh capture of the whole display.
The first capture of each app launch uses simctl because the system launch transition can
outlast the app's first checkpoint. UIKit can delegate completion to the native screen capture.
For subsequent frames the CLI reads the primary display's UI orientation, rotates panel-native pixels, and uses the
gallery's usual PNG encoder. A missing runner, unsupported display or failed frame falls back to
`simctl io screenshot` for that capture and subsequent ones. Raw captures always use simctl.
The runner belongs to the command group and exits on completion or loss of the host heartbeat.

The CLI's `harmony_capture_tests` uses a fake `hdc` to verify that acknowledged captures
bypass the legacy delay and accept identical images without retrying; it needs no emulator.

The CLI's socket read window covers the step's retry budget, one final UI-thread dispatch,
and 10 seconds for the reply. The dispatch allowance defaults to 30 seconds, honors a positive
finite `DAY_SCRIPT_MAIN_TIMEOUT_SECS`, and is never shorter than the step's budget. The
connection window (at least 20 seconds) is also a floor; the first reply raises that floor to
60 seconds for startup without shortening a longer computed window. CLI `reply_window_tests`
and `window_tests` check these budgets with explicit overrides, independent of the environment.

UIKit screenshot readiness checks transition coordinators only on visible navigation stacks,
plus pending tab selections. Hidden stacks may retain an interrupted coordinator indefinitely.
Programmatic tab switching waits for visible push/pop transitions using 50 ms delayed retries
(up to six seconds), not a tight dispatch-queue loop. Each request has a unique ticket; a newer
request, native tab selection or host disposal invalidates older retries. Stanza-Redux's
`dayscript/navigation-settle.yaml` exercises native Back followed by rapid tab switches and
screenshots.

CLI device log forwarding uses fallible writes. A saturated or closed CI output pipe drops
the affected diagnostic line rather than panicking and stopping the forwarding thread;
subsequent device lines are still drained. `ops::log_format_tests` covers recovery after
`WouldBlock` and `BrokenPipe`.

A flow may set top-level `on_failure: stop` to abort its remaining steps after any failure.
The flow clears its named captures for the current variant before starting, so an aborted
retry cannot publish older screenshots. The default, `continue`, preserves aggregate assertion collection. Aborted steps are reported
separately from failures and platform skips; later independent scripts/locale variants still run.
This prevents a missing reader from generating minutes of dependent `web_eval` timeouts and
misleading screenshots. Existing bounded whole-variant retries still apply to a single retryable
failure; a stopped flow does not repeatedly dispatch its failed action. The CLI's socket-backed
regression test covers stop/continue behavior, and the engine's mock test checks that taps wait
for enabled state and native settling before dispatching exactly once.

Coverage-enabled runs preserve failed steps and their retry classification for that same launch
policy. Their reports retain the failure; they cannot satisfy a coverage gate. The CLI evaluates
the coverage minimum only after all steps pass, using the current attempt's reports without
combining evidence from earlier attempts. Socket-backed tests cover failed stop/continue flows
with coverage enabled and a successful flow that still fails its coverage minimum.

A stalled main thread ends a flow whatever its `on_failure`. When the engine's dispatch budget
(30 s, `DAY_SCRIPT_MAIN_TIMEOUT_SECS`) passes without the app's main thread picking the step up,
the reply carries `main_thread_stalled` (older apps: the runner also recognizes the error text),
and the runner abandons the remaining steps as aborted rather than sending each one into the
same 30 s wait — a 900-step walkthrough otherwise spends hours failing one step at a time, which
is how the Day-Showcase macos-appkit leg ran into its job limit (2026-10-11, two apps in one
sweep whose main threads stopped inside a window-server call). Before the run terminates the
app, a desktop target on macOS is stack-sampled (`sample`) into `main-thread-stall.txt` beside
the variant's captures, with the main thread's innermost 30 frames echoed into the log, so the
stall's cause is on record once the process is gone. The log shows the innermost frames because
the outer ones (`main` → `NSApplication run` → the event wait) are the same for every stall and
read like an idle loop: the two 2026-11-21 stalls (day CI runs 44957767438 and 44922159705) were
main threads blocked inside a Core Animation commit, on the runner VM's GPU and render server,
below that wait. `a_stalled_main_thread_abandons_the_rest_of_the_flow` covers both the flag and
the text path; `a_deep_stall_logs_its_innermost_frames` covers the excerpt.

A crash ends the run (the remaining variants are abandoned), with one exception: on
harmony-arkui, a crash the emulator image causes on its own relaunches that variant once. The
OpenHarmony 7.0 `x86_64_virt` image CI boots draws through Mesa 21.3.3's software rasterizer,
whose `kms_swrast_dri.so` asserts `!draw->flushing` in `draw_flush` on ArkWeb's in-process GPU
thread (`Chrome_InProcGp` in the faultlogger report) at random points of a walkthrough
(Day-Showcase CI, 2026-11-21: two runs, after 5 and 1 of 8 variants). Day makes no GL calls on
ArkUI. `diagnose::known_emulator_crash` matches the report only when all four hold: the
harmony-arkui target, a `SIGABRT` reason, that fault thread, and a `kms_swrast_dri.so` frame on
it; every crash report found for the launch must match. `script::engine_loss_verdict` then
relaunches only the variant's first attempt, only when no step failed before the crash, and
only on a device that still answers. The CLI logs `warning: known emulator GL driver crash
(Mesa kms_swrast_dri.so(draw_flush+54) aborted on ArkWeb's GPU thread Chrome_InProcGp) —
relaunching this variant once`, annotates GitHub Actions with a `::warning` in place of the
crash `::error`, and judges the variant by its relaunch: a passing relaunch counts as a pass in
the exit code, with `· relaunched once after ohos-emulator-mesa-kms-swrast-abort` on its status
line, and both attempts' reports say so (Appendix C). A second crash of any kind in that variant
abandons the run as before. A variant gets at most one retry of any kind (this relaunch, the
single-retryable-failure rerun, or the iOS/Android engine-loss relaunch), and the shell-level
retry in `daybrite/actions`' `dayapp.yml` wraps only ios-uikit under released CLIs that predate
`--locales`, so the two never stack. `diagnose`'s `the_emulator_mesa_abort_is_recognized` (the
CI report's text) and `other_crashes_are_not_the_emulator_mesa_abort` cover the matcher,
`script`'s `only_a_known_device_crash_on_a_clean_first_attempt_relaunches` the policy, and
`script_report`'s `relaunch_marks_keep_the_report_and_name_its_run` the report marks.

Harmony's CLI owns one `hilog -P <app-pid>` reader per device, resolving the pid after launch.
Replacing or terminating the run kills and reaps that reader and unregisters its host pid.
It never clears device-wide logs or falls back to unfiltered output when pid lookup fails.
This retains this process's startup diagnostics without replaying earlier variants' logs.
Separate WebView/service processes are not included; use manual device logging to inspect them.
The ArkUI deep-link C export and Rust bridge are unsafe functions: callers provide a null
pointer or a NUL-terminated URI valid for the duration of the call; the ABI is unchanged.
The `day-toolkit-arkui` NAPI wrapper owns the URI string while calling the app's C export.
See [docs/harmonyos.md](docs/harmonyos.md) and the CLI's log-reader lifecycle tests.

### §14.4 Results

> [!IMPORTANT]
> **Status: shipped differently.** The runner is `--script` on `day launch` (exit code 5 on an
> assertion failure — the CI entry point) and `day drive` for step-at-a-time agent sessions;
> a standalone `day script` command and JUnit XML output were not built. Screenshots land in
> `build/day/screenshots/<target>/<locale-or-variant>/<name>.png` (`--variant` names themed
> sets, e.g. `--variant dark --env DAY_THEME=dark`); JSON results ride the global
> `--format json` NDJSON stream. A scripted run captures the desktop toolkits and Web at a
> stated pixel size — Day.toml `[screenshots]`, 2560×1600 at 2× by default, a 1280×800-point
> window and a size the Mac App Store accepts — carried to the app as `DAY_WINDOW` +
> `DAY_CAPTURE_SCALE`; GTK and Qt render their snapshot at that scale, Web takes it as the
> driver's viewport, and macos-appkit, whose capture is the window server's pixels, opens on a
> HiDPI virtual display `day launch` creates when no attached display has the scale (website
> docs "dayscript", "Capture size").

### §14.5 Transport and rendezvous

> [!IMPORTANT]
> **Status: shipped simpler.** The protocol is **newline-delimited JSON over localhost TCP**,
> defined by shared serde types in `day-script-protocol` (`Request { token, step }` → `Reply { ok,
> error, retryable, png_base64, … }`). The engine and CLI use the same types; length-prefixed
> framing is not used. Screenshots return as base64 within the reply.

**Rendezvous** (parallel targets share the host loopback — fixed ports are a design bug): the
engine binds **only when invited** — `DAYSCRIPT_PORT` + `DAYSCRIPT_TOKEN` present in the
environment (`SIMCTL_CHILD_*` for the Simulator, intent extras on Android) — never otherwise,
debug or release. The launcher picks the port and generates the one-time token; every request
carries it, and a wrong/missing token is refused. `day drive` attaches to the same session
registry (`day stop` tears sessions down).

If the native TCP listener's `accept` fails, the engine closes the socket and rebinds the
same loopback port after 250 ms. A successful connection restores its recovery allowance.
If the replacement also fails before accepting a client, the script thread exits and the app
continues normally. This bounds idle CPU when iOS invalidates a socket during suspension.

| environment | transport | handshake |
|---|---|---|
| desktop (macOS/Linux/Windows) | localhost TCP (UNIX socket optional alt) | handshake file |
| iOS Simulator | localhost TCP (simulator shares host loopback) | handshake file via `simctl` container path |
| Android emulator/device | abstract UNIX socket `localabstract:dayscript.<app-id>` + `adb forward tcp:0` (adb assigns the host port; no on-device TCP port) | forwarded port + on-device handshake file |
| iOS device | post-MVP (usbmux tunnel) | — |
| web | WebSocket — shipped 2026-07 as sketched: the page opens `ws://<dev-server>/dayscript`, the `day launch` server bridges it to the SAME TCP protocol on `DAYSCRIPT_PORT`, so the runner is unchanged ([docs/web.md](docs/web.md)) | token in the page's `?dayscript=` query parameter |

The engine binds `127.0.0.1` only and is **not** a general remote-control surface: the protocol
allows only the step catalog.

### §14.6 Recording

> [!NOTE]
> **Status: shipped.** `day::record` (in `day-script`) plus `day launch --record <file>`; the
> showcase's **Scripting** page records and replays in-process. A recorded script is an ordinary
> dayscript.

Recording is playback run backwards: instead of turning a script into events, it turns the events
an app receives back into a script. It hangs off **one seam** — `day_core::set_event_observer`, an
optional observer that `enqueue_events` ([§8.3](#83-events)) calls for every `(NodeId, Event)` in
queue order, *before* dispatch, so it sees exactly what the app is about to receive. That is the
single point every backend funnels native events through, so the recorder needs **no per-toolkit
code** and no changes to the eight backends; a `None` observer costs nothing on the event path.
`day_core::id_of(NodeId)` (the inverse of the element index's `find_by_id`,
[§5.5](#55-node-identity-ids-and-the-element-index)) turns the dispatched node back into the
app-authored id a step would target.

Scope is **actions only, and only where the step is portable**:

- `Pressed` **and** `Tap(Point)` → `tap`, `TextChanged` → `input` (coalesced per field),
  `SelectionChanged`/`ToggleChanged` → `select`, `ListActivated` → `activate`,
  `RouteRequested` → `navigate` (coalesced),
  `NavBack` → `nav_back`.
- `ValueCommitted` → `set_value`: a slider records the value it SETTLED on, once.
- **Dropped, deliberately:** gestures other than tap, `ValueChanged` (the live value a drag
  streams — the settled one arrives separately), multi-select, and every lifecycle/menu/toolbar/
  window event. An **id-less** action has no portable step, so it is dropped too — including a
  bare positional tap.

A continuous control produces two different facts and needs both: `ValueChanged` fires on every
motion so bindings track the thumb, and nothing durable can key off it (a drag from 1 to 100 and
back to 50 emits every value between). `ValueCommitted` fires once, with the value the user chose.
Every toolkit can tell them apart, though none the same way — Qt has `sliderReleased` and
`isSliderDown`, ArkUI hands over the `SliderChangeMode` directly, Android has
`onStopTrackingTouch`, UIKit the touch-up control events, the DOM separates `input` from `change`,
and AppKit and WinUI have neither signal so they read the interaction that provoked the callback
(the current `NSEvent`'s type; the thumb's pointer capture being lost). `Step::SetValue` synthesizes
both, so a replayed `set_value` looks like a user who dragged and let go.

Both tap shapes record because the control decides which one it gets. A native `button` leaf
delivers `Pressed`, including when styled; a tappable shape or card using `Decorate::on_tap`
([§5.3](#53-the-piece-vocabulary)) delivers `Tap`. `Step::Tap` synthesizes both for that reason, so
recognizing one of them made every styled button replayable and unrecordable at once: it recorded
as nothing, silently. A node that delivers both in one pump records once.

That defect is the reason for two guards, because each half was self-consistent and only the
comparison finds the gap. `playback_and_recording_agree` (day-script) pins the executor's emitted
events against `event_to_step`: **every** event a recordable step emits must map back to that step,
since one mapping is not enough when different piece kinds receive different events. And
[`docs/recorder-matrix.md`](docs/recorder-matrix.md) is generated from `day-spec`'s `Event` enum and `event_to_step`
([§20](#20-continuous-integration)), so a new variant lands in a diff as *dropped* rather than
falling into the catch-all unremarked.

Navigation is captured off a **second seam**, not the event observer: a sidebar row, a `nav_link`,
and a stack push change the route by calling `navigate`/`pop` from an event handler, none of which
pass back through `enqueue_events`. So the route is watched instead — the nav hosts call
`day_core::note_navigation(route, label)` synchronously from their selection handlers, and the
event pump re-checks `current_route()` at each boundary as a fallback for the signal-bound hosts
whose route settles a frame late. Each is recorded as one **absolute** `navigate`, which replays a
multi-level stack (`items/item-1`) in a single step, folding in the tap/select that triggered it.

Every recorded step is **annotated** with the control it came from — a trailing `# "label"` comment
on the `id:`/`route:` line (`route: focus # "Focus"`, `id: focus_next_button # "Focus next"`),
naming the element's accessibility label, or its visible text when it has no a11y label, in the
current locale. Comments are ordinary YAML, so an annotated script parses and replays unchanged;
`annotate_yaml` renders this form, `steps_to_yaml` the bare one. `day_core::label_of(NodeId)`
resolves the label.

**Action logging** is the same machinery with the capture removed: `day::record::log_actions(true)`
(or `DAY_LOG_ACTIONS=1`, read in `day_script::init` beside `DAY_RECORD`) installs the same two
observers and echoes each action in the same vocabulary, keeping no steps and writing no file — so
it costs what the observer costs and never grows, and an app can leave it on for its whole life.
The prefix names the mode (`dayscript ▸` logging, `day record ▸` recording) and `exclude_prefix`
applies to both. The two are independent: logging survives a recording starting and stopping under
it, and a live recording emits one line per action, not two. daybrite/Day-Showcase turns it on in
`root()`, so its console reads as the script a recording would have produced.

Known gaps follow from the scope: an element the app never gave an `.id()` cannot be recorded;
slider values and native OS chrome (the file picker, the IME, permission dialogs) are outside what
Day observes — the same blind spots playback has ([§14.2](#142-the-embedded-engine)). A recording
is therefore a **starting point to edit**, not a pixel-exact replay.

The API is small: `record::{start, start_into, start_to_file, stop, is_recording,
recording_signal, script, steps, save, clear, exclude_prefix}`, with `exclude_prefix` keeping a
UI's own record/stop controls out of its own recording. `start_into(Signal<String>)` streams the
script into an editable buffer (the showcase binds a `text_area` to it); `start_to_file` flushes
continuously, so `DAY_RECORD` / `day launch --record` capture headlessly and survive a kill. The
on-disk form is the ordinary `flow:` document (the recorder and CLI share
`day-script-protocol`'s parser and serializer), so a recorded script replays cross-toolkit through
`day::play_script(yaml)` in-process **or** `day launch -t <other-target> --script <file>` — record
on one backend, replay on any.

### §14.7 Screenshot metadata and the gallery index

A `screenshot:` step may carry gallery metadata beside its capture keys: `title:` and
`caption:` (a plain string, or a locale-keyed map — `title: { en: "Home", fr: "Accueil" }`) and
`source:` (the path of the code the screen renders from, relative to the app repository). The
metadata lives on the step because that is where the capture is declared; it is **runner-side
only** — day-cli strips the keys before the step reaches the engine, so apps and the day-script
protocol are untouched (Appendix C lists the keys). A step still carrying the retired `store:`
key (the mark that once placed a capture in the store listing, 2026-09-24 to 2026-09-25) is
stripped the same way and the runner says once that the listing moved.

> [!NOTE]
> Which captures a listing shows is declared apart from the walkthrough, in
> `store/storefront.toml`'s `[storefront]` (2026-09-25; the file was `store/app.toml` for a
> day, and that name still reads with a `store-legacy-name` finding), so one capture set serves
> several listings. The file may as well
> be `store/storefront.yaml`: both formats are parsed into one tree (`store::parse_document`) before
> the declaration is read, so they resolve identically, and a directory carrying both is
> refused. The table is
> hierarchical: `[storefront.submission-info]` holds the non-localized submission metadata every
> store shares, `[storefront.<target>.submission-info]` and
> `[storefront.<target>.<store>.submission-info]` override it key by key, and screenshots sit
> beside it as `[storefront.<target>.screenshots]` (what the app's website page for the target
> shows, one row per device kind, and what its stores fall back to) and
> `[storefront.<target>.<store>.screenshots]`; each lists device kinds (`iphone`, `ipad`,
> `phone`, `tablet`) or `default`, and a locale table inside it (`…screenshots.fr`) holds the
> same lists for captures of that locale, matched by tag then by language. A list resolves
> locale first, nearest level first (the store's French list, the target's French list, the
> store's general list, the target's general list; kind before `default` at each step), the
> same order the listing text resolves in, so a locale's choices outrank a store's; an item is
> a shot name (the light theme) or `{ name, theme }`.
> Store keys are open (`altstore`, `f-droid`, …): the CLI stages `apple-app-store`,
> `google-play-store` and (since 2026-10-16) `mac-app-store`, which is `opt-in`: staged for an app
> whose listing names it, or when `day store stage -t macos-appkit` asks, so a desktop app that
> ships only a download gets no store skeleton and no listing lint. The rest ride through the
> index for whatever publishes there. A top-level key of the old flat layout is not read; `day lint` names
> it, and holds every shot name against the dayscripts and every target against Day.toml.
> The listing text lives in the same file (2026-09-25; before that in `store/<locale>/*.txt`,
> which `day store migrate` folds in): `[storefront.metadata]` is the default locale's fields
> (`name`, `subtitle`, `short`, `description`, `keywords` as a list, `release-notes`, `promo`,
> the URLs) with a table per other locale carrying what differs, and the same `metadata` table
> under a target and under a store specializes the wording for that storefront. A field resolves
> locale-first, nearest level first (store, target, shared), then the default locale's the same
> way. Any field may be `<field>-ref = "path"`, a project-relative file holding the text (both
> forms at once, a missing file, or a path leaving the project is refused), and a locale's text
> may sit in `store/storefront.<tag>.toml` beside the main file, the same tree with `metadata`
> tables alone. A key the file does not take is read past and is a `store-unknown-key` error
> (a store key the rules do not know a `store-unknown-store` warning), so a typo never stages
> and never blocks reading. `day store export` writes the whole listing resolved per target,
> store and locale as one JSON document ([docs/store.md](docs/store.md) "Exporting"), with the stores' rules in
> force under `rules`: the app's website is built from it alone (daysite reads no project
> file), and a release carries it as `storefront.json`; `day metadata --json` no longer carries
> a storefront block. `day store stage` refuses a listing with any lint error, and placeholder
> text unless `--allow-placeholders`. Everything the CLI knows about a store (label, targets,
> `deliver`/`supply` layout, fields and limits, locale spellings, screenshot kinds with their
> sizes and supply folders, the storefronts known by name alone) is one embedded
> `store-rules.toml` (`store::StoreRules`), replaceable by `--rules`, `DAY_STORE_RULES` or a
> project's `store/rules.toml`; the workflow ships a copy. The runner stamps each capture's
> `theme` and `locale` (the app's default when the run set none) into the target's index, so
> neither the index nor the site decodes the variant directory name.

`day screenshot index` resolves the declaration into the index's `listings`, per captured
target: `website`, one resolved list per device kind and locale the target captured (or the
declaration named), and `stores` with the same per store — every store the declaration names, and the store the rules stage for the target whether or not it is named, since a target-level list serves that store's listing (an index that wrote only named stores left Games-Fair's `stores` empty and its App Fair submission refused, 2026-09-25), each store's block holding only the kinds its rules list plus any the declaration names, so a CI matrix's extra profile never reaches a listing the store would refuse it from — each item `{ shot, theme }`. A consumer selects on the index alone:
`day store stage --screenshots <gallery.json | URL>` takes each kind's list for the target's
store, one capture per locale in the declared theme, and places them in the fastlane tree
(`fastlane/screenshots/<locale>/` for deliver; `fastlane/metadata/android/<locale>/images/
<phone|sevenInch|tenInch>Screenshots/` for supply, the folder from the kind), whereupon the
generated lanes stop skipping screenshots. The stores' rules live beside the placement, as data
(`store-rules.toml`, embedded and replaceable by `--rules`, `DAY_STORE_RULES`
or the project's `store/rules.toml`): `day store screenshots <index>` holds each
list to Apple's exact sizes per device, Play's 1080 to 7680 px range and 2.3:1 ratio as its API
enforces them, each store's ceiling per locale and a capture in every locale on every required
device, and `stage --screenshots` refuses a set the check refuses. The Mac rule keeps captures at
any listed size. For other window sizes it fits the whole image proportionally on the smallest
listed canvas (1280×800), centered on an opaque light or dark background. Staging checks the
Mac PNG dimensions against the index and writes the fitted RGB PNG only to the upload tree.
The release gallery keeps the original capture. A range-based kind marked `upscale = true`
(Play's, in the shipped rules) has a capture under the floor scaled up by the smallest whole
factor that clears it before placing (the halved CI tablet, 1280×800, goes up ×2), since the
store checks the pixels' count; the check judges the size the store receives (2026-09-24). The app's website reads the
same index: a target's page shows one carousel per device kind, each its `website` list in
order (daysite's landing rows), the gallery page every capture. The App Fair's queue is the first store consumer: its review shows
the declared captures per store and device, its checks hold their sizes to the same rules, and
its signing stage stages them from the release's `gallery.json` and `screenshots.tar.xz`
(2026-09-24). The shared `dayapp.yml` workflow does the same for an app that uploads on its own
with `store-screenshots: true`: its upload jobs index the run's own `screenshots-<target>`
artifact, check it, and stage with it, so no site stands between the walkthrough and the store
(2026-09-25).

The runner folds every capture it saves into `build/day/screenshots/<target>/gallery.json`,
or `<target>/<device>/gallery.json` for a run on a device profile, so two profiles' CI legs
never write one file (a merged download once garbled the colliding index and the captures
lost their metadata, 2026-09-24) (upserted across runs and variants; entries whose files are
gone are pruned), carrying the
step's metadata plus the file's facts — pixel dimensions, byte size, sha-256, and the run's
actual locale. `day screenshot index` (§16.5) merges those per-target files into one
`gallery.json`, reading a target's index and each device's beside it, and taking several
capture trees as separate roots (one per CI artifact, which is how the workflows call it, since
two artifacts can still carry an index at one path): shot order is the dayscript's declaration
order, titles/captions ship as
locale maps in `shots[]` and resolved per-capture (each entry's own locale, falling back by
primary language then English), and `website/site.toml`'s `host` turns paths into published
URLs. App sites serve the result at `<host>/gallery/gallery.json` — the machine-readable
index other sites and tools reference (crates/day-cli/src/screenshot.rs). A daysite that
publishes two build channels serves one index per build: the root one is the newest release's,
and the newest branch build's sits at `<host>/main/gallery/gallery.json`. The CLI knows nothing
of channels and spells every entry `gallery/…`, so daysite rewrites each republished entry's
`path` and `url` to its own channel's copies (2026-09-13 — until then the branch build's index
linked the release channel's images, and daybrite.dev dropped every app whose release channel had
none).

Development stand-ins such as `macos-gtk` and `macos-qt` are excluded from this unified
index by default. A comparison website can opt in with `include-targets = ["macos-gtk", "macos-qt"]`
under `[gallery]` in `website/site.toml`. Entries must name known Day targets;
the opt-in affects screenshot publication, not the app's build matrix. Tool output such as
`_drive` is never publishable. The resulting index remains authoritative for daysite's image
copying, so these explicitly included targets reach both the gallery and its public index.

A shot **with** a `title:` is gallery-curated: the daysite gallery shows the curated set when
one exists, and untitled captures stay machine-readable in the index. Curation governs the PAGE
only — daysite publishes every capture the index describes either way, and rebuilds the index it
serves from the files it actually wrote, so an entry can never name bytes nobody uploaded. (It
did once: publishing followed the page's rule while the index was passed through verbatim, and
679 of the Showcase's 2,624 indexed URLs 404'd for every site that resolved them.) `day lint`
cross-references each title/caption map's locale keys against the app's translation locales
(missing = that page silently falls back to English; unknown = usually a typo).

The index is the interface daybrite.dev's own gallery reads ([§20](#20-continuous-integration),
step 6): it fetches one per sample app — the branch build's by default, the release's once
`preferReleaseScreenshots` in `website/gallery.config.mjs` is on, and the other when the preferred
one is missing or its first capture URL does not resolve — and renders `/gallery/<App>/` from it,
linking the images where the app hosts them. A `title:` therefore names a row on two sites, and a capture published
by an app appears on daybrite.dev without a change in this repository.

A release carries the same index twice (`daybrite/actions` dayapp.yml, 2026-09): inside
`screenshots.tar.xz`, which holds the merged capture tree, and as a `gallery.json` asset of its
own, so a tool can read what a release contains without downloading the images. That pair is
what lets a project site build its RELEASE channel from the release alone
([§19](#19-repository-layout-examples-and-docs-site)). One `screenshots-<target>[-<device>].tar.xz`
per capture tree sits beside the merged bundle, for someone who wants one platform's captures.

> [!NOTE]
> **Screenshot bundle (2026-10).** `day screenshot pack` writes a release's captures as plain
> `tar.xz` files of uncompressed PNG files, ordered so a page's variants are adjacent, which
> xz's window (up to 256 MiB) compresses across captures: Day Showcase's 392 iPad captures are
> 191 MB as PNG files and 21.6 MB bundled. Every bundle opens with a `SHA256SUMS`; the merged one
> carries the index with each capture's archived size and sha-256; the per-tree bundles share the
> merged bundle's compressed bodies, so a tree is compressed once. `tar -xJf` reads them anywhere;
> `day screenshot unpack` verifies as it streams and writes compact PNG files back. The format
> replaced a raw-pixel Zstandard stream (`screenshots.frames.zst`, 2026-10-02 to 2026-10-03) and
> the earlier `screenshots.zip` of PNG files; neither is read any more. The format and the
> measurements behind it are in [docs/screenshot-archive.md](docs/screenshot-archive.md).
> Debug profile overrides optimize the active PNG/DEFLATE codec dependencies; the retired
> Zstandard codec has no dependency or profile override.
>
> **Normalized captures (2026-10).** The runner rewrites each capture it saves as 8-bit RGB
> (RGBA when a pixel is translucent) with an `sRGB` chunk and no other ancillary chunk, keeping
> the pixels, so the eleven targets' capture tools produce one file shape and the index's
> `bytes` and `sha256` are comparable. The AppKit backend converts its capture from the
> display's color space to sRGB first. `DAY_SCREENSHOT_RAW=1` keeps the tool's own file.

---

## §15 Extensibility: pieces, parts, and tweaks

### Shared maps and independent providers

`day-piece-map` defines provider-neutral camera, annotation, overlay, interaction, and status
state. It has no dependency on an implementation. Three independently packaged providers live
in that repository: `day-piece-map-canvas` implements Day's Rust canvas renderer, supporting MapLibre styles
and vector tiles without embedding a MapLibre SDK;
`day-piece-map-apple` embeds Swift `MKMapView` through the AppKit/UIKit renderer registries;
`day-piece-map-google` embeds the Android Maps SDK through the Material registry. Their optional
features and Day metadata keep native SDK dependencies out of other targets.

Apple contributes Swift sources and the system MapKit framework through the same metadata path
as Lottie's Swift bridge. Google contributes Java, its Maven coordinate, and an optional
`org.apache.http.legacy` application-manifest fragment for Play services fallback renderers.
Native renderer
release hooks disconnect callbacks and destroy provider resources. Shared `MapView` state lives
outside a provider-switch scope and belongs to one mounted provider at a time; command serials
prevent replaying a previous animation when another provider mounts. Canvas renderer diagnostics and
language/style configuration remain in `CanvasMapView`; native option types expose SDK-specific
features. `CanvasMapView` is an explicit wrapper with `common` state and separate feature hits;
all tap events use the common signal. Coordinates are WGS84 and zoom uses a 512-logical-point
Mercator world. Canvas source attribution is a wrapping, linked lower-left overlay.

Native adapters enable a hidden `native-bridge` module and its optional dependencies. Independent
typed patches bind camera, markers, overlays, interactions, options, and commands; JSON encoding
happens only at the native boundary. Reports update a camera baseline before notifying signals,
so native camera events do not echo as app commands. Options and annotation patches never
reapply cached camera positions. Provider metadata declares supported backends so Day builds
activate their renderer features. Android remounts restore from shared state, not unconsumed
Activity bundles; process-death persistence belongs to the app.

The demo and Showcase select OpenStreetMap/Apple Maps on AppKit and UIKit, OpenStreetMap/Google Maps on Material,
and OpenStreetMap on other toolkits. Google service credentials are app configuration and failures
are localized by the app. HarmonyOS uses the canvas renderer; a separate Huawei provider can implement
`MapView` without changing a provider registry or enum in the base crate. Huawei service availability
must not be inferred from an OpenHarmony target alone. See [Maps](docs/maps.md) and the external
repository's shared-state/bridge and canvas rendering tests for the contracts.


> [!IMPORTANT]
> **Status: shipped differently — and simpler.** The promise held: external crates add UI and
> platform services without touching Day or the app's scaffolds. The mechanism did not need a
> C ABI. [docs/extending.md](docs/extending.md) is the normative reference; [docs/tweaks.md](docs/tweaks.md) covers tweaks. The
> section title changed from "Day Piece packages (polyglot)" to match the shipped taxonomy.

### §15.1 The promise

Anyone can publish an extension crate exposing a unified Rust API whose native halves, where
needed, are written in the *platform's own language with its own conventional dependencies* —
Swift (+ SwiftPM packages) for ios/macos, Java (+ Gradle/Maven deps) for Android, C++ shims for
Qt/WinUI/ArkUI — without touching Day or the app's platform scaffolds.

The shipped ladder, cheapest first (a single package may mix rungs per toolkit):

- **Tweaks** (below composition; [Addendum](#addendum-2026-07-09--tweaks-per-toolkit-configuration-of-built-in-pieces), [docs/tweaks.md](docs/tweaks.md)): configure the native widget behind
  an existing built-in — `Decorate::tweak`/`native_ref`, packaged as `crates/day-tweak-*`.
- **Tier 0 — composition:** pure Day pieces (a gauge from `canvas`, `example-star-rating`). No
  native code.
- **Tier 1 — Rust renderers:** per-toolkit renderers written in Rust against the backend's own
  FFI (objc2 / gtk4-rs / jni / the C++ shims), registered link-time into each backend's
  `RENDERERS` slice with the `renderer!` macro ([§8.2](#82-the-open-renderer-registry)). Most `crates/day-piece-*` crates are
  this tier.
- **Native halves:** where a piece or part needs platform-language code or third-party native
  libraries, its `Cargo.toml` declares them under **`[package.metadata.day.<platform>]`** and
  `day build` folds them into the app's native build ([§15.2](#152-package-layout-and-aggregation)). Events come back through the
  standard sink (`Event::Custom { tag, num, text }` for open piece-defined events); foreign
  views enter the tree via `Toolkit::adopt`.

Two package kinds share the mechanism:

- **Core controls**: search fields, combo boxes, steppers, date/time pickers, color pickers,
  pull-to-refresh, pagers, and progress indicators belong to `day-pieces`. Shared protocols
  and date/time value types live in `day-spec`. Native Rust, Java, ArkTS, and C++ code belongs
  to the implementing toolkit. Controls choose native or composed behavior through runtime
  capabilities. Toolkit crates depend on `day-pieces`; `day-pieces` never depends on a toolkit.
  Spinner animation bindings apply only to indeterminate progress; determinate bars retain their fraction.
- **Optional pieces** (`crates/day-piece-*`): settings presentation, styled-text editing, and
  SwiftUI hosting remain separate packages. The facade's `settings`, `text-editor`, and
  `swiftui` features re-export them and forward toolkit selection. The `fs` and `permissions`
  features expose optional services without adding them to default UI builds. Media, Lottie, and web
  views remain in their existing external repositories.
- **Parts** (`crates/day-part-*`): headless platform services exposing signals/functions —
  device identity and battery (`day-part-device::{info,battery}`), connectivity, sensors (streaming, [docs/sensors.md](docs/sensors.md)), clipboard, prefs, haptics, sound
  (bundled clips played once or looped through each platform's low-latency engine; libpulse and the
  part's own mixer on Linux, [docs/sound.md](docs/sound.md)), wakelock
  (keeping the screen on, [docs/wakelock.md](docs/wakelock.md)), deviceinfo,
  http (requests through the platform HTTP stack, [docs/http.md](docs/http.md)), permissions (the OS consent system
  plus the build-time declarations each platform requires, [docs/permissions.md](docs/permissions.md)), location
  ([docs/location.md](docs/location.md)), fs (app-local file storage, [docs/fs.md](docs/fs.md)), local-notify (local
  notifications: post or schedule, channels, tap-to-route, [docs/notify.md](docs/notify.md)), keychain
  (small secrets in the platform's secure store by key, with a user-presence level the OS binds
  the item to where it can, [docs/keychain.md](docs/keychain.md)), and biometrics (the platform's
  own "prove it is you" prompt, [docs/biometrics.md](docs/biometrics.md)). Same
  registration and metadata machinery, no widget. Speech (text to speech, daybridge's reference
  crate) is the same kind of package in its own repository
  ([daybrite/day-part-speech](https://github.com/daybrite/day-part-speech)), and so is sign-in
  ([daybrite/day-part-auth](https://github.com/daybrite/day-part-auth): the system's auth browser,
  OpenID Connect with PKCE and verified ID tokens, Sign in with Apple, Google, passkeys); see the
  note under [§15.2](#152-package-layout-and-aggregation). (A timezone part — the wall clock, also on wasm,
  plus IANA zone facts from jiff's bundled tzdb — shipped here until 2026-09; its one consumer,
  Day-Time, now carries that module itself, since a pure-Rust dependency with no platform arm
  needs no part. The wall clock itself is `day::now_epoch_secs()` / `now_epoch_millis()`, from
  day-spec, on every target including wasm.)

  `day-part-location::geoguess::estimate()` is a one-shot, offline country ranking independent of coordinate watches and permission requests. It combines OS settings with available cellular and public-interface prefix evidence. Scores reserve weight for unknown countries. The separate `geocoder` module sends an explicit address or coordinate to the Apple or Android platform geocoder and delivers matching places asynchronously. See [country estimates and geocoding](docs/location.md#estimate-the-country).

  The keychain's `backend()` identifies its selected storage implementation independently of
  runtime availability: Linux reports `secret-service` even without a reachable session service,
  while `support()` reports `Unsupported`. `none` identifies the unsupported implementation.
  `probes_never_panic_and_agree` checks this distinction on headless CI as well as desktop hosts.

Motion sensor parts use event sources throughout (`day-part-sensors`, [sensor API](docs/sensors.md)).
The first `watch` starts a source per kind and calibration mode; the last drop invalidates queued
delivery and requests teardown. On native targets a condition-variable dispatcher serializes source lifecycle and user
callbacks, coalesces pending readings to one per source, and exits when idle. It does not sample on a
clock. Callback reentry is supported; no registry lock is held while invoking app code. Generation
tokens reject samples from replaced subscriptions. UIKit uses CoreMotion blocks. Its magnetometer
uses device-motion calibrated magnetic fields in device coordinates (`xArbitraryCorrectedZVertical`)
and withholds samples until calibration is available. Calibrated gyroscope readings share that
stream; without a magnetometer subscriber, the frame is `xArbitraryZVertical`. Membership changes
restart the stream with captured subscriber generations and invalidate old callbacks. The last
calibrated subscriber stops device motion. Raw gyro/magnetic streams remain independent.
`SensorKind::with_calibration` returns a `Sensor` accepted by `watch` and `is_available`; kind-only
calls select `Calibration::Calibrated` (the platform's normal source). Explicit uncalibrated sources
are supported for iOS gyro/magnetometer and Android's three kinds where hardware exposes them;
other targets report them unavailable. There is no silent mode substitution, and no change to
units or gravity inclusion. Sensor fusion may use hardware whose independent subscription is
paused. Android uses JNI callbacks, ArkUI SensorServiceKit, Windows WinRT events, and DOM
`devicemotion` with direct WASM callbacks. DOM delivery runs on the browser thread. Desktop Linux and macOS report unavailable;
Linux buffered IIO is deferred. This is a live-state API, not a lossless recording stream.
Lifecycle and bounded-delivery regressions live in `crates/day-part-sensors/src/tests.rs`; the
browser ABI is exercised by `scripts/ci/webdom-sensor-events-test.mjs`.


Application-owned network caches use `day-part-http::CacheValidators` with
`Request::conditional`: validators stay with the persisted representation, 304 merges metadata
without a body, and a successfully stored 2xx replaces old validators. The shared
`fetch_limited_future` collector bounds response bytes and cancels on overflow, including
unknown-length streams; bodyless responses ignore representation length. These policies live
above every native/web transport, preserving connection reuse and the platform's network
configuration. Browser CORS still applies. See [HTTP conditional requests](docs/http.md#conditional-requests-for-application-owned-data)
and the portable validator/bounded-collector tests.

HTTP upload producers distinguish EOF from failure. Apple stream writers and bridged upload
readers report producer errors and cancel their exchanges instead of reporting successful
shortened uploads. Apple, libcurl, reqwest, and bridged readers retry `Interrupted`; Apple and
reqwest workers stop between reads after cancellation. An arbitrary blocking `Read` cannot be
forcibly interrupted; it must return before its worker can release it. Apple progress uses final
[transaction payload metrics](https://developer.apple.com/documentation/foundation/urlsessiontasktransactionmetrics/countofrequestbodybytesbeforeencoding)
when coalesced task counters omit the last chunk. Counts describe provider progress, not proof
of remote storage. Host tests exercise the bridge's upload frames and the system libcurl path;
those tests do not replace Android or HarmonyOS device validation.

The reqwest provider applies idle deadlines per request rather than fixing them on its pooled
client. Upload production refreshes the pre-response idle deadline; the portable total timer
still bounds the whole operation. A stalled producer or response fails without replaying the
write. Regression tests in `crates/day-part-http/tests/upload_timeouts.rs` cover producer errors,
interrupted reads, progress, cancellation, deadline overrides, and reuse after failure. Provider
and network faults can leave a write's outcome ambiguous; consumers must reconcile remote state.

`Nav::icon_progress` is a separate reactive route-key binding, lowered to an icon-only patch
rather than a row rebuild. Row changes re-map progress to current indexes. AppKit/UIKit
render a muted circular Core Animation overlay, indeterminate rotation or determinate fill,
without Rust timers or changes to text geometry; visible cells update in place and recycled
cells use stored state. Other toolkits ignore the optional decoration. `Nav::badge_spinner` is
the same kind of binding for the badge slot: the route keys of the rows whose work is running,
lowered to `NavMenuPatch::BadgeSpinner(Vec<usize>)`. AppKit and UIKit put the platform's small
spinner in the row's trailing accessories in place of the badge text, a composed sidebar draws
`spinner()` there, and the other native sidebars keep showing the badge. `Nav::on_activate`
hears `Event::ListActivated` from the sidebar's node, which AppKit sends for a double-click on
a row ([docs/navigation.md](docs/navigation.md)). Progress can be sourced
from `fetch_limited_with_progress_future`, whose observer runs on the polling thread and
reports unknown total for absent or encoded content lengths. See the HTTP and navigation docs
and their progress-accounting/no-row-rebuild regressions.

Downloaded sidebar thumbnails use `NavItem::icon` with absolute local paths. AppKit and UIKit
keep these images in their original colors, while bundled symbols retain template tinting.
Applications own download/cache lifecycle and use changed filenames to invalidate native
caches; trailing badge icons can indicate independent per-row activity alongside unread
counts. See [navigation](docs/navigation.md).

Typed preference values and their shared store live in `day-part-preferences`. Settings owns
presentation and its application-level appearance/language declarations. The facade's default
`prefs` feature exposes typed values without a settings dependency.

`async_image` composes the core decoder and canvas. Each source replacement aborts its prior
decode task, clears the old bitmap, and shows a placeholder until completion. Disposal aborts
the pending task. HTTP loading is an optional facade helper above this layer. There is no
remote-image renderer registry. Activity uses the existing progress protocol with `Animating`
patches and a large-size property; there is no second activity protocol.

The pager's composed path retains each page's scope and hides inactive native subtrees through
`Toolkit::set_presented`, removing input and accessibility participation. Pull-to-refresh uses
separate indicator and gesture capabilities. AppKit and GTK attach overscroll observers
through `Toolkit::attach_refresh` in the composed path. Qt, WinUI, and browser indicators
can be driven programmatically without claiming a user pull gesture.

The prototype map and rating packages are removed. Showcase owns its card and badge
composition examples. Maps now live in the external shared-state and provider crates described
at the start of this section.

### §15.2 Package layout and aggregation

On UIKit, an embedded Settings group measures each Day control at the proposed table
width before the native table computes its row and section heights. The enclosing scroll
view receives the whole group’s height on its first layout, including inline sliders and
custom content. UIKit still measures the native labels, section headers, and footers.
For inline and custom rows, UIKit positions a container inside the cell. Day lays out
the control at the origin of that container, preserving its position on later layout passes.

HarmonyOS Settings group pages retain their native `ListItemGroup` cards inside a
content-sized, non-scrolling `List`; a Day `scroll` owns the viewport. This lets tree-based
`scroll_to` reveal controls inside `Group::custom`, which a native-only list viewport could
not expose to the shared scroll traversal. `group_body` still leaves scrolling to its caller,
and the settings root keeps its native list viewport. See [settings](docs/settings.md) and
Day-Skies' `scripts/weather.yaml` custom-city regression. Local validation compile-checks
ArkUI; emulator acceptance remains in CI.

> [!NOTE]
> **Settings providers (2026-10).** A second link-time registry joined `RENDERERS`:
> `day_piece_settings::PROVIDERS`, a `linkme` slice of `&'static Provider` that a piece or part
> crate fills with `day_piece_settings::provider!` to contribute a group to the app's Settings
> surface (the self-updater's Updates group is the first). Same layering as §8.2: the slice is
> the zero-setup path on native targets; on wasm, and wherever order matters, the app names the
> provider (`Preferences::provider(&UPDATES)`, `register_provider`). Normative:
> [docs/settings.md](docs/settings.md#providers).
>
> **Provider groups (2026-11).** A group gained what a crate needs to contribute a page of its
> own to every app that depends on it: `Group::featured()` (a card on the mobile settings root,
> under the About header, which does not count toward the one-group-inline rule),
> `Group::sections_with(build)` (sections read when the group's page is built and rebuilt when a
> tracked read changes; a desktop Preferences window reads them when the page is first
> selected), and `Group::image` / `Row::image` (a leading picture from encoded bytes, drawn
> natively by the UIKit and Material arms and by the composed pages). A provider's `id` is
> reserved for its group: `Preferences::install()` keeps one group per id, the provider's ahead
> of an app's. The first provider outside this repository is
> [day-piece-appfair](https://github.com/appfair/day-piece-appfair), whose `startup` also
> registers lifecycle handlers. Normative:
> [docs/settings.md](docs/settings.md#featured-groups-and-live-sections).
>
> **About sections (2026-12).** `About::section(Section)` carries an app's own rows (facts, links,
> pages) under the links, drawn with the native rows a settings group uses on the phones and in
> the composed page; `Row::icon` gives any row a tinted leading glyph (a `GroupIcon`, as a
> group's). `Prefs::about_page()` on the phones is the root of a stack of its own, so an app can
> show its About as a destination of its own navigation. Normative:
> [docs/settings.md](docs/settings.md#about).
>
> **External repositories (2026-09).** `day-piece-lottie`, the layout example below, moved out of
> this tree into [daybrite/day-piece-lottie](https://github.com/daybrite/day-piece-lottie) — the
> first piece to live in its own repository, and the reference for the next one. `day-part-speech`
> followed as the first part ([daybrite/day-part-speech](https://github.com/daybrite/day-part-speech)),
> under the same rules; a part adds nothing to them, since a bridge crate's arms ride
> `cargo metadata` and its `build.rs` like any dependency's. `day-piece-webview` followed
> ([daybrite/day-piece-webview](https://github.com/daybrite/day-piece-webview)) with its eight backends;
> it registers its evaluation operation through Day's general
> [piece-operation interface](docs/extending.md#named-piece-operations). `day-part-auth`
> (2026-10, [daybrite/day-part-auth](https://github.com/daybrite/day-part-auth)) started life
> outside the tree: it is the first part whose arms span Swift, Java, JavaScript and a Rust
> Windows arm from one `bridge!`, and the consumer of the stacked `on_open_url` handlers
> ([§8](#8-the-toolkit-specification-day-spec)). Nothing about
> the layout or the aggregation changed; what an external repository adds is a dependency rule
> and a test harness. Its Daybrite-owned dependencies use the crates.io requirement `0.*`
> before Day 1.0, and the
> repository publishes its own crates to crates.io on a version tag (daybrite/actions'
> `daylib.yml`, [§20](#20-continuous-integration)), so an app takes pieces and day the same way and cargo unifies them by
> version. (Until 2026-10-25 they named the bare canonical git URL, since cargo unifies a git
> dependency only when URL and ref match.) A push builds against everything's `main` through
> `day patch --main`, which follows each `day-*` crate to the repository crates.io records for
> it; a nightly run builds against the newest releases. The consuming app's `Cargo.lock` picks
> the tested versions for the graph; `0.*` permits upgrades across 0.x minors, including
> breaking changes. `[package.metadata.day] compat = "0.*"` accepts the pre-1.0 series;
> older `X.Y` notes still report minor mismatches. The policy covers internal dependencies,
> sibling libraries, apps, and default scaffolds; package release versions stay concrete
> and 0.x version bumps preserve the wildcard. Test-only path dependencies omit versions
> so Cargo strips reverse edges during publication. See
> [CONTRIBUTING](CONTRIBUTING.md#dependency-policy-before-day-10).
> Every command that compiles (`day build`, `launch`, `test`, `relaunch`, `pack`) refuses a
> graph carrying two copies of any day crate (`crate::patch::verify_graph`, asked from
> `ops::build`). A `demo/` app in the repository depends on the crate
> by path, and its dayscript is the on-device test; `day patch --local <checkout>` takes any
> number of checkouts (day, pieces, parts) and works from a piece crate's own root, and
> `day patch --git <fork>[@<ref>]` writes a committable table that takes a repository's crates
> from a fork for the whole graph, external pieces included. In this tree the `swift-packages`
> key is exercised by a fixture piece in `scripts/ci/scaffold-check.sh` (ios-uikit).
> The SwiftPM and Maven versions these tables declare are kept current by the `daydeps`
> workflow in `daybrite/actions` ([§20](#20-continuous-integration)); an entry written as a
> table with `updates = false` is skipped, and the build ignores that key
> ([docs/extending](docs/extending.md#keeping-swift-packages-and-maven-artifacts-current)).

The shipped layout — everything rides `Cargo.toml`, no side manifest:

```
day-piece-lottie/
  Cargo.toml            # the Rust API crate (one feature per toolkit) + [package.metadata.day.*]
  src/lib.rs            # pub fn lottie(source) -> impl Piece  + per-backend renderer! modules
  src/DayLottie.java    # Java shim, linked into the app's Gradle build
  platform/ios/swift/…       # Swift shim sources, compiled into the generated DayPieces package
  platform/harmony/ets/…     # ArkTS sources, staged into the hvigor project (when the piece has an arm)
```

The `platform/` directory mirrors an app's, and holds source fragments only: a piece's
`platform/ios` is not an Xcode project, and nothing in it builds where it sits — `day build`
reads the paths from the metadata below and folds them into the app's host projects.

```toml
[package.metadata.day.android]
java = ["src/DayLottie.java"]              # dirs → Gradle java srcDirs; a single .java/.kt file is linked under build/day/android/piece-java by its package
res = []                                   # dirs → Gradle res srcDirs (piece-shipped styles/drawables)
gradle-dependencies = ["com.airbnb.android:lottie:6.x"]
gradle-repositories = []                   # extra Maven repos if needed
permissions = []                           # <uses-permission> entries merged into the manifest
proguard = []                              # R8 keep rules for classes native code reaches by name

[package.metadata.day.ios]
swift = ["platform/ios/swift"]             # Swift shim source dirs
swift-packages = [{ url = "https://github.com/airbnb/lottie-ios", from = "4.0.0", products = ["Lottie"] }]
frameworks = ["CoreLocation"]              # system frameworks the app must link (xcodebuild ignores Rust #[link])
platform = "16.0"                          # optional: minimum OS this contribution needs (max across crates wins)

[package.metadata.day.macos]               # the macos-appkit leg (docs/swiftui.md): same shape as .ios,
swift = ["platform/apple/swift"]           # compiled by `swift build` and statically linked into the cargo binary
swift-packages = [{ path = "swiftui", products = ["MyViews"] }]  # local packages allowed on both Apple legs;
                                           # public SwiftUI views in them are scanned and exported (docs/swiftui.md)

[package.metadata.day.ohos]
ets = ["platform/harmony/ets"]             # ArkTS source dirs, staged into the hvigor project

[package.metadata.day.piece]
backends = ["appkit", "dom"]               # backends this crate carries a renderer feature for
assets = ["web"]                           # data-asset dirs staged into every app under the
                                           # crate's name (docs/extending.md)

[package.metadata.day.web]
modules = ["web/day-sql.js"]               # ES modules the web-dom host page imports before it
                                           # instantiates the app (docs/web.md "Web modules")
files = ["web/day-sql-worker.js"]          # staged beside them, for the modules to load
wasm-bindgen = true                        # the crate needs the wasm-bindgen runtime; `day build`
                                           # binds the app's module (docs/extending.md "wasm-bindgen")

[package.metadata.day.permissions]
uses = ["camera"]                          # PORTABLE permissions this crate needs (docs/permissions.md)

[[package.metadata.day.flatpak.bases]]     # a Flatpak base the crate's native library needs (docs/extending.md)
toolkit = "qt"
library-prefix = "libExampleEngine"        # selected only when the packed binary links it
id = "org.example.Engine.BaseApp"

[package.metadata.day.flatpak]
finish-args = ["--socket=pulseaudio"]      # sandbox permissions the crate needs at run time, added
                                           # to the manifest of any app that depends on it

[[package.metadata.day.appimage.env]]      # an AppImage launcher default for one toolkit (docs/extending.md);
toolkit = "qt"                             # set only when the user's environment leaves it unset
name = "QT_MEDIA_BACKEND"
value = "ffmpeg"
```
> [!NOTE]
> **Assets a piece ships, and pieces that depend on pieces (2026-09).**
> `[package.metadata.day.piece].assets` names directories the crate carries rather than code;
> `day build` stages each into the app's bundle under the crate's own name, on every target, so a
> piece resolves its files by that name everywhere and cannot collide with the app's or another
> piece's. A dev desktop launch stages them under `build/day/assets/` and probes them through
> `DAY_PIECE_ASSET_ROOT`, because the app's own assets are read where they lie.
> The same change made every contribution scan resolve with the piece-backend feature union: an
> inner piece is an optional dependency behind the outer one's backend feature, so without it its
> frameworks, Java, ArkTS, permissions and assets never reached the app
> ([docs/extending.md](docs/extending.md)).

> [!NOTE]
> **Web modules (2026-10).** `[package.metadata.day.web]` is how a crate ships a hand-written
> browser half. `day build -t web-dom` reads it from the crates the wasm build links, stages each
> crate's files flat into `dist/modules/<crate>/`, and lists the modules in
> `window.__DAY_MODULES`, the list the generated
> daybridge arms already rode. The shim imports each before instantiation: `register(rt)` returns
> wasm imports, and `start(rt, module)` gets the compiled app module and is awaited before the
> app's entry point. day-sqlite-worker is the first user; the SQL channel and worker script moved
> out of day-cli's host page into it ([docs/web.md](docs/web.md)).

> [!NOTE]
> **wasm-bindgen on request (2026-12).** A crate that sets `wasm-bindgen = true` in
> `[package.metadata.day.web]` makes `day build -t web-dom` run the wasm-bindgen CLI (the exact
> version of the resolved `wasm-bindgen` crate, from `PATH` or installed once into the CLI's
> cache under `tools/`) over the app's module. The generated loader is staged as `bindgen.js`
> with its `env` imports removed, `window.__DAY_BINDGEN` names it, and the shim merges its
> import object with `env` and calls its finish step after instantiation. Apps without the key
> build exactly as before. The first user is day-piece-gpu-surface's wgpu companion (WebGPU in
> the browser) ([docs/extending.md](docs/extending.md)).

> [!NOTE]
> **Localized reasons (2026-09).** A reason is a catalog message (`permission_<name>` in
> `resource/locales/<tag>/app.ftl`) as well as inline Day.toml text; `day build` writes the
> translations to `platform/ios/Runner/InfoPlist.xcstrings` and to per-locale HarmonyOS
> `string.json`s under `build/day/harmony/project/`, `day lint` reports the locale that lacks one, and `day metadata --json` carries
> `reasons` per locale ([docs/permissions.md](docs/permissions.md), "Localized reasons").
> The stale-catalog lint accepts Git's CRLF checkout line endings on Windows while still
> reporting missing catalogs and changed permission text. The regression test
> `apple_permission_catalogs_accept_windows_checkout_line_endings` in
> `crates/day-cli/src/lint.rs` covers both Apple platforms.


`[package.metadata.day.permissions]` is machine-facing only: a library declares WHICH permissions it
needs, never the user-facing reason, which is app copy and lives in the app's `[permissions]` table
in Day.toml. A permission's explicit platform list applies to dependency contributions too.
An app may declare notifications only on Android when its iOS badge uses the local notification
API. A contribution the app has given no reason for is a hard build error on iOS and
HarmonyOS — the alternative is an app that builds and then terminates on a device.

Qt/WinUI/ArkUI native halves are C++ compiled by the crate's own `build.rs` (the `-sys`
convention, with `day-toolchain` locating SDKs) — no metadata needed. The exception is a HarmonyOS
component that exists only in **ArkTS** (the C node API cannot construct a `Web` or a `Map` at all):
those pieces declare `ets` dirs above, and day-toolkit-arkui's generic piece bridge (`registerPiece` /
`pieceEvent`) mounts the ArkTS-built FrameNode in the Day tree — one seam for every such piece, not
one shim entry point per piece ([docs/extending.md](docs/extending.md)). OS-API *parts* select
their half by OS (`cfg(target_os)`), so battery on `macos-gtk` gets the IOKit half, exactly the
extra-combo case the design worried about.

> [!NOTE]
> **Status: one deliberate exception (2026-07).** Permission declarations ([docs/permissions.md](docs/permissions.md)) are
> written into CHECKED-IN Apple scaffold files: iOS/macOS `Info.plist` usage-description keys
> and localized catalogs. HarmonyOS now merges permissions into its staged native project.
> `sync_uiappfonts` already set that precedent for
> `UIAppFonts`. Two alternatives were evaluated and rejected: `INFOPLIST_KEY_*` build settings are
> consumed only when `GENERATE_INFOPLIST_FILE = YES`, which the scaffold leaves at its default `NO`
> (flipping it is a full scaffold rewrite plus a migration); and pointing `INFOPLIST_FILE` at a
> generated merged plist is architecturally right but breaks the IDE escape hatch — ⌘R in Xcode
> would produce an app that crashes on first camera use with no signal that `day build` was
> required. What keeps the exception honest: Day writes and removes ONLY keys inside a closed
> managed set derived from the declaration table, every other byte is preserved, and two consecutive
> builds produce a byte-identical file.
>
> The staged HarmonyOS manifests are parsed as JSON5 with `json-five`'s round-trip AST. Identity edits
> operate on string properties; permission regions belong to `module.requestPermissions`;
> shortcuts read the named `EntryAbility` and merge its metadata array. Comments, quoting,
> unrelated entries and whitespace survive, and malformed JSON5 is rejected before a write.
> SDK selection reads only `app.products[].runtimeOS` in the root build profile; comments or
> unrelated top-level `products` cannot opt an OpenHarmony host into HMS kits. The SDK-selection
> regression test reads the actual scaffold build profile to keep that nesting contract covered. `json5::tests`, `ohos::identity_tests` and the bridge SDK-selection tests cover
> these contracts. A small token-span correction covers json-five 0.3.1's block-comment end
> offset so its round-trip rendering retains the closing slash.


**Aggregation never mutates the scaffolds** — this principle shipped intact for everything else. `day build` reads
the resolved dependency graph via `cargo metadata`, collects every crate's
`[package.metadata.day.<platform>]`, and regenerates gitignored files the checked-in scaffolds
reference generically, exactly once:

- **android**: contributions land in `build/day/android/day-pieces.json`, which Day's Gradle
  plugin (§17.4) reads generically (srcDirs, dependencies, repositories) — no per-piece Gradle
  edits, ever. Permissions merge through a generated manifest overlay. Release builds minify
  with R8: Rust reaches Java by name, so `day build` folds in keep rules — the ones every
  `java_class!` binding records in the app's native library (`day-jni-keep.pro`, §15.7),
  day-toolkit-material's own (classes with natives), and each app/piece's declared `proguard` file for
  what something reaches reflectively — so minification never renames a JNI-reached class out from
  under native code ([docs/extending.md](docs/extending.md)).
- **apple**: the CLI generates a LOCAL SwiftPM package at `build/day/ios/DayPieces` whose
  `Package.swift` lists every piece's `swift-packages` and compiles every piece's staged Swift
  shims; the selected `.xcodeproj` depends on that one package — adding an iOS piece is pure
  `Cargo.toml` data, no `.xcodeproj` edits. (Flutter's generated-plugin-package pattern,
  as designed — under the shipped name `DayPieces`.) `swift-packages` entries may also be **local**
  (`{ path = "…" }`, relative to the declaring crate): the package's transitive SwiftPM
  dependencies come along, and its public SwiftUI views are scanned and exported as typed Rust
  constructors plus generated hosting glue ([docs/swiftui.md](docs/swiftui.md)). A `platform` key raises the
  generated package's floor and the leg's deployment target (conveyed as an xcodebuild
  command-line setting — the host project is never edited).
- **macos** (2026-08, [docs/swiftui.md](docs/swiftui.md)): the same aggregation for `[package.metadata.day.macos]`,
  scaffold-free because macos-appkit has no scaffold to reference it — the CLI generates
  `build/day/macos/DayPieces` (static library product), builds it with `swift build`, and
  statically links the archives into the cargo binary via `cargo rustc -- <link args>`
  (`-force_load` on the DayPieces archive keeps the by-name-resolved provider classes). Apps with
  no macOS Swift contributions keep the exact prior cargo build, with no Swift toolchain
  requirement.

- **harmonyos**: piece `.ets` stages into the hvigor project at `entry/src/main/ets/daypieces/<crate>/`
  beside a generated `DayPieces.ets` aggregator, whose `registerDayPieces(uiContext)` the checked-in
  host page calls once. Hvigor compiles ArkTS only from inside the module, so unlike the android/apple
  legs these land in the project rather than `build/day/` — the scaffold gitignores the directory, and
  the generated pair is rewritten from scratch every build so a removed piece leaves nothing behind.

This mirrors how Flutter plugins carry `android/`/`ios/` folders the tool weaves into host
projects. It is the reason Day's scaffolds are real Xcode/Gradle projects ([§17](#17-the-conventional-day-project-and-daytoml)).

**One module per build system, not one per crate (decided 2026-08).** Every contributing crate's
native sources land in a *single* generated unit per platform: one `DayPieces` SwiftPM target, one
Gradle `:app` module (sources referenced in place through `srcDirs`, never copied), one `daypieces`
ArkTS directory. The alternative — a module per crate, `day-x` → `DayX` — was evaluated and
declined for now, because the price of a module differs by an order of magnitude across these build
systems while the benefit does not. Gradle and hvigor modules cost configuration time, a manifest,
a namespace, an R class, and a resource-merge pass each, and buy nothing: Java/Kotlin packages
already namespace, and Android never stages a copy at all. Swift is the exception in kind: a
SwiftPM target IS the module, and **subdirectories inside it are not namespaces**, so two crates
declaring the same module-scope type collide with an error the app author cannot fix in either
crate.

The chosen answer for that is detection rather than partition: day-build already parses contributed
Swift for the SwiftUI bindings, so it collects top-level type names per crate and fails with both
crate names when two collide. Two enhancements stay on the shelf, each with a stated trigger:
(1) **per-crate SwiftPM targets** with `DayPieces` as an umbrella — worth doing at three or more
contributing crates, or at the first collision a rename cannot resolve, and cheap because the graph
is flat (contributing crates' native halves never call each other, so there are no inter-module
edges to compute); (2) **a generated Gradle module for one crate** — only when a crate needs
settings that cannot merge into `:app` (its own `minSdk`, a compiler plugin, consumer ProGuard
rules, a different JVM toolchain), and never as a wholesale conversion. Module splitting would not
fix `@objc` class-name collisions, which live in a process-global namespace; that stays a naming
rule, and is why [§15.6](#156-daybridge-foreign-language-implementations-of-a-rust-api) derives every bridge name mechanically.

Apple contribution metadata includes `libraries` alongside `frameworks`. Libraries can be
conditional on a feature of the declaring Cargo package. `linker-options` uses the same gating
for native linker options. Discovery includes active build-flavor
features. This carries optional native dependencies through Cargo staticlibs into Xcode's final
link without linking them in default builds. See [docs/extending.md](docs/extending.md) and
`pieces::apple_library_tests` for the contract and regression test.

### §15.3 dayffi: the C ABI (superseded — never built)

> [!WARNING]
> **Status: superseded.** The design specified a versioned C ABI (`DayValue` tagged trees, a
> `DayPieceVTable` with sync/async commands, `day_host_emit`, generated per-platform
> registrants) so native-language halves could implement pieces behind a stable boundary. None
> of it was needed: the shipped extension crates pair **Rust renderers** (tier 1, `adopt`ing
> native views created by their own shims) with **staged native sources**
> (`[package.metadata.day.*]`, [§15.2](#152-package-layout-and-aggregation)), and the open event channel shipped as the primitive
> `Event::Custom { tag, num, text }` — one string and one number cover every real piece so far
> (webview URLs, picked dates, media positions), with no cross-language value-tree management.
>
> What survives of the design in practice: `Toolkit::adopt` (foreign native handles enter the
> tree and are framed/measured/snapshotted like built-ins, with the ownership rules the design
> spelled out — retained ObjC objects, JNI globals promoted before Rust sees them, ref-sunk
> GObjects, parentless QWidgets), and the threading rule that native callbacks re-enter through
> the main-loop post. If a future piece genuinely needs rich structured payloads or
> out-of-process native logic, the dayffi design remains in this file's git history
> (pre-2026-07 revisions) as the starting point.

Reference examples of the shipped mechanisms are in [Appendix B](#appendix-b--extension-examples): **ComboBox** (tier 1 — one native
control per toolkit), **Battery** (a part: headless, per-OS halves), **WebView** (commands +
events over the shipped channel), **Lottie** (bridging famous native libraries via
`[package.metadata.day.*]`).

### §15.4 day-lite: the dynamic-language extension surface

> [!NOTE]
> **Status: new (2026-07); in its own repository since 2026-09**
> ([daybrite/day-lite](https://github.com/daybrite/day-lite)). Normative doc: that repository's
> `docs/lite.md`. The `dyn-registry` feature it drives stays here, in day-pieces, and day's CI
> compiles and tests it with the feature turned on.

Where §15.1–§15.2 extend day with *compiled* Rust crates, `day-lite` extends it with
*interpreted* apps: JS/TS **miniapps** (W3C MiniApp-shaped packages served from any git
repo/static host) run inside a compiled **superapp** and drive real pieces through a
`dyn-registry` feature in day-pieces — a runtime registry of piece constructors and
`Decorate` modifiers keyed by name, which any compiled-in extension crate joins via the same
registration macros (so a superapp's custom pieces are scriptable automatically). JS signals
are day-reactive `Signal`s (one reactive system across both languages), parts are exposed as
permission-gated bridge modules, and sqlite + a sandboxed filesystem are built in. day-lite's runner runs
a miniapp's own headless tests against day-mock. The reference superapp embedding (catalog,
install/update, permission disclosure) lived in `apps/daylite` and was removed from this
repository in 2026-08. The runtime crate followed in 2026-09, with its history, into
[daybrite/day-lite](https://github.com/daybrite/day-lite), where it depends on the day crates
through the bare git URL like the external pieces and parts
([§15.2](#152-package-layout-and-aggregation)).

### §15.5 External toolkits (Stage 0 — experimental)

> [!NOTE]
> **Status: Stage 0 shipped (2026-08).** The registration seam only: a crate OUTSIDE this
> repository declares a platform-toolkit pair in `[package.metadata.day.toolkit]`, and the CLI
> resolves `-t <name>` against builtin ∪ declared ([docs/extending.md](docs/extending.md) "External toolkits"). A
> declared target inherits the desktop pipeline — build, launch, log streaming, dayscript,
> sessions, a `day doctor` probe, the `day metadata` catalog entry (`external: true`) — and is
> refused by `day pack` and `day new` with explicit errors. The app-side entry is
> `day::launch_external`, the cfg-free launcher that starts the dayscript engine exactly as the
> feature-gated launchers do. The toolkit SPI itself (day-spec's `Toolkit`/`Platform`, `Event`,
> `Cap`, the props structs) stays UNSTABLE and unpublished: an external toolkit pins the day
> crates to a git revision. Publishing the SPI crates, a conformance kit, and pack hooks are
> Stage 1, deferred to SPI stabilization — the dayffi record (§15.3) is the cautionary precedent
> for freezing an extension boundary early.

### §15.6 daybridge: foreign-language implementations of a Rust API

> [!NOTE]
> **Status: v1 in the tree through phase 7 (2026-08).** Every arm language ships — Swift, Kotlin,
> Java, ArkTS, JavaScript, C, C++ — with `day-part-speech` as the reference crate (since 2026-09
> in its own repository, [daybrite/day-part-speech](https://github.com/daybrite/day-part-speech);
> [§15.2](#152-package-layout-and-aggregation)) and a Showcase demo driven by a dayscript
> walkthrough on each target. [docs/bridge.md](docs/bridge.md) is the normative
> contract (type table, ownership rule, threading rule, name derivation) and remains the place to
> read before writing an arm; this section is the architecture-level view. What is left is
> migrating the remaining synchronous parts and the CI gates (phases 8–9). Line-number
> remapping is best-effort per language (Swift, C/C++, JS, and ArkTS have it; Kotlin and Java do
> not, so long arms there stay in their own files).
>
> **The callback tier shipped 2026-09** ([docs/bridge.md](docs/bridge.md) "Callbacks"): a
> function whose last argument is `day_bridge::Done<T>` returns once the platform accepted the
> request and answers once, later, through a `u64` token — `<fn>_async(…, on_done)` and
> `<fn>_future(…)` are generated on every target, each language gets `<fn>_complete`/`<fn>_fail`
> helpers over one exported symbol per function, and `day-async` (§3.2) holds the oneshot and
> token registry beneath. One divergence from the recorded design below: a completion runs on
> the thread the platform delivers it on, and the generated future is what brings the answer
> to the UI thread — generated code never posts to the main loop, so a bridged crate still works
> in a plain `main` and under `cargo test` ([docs/async.md](docs/async.md) rule 3). The ArkTS arm
> gained its Rust half with the tier: the ArkUI shim dispatches a call onto the JS thread
> (`day_ark_bridge_invoke`, posted and awaited from any other thread) and settles a returned
> promise into the token; the host registers every arm at startup (`registerDayBridges`).
> **The stream tier followed** ([docs/bridge.md](docs/bridge.md) "Streams"): a function whose last
> argument is `day_bridge::Emit<T>` delivers values in order and ends once, through the generated
> `<fn>_stream`/`<fn>_stop` and each language's `<fn>_emit`/`<fn>_end`/`<fn>_fail` helpers.
> day-part-http's Android transport is its first user. Kotlin `suspend` arms remain in "After v1".

**The problem, measured.** Eleven parts (battery, clipboard, deviceinfo, haptics, http,
local-notify, location, network, permissions, prefs, sensors) each carry an Android shim, and every
one of them is Java-only — because Apple, Windows, Linux, and HarmonyOS have been reachable through
`objc2` and `#[link]`, while Android's platform APIs are not reachable at all. Their *web* halves
exist too, but not in the crates: `day_dom_sensor_*`, `day_dom_fs_start`, `day_http_start`, and
`day_location_fix` all live in the CLI's centralized `resources/web/shim.js`, because there is no
per-crate staging for JavaScript. And where a value has to cross, each crate invents its own wire
format — day-part-device packs a level and a state into one `i64` as `(state << 8) | levelByte`,
written twice, in two languages, agreed by comment.

**The design.** A bridge makes the **Rust signature the contract** and each foreign arm an
*implementation* of it, selected per target at build time. Calling code sees an ordinary function
with no platform conditionals. Arms are written inline in the crate's `.rs` (raw strings, because
foreign code must still lex as Rust tokens inside a macro body and idiomatic JavaScript and ArkTS
do not) or in their own files past about 25 lines, staged the way `[package.metadata.day.*]`
directories are staged today.

**Why this is not dayffi.** §15.3 designed a general C ABI — `DayValue` tagged trees, a
`DayPieceVTable`, generated registrants — and it was never needed, because "one string and one
number" covered every real case. daybridge starts from that evidence: it bridges *functions*, not
objects; its v1 type table is scalars, `&str`, owned `String`/`Vec<u8>`, and POD structs of those;
`Option` does not cross; calls are synchronous, so an `Ok` means the platform accepted the request
rather than finished it; and there is no cross-language value tree and no out-of-process host. What
it inherits from dayffi is the rule that survived: **every foreign→Rust re-entry goes through the
main-loop post** (`day_reactive::on_main`), because Day's UI is single-threaded and signals are not
`Send` — a rule v1 needs only for the callback tier that follows it, and states now so that tier
cannot be built without it.

**Lowering, and why [§5.1](#51-authoring-surface-functions-and-builders-no-macros) still holds.** A crate's bridge sections sit inside one
`day_bridge::bridge!` block — a `macro_rules!` that **discards its body** and expands to the
generated code in `OUT_DIR`. The real parser is day-build reading the crate's own source text,
exactly as `day-build/src/swiftui.rs` already parses `.swift` to generate `crate::swiftui::*`. So
the framework still requires no macro anywhere, and a crate that uses no bridge sees nothing.

> [!NOTE]
> **Revised 2026-10-20.** The generated file was `include!`d. It is now read by a small
> procedural macro, `day_macros::bridge_generated`, that emits it as the `bridge!` call's
> expansion, because an `include!`d file's panic locations record its absolute `OUT_DIR` path: once
> the JVM arms generated `java_class!` bindings (§15.7), whose expansion unwraps, a bridged part's
> library depended on where the project was built, and `day rebuild` failed. Attributed to the
> `bridge!` call, the locations name the crate's own source file.

**Two generators, no new host machinery.** day-build (in `build.rs`, on any host, with no foreign
toolchain) emits the Rust externs, wrappers, and the C/C++ translation units cargo compiles, so
plain `cargo check` and day-mock keep working. `day build` emits each arm's adapter into the
project that target already builds from — parsing the crate's own sources with the same parser, not
reading build output, since a prepass has to finish before cargo runs: the generated `DayPieces` SwiftPM module, a Gradle `srcDirs` entry, an
hvigor ArkTS module with its `Index.ets`, a per-crate ES module the day-toolkit-dom shim imports, or a `cc`
translation unit. Contributions ride the existing `day-pieces.json` aggregation rather than a
second manifest. Build-graph facts — Gradle coordinates, permissions, frameworks, `pkg-config`
names, deployment floors — stay in `[package.metadata.day.*]`, where the CLI already reads them.

**Android takes Java or Kotlin.** Both generate the same `Day<CrateCamel>Bridge` class and the
same JNI binding; the difference is that AGP compiles `.java` from any source directory, while a
`.kt` needs the project to have a Kotlin plugin. A `.kt` arm in a project without one is skipped
silently and dies at the first call with `ClassNotFoundException`, so `day build` and `day lint`
refuse that combination and name the fix. The shipped parts use Java, which cannot make an
assumption about someone else's Gradle build.

**Reporting.** Each bridged function answers a `Support` per target, and `docs/bridge-matrix.md` is
generated from the declarations and CI-gated for drift alongside the duty, coverage, and recorder
matrices ([§8.1](#81-the-toolkit-trait), [§8.2](#82-the-open-renderer-registry)). A crate with no `other` arm fails `day lint`, because it could not
compile under the mock toolkit.

[day-part-speech](https://github.com/daybrite/day-part-speech) is the reference crate: one file,
six arms (Swift, Java, ArkTS, JavaScript, C++, C) over each platform's text-to-speech API, plus
the Rust fallback. It lives in its own repository, the first part to do so (§15.2).

### §15.7 Typed JNI bindings

> [!NOTE]
> **Shipped 2026-10.** [docs/android-jni.md](docs/android-jni.md) is the normative reference.

Every Rust-to-Java call on Android goes through a **binding**: `day_toolkit_material::java_class!`
(day-macros) declares one Java class's methods, fields and natives, and expands to jni's
`bind_java_type!` with Day's policies applied. It replaced the hand-typed `DayEnv` helpers
(`dcall_static` with a signature string per call), which parsed the signature and looked the class
and method up on every call, found a mismatch only when that call ran, and gave R8 nothing to go on.

- **Names are Java's.** `makeCombo` binds `makeCombo`; the macro passes every name explicitly and
  allows `non_snake_case` on its generated items, so one search finds both sides.
- **Calls are typed and cached.** Method IDs resolve once; a call costs about 20 ns in release
  against 1 to 7 µs for the string-signature path it replaced. Calls run inside `java(|env| …)`,
  which clears a thrown Java exception and returns `None`.
- **The startup check.** Every binding joins `day_toolkit_material::JAVA_CLASSES`, which `init` resolves:
  a missing class or a renamed member is named at launch. In a debug build or a scripted run the
  process stops there, because a piece rendering as its placeholder still passes a walkthrough.
- **Natives.** `native_methods` are registered at that check and exported, and jni's wrapper catches
  panics. day-toolkit-material binds `DayBridge`'s natives; only `nativeStart`/`nativeStartWindow` stay in the
  app's `day_start_android!`, because they name the app's root.
- **R8.** Each binding writes its keep rule into the `day_keep` section of the native library; `day
  build` reads it back into `day-jni-keep.pro`. The `dev.daybrite.day.**` namespace keep is gone, so
  R8 shrinks and renames all of Day's Java that Rust does not call. `[android] optimize` (§19) turns
  R8's optimizations on per app.

daybridge's JVM arms (§15.6) generate a binding for their adapter class, so bridged parts get the
same check and rules with no source change.

### §16.1 Design goals

For humans: colorful, animated, cancellable, self-explanatory. For machines (CI, IDEs, AI agents):
deterministic, non-interactive on demand, JSON-structured, stable exit codes, discoverable
(`day --help` is complete; every command supports `--help`, and `day help --json` dumps the whole
command tree with flags and descriptions for agent consumption).

### §16.2 Crate choices

> [!IMPORTANT]
> **Status: shipped leaner.** The CLI kept the small set — `clap` v4 (derive), `anstream` for
> terminal color, `inquire` for the interactive `day new`, `serde` + **`serde_norway`** for
> YAML (DP-14's resolution held) — and skipped the rest of the designed stack: no `indicatif`,
> `miette`, `tracing`, or `tokio`; progress is status lines plus, in a terminal, a live
> progress panel drawn by `day-cli/src/progress.rs` (§16.3), errors are typed enums with
> exit codes (usage 2, build 4, script/assertion 5, signing 6), and processes are
> `std::process` with a signal module that tears down launched sessions and their log pipes
> (`day stop`; Ctrl-C kills the process group). The designed per-OS Job-Object/process-group
> cancellation spec and error-code/diagnostic framework are kept in this file's history as the
> shape to grow into if the CLI's surface demands it.

Help and argument diagnostics use clap's generated layout with Day's **Daybreak** `anstyle`
palette from `day-cli/src/term.rs`: bold sunshine-yellow headings, bold sky-blue command/option
names, italic sky-cyan value placeholders, and conventional red/yellow diagnostics and green
successes. Status headers share the sunshine accent. Colors use the terminal's ANSI palette,
with no fixed backgrounds or truecolor requirement; body text keeps the terminal's default
foreground. Root help adds a compact sunrise signature with “Rise and shine.” and styled
getting-started commands; nested help keeps its own description and inherits the palette (`-h`, `--help`, and
`day help …`). Clap's `wrap_help` feature wraps to the terminal
width, capped at 100 columns (also the fallback when no width is available). Color remains
automatic through `anstream`: redirected output and `NO_COLOR` stay plain; `CLICOLOR_FORCE=1`
can explicitly request ANSI output. Help remains generated from the argument definitions.
Command and option descriptions state the action, important defaults, and file-changing effects
briefly. Each command's help ends with a full `https://daybrite.dev/docs/` URL for its topic;
links and implementation details stay out of the root command list. Repository-relative document
paths are not shown in CLI help.

### §16.3 Global contract (every subcommand)

> [!IMPORTANT]
> **Status: shipped smaller.** The global flags are `--project <dir>` (nearest-ancestor
> `Day.toml` default), `--format {plain,json}` (NDJSON result events), and `--verbose` (forward
> every sub-command's raw stdout/stderr to the terminal instead of capturing it — cargo/gradle/
> xcodebuild/hvigor/adb/codesign/…, so a build/launch/pack shows the full underlying log;
> `DAY_VERBOSE=1` in the environment is the same switch, which is how CI turns a whole job
> verbose — [docs/environment.md](docs/environment.md));
> `--flavor <name>` (build the app described by `Day-<name>.toml`, [§16.6](#166-build-flavors);
> `DAY_FLAVOR` is the same switch); and
> `--no-input` exists where prompting exists (`day new`). Before any subcommand runs, `day`
> removes a snap-packaged editor's `/snap/` loader and module paths from its own environment, so
> builds and launches see the system's libraries
> ([docs/environment.md](docs/environment.md#variables-day-removes)). `--yes`/`--color`/`-v`
> (the short alias)/`--log-file` and the full event vocabulary below were not built — the `result`
> event and stable exit codes were, and `day metadata --json` / `day help` cover machine
> discovery. The design below remains the target shape for a future `day daemon`.
>
> When stderr is a terminal and `--verbose` is off, the slow steps of `day build`, `day launch`
> and `day pack` draw a live two-row progress panel under the status lines
> (`day-cli/src/progress.rs`). The first row holds the step, a bar and its elapsed time; the
> second, dimmed, says what the tool is doing (the crates in flight, the xcodebuild action,
> cargo's index fetches and download summary while it resolves a cold graph), and adds how long
> one detail has stood once it holds for ten seconds, so a long last crate or link is visibly
> alive. cargo's unit count and git's object count fill the bar in a sunrise gradient (24-bit
> color where the terminal has it, the 256-color cube otherwise) and add an estimate of the time
> left; uncounted steps sweep a beam instead. cargo's units are very unequal (on a cold
> Day-Showcase build 90% of them are done at roughly 40–65% of the time), so the estimate maps
> the unit share through a curve measured on cold builds, counts down while the count stands
> still, and the bar shows the share of time rather than of units. Each step that drew the panel
> leaves one summary line (`Compiled 513 build units in 2:39`). The steps covered are the clone
> under `launch --git`, dependency resolution (`cargo metadata`), cargo builds, xcodebuild, and
> gradle. cargo is told to write its progress frames into the pipe
> (`CARGO_TERM_PROGRESS_WHEN=always`); day reads them and keeps them out of the captured output.
> Anywhere else (a pipe, an editor's output pane, a dumb terminal) nothing is drawn and the
> output is unchanged, and the same holds in a CI job even where the runner gives it a terminal:
> `ops::ci()` reads the common `CI` variable (`false`, `0`, `no` or `off`, in any case, says
> "not CI") and the services' own names for those that don't set it (`GITHUB_ACTIONS`,
> `TF_BUILD`, `JENKINS_URL`, `TEAMCITY_VERSION`, …, but not generic names like `BUILD_NUMBER`
> that developers export at home), because a CI log keeps every redraw as a line.
> `--progress` and `--no-progress` (global; the later one wins; `DAY_PROGRESS=1`/`0` when neither
> is given) override that choice either way, except that `--verbose` always replaces the panel
> with the tools' own output. The choice changes only the screen: a watched command keeps the
> deadline it has unwatched (none for cargo, xcodebuild and `cargo metadata`, the build ceiling
> for gradle and the Apple cargo builds). Anything printed while the panel is up goes through
> `progress::above`, which lifts the panel, prints, and draws it again.

```
--project <dir>          # default: nearest ancestor with Day.toml
--format {plain,json}    # json = NDJSON result events on stdout
--verbose                # forward every sub-command's raw output to the terminal (unfiltered);
                         # DAY_VERBOSE=1 in the environment is the same switch
--progress               # draw the live progress panel (§16.3) even in a pipe or in CI
--no-progress            # never draw it; DAY_PROGRESS=1/0 in the environment is the same switch
--no-input               # never prompt (new/app); missing required input = error
--flavor <name>          # build the Day-<name>.toml flavor of this app (§16.6);
                         # DAY_FLAVOR=<name> in the environment is the same switch
```

JSON event stream (machine mode). The protocol is versioned and hardened: the first event is
always `hello` (flutter daemon's `daemon.connected` precedent), `proto` bumps only on breaking
changes; raw subprocess output is **wrapped** as bounded `log` events (raw xcodebuild/gradle bytes
on stdout would corrupt the stream; full raw output goes to `--log-file`); a terminal `result`
event is **guaranteed on every exit path**, including cancellation; multi-target commands carry
per-target entries and the process exit code is the highest-severity per-target code:

```json
{"event":"hello","proto":1,"day":"0.1.0","pid":48231}
{"event":"task.start","id":"t3","target":"android-material","label":"gradle :app:assembleDebug","parent":"t1"}
{"event":"log","task":"t3","stream":"stdout","line":"> Task :app:compileDebugKotlin"}
{"event":"task.progress","id":"t3","detail":"compileDebugKotlin","fraction":0.61}
{"event":"task.done","id":"t3","ok":true,"seconds":24.1}
{"event":"diagnostic","severity":"warning","code":"day::lint::missing_translation","message":"…","path":"locales/fr/app.ftl"}
{"event":"result","command":"build","ok":true,"targets":[{"target":"ios-uikit","ok":true,"code":0,"artifacts":[{"path":"build/day/ios-uikit/Showcase.app"}]}]}
```

A `build` result entry for a **desktop** target also carries a `launch` object — `program`, `args`,
`cwd`, `env`, and a `wrapper` argv when the host needs one (`xvfb-run`) — describing exactly how
`day launch` would start that binary:

```json
{"target":"linux-gtk","ok":true,"code":0,"artifacts":[{"path":"build/day/cargo/linux-gtk/debug/debug/showcase"}],
 "launch":{"program":"build/day/cargo/linux-gtk/debug/debug/showcase","args":[],"cwd":".",
           "env":{"DAY_IMAGE_ROOT":"resource/images","GSK_RENDERER":"cairo"},"wrapper":null}}
```

This is what lets a caller that starts the binary **itself** get the app Day would have started —
the VS Code extension hands it to lldb for a real debug session ([day-vscode](https://github.com/daybrite/day-vscode)).
`ops::desktop_launch_plan` is the single producer: `day launch` spawns the plan and this event
reports it, so the two cannot drift. A `.app` bundle reports the binary **inside** it (a debugger
needs a Mach-O), and device or browser runtimes carry no `launch` at all.

Exit codes: `0` ok · `1` failure · `2` usage · `3` environment/toolchain (doctor-able) · `4` build
failure · `5` script/assertion failure · `6` signing failure · `10` lint findings (with
`--strict`) · `130` cancelled.

### §16.4 Architecture (from flutter_tools, translated to Rust)

> [!IMPORTANT]
> **Status: the ideas shipped; the framework didn't.** The CLI is a plain clap command tree
> with per-target modules — no `CliContext` DI, no `DayCommand` envelope, no daemon. What
> survived from flutter_tools is what mattered: the **doctor workflows**, the **plumbing
> tier** (`xcode-backend`/`gradle-backend` callbacks, [§17.4](#174-the-build-callback-flutters-pattern-exactly--including-the-details-flutter-learned-the-slow-way)), and failure translation where it
> counts (gradle/xcodebuild error surfacing). The designed structure below is kept as the shape
> to grow into if the CLI's complexity ever demands it.

- **Service context, not globals:** a `CliContext` bundling `FileSystem`, `ProcessRunner`, `Env`,
  `Clock`, `Terminal`, `Console` traits — injected into commands, faked in tests
  (flutter's Zone-DI, done Rust-idiomatically as a struct of `Arc<dyn Trait>`).
- **Command envelope:** each subcommand is a struct implementing
  `DayCommand { fn validate(&self, cx) -> Result<()>; async fn run(&self, cx) -> Result<Outcome> }`
  with shared pre-flight (project discovery, Day.toml parse, doctor-lite checks relevant to the
  command).
- **Workflows/doctor:** per-target `Workflow` objects (`applicable? functional? missing?`) power
  both `day doctor` and actionable failures ("`android-material` needs: ANDROID_HOME, JDK 17+ —
  none found; see day doctor"). This bakes in the toolchain knowledge
  this workspace accumulated (JDK-26/Robolectric-class problems, rustup-vs-homebrew Rust for cross-std,
  cargo-ndk and cargo-ohos, `aarch64-apple-ios-sim` on Apple Silicon).
- **Plumbing tier:** stable, documented, hidden-from-default-help subcommands invoked by build
  systems: the arg-less `day xcode-backend build` / `day gradle-backend build` entrypoints
  (called by the Xcode Run-Script phase and the Gradle task, reading their parameters from the
  build system's environment — [§17.4](#174-the-build-callback-flutters-pattern-exactly--including-the-details-flutter-learned-the-slow-way)). Porcelain may change UX; plumbing changes are
  semver-relevant.
- **`day daemon --machine`** (roadmap, post-MVP): long-lived JSON-RPC for IDEs, mirroring
  flutter's daemon; the NDJSON event schema of [§16.3](#163-global-contract-every-subcommand) is designed to be reused by it.

### §16.5 Subcommands

Root help groups commands by task: Develop, Project, Check, Resources, Distribute, Devices,
Automate, and Reference. The compact list is rendered from clap's command tree; the group map
only defines membership and order. Tests require every visible command exactly once and at most
40 lines at 100 columns. Nested help and argument parsing use the same clap definitions.
`-t`/`--target` names a target wherever a command takes one. The value is a target string or a
toolkit alone, which `targets::expand` resolves to that toolkit's target on the host (`gtk` is
`macos-gtk` on a Mac and `linux-gtk` on Linux; `dom` is `web-dom` everywhere; a toolkit with
several platforms and none on this host is an error naming them). The former `-p`/`--platform`
spellings are rejected as unknown arguments on every target-taking command. The separate
`day new part --platforms` option still selects operating systems for a part scaffold.

Command changes update this section, the public CLI reference, scaffold templates, reusable
workflows, daysite, and day-vscode together. Removed command forms have no aliases or adapters.
Consumers probe the required command's help and report an actionable update error when the
installed CLI lacks it; support is determined by capability, not a release number. MCP tool names
and response schemas remain stable; their CLI calls are covered by executable stdio tests.

`day devices boot -t harmony-arkui [--headless]` starts the configured Oniro image and always
waits for readiness (`--wait` is accepted). It rejects `ID`, `--device`, `--os`, and `--orientation`
with usage errors because this image has no corresponding device-selection controls. The
headless runtime path is exercised in HarmonyOS CI, never by a local emulator test.

> [!IMPORTANT]
> **Status: shipped, with a different final roster.** Of the designed set, `new`, `build`,
> `sign`, `launch`, `pack`, `lint`, and `doctor` shipped; `day script` became `--script` on
> launch plus **`day drive`**; `day clean` removes project build artifacts; `day config` was not built (machine-local
> settings ride `day doctor`'s guidance + environment variables, [docs/environment.md](docs/environment.md)). The
> shipped roster (`day --help` is the authority):

| command | what it does |
|---|---|
| `day version` | version, build profile, git ref — the tag or branch when there is one, and **always the commit** (`0.3.0 (release, branch main, bd026ff7)`), so a build can be told from another build of the same branch. Omitted entirely off a git checkout, which is what a crates.io build looks like |
| `day upgrade [--check]` | replace this CLI with the newest version from the place it was installed from, read from the record `cargo install` keeps in its install root (`.crates2.json`): a crates.io install takes the newest release, a git branch install its newest commit. A tag, a commit, a checkout build or a binary Cargo did not install is left alone and explained (exit 3). `--check` only reports. On Windows the running `day.exe` is renamed first, because Windows cannot overwrite a running executable. Each further distribution channel adds one more recognized source (`crates/day-cli/src/update.rs`). The migration of an app's scaffold is a separate, unbuilt command, `day project migrate` ([§17.3](#173-daytoml)) |
| `day new` | scaffold an app, a **piece**, or a **part** (interactive when bare; `--no-input` for CI; `--describe` prints the question set as JSON for a GUI to render). An app scaffold includes `website/` (site.toml + theme.css — the daysite/GitHub Pages config); `--no-website` omits it; it also initializes a git repository and ships `.gitignore`, `.github/dependabot.yml` (weekly Cargo.lock updates grouped into `day-crates` and `dependencies`), and `.github/workflows/ci.yml` (the shared dayapp.yml workflow on `targets: all`, §20); the interactive run asks, and `--github`/`--no-github` answer for it (`--no-github` omits the Git repository and GitHub files); a scaffold created inside an existing repository (a Day project added to another project's tree) keeps `.gitignore`, initializes nothing and writes no workflow, since GitHub reads `.github/` at the repository root only, and says so; a piece scaffold includes `demo/`, the app template rendered by the same code as `day new app` and cut to one page that shows the piece, on the targets its toolkits draw on (every target for a composite piece); `--no-demo` omits it; a piece's or part's Android Java goes to `src/Day<Name>.java`, declared as a single-file `java` entry (`--java-in-src=false` keeps a `platform/android/java/` tree); `--locales "en fr …"` scaffolds the app pre-localized, applying each tag beyond `en` through the same code path as `day localize add`; `--day-version <main\|x.y.z\|latest\|branch\|commit>` pins the scaffold's `day` dependencies to that version (a git tag/branch/rev, or the crates.io version with `--registry`) instead of the remote's default branch |
| `day build -t <target>… [--day-src <path\|url[@ref]>] [--flavor <name>]` | build for one or more targets, in parallel; a cross-compiled target's Rust std is added through `rustup target add` when the toolchain lacks it (2026-09; a rustup-less toolchain is left to its own error); `--day-src` builds against a different `day` — a checkout, or a branch of the framework — for that build only ([`day launch`](#day-launch)); `--flavor` builds the app described by `Day-<name>.toml` ([§16.6](#166-build-flavors)) |
| `day launch -t <target>… [--git <url>[@<ref>]] [--dir <d>] [--day-src <path\|url[@ref]>] [--locale …] [--env K=V]… [--script <file>]… [--grant <permission>]… [--fast \| --pace <ms>] [--video <path>] [--variant name] [--themes t,…] [--locales l,…] [--capture-size WxH[@S]\|window] [--keep-alive] [--detach] [--skip-build] [--ios-device <name\|udid>] [--ios-simulator <name\|udid>] [--android-device <serial>] [--ohos-device <key>]` | build + install + run + stream logs; `--git <url>[@<ref>]` runs a REPOSITORY instead of a project on this machine — clone (or fetch and fast-forward), find the Day project inside it, launch that, so trying an app is one command and needs no checkout of one's own; `--day-src` swaps the FRAMEWORK for that one run — a checkout or a branch of `day`, patched in without writing anything to the project ([`day launch`](#day-launch)); scripts imply detach and exit 5 on assertion failure; `--skip-build` reuses the previous build's artifact (recorded per target×profile) — CI's capture loops build once and launch per variant; device selection is one flag per runtime, so a single launch can name a different one for each `-t`: `--ios-device` a physical iPhone/iPad, `--ios-simulator` (alias `--device`) one booted simulator instead of every booted one; `--detach` (alias `--detached`) exits after launch and leaves the apps running, so nothing of `day`'s is left to Ctrl-C and `day stop` is what ends them, `--android-device` an adb serial, `--ohos-device` an hdc connect key. A named device is also what the run's dayscript port forward and screenshots address, rather than whichever device enumerated first. `--ios-device` also changes the BUILD — the `iphoneos` SDK, and signing against the provisioning profile installed for that app id, with the identity and entitlements taken from the profile itself; installer chatter from adb/devicectl is captured rather than streamed so every target narrates through the same `Installing`/`Launching` lines and the app's own output carries the same `[target]` prefix; `-t` resolves builtin targets first, then pairs declared by dependency crates' `[package.metadata.day.toolkit]` ([§15.5](#155-external-toolkits-stage-0--experimental)); `--themes`/`--locales` expand a scripted launch into the capture matrix (build once, one run per theme×locale, the gallery/app variant-naming conventions, the iOS app-death retry, and linux headless plumbing all internal) — the loops both CI workflows used to carry; `--capture-size` states the pixel size of a scripted run's desktop-class captures for that run, over the `DAY_CAPTURE_SIZE` variable and Day.toml `[screenshots]` (default 2560×1600 at 2×; `window` = the app's own `[window]` size at the display's scale); `--grant <permission>` marks a portable permission ([docs/permissions.md](docs/permissions.md)) granted on the device between the install and the start — `pm grant` on Android, `simctl privacy grant` on the iOS Simulator — so a scripted run never meets the OS consent prompt, which a dayscript cannot dismiss ([§14.2](#142-the-embedded-engine)); refused before the build on a target with no tool for it (HarmonyOS, a physical iPhone, macOS TCC, the web, and the camera on the simulator, which has none); `--pace <ms>` holds that long after every script step that changes the screen (taps, input, navigation, scrolls — never asserts or waits), so a recording can be followed by eye, and excludes `--fast`; `--video <path>` records the screen for each scripted run (Android through `scrcpy`, which keeps the device's own frame times and has no length limit; the HarmonyOS emulator through QEMU's `screendump` on the QMP socket `day devices boot` opens beside its hdc forward, grabbed 30 times a second into ffmpeg so the video's clock is the host's; a Linux desktop target through ffmpeg's `x11grab` of the whole X screen in `DISPLAY` (a dedicated Xvfb, so the secondary windows and dialogs a script opens are in it, with the first frame's wall-clock stamp as time zero); the iOS Simulator through `simctl io recordVideo` (corners and cutout masked black, time zero at its "Recording started"); macos-appkit through a ScreenCaptureKit helper compiled like the capture-display one, which forces the virtual capture display, records that display (a capture filtered to the app would be window sharing, which badges the window's traffic lights) cropped to the main window in sRGB, and stamps time zero from the first frame's host time; a Windows desktop target through GDI copies of the primary screen encoded by Media Foundation's H.264 encoder in-process, each picture stamped with the 1/30 s slot it was grabbed in so a busy machine drops frames rather than drifting, which needs the signed-in desktop session; the ffmpeg-encoded recordings are converted and tagged BT.709; the web refuses it for now) and writes a sidecar of the same name with a `.json` extension beside it: the recording's start and stop on the host clock plus every step's `started_at_unix_ms`/`finished_at_unix_ms` from the run report, which is what lets takes of one script on different targets be cut onto a shared step timeline; a launch with several runs suffixes each file with its target and variant |
| `day pack -t <target> [--profile release] [--formats <list>] [--no-version-in-name] [--artifact-name <stem>]` | build → sign → installable artifact (formats and naming below); `--formats` may name a format the target packs only on request, the Mac App Store `.pkg` for `macos-appkit` |
| `day rebuild <artifact> [--strict] [--keep] [--force-tool <name>] [--from-dir <dir>]` | rebuild a shipped artifact from its own provenance (the SBOM + `.buildinfo` sidecars) and report the payload/container verdicts ([§20.3](#203-reproducible-build-verification)); `--from-dir <dir>` rebuilds from that project directory instead of cloning the recorded commit — for artifacts whose source is not in git, e.g. CI's freshly scaffolded project — with tool gating still applied from the sidecar |
| `day sign check` / `day sign status <id>` / `day sign apply <artifact>` | validate `Day.toml [signing]` without printing secrets, query a notarization submission, or sign a package that already exists (Android, iOS, HarmonyOS, and a macOS `.app` into a Mac App Store `.pkg`; §16.5 below; an iOS package's app extensions each take their own profile from `--extension-profile` or `[signing.ios.extensions.<Name>]`). A subcommand is required |
| `day doctor` | per-toolkit environment diagnosis with fixes |
| `day doctor verify [-t <target>…] [--day-version <spec>] [--profile …] [--no-pack] [--strict] [--dir <d>] [--keep]` | end-to-end check of THIS machine: `day doctor` (fail-fast), then per combo scaffold a throwaway app, build it, and pack it — reporting each combo's build time and packaged artifact size. No `-t` checks every combo this host can build with what is installed (a missing prerequisite is a reported SKIP); naming combos asserts they work here, so a missing prerequisite is an error. `--strict` fails on any combo this host could have checked but is not set up for. `--day-version <main\|x.y.z\|latest\|branch\|commit>` names the day under test: the command installs that day-cli and pins the app it scaffolds to the same one — what the scheduled `doctor-verify.yml` crosses with its combo matrix ([§20](#20-continuous-integration)) |
| `day project` | grow an existing app's platform support: `add-target <target>…` appends new targets to Day.toml and materializes their host sources (`--persist-native-project` opts into an app-owned Apple, Android or HarmonyOS project) (`platform/…`, plus the `store/` listing skeleton when the first store target arrives); on an already-declared target it materializes whatever scaffold files are missing, never overwriting — how an older app adopts a host project the template gained later (e.g. `platform/macos/`). `add-extension <kind>` declares an iOS/macOS app extension in Day.toml's `[[extensions]]` and writes its starter Swift under `platform/<os>/<Name>/` (`--list` prints the kinds; a checked-in Xcode project gains the target too) ([docs/app-extensions.md](docs/app-extensions.md)). |
| `day icon build [master]` / `day icon new` / `day icon check [master]` | render platform assets, create a seeded source icon, or check for drift (exit 5). A subcommand is required; `new --out preview.svg` writes a preview without changing a project |
| `day metadata [--json]` | machine-readable project metadata (versioned, grow-only envelope — IDE tooling consumes this, never Day.toml directly) |
| `day lint` | fluent coverage (missing/unused/unknown keys), duplicate element ids, unknown navigation routes (including `[[shortcuts]]` routes), shortcut-label coverage, permission declaration/manifest drift ([docs/permissions.md](docs/permissions.md)), store-listing rules ([docs/store.md](docs/store.md)), Day.toml schema, every `Day-<name>.toml` flavor ([docs/flavors.md](docs/flavors.md)), the default app Clippy lints in `Cargo.toml` and their `clippy.toml` settings (one list, `crates/day-cli/src/app-lints.toml`, which `day new` also scaffolds) — fast, source-level  Findings carry `file:line:column` and a severity; `--json` emits them as a versioned envelope with the fix a rule proposes, and `--fix` applies those fixes  Under GitHub Actions (`GITHUB_ACTIONS=true`) findings also emit `::warning::`/`::error::` annotations on stdout, anchored to their line, and a markdown table into `$GITHUB_STEP_SUMMARY` |
| `day patch [--local <checkout>]… [--git <url>[@<ref>]]… [--main] [--check]` | build a project against LOCAL checkouts, FORKS, or the `main` branches of the crates it takes from crates.io (or from git): `--local` (repeatable: the day checkout, an external piece or part repository — each identified by the `day-app` crate it carries or its manifest's `repository`) writes the machine-local `.cargo/config.toml` `[patch.crates-io]` table (plus a git-keyed table for crates still taken from git); `--git` (repeatable) takes a repository's crates from that URL and ref for the whole graph (external pieces follow, unchanged; `@<ref>` is a branch, a 40-hex commit, or `tag=`/`branch=`/`rev=`); `--main` follows every other `day-*` crate to the repository crates.io records for it, under `github.com/daybrite`, pinned to the head of its default branch, which is what CI runs on a push. The crates.io table starts with every crate a source carries and drops what a resolve under it leaves unused, since a graph that asks for an unreleased version cannot be resolved without it. `--check` fails when a patched repository's crate still resolves from crates.io or git — a missing entry, a checkout behind the newest release, or a version the requirement does not accept — the guard against a stale table silently mixing a local framework with a published one. The same question is asked by every command that compiles: when the graph takes a crate from crates.io whose repository a `--local` table already patches (a dependency added after the table was written), the build rewrites the table from the checkouts it names and says so (`Repatched`); a `--git`/`--main` table is only warned about, since it is committed or written by CI. If table construction fails, Day restores the previous configuration and the locks used for that resolution. Local checkouts use separate development locks as described below. The table governs every cargo project beneath it, so a piece's or part's `demo/` (a project of its own, with its own `[workspace]` and lock, beside the crate) is read, relocked, resolved and checked together with the root; a table computed from the crate alone would leave the demo's `day-app` on crates.io, half-patched. Works from an app (Day.toml) or from any cargo package root, so a piece crate patches its own day dependency the same way. Every command that compiles (`day build`, `launch`, `test`, `relaunch`, `pack`) separately refuses a graph carrying two copies of any day crate (§15.2) |
| `day store <init\|migrate\|stage\|screenshots\|export>` | the App Store / Google Play listing, one file (`store/storefront.toml` or `storefront.yaml`; the older `app.*` names still read): `init` writes `[storefront.metadata]` tables for every locale the app ships and the listing lacks, `migrate` folds the older `store/<locale>/*.txt` layout into them, `stage` generates the fastlane trees a release uploads ([docs/store.md](docs/store.md)), refusing a listing with any lint error (`--allow-placeholders` lets TODO text through), `export` writes the listing resolved per target, store and locale as one JSON document with the stores' rules in force (`--out FILE`; what the website is built from and a release carries as `storefront.json`); `stage --screenshots <gallery.json\|URL>` also places the listing's screenshots, the captures `store/storefront.toml` `[storefront…screenshots]` declares (§14.7), from a gallery index; `screenshots <gallery.json\|URL>` checks that set against each store's rules, the `store-rules.toml` the CLI embeds and `--rules` / `DAY_STORE_RULES` / `store/rules.toml` replace ([docs/store.md](docs/store.md)) |
| `day localize <list\|add\|remove>` | the project's locale surfaces — `resource/locales/`, the store listing's locale tables in `store/storefront.toml`, the iOS `project.xcproj` localizations, `website/site.toml`'s `locales` array — surveyed (`list`, with drift warnings; `day lint` reports the same findings) or edited together (`add`/`remove` a Day BCP-47 tag on every surface the project has; per-store and Xcode spellings remain a generation-time concern) |
| `day screenshot index` | merge capture trees (`--screenshot-paths`, default `build/day/screenshots`) into `gallery.json` — the published machine-readable screenshot index: URL, localized title/caption from the dayscript metadata (§14.7), theme, locale, platform, dimensions, byte size, sha-256, and `listings`, the store and website lists `store/storefront.toml` `[storefront]` declares, resolved per target and device kind. App sites serve it at `/gallery/gallery.json`; `--out` places it |
| `day screenshot pack --root <tree>… --out <file>` / `day screenshot unpack <file>` | the screenshot bundle ([docs/screenshot-archive.md](docs/screenshot-archive.md)): `pack` writes capture trees as one `screenshots.tar.xz` of uncompressed PNG files (`--index` carries a merged index inside with each capture's archived checksum, `--index-out` writes it with the bundle's facts, `--each <dir>` also writes one bundle per tree); `unpack` checks every file against the bundle's `SHA256SUMS` and writes the tree, each capture as a compact PNG, to `--out`, or with `--check` verifies and writes nothing. Both run outside a project |
| `day web driver` | print the path of the bundled `DAY_WEB_DRIVER` page-driver script (headless Playwright; materialized to a temp location) — `DAY_WEB_DRIVER="node $(day web driver)"` is how CI drives scripted web-dom runs with a driver that always matches the CLI's protocol ([docs/web.md](docs/web.md)) |
| `day stop` / `day relaunch` | stop running launches / stop-rebuild-relaunch ("apply my code changes") |
| `day drive` | execute dayscript steps against a RUNNING app, step-at-a-time ([docs/agent.md](docs/agent.md) — the agent inner loop) |
| `day test -t <target>… [FILTER…] [--list] [--shots never\|on-failure\|always] [--skip-build] [--case-timeout SECS] [--locale …] [--env K=V]… [device flags]` | run the app's `#[day::test]` cases inside the built app on each target ([docs/testing.md](docs/testing.md)): a launch with one generated script whose `run_tests` step runs the registered cases in process, one line per test, `conformance.json` and the captures beside the run's screenshots; `--list` names the registry without running; a failed test exits 5 like a failed step |
| `day mcp-server` | serve Day tools to coding agents over the Model Context Protocol (stdio) |
| `day devices list [-t <target>] [--format json]` | what each mobile target can be launched onto right now: booted simulators and attached iPhones, adb devices and emulators, reachable hdc targets — plus shut-down simulators and defined AVDs under `bootable`. Every device names the FLAG that selects it (`--ios-simulator` and `--ios-device` differ per device), so an editor fills a picker without hard-coding that mapping; a target whose toolchain is missing reports `available: false` with a `note` rather than an empty list, so one absent SDK never blanks out the other two. Needs no project; the JSON envelope is schema-versioned and grow-only like `day metadata`. `day devices boot -t <target> <id>` starts one of the `bootable` entries — `simctl boot` plus the simulator's UI app, which is `Simulator.app` up to Xcode 26 and **Device Hub** from Xcode 27, opened on the device through its URL scheme (`devices://manage/select?id=<udid>`) because it shows nothing without one and does not correct itself once the route is handled, which is why a boot that will open a window waits for the device first; Device Hub also cannot send input to a simulator on iOS 17 or older (that runtime lacks the HID service it drives, and it drops every click without a word on screen), so opening one prints a warning naming iOS 18 as the floor for interactive use; a detached `emulator -avd`, or the Oniro emulator — which is what makes a picker's "nothing running" one action from a device rather than a dead end (iOS cannot install onto a shut-down simulator). Booting an AVD also turns its hardware keyboard on (`hw.keyboard=yes`, announced when it changes anything): `avdmanager` creates AVDs with it off, the emulator has no flag that overrides it, and an emulator with it off silently ignores every key typed on the host — which reads as the app under development swallowing input. `boot` takes `--device`/`--os` (resolved the same way for a simulator: name PREFIX, OS major version; among matches the newest runtime wins, compared as a version so that a device's own build of a release, the iPhone Duo's "iOS 27.2.iPhone19.4", is not newer than the release and a plain `iPhone` stays off the Duo), `--wait` (blocks on `sys.boot_completed` for Android, `simctl bootstatus` for iOS — adbd answering is minutes too early; `simctl boot` is stopped after four minutes without an answer and `bootstatus` after ten, so a simulator that never comes up is an error with a reason instead of a job that sits until it is cancelled), `--headless` (no window: Android gets swiftshader, or the `-gpu` mode `DAY_EMULATOR_GPU` names, iOS leaves the simulator's UI app closed, which is what a CI runner with no display wants), and `--orientation portrait\|landscape\|auto` (`auto`, Android only, undoes a pin an earlier boot or capture run left in the AVD's data, so turning the emulator turns the app again). Booting is IDEMPOTENT for Android: an emulator already running that AVD is reused rather than a second one started beside it, and the serial is printed on stdout (status lines go to stderr) so a workflow can capture it. Each emulator is asked which AVD it runs over its console, every adb probe with a five-second deadline (the first `adb devices` of a run starts adb's server with thirty, which a fresh CI runner needs). A listing entry with nothing behind its console (the stale `offline` entry a crashed emulator leaves; adb refuses the connection at once) is skipped, but a console that does not answer in time could be the requested AVD frozen, so `boot` and `shutdown <avd>` then REFUSE, naming the emulator and how to stop it, rather than guess that the AVD is not running and start a second copy. Turning the display asks the WINDOW MANAGER (`cmd window fixed-to-user-rotation` + `user-rotation lock`), not `settings put system user_rotation`, which is only a request the foreground app may refuse — a portrait-locked launcher was measured reverting it while the write reported success; the target rotation is derived from the device's NATURAL orientation, which is landscape on a tablet and portrait on a phone, so the same request means different quarter-turns per device. `day devices shutdown -t <target> <id>` is the other direction, so an editor that can start a device can also give the machine back the gigabytes one holds. iOS hands the id to `simctl shutdown`, which resolves a name as readily as a UDID; Android accepts EITHER spelling of an emulator (the adb serial a listing reports, or the AVD name `boot` takes) because a serial is a console port rather than an identity — it slides when one is taken, and names nothing once the emulator stops — then `adb -s <serial> emu kill` and waits for it to leave `adb devices` (a listing that fails once is asked again rather than failing a stop that worked), so the next listing describes the machine rather than one on its way out. Stopping something already stopped succeeds, the way booting something already booted does. A physical phone is refused rather than acted on: `emu kill` reaches only an emulator console, and the plausible alternative for real hardware (`adb reboot -p`) powers off a device someone is holding. The OpenHarmony emulator has no stop — it is a detached `qemu-system-x86_64` this command line never recorded, and a by-name match could only kill every QEMU on the machine. A running emulator's listing entry also carries the `avd` it is running (from `adb emu avd name`) and drops out of `bootable`, which is what lets an editor tie a stopped row back to something startable |
| `day devices setup -t android-material --device <profile> --os <api> [--arch] [--tag] [--name] [--orientation] [--ram <MB>]` | create (or refresh) one AVD from a device profile, so CI and a developer stand a device up with the same command instead of the workflow carrying Android SDK trivia. Installs the system image when it is absent (`sdkmanager`), creates the AVD (`avdmanager create avd -d <profile>`), then writes the config that makes it usable — `hw.keyboard=yes`, and `hw.initialOrientation` when an orientation is named. Idempotent: an existing AVD of that name is left alone and only its config is brought up to date, which is what lets CI cache the system image (the slow part, hundreds of megabytes) and rebuild the AVD from it in about a second. `--os` accepts `36`, `API 36` or `android-36`; `--arch` defaults to the host's ABI, since an emulator only runs an image its CPU can execute. Prints the AVD name on stdout, and ONLY that: the SDK tools write progress to stdout, so their output is forwarded to stderr — a CI run captured three minutes of download bars along with the name and passed the whole blob to `--device`. The SDK root is pinned too (`sdkmanager --sdk_root`), and the SDK's own `cmdline-tools` are installed when absent: `avdmanager` takes its root from where the TOOL lives (`-Dcom.android.sdkmanager.toolsdir`) with no flag to override it, so a copy on PATH outside the SDK creates AVDs referencing images the emulator cannot resolve. `ANDROID_AVD_HOME` is pinned for every AVD tool for the same class of reason: `avdmanager` and the `emulator` resolve that directory INDEPENDENTLY from an overlapping set of variables (`ANDROID_USER_HOME`, the older `ANDROID_SDK_HOME`, `$HOME`) and need not agree — a CI runner created an AVD successfully and then reported having none. Listing AVDs unions `avdmanager list avd -c` (authoritative: the tool that created them), `emulator -list-avds` and a scan of every candidate directory, and an EMPTY union is read as "could not be asked" rather than "there are none", so a boot proceeds and lets the emulator give its own diagnosis. Android boot readiness requires `sys.boot_completed=1` and a successful `init.svc.bootanim` read. An empty value or a state other than `running` allows boot to finish. Each ADB probe gets up to five seconds within a shared ten-minute wait, including the final guest diagnostics. Failed reads appear as `unavailable`. The CLI reports changes as they occur and prints a heartbeat during polling. The `--verbose` flag prints each poll. On timeout it reports the last observation and reads the local emulator log. The emulator\'s own output goes to a log file rather than `/dev/null` (its path printed), the child handle is watched so an emulator that EXITS fails in seconds instead of sitting out the timeout, and both that failure and a timeout quote the log\'s tail — the silent version printed "Waiting …" and then nothing for ten minutes, which is what a hung CI boot looked like. `adb` itself is resolved from `$ANDROID_HOME/platform-tools` before PATH, and the wait refuses to start when it cannot be run at all: a GitHub Linux runner sets `ANDROID_HOME` but does NOT put platform-tools on PATH, so every `adb` call answered "not found" — indistinguishable, to code reading `adb devices`, from a device that has not booted, and a CI boot polled the full ten minutes reporting "adb sees it: no" against an emulator whose own log said `Boot completed in 51826 ms` |
| `day devices boot -t <target> [<id>] [--device <name>] [--os <version>] [--orientation <o>] [--wait] [--headless]` | start a simulator, AVD or the Oniro emulator so a launch has somewhere to go. iOS/Android resolve `--device` against the machine's catalog (a name pattern, newest match wins); harmony-arkui has one image whose screen is whatever QEMU is told, so there `--device` names a PANEL (`phone` 360×720, `tablet` 1280×800, or `WxH`) and `--orientation` turns it, which is what the shared workflow's `harmony-devices` rows pass ([docs/harmonyos.md](docs/harmonyos.md)) |
| `day xcode-backend build` / `day gradle-backend build` | hidden plumbing the scaffolds call back into ([§17.4](#174-the-build-callback-flutters-pattern-exactly--including-the-details-flutter-learned-the-slow-way)); the Xcode scaffolds also call `stage-resources` (macOS bundle resources) and `stage-strings` (iOS `[[shortcuts]]` label localizations) |

Navigation route linting recognizes string keys in `.item(..)`, `item(..)` and `nav_items(..)`,
including multiline rustfmt output. Typed route macros remain an independent source of declared keys.
Regression: `lint::tests::formatted_navigation_items_declare_routes`.


> [!NOTE]
> `day lite test` (§11 of day-lite's `docs/lite.md`) is **not** built into the published `day` CLI:
> day-cli must not depend on `day-lite`, which lives in its own repository since 2026-09
> ([daybrite/day-lite](https://github.com/daybrite/day-lite)) and is not on crates.io. The runner
> core is `day_lite::run_tests` there; re-add the `Lite` subcommand + the `day-lite` dependency to
> expose it once day-lite is publishable.

#### `day new`

Interactive when run bare (`inquire` prompts: name, id, targets, locales); non-interactive with
flags + `--no-input` for CI/agents. Templates are embedded in the CLI binary; `app`, `piece`,
and `part` scaffolds exist — the latter two produce the [§15](#15-extensibility-pieces-parts-and-tweaks) package shapes with per-toolkit
feature wiring. A piece scaffold also carries `demo/`: `write_app` in `new.rs`, the function behind
`day new app`, renders the app template for the targets the piece's toolkits draw on (all of them
for a composite piece) and cuts it to one page that shows the piece, with `dayscript/demo.yaml` as
the piece's on-device test; `--no-demo` omits it. An app scaffold gets a unique generated icon ([docs/icons.md#generate](docs/icons.md#generate)), seeded
by the app id so the same id always scaffolds the same icon; `--icon-seed` overrides.

Template context is shared by `day new app` and `day project add-target`.
`{{repo}}` preserves the typed repository name; `{{repo_no_hyphens}}` removes only ASCII
hyphens without changing case (`App-Name` → `AppName`). Templates can use it in paths
and contents, including a shared store ID such as `org.appfair.app.AppName`. This is
not a general identifier sanitizer: other characters remain unchanged, and platform ID
validation still applies. Existing `{{pascal}}`, `{{ident}}` and `{{id}}` semantics are unchanged.
See the [template placeholder reference](https://daybrite.dev/docs/reference/cli) and
`new::tests::template_repo_no_hyphens_preserves_case_for_shared_store_ids`.

The app template defines its initial version (`0.1.0`) once in `[workspace.package]` and
inherits it with `[package] version.workspace = true`. Additional workspace members can use
the same inheritance, so a release needs only one Cargo version edit. Piece demos use this
same app manifest format. Day's metadata loader resolves the inherited version for packaging.

Which `day` a scaffold depends on is `--day-version` (2026-08): a release pins the matching
`vX.Y.Z` git tag, `main` or any other branch name pins `branch`, a 7–40 character hex string pins
`rev`, and `latest` asks crates.io for the newest published day-cli first. With `--registry` a
release becomes the crates.io version instead; a branch has no version to ask for, so that pair is
refused rather than silently ignored, as is `--day-version` alongside `--local`. Without the flag
the scaffold takes the remote's default branch, exactly as before. This is what lets one CLI check
several days — `day doctor verify --day-version` drives both halves through it.

> [!NOTE]
> **`day new --describe` added 2026-08.** The prompts are a terminal conversation, and an editor
> cannot join one — so day-vscode hand-copied the question set and came to offer a
> `windows-winui` target before one existed. `--describe` prints that set instead: a
> versioned, grow-only JSON document of every kind's fields — id, label, help, type, options,
> default, validation pattern, and **the flag each one fills** — plus the host's own
> `default_target`. Output is JSON by definition, so it takes no `--format`, the same way
> `day metadata --schema` does.
>
> A caller renders it however it likes and then runs an ordinary
> `day new <kind> <name> --flag …`. A field left blank is omitted rather than passed empty, so
> the CLI applies the default it would have applied anyway — which is what keeps
> `dev.example.<name>` and the title-cased name from being recomputed by every GUI. Branching is
> declarative: the piece's toolkit field carries
> `"visible_when": {"field": "native", "equals": "native"}`.
>
> The fields are generated from the same constants the prompts read and the same target catalog
> `day metadata` publishes — which cannot serve here, since it needs a `Day.toml` and this is the
> one moment before there is one. A test checks every described flag against clap's own
> definition of that subcommand, so a typo fails the build rather than someone's editor.

#### `day build`

Per target: (1) preflight, (2) conveyance generation from `Day.toml` ([§17.5](#175-metadata-conveyance-daytoml--each-build-system)), (3) the target's
pipeline — `xcodebuild` for ios; `gradle` for android; hvigor for ohos; cargo + bundle
assembly for the cargo-driven desktop targets; MSBuild-free cargo + C++/WinRT shim for windows.
**`macos-appkit` builds through an Xcode host project, always** (dual-mode
2026-08, single-mode later that month — the bare cargo + bundle-assembly path and its
`DAY_MACOS_XCODE=0` escape hatch were retired, along with the `swift build` prepass that
statically linked macOS Swift contributions into the cargo binary; those now build inside the
same xcodebuild run via the generated DayPieces package,
[§15.2](#152-package-layout-and-aggregation), [docs/swiftui.md](docs/swiftui.md)). The scaffold
keeps its Swift sources and xcconfig under `platform/macos/`; the project itself is generated
under `build/day/xcode/macos/` unless a persistent override exists. An app missing the host
sources adopts them with `day project add-target macos-appkit`. The build is a real
`.app`: bundle identity, compiled appiconset, resources staged into `Contents/Resources` by the
`day xcode-backend stage-resources` script phase (host-arch by default; `DAY_MACOS_UNIVERSAL=1`
builds arm64 + x86_64, which needs both Rust stdlibs installed), and `day pack` takes that
bundle as-is — copy, codesign, dmg, notarize — assembling nothing. The
Xcode/Gradle projects **call back** into the arg-less plumbing entrypoints ([§17.4](#174-the-build-callback-flutters-pattern-exactly--including-the-details-flutter-learned-the-slow-way)) for the Rust
staticlib/dylib, so builds started from Xcode/Android Studio are first-class and never stale.
Derived Apple hosts link the staged Rust archive through `dayapp-link.rsp`, which preserves
`-force_load` by default without inspecting archive symbols. An active Apple contribution may
explicitly enable experimental `selective-archive-loading`, optionally gated on a feature of
its declaring package. Only that mode scans each architecture's Mach-O symbols for registration,
constructor, and Rust FFI roots and resolves other archive objects normally. This opt-in applies
to the complete app archive; it is not a general compatibility guarantee for bundled libraries
or LTO. Selective mode rejects multiple architecture inputs until per-architecture roots
are supported; default force-loading still accepts universal archives. `pieces::apple_library_tests` and `mobile::apple_link_root_tests` cover selection and the
default path. Persistent overrides need the response-file flag only to use the opt-in policy;
[docs/extending.md](docs/extending.md) documents the contract.
Apple Cargo builds sanitize Xcode's compiler environment. `DAY_BUILD_TOOL_PATH` adds explicit
build-dependency tool directories ahead of system tools, after the Rust toolchain. The macOS
CLI forwards it into Xcode's build callback, so code generators can use a current Python.
See [docs/extending.md](docs/extending.md#apple-build-dependency-tools).
On Linux, `ios-uikit` builds and runs through x86Sim instead of Xcode, as an experiment that covers
simulators and unsigned packages ([§17.4](#174-the-build-callback-flutters-pattern-exactly--including-the-details-flutter-learned-the-slow-way)).
On a Mac, both Apple hosts require **Xcode 27 or newer**, checked by `day doctor` for AppKit and
UIKit against the selected `xcodebuild` (including `DEVELOPER_DIR`). Built-in scaffolds
and `add-target` omit `.xcodeproj` folders by default. `xcode::ensure` derives JSON5
`build/day/xcode/<platform>/DayApp.xcodeproj/project.xcproj` from the built-in template,
rebasing references to app-owned `platform/<platform>/` sources/configuration and generated
DayPieces/assets. Locales come from `resource/locales/`; `DAY_PROJECT_ROOT` lets script callbacks
find the app from the generated location, and canonicalized `DAY_BIN` keeps GUI builds on the
preparing CLI without making equivalent paths look stale to `prepare --check`.
Build, launch, archive/unsigned packaging, prepare, and open use the same project selection.
Generation updates the document and default CLI helper when changed, preserving IDE user state; `prepare --check`
compares without writing. `day open --print-path` prepares prerequisites and returns the actual
project location (also as a JSON result); day-vscode uses it rather than assuming a source path.
`day project add-target --persist-xcode-project` explicitly materializes an app-owned project
under `platform/`, even for an already-declared target. Existing project folders
always win and are never overwritten by materialization; an override without a valid JSON5
project fails clearly.
Removing that folder opts back into generation. `day lint` validates an absent project using an
in-memory derived document, so a fresh checkout needs neither generated output nor Xcode.
Targets still require stable IDs, but the single app target uses
the readable ID `Runner`; product references use paths and omit optional IDs. Archive
schemes preserve whichever ID the host declares, including hexadecimal IDs.
The templates omit upgrade history, unused Base localization, repeated target xcconfigs,
script environment logging, inferred product file metadata, and default plist-generation
settings. The Rust archive is force-loaded by full path, so it needs no library search path.
Explicit compiler, optimization, and sandbox settings remain where defaults change behavior.
Both generated Runner hosts select `SWIFT_VERSION = 6.0`. This is the Swift language
mode, not the compiler version: newer Xcode toolchains still supply their current compiler.
Omitting the setting fails in Xcode 27.2 with an unsupported empty language version; there
is no automatic latest-language-mode default. SwiftPM dependencies retain the language
modes selected by their own manifests.
`ycode-project` from marcprux/ycode parses and validates these documents; `day lint`
checks Runner, Debug/Release configurations, Rust-before-Swift phase ordering, resource
callbacks, script sandboxing, and generated DayPieces linkage without requiring generated
files on disk. Invalid JSON5 or broken host contracts are errors. A persistent project must
contain a valid `project.xcproj`; PBX-only and incomplete overrides fail lint, preparation,
builds, and packaging. Day neither reads nor rewrites `project.pbxproj`.
Locale edits preserve comments and include the development language in the survey;
deployment-floor discovery, shortcut staging, and archive scheme identity
also understand JSON5. The navigator uses an explicit App group containing source/configuration
files, excluding generated build folders: a recursive `../..` file reference from Xcode's
converter opens DayPieces as a Folder and prevents SwiftPM loading it as a dependency;
lint detects that conversion hazard. Legacy xcconfig migration, PBX localization/resource/phase
injection, and icon-lock migration are removed, along with `day project migrate-xcode` and
`day prepare --migrate`. The Xcode backend stages only `libdayapp.a` and its linker response
file; it no longer creates a crate-named archive alias. Current-format persistent projects
remain supported; any retained project must use the current generated-resource paths and
callbacks. iOS plist consumers share `mobile::ios_info_plist`, which recognizes only
`platform/ios/Runner/Info.plist`; the old `DayApp/` lookup is removed. Permission staging is
explicitly iOS-only rather than carrying an unused macOS branch.
See [native-project migration](docs/native-project-migration.md).
See [environment requirements](docs/environment.md) and regression tests in
[`xcode.rs`](crates/day-cli/src/xcode.rs).

> [!NOTE]
> **App extensions (2026-11).** `[[extensions]]` in Day.toml declares iOS and macOS app
> extensions ([docs/app-extensions.md](docs/app-extensions.md)): widgets, share, action and
> notification extensions, Safari web extensions and content blockers, keyboards, SiriKit and
> App Intents, File Provider, Network Extension providers, Quick Look, Spotlight, Messages,
> Finder Sync, MarketplaceKit, and any other point through `kind = "custom"`. The kind presets
> (`extensions::KINDS`) follow Xcode 27.2's own target templates for extension points,
> principal classes and attributes. `xcode::ensure` stages each extension's `Info.plist` and
> entitlements under `build/day/extensions/<os>/<Name>/` (preset, then the source folder's own
> `Info.plist` and `<Name>.entitlements`, then Day.toml's `info`/`attributes`; touch-only-when-
> changed), and the derived JSON5 project gains one native target per extension: its sources a
> synchronized folder at `platform/<os>/<Name>/` (a `Resources/` subfolder is copied with its
> layout by a script phase), the product type `app-extension`, `extensionkit-extension` or a
> Messages type, and a Runner dependency plus a code-sign-on-copy embed phase into `PlugIns/` or
> `Extensions/` (`extensions::project::apply`). Generation stays metadata-free: only the app's
> Day.toml declares extensions, never a piece, so `day lint` and `prepare --check` run without
> resolving the dependency graph. Because command-line build settings reach every target, the
> app's deployment floor and macOS entitlements/sandbox are passed as
> `SETTING=$(DAY_TARGET_SETTING:default=<app value>)` when extensions exist, and extension
> targets define the `DAY_TARGET_*` settings (`extensions::cli_setting`). Every extension names an
> entitlements file, empty when it claims nothing, so the app's never reaches it. Device builds,
> `day sign apply` and `day pack` over an installed App Store profile sign each embedded
> extension before the app with its own profile and its staged entitlements intersected with
> that profile (`[signing.ios.extensions.<Name>]`, `--extension-profile`); the macOS `.dmg` lane
> signs each with its staged sandbox entitlements; a Mac App Store `.pkg` with extensions is
> refused, pending per-extension store provisioning. Extensions never link the app's Rust code
> (the static library carries the toolkit and `day_main`; extension memory ceilings are tens of
> MB); they share data through App Groups. Installing on the iOS 27 Simulator surfaced two rules
> the build now enforces before producing an uninstallable app: one Messages extension per app,
> and a non-empty `IntentsSupported`. Regression tests: `extensions::tests`.

Both Xcode scaffolds keep their user-adjustable build settings (signing, deployment target,
device family) in a committed `DayApp.xcconfig`: each JSON5 configuration's `file`
reference points at it, inherited by Runner without duplicate target specializations,
and it `#include?`s two files after
its own settings. First a generated `build/day/xcconfig/<platform>.xcconfig` carrying the
Day.toml-derived bundle id, version, and build number, so Day.toml stays authoritative. Then a
gitignored `DayApp.local.xcconfig` beside it (2026-09), the per-checkout layer: a developer's
`DEVELOPMENT_TEAM`, or a bundle id their provisioning profile covers, without editing a tracked
file. Being last, it overrides the generated identity too. The scaffold sets no signing keys of
its own, so a simulator or local desktop build signs ad-hoc and a device build takes the team
from the local file ([docs/project-structure](website/src/content/docs/project-structure.md)).
Command-line settings still win. A fresh checkout builds in the IDE from the committed
fallback lines; `day build` refreshes the generated include without migrating app-owned files.
Multiple `-t` build in parallel. Results land in `build/day/<target>/…`.

#### `day prepare`, `day open`, and `day icon build`

> [!NOTE]
> **Derived host files left git (2026-09).** Until then every app committed the icon
> renditions the host projects consume (36 binaries in the scaffold: catalogs, mipmaps,
> `.icns`, `.ico`, HarmonyOS media), all derived from one `resource/icons/icon.svg`. They now
> live under `build/day/host/<family>/`, written by `day prepare` and never checked in; the
> Xcode projects reference `../../build/day/host/{ios,macos}/Assets.xcassets` by relative
> path, the Gradle module adds `build/day/host/android/res` to its `res` source set, `day pack`
> reads the Linux and Windows icons there. HarmonyOS keeps gitignored symlinks from both
> source `resources/base/media` directories to `build/day/host/harmony/media`; preparing the
> hvigor project copies their contents into its staged resource directories. A file in git is a source; a
> derived file is under `build/`.

`day prepare [-t <target>]… [--check] [--migrate]` renders every derived host file from the
master (`resource/icons/icon.svg` layered via `day:` group ids, or a plain svg/png) into
`build/day/host/` and writes `host.lock.json` there (generator, source digests, output
digests). A per-family override beside the master (`resource/icons/ios.svg`, `macos.svg`,
`android.svg`, …) replaces it for that family, and a checked-in
`resource/icons/ios/AppIcon.icon/` bundle is copied through instead of generated. `--check`
re-renders in memory and exits 5 when anything under `build/day/host` is missing or stale — the
CI gate, and what the VS Code extension asks before "Open in Xcode". `--migrate` moves an
existing app to the layout: deletes the committed derived files the legacy lock proves were
generated (hand-edited ones stay, and are named), repoints the Xcode and Gradle projects, and
gitignores the HarmonyOS links. Every `day build`/`launch`/`pack` calls `crate::icon::ensure`
first (a no-op while the lock vouches for the master and the generator), and so does the Xcode
target's "Build Rust (day)" phase, so a GUI build never compiles a stale catalog.

Android and HarmonyOS build scaffolds are derived by default: `day new` and ordinary
`day project add-target` omit the built-in Gradle/hvigor files. The CLI embeds those templates
and regenerates them when preparing, building, launching or opening an IDE. App-owned source
files beyond the built-in scaffold are retained by custom templates; use
`day project add-target <target> --persist-native-project` to materialize editable native
configuration beside them. This flag also covers Apple projects; `--persist-xcode-project`
remains a compatible alias. Existing native projects always take precedence. Generated
projects are disposable, and `day clean` removes them along with other build output.

For `harmony-arkui`, the built-in scaffold is rendered into `build/day/harmony/template/`
then staged into `build/day/harmony/project/`. A checked-in `platform/harmony/` replaces
the built-in input. An incomplete override is reported, not replaced. The obsolete
`platform/ohos/` path and `[app.ohos]` identity override are rejected; use `platform/harmony/`
and `[app.harmony]`. OHOS SDK, permission and signing names are unchanged.
The framework's ArkTS host, pieces and bridges, raw assets, fonts, localized permission
strings and shortcut resources are generated there. Identity, permission and shortcut
manifest changes apply only to the copy. hvigor, dev signing, release signing, and
`day open` all use this staged project. The source host stays unchanged when a locale or
permission is added. Flavor projects live under `build/day/flavors/<name>/harmony/project/`.

Preparation removes obsolete staged inputs and generated files, preserves hand-written
resources from the source host, and retains hvigor build/dependency caches. Symlinked inputs
are copied by value, never written through; cycles fail with a source path. Edit native
files in the source host and prepare again: edits in the staged project are disposable.
Custom native scripts and dependency paths must resolve within the host or use absolute
external paths. `ohos::staging::tests` covers Git cleanliness, localized permissions and
shortcuts, resource removal, cache retention, symlink isolation, and the
release-signing input path. See [docs/harmonyos.md](docs/harmonyos.md).

For `android-material`, the default Gradle root is `build/android/`. Its depth matches
`platform/android/`, preserving relative paths understood by existing versions of Day's
Gradle plugin. A source Gradle settings/build file or AndroidManifest selects the persistent
`platform/android/` override. Builds and packaging discover APKs/AABs under the selected
root. Generation refreshes template inputs without touching Gradle caches; unchanged files
retain their mtimes. `day prepare --check` checks generated template inputs without writing.
Manifest policy and migration requirements are described in §17.3 and
[docs/native-project-migration.md](docs/native-project-migration.md).

Regression tests in `native_host::tests` and `new::tests` cover derivation, drift checks,
regeneration and opt-in persistence.

`day prepare`, `day open`, and every Android build stage Day's Gradle plugins from day-toolkit-material into `build/day/android/gradle-plugin` the
same way (§17.4), so Android Studio can sync a fresh clone. `day open -t <target>` prepares, then
opens the target's host project in its IDE (Xcode, Android Studio, DevEco Studio).

`day icon new [--seed <int|string>] [--overwrite] [--out <file.svg>]` writes a seeded
pseudo-random layered master (`day-vector`'s `icongen`) and prepares the outputs from it;
`--out` is the project-less preview form (SVG + 512 px PNG at the given path). A plain
`day icon build` is `day prepare`. `day new app --icon-seed <seed>` overrides the scaffold's default
(the app id). Engine: `day-vector` (resvg with text shaping off; `<text>` masters are refused
with an outline hint). Normative: [docs/icons.md](docs/icons.md).

#### `day sign`

Android launches accept Gradle's `*-unsigned.apk` release output: before installing, the CLI
signs a separate `day-launch/app-dev.apk` beside that output with Android's local debug key,
using the same alignment, signing, and verification pipeline as `day sign apply`. The copy is
regenerated for each launch (including `--skip-build`) and shared across the selected devices.
Already signed debug/release outputs retain their signatures. The unsigned build artifact and
Gradle signing properties stay untouched, so launching cannot change `day pack --no-sign` output.
The key is `debug.keystore` in the folder the Android Gradle plugin signs debug builds from,
found in the plugin's order: `ANDROID_USER_HOME`; else `.android` under `ANDROID_PREFS_ROOT`,
`ANDROID_SDK_HOME` or `TEST_TMPDIR`, each only when it names a directory; else
`$XDG_CONFIG_HOME/.android` once that folder holds a file; else `~/.android`. It is created
with the standard Android debug alias and passwords if absent. This keeps local debug/release
updates compatible without deleting app data. Custom debug signing and previously installed distribution signatures still require
matching keys. This development signature is for local installation, not distribution.
Regression coverage: `crates/day-cli/tests/android_identity.rs` checks launch-copy freshness,
unsigned input preservation, and failure before installation when signature verification fails.

Per-format truth as designed: `.app`/`.dmg` = `codesign` + `notarytool` + `stapler`; `.apk` =
`apksigner`; `.aab` = Gradle signingConfig; ios = an unsigned device build signed afterwards
with `sign::apply` over an installed App Store profile when one covers the app id (xcodebuild's
own signing never runs: an API key cannot use Xcode's cloud-managed distribution certificate,
an automatic archive on a fresh CI keychain minted a new development certificate per run until
the account was full, and a manual archive's profile setting reaches the Swift package targets,
which refuse it, 2026-09-24), and App Store Connect API-key automatic signing without one;
`.hap` = the OpenHarmony SDK's hap-sign-tool over the keystore, certificate and profile, and
`sign::apply` re-signs a packed `.hap` the same way (`--keystore --cert --profile --key-alias`,
2026-09-28); the Mac App Store `.pkg` = `codesign` over a Mac App Store profile + `productbuild`
(2026-10-16). The shared CI workflow runs every signer on one rule — a release, the whole
build matrix green, the platform's material there — and packs unsigned (`day pack --no-sign`
names it `<stem>-<target>-unsigned.<ext>`) exactly the store packages a planned `sign` row will
sign, one row per platform whose keystore or certificate is a repository secret, each checking
out no code like `sign-macos` (whose material is the named environment's) and signing through
daybrite/actions' `sign-package` composite action (ephemeral keychain, a stored or freshly
issued profile, the decoded keystore files, `day sign apply`); a platform without material
packs at the dev tier as on any ref, so the job that runs the app's own code never holds a
signing key, and a store upload waits for the whole build matrix and that platform's signer.
The Mac App Store is the exception in shape, not in rule: its signature is not the notarized
download's, so `appstore-macos` signs its own `.pkg` from the unsigned `.app` the build staged
for `sign-macos`, through the same `sign-package` action, with the `DAY_MAS_*` secrets
(2026-10-16).
Uploads go through its `store-upload` action (`day store
stage`, then the lane); the App Fair's queue runs the same two actions, so signing and uploading
are written once (2026-09-25, all platforms 2026-09-28); windows = self-signed dev flow. Config in `Day.toml [signing]` with env-var interpolation — an unset
variable degrades that section to the dev tier LOUDLY (ad-hoc / debug keystore / self-signed),
it never fails the pack; `day sign check` reports readiness without printing any secret.

`day sign apply <artifact>` signs a package that already exists, for a distributor that builds and
signs in separate hands: building runs the app's own code, signing runs none of it, so the
credentials only ever meet a finished file (the App Fair's pipeline is the case this exists for).
Android ships first — `.aab` through `jarsigner`, `.apk` through `zipalign` + `apksigner` with v4
off — resolving `[signing.android]` strictly, the one place the dev-tier degradation above is
wrong: a dev-signed artifact looks finished and no store will take it. `--keystore` and
`--key-alias` (2026-09) name the key outright, with the passwords in `DAY_SIGN_STORE_PASS` and
`DAY_SIGN_KEY_PASS`; given them, the submitted app's manifest is never read and no project has to
be present at all, so a queue can sign in a directory holding the package alone. That matters for
the same reason the verb exists: a manifest the submitter wrote would otherwise choose which of
the signer's environment variables are resolved and reported. Passwords cross through the
child's environment, never argv; the signed copy is verified beside the destination and moved into
place only after it verifies, so a failure leaves the unsigned input untouched; the report and
`--format json` carry both digests and the signing certificate's SHA-256, which is what a store
matches an upload against.

Apple follows the same contract with Xcode's export steps written out: embed the profile
(`--profile`, else `signing.ios.profile`), take the app's own entitlements (`--entitlements`, else
`signing.ios.entitlements`, else the `CODE_SIGN_ENTITLEMENTS` of `platform/ios/DayApp.xcconfig`,
its `[config=…]`/`[sdk=…]`/`[arch=…]` conditions matched against the device build being signed,
most specific match winning, with a warning when it is set only for other builds)
with their `$(VAR)` references resolved and anything the profile does not grant dropped by name,
or the profile's set when the app names no file (2026-11-10; until then the profile's set always
won, which signed a team profile's Game Center and wildcard keychain group into apps that never
claimed them; `day launch` on a device takes the same path), sign nested
frameworks and plug-ins deepest-first, sign the bundle with `--generate-entitlement-der`, verify
with `codesign --verify --deep --strict`, repack with `ditto`. `--identity`/`signing.ios.identity`
names the certificate; the flags outrank the manifest because a distributor signs an artifact
whose `Day.toml` names the developer's material, not its own. macOS only (codesign/security/ditto).
A macOS `.app` (a bundle with `Contents/`) is signed for the Mac App Store instead (2026-10-16),
into a `.pkg`, the package the store takes: the profile embedded as
`Contents/embedded.provisionprofile`, nested code then the bundle signed with the distribution
identity and the hardened runtime, keeping the entitlements the build signed in (its sandbox
policy) less `get-task-allow` plus the profile's application and team identifiers, then
`productbuild --sign` with the installer identity (`--installer-identity`) and
`pkgutil --check-signature`. Before signing it refuses, in words, what App Store Connect would
refuse after the upload: a profile that is not a Mac App Store profile for the bundle id, an
expired one, an unsandboxed app, no `LSApplicationCategoryType`, a device or personal-data
entitlement without its usage description, a `com.apple.developer.*` capability the profile does
not grant. `day pack -t macos-appkit --formats pkg` runs the same steps from
`[signing.macos.app-store]` (`identity`, `installer-identity`, `profile`), degrading to
`<stem>-macos-appkit-unsigned.pkg` without them; the `.dmg` stays the Developer ID download.
Signing an existing `.dmg` or `.pkg` is named as not yet implemented rather than refused.

#### `day launch`

Build (+ sign where the destination requires) + install + run + stream logs, per target, in
parallel: desktop runs the binary/bundle — for a `platform/macos/` app the xcodebuild-built
`.app`, opened through LaunchServices (`open -n -W`) the way Finder opens it, so macOS counts it
as an app and resolves its identity, Dock icon and `Contents/Resources` (none of the bare-binary
`DAY_*`/`DAY_APP_ICON` environment applies). Its executable started directly is an anonymous
process to RunningBoard, which the system refuses notification permission without a prompt.
`open` hands over Day's environment and the shell's `DAY_*`/`DAYSCRIPT_*`/`RUST_*` variables
with `--env`, the app's output comes back through two named pipes, and the app is tracked by pid
for Ctrl-C and the crash post-mortem; its exit status is `open`'s; ios via `simctl` with
`log stream`; android via `adb install` / `am start` with pid-scoped logcat; ohos via `hdc`. `--locale` moves the whole
app's locale; `--env` passes app environment (on web-dom as page query parameters, read back
through `day::env` — a browser sandbox has no process environment, [docs/web.md](docs/web.md)); each
`--script` runs via the embedded engine
([§14](#14-scripting-dayscript)) — with scripts the command exits when the last one finishes (the CI entry point), and
`--keep-alive` keeps the session drivable via `day drive` afterwards, restoring native dialogs
unless `--dialogs` was given ([docs/dialogs.md](docs/dialogs.md)).

Development macOS bundles replace their executable atomically through a sibling temporary
file and rename, preserving the inode of a still-running executable. Truncating that inode
can invalidate signed Mach-O pages and terminate either process. Regression:
`documents::tests::rebuilding_bundle_preserves_running_executable_inode`.


`--git <url>[@<ref>]` (2026-09) removes the checkout step from trying an app: it clones the
repository, locates the Day project inside it, and hands that directory to the ordinary launch
path, so `day launch --git https://github.com/daybrite/Day-Rise.git` is the whole of running a
sample app — no `-t` either, since a bare launch already picks the host's default toolkit. The
sample apps' READMEs lead with it, after `cargo install day-cli` and `day doctor`.

The checkout is a **cache keyed by URL and ref**
(`$XDG_CACHE_HOME/day/git/<host>/<owner>/<repo>/<ref>`, else the per-OS cache root; `--dir`
overrides it). Two consequences are the whole design. First, `build/day/` lives inside the
checkout, so a second run is an incremental compile rather than a cold one — the reason this is a
cache directory and not `std::env::temp_dir()`, which every other scratch path in the CLI uses.
Second, it is a real working checkout someone can edit: the path is printed on every run, a later
run fetches and fast-forwards rather than re-cloning, and a checkout carrying local edits or
commits of its own is never updated over — it warns and builds what is on disk. Nothing resets or
forces. The ref may be a branch, a tag, or a commit; without one, the remote's default branch.
`--project` becomes repo-relative under `--git`, which is how a repository holding several Day
projects names one (the ambiguity is reported with each project's path), and a relative
`--script` not found in the invoking directory is looked up in the checkout, so a repository's
own walkthrough runs by the name it carries there. This is the first
user-level directory the CLI owns; everything else it writes is `<project>/build/day/`
([`day clean`](#day-clean)). `git` is shelled out to, as `day rebuild` and
`day new --template <git-url>` already do, and `day doctor` reports it as an optional core
prerequisite.

`--day-src <path|url[@ref]>` (2026-09) answers "does this branch of the framework fix the bug?".
It points the app's `day` dependencies at a checkout, or at a branch or fork cloned through the
same cache `--git` uses, for **that one build** — and it is on `day build` as well, since
comparing two framework versions means building with each. `day patch` (the roster entry above)
computes the same `[patch]` table and the code is shared; the two differ in lifetime, and that is
the whole distinction. `day patch` writes `.cargo/config.toml` and every later build uses it until it is
deleted, while `--day-src` writes the table to a scratch file handed to one cargo run through
`--config`, which outranks the config file. Cargo's
[`resolver.lockfile-path`](https://doc.rust-lang.org/cargo/reference/config.html#resolverlockfile-path)
separates local dependency resolution from the workspace's release `Cargo.lock`. A persistent
`--local` table selects `build/day/local/Cargo.lock`, including for bare Cargo and editors.
A one-run table selects `build/day/day-src/<slug>/Cargo.lock`. The first resolution seeds
each development lock from the workspace lock if available. Cargo can then move the patched
packages to local paths without changing the release file, even on failure or interruption.

The CLI chooses the lock before the first metadata query, including discovery before the patch
table exists. Resolution, selective updates, unused-entry pruning, graph verification and each
backend use that choice. Day gives an independent nested workspace such as a demo its own lock
even when it inherits the parent table. Day recognizes the header of older local tables and
adds the resolver setting before using them. It leaves custom lock paths and hand-written
configurations alone. See [local development](website/src/content/docs/local-development.md)
and the real Cargo fixtures in `crates/day-cli/src/patch.rs`.

`day patch --status` inspects the Cargo configuration without triggering migration.
It locates the workspace even from a member directory, then runs locked metadata from
outside the project with the workspace lock selected explicitly. The text and JSON reports
distinguish a missing lock from a failed check and count unused release patches. This
checks resolution independently of local overrides. Store CI separately verifies the
tracked lock and the origin of each dependency.

Each day-src keeps its own build tree under `build/day/day-src/<slug>/` (a readable stem plus a
hash of the resolved checkout), so comparing two framework versions is an incremental rebuild each
way rather than a full one, and both apps' binaries exist at once — which is what makes the
comparison possible. Compiled output and the development lock move there. Staged resources and the host build tools'
own directories stay shared, so on Android and HarmonyOS the Rust half is isolated while the
packaging step is not. Every command that resolves or compiles the graph carries the patch,
`cargo metadata` included — a feature union resolved against the wrong `day` drops each optional
piece's renderer feature and the app renders `⟨kind⟩` placeholders. On Android the CLI
passes `--config` after `ndk … rustc`. This gives the Cargo process that compiles the
library the same override as the metadata step, even without a local Cargo config.
The Apple builds run cargo
inside `day xcode-backend build`, a separate process, which learns the day-src from `DAY_SRC_DIR`
the way it learns the CLI from `DAY_BIN`. `day pack` takes no `--day-src`: a shipped artifact must
be honest about what it was built from.

#### `day clean`

`day clean [--dry-run]` (2026-08) removes every build artifact a project accumulates and
reports the space reclaimed: `build/` (all `day build`/`launch`/`pack` outputs), cargo's
bare-invocation `target/`, and the platform scaffolds' generated outputs (gradle's `.gradle` +
module `build` dirs, hvigor's caches/modules and the CLI's in-scaffold ArkTS/resource staging,
SwiftPM's local `swiftui/.build`). The list is the scaffold `.gitignore`s made executable —
source, IDE state, and machine-local config (`local.properties`, `.cargo/config.toml`) stay.
Recorded sessions are stopped first, the `day stop --all` teardown. `--dry-run` lists what
would go, with sizes. The day-vscode extension's "Clean Project" action calls this.

#### `day pack`

`day pack -t <target> [--profile release]` = build → sign → **installable artifact**, per
target: `.dmg` (macos-appkit: sign `.app` → `hdiutil` → sign dmg → notarize → staple; with
`--formats pkg` also, or instead, the Mac App Store `.pkg`, 2026-10-16), `.ipa`
(ios; degrades to an UNSIGNED device `.ipa` — `-unsigned.ipa`, for sideloading via
AltStore/SideStore or the developer's own signing — without App Store Connect signing config;
changed 2026-07 from the original zipped-Simulator-`.app` fallback),
`.apk` + `.aab` (android), **flatpak + AppImage** (linux-gtk/qt), **`.msix` + an NSIS
`setup.exe`** (windows), **`.hap`** (ohos via hvigor).

The two Linux formats are siblings, and the split is where the toolkit comes from. The
**`.flatpak`** takes GTK/Qt from a runtime the user's flatpak installation resolves at install
time (`org.gnome.Platform` / `org.kde.Platform`), which keeps the bundle app-only and Qt's LGPL
obligations satisfied by the runtime's relinkable shared libs; icons are generated at the
freedesktop policy sizes. Dependency-declared Flatpak bases are selected by matching their library
prefixes against the packed binary's `DT_NEEDED` list, and dependency-declared sandbox permissions
(`finish-args`, such as the sound part's `--socket=pulseaudio`) are added to the manifest's own
(see [the metadata contract](docs/extending.md#flatpak-dependencies)). The **`.appimage`** carries its toolkit
inside, so it runs on a machine with nothing installed, which is what a one-line
`curl … | bash` launcher needs (daybrite/actions ships one per release). Day stages the AppDir
and delegates the bundling to `linuxdeploy` plus its `gtk`/`qt` plugin: the parts a naive `ldd`
closure misses — GdkPixbuf loaders, GIO modules, GSettings schemas, Qt's platform plugins — are
exactly where a hand-rolled bundler goes wrong. Without the plugin the AppImage still builds and
still runs on a machine that already has the toolkit, and says so loudly (§20). A dependency can
also declare launcher defaults for one toolkit's AppImage (`[package.metadata.day.appimage]`, §15.2),
for a bundled library that needs a particular setting inside the image: day-piece-media selects Qt's
FFmpeg backend, because the bundled libgstreamer looks for element plugins only beside itself and
the image carries none. The payload tree
inside both is staged once (`pack/linux.rs`), so one recorded digest set verifies either (§20.3).
GTK/Qt bundling on non-native OSes remains unsupported (the extra combos are dev targets), and
the designed LGPL/licenses-stage guard rails remain future work.

Every format lands on one filename pattern (`pack/naming.rs`):

```text
<stem>[-<version>]-<platform>-<toolkit>[-<extra>].<ext>
  day-showcase-macos-appkit.dmg          day-showcase-windows-winui-setup.exe
  day-showcase-android-material.aab           day-showcase-linux-gtk-x86_64.flatpak
  day-showcase-linux-gtk-x86_64.appimage
```

`<stem>` is `day pack --artifact-name`, else `Day.toml` `[app] artifact` (overridable per target
like any `[app]` property, [§17.3](#173-daytoml)), else a slug of `title` — always slugged to
lowercase `[a-z0-9-]`, because GitHub rewrites a space in an uploaded asset name to a dot.
`<extra>` distinguishes artifacts that would otherwise collide: `setup` for the NSIS installer,
the CPU arch for a flatpak or an AppImage, `unsigned` for an `.ipa` packed without signing
material.
`--no-version-in-name` drops the version infix so a `releases/latest/download/<name>` URL stays
stable across releases; daybrite/actions' release job packs with that flag
([§20](#20-continuous-integration)).

The target combo is written by the CLI rather than spliced in by release CI. That is what lets
`day rebuild <downloaded-asset>` find its own rebuild (it looks for a file of the same name), and
what lets the provenance sidecars be named after the artifact they describe
([§20.4](#204-provenance-sbom--buildinfo)).

#### `day lint`

Built-in rules only, source-level and fast: fluent coverage (missing/unused/unknown keys across
all locales), duplicate element ids, unknown navigation routes, permission declarations (a
`Permission::X` the app's `[permissions]` table doesn't declare, a missing reason, and drift between
that table and the checked-in iOS `Info.plist` — [docs/permissions.md](docs/permissions.md)), `Day.toml` schema validation.
`day lint` exits nonzero (10) on findings under `--strict`. `--allow <CODE>` lets one finding code
stand: repeatable, `day::lint::` prefix optional, and the finding still reports (as one summary
line per code, with a count and a sample) so a stale `--allow` stays visible. It exists for CI
gates that have to hold a tree to every rule except one known-outstanding class, as
[§20](#20-continuous-integration)'s scaffold check does with `store-placeholder`. The wider designed rule set (a11y labels,
bare literals, scroll nesting, RTL styling) has not been built; `res::str` ([§18.5](#185-typed-resource-constants-docsresourcesmd)) made the
missing-key class a compile error instead.

> [!NOTE]
> **Extended 2026-08** with the three things an editor needs: a **place**, a **severity**, and a
> **repair**.
>
> Every finding that is about something in a file now carries `file:line:column`. Fluent findings
> get theirs from real spans — `fluent-syntax` attaches none, so day-build recovers each one by
> comparing the parsed fragment's address against the source it borrows from
> (`day_build::offset_in` / `ftl_key_offsets` / `FtlCall.offset`). Source-literal rules carry the
> position of the `tr("…")` or `id!(name)` that produced them; manifest rules find their own value
> in `Day.toml`'s text, because the parsed manifest keeps no spans. A finding about something
> ABSENT — a locale with no listing, a key no catalog defines — has no place and reports none.
>
> `severity_of(code)` is the one place the error/warning split lives. A finding is an **error**
> when it names something that does not exist or that will misbehave at runtime (an unknown
> route, target, override, or Fluent function; an undeclared permission; a duplicate id).
> Everything else stays a warning. `unknown-key` is the deliberate exception: it meets the test
> but its evidence is a scan for `tr("`, a two-character name that occurs inside other
> identifiers (`push_str("` reported every SVG tag a file writes), so it reports as a warning —
> an error is held to the standard of the evidence for it. Severity is presentational: `--strict` still fails on ANY
> active finding, so no CI gate changes meaning. GitHub annotations follow it, and now carry the
> file and line, so a finding lands on its own line in the PR diff.
>
> `--json` emits a versioned, grow-only envelope: every finding with its place, its severity, its
> waived flag, and its fix when it has one, plus `counts`. Waived findings are included and
> flagged rather than dropped, so a stale `--allow` is visible to a tool too. The global
> `--format json` selects the same output.
>
> `--fix` applies the repairs and says what it did to each file. A rule proposes one only when the
> repair is **safe** (reversible, inventing no content) and **unambiguous** (exactly one right
> answer) — today `store-whitespace` on a text kept in its own file, a whole-file rewrite. A waived
> code is never rewritten: `--allow` says the finding may stand. Because two rules can propose a
> repair for the same file from the same original text, `--fix` applies one per file, re-checks,
> and repeats until nothing is left.

#### `day drive` (replaces the designed `day script`)

Executes dayscript steps against a running app — one step or a JSON list per call, results as
JSON on stdout — which is the shape agents need (act, observe, decide, repeat). See
[docs/agent.md](docs/agent.md); `day launch --script` covers the batch/CI case.

#### `day doctor`

Shipped as designed: per-toolkit workflows (`applicable? functional? missing?`) power both the
report and actionable failures; `day doctor --json` for agents. The toolchain knowledge lives
in `day-toolchain`, shared with the build scripts. Each probe declares what its absence blocks —
build, packaging, or launch — and only a BUILD miss is ever an error; `day doctor verify` reads the same
classification to decide what it can build and what it can package.

#### `day doctor verify`

> [!NOTE]
> **Added 2026-08.** `day doctor verify` moved the scheduled install workflow's YAML — focused doctor,
> `day new`, `day build` — into the CLI, and added the packaging step and `--day-version`.
> `doctor-verify.yml` is now one step per cell of a combo × day-version matrix
> ([§20](#20-continuous-integration)).

`day doctor verify [-t <target>…]` answers "can this machine take a user from `day new` to a shippable
artifact?" for each platform-toolkit combo. It runs the doctor probes first and stops if they fail,
then per combo: scaffold a throwaway app into a temporary directory, `day build` it, and `day pack`
it — reporting the build time and the packaged artifact's size for each, on the console, in the
`--format json` result event, and (under `GITHUB_ACTIONS`) as a table in the job summary. Needs no
project: it makes the projects it checks, and removes them unless `--keep`.

The three steps run as sub-processes of a day CLI — this binary, or the one `--day-version`
installed — the way `day rebuild` re-invokes `day pack`: what is under test is the user-facing
commands, so that is what runs. One scaffold per combo, not one shared
multi-target project — the single-target scaffold path (`template::filter_for_targets`) is the one
that broke silently when `harmony-arkui` was renamed.

With no `-t`, `day doctor verify` selects every combo this host can build whose BUILD prerequisites are present
and reports the rest as skips carrying doctor's own fix lines (experimental targets stay out unless
named). With `-t`, the caller asserts the combos work here: their toolkits are checked in FOCUSED
doctor mode, so a missing prerequisite is an error before anything is scaffolded. A missing
PACKAGING tool is never a hard error — doctor treats those as warnings — so the pack stage is
skipped with its reason instead, and `--strict` is what fails on it.

**Which day is under test** is `--day-version`: `main` (or any branch), `0.2.0` (or any release),
`latest` (the newest day-cli on crates.io, resolved once at the start so a release landing mid-run
cannot split it), or a commit. It decides BOTH halves — the day-cli that runs new/build/pack, and
the `day` dependency the scaffold carries — because testing one against the other measures nothing.
The CLI is `cargo install`ed into the run's scratch directory (skipped when the running binary is
already that version, which is what makes the `latest` cells cheap); the scaffold is pinned through
`day new --day-version`, as a git tag for a release and a branch/rev otherwise, since the framework
crates are not on crates.io yet. A CLI that predates `day new --day-version` cannot pin its
scaffold, so `day doctor verify` refuses it by name rather than building against the remote's default branch
and reporting the result as that release. Omitting the flag checks the running binary with
`day new`'s own defaults.

One asymmetry to keep in mind when reading a `--day-version` run: the *driver* is the CLI you
invoked, so the doctor probes and the target catalog are ITS — a combo or a prerequisite that only
the day under test knows about is not part of the selection. What the day under test supplies is
the scaffold, the build, and the pack. For the scheduled `main` cells that means a brand-new target
is checked once the driver (the published release) knows it too.
The scheduled Android cells keep `android-material` as their matrix and SDK target, but
pass the temporary `android-mdc` tooling alias to the published driver until its target
catalog supports the new name. The driver validates that name before installing `main`;
the current CLI accepts the alias for the delegated scaffold, build, and pack commands.

`--strict` fails on the skips this machine could have prevented — a missing build prerequisite, a
missing packaging tool — and reports the combo ones before building rather than after, since no
amount of building changes the verdict. A combo that builds on another OS, or an experimental one
nobody named, is out by definition and never turns a strict run red; counting those would make
`--strict` impossible to pass anywhere. A scheduled job needs the flag: a prerequisite that stopped
installing would otherwise shorten the check and still report success. Selecting nothing at all is
an error with or without it. Exit codes: 2 usage, 3 environment, 4 a build or pack failed.

### §16.6 Build flavors

One source tree ships as more than one app — a paid build beside a free one, a white-label build
per customer, a demo build on a shorter target list — through a flavor: a layer over `Day.toml`
written in a `Day-<name>.toml` beside it, activated with `day build --flavor <name>` (or
`DAY_FLAVOR`, which is how a CI matrix leg sets it). [docs/flavors.md](docs/flavors.md) is the
normative reference; what follows is the shape and the reasoning.

A flavor may restate the app identity (`id`, `title`, `artifact`, `scheme`, `build`, and
`version` — the one `[app]` value `Day.toml` cannot state, since a project has one version and
Cargo owns it, while a flavor shipping into an existing store record has to climb past what that
record published), the target list, and the `[app.<platform|toolkit|target>]` override tables; and it adds five build inputs of
its own: `[cargo] features`, `[env]`, a `resource/`-shaped overlay directory, a `store/`-shaped
listing directory, and `[signing.<platform>]` tables for a flavor that ships under an account the
base app does not use. It may not change the crate name, the `day` dependency or the
schema version — those make it a different project, which is what `day new` is for.

Precedence is one rule: the flavor is a layer above the whole manifest, and inside each layer the
existing specificity applies, so `flavor[app.<target>]` beats `flavor[app]` beats
`base[app.<target>]` beats `base[app]`. The merge happens in `find_project`, which is why no
command downstream can tell a flavored project from a plain one — `day metadata` prints the
merged identity, `day pack` packs it, `day lint` checks it.

Android device operations resolve that merged identity for the target, just as Gradle packaging
does: install/launch cleanup, activity launch, attached log streaming and Ctrl-C teardown, and
`day stop`/dayscript cleanup all address the resolved Android package. A flavor may keep a
hyphenated Apple bundle id in `[app].id` and override it with an underscore in `[app.android].id`;
device commands must not fall back to the general id. The CLI regression test
[`android_identity.rs`](crates/day-cli/tests/android_identity.rs) exercises launch and stop with
both the base app and that flavor against a fake adb.

Three consequences shape the implementation:

1. **Isolation.** Compiled and staged output goes to `build/day/flavors/<name>/`, for the reason
   `--day-src` gets a subtree: two flavors otherwise share one cargo directory and overwrite each
   other's binaries, so switching between them recompiles everything each way and only one app
   exists at a time. Artifact stems gain the flavor as a suffix unless `app.artifact` states one,
   so a release directory can hold every flavor.
2. **Resources are merged, not replaced.** The overlay lands over the app's `resource/` by
   relative path into the flavor's build subtree, and `DAY_RESOURCE_ROOT` names the result to
   `day-build`, so the generated `res::` constants and compiled-in strings are the flavor's. A
   flavor that ships one icon and one locale file contains two files. Authoring commands
   (`day localize`, the translation lint rules) keep reading the app's `resource/`: they edit what
   a human maintains, and the merge is generated output.
3. **The checks a single build cannot make.** `day lint` parses every `Day-<name>.toml` in the
   project and reports a file that does not parse, a cargo feature `Cargo.toml` does not declare,
   and two flavors that resolve to the same app id — which installs as one app on every device,
   each build overwriting the other. A flavor is only exercised when someone asks for it, so
   without this a broken one sits in a repository until release day.

Flutter's `--flavor` names "a custom Android product flavor or an Xcode scheme", which puts the
definition in the native build systems and leaves the tool reading it back out — recovering the
flavor from an Xcode configuration name, predicting the filenames Gradle will write. Day
generates its host projects, so a flavor changes files Day already writes and neither Xcode nor
Gradle learns the concept.

### §16.7–16.8 (reserved: command reference details live in Appendix D and `day help`)

### §16.9 The inner loop (no hot reload — the honest story)

Rust has no VM; Day does not pretend. The inner loop is `day relaunch` — stop, incremental
cargo rebuild, relaunch — plus optional `--script` replay to restore UI state (a dayscript that
navigates back to where you were: pillar 3 earning its keep), and `day drive` for
state-preserving pokes at a `--keep-alive` session. Desktop relaunch is seconds. Roadmap
(still out): dylib hot-swapping of the app crate behind a stable `day-core` boundary (the
build-once model helps — rebuilt constructors, preserved signals); a research item, not a
promise.

---

## §17 The Conventional Day Project and `Day.toml`

### §17.1 Project layout (`day new` output)

> [!IMPORTANT]
> **Status: shipped differently.** The real scaffold (below) differs from the design sketch:
> resources live under one `resource/` tree ([§18.3](#183-processed-images--random-access-data-resources-docsresourcesmd)), scripts under `dayscript/`, and the
> starter is a small multi-page app rather than a bare root. `AGENTS.md` ships in every
> scaffold — agent-readable project instructions are a first-class output. Platform scaffolds
> appear only for the toolkits the app declares.

```
fieldnotes/
  Day.toml
  Day-<flavor>.toml          # optional, one per build flavor (§16.6, docs/flavors.md):
                             #   `day build --flavor <flavor>` layers it over Day.toml
  Cargo.toml                 # normal cargo project; `cargo build`/`test`/`clippy` work standalone
                             #   (`[lints.clippy]` adds a short defect-finding list to Clippy's
                             #   defaults; the framework's own stricter policy is in §20)
  clippy.toml                # exempts tests from the `unwrap_used` lint
  build.rs                   # day_build::prebuild_project() → typed res:: constants (§18.5)
  README.md
  AGENTS.md                  # instructions for coding agents (day drive, day mcp-server, conventions)
  .gitignore                 # build output, machine-local state, signing material
  .vscode/extensions.json    # recommends the Day VS Code extension (docs/vscode.md)
  .github/workflows/ci.yml   # the shared dayapp.yml workflow on the scaffolded targets (§20)
  src/
    lib.rs                   # routes! + root(): navigation, menus, Settings and About
                             #   (day-piece-settings, docs/settings.md)
    main.rs                  # desktop entry: day::launch(res::window_options(), root)
    model.rs                 # the item model + Scene state, kept by day::prefs::bind_json; tests
    pages.rs                 # the Welcome page, the item list, and the item editor
  resource/
    locales/en/app.ftl       # + one dir per locale
    vectors/                 # tab + row glyphs, and app_mark.svg (a copy of the generated icon);
                             #   images/, assets/ and fonts/ (§18.3) join as an app needs them
  dayscript/
    demo.yaml                # portable create/edit/delete walkthrough, with screenshots
  platform/                  # only for toolkits with a native host project:
    ios/                     #   Runner + DayApp.xcconfig (optional DayApp.xcodeproj) (day root in a view controller),
                             #   Run-Script phase calling `day xcode-backend build` (§17.4);
                             #   DayApp.xcconfig holds the user-adjustable build settings, and
                             #   `#include?`s a gitignored DayApp.local.xcconfig for per-checkout
                             #   settings such as a signing team
    macos/                   #   Runner + DayApp.xcconfig (optional DayApp.xcodeproj) (thin main.swift → day_main),
                             #   same callback phase + `day xcode-backend stage-resources`;
                             #   builds a real .app (debugger/Instruments-ready; §16.5 day build);
                             #   DayApp.xcconfig + DayApp.local.xcconfig, as on ios
    android/                 #   Gradle project; committed build files read the generated
                             #   build/day/android/*.json|properties generically (§17.5)
    harmony/                 #   hvigor skeleton only (docs/harmonyos.md): the ArkTS host —
                             #   abilities, pages, native typings — is the day-toolkit-arkui crate's,
                             #   staged in build/day by `day build`/`prepare`
```

The starter uses one main window: Welcome, Items, and Settings (in the desktop app menu or
mobile navigation), sized by Day.toml `[window]` through `res::window_options()`. Items have an
ID, name, done flag, kind, and tint; the first launch seeds twelve sample items, named from the
catalog, whose kinds and tints take turns (an emptied list stays empty), and the list persists
as JSON in preferences
(`day::prefs::bind_json`), including native drag-reordering where supported, through the keyed
store's `push`/`remove`/`move_row`. Persistence failures warn; creation and deletion log IDs at
info level and successful saves log at debug level without logging item contents. Localized
accessibility labels name the list and the completion glyph, and `labeled` names the editor's
controls; the welcome title has a heading role and its illustration is decorative. `Scene`
holds the items, the section, one `selected: Signal<Option<u64>>` that the list binds with
`.selection` and the navigation with `ContentList::detail_for`, and the search `query`;
`day::launch`'s preferences navigation store restores the last section. An item has a `Kind`
(Note/Idea/Todo, a segmented picker and a reactive `vector` icon per row) and a `Tint` (a menu
picker over four colors that tint the icon). The list page is `.searchable`; the list shows
`Scene::visible_keys()` (the search, and the app's own `SHOW_DONE` setting from a Settings group);
rows carry a context menu and a leading swipe that toggle Done; the Items tab badges the open
count; an `UndoStack` with localized labels backs the Edit menu's Undo/Redo, and its Find (Cmd/Ctrl-F) calls `day::focus_search`. The Welcome column sits in a `scroll`, centered while it fits and scrolling in a short window (a phone turned sideways). Spacing uses the
`Space` scale. Four tests (the first-launch seed, deletion and selection, a relaunch, the search and the setting
filtering the list) live in an inline module at the bottom of `model.rs`; under the `mock`
backend `day::prefs` is an in-process map, so they need no cleanup.
The only optional in-repository piece dependency is `day-piece-settings`, whose `Preferences::new().about(..)
.group(general_group(..)).install()` in `root()` supplies the Settings and About windows and
menu items on desktop and the Settings navigation section (About at its top) elsewhere
([docs/settings.md](docs/settings.md)). Monochrome row glyphs use
`.template()` so their color follows the native theme. `dayscript/demo.yaml` creates, edits,
and deletes its own item without platform-specific conditions or disturbing saved items. It
also audits native accessibility metadata on the welcome and editor screens. Short source comments
explain recycled rows, keyed editors, and Settings placement, with links to the published
guides.
The recorder's template regression parses and round-trips this walkthrough, including its
Items route and scalar screenshot syntax. Size-class serialization is covered by a separate
recorder fixture, so the starter does not need adaptive-layout test steps.

Rust code layout: the app has a **lib crate** named `dayapp` shared by desktop `main.rs` and
mobile hosts. Cargo's default library type is `rlib`; the mobile build pipeline requests
`staticlib` or `cdylib` through `cargo rustc`. `day::day_start!` supplies the mobile entry point.
Android scaffolds include an optional app-owned `platform/android/AndroidManifest.xml` overlay.
`native_host::rendered` excludes it from generated boilerplate, and `android_dir` does not treat it
as a persistent-host marker. The Gradle plugin registers it through the AGP variant manifest API
at highest priority for every app variant, above the existing host and piece overlays. Android
performs XML validation and merging, including `tools:replace` and `tools:node="remove"`, without
Day reimplementing merge rules. Provider-backed file reads track additions, edits, and removals
for configuration-cache invalidation; the source file is never rewritten. Hosts using Day's plugin
also support it when persistent. `native_host` and scaffold tests cover ownership and generation.
`scripts/ci/check-android-manifest-overlay.py`, run by the Android scaffold CI, checks the real AGP
merge in debug, release, and a custom build type: precedence over pieces, tools markers, invalid
XML/conflicts, unchanged source files, and configuration-cache invalidation on add/edit/remove.
The pinned AGP 9.4 consumes these static manifest additions highest-priority first, so the plugin
registers the app overlay before piece contributions; the integration test guards this ordering.
The user guide is `website/src/content/docs/platforms/android-material.mdx` (Manifest customization).

The generic Apple `day-cli.sh` launcher is derived beside `build/day/xcode/<os>/DayApp.xcodeproj`
and is omitted from default app scaffolds. An existing `platform/<os>/day-cli.sh` overrides the
derived helper and is never overwritten. Persistent Xcode hosts get a missing helper recreated
under `platform/<os>/`; opting into native-project persistence also scaffolds that helper.
`day prepare --check` validates generated helper contents without writing; deleting build output
recreates both project and helper on the next preparation. Shortcut phase injection shares this
helper generation path. Regression coverage lives in `day-cli::xcode` and `day-cli::new`.
`Day-Rise/scripts/scaffold-drift.sh` checks the reference app against freshly rendered output;
app identity, title, targets, and dependency source remain template parameters.

### §17.2 Why real platform projects (and not pane's hand-assembly)

pane proved the hand-assembled path (`aapt2`+`d8`+`zip` APKs, hand-written `Info.plist` bundles) —
excellent as a fast CI signal, structurally incapable of: native transitive dependencies (a
Lottie AAR, an SPM package — [§15](#15-extensibility-pieces-parts-and-tweaks)'s whole point), store submission (entitlements, provisioning,
Play/App Store toolchains), and IDE escape hatches. Day therefore adopts the Flutter/Skip position
from day one: **checked-in, template-generated, thin platform projects that remain buildable by
their native tools**, with the callback hook keeping Rust fresh. The framework repo keeps a
pane-style hand-assembly harness *only* as an internal CI signal for backend development (it's cheap
and hermetic), never as the product path — this is the "no cheating" resolution of the two models.

### §17.3 `Day.toml`

> [!IMPORTANT]
> **Status: shipped with a smaller schema.** The shipped manifest keeps the principles below;
> the concrete sections in real projects are `schema`, `[app]` (id, title, artifact, build,
> targets — any property overridable per platform/toolkit/target), `[window]` (width/height/min sizes),
> `[screenshots]` (added 2026-09: `desktop-size` in pixels and `desktop-scale`, what a scripted
> run captures desktop-class targets at — [§14.4](#144-results)),
> `[signing.*]` (env-var interpolated, degrade-loudly), and — added 2026-07 —
> `[permissions]`, which declares the OS permissions the app uses and the reason each prompt shows;
> `day build` turns it into every platform's manifest entry ([docs/permissions.md](docs/permissions.md)); and — added
> 2026-08 — `[[shortcuts]]`, launcher shortcuts as saved deep links (a route plus a Fluent label
> id, resolved per locale at build and conveyed into each platform's native declaration —
> [docs/deep-links.md](docs/deep-links.md)); and — added 2026-09 — a flavor layer, where a
> `Day-<name>.toml` beside the manifest restates whatever `--flavor <name>` should change
> ([§16.6](#166-build-flavors), [docs/flavors.md](docs/flavors.md)); and — added 2026-10 —
> `[app.macos] dock = false` for a menu-bar app (`LSUIElement`, [docs/status-item.md](docs/status-item.md)),
> `[[file_types]]` `name`/`role`/`rank`/`exported`/`conforms_to`
> ([docs/documents.md](docs/documents.md)), and `[[shortcuts]]` reaching the desktops (Dock
> menu, jump lists, `.desktop` actions) and the web manifest. Locales, images,
> assets, and fonts
> are **convention, not configuration** — the `resource/` tree is scanned ([§18](#18-resources-icons-and-theming)). The extended
> schema sketched below (`[localization]`, `[assets]`, `[icons]`, `[scripting]`, `[lint]`,
> per-OS tables) was not needed; `day metadata --json` is the tooling contract either way.

The manifest is TOML (the Tauri / Dioxus model): a dedicated file that doubles as the project
marker. `name` and `version` are DERIVED from `Cargo.toml`'s `[package]` — never restated.
Any `[app]` property can be overridden per platform (`[app.ios]`), per toolkit (`[app.qt]`),
or per target (`[app.macos-appkit]`); the most specific table wins when the build derives
platform metadata (Info.plist, AndroidManifest label/applicationId, …).

```toml
schema = 1                          # manifest schema version
# scaffold = 1                      # platform-scaffold version stamped by `day new`; `day build`/
                                    #   `doctor` verify it against the CLI's supported range and fail
                                    #   with instructions on mismatch (Flutter needed 30+ migrators for
                                    #   exactly this; an idempotent `day project migrate`
                                    #   running per-file migrators is planned; "delete platform/ and
                                    #   re-create" is explicitly rejected)

[app]
id = "dev.example.fieldnotes"       # bundle id / application id / app id
title = "app-title"                 # Fluent key → localized display name (falls back to name)
artifact = "fieldnotes"             # filename stem for packages: fieldnotes-macos-appkit.dmg
                                    #   (default: a slug of title; see §16.5's `day pack`)
scheme = "fieldnotes"               # deep-link URI scheme: fieldnotes://<route> (docs/deep-links.md)
                                    #   (default: the id's last segment. Declared only where an
                                    #   app must keep a scheme it already published — a scheme is
                                    #   a contract, so it is never re-derived under a shipped app)
build = 42                          # CFBundleVersion / versionCode (int, monotonic)
tint = "#0A84FF"                    # the app's tint, applied through each toolkit's own theme
                                    #   (docs/color.md "The app tint"); or one color per
                                    #   appearance: { light = "#0A62D0", dark = "#5AA9FF" }
targets = ["macos-appkit", "macos-gtk", "macos-qt", "ios-uikit", "android-material"]

[app.ios]                           # per-platform/toolkit/target overrides of any [app] property
title = "Fieldnotes Mobile"

[localization]
default = "en"
locales = ["en", "fr"]
dir = "locales"

[assets]
dirs = ["assets/"]                  # recursively packaged (§18)

[icons]
source = "icons/app.svg"

[scripting]
release = false                     # embed dayscript engine in release builds?

[lint]
allow = ["bare-text"]               # per-rule opt-outs (discouraged)

[ios]
deployment-target = "15.0"                # day-toolkit-uikit's floor; the scaffold's xcconfig value (2026-09, was 16.0)
capabilities = []                   # entitlements toggles understood by the generator

[android]
cleartext-domains = ["127.0.0.1"]    # exact-host HTTP exceptions in generated hosts
edge-to-edge = true                 # see §7.7 inset policy
resource-overlays = ["platform/android/res"]
optimize = false                    # R8 optimizations in release builds (§15.7); off by default

[windows]
app-sdk = "2.5"                     # WinAppSDK release pin (§9); designed, not read yet: day-toolchain pins 2.5.1

[qt]
license = "lgpl-dynamic"            # or "commercial" — gates `day pack` static/store configurations (§16.5)

[signing.macos]
identity = "${DAY_SIGN_MACOS_IDENTITY}"
notarize = { key-id = "${DAY_NOTARY_KEY_ID}", issuer = "${DAY_NOTARY_ISSUER}", key-path = "${DAY_NOTARY_KEY}", wait = "30m" }
app-store = { identity = "${DAY_MAS_IDENTITY}", installer-identity = "${DAY_MAS_INSTALLER_IDENTITY}", profile = "${DAY_MAS_PROFILE}" }  # the Mac App Store .pkg (2026-10-16)

[signing.ios]
team = "${DAY_APPLE_TEAM}"
entitlements = "platform/ios/Runner/App.entitlements"  # default: DayApp.xcconfig's CODE_SIGN_ENTITLEMENTS (2026-11-10)

[signing.android]
keystore = "${DAY_ANDROID_KEYSTORE}"
key-alias = "release"
store-pass = "${DAY_KS_PASS}"
key-pass = "${DAY_KEY_PASS}"

[signing.windows]
provider = "trusted-signing"        # §16.5 sign — provider enum

[dependencies]                      # Day Piece packages needing native aggregation (§15.2)
# (cargo deps remain in Cargo.toml; this section only exists for overrides/pins of piece metadata)
```

`Day.toml [android]` carries HTTP policy (`cleartext-traffic`, default false;
`cleartext-domains`, exact-host exceptions), `edge-to-edge`, `resource-overlays`, and `optimize`
(R8 optimizations for the release build, default false; §15.7).
The previously sketched `min-sdk` and `target-sdk` keys remain unimplemented design options;
they are not accepted by the manifest parser and are omitted from the example above.
Overlays are app-relative native Android `res/` directories; later files replace earlier
files and the default theme without retaining Gradle configuration. Generation compares
and prunes the generated resource tree, so removing an overlay cannot leave a stale policy
or theme behind. Source overlays stay app-owned. These options configure generated hosts;
a persistent Gradle project owns its own settings. Preparation and builds warn when an
explicit `[android]` table is ignored, including explicit default values. `[harmony] vendor` sets the publisher
in staged AppScope metadata, including when the input host is persistent.

The migration procedure and required framework/CLI-first release ordering are documented in
[docs/native-project-migration.md](docs/native-project-migration.md).

Principles: **derive, don't restate** — anything expressible in `Cargo.toml` stays in
`Cargo.toml` (`name`/`version` come from `[package]`); **base + overrides** — per-platform
sections are small and closed-schema (unknown keys = lint error, catching typos), and any
`[app]` property may be specialized per platform / toolkit / target; tooling reads the
manifest through `day metadata --json` (a versioned envelope), never by parsing the file.

> [!NOTE]
> **`[store]` (2026-09).** `apple-app-id` and `google-play-id` record where the app is listed
> ([docs/store.md](docs/store.md) "Listed apps"); `day metadata --json` adds the resolved
> listing URLs, and the project site shows the stores' localized badges from them.
>
> **`[web]` (2026-09).** `short-name`, `theme-color`, `theme-color-dark`, `background-color`,
> `display` — the web build's home-screen presentation ([docs/web.md](docs/web.md) "Home screen
> and offline"); every key optional.

### §17.4 The build callback (flutter's pattern, exactly — including the details flutter learned the slow way)

- **ios/**: the Runner target's Run-Script phase is one line, **`sh "$PROJECT_DIR/day-cli.sh"
  xcode-backend build`** — arg-less plumbing that reads
  `CONFIGURATION`/`ARCHS`/`BUILT_PRODUCTS_DIR`/`PLATFORM_NAME` from
  Xcode's environment (flutter's `xcode_backend.sh` pattern; a fully-parameterized checked-in
  invocation would fossilize flags into user projects). Generated projects use the helper beside
  their project under `build/day/xcode/ios/`, or an existing custom helper through
  `$DAY_PROJECT_ROOT/platform/ios/day-cli.sh`. Callbacks prefer `DAY_PROJECT_ROOT`, falling back
  to two parents above `PROJECT_DIR` for persistent hosts. The helper resolves the CLI: `DAY_BIN`
  (exported by `day build`) wins, then `command -v day`, then the standard install locations
  (`~/.cargo/bin`, Homebrew, `/usr/local/bin`), with a named error rather than sh's bare
  `day: command not found`. `day build` runs the cargo half itself before invoking xcodebuild
  (2026-09), so cargo's progress reaches the terminal as it compiles (live under `--verbose`;
  otherwise captured and shown on failure, with the progress panel of §16.3 counting its units
  in a terminal); the phase's own cargo run then finds everything
  fresh. xcodebuild holds a script phase's output until the phase ends — measured, with and
  without `-verbose` — so output routed through the phase could only ever arrive as one burst.
  It exists because a build started from the Xcode GUI runs on
  Xcode's own minimal PATH with no shell profile. `xcode::ensure_cli_shim` creates it when missing
  and refreshes it only in disposable build output; `shortcuts.rs` uses the same helper when
  injecting a strings phase. It is invoked through `sh`, so no executable permission is needed.
  The scaffolded projects also carry
  a plain folder reference to the app root (never in any build phase), so the Rust sources are
  browsable and editable from inside Xcode. Inside: configuration→cargo-profile
  mapping by case-insensitive substring with a `DAY_BUILD_MODE` override (miette error listing
  accepted names); the space-separated `ARCHS` list is split, **one cargo build per (arch, sdk),
  `lipo`'d together** (a single `--arch "$ARCHS"` is wrong for universal builds); output is the
  linked staticlib (iOS requires one), staged into `$(BUILT_PRODUCTS_DIR)/day/` under the FIXED
  name `libdayapp.a` — Day owns that directory, so the name is Day's, and the app crate's name
  never reaches the Xcode project (renaming an app touches no build setting). The crate-named
  `lib<app>.a` is hard-linked beside it for projects generated before that, which link `-l<app>`.
  **The template project.xcproj sets `ENABLE_USER_SCRIPT_SANDBOXING=NO`** on every configuration (Xcode
  15+ defaults it to YES, which blocks the phase from writing `$BUILT_PRODUCTS_DIR` — Flutter's
  templates set exactly this), marks the Day phase `alwaysOutOfDate=1` (cargo's own incrementality
  is the freshness authority), and declares the staged `$(BUILT_PRODUCTS_DIR)/day/libdayapp.a` as
  an `outputPath`. That declaration is what tells Xcode this phase PRODUCES the archive its
  `-force_load` names: without it a clean tree fails while planning the link — "Build input file
  cannot be found" — because the check runs before the phase does, and an incremental tree hides
  it behind last build's copy. The plumbing detects sandboxing at runtime and fails with
  `day::build::xcode_script_sandboxed` + fix instructions; `day doctor` checks it too.
- **android/**: the committed Gradle scripts are thin. `settings.gradle.kts` includes Day's Gradle
  plugins from `build/day/android/gradle-plugin` (`pluginManagement { includeBuild(…) }`) and
  applies `dev.daybrite.day.settings` for the repositories; `app/build.gradle.kts` applies
  `dev.daybrite.day.android` and keeps empty `android {}` and `dependencies {}` blocks for the app's
  own settings, which run after the plugin and so override it. The plugins are Java sources in the
  day-toolkit-material crate (`crates/day-toolkit-material/gradle-plugin`), staged by `day build`, `day prepare`,
  and `day open` from the crate the app resolves, so the build logic always matches the Java shim
  it configures and a change to Day's Android build reaches existing apps without script edits.
  The plugin carries the AGP version (9.4, which needs Android Studio 2026.1.4 or newer; always one a
  current Android Studio release supports, since the IDE refuses to sync a project on a newer AGP,
  and listed as a prerequisite in the website's system requirements), the SDK levels, and the
  shim's libraries; applies
  `com.android.application`; and configures the module from `build/day/android/` (piece
  contributions in `day-pieces.json`, Day.toml identity, release signing, the manifest overlay),
  reading each file through `providers.fileContents`. The configuration cache tracks those reads,
  so the scaffold enables it (`org.gradle.configuration-cache=true`): a changed, created, or
  deleted file discards the cached configuration, and a rewrite with the same contents reuses it.
  `day build` compiles the Rust `.so` with cargo-ndk into `build/day/jniLibs` before Gradle runs,
  and the plugin adds that directory as a jniLibs source directory (**never** `src/main/jniLibs`,
  which pollutes the source tree and breaks up-to-date checks). A build started from Android
  Studio packages the `.so` the last `day build` compiled. Day stages the selected flavor/profile's
  archive regardless of destination mtime: switching to an older cached flavor must replace the
  previous build's newer file. After pruning stale ABI libraries,
  Day inspects the app ELF dynamic dependencies using `object`'s typed `DT_NEEDED` tags,
  rather than searching binary bytes for a library name. If it needs `libc++_shared.so`, Day stages
  that ABI's runtime from the selected NDK beside the app library; a missing required runtime
  fails the build. Apps without that dependency do not ship it. A package can additionally declare
  `[package.metadata.day.android].disable-native-heap-pointer-tagging = { feature = "servo" }`
  (or a boolean). Only an enabled contribution emits
  `android:allowNativeHeapPointerTagging="false"` on the overlay's application. This process-wide
  Android compatibility exception accommodates engines that encode pointers in JS values;
  native builds keep Android's default tagging. It is not a general memory-safety fix.
  Android Maven dependency and repository contributions also accept `{ name, feature }` entries;
  disabled engine features therefore contribute neither their Java libraries nor repositories.
  A tested Gradle/AGP version matrix is published.
  The scaffold also commits `gradle/wrapper/gradle-wrapper.properties`, pinning the Gradle version
  the app builds with; `day build` runs the app's own `./gradlew` when it has one and falls back to
  `gradle` on PATH otherwise, so the CLI and an IDE build with the same Gradle. Only the properties
  are committed, not `gradlew` and its jar: an IDE resolves the distribution from the properties
  alone. Without that file an IDE writes its own, pinned to AGP's declared minimum — a milestone
  build newer Android Studio then refuses to sync against.
- **Freshness and fresh clones**: the Xcode callback phase regenerates conveyance from `Day.toml`
  first (content-hashed, [§17.5](#175-metadata-conveyance-daytoml--each-build-system)); because Xcode reads xcconfig *before* the phase runs, drift is
  detected and that build fails with "metadata changed — build again". `settings.gradle.kts`
  checks for the staged Gradle plugin and, on a fresh clone without one, fails with "run `day
  prepare` or `day build -t android-material`". Committed-vs-generated is explicit: the thin Gradle
  scripts are derived unless a persistent project is requested; the bootstrap xcconfig stays
  app-owned. Generated values and `.lproj` output remain under build/, and the Xcode callback
  copies localizations into the bundle.
- Recursion guard: the plumbing entrypoints never re-enter the native build; `DAY_BUILD_PARENT`
  marks provenance for diagnostics.

**iOS on Linux (experimental, 2026-12).** `Target::experimental_hosts` names hosts that build a
target only as an experiment; `ios-uikit` lists `linux`, where
[x86Sim](https://github.com/x86sim/x86sim) runs Apple's simulator runtimes and stands in for
Xcode. `day build`, `launch`, `test`, `screenshot` and `devices` work against its simulators.
`day pack` writes the unsigned device `.ipa`, and `day rebuild` reproduces one packed on Linux; the
build record names x86Sim and the Xcode whose SDK it used, so the two hosts' packages never pass
for each other. Signing, a physical device and `day doctor verify` still need a macOS host. No CI
job covers this path. [The how-to guide](website/src/content/docs/guide-ios-linux.md) has the setup.
`crates/day-cli/src/simulator.rs` holds what differs:

- `Driver` builds the command for each simulator operation, `xcrun simctl …` on a Mac and
  `x86sim …` on Linux. No other module names either tool for a simulator, except
  `ios_capture.rs`, the XCTest capture session, which is compiled on macOS only.
- `Toolchain` gives both cargo runs (the porcelain's and the script phase's) the linker, C
  compiler and SDK flags that rustc and `cc` ask `xcrun` for on a Mac.
- x86Sim's `xcodebuild` takes `-scheme Runner`; it ignores `-target`. `xcode::derived_document`
  spells the DayPieces package and the configuration files as paths there, which its project
  converter needs. A checked-in `platform/ios/DayApp.xcodeproj` is app-owned and used as it is, so
  its relative package path does not resolve on Linux.
- Packing leaves out the two compiler settings only Apple's clang knows, and `zip` and LLVM's
  `objcopy` do the work of `ditto`, `codesign` and `strip`.
- x86Sim draws on the CPU, behind the app, so `Driver::settle` holds a capture until the processes
  that draw have nothing left to do. A page that always moves is captured as it is.

### §17.5 Metadata conveyance (Day.toml → each build system)

> [!IMPORTANT]
> **Status: shipped; concrete filenames evolved.** The mechanism is exactly as designed —
> generated, gitignored, content-hashed files that committed scaffolds reference generically.
> The real names: Android's Gradle plugin reads `build/day/android/day-app.properties`, `day-signing.properties`,
> and `day-pieces.json` ([§15.2](#152-package-layout-and-aggregation)); iOS and macOS convey
> identity through `build/day/xcconfig/<platform>.xcconfig` (2026-08), `#include?`d LAST by the
> committed `platform/<p>/DayApp.xcconfig` holding the user-adjustable settings ([§16.5](#165-the-command-surface) day build),
> with the callback phase failing on mid-build drift as designed below. That file carries
> `PRODUCT_BUNDLE_IDENTIFIER`, `MARKETING_VERSION`, `CURRENT_PROJECT_VERSION`, `DAY_URL_SCHEME`,
> the `[window]` minimum, and — since 2026-09 — `DAY_APP_TITLE`, the name the scaffold used to
> bake into `Info.plist` at `day new` time, which left an app that renamed itself in Day.toml
> showing the old name and gave a build flavor ([§16.6](#166-build-flavors)) no way to rename the
> app at all. `day lint` migrates a plist that still pins it. Plus the `DayPieces`
> SwiftPM package; the Rust side's "generated metadata" became the `day-build` resource
> constants ([§18.5](#185-typed-resource-constants-docsresourcesmd)). The `day-meta` shared library was folded into `day-cli` (its `meta`
> module) + `day-build`. The table below records the designed shape:

Generated at build time into ignored-by-git locations (like flutter's `Generated.xcconfig` +
`local.properties`):

| consumer | generated file | contents |
|---|---|---|
| Xcode | `platform/ios/Day/Day-Generated.xcconfig` | `DAY_APP_ID`, `MARKETING_VERSION`, `CURRENT_PROJECT_VERSION`, `DAY_BIN`, deployment target |
| Xcode (l10n + plist) | `build/day/gen/ios-l10n/<locale>.lproj/InfoPlist.strings`, copied into `${TARGET_BUILD_DIR}/${UNLOCALIZED_RESOURCES_FOLDER_PATH}` by a "Day L10n" build phase before signing; `Info.plist` is itself a conveyance template into which Day build injects `CFBundleLocalizations` + `CFBundleDevelopmentRegion` | localized `CFBundleDisplayName` etc. from reserved Fluent keys (a static template `.xcodeproj` cannot pre-reference user-defined `.lproj` variant groups — the copy phase is the correct mechanism) |
| Gradle | `platform/android/day-generated.properties` + `res.srcDir("build/day/gen/android-res")` registered by `day.gradle.kts`, with the BCP-47→qualifier mapping (`fr-FR`→`values-fr-rFR`, `sr-Latn`→`values-b+sr+Latn`, `en-XA`→`values-en-rXA`) | applicationId, versionCode/Name, localized `app_name` |
| Rust | `build/day/gen/day_meta.rs` via `DAY_META_PATH` env consumed by the `day` crate's build script | `pub const APP_ID/VERSION/BUILD/DEFAULT_LOCALE` + packaged-asset index |
| CMake/MSBuild | `build/day/gen/day.cmake` / props file | equivalents |

Regeneration is idempotent and content-hashed (touch only when changed — keeps native incremental
builds warm).

**Renaming a project (2026-08).** The scaffold reproduced the project's name in six places and its
bundle id in eight, so renaming an app meant a hunt through five build systems — and a missed site
failed at link time, at `System.loadLibrary`, or not until a deep link went unanswered. The name
now appears ONCE, in `Cargo.toml [package] name`; the id once, in `Day.toml [app] id`. What
removed each copy:

| was | now |
|---|---|
| `[[bin]] name` | dropped — cargo auto-names the binary after the package |
| `src/main.rs` importing `<crate>::root` | `[lib] name = "dayapp"`, a CONSTANT, so the import never moves |
| iOS/macOS staticlib `lib<crate>.a` | falls out of the same `[lib] name` — already the `libdayapp.a` the host project links |
| Android `day.lib` meta-data | dropped; the cdylib is `libdayapp.so` and `DayActivity` defaults to it |
| `rootProject.name` | a constant (Gradle shows it in the IDE; nothing reads it) |
| Android `namespace`, deep-link scheme | the generated `day-app.properties` + a `${dayScheme}` manifest placeholder |
| Apple `CFBundleURLName`/`CFBundleURLSchemes` | `$(PRODUCT_BUNDLE_IDENTIFIER)` and a generated `DAY_URL_SCHEME`, the indirection `CFBundleIdentifier` already used |
| `store/storefront.toml` `[storefront…submission-info] bundle-id` | omitted — `day store` falls back to `Day.toml [app] id` |
| HarmonyOS `bundleName`, `uris` scheme | merged into the staged host under `build/day/harmony/project/`, alongside permissions and shortcuts |

The CLI reads `[lib].name` by parsing Cargo.toml as TOML, not scanning its text: comments
mentioning `[lib]`, quoted names and trailing comments must not change which artifact it stages.
Without an explicit library name it falls back to the package name with hyphens replaced by
underscores. This lookup is shared by Apple staticlibs, Android shared libraries and web WASM;
`meta::lib_name_tests` covers the contract, including Day-Trader's commented library declaration.
Bridge discovery uses Cargo metadata's resolved dependency names, including renamed and
workspace-inherited dependencies, rather than looking for a crate name in manifest text.
The VS Code extension uses `smol-toml` for checkout repositories, dependency git URLs, Cargo.lock
sources and Cargo patch paths; comments and unrelated metadata cannot create a local-patch offer.


The scheme DEFAULTS to the id's last segment, so a new app never states it twice, and
`Day.toml [app] scheme` overrides that where an app needs a different one. It is declarable
rather than purely derived because a scheme is a PUBLISHED contract — links already in the world
stop resolving if it moves. Apps scaffolded before the default existed derived theirs from the
CRATE name (`Day-Showcase` ⇒ `dayshowcase`, not `showcase`); making the derivation authoritative
would have rewritten their committed manifests on the next build and changed `dayshowcase://`
links on every platform at once, which is what the harmony pristine check caught.

Two literals survive on purpose, both labeled as such: the Gradle `?:` fallbacks and the
committed xcconfig identity block, which let Android Studio and Xcode open a fresh checkout
before `day build` has run.

An app has TWO names, and they are spelled differently on purpose. `day new app Day-Rise`
scaffolds a **`Day-Rise/` directory** holding a **`day-rise` package**: the repository keeps the
case that was typed, the Cargo package is lowered (`kebab_name`, so no app is born needing a
crate-level `allow(non_snake_case)`). Only one file uses the repository spelling —
`website/site.toml`'s Pages host, whose repository segment is case-sensitive, so
`daybrite.github.io/Day-Rise` and `.../day-rise` are different sites and lowering it would point
a canonical URL at a 404. Everything else derives from the package name.

Permission declarations ([docs/permissions.md](docs/permissions.md), added 2026-07) follow the same touch-only-when-changed
rule but their Apple destinations are CHECKED-IN scaffold files rather than generated ones —
see the exception note in [§15.2](#152-package-layout-and-aggregation), which also records why the
`Day-Generated.xcconfig` + `INFOPLIST_KEY_*` route above was evaluated for them and rejected (the
scaffold uses the default `GENERATE_INFOPLIST_FILE = NO`, and changing that would break running the app
straight from Xcode).

**`cargo build` works standalone — really.** The shipped mechanism: the app's own `build.rs`
calls `day_build::prebuild_project()` (scanning `resource/` relative to the manifest — no CLI
required), and the `mock` backend is the default cargo feature, so bare `cargo build`, `cargo
test`, `cargo clippy`, and rust-analyzer work in any checkout. `day build` adds what only the
CLI can: backend feature selection, conveyance files, native pipelines, and the
resource/locale environment for `day launch`.

---

## §18 Resources, icons, and theming

### §18.1 Data resources (lands in **M5**, with the scaffolds — Fluent (M6) and the walkthrough (M7) depend on it)

Assets ship platform-idiomatically, with the per-target mechanics specified now:

- **apple**: the template project's resources phase copies `build/day/gen/resources/` into the
  bundle `Resources/` (same folder-reference rule as [§17.4](#174-the-build-callback-flutters-pattern-exactly--including-the-details-flutter-learned-the-slow-way)'s l10n).
- **android**: `day.gradle.kts` registers the generated tree as an `assets` sourceSet dir;
  lookup via `AssetManager`.
- **cargo desktop targets**: a staging dir beside the binary (bundled into `Resources/` by the
  macOS bundle recipe, `share/` on Linux, packaged content on Windows); dev runs resolve via
  `DAY_ASSET_ROOT` ([§17.5](#175-metadata-conveyance-daytoml--each-build-system)).
- Uniform API: `Asset::named("stations.json").bytes() / .string() / .url()`; locale-qualified
  variants (`assets/fr/…`) resolve like Fluent fallback. The asset index is generated at build
  (into `day_meta.rs`), so `Asset::named` typos are lint-able and `day lint` cross-checks
  references. Piece-package resources aggregate per [§15.2](#152-package-layout-and-aggregation).

> [!WARNING]
> **Superseded:** the shipped data API is `resource("name")` ([§18.3](#183-processed-images--random-access-data-resources-docsresourcesmd)), not `Asset::named`; the
> "generated index, lint-able typos" goal is realized as the **typed resource constants of [§18.5](#185-typed-resource-constants-docsresourcesmd)**.

### §18.2 Icons and images

[Parent-sized images](docs/images.md#size-from-the-parent) take both proposed lengths
without consulting the bitmap. `Image::resizable` uses zero for an unbounded length.

`image(res::vectors::star.symbol())` opts into system lookup. `.symbol_font` sets a semantic
text style on the UIKit image view so the same symbol tracks Dynamic Type across
source changes. Other toolkits use their regular icon sizes. A bundled image keeps
its own dimensions. `SystemColor::Favorite` uses system yellow on UIKit and AppKit,
with a fallback palette for other platforms. New role IDs append to the wire table.
A specified aspect ratio takes precedence. The rendering mode still controls cropping,
letterboxing or stretching. Intrinsic measurement remains the default.

An [app-defined symbol](docs/vectors.md#app-defined-symbols) starts with a generated
vector constant. `VectorName::symbol` returns an `ImageName` for inline images, buttons,
toolbars and navigation. On Apple targets the image name carries a reserved `day-sf:`
prefix, outside the portable filename alphabet. At realization and on each source
change, UIKit and AppKit use `day_spec::resource::resolve_apple_image` to try the
SF Symbol with underscores replaced by dots. If lookup fails, the loader receives
the original vector stem. This also lets older systems display newer symbols.
The file resolvers strip the prefix for GTK and Qt on macOS. Other targets receive
the plain stem directly. Unmarked vectors always load the bundled artwork.
The [AppKit test](crates/day-toolkit-appkit/tests/native_symbols.rs) checks both
paths against a real system lookup.

When the macOS Settings panel creates a toolbar item, it applies a 20-point,
regular-weight, medium-scale configuration to the group symbol. AppKit handles
optical spacing and selection tint. If the image cannot take a symbol
configuration, the panel keeps the original template image. This styling is
local to the preferences toolbar.

Applications own their symbol vocabulary and SVGs. The same generated constant
can be used for plain vectors and system-backed symbols. Reusable controls
declare `vectors = true` under `[package.metadata.day.piece]`. Their build script
calls `day_build::generate_piece_vectors`. The CLI walks the selected dependency
graph and stages the SVGs under the same package prefix as the generated
accessors. Duplicate output names fail the build. Only the portion after the last
`__` participates in system lookup. The full name identifies the fallback.
The framework's private control artwork uses this pipeline, including Android
drawables and HarmonyOS raw files. There is no shared app icon catalog.

App icons are generated by `day prepare` through `day-vector` (resvg/usvg/tiny-skia),
including PNG renditions, Apple asset catalogs, `.icns`, and `.ico` containers. Generated
files live under `build/day/host/{macos,linux,windows,png}/` and the other platform families;
[docs/icons.md](docs/icons.md) describes master artwork and platform overrides. Launchers
and Linux/MSIX packaging fall back to app-owned files directly under `resource/icons/`,
never the old committed per-platform export directories. `resources::tests` and
`pack::linux::tests` cover this selection contract. Packagers requiring an icon retain
embedded defaults for icon-less apps. macOS packaging takes the Xcode-built bundle as-is.

In-app images live under `resource/images/`, while SVG glyphs and their generated raster
fallbacks live in the vector resource pipeline ([docs/vectors.md](docs/vectors.md)).
Dark/light theming is native per toolkit ([§6.3](#63-semantic-theme-tokens)), forced only by `DAY_THEME`.

> [!NOTE]
>
> `day::decode_image` turns bytes the
> app already holds — a download, a picked file, a paste — into the platform's own image type, and
> `ImageSource` carries all three forms (`Named`, `Bytes`, `Decoded`) through the same `image`
> piece; `Draw::image` draws a decoded handle on a canvas. Per-backend decode/encode/metadata
> support: [docs/images.md](docs/images.md).
> AppKit implements aspect-fill by expanding the native image view's aspect-fit drawing about
> its center and clipping to its bounds, preserving SVG detail and template tinting. Reactive
> button styling preserves native image placement when replacing an attributed title. Tinted
> buttons use resolution-independent image drawing to color the original template's alpha;
> bordered `NSButton` does not reliably honor `contentTintColor`. The original image is retained
> in a release-swept side table so removing a tint restores native template rendering. The bezel
> remains native, including its inactive-window treatment. macOS 26 composites that bezel as a
> system material which ignores `bezelColor` on screen, so the tint is painted on the control's
> backing layer as well, where the translucent material lets it through.
> UIKit remote images use a centered shape-layer mask for `.circle()`, recomputed on layout;
> rounded corners alone produce a capsule in a rectangular frame. Both image and placeholder
> share the mask. The `vector-*` and `remote-image-*` conformance cases cover these contracts.
> Android VectorDrawable emission preserves the SVG's intrinsic dimensions. Its viewport alone
> is insufficient: ImageView's fit/crop transform uses
> the drawable's intrinsic width and height, so square metadata would distort nonsquare art.
> Image-source patches keep the native view alive. UIKit and Android clear it when patched to
> the default empty named source; an unresolved nonempty source retains the preceding image.
> Async recycled rows should bind a bundled placeholder until a result matching the current
> item arrives ([docs/list.md](docs/list.md#asynchronous-row-images)). Their fixed frames stop
> measure invalidation, while placement dirt still reaches detached cell roots (§7.4).
> Canvas images follow the same top-left coordinate system and affine transforms as paths.
> AppKit explicitly respects the flipped `DayCanvas` context when drawing `NSImage`; otherwise
> imported pictures appear vertically mirrored even though their selection geometry is correct.
> Day-Sketch's image insertion walkthrough (`dayscript/images.yaml`) exercises an asymmetric
> image with resize, rotation, opacity, and SQLite reopen; the original encoded bytes stay in
> the document while decoded bitmap handles are retained only by the live canvas cache.

### §18.3 Processed images + random-access data resources ([docs/resources.md](docs/resources.md))

Two declared buckets — `images/` (processed images for `image("name")`) and `assets/` (arbitrary
data for `resource("name")`) — are routed through each platform's **native** resource machinery so
they inherit its optimizations and by-name load paths. Day never processes pixels itself; it hands
raw files to the native build system, which *optionally* optimizes (actool/aapt2/…). Data is stored
uncompressed where possible so `resource("name")` returns an efficient **zero-copy random-access**
view (`as_slice`/`read_at`/`len`), backed by the platform-native data API — mmap of a bundle file on
Apple, `AAssetManager` on Android, `g_resources_lookup_data` on GTK, `QResource` on Qt, rawfile fd on
ArkUI. Images map to SwiftPM `.process`→`Assets.car` (iOS), `res/drawable`→`R` (Android), GResource
(GTK), `.qrc` (Qt), MRT (WinUI), rawfile (ArkUI). `assets/` is staged as a TREE (names are
`/`-relative paths — §18.5's nested modules), recreated in every store: recursive bundle/exe/dist
copies, `assets/`-rooted APK srcDir, path-carrying gresource/qrc aliases, rawfile subdirs. Core
API in `day-core::resource`; build-time staging in `crates/day-cli/src/resources/`. Full design +
per-platform detail: **[docs/resources.md](docs/resources.md)**.

Web builds embed the prepared resource tree as ordinary static byte slices in `app.wasm`.
The CLI stages app assets, dependency contributions, image/vector variants and fonts before
compilation; day-build generates the table and its bootstrap export. The host installs that
table immediately after instantiation, before browser-module startup and application code.
`Resource::from_static` borrows data without copying or allocating. All embedded bytes remain
resident for the lifetime of the Wasm instance; no network or storage operation occurs on an
ordinary resource read, and no JSPI, worker channel, or cross-origin isolation is needed.

The browser host builds a name-to-offset table and reacquires views after Wasm memory growth.
Images and vector masks share cached Blob URLs. Fonts are registered from bytes before first
layout. Browser modules receive owned byte copies through `dayHost.resources`, so decoders can
consume or retain buffers without mutating Rust's immutable static memory. Sound keeps Web Audio's asynchronous decoding and gesture rules.
Generated `res::image_bytes` constants expose original image encodings to cross-platform
byte-oriented decoders without handwritten include paths. Native image presentation continues
to use `res::images` and its platform's image store.

Embedded documents require a real URL hierarchy for relative links, navigation and subresource
loads. The requesting iframe prepares only its site's subtree, once per module version, in a
scope-specific `day-resources-<scope>-<module-sha256>` cache. A completion marker distinguishes
complete copies from interrupted writes. The web-view adapter supplies its generated AssetDir
boundary (or the full data tree when app assets were explicitly enabled). Plain iframe sources
fall back to their enclosing HTML directory. Ordinary app startup does not await site storage or
worker installation. Fonts and browser-module starters run concurrently after the synchronous
resource-table registration; first layout awaits their completion. Missing resource-bootstrap
exports mean an empty embedded table, so apps without resource generation can still start.

Sites use `__day_bundle/<module-sha256>/assets/data/` URLs. Failed or timed-out preparation
retains published asset URLs for the requesting frame. A protocol handshake lets an already
active worker serve a site while a newer worker waits to activate; app startup and frames
do not wait for an update that is not needed to serve their files. During first installation,
`registration.active` may already contain a worker whose state is still `activating`; the host
includes it among the candidates and waits for `activated` before the protocol handshake.
Scope-specific cache cleanup asks live
app tabs for their module versions, preserves those versions, and defers deletion if a tab
cannot answer. An iframe navigation superseded during setup cannot overwrite the newer source.
The shell worker excludes embedded assets from its network precache, uses navigation preload
where available, and caches each shell snapshot once during worker installation. Successful
online responses neither read nor write CacheStorage; a new build installs a new snapshot. Offline shell loads
still consult CacheStorage. Installation icons and manifests remain published resources.

`scripts/ci/webdom-resources-test.mjs` runs in CI without app builds and verifies stalled or
unavailable storage, navigation preload, offline fallback, missing exports, lazy site copies,
interrupted writes, navigation cancellation, live-tab cache retention and an active worker
that is still activating.
`scripts/ci/web-resources-test.mjs` checks built distributions in Chromium and WebKit. CI uses
the Showcase-only mode; a local invocation can also check the map demo. It rejects HTTP asset
reads, compares embedded bytes after memory growth, and exercises fonts, images, sound, HTML
navigation, repeated reloads with and without isolation headers, offline loading and the
published-URL fallback. Its worker fixture deliberately delays activation so cold-install
races also occur on fast machines. An unexpected published-URL fallback fails at source
selection, with browser warnings and page state retained in the report, instead of waiting
for an unavailable frame document. Reports go under `build/test-results/web-resources` by default.
Lottie's web player uses the UI timer while awaiting its page's readiness; the process timer
in day-async does not run on Wasm.

Resource staging includes native vector glyphs even when an app has no raster images, data
assets or fonts. In particular, an Android app whose SVGs all convert to VectorDrawables still
stages `res/drawable` before Gradle; an empty fallback-image set does not mean empty resources.
The CLI's `vector_only_android_app_stages_native_drawables` regression exercises that case.

ArkUI's NDK resource manager is process-wide: NAPI
initialization remains on the host thread, while bundled-resource reads can run on worker
threads (including WebView resource providers). A mutex protects a complete open/read/close
against manager replacement; returned mappings and owned bytes are independent of its lifetime.
`crates/day-toolkit-arkui/tests/resources.rs` exercises worker reads against an NDK fake; the WebView
demo's resource-provider dayscript verifies bundled CSS on device. The fake runs in the
host-portable CI suite on Unix; device acceptance still belongs to Harmony CI.

### §18.4 Bundled custom fonts ([docs/resources.md](docs/resources.md))

A third declared bucket — `fonts/` (`.ttf`/`.otf`) — makes `Font::Custom("Family", pt)` resolve by
the font's **family name** on every target. The invariant that makes the name "just work" with no
side table: `day build` parses each file's sfnt `name` table (`day_spec::fonts`, shared by the CLI
and the runtimes) and derives every staged name from the family, so runtimes can re-derive it.
Staging per platform: Android `res/font/<ident>.<ext>` (aapt2 → `R.font`; `DayBridge` re-derives
`<ident>` from the requested family), iOS the DayPieces bundle (`.copy("fonts")`) **plus** a
`UIAppFonts` array synced into the app Info.plist, ArkUI rawfile `day/fonts/` + a `fonts.json`
manifest the scaffold's EntryAbility feeds to ArkTS `font.registerFont`, desktops loose files
(`DAY_FONT_ROOT` under `day launch`; `Resources/fonts` / next-to-exe when packed). Backends
register at startup: CoreText (AppKit/UIKit), fontconfig + CoreText (GTK, per-OS), `QFontDatabase`
(Qt), WinUI `path#family` (WinUI — unpackaged apps have no registration API). Validation is
build-time and hard: only ttf/otf, a parseable name table, no family-ident collisions. An unknown
family at runtime falls back to the system font with a log line, never a crash.

### §18.5 Typed resource constants ([docs/resources.md](docs/resources.md))

An app can embed its display name with `day_build::app_title()` in `build.rs`. Day passes
`DAY_APP_TITLE` to every Cargo backend after resolving the active flavor and target's app
metadata; the helper tracks changes to that variable and `Day.toml`. Plain Cargo builds use
`[app].title` from `Day.toml`, or the Cargo package name if absent. The returned title can be
written as a Rust string constant and passed to a Fluent message parameter, keeping the home
header and window title consistent with the packaged app without a second hardcoded brand.

Every bundled resource is also surfaced to app code as a **typed constant**, so a reference is
checked at compile time instead of failing at runtime on whichever backend can't find the name. An
app's `build.rs` calls `day_build::prebuild_project()`, whose resource pass scans `resource/{images,assets,fonts}`
and emits (into `$OUT_DIR`, surfaced by the scaffold's one-line `pub mod res { include!(…) }`):
`res::images::<stem>: ImageName`, `res::assets::<file>: AssetName`, `res::fonts::<family>: FontFamily`.
`resource/assets/` is a TREE: subdirectories generate nested modules, each directory doubling as
a typed `AssetDir` const of the same name (`res::assets::web::minisite` beside
`res::assets::web::minisite::index_html`; values are `/`-relative paths, staged verbatim by every
§18.3 stager) — the handle `web_view_inline` serves bundled sites from (day-piece-webview's
[docs/webview.md](https://github.com/daybrite/day-piece-webview/blob/main/docs/webview.md)).
`image`, `resource`, and `Font::custom` take those newtypes, so `image(res::images::nav_home)` is a
build error if the file is missing and the available names autocomplete; `cargo:rerun-if-changed`
regenerates when a file is added or removed. A name known only at runtime uses the explicit
`ImageName::dynamic(…)` / `AssetName::dynamic(…)` escape hatch (a bare string literal deliberately does
**not** coerce — that is what turns "present" from convention into guarantee); the untyped
`Font::Custom(&'static str, pt)` variant remains the font escape hatch.

`day-build` (a published leaf, `day-fonts` + std only, so an app can take it as a `[build-dependencies]`)
is the **single source of truth** for the name→identifier rule (`sanitize_ident`) — the CLI stagers of
[§18.3](#183-processed-images--random-access-data-resources-docsresourcesmd)/[§18.4](#184-bundled-custom-fonts-docsresourcesmd) re-export it, so the string baked into a constant is exactly the name staged into each
backend's native store. It rejects at build time any image stem that is not portable across toolkits
(differs after sanitization — verbatim on Apple/GTK/Qt but re-sanitized on Android/ArkUI) and any two
files that collide on one symbol, each with a rename hint. This realizes [§18.1](#181-data-resources-lands-in-m5-with-the-scaffolds--fluent-m6-and-the-walkthrough-m7-depend-on-it)'s "generated,
lint-able asset index" intent for the shipped `image()` / `resource()` / `Font` APIs.

The same `build.rs` also emits a **`res::str`** bucket for localization ([§12](#12-localization-fluent)): one function per Fluent
message key under `resource/locales/`, so `res::str::greeting(name)` is a checked, autocompleting stand-in
for `tr("greeting").arg("name", name)`. `day-build` parses each `.ftl` with `fluent-syntax` and shapes
each function's signature from the message's `$variables` (`res::str::hello_world()`,
`res::str::counter_value(count)`, `res::str::deviceinfo_system(name, version)`), so a missing key or wrong
argument count is a compile error, not a runtime `⟨key⟩`. A variable used as a **plural / `select`
nav host** (`{ $count -> … }`) is typed `impl IntoNumberFArg` rather than `impl IntoFArg`, so a string can't
be passed where CLDR plural rules need a number (a string select like `$gender ->` is left un-numeric); and
each function's **doc comment carries the reference-locale value** (`/// \`greeting\` — \`Hello, { $name }!\``)
so hover shows the actual text. Two build-time rules apply: every key must be a valid Rust identifier (so
keys are **snake_case**, not the Fluent-legal kebab-case), and **all locales must agree on a key's parameter
names** (`en {name}` vs `fr {nom}` → error; numeric-ness is OR-ed across locales). The generated functions
are how code names every localized string (`day lint` reports a `tr("…")` as `string-key`, and counts a
`res::str::key` reference as a use), and each generated `res::str` also re-exports Day's core accessors
(`res::str::day_cancel()`, generated by day-localization from its own catalog, [§12](#12-localization-fluent)).
The `fluent-syntax` parse is the single source of Fluent handling — the codegen, `day lint`'s coverage
checks (`day_build::message_keys`), and the runtime resolver (`fluent-bundle`) all share it, so what the
tooling accepts matches what resolves.

Since the same scan already knows every locale, it also emits a **`res::locales`** bucket (2026-07):
`CATALOG` (one `(tag, ftl_source)` pair per directory under `resource/locales/`, `include_str!`-embedded
and `concat!`-joined when a locale is split across several `.ftl` files), `DEFAULT` (the fallback locale
— `en` when present, else the first tag alphabetically), and `install()`, which registers them. An app's
`root()` therefore says `res::locales::install()` instead of a hand-maintained `install_locales("en",
&[("en", include_str!("../resource/locales/en/app.ftl")), …])`, and **adding a language is adding a
directory** — the list can no longer drift from what ships. The path stays explicit (the generated file
is `include!`d from `$OUT_DIR`, so the embedded paths are absolute), `install_locales` stays public for
lists an app assembles itself, and an app wanting a different fallback keeps the generated catalog:
`install_locales("fr", res::locales::CATALOG)`.

---

## §19 Repository layout, examples, and docs site

Platform packages hold reusable OS integration; toolkit packages implement a UI toolkit.
`day-platform-macos::window_tabs` supports Qt window tabs and depends on `day-core`;
`day-platform-linux::dbus` provides the shared D-Bus transport and Linux desktop services.
Android and Windows service packages remain independent of widget toolkits. The Android
toolkit is `day-toolkit-material`, its type is `Material`, and its Cargo feature is `material`.
Tooling accepts deprecated `mdc` / `android-mdc` inputs temporarily and emits `android-material`.


> [!IMPORTANT]
> **Status: shipped differently.** The real tree:

```
day/                                # THIS repository
  Cargo.toml                        # workspace
  DESIGN.md                         # this document
  crates/                           # all framework library packages, one directory per package:
                                    #   day, day-core, day-pieces, day-spec, day-reactive, …
                                    #   day-platform-{android,windows,macos,linux}
                                    #   day-toolkit-{appkit,uikit,material,winui,gtk,qt,arkui,dom}
                                    #   day-toolkit-{qt,xaml}-sys native shims
                                    #   day-part-*, day-piece-*, day-tweak-* extensions
                                    #   day-localization engine and day-localization-ui bindings
                                    #   day-script-protocol, day-script, day-build, day-cli, …
  apps/conformance/                 # the app `day test` runs the built-in pieces' #[day::test]
                                    #   cases in, and those of every day-piece-* crate under crates/ (each
                                    #   with its `conformance` feature; docs/testing.md); its own
                                    #   workspace, day and the pieces by path;
                                    #   generate.sh writes its scaffold from the app template
                                    # (the apps live in their own repositories: daybrite/Day-Showcase
                                    #  is THE demo — every subsystem, 4 locales, the walkthrough —
                                    #  and daybrite/Day-Matrix is the scale proof, a full Matrix
                                    #  client with its own DESIGN.md. CI checks the showcase out
                                    #  to build the framework against the app it documents.)
  docs/                             # the normative subsystem docs (see the index at the top)
  website/                          # Astro site: curated guides + docs/ symlinked as the
                                    #   internal reference (scripts/website.sh builds it)
  scripts/                          # CI + release helpers (screenshot validation, duty matrix,
                                    #   installer packaging, API-docs build, website.sh)
  .github/workflows/                # ci.yml (build/test/e2e/pack/release), doctor-verify.yml
```

Scaffold templates are embedded in `day-cli` (no `templates/` tree); the sample apps the design
imagined (`counter`, `fieldnotes`, `deskclock`) were folded into the showcase's pages and the
scaffold's starter pages. Apps and pieces still depend on Day exactly as external users would —
the `day-piece-*`, `day-part-*`, and `day-tweak-*` crates are the continuous proof that extensions never
need core edits.

Repository documents in `docs/` publish through symlinks in `website/src/content/internal/`.
The content route catalog places app tutorials, how-to guides, reference, and explanations under
`/docs/`, and framework development, contracts, design, and history under `/contributing/`.
The website sidebar and page indexes derive from that catalog. Optional `navTitle` front matter
provides concise sidebar labels while retaining full page titles. Entries within each navigation
group sort by those labels; app and contributor tutorials retain their explicit lesson order.
Architecture checks validate
canonical source paths and the public documentation URLs embedded in CLI help and app templates.
Markdown lint discovers canonical pages automatically. Writing rules live in `STYLE_GUIDE.md`;
documentation-specific conventions and templates live in `website/authoring/`.
Crate READMEs remain short entry points. The HTTP reference in [docs/http.md](docs/http.md) owns
the session, runtime-provider, simulation, and statistics contracts; it does not delegate those
contracts to a README section. README heading changes require the full documentation link check
to validate incoming references as well as the edited file.
The `daybrite/actions` companion repository provides reusable workflows for external Day apps.

---

## §20 Continuous integration

AppImage dependencies may declare toolkit-specific linuxdeploy plugins under
`package.metadata.day.appimage.plugins`. Packaging invokes required plugins and refuses
missing ones; GTK media includes GStreamer's dynamically loaded elements and scanner,
which the binary's linked-library closure does not contain.

Each framework CI run resolves Showcase to one commit before its build and conformance
jobs start. All consumers use that commit, including jobs retried later. Main-source
integration uses the CLI from the selected Day revision to patch every nested Cargo
workspace; a released CLI recognizing `--main` is not sufficient to establish that it
implements the current dependency-resolution checks. Git-sourced Day extensions retain
their requested source, but their resolved manifests participate in registry dependency
discovery, so a transitive published extension cannot silently retain an older framework.

Daily CI runs overnight in `America/New_York`: the framework workflow starts at 22:00 and
`doctor-verify.yml` at 04:00, once per night. Sibling repositories stagger their schedules
between 22:00 and 06:00 Eastern; lowercase `day` repositories start on the hour and `Day`
apps on the half-hour. The [shared actions schedule](https://github.com/daybrite/actions#overnight-ci-slots)
records the allocation. This reduces contention for the limited macOS runner pool during
active development; GitHub delays and long jobs can still overlap. Push, PR, and manual
triggers retain their existing behavior.

Dependabot updates Cargo dependencies but not the SwiftPM packages and Maven artifacts that
`[package.metadata.day.*]` `swift-packages` and `gradle-dependencies` declare, because the
`Package.swift` and Gradle files that name them are generated and never committed. Repositories
that declare them add a nightly `native-deps.yml` calling `daybrite/actions`'
`daydeps.yml`, which reads the manifests, compares them with Git tags and `maven-metadata.xml`,
and opens one pull request per Swift package and per Maven artifact family (artifacts of one
groupId at one version), with SwiftPM and Maven in separate jobs and separate pull requests.
It pushes as a GitHub App, because a pull request opened with `GITHUB_TOKEN` starts no CI.
The `day new` scaffolds do not include it
([docs/extending](docs/extending.md#keeping-swift-packages-and-maven-artifacts-current)).

> [!IMPORTANT]
> **Status: shipped, consolidated.** Instead of the designed four workflows, one `ci.yml`
> carries the whole build pipeline, plus `doctor-verify.yml` (scheduled end-user install checks — one
> `day doctor verify -t <combo> --day-version <v> --strict --dir "<runner temp>/Day Project Root"` per
> cell of an 11-combo × 2-version matrix, scaffolding under a directory whose name contains a space,
> `main` and `latest`, [§16.5](#165-subcommands); it was `install.yml` until 2026-08, when the
> doctor/new/build steps moved into the CLI and packaging and the version axis joined them) in
> this repo. The website is a lane of `ci.yml` again (step 6 below; it was its own `website.yml`
> from 2026-09 to 2026-10).
> External Day apps are served by the **`daybrite/actions`** companion repo: one reusable
> `dayapp.yml` matrix workflow that builds, packs, attaches release assets on a `vX.Y.Z`
> tag — including two generated launcher scripts, `launch.sh` (macOS `.dmg`, Linux `.appimage`)
> and `launch.ps1` (the Windows per-user installer), which are release ASSETS rather than hosted
> files so the URL chooses the version and every Day app gets a one-line try-it path without
> hosting anything, and a `screenshots.tar.xz` + `gallery.json` bundle ([§14.7](#147-screenshot-metadata-and-the-gallery-index)) — and — with `deploy-web: true` and web-dom among its targets — also deploys that build to the
> app repo's own GitHub Pages (reusing the dist it already built; relative-path so a project-Pages
> subpath works; a `web-deploy-tag-pattern` input gates publish-on-tag vs publish-on-main;
> [docs/web.md](docs/web.md)), plus a scaffold-validation workflow. The Gradle/AGP legs use the runner's DEFAULT
> preinstalled JDK (Day accepts 17+; the old "pin 21" was an AGP-8-era quirk).
>
> External pieces and parts use the repo's second reusable workflow, **`daylib.yml`**
> (2026-10-26), so a library's `ci.yml` is its triggers and one job. Its `plan` job resolves Day
> once for the run and reads the repository's manifests (the `plan-lib` action): the crates'
> toolkit features and the demo's `Day.toml` targets. The `host` job runs clippy and tests on
> Linux, macOS and Windows, plus clippy with each toolkit feature on the OS it draws on. The
> `cross-check` job runs clippy for each mobile and web target the demo declares. The `demo` job
> is `dayapp.yml` on the demo app. On a version tag, `publish` uploads the crates (publish-crates)
> once host and cross-check pass, without waiting for the demo's emulator legs. A push builds
> against day's `main` and every Day repository's default branch; a nightly run and a tag build
> against the newest releases on crates.io.
>
> A repo with a `website/site.toml` gets the full **daysite** project site instead of the bare
> web deploy, and that site publishes the app twice, as two BUILD CHANNELS (2026-09): the newest
> release at `/<locale>/`, assembled only from assets that release carries — its packages, its
> screenshot bundle, its web-dom dist — and the newest build of the default branch at
> `/<locale>/main/`, assembled from the CI run's own artifacts, marked with a development-build
> notice, and serving its packages from the site because an Actions artifact needs a login and
> expires. A version picker above the platform picker switches between them; a repo with no
> release publishes the branch build at the root and draws no picker. The site therefore
> redeploys on release tags as well as on pushes to the default branch.
>
> The daysite customization contract (API version 1) layers the original theme, an optional
> `[theme]` repository/ref or local path in `site.toml`, then project `daysite.config.mjs`
> overrides. Component overrides and slots retain app features without copying the renderer;
> project CSS is applied last. A theme or project can own an Astro source tree and content
> collections, replace routes, or use the publication data independently of the default UI.
> The project Astro configuration takes precedence over the theme's, then daysite's default;
> the configuration factory preserves asset staging, portable URLs, and build checks.
> Actions installs customization dependencies from lockfiles and still stages assets in
> `daysite/public` and uploads `daysite/dist`. Default apps require no changes, and pinned
> older renderers retain their original default build. GitHub Actions Pages custom domains
> are configured in repository Settings and DNS, independently of the generated `CNAME`.
> [App websites](https://daybrite.dev/docs/how-to/websites) documents setup and customization.

`ci.yml`, in order:

1. **Fast checks** — rustfmt, MSRV build, and the toolkit-independent clippy (host-portable
   crates + CLI/dayscript + mock-backend showcase, all `--all-targets`; the android
   cross-*check* lint; the drift checks for all three generated tables — duty, piece-vocabulary
   coverage, and recorder coverage); **`crate-names`**, which rejects retired crate names and
   Rust imports (`scripts/ci/check-crate-names.py`, a separate workflow until 2026-10-25).
   Retained external repository names are accepted in URLs, checkout paths, and exact
   `daybrite/<repository>` identifiers used by GitHub CLI and updater configuration; retired
   package references elsewhere on the same line still fail. The shared Actions checker uses
   the same rules, with regression tests in both repositories.
   **`spelling`** (2026-08) runs `typos` over the
   whole tree. It gates two things at once: misspellings, and STYLE_GUIDE.md's American-English
   rule, which `typos.toml`'s `locale = "en-us"` turns from a convention into a check. The gate
   arrived with the cleanup it enforces — 355 British spellings had accumulated across 116 files,
   90% of them in doc and code comments rather than in the prose the style guide names, because a
   dialect is not something anyone decides one comment at a time. Exceptions live in `typos.toml`,
   each with its reason: `cancelled` (pinned by `HttpError::Cancelled` and by GitHub Actions'
   own `cancelled()`), the deliberate misspellings that ARE test fixtures (`--profile relaese`,
   the `stlye:` Fluent lint case), and every Fluent catalog (`*.ftl`, since 2026-10), because
   most are translations and typos has no per-language mode.
   Native `.inc` fragments are excluded because platform identifiers trigger false positives.
   Platform names used in checked sources get exact identifier exceptions, including Apple's
   `ITMS` error prefix and `kMDItemWhereFroms` metadata attribute; ordinary prose remains checked.
   Local validation and CI share `bash scripts/ci/host-clippy.sh`, which denies warnings and
   lints all targets (including tests) in the default members, CLI/dayscript, dynamic piece
   registry, model/persistence (with its derive crate and the opt-in date and time codecs), and
   the HTTP part with its opt-in reqwest provider. Model/persistence are
   explicitly selected because they are outside `default-members`; app dependency checks
   do not lint their regression tests. The standalone conformance app also runs in this gate;
   its own checked-in `Cargo.lock` pins dependencies, and `generate.sh` recreates its scaffold
   from the checkout's template before Clippy runs. Local generated files are not prerequisites.
   Platform-specific lint commands remain in the backend
   jobs. Run the host script before declaring Rust changes complete; builds and tests alone
   do not establish lint cleanliness.
   The lint policy is the root manifest's `[workspace.lints]` table, which every member
   inherits: Clippy's `pedantic` group, less a short list of named lints that each carry their
   reason, plus the restriction lint `undocumented_unsafe_blocks` (every `unsafe` block and
   `unsafe impl` carries a `// SAFETY:` comment; the AppKit, UIKit, Qt, WinUI and DOM backends
   state the contract their routine native calls share in an "Unsafe calls" crate note, which
   those sites' one-line comments cite), with `clippy.toml`
   holding the product names `doc_markdown` accepts as prose. The
   jobs deny warnings, so a pedantic finding fails the same way a compiler warning does. A
   site-level exception is `#[expect(clippy::<lint>, reason = "…")]`, never `#[allow]`.
   Clippy is a required status but NOT in
   the combos' `needs:`, so a lint error blocks merge without suppressing the platform
   matrix's build/test signal (it once rode the linux-day artifact job, where a pure lint
   failure killed the CLI artifact and with it every Linux-descended combo). `spelling` and
   `deny` sit the same way.
2. **CLI builds** — the `day` binary in release for 3 OSes × 2 arches; artifacts feed every
   later job (and the release lane). The Linux and Windows legs each run on hardware matching
   their arch (`ubuntu-24.04-arm` / `windows-11-arm` for aarch64, 2026-08); macOS x86_64 is
   the one remaining cross build, GitHub having retired its Intel runners. Every arch-matching
   leg runs the host-portable test suite first (`scripts/ci/host-test.sh`: the whole workspace
   minus the toolkit crates) — so a failing host test fails that leg
   before the release build spends anything, and every combo downstream of that binary skips.
   The script exists because a bare `cargo test` covers only `default-members`, the small
   quick-iteration set — which until 2026-08 silently left most of the workspace's tests
   (day-cli's and day-persistence's entire suites among them) out of CI.
   The tag lane skips the test step (the tagged commit was already validated on main). The leg whose arch matches its runner also runs
   `scripts/ci/scaffold-check.sh`, the only place CI exercises `day new app` end to end: it
   scaffolds a 21-locale project and lints it with `--strict --allow store-placeholder`, so every
   rule but the listing TODOs a human still has to write holds against a fresh project. It runs on
   all three OSes because the four locale surfaces (`resource/locales/`, the store listing's locale tables, Xcode's
   Xcode localizations, `website/site.toml`) are written through platform path handling. The project
   sits under `Day Project Root/`, a directory whose name contains a space, so the build, pack,
   rebuild, and launch steps meet the path a user's own folder names produce (2026-09).
3. **Framework checks** — `toolkit (<backend>)` lints the showcase against one backend crate's
   feature and scaffolds a piece/part/app for it, also under a directory with a space in its name
   (the shared cargo target directory included, so build scripts see one too). That lint covers
   the app: Clippy checks workspace members only, and in the showcase's checkout the backend is
   a path dependency, compiled but not linted. So each backend job also runs
   `scripts/ci/toolkit-clippy.sh <backend>` in this workspace, which lints the backend crate,
   its platform crate, the tweaks and the facade under that backend's feature for the target
   the backend builds for (2026-11; until then no job ran Clippy on a backend crate). Feature unification is why it exists — a
   `--workspace` clippy would link several backends into one binary and trip the
   one-backend-per-binary guard ([§3](#3-crate-architecture)). It used to run INSIDE the
   per-combo jobs, which made every build job framework-shaped and unusable as an app pipeline;
   split out, it runs beside the build pipeline. The other framework check, the host-portable
   `cargo test`, rides the CLI builds' native-arch legs (phase 2). Two
   backends still lint from their own combo job, because that job already sets up the cross-target
   toolchain and a `toolkit` row would mean a second copy of it: arkui needs the OpenHarmony SDK,
   dom the wasm32 target plus a wasm-capable clang for persistence's bundled SQLite
   ([docs/web.md](docs/web.md)). The third framework check is **`conformance (<combo>)`**
   (2026-10, [docs/testing.md](docs/testing.md)): `apps/conformance`, the app that holds the
   built-in pieces' `#[day::test]` cases and those of the repository's own `pieces/` crates
   (never another repository's), its scaffold regenerated from this commit's template
   (`setup-command`), built against this commit by path and driven with
   this run's CLI through `dayapp.yml` on all nine targets (one phone profile per mobile OS);
   its Android emulator renders through `swangle_indirect` (`target-setup` sets
   `DAY_EMULATOR_GPU`), because the legacy translator the default `swiftshader_indirect`
   selects on Linux made that leg's emulator exit during the surface cases (2026-11-21);
   each leg uploads its screenshots tree, evidence and captures included, as
   `conformance-screenshots-<target>[-<slug>]`, and `conformance (results)` merges them into
   the one `conformance-results` artifact the website will read, after holding each leg's
   run-time capability answers against [coverage-matrix.md](docs/coverage-matrix.md) (a disagreement fails the
   job) and writing `verified-matrix.md` beside it (`scripts/ci/conformance-claims.py`). `dayapp.yml` prefixes its
   screenshot artifacts with the caller's `artifact-prefix` since 2026-10, which is what lets
   two calls of it share one run.
   Conformance discovery is declared once with `#[day::test]`: native targets keep `linkme`,
   while WASM uses `inventory` and exported descriptors. The web build's final linker driver
   captures rustc's required test exports before archive extraction/LTO and appends those
   independent expectations to the finished module. The DOM host installs that versioned
   manifest and runs constructors once before application startup. Both listing and execution
   fail closed on incomplete discovery, before filters or capability skips; stripped/missing
   metadata is an error. Test-suite apps can require provider packages in
   `[package.metadata.day.conformance].required-providers`, so dropping an entire dependency
   from rustc's graph also fails the web build. No per-test or per-module rosters remain.
   Other registries are unchanged. Bare Cargo WASM hosts must supply the audited manifest;
   `day build` and the bundled DOM shim do this automatically. Lifecycle, costs and limitations
   are in [testing.md](docs/testing.md#registration), with intentional-loss regression coverage
   in [conformance-registry.py](scripts/ci/conformance-registry.py).
4. **Per-combo jobs** (macOS: appkit/gtk/qt; Linux: gtk/qt headless; Windows: winui and the
   deprecated xaml; plus `ios-uikit`, `android-material`, `harmony-arkui` and `web-dom`): each installs that
   host's toolkit dependencies and runs the checks that need it — above all
   `scripts/ci/scaffold-check.sh`, which proves `day new` output still lints, builds, packs and
   rebuilds against this commit. The build comes before the pack on purpose: the pack then runs
   in a tree carrying everything a build stages under `build/`, and the rebuild packs a copy
   carrying none of it, so a pack that takes anything from a build's leftovers instead of
   staging it for itself fails the comparison (the iOS DayPieces catalog did, 2026-09, packed
   with its glyphs after a `day prepare` and without them from a fresh copy). Three of them (`toolkit`, `harmony-arkui`, `web-dom`) also check
   out daybrite/Day-Showcase, but only to lint a backend crate as the APP's dependency graph
   resolves it — a framework check that happens to need an app on disk, not an app test.
   The web job also runs the shipped JavaScript shim in Node VM fixtures for clipboard,
   routing, sharing, and sensor regressions. Each fixture supplies the browser globals used
   during module initialization, including `URLSearchParams` and `location` for debug logging.
   The readiness regression reports the gate's output when an earlier check prevents its test
   hook from running, so a naming failure is visible rather than hidden by a missing-file assertion.

   The shared app workflow builds on its first scripted launch, then uses `--skip-build` for
   subsequent scripts, including once-only scripts. Native scripts still launch separately to
   check cold starts and persisted state. This avoids repeating unchanged Cargo/Xcode builds
   and dSYM generation between scripts; CLIs without the reuse flag retain their previous behavior.

   > [!IMPORTANT]
   > **Changed 2026-09.** These jobs used to build, drive, capture and pack the showcase
   > themselves: nine hand-written copies of an app pipeline that `daybrite/actions`' `dayapp.yml`
   > already provides to every other Day app. Each change to the app pipeline had to be made in
   > both places and the two drifted anyway. The showcase legs are now ONE job — `showcase` — that
   > calls `dayapp.yml` like any app repository does, with two inputs that make it test *this*
   > commit: `day-source: artifact` takes the CLI from this run's own `day-cli-*` artifacts, and a
   > `setup-command` clones the app and runs `day patch --local` so its day dependencies resolve
   > to this checkout rather than to whatever is published (with `--main` since 2026-10-25, so the
   > external pieces it uses come from the head of their own repositories). `ci.yml` lost 720 lines.
   >
   > What that buys beyond deduplication: the app pipeline's device matrix. `ios-devices`,
   > `android-devices` and `harmony-devices` take one line per device (a phone and a landscape
   > tablet by default on all three; on HarmonyOS a device is a panel size of the one Oniro
   > image, since the guest draws at whatever QEMU is told), each with its own `os`, and a row marked
   > `optional=true` reports without failing the run — which is how the showcase is probed against
   > the Android API level it claims to support (24) as well as the newest emulator the image
   > ships. The OS joins the capture slug automatically, so a floor row and a current row on the
   > same device keep separate artifacts and gallery columns.
   >
   > iOS has no floor row: a runner carries only the simulator runtimes its Xcode ships, and Apple
   > does not serve older ones back. Against Xcode 27, `xcodebuild -downloadPlatform iOS
   > -buildVersion <v>` refuses 16.4, 17.0, 17.5 and 18.0 alike. Xcode 27 can RUN an iOS 16
   > simulator, so the coverage is available by provisioning that runtime onto the runner image
   > once — not by downloading it per run.

   The `showcase` job is branch/PR only and packs at the dev tier: releasing and signing the
   showcase is its own repository's business ([§20.2](#202-release-signing-isolation)). It does not
   publish the web dist either — the app deploys its own web build to
   daybrite.github.io/Day-Showcase from its own repository, and daybrite.dev links there.
5. **Release lane** (semver tags) — publishability checks, tag-vs-version check, GitHub release
   with the six CLI binaries and the installers, and crates.io Trusted Publishing of every
   workspace member ([§1](#1-glossary-and-naming)). The `release` job runs
   `cargo publish --workspace --dry-run --no-verify` on Linux, and the `publishable` job runs
   `cargo package --workspace` on macOS, the one host where every member compiles, so each crate
   is built from the archive crates.io would serve; both run on every push. Archive verification
   uses Cargo's network retry budget of five retries and a 60-second HTTP timeout to tolerate
   transient registry download stalls. Compilation and verification failures still fail the job.
   The `publish` job
   uploads through daybrite/actions' `publish-crates` action (the one external pieces and parts
   publish through too), one crate at a time in dependency order, because crates.io takes 30 new
   versions at once and then one a minute; it runs in batches of at most 25 uploads, each with a
   fresh 30-minute token, and skips versions already published, so a re-run finishes a release. It ships the CLI and nothing else: signing, notarizing and
   store distribution of an app all belong to that app's repository, through daybrite/actions
   ([§20.2](#202-release-signing-isolation), [docs/store.md](docs/store.md)). The website's `/showcase/` page
   therefore links the release assets of `daybrite/Day-Showcase` over the API
   (`website/scripts/assemble-downloads.mjs`) rather than serving anything this run built.
   Downloads of system packages are retried as well. Every Linux install goes through `apt-install.sh`
   (`scripts/ci/apt-install.sh` here, and its twin in daybrite/actions' `setup-day-deps`), which
   repeats `apt-get update` and `install` up to four times with a growing pause: a mirror outage
   lasts a minute or two, longer than apt's own immediate retries. The shared action also keeps the
   package archives in a cache that falls back to the previous runner image's entry, so a new
   image does not mean a full download. On Android, `day build` starts Gradle again (three
   attempts) when a repository answers 429 or 5xx or drops the connection.

6. **The website is its own lane** (the `website` and `website-deploy` jobs of `ci.yml`, 2026-10) —
   daybrite.dev builds and deploys beside everything above and depends on none of it. It was the
   last two jobs of `ci.yml` gated on nine platform legs so it could download their
   `screenshots-<combo>` artifacts (a docs typo cost an hour behind an Android emulator), then its
   own `website.yml` (2026-09), then folded back as ungated jobs so one workflow carries every
   check. Before building the site, CI compiles the authored documentation recipes and priority
   excerpts against the checkout. Recipes must match rustfmt; excerpt fixtures supply the
   surrounding variables and generated message catalog, and must follow changes to the guide's
   code blocks. API-reference coverage then checks callable mentions outside fenced examples.
   `check-cargo-configs.py` runs before the website build and in the local readiness gate. It
   rejects generated `day patch` configurations and absolute dependency overrides in tracked
   or unignored Cargo configuration files. Ignored local overrides remain available for local
   development; the website-controls app uses its manifest's repository-relative dependencies
   in CI. Regression fixtures cover Unix and Windows paths, portable configuration, and the
   difference between an ignored override and one already tracked by Git.
   The gallery is now assembled from the machine-readable index each Day app's
   OWN site publishes (`day screenshot index`, [§14.7](#147-screenshot-metadata-and-the-gallery-index)),
   which carries every capture's absolute URL, shot id, localized title and caption, source path,
   platform-toolkit, device, theme, locale and pixel size. A site publishes two, one per build
   channel: the newest branch build's at `<host>/main/gallery/gallery.json`, which the gallery
   reads first, and the newest release's at `<host>/gallery/gallery.json`, which it reads first once
   `preferReleaseScreenshots` in `website/gallery.config.mjs` is on (2026-09-13). The other is the
   fallback, and so is any index whose first capture URL does not resolve. daybrite.dev links those
   hosted images: one copy of the bytes, owned by the app that captured them, and `/gallery/<App>/`
   for each of Day-Showcase, Day-Rise, Day-Skies, Day-Trader, Day-News, Day-Sketch, Day-Tunes and
   Games-Fair under a hub at `/gallery/`.
   Day Travel can also use a pinned public release bundle (`screenshotRelease` in that config).
   `release-gallery.mjs` verifies its SHA-256, extracts only indexed regular PNGs with matching
   checksums/dimensions, and creates cached lossless WebP renditions under generated
   `public/gallery-media`. This supports a release whose project Pages site is not deployed.
   The repository README shows framed Day-Rise screenshots, and a README can carry no CSS, so
   those are files at `media.daybrite.cloud/readme/day-rise/<tag>/`.
   `website/scripts/readme-shots.mjs` renders them by photographing the shells on the Day-Rise
   gallery page in a headless browser, and each set is uploaded by hand into a new folder.
   The landing page's `LocaleExplorer.astro` consumes the same assembled app entry: desktops
   use `overview`, while phones require exact-locale/theme `top` and `bottom` pairs. Hover,
   tap, and keyboard selections retain the other dimensions; decoded images and their opaque
   backgrounds fade together over 480 ms, with reduced-motion support. Screenshot appearance
   follows the site’s resolved `data-theme`, including saved and system preferences; the
   explorer has no separate theme picker. Phone screenshots appear without bezels. Shared
   `DeviceShell.astro` templates frame content-only desktop captures; AppKit and WinUI keep
   their captured window chrome.
   Missing combinations
   are disabled; image failures keep the last complete view and restore its controls.
   The landing carousel selects reviewed app/screen/toolkit combinations in `website/hero.config.mjs`
   from that same gallery manifest, including locally materialized release images. Generated WebP
   files carry the app label and gallery-row URL; each image and selection dash links to its app.
   Captures containing window chrome bypass the decorative desktop shell. The cache key covers
   the selection and source URLs. Dark mode rotates only verified dark captures, with no light
   fallback. Theme variants retain their own dimensions; the client decodes the new images before
   switching and preserves the current app when available in both themes.
   Adding an app is one entry in `website/gallery.config.mjs`; its rows, columns, themes and
   languages come from its index, so a newly captured screen appears with no change here. An
   unreachable app site falls back to the cached copy of its last index and says so on the page.
   A run that deploys builds with `DAY_REQUIRE_SHOWCASE` set and fails rather than finish without
   the Showcase's gallery or a front-page carousel screenshot (2026-09-14). The 2026-09-13 deploy
   rendered both empty while the Showcase's site served no usable index; the last good deploy now
   stays live instead. Deployment and `DAY_REQUIRE_SHOWCASE` are enabled only for non-PR
   runs on `main` in `daybrite/day`, matching the Pages environment's branch policy;
   forks, pull requests, and manual runs on other branches still build and linkcheck the site but
   never enter the Pages deployment job.
   The lane runs on every push and pull request with the rest of `ci.yml`, and alone on the
   website-only triggers: a `gallery-published` `repository_dispatch` an app's CI
   can send, and a `workflow_dispatch` with `website-only` checked (each root framework job carries
   the gate; Actions has no workflow-level `if`). The daily schedule (now 22:00 Eastern) was a
   website-only trigger until 2026-10; it now runs the complete workflow on `main`, so a
   runner-image, toolchain, emulator or dependency change surfaces on a day with no push. The site publishes no API
   reference (changed 2026-10-27; it hosted a rustdoc bundle at `/api/` until then): every API
   link goes to docs.rs. After the Astro build the job builds rustdoc the way docs.rs does
   (`scripts/build-api-docs.sh`: docs.rs's default target, each crate's
   `[package.metadata.docs.rs]` features, `DOCS_RS=1`, into `target/api-check/`), never uploads
   it, and checks every API link against it. The rendered-page audit checks metadata, headings,
   image descriptions, and sitemap coverage.
   Documentation sidebars use local Material Symbols Outlined SVGs, mapped by canonical route
   and reference-group ID in `website/src/data/sidebar-icons.json`. The shared `SidebarIcon`
   component renders decorative CSS masks in the link's current color for both themes.
   Sidebar labels stay on one line with ellipses; icons and disclosure chevrons are vertically
   centered. Full labels remain available through hover titles and accessible link text.
   `docs:architecture` checks complete navigation coverage, unique symbols and geometry, and
   the vendored assets' pinned upstream hashes and license. The browser needs no icon font or
   third-party icon requests; provenance lives beside the SVGs in `website/public/icons/docs/`.
   Reference guides link API names to their docs.rs item pages and anchors
   (`https://docs.rs/<package>/latest/<library>/…`, the same form external crates use), and
   `npm run docs:api` checks them locally. The checking build documents this checkout, so a link
   to an API added since the last release passes and resolves on docs.rs with the next release;
   a link it cannot find (a typo, or an item behind a platform or feature docs.rs does not build)
   fails. The manifest (`website/src/data/api-crates.json`) lists the portable pieces, parts,
   model, build, and toolchain crates the guides use; the umbrella documents
   `mock,model,settings,text-editor,swiftui,http-image,fs,permissions` and `day-pieces` its
   `model` feature, as their `[package.metadata.docs.rs]` tell docs.rs. Permission-name modules
   use `cfg(doc)` alongside their target gates to expose all documented platform constants
   without changing runtime availability. A presentation plugin adds a dashed underline to API
   links without extra label text. A separate AST-based coverage check runs after the checking
   build and rejects unlinked callable references against its names, with exact, reasoned
   exceptions for native/private/generated APIs, fields and retained proposals. It excludes
   fenced code and does not infer destinations from shared method names. Bare names still need
   editorial review. The checking build runs with a locked dependency graph and warnings denied,
   which makes it the does-rustdoc-still-build check on crate changes too; the separate
   `api-docs` job it replaced is gone. The `screenshots-<combo>` artifacts the platform legs
   upload stay, as each run's evidence of what its walkthrough rendered.

   Documentation authoring standards and unpublished templates live in `website/authoring/`;
   the published guides retain their canonical-source symlinks and route-catalog entries.
   `scripts/docs/` holds repeatable sample and rendered-output validators, which create fresh
   `.cache/docs/` sessions with copied lockfiles. The tutorial image/source check runs on every
   site build and dev-server startup for the captures retained on `/examples`.
   The landing page's live Rust example comes from `apps/website-controls`: a slider, editable
   stepper, progress bar, rectangle's hue, and Reset button share a 0–1 signal.
   The heading uses a Fluent percentage message; the editable stepper uses `NumberFormat::percent()`.
   The rectangle maps the signal to an HSL hue. A spacer separates the value label
   from the progress bar. The browser bridge forwards only appearance changes; numeric parsing
   lives in Day.
   The Astro live-demo integration
   builds this checkout's CLI with Cargo, compiles the app for web-dom, and extracts its actual
   root function for display beside an iframe. Source and output hashes permit cached builds
   for page-only edits. The iframe uses native `loading="lazy"` with browser-controlled fetch
   timing, applies same-origin appearance
   messages without resetting its state, and registers no service worker. Website CI installs
   the wasm target and runs browser input checks against the built site before publication.
   Neither CI nor the website depends on the
   archived overhaul workspace. The [documentation migration record](docs/history/documentation-overhaul.md)
   preserves the accepted content structure and review limits.

CI knowledge banked in the workflows from day one: JDK pinning, rustup toolchains for
cross-std, `--locked` everywhere, emulator boot polling, screenshot content validation
(`scripts/ci/validate-screenshots.sh`), and the freedesktop icon-size rules flatpak's
`appstreamcli` enforces.

### §20.2 Release signing isolation

> [!NOTE]
> **Moved 2026-08.** This model now lives in daybrite/actions' `dayapp.yml` as the
> `sign-macos` job, so every Day app gets it rather than only the showcase — which is itself an app
> repository now (daybrite/Day-Showcase). day's own release publishes the CLI: six binaries, the
> installers and the Homebrew formula, none of which touch a Developer ID. The five properties
> below are the contract that job keeps; they were written here first and are unchanged.

> [!IMPORTANT]
> **Status: shipped.** Supersedes the original arrangement, in which the macOS combo job held the
> Developer ID certificate and the notary key as repository secrets gated by an inline
> `startsWith(github.ref, 'refs/tags/')` test.

The macOS Developer ID identity and the App Store Connect notary key are reachable from exactly
one job, `notarize`, and from nothing else in any workflow. The rule it enforces: **the code that
builds the app and the credentials that sign it never occupy the same runner.**

`macos` builds and packs at the dev tier on every ref, tags included, then uploads the unsigned
`.app` as a `ditto -c -k` zip (`upload-artifact` preserves neither the executable bit nor symlinks,
and a bundle needs both to survive `codesign`; `ditto` keeps them, a plain `zip` drops the
symlinks). `notarize` expands it with `ditto -x -k` and re-runs the signing half of §16.5's macOS
lane — sign inside-out → `hdiutil`
→ sign the dmg → `notarytool` → `stapler`. Duplicating those stages in YAML is the cost of the
isolation, so a change to either copy updates the other.

What holds the boundary:

| Control | Effect |
| --- | --- |
| `environment: release-signing` | The six secrets are environment-scoped, so no other job in the run can read them, and the environment's deployment rule admits only `v*` tags. A required reviewer is available and deliberately NOT used: a tagged release signs and notarizes without waiting on a human, so the gate is the tag itself. |
| `github.event_name == 'push' && startsWith(github.ref, 'refs/tags/v')` | `workflow_dispatch` cannot aim the job at a chosen ref, and a bare `refs/tags/` prefix would have matched any tag. |
| No `actions/checkout` | The tagged commit's source never reaches the runner holding the keys. |
| Apple's tools only | Cargo and the `day` CLI never run here, so a compromised dependency gets no execution beside the credentials — its `build.rs` ran in a job with no secrets. |
| Ephemeral keychain | Created for the job, auto-locking, deleted in `always()`. |
| `permissions: contents: read` | The job cannot write to the repository or mint an OIDC token. |
| Identity pinned by SHA-1 | `codesign -s` takes the fingerprint read back out of the keychain, not a name. The team holds two Developer ID certificates with identical common names, so a name would be ambiguous — the job also asserts the keychain holds exactly one identity and that it is the expected one. |

The `release` job checks `needs.notarize.result` before publishing, because its `!cancelled()`
guard would otherwise let a failed notarization ship a release whose macOS package is simply
absent from the artifact glob.

Residual exposure, recorded rather than fixed here: `ios-uikit`, `android-material`, and
`harmony-arkui` still import their signing material into jobs that run repo code, and every
third-party action in the workflow floats on a tag rather than a commit SHA.

> [!NOTE]
> **Outcome 2026-09-28.** The first residual is closed: `dayapp.yml` signs the `.ipa`, the
> `.aab`/`.apk` and the `.hap` after the build too, in `sign` rows that check out no code and
> hold one platform's material each (§16.5 `day sign`), and every signer — those rows and
> `sign-macos` — runs on one gate: a release, the whole build matrix green, the material there.
> The token follows the keys: every job that runs repository code (preflight, the build legs,
> validate, the store jobs) declares `permissions: contents: read`, so a build script can neither
> push, edit a release nor mint an OIDC credential; the write grants a caller makes for release
> assets and Pages sit on the calling job and reach only `release`, `pages` and `website`, which
> declare nothing because a called job may narrow a caller's grant but never widen it. The
> floating action tags remain.

### §20.3 Reproducible-build verification

> [!NOTE]
> **Status: shipped, partial by design.** The payload tier is enforced; the container tier reports
> but does not fail. Nothing in the tree sets `SOURCE_DATE_EPOCH` yet. The six `<combo>-validate`
> follow-up jobs this section describes were replaced (2026-08) by a scaffold rebuild check inside
> each packing platform job: `scripts/ci/scaffold-check.sh` scaffolds a fresh 21-locale app, builds
> and packs it, and verifies it with `day rebuild --from-dir --strict` on the same runner — the desktop
> combos then launch the rebuilt copy. Stage 1's install-and-launch of the shipped showcase
> artifact retired with those jobs — except on Linux, where the packing job still installs the
> `.flatpak` and RUNS the `.appimage` under xvfb (2026-08). The AppImage's claim is that it works
> on a machine with nothing installed, and the only check for that is executing it: a GTK or Qt
> module the bundling failed to carry crashes on launch and nowhere earlier. A rebuild check
> compares normalized bytes; it cannot notice a missing loader.

The user-facing version of this section is `website/src/content/docs/reproducible-builds.md`,
which carries the per-platform caveats and the manual verification recipe; keep the two in step.

**What is guaranteed.** A rebuild is not promised to be byte-identical to the artifact it verifies.
It is promised to be identical **after normalization** — once the parts that describe the machine
and the moment, rather than the compiled program, are removed. `normalize()` in `rebuild.rs` is
where that line is drawn, and for Mach-O it removes three things: the code signature (computed over
the bytes below it, and carrying the packager's identity and clock), the `LC_UUID` build id (unique
per link by design), and the debug map — the `N_OSO` stabs, in which the linker records an absolute
path to every object file it consumed. For ELF it removes one: the `NT_GNU_BUILD_ID` note. lld
computes that id as a hash of the whole file it links, symbol tables included, and the packager
(hvigor for `libs/`, AGP for `jniLibs/`) strips those tables before the library ships — so the id
fingerprints bytes the shipped file no longer carries, and two libraries whose every surviving
section matches still differ in it when a local symbol name did. It arrived with cargo-ohos, whose
link line passes `--build-id` where the SDK's clang wrapper never had (2026-10); the harmony-arkui
scaffold check failed on exactly that one section the first time it ran. Everything that decides
what the program does is left alone:
text and data, the symbol table proper, the load commands, the linked libraries. A change in any of
those still fails the check. Both external steps `normalize()` drives (`codesign
--remove-signature`, then `strip -S`) are checked: a tool that refuses ends the run with the reason
it gave, since a silent refusal leaves in place the exact bytes normalization exists to remove and
then reports them as a difference in the code.

**When it fails.** The verdict names the first difference, not only the file holding it. A text
member quotes the differing line. A compiled member reports how many bytes differ, the offset of
the first, and the Mach-O region that offset falls in (`__TEXT,__text`, `__LINKEDIT symbol table`,
a named load command, a slice of a fat binary), and answers a length mismatch as such. An ELF
library (Android, Linux) is compared section by section instead and reports every section whose
bytes differ, with both sizes where those changed: in ELF a length change moves the section header
table, so the first differing byte is always the header's `e_shoff` and names nothing. The Android
leg also uploads both libraries when its check fails. The runner is gone by
the time anyone reads its log, so the verdict has to carry the evidence with it.

Android's generated `day-app.properties` carries the absolute, Java-properties-escaped `ndkPath`
selected by Day (including `ANDROID_NDK_HOME` overrides). The shared Gradle plugin sets AGP's
`ndkPath` from it and `ndkVersion` from that installation's `source.properties` (also a tracked
configuration input), so cargo-ndk and packaging use the same installed toolchain; Android Studio
reads the same generated file, and changing it invalidates Gradle's configuration cache. Older
CLIs without that property keep AGP's default; an app's later `android {}` block can override it.
Without this handoff AGP can choose an absent default NDK and merely warn that it cannot strip
the library. The APK then contains local LLVM symbol names that can vary between directories,
producing `.symtab` / `.strtab` differences despite identical runtime sections. Release packaging
uses AGP's normal stripping, while the staged Rust `.so` retains its symbols. Rebuild comparison
still checks every ELF byte. `scripts/ci/check-android-symbols.py`, run by the scaffold check,
requires both APK and AAB libraries to omit `.symtab` and retain the runtime `.dynsym`, even when
two unstripped builds would happen to match.
This was exposed by GitHub's Ubuntu 24.04 image update from `20260927.320` to `20261004.327`:
the latter removed NDK `28.2.13676358`, AGP 9.4's default, while Day followed the runner's
`ANDROID_NDK_LATEST_HOME` to NDK 30. Runs on the older image continued to strip successfully.

The debug map is the reason this has to be a normalized comparison rather than a byte one. Those
paths reach into `SYMROOT`, into cargo's output, and into the build directory of any SwiftPM package
the app links, so the same commit built from two directories differs in both content and *length*.
`day build` passes `-oso_prefix` to shrink them to project-relative paths at link time (§16.5,
`mobile.rs`), which removes most of them, but it cannot reach the objects a SwiftPM package prelinks
with `ld -r` — Xcode gives that step neither `OTHER_LDFLAGS` nor `PRELINK_FLAGS`. Requiring byte
equality would therefore mean pinning the build directory, which is a weaker claim than the one
made here, not a stronger one.

Every platform-toolkit job that runs `day pack` has a follow-up `<combo>-validate` job, and it runs
two stages in order. **Stage 1 installs the shipped artifact and launches it** on a runner with
nothing else installed — the `.dmg` is mounted and dragged to `/Applications`, the `.flatpak` is
installed from the bundle, the `.apk` goes onto an emulator, the NSIS installer runs silently — and
the job stops there if the app does not survive ten seconds. An artifact that only runs on a machine
which already has the toolchain is broken for whoever downloads it. Two targets cannot be installed
on a runner at all: an `-sdk iphoneos` `.ipa` needs provisioned hardware, and a `.hap` needs the
Oniro emulator that makes the parent job the flakiest leg in the workflow. Both get structural
validation instead, and say so rather than implying a launch. The Android leg's install-and-launch
check is `scripts/ci/validate-apk.sh`: the emulator action runs each line of its `script` input as
a separate `sh -c`, so a check that needs shell state has to be a file it invokes rather than a
block it inlines.

**Stage 2 checks reproducibility**, and only runs once stage 1 passes. The whole stage is one
command, `day rebuild --strict <artifact>` (§20.4): it reads the SBOM and `.buildinfo` shipped
beside the artifact, gates on the recorded tool versions, clones the recorded commit into a scratch
directory, packs it again, and compares. The SBOM records WHICH project in that repository was
packed (`day:project`, from `git rev-parse --show-prefix`) — this one holds three apps plus the
scaffold templates, and a rebuild that searched for a `Day.toml` would pack whichever the directory
walk reached first. The scratch directory is at a different absolute path than
the parent job built in, which is the point — `day pack` hardcodes its output under
`<project-root>/build/day/dist` and `find_project` canonicalizes that root, so the second build
genuinely drives every downstream tool from a different prefix, and a source path baked into a
binary surfaces as a mismatch rather than hiding.

Both stages rest on the packing job having built from a **pristine checkout**: `day rebuild` refuses
an artifact whose SBOM records a dirty tree, since a commit cannot describe a tree that has extra
files in it — and on GitHub Actions the workspace IS the checkout, so anything a job downloads into
it (the `day` CLI artifact, once) counts. Downloads go to `$RUNNER_TEMP`, and
`scripts/ci/assert-pristine.sh` runs immediately before every `day pack` so a stray path names
itself there rather than surfacing a job later as an artifact nothing can rebuild.

Stage 2 needs no checkout of its own; only `android-material-validate` still checks the repo out, because
its stage 1 runs `scripts/ci/validate-apk.sh` on the emulator. Each job names the container it
verifies (`*.dmg`, `*.ipa`, `*.flatpak`, `*.appimage`, `*.apk`, `*.msix`, `*.hap`) rather than globbing the dist
directory: the Windows targets also ship a self-extracting `-setup.exe` that nothing here can open, and
`android-material` also ships an `.aab`.

Two build inputs are recorded and replayed, because their defaults depend on the machine rather
than the commit: `DAY_ANDROID_ABI` and `DAY_OHOS_ARCH` fall back to "whatever device is attached,
else a fixed default", so a rebuild on a runner with nothing plugged in packs one ABI where the
shipping job packed two, and the two artifacts differ structurally for a reason no verdict could
explain. The buildinfo records what the build resolved; `day rebuild` re-applies it.

The payload tier has a second route for containers the verifying host cannot open — an
`.appimage` is an ELF with a squashfs appended, a `.flatpak` is
an OSTree bundle whose import wants privileges a CI runner does not have, and a `.msix` needs a
working `unzip`. For those, `day pack` records the sha256 of every staged payload file (the compiled
code as the build wrote it, before packaging) and `day rebuild` hashes what it staged and compares.
Debian's `.buildinfo` has always done exactly this, and it is what turns "not checked" into a
verdict for those two targets.

`day rebuild` grades the result in two tiers:

| Tier | What it compares | On mismatch |
| --- | --- | --- |
| payload | the compiled code — Mach-O / ELF / PE / `.so` — extracted from whatever container ships it | **fails the job** |
| container | the shipped file itself (`.dmg`, `.ipa`, `.apk`, `.aab`, `.hap`, `.msix`, `.flatpak`, `.appimage`, `-setup.exe`) | warns |

The payload tier excludes signature material, matched by path component: `AppxSignature.p7x`, the
`AppxMetadata/CodeIntegrity.cat` catalog, anything under `_CodeSignature/`,
`embedded.mobileprovision`, and jar signature files under `META-INF/`. CI signs Windows packages
with a certificate generated per run, so those bytes differ on every pack while every compiled byte
is identical — counting them as payload differences held windows-xaml red for the one cause this
section already classes as advisory. Excluded files are named in the output, never dropped
silently.

It also excludes the CONTAINER INDEX — `AppxBlockMap.xml` and `[Content_Types].xml`, which
`makeappx` writes from its own walk of the staging directory and which record member sizes,
local-file-header sizes, per-block hashes and the extensions present. They describe the ZIP, not
the app, and two packs of a byte-identical payload have produced differing ones. Excluding them
cannot mask a payload change: every file they index is compared directly, and a member appearing or
disappearing is caught first as "different sets of files". The output names the category
(`signature` / `container index`) beside each excluded file, and a member that still differs is
reported with its first differing line, since the reader usually cannot open the package.

`--strict` adds a third outcome: a payload that could not be compared at all — a container this
host has no extractor for — fails rather than reporting "not checked". CI passes it because a green
run
that never opened the artifact is a false pass, and this check has produced two of those before.

The split reflects what was measured, not a preference. On `macos-appkit` the compiled executable
is byte-identical across build directories once two things are normalized away: the Mach-O
`LC_UUID`, which Apple's linker derives from the object-file paths, and the ad-hoc signature that
covers it (`zero_macho_uuid` in `rebuild.rs`, ported from and validated against the shell checker
it replaced, `scripts/ci/macho-normalize.py`, last present at 07dc6ac). The `.dmg` around it
differs on *every* build, even in the same directory, because `hdiutil` stamps mtimes. That
was originally true of every container
— `ditto -c -k`, Gradle's zip writer, `flatpak-builder`'s ostree commit, `makeappx`, `makensis` —
and failing on it would have made the check permanently red. Those clocks are normalized now (see
the table below), so a container mismatch today means a linker build-id or a signature, neither of
which a build controls. It stays advisory for that reason rather than the original one.

`ios-uikit` needed a real fix to reach that bar, and it is the reason `REPRODUCIBLE_BUILD_SETTINGS`
exists in `pack/ios.rs`. Xcode is the only linker in the matrix that writes a **debug map** into the
product: one `N_OSO` stab per object file, each holding that `.o`'s absolute path under `SYMROOT`,
which derives from the project root. The showcase app carried 267 of them, so the same commit built
in two directories produced two different binaries — the first failure this check caught. Passing
`DEPLOYMENT_POSTPROCESSING=YES STRIP_INSTALLED_PRODUCT=YES STRIP_STYLE=debugging` strips the debug
map; Xcode runs `dsymutil` before `strip`, so the `.dSYM` still appears and symbolication is
unaffected, `STRIP_STYLE=debugging` keeps the symbol table so in-process backtraces still resolve,
and the binary loses ~17% of its size. What remains is the same 16-byte `LC_UUID` as on macOS.
`day build` (the simulator/dev lane in `mobile.rs`) is deliberately untouched — stripping a
debug build would be a poor trade.

Exit codes: `0` both tiers match, `10` code matches and packaging does not, `1` the code itself
differs, `2` the two builds produced different file lists. On any mismatch the job installs
diffoscope and attaches its HTML and text reports as `repro-report-<combo>`.

These run on pushes to `main` only. Tags are excluded because release signing embeds a wall-clock
TSA timestamp, which makes a signed artifact non-reproducible by construction; giving the repro
jobs signing secrets so they could match would reopen exactly the exposure
[§20.2](#202-release-signing-isolation) closes.

**A check that cannot answer must not report success.** Two false passes shipped in the first
version of this and are worth recording, because both made the job look green while verifying
nothing:

- The payload verdict came from `diff -rq`. `harmony-arkui` puts the OpenHarmony SDK toolchains on
  `PATH`, and they ship a `diff` that rejects GNU options *and exits 0* — so every payload
  comparison passed unconditionally. Nothing decides a verdict with `diff(1)` now; `cmp` does, and
  the script prepends `/usr/bin:/bin` so a vendored SDK cannot shadow coreutils again.
- A format with no payload extractor was reported as "code reproducible" on the strength of a
  comparison that never ran. Unopenable now means **UNVERIFIED, and unverified fails.**

That second rule is why the `linux` job uploads `stage/bin/` as `showcase-payload-<combo>`. A
`.flatpak` is an OSTree bundle no ordinary archiver can open, so `flatpak.rs`'s pre-bundle ELF is
what `linux-validate` compares — the same shape as macOS handing over its `.app`. The bundle itself is
not byte-compared, and the job says so rather than implying coverage it doesn't have.

It is also why `windows-xaml` blocked on its NSIS `-setup.exe` until an extractor existed: the
`.msix` beside it opened as a zip and verified, but the installer did not, and one unopenable
artifact is enough to make the whole combo UNVERIFIED. 7-Zip reads the NSIS format (and is
preinstalled on the Windows runners), so `extract_payload` shells out to it — skipping
`$PLUGINSDIR` and the generated `uninst.exe`, which are NSIS's own furniture rather than day's
output and are rebuilt per pack. Comparing those would have graded makensis's determinism instead
of day's, and turned an advisory container diff into a spurious hard failure.

**What the first enforcing run found.** Five combos failed, and only two were about compiled code:

- `windows-xaml` — 24 bytes, all of them the PE `TimeDateStamp` and its copy in the debug
  directory, differing by exactly the gap between the two jobs. `ops.rs` now passes
  `-Clink-arg=/Brepro`, which substitutes a hash of the input for the wall clock; the `.exe`
  inside the `.msix` stopped differing on the next run. What remained was the NSIS `-setup.exe`,
  a self-extracting installer no comparator here can open — so the job uploads
  `build/day/pack/windows-payload/` (staged before either container is built, and the input to
  both) and compares that, the same shape as macOS's `.app` and Linux's `stage/bin`.
- `harmony-arkui` — not a codegen difference at all: the two `.hap`s carried *different
  architectures*. `ohos_build_arches()` probed connected devices before consulting
  `DAY_OHOS_ARCH`, so a pack run alongside the x86_64 emulator shipped x86_64 while the same
  commit packed elsewhere shipped arm64 — and `entry/libs/<abi>/` was never cleared, so a stale
  arch could ride along. The override now wins, and the libs tree is cleared before staging. A
  distribution pack must not change shape because a device was attached.
- `ios-uikit` — after removing the UUID and debug map, two rebuilds still differed in 201
  Objective-C selector stubs. The linker had emitted two global offset table entries for
  `_objc_msgSend` and assigned them differently between builds. Xcode compiles Objective-C and
  Swift sources with `-fno-objc-msgsend-selector-stubs`. Objects supplied by Cargo and binary
  dependencies can still contain selector calls. Device archives and unsigned IPAs use the same
  `-objc_stubs_small` final-link setting as `day build`, so those calls share the ordinary
  `_objc_msgSend` stub. The iOS scaffold check verifies that the packaged executable has one
  binding for that symbol in its global offset table, then rebuilds it in a second directory.
- `linux-gtk` / `linux-qt` — two symbols differ only in their `.llvm.<moduleId>` suffix, which
  cascades into `NT_GNU_BUILD_ID` and a two-byte `.strtab` change.

**The Linux cause was ThinLTO symbol promotion**, and finding it took a diagnostic rather than a
guess. A first round of reasoning rejected path-dependence outright — the real showcase built
byte-identical across two directories on this machine (same sha256), identical across `-j1` and
`-j8`, and Android's `.so` and macOS's Mach-O both passed in CI with the same rustc, runner image,
and system libraries. That reasoning was wrong, and only a second build *at a third path on the same
runner* showed it: two builds one machine apart still differed.

What differed was narrow. The machine code was identical — same addresses, same sizes — and so were
the crate disambiguators and CGU names. The whole delta was the `.llvm.<hash>` suffix on two
promoted symbols, plus what that drags along: the GNU build-id, and four bytes of `.strtab`.

ThinLTO makes an internal symbol external so it can be inlined across modules, and renames it with
that suffix to avoid collisions. **What feeds the hash is not established here** — upstream reports
attribute it to different inputs in different cases (rust-lang/rust#129080 is the standing list, and
the rustdoc case traced to PGO rather than to paths) — so what follows is a fix for a measured
symptom, not for a diagnosed root cause. `[profile.release] lto = "fat"` merges everything into one
module, so no cross-module promotion happens and the suffix is never emitted: measured on the real
app, 53 occurrences down to zero, and `linux-gtk`/`linux-qt` went green on the next CI run. Cargo's
`trim-paths`, the more targeted candidate, is **still unstable as of Cargo 1.97** and unusable from a
stable toolchain. `codegen-units = 1`, already set, is the documented half of this. Fat LTO costs
roughly 40% more link time and produced a binary ~9% smaller.

A temporary second build at a third path on the same runner carried `linux-validate` and
`ios-uikit-validate` through this. It paid for itself twice — proving Linux really was path-dependent
when a first round of reasoning said otherwise, and then showing iOS was not — and has been removed
now that every combo is green. Worth rebuilding if a platform ever regresses: varying the directory
alone is what separates "depends on its path" from "the two runners disagreed".

`notarize` and `macos-appkit-validate` both `needs: [macos]`, which waits on the WHOLE matrix — so an
unrelated leg failing (macos-gtk's walkthrough, in the run that surfaced this) silently SKIPPED
them. Both now carry `!cancelled()`, so a sibling's failure cannot quietly cancel a release
signing; if the appkit leg itself fails they fail at download-artifact instead, which is honest.

`ZERO_AR_DATE=1` rides on every cargo and xcodebuild invocation (`ops::apply_determinism`).
`libtool` and `ld64` otherwise write file modification times into static archives and into the debug
map's `OSO` entries. It is set in the CLI rather than in CI so local packs are deterministic too —
reproducibility that only holds on the build farm is not worth much. It is preventive here: the
`OSO` entries are already gone via `STRIP_STYLE=debugging`, so what it still protects is the
intermediate `.a` archives and any future config that keeps a debug map.

**The container tier is closed for `ios-uikit`.** `ditto -c -k` copies each entry's modification
time into the ZIP — both the DOS field and the `UX` extra field — and has no flag to suppress it, so
two packs differed by exactly the wall-clock gap between them. `pack/ios.rs::normalize_mtimes` walks
the staging tree and stamps every entry before archiving, deepest first so a directory is stamped
after its contents. The timestamp is `SOURCE_DATE_EPOCH` when set, else 2020-01-01T00:00:00Z — not
the Unix epoch, because ZIP's DOS field cannot encode anything before 1980 and an out-of-range value
would be clamped back into variance. Measured: two clean packs now produce a byte-identical `.ipa`.

The walk is plain `read_dir` rather than `walkdir` — this is a tree Day just created, so a general
walker's loop detection and ordering guarantees would be unused weight. The stamping is two
system calls the CLI makes itself (`pack/mod.rs::set_entry_times`), because a plain `File::set_times`
cannot do it: opening an entry follows a symlink, and on Windows a directory cannot be opened at all
without `FILE_FLAG_BACKUP_SEMANTICS`. On Unix it is `utimensat` with `AT_SYMLINK_NOFOLLOW`; on
Windows it opens the entry with that flag and `FILE_FLAG_OPEN_REPARSE_POINT`, then calls
`File::set_times`. Keeping this in Rust rather than shelling out to `find`/`touch` also means it
ports to the Windows and Android containers when their turn comes.

The same normalization is applied wherever a container tool reads the clock, via two shared helpers
in `pack/mod.rs`. Which one applies depends on whether Day stages the tree the archiver reads:

| Container | Lever |
| --- | --- |
| `.ipa`, `.msix`, `-setup.exe` | `normalize_mtimes` on the staging tree before archiving. The Windows two share one payload dir, so it is stamped once in `msix::stage_payload`. |
| `.hap` | `normalize_zip_mtimes` — hvigor emits the zip itself, so the finished archive is patched instead. |
| `.apk` / `.aab` | Gradle's own `isPreserveFileTimestamps = false` + `isReproducibleFileOrder = true`, in the app template and the showcase project. |
| `-setup.exe` | `SetDateSave off` in the generated `.nsi`; the `/SOLID lzma` compressor was already deterministic. |
| `.flatpak` | `SOURCE_DATE_EPOCH`, honored by flatpak-builder 1.3.1+. `ops::apply_determinism` now EXPORTS the resolved epoch to every child, so one clock governs the whole pack rather than each tool inventing its own. |

`normalize_zip_mtimes` rewrites the DOS date/time words in both the local headers and the central
directory, and the Unix times inside the `0x5455` extended-timestamp and `0x000a` NTFS extra fields
— the DOS words alone are not enough, because `unzip` and diffoscope both prefer the extra field and
will keep reporting the old date. Entry offsets and compressed data are untouched, so the rewrite
cannot invalidate an archive.

**Ordering matters: normalize before signing, never after.** A `.hap` signature covers the local
headers, so patching timestamps afterwards would invalidate it — the release path normalizes the
unsigned hap and then signs, and the dev path (already hvigor-signed) is deliberately left alone.

**What signing costs.** Two containers cannot be byte-reproducible however much is normalized, and
it is worth being explicit about why rather than chasing them. A signed `.hap` carries an
`SHA256withECDSA` signature, and ECDSA picks a random `k` per signature — measured, the residual
13405-byte difference between two haps of byte-identical content is entirely the signing block. The
released `.dmg` is stapled, and `xcrun stapler staple` writes an Apple-issued notarization ticket
into it. For both, the payload tier is the real guarantee.

`.dmg` is left advisory by choice. Measured: two DMGs from identical, mtime-normalized input differ
by 628 bytes uncompressed under APFS — UUIDs plus a Fletcher-64 checksum on every block — or 151
bytes under `-fs HFS+`, split across GPT GUIDs and their CRC32s, the volume header's dates and
`finderInfo` UUID, and per-file creation dates in the catalog B-tree (`hdiutil` stamps copy time as
birthtime, so normalizing the source does not reach them). UDZO then amplifies any of that to the
whole file, because a ten-byte shift in compressed length moves every subsequent chunk. Closing it
means forcing HFS+ and rewriting three classes of field in the uncompressed image before
`hdiutil convert` — a few hundred lines of undocumented-format surgery, for an artifact that gets a
notarization ticket stapled into it anyway.

On Windows diffoscope also installs via pip without most of its comparators and degrades to a
binary diff.

### §20.4 Provenance: SBOM + buildinfo

> [!NOTE]
> **Status: shipped.** Both documents are generated on every `day pack` and `day rebuild` reads
> them. The artifact-prefixed sidecar naming below replaced a fixed-name scheme in 2026-08.

Two documents travel with every packaged artifact, and they answer different questions. The
**SBOM** describes what the app was built FROM — the resolved dependency graph, the repository,
the commit, and which project inside it (`day:project`, from `git rev-parse --show-prefix`).
It derives only from source, so it is identical on every machine, which is why `day pack` writes
it before the build and can stage it into the bundle. The **buildinfo** describes what the app
was built WITH — compiler, SDK and packaging-tool versions, the environment inputs that shaped
the package ([§20.3](#203-reproducible-build-verification)), and the sha256 of every staged
payload file. It is machine-specific by nature, so it is never embedded: doing so would make the
artifact differ whenever a tool version differed.

`[sbom]` in `Day.toml` ([§17.3](#173-daytoml)) picks the mode (`sidecar`, the default; `embed`,
for an app that shows its own license screen; `none`) and the formats (CycloneDX 1.5 and SPDX 2.3
JSON, both by default). The buildinfo is always a sidecar.

**Sidecars are named after the artifact they describe**, whole file name including the extension:

```text
day-showcase-macos-appkit.dmg
day-showcase-macos-appkit.dmg.buildinfo.json
day-showcase-macos-appkit.dmg.sbom-cdx.json
day-showcase-macos-appkit.dmg.sbom-spdx.json
```

A release directory merges every target's dist, so a fixed `day-sbom.cdx.json` there says nothing
about which download it belongs to — and a pack that emits both an `.apk` and an `.aab` needs one
set per artifact, not one per target. `day rebuild` resolves the sidecar by that exact name rather
than scanning the directory, which is what makes verifying a downloaded asset among six others
work. The EMBEDDED spelling stays fixed at `day-sbom.cdx.json` / `day-sbom.spdx.json`, since an
app looks its own document up by name at runtime.

The Linux targets additionally emit `<artifact>.buildinfo.deb822` — the same facts in Debian's
deb-buildinfo(5) format, which is what Debian's reproducibility tooling consumes. It does not take
Debian's `${source}_${version}_${arch}.buildinfo` filename: that convention means something inside
a Debian archive, and here the file ships as a release asset beside artifacts from six other
platforms.

### §20.5 Toolchain and dependency governance

> [!IMPORTANT]
> **Status: partially shipped.** The MSRV CI job and edition 2024 are real; `Cargo.lock` is
> committed. `rust-toolchain.toml` and `cargo-deny` were not adopted (kept here as intended
> future hardening).

---

# Part II — Historical record

> [!IMPORTANT]
> Everything from here to the appendices is the **completed plan**: the MVP definition, the
> milestones, the decision points, the risk register, and the adversarial-review record. It is
> kept verbatim (plus outcome notes) because it documents *why* the architecture is shaped the
> way it is — nothing in it is open work. For current status, Part I's section stamps are the
> truth.

## §21 MVP definition and milestone plan

> [!NOTE]
> **Outcome: achieved and exceeded.** Every acceptance item in [§21.1](#211-mvp-acceptance-verbatim-goal) passes today, and the
> M9+ roadmap items shipped too — lists, tabs, navigation, XAML launch parity, plus systems
> the plan never named (parts, tweaks, menus, dialogs, focus, gradients, OHOS, the agent
> tooling). The walkthrough grew from the planned 13 steps to 200+. The [§21.3](#213-performance-budget-asserted-in-ci-from-m5) performance
> budget was **not** wired into CI (no frame-time assertions exist); it remains an aspiration.
> The `day upgrade` in the M9+ row is the scaffold migrator, which is unbuilt and now planned as
> `day project migrate`; the shipped `day upgrade` updates the CLI ([§16.5](#165-subcommands)).

### §21.1 MVP acceptance (verbatim goal)

On the current macOS host: `day launch -t macos-appkit -t macos-gtk -t macos-qt -t ios-uikit -t
android-material` builds and launches the **showcase** app on all five targets; `day launch -t
ios-uikit --locale fr-FR --script scripts/walkthrough.yaml` runs the localized walkthrough,
passes its assertions, and produces screenshots; `day new` scaffolds a working project;
`day lint` reports fluent/a11y findings; `day pack -t macos-appkit` emits a `.dmg` and
`-t android-material` an `.apk`; canvas renders the gauge demo natively on all five; **the showcase
includes an registered native control (now in core `day-pieces`) on all five targets**
(pillar 4 is demonstrated, not deferred — DP-21). Showcase pieces: `column`, `row`, `label`,
`button`, `toggle`, `text_field`, `slider`, `canvas`, `when`, `each`, `scroll`, `spacer`,
`divider`, `image`, `combo_box` — with state, localization (en/fr + en-XA/ar-XB), a11y
annotations, and ids throughout.

### §21.2 Milestones (each lands green CI + tests; forward dependencies eliminated)

`MockToolkit::new_with_manual_clock` gives each test thread an initially empty timer queue.
`MockProbe::advance` delivers UI timers by deadline and registration order and requested frames
on a 60 Hz clock. The mock's queue owns virtual deadlines, so real elapsed time cannot release
a pending sleep. The default mock continues to serve sleeps synchronously.
See [testing](docs/testing.md#control-time-in-a-host-test).

| # | scope | acceptance |
|---|---|---|
| M0 | workspace bootstrap; `day-reactive` (scoped signals/memos/effects/bind/watch/Setter, fixpoint drain, batching); `day-geometry`; `day-spec` v0; `day-mock` | unit/property tests: graph semantics, disposal-during-drain, disposed-handle rules, `Signal: !Send` compile-fail, setter-after-dispose, reentrancy (synthetic echo), batching |
| M1 | `day-core`: build-once mounter, realized tree, layout engine (`column`/`row`/leaf protocol, measurement cache, RTL flip, boundary re-entry), event routing; `label`+`button`+`column`+`row`+`divider` on mock; `IntoText` compile-pass suite | e2e-on-mock: counter updates exactly-one-op per click **and bounded measure-call counts** (op-log golden tests — the fine-grained guarantee is a *test*); sibling-re-proposal relayout test |
| M2 | `day-toolkit-appkit` + desktop `launch()` + **default main menu** (Cmd+C/V/X/A via responder-chain selectors, Cmd+Q — NSTextField editing is broken without it); pieces: toggle/slider/text_field/spacer/scroll/when/each; styling core + `PerTarget`; `snapshot_window`; showcase v0 | manual + screenshot verification on host; **manual Japanese-IME smoke** |
| M3 | `day-toolkit-gtk`, `day-toolkit-qt` (host macOS; C++ shim per pane) incl. `snapshot_window`; **registered core control renderers (appkit/gtk/qt)**; showcase parity across 3 desktop toolkits | side-by-side screenshots; external piece renders on all 3 |
| M4 | CLI v0: `new`/`build`/`launch` (desktop targets), Day.toml + day-meta, templates, doctor-lite, JSON events (hello/log/result), cancellation | `day new app t && cd t && day launch` works |
| M5 | mobile: `day-toolkit-uikit` + ios scaffold (VC-hosted root, xcode-backend callback, sandboxing off) + simctl pipeline; `day-toolkit-material` + gradle scaffold (fragment-hosted root, DayRustBuildTask, configChanges) + adb pipeline; **assets/locales resource conveyance ([§18.1](#181-data-resources-lands-in-m5-with-the-scaffolds--fluent-m6-and-the-walkthrough-m7-depend-on-it))**; safe-area/keyboard insets ([§7.7](#77-safe-areas-insets-and-the-keyboard)); combobox uikit/android renderers | showcase on Simulator + emulator via `day launch`; wrapping-label reflow test; **manual keyboard + iOS IME smokes** |
| M6 | `day-localization-ui` (tr/locale signal/negotiation/ICU4X functions/en-XA/ar-XB), a11y props + lint v0, ids, per-target locale plumbing | live locale switch + relayout benchmark; VoiceOver smoke on appkit/uikit; **`a11y_audit` green on apple targets**; fr/de number-format conformance |
| M7 | dayscript: engine, rendezvous/transport, `day script`, screenshots, JUnit; `--locale`/`--script` on launch | walkthrough (showcase-v1, no gauge step yet) passes on all 5 targets locally |
| M8a | canvas: `Draw`/DrawOp/replay on all 5 (PangoCairo/CoreText/QPainter/minikin/DirectWrite text); gauge joins showcase + walkthrough screenshot step | gauge renders natively on all 5; mock display-list tests |
| M8b | `image` piece + [§18.2](#182-icons-and-images) icons pipeline (resvg pre-render, per-platform icon matrix) | image/icons on all 5 |
| M8c | `sign` v0 + `pack` (dmg / apk / zipped sim-.app); lint v1; site + CI complete | **MVP acceptance [§21.1](#211-mvp-acceptance-verbatim-goal)** |
| M9+ | list (native recycling), battery (first dayffi tier-2 proof), xaml launch parity, `day upgrade`, webview→lottie→richtext, grid/tabs/nav (native containers per resolved DP-23), `day daemon`, real-device iOS, web-html experiment | — |

Sequencing rationale: mock-first (M0–M1) makes the fine-grained-invalidation claim a regression
test before any native code exists; AppKit before GTK/Qt because objc2 is the fastest loop on the
host; CLI before mobile because mobile *is* orchestration; `snapshot_window` lands with each
backend's milestone (M2/M3/M5), never as a retrofit; assets land with the scaffolds (M5) because
Fluent (M6) and the walkthrough (M7) read packaged resources.

### §21.3 Performance budget (asserted in CI from M5)

- Cold start to first frame: **< 400 ms** on a mid-range Android emulator profile.
- 60 fps slider-drag and typing on all five MVP targets (manual verification + frame-time logging
  in debug HUD).
- Layout pass wall-time budget for the ~500-node showcase on day-mock (regression-tracked).
- Release binary size delta over a toolkit baseline app: tracked per target with a budget set at
  M5 (Rust dylib + Day is expected to be single-digit MB; the number is measured, not promised).

---

## §22 Decision points for review

> [!NOTE]
> **Outcome notes (2026-07):** every DP is closed by implementation. Where reality diverged
> from the recommendation: **DP-3/DP-4** — dayffi and its bindgen never happened; the C ABI
> was superseded by `[package.metadata.day.*]` + `Event::Custom{tag,num,text}` ([§15](#15-extensibility-pieces-parts-and-tweaks)). **DP-8**
> — the web experiment never ran; no web backend exists. **DP-9** — lists later shipped ([§10](#10-native-list-integration)).
> **DP-10** — doctor shipped; `clean`/`config` did not. **DP-22** — piece-internal
> scriptability was never needed; dayscript drives everything through Day ids. **DP-24** —
> option (A) with one change: kan-tools owns `day` on crates.io, so the umbrella is the package
> `day-app` with library `day`. Every name was reserved on 2026-10-25, and every workspace crate
> publishes from 0.6.1 ([§1](#1-glossary-and-naming)). **DP-25** — Android process-death
> restoration remains cold-restart, as accepted. The table is preserved as written.

Each had a recommendation. **DP-16 (row contract) and DP-23 (navigation) were resolved**
(owner-ratified 2026-07-01; resolutions folded into [§5.4](#54-keyed-collections-each)/[§10](#10-native-list-integration)). The rest resolved through
implementation as noted above.

| # | question | options | recommendation |
|---|---|---|---|
| DP-1 | ~~crates.io naming~~ | — | **superseded by DP-24** |
| DP-2 | style variation surface | `per_toolkit()` values + `style_on` (as specced) vs. only plain `match` | as specced ([§6.2](#62-per-target-variation-pertargett-values-no-macros)) |
| DP-3 | dayffi payloads | `DayValue` tagged union vs. serialized (JSON/postcard) | `DayValue`, with the JNI packed-frame exception ([§15.3](#153-dayffi-the-c-abi-superseded--never-built)) |
| DP-4 | `day bindgen` codegen for polyglot stubs | v1 hand-written conventions vs. generator in MVP | hand-written v1; generator M9+ |
| DP-5 | iOS/macOS project generation | built-in generation vs. external xcodegen/tuist dependency | derive Xcode 27+ JSON5 project.xcproj under build/day/xcode; explicit --persist-xcode-project for app-owned overrides; parse with ycode-project |
| DP-6 | Windows installer | `.msix` primary + `.msi` (WiX) optional vs. msi-only | msix primary, msi optional; note Azure Trusted Signing onboarding constraints (individual/org verification, subscription) affect who can sign — [§16.5](#165-subcommands)'s provider enum keeps alternatives open |
| DP-7 | bundling GTK/Qt into macOS/Windows apps for `pack` | support post-MVP vs. never (dev-only combos) | post-MVP support for qt (windeployqt/macdeployqt exist; **LGPL-3** obligations enforced by pack, [§16.5](#165-subcommands)); gtk (**LGPL-2.1+**, different obligations) stays dev-only until demand |
| DP-8 | web-html layout strategy | day-absolute-positioning (as specced) vs. hybrid with browser flow | start absolute + native `scroll`; evaluate hybrid in the experiment — *outcome (2026-07): `day-toolkit-dom` shipped exactly this hybrid ([§9](#9-the-eight-toolkits-and-the-extra-combinations), [docs/web.md](docs/web.md))* |
| DP-9 | `list` excluded from MVP | confirm | confirm (spec hooks reserved, [§10](#10-native-list-integration)) |
| DP-10 | extra subcommands `doctor`/`clean`/`config` | approve / reject | approve (five toolchains make doctor indispensable; config is where doctor's fixes land) |
| DP-11 | layout engine | own SwiftUI-model engine (as specced, now with measurement cache [§7.4](#74-incremental-relayout-and-the-measurement-cache)) vs. Taffy | own engine (native height-for-width measurement + proposal negotiation don't fit Taffy; hop/pane heritage de-risks it) |
| DP-12 | cross-thread signals | main-thread-only + `Setter`/`on_main` (as specced) vs. floem-style sync storage | main-thread-only v1 |
| DP-13 | dayscript event injection level | day-event synthesis (as specced) vs. native input synthesis | day-event v1; native injection as later additive step tier ([Appendix C](#appendix-c--dayscript-reference-v1)) |
| DP-14 | ~~YAML crate~~ | — | **resolved: `serde_norway`** wrapped in a shared `day_yaml` module ([§16.2](#162-crate-choices)) |
| DP-16 | ~~row contract unification~~ | — | **resolved (owner, 2026-07-01): unified.** `each` and `list` share the `ItemSlot<T>` contract ([§5.4](#54-keyed-collections-each), [§10.1](#101-api--the-shared-itemslot-contract-unified-with-each--dp-16-resolved)) — one row function serves both, same-key value changes propagate automatically (`each_diff` dropped as subsumed); validated on day-mock in M1–M2 |
| DP-17 | flush scheduling: when does the reactive drain run? | (A) synchronous fixpoint drain at batch end; layout in a coalesced posted callback (as specced [§3.3](#33-threading-model-and-the-turn-state-machine)); (B) always-posted flush (pane's literal model — simpler reentrancy, +1 turn latency on every event, fuzzier `wait_idle`) | **A** (already specced; this DP records the ratification) |
| DP-18 | reading a disposed signal in **release** builds | (A) panic (floem/pane precedent, fail-fast); (B) log-once + default via try-path (leptos's panic-on-read is a notorious production footgun) | **A**, paired with the `try_*` doctrine of [§4.3](#43-scopes-and-disposal) — silent defaults hide real bugs and the no-op-write rule already covers legitimate async races |
| DP-19 | Qt list recycling (QListView recycles delegate *paintings*, not live QWidget rows; `setIndexWidget` is unvirtualized) | (A) day-side emulated recycling: QAbstractScrollArea host + pooled cell QWidgets behind the same RowHost protocol, reported `Support::Emulated`; (B) painted `QStyledItemDelegate` fast path, rows restricted to text/icon/accessory | **A** default (preserves "any piece is a row"), B as a later optimization. **Outcome (2026-10):** neither as written — the host is a real `QListView` and the recycling is Day's bounded pool of viewport-child cells over it, reported `Native` ([§10](#10-native-list-integration)); B stays open as a painted fast path for widget-free rows |
| DP-20 | SwiftPM piece halves on cargo-driven targets (macos-appkit/gtk/qt have no Xcode project) | (A) `swift build` on `DayGeneratedPieces` + generated linker-args file into the cargo link (xcodebuild becomes ios-only); (B) promote macOS to a real Xcode project (kills the seconds-fast desktop loop) | **A** (already folded into [§16.5](#165-subcommands); needed for macos-gtk/qt regardless). **Outcome (2026-08):** both, in the end — macos-appkit gained the `platform/macos/` Xcode host project and is now dual-mode ([§16.5](#165-subcommands)), while A survives as the bare-cargo path (`DAY_MACOS_XCODE=0`, or no scaffold) and is still the only answer for macos-gtk/qt. The feared cost of B was real and is why the escape hatch exists: CI capture loops take the cargo path for speed. **Outcome (2026-08, later):** B alone — the bare-cargo macos-appkit path, its escape hatch, and the prepass were retired once every checkout carried the scaffold and CI proved the xcodebuild loop fast enough in practice; macos-appkit is single-mode ([§16.5](#165-subcommands)). macos-gtk/qt never used the prepass (the Swift halves are appkit-only), so nothing remains of A |
| DP-21 | extensibility (pillar 4) in the MVP | (A) tier-1 combobox joins MVP acceptance; battery/dayffi defer to M9; scaffolds ship the (empty) generated-aggregator attachment points from M5; (B) A + one thin tier-2 slice (battery, apple+android) in M8 to force dayffi real before templates ossify (~1 milestone-week); (C) confirm full M9+ deferral and say pillar 4 ships unproven | **A** (folded into [§21](#21-mvp-definition-and-milestone-plan)), with **B as stretch** if schedule allows |
| DP-22 | scriptability of tier-2/adopted-native piece *internals* (a ComboBox popup or WebView content is one opaque handle to the element index) | (A) optional `script_query`/`script_act` dayffi vtable entries + sub-element locator syntax (`stations-combo#item:3`) — additive, keeps pillar composition true; (B) scope the claim to root nodes + exposed props, with capability-flagged structured errors | **A** for MVP-adjacent pieces (ComboBox); at minimum [§2](#2-the-four-pillars)'s claim stays scoped as now written |
| DP-23 | ~~navigation architecture~~ | — | **resolved (owner, 2026-07-01): native containers.** `nav_stack` = UINavigationController / fragment+predictive-back hosts, desktop day-composed with native-style transitions ([§10.5](#105-navigation-and-presentation)); prerequisites already in place — VC/fragment-hosted roots ([§17.1](#171-project-layout-day-new-output)) + reserved push/pop/present hooks ([§10.5](#105-navigation-and-presentation)) |
| DP-24 | crates.io namespace (no namespacing on crates.io — RFC 3243 unshipped; `day-*` names are squattable once public; "Day" fights day.js for SEO) | (A) umbrella `day` + `day-*` crates; (B) umbrella `dayui` (SEO hedge), binary/brand stay `day`. Either way, reservation timing is its own call | **deferred by owner directive (2026-07-01): no crates.io reservation now.** Nothing in the MVP requires publishing (workspace + git deps); revisit naming + reservation together before anything is published or the design circulates publicly |
| DP-25 | Android process-death restoration (`onSaveInstanceState`) | (A) v1: documented cold restart; post-MVP opt-in persisted signals (`Signal::persist("key")`) into the state bundle; (B) design persistence into day-spec v1 now | **A** — the [§9](#9-the-eight-toolkits-and-the-extra-combinations) configChanges opt-out covers the common recreation triggers; cold restart is honest for v1 and `Signal::persist` is additive later |

---

## §23 Risks

> [!NOTE]
> **Outcome notes:** the two engineering risks the review weighted most — incremental relayout
> with no ancestor implementation, and native list integration — both landed (the measure
> cache and boundary re-entry live in day-core/src/layout.rs; lists in [§10](#10-native-list-integration)). The linkme/LTO
> gamble has not bitten in release builds. The M8c-density worry proved right in spirit —
> packaging absorbed the most iteration of any subsystem (flatpak icon policy, XAML installer,
> OHOS hvigor). "No hot reload" stands, mitigated exactly as described ([§16.9](#169-the-inner-loop-no-hot-reload--the-honest-story)).

| risk | mitigation |
|---|---|
| **Scope breadth** (5 targets × 4 pillars × CLI) | milestone gating ([§21.2](#212-milestones-each-lands-green-ci--tests-forward-dependencies-eliminated)); mock-first regression tests; MVP-adjacent tiers explicitly deferred |
| **Incremental relayout is spec-sound but ancestor-unproven** (hop re-runs its whole engine; pane relayouts the whole tree — nobody in the lineage has implemented boundary re-entry + measure cache) | M1's measure-call-count and sibling-re-proposal mock tests are the gate; [§21.3](#213-performance-budget-asserted-in-ci-from-m5) wall-time budget regression-tracked |
| Native list integration proves toolkit-hostile | deferred to M9 with spec hooks pre-reserved ([§10.2](#102-realization-the-rowhost-protocol) completed protocol); `scroll`+`each` is the honest fallback; Qt emulation is DP-19 |
| GTK a11y off-Linux, GTK bundling | secondary-combination framing ([§9](#9-the-eight-toolkits-and-the-extra-combinations), [§13](#13-accessibility)); doctor probes AccessKit; DP-7 |
| Qt licensing (LGPL-3) | pack-enforced guard rails ([§16.5](#165-subcommands)): dynamic linking pinned, store/static configs require commercial attestation, LGPL texts + source offer bundled |
| `build-once` model surprises (signal-read-outside-binding) | **runtime debug diagnostic** (once-per-callsite, `#[track_caller]`) is the sound mechanism; lint heuristic is advisory ([§4.1](#41-the-model-build-once-bind-forever)); mock tests encode idioms |
| linkme dead-strip under iOS release+LTO | layered registration ([§8.2](#82-the-open-renderer-registry): generated registrant + all-profile required-kinds check) + a dedicated release+LTO CI leg — mitigated, but inherently a link-time gamble until that leg exists |
| Toolchain drift (JDK/AGP/Xcode/NDK/Gradle config-cache) | `day doctor` with pinned known-good matrices; CI encodes them ([§20](#20-continuous-integration), [§20.5](#205-toolchain-and-dependency-governance)); scaffold-version handshake ([§17.3](#173-daytoml)) |
| dayffi ABI lock-in | versioned vtables + written evolution policy ([§15.3](#153-dayffi-the-c-abi-superseded--never-built)): [min,max] negotiation at registration, append-only growth, v1-pinned piece-ci cell |
| Fluent runtime cost per binding | per-locale parsed-bundle cache + per-binding resolved-message capture (no (key,args) memo — args contain `f64`); ICU4X function cost measured in M6 |
| **M8c density** (sign+pack+lint+site+CI in one gate) | already split from canvas/image (M8a/M8b); if it slips, the MVP claim slips with it — watch this milestone first |
| No hot reload disappoints Flutter refugees | honest positioning + script-replay inner loop ([§16.9](#169-the-inner-loop-no-hot-reload--the-honest-story)); research item tracked |
| dayscript blind spots (keyboard, IME, native hit-testing, animations) | [§14.2](#142-the-embedded-engine) says so explicitly; manual smokes in M2/M5/M6 acceptance carry that load |

---

## §24 Adversarial review findings and resolutions

> [!NOTE]
> Historical record of the pre-implementation review. The "accepted resolutions" below were
> folded into Part I's sections before implementation began; where implementation later
> diverged (dayffi, the CLI's error framework), Part I's status stamps are
> the record.

**Round 1 (2026-07-01):** 8 parallel reviewers (reactivity, layout-lists, polyglot-ffi, cli-build,
pillars, mvp-audit, ecosystem, architecture) produced **119 findings**: 12 blockers, 74 majors,
33 minors. After cross-lens dedupe (~15 merges — list-row contract ×3, RTL ×3, lint-soundness ×4,
dayscript transport ×2, scaffold handshake ×2, cargo-standalone ×2, registrant/aggregator ×2,
keyboard/safe-area ×2, .ipa ×2, target-dir ×2), 1 finding was dropped (naming bikeshed) and the
rest were accepted as ~75 edits — **all folded into the sections above** — plus **10 new decision
points (DP-16–DP-25)**.

### Blockers and accepted resolutions

- **[§10](#10-native-list-integration) list contradiction** (by-value row builder vs recycling — 3 lenses converged): rows build
  against a Copy slot handle with per-field projections; `SignalRw` for two-way controls;
  `row_kind` for reuse identifiers. `each`-unification → DP-16 (since resolved: unified as
  `ItemSlot<T>`, [§5.4](#54-keyed-collections-each)).
- **!Send hole in the async story** (`on_main(move || sig.set(v))` could never compile): `Send`
  `Setter<T>` write-handle with liveness check for cross-thread callbacks; `AsyncData` uses
  the main-loop executor and guarded signal writes (two closures, tracked source, latest-wins).
- **Flush semantics**: "once per turn in dependency order" replaced by a fixpoint drain + re-run
  cap + (priority, scope-depth, seq) ordering + `watch()`; one scheduling state machine (sync
  drain at batch end, posted layout turn — DP-17); enqueue-only event-sink reentrancy contract;
  disposal/release-queue and disposed-handle rules (DP-18).
- **Scroll had no protocol** despite being M2 and the showcase root:
  `set_scroll_content`/`ScrollChanged`/`scroll_to`/`scroll_offset` added to day-spec v1 with the
  per-toolkit mapping; v1 nesting restrictions linted.
- **Android Activity recreation** (rotation/dark-mode/locale destroys a build-once tree's
  jobjects): configChanges opt-out + late-bound theme tokens + lifecycle hooks in spec v1;
  process-death → DP-25.
- **dayffi**: full ownership/borrowing contract (opaque DayValue, `day_value_*` single-allocator
  API, fixed `command` out-param); Flutter-style generated registrants (a fixed
  `day_register_pieces` symbol was a guaranteed duplicate-symbol link failure on static iOS);
  generated aggregator packages (`DayGeneratedPieces` / `day-pieces.gradle.kts`) instead of
  Xcode project mutation and `includeBuild`.
- **CLI/scaffold**: `ENABLE_USER_SCRIPT_SANDBOXING=NO` + `run-on-every-build` in the JSON5 project template
  (Xcode 15+ blocks the callback otherwise); dayscript port-0 handshake files +
  bind-only-when-invited (five parallel targets collide on loopback; the engine never listens
  uninvited).
- **Localization plumbing**: iOS `.lproj` conveyance via a copy-into-bundle phase + injected
  `CFBundleLocalizations` (a static template cannot reference user-defined lproj groups);
  assets/locales packaging pulled from M8 to M5 (M6 Fluent and the M7 walkthrough depended on it —
  the plan's "no forward references" claim was false as written).

### Notable majors (accepted; details in their sections)

Runtime debug diagnostic replaces the unsoundly-promised static signal-read lint ([§4.1](#41-the-model-build-once-bind-forever));
measurement cache + corrected boundary/sibling-re-proposal relayout rules ([§7.4](#74-incremental-relayout-and-the-measurement-cache)); min-size from
`Proposal(0,0)` not unconstrained — the hop shrink lesson at window level ([§7.5](#75-window-sizing)); safe-area/
keyboard-inset policy — API-35 edge-to-edge bites at M5 ([§7.7](#77-safe-areas-insets-and-the-keyboard)); RTL threaded through the M1 engine
with `ar-XB` ([§7.8](#78-rtl-and-bidi)); RowHost completion — `flush_now` on bind, `row_size_invalidated`,
move-lowering ([§10.2](#102-realization-the-rowhost-protocol)); IME-safe controlled inputs — origin-tagged writes + composition gating;
pane never proved CJK ([§4.4](#44-events-and-controlled-inputs)); AppKit default menu bar — Cmd+C/V/Q were broken in the flagship demo
(M2); navigation section + reserved presentation hooks ([§10.5](#105-navigation-and-presentation), DP-23); `AppCx::create_window`
reshape before the spec freeze ([§8.1](#81-the-toolkit-trait)); animation `AnimSpec` parameter reserved ([§8.4](#84-animation-and-display-frames));
panic/catch_unwind policy ([§8.5](#85-panics-and-crashes)); per-toolkit a11y-id truth table — Android `setTag` is invisible
to automation, `uniqueId` is API 33+ ([§13](#13-accessibility)); native-tree `a11y_audit` step — nothing previously
verified `set_a11y` landed ([§14.2](#142-the-embedded-engine)); dayscript step tiers + actionability preconditions — no more
green taps on disabled/occluded elements ([Appendix C](#appendix-c--dayscript-reference-v1)); dayffi threading/async-command/
ABI-negotiation/JNI-packed-frame ([§15.3](#153-dayffi-the-c-abi-superseded--never-built)); piece.yaml re-keyed by target nav hosts ([§15.2](#152-package-layout-and-aggregation));
arg-less `day xcode-backend` + configuration-cache-safe Gradle task + conveyance-drift detection +
per-target `CARGO_TARGET_DIR` + scaffold-version handshake ([§16](#16-the-day-cli)–[§17](#17-the-conventional-day-project-and-daytoml)); NDJSON hello/protocol
version ([§16.3](#163-global-contract-every-subcommand)); CI-realistic signing — notarytool API-key auth, Windows HSM provider enum,
WinAppSDK bootstrap, fork-PR no-notarize split ([§16.5](#165-subcommands), [§20](#20-continuous-integration)); Fluent `NUMBER`/`DATETIME` via ICU4X —
fluent-rs registers none by default, so French numbers rendered wrong as originally specced
([§12.2](#122-api)); MSRV/cargo-deny governance ([§20.5](#205-toolchain-and-dependency-governance)); Qt-LGPL pack guards + THIRD-PARTY-NOTICES stage
([§16.5](#165-subcommands)).

### Dropped

- Naming/ergonomics polish (`piece_dyn`→`dyn_piece`, crate renames): bikeshed against an already-
  coherent convention with real churn cost; the one substantive item (`.any()` on `Decorate`) was
  folded into [§5.1](#51-authoring-surface-functions-and-builders-no-macros) instead.

### Remaining risks (carried into §23)

The incremental-relayout algorithm now has a sound spec but no ancestor implemented it — M1's
op-count and wall-time mock tests are the gate. Emulated Qt list recycling (DP-19) and
piece-internal scriptability (DP-22) are accepted scope, not proven designs. linkme-under-LTO is
mitigated but remains a link-time gamble until the release+LTO CI leg exists. dayscript still
cannot see keyboards, IME, native hit-testing, or native animations — [§14.2](#142-the-embedded-engine) says so, and manual
smokes carry that load. M8c remains the densest single gate even after the M8 split.

---

## Addendum (2026-07-09) — Tweaks: per-toolkit configuration of built-in pieces

Adopted post-review (owner-ratified): **tweaks** amend [§15](#15-extensibility-pieces-parts-and-tweaks)'s tier ladder with a rung BELOW
composition — configuring the native widget behind an existing built-in piece, case by case,
without a new piece kind. A piece with a tweak applied is a **Tweaked Piece**. This supersedes
the earlier composition-only stance for built-ins: "call two extra methods on the real NSButton /
XAML Button" is a legitimate, supported need that a full tier-1 renderer over-serves.

Mechanism (implemented; [docs/tweaks.md](docs/tweaks.md) is normative):
- `Toolkit::Handle: Clone + 'static`; the object-safe tree seam gains
  `node_handle_any(node) -> Option<Box<dyn Any>>` (a handle CLONE — retain / gobject ref /
  GlobalRef clone / Copy pointer). Toolkit `ext` modules downcast to their concrete handle.
- Portable surface: `Decorate::tweak(FnOnce(RNode))` (runs once at mount, post-realize — the
  [§17.4](#174-the-build-callback-flutters-pattern-exactly--including-the-details-flutter-learned-the-slow-way)/[§5.2](#52-the-piece-trait) synchronous-realize guarantee makes this sound), `Decorate::native_ref(&NativeRef)`
  (retained, liveness-checked, reactive on mount/clear transitions), and
  `day_core::invalidate_size(node)` for native mutations that change intrinsic size ([§7.4](#74-incremental-relayout-and-the-measurement-cache)'s
  measure cache cannot see mutations Day didn't make).
- Per-toolkit sugar: `.appkit(…)/.uikit(…)/.gtk(…)/.android(…)` typed ext traits
  (**outcome, 2026-11:** these became adapter functions passed to the one generic modifier,
  `.tweak(gtk(…))`, so a backend no longer depends on day-pieces; [docs/tweaks.md](docs/tweaks.md));
  `.qt_raw(…)/.xaml_raw(…)/.arkui_raw(…)` raw tiers (the `windows` crate ships no XAML
  bindings, neither `Microsoft.UI.Xaml` nor `Windows.UI.Xaml`, so XAML hands out the borrowed
  ABI pointer via the existing `day_xaml_unbox` seam; C++/WinRT recipes are the supported path).
- Native-class metadata (Level 1): every accessor also hands the closure the realized widget's
  concrete class name (`&str`), with no new trait method. Typed tiers read the live object's
  runtime class (objc `object_getClass`, GTK GType name), so a *conditional backing* — e.g. a
  plain `label` as `UILabel` vs a link-bearing one as `UITextView` — is reported accurately and a
  tweak branches instead of guessing a downcast. Raw tiers can't introspect the opaque pointer, so
  Day reads the node's kind off the same `node_kind` seam and maps it to the class it realized —
  the metadata a C++ tweak crosses the FFI with to guard its cast rather than blind-`static_cast`.
- Packaged tweaks: `crates/day-tweak-*` crates mirror piece crates' Cargo shape and reuse
  `[package.metadata.day.piece] backends` for [§15.2](#152-package-layout-and-aggregation)'s feature union. Three in-tree examples
  (button-bezel / tooltip / slider-tickmarks) span single-toolkit trivial to
  six-toolkit with crate-owned Qt/WinRT/ArkUI native code; the showcase Tweaks page exercises
  them in CI.
- Boundaries: main-thread only; never destroy/reparent; managed properties (title, value,
  enabled, frame, a11y) may be re-applied by Day and are NOT tweak-stable; unmanaged properties
  are. Packaged tweaks must document per-toolkit coverage and no-op silently elsewhere.

---

## Addendum (2026-08-22) — day-model: per-property observation

Adopted as phase 1 of the observation-and-persistence plan (owner-ratified in dialog, 2026-08-19
– 2026-08-22): a store whose writes wake only the readers of the field that changed, closing the
compute waste a coarse `Signal<Vec<T>>` pays on every keystroke. [docs/model.md](docs/model.md) is normative.

What shipped, and where:

- **`crates/day-model`** — `Store`/`Keyed`/`Elem`/`Field` over interned paths and lazily created
  `Trigger`s. Reads track the most specific path touched; writes notify that path and its
  ancestors. Triggers are refcounted by observing scope; interner slots by their triggers and
  children; both reclaim, and a stale `Copy` handle re-interns through its own chain on next use.
  The change log announces `(components, label, op)` per write, with prior/new values captured
  when a consumer asks — the persistence layer's input later, a headless test seam today.
- **`#[derive(Observable)]`** joined `build_path!` in day-macros (same no-syn construction):
  typed accessors on every `Source` of the struct, `Identified` from the always-explicit
  `#[obs(key)]`, `#[obs(skip)]` opt-out.
- **The two-way binding trait moved down** from day-pieces to day-reactive and took its shipped
  name in the same pass: `Binding`, with `read`/`write`/`peek` replacing the historical
  `get_rw`/`set_rw`/`get_untracked_rw` surface (no deprecated aliases — one sweep). A re-export
  stays in day-pieces; day-model implements it for `Field`, and every dependency points downward.
- **Six constructors widened** from `Signal<T>` to `impl Binding<T>`: `picker`, `text_area`,
  and the four external pieces (`date_picker`, `rating`, `color_picker`, `search_field`) —
  additive, so existing `Signal` call sites compile unchanged.
- **The facade** grew an off-by-default `model` feature; the prelude re-exports the API and the
  `day_model` crate name the derive's generated code resolves against.
- **The scaffold's editor** ([§17](#17-the-conventional-day-project-and-daytoml)) now binds each form control to a field accessor
  directly — the three-names-per-property plumbing (a `Signal`, a `watch` write-back, the
  control) collapsed to one — and the model file persists through one coarse `watch`.

Decisions recorded with their rationale in [docs/model.md](docs/model.md): deleted-row reads return `Default`
beside a tracked `exists()`; `Store::new` leaks and the handle stays `Copy` (the
`Signal::global` precedent — a scoped owner arrives with the persistence container);
announcement of background transactions stays an explicit `pump()` until that container exists.
`Signal<T>` is unchanged throughout, and an app can hold both. Part II of the plan
(day-persistence) shipped as its own addendum below; nothing here presumes it.

**Consolidation (2026-08-20).** Three follow-ons landed as one pass:

- **Claims mirror the reactive graph.** A day-model claim made inside a computation now belongs
  to that computation's RUN — released on its re-track or death via day-reactive's new
  `active_run`/`on_run_retrack` seam, exactly like `sources` bookkeeping — and a tracked read
  OUTSIDE any computation creates nothing at all (nothing could wake through it). This is what
  lets a recycled list cell rotate across a million rows and leave the observation tables where
  they began; it also closed two latent holes (re-run claims mis-attributed to the flusher's
  scope; build-time initial-value reads pinning triggers to long-lived scopes).
- **`each`/`list` take a `RowSource`** ([§5.4](#54-keyed-collections-each), [§10.1](#101-api--the-shared-itemslot-contract-unified-with-each--dp-16-resolved), [docs/list.md](docs/list.md)): plain data wrapped as
  `items(closure, key_of)`, or — feature `model` on day-pieces — a day-model store directly
  (`store.rows(projection)` for display order). Store rows receive a **`ModelSlot`**, itself a
  day-model `Source` (`DYNAMIC`, re-resolving its row per operation), so derive accessors bind
  two-way and follow the recycle; selection callbacks hand the row's `Elem`. An unchanged row
  set skips the native reload, so a field edit costs the one control it patched.
  `day-pieces/tests/model_rows.rs` measures the claims (one label patch per edit, zero reloads,
  zero residue across a full-collection scroll).
- **day-toolkit-appkit's list borrows narrowed** (`list_entry` clone-out): six sites held the
  `LIST_STATE` map across table calls that can synchronously re-enter `viewForRow` → a flush →
  `release`, the contained "RefCell already borrowed" panic every list walkthrough logged, 24 a
  run. Now zero.

Adopters: the scaffold's list is store-driven end to end; Day-Time's alarm card converted (the
independent generalization check — including a hand-written `Binding` for one bit of a mask);
Day-Showcase gained a Model page with walkthrough coverage.

## Addendum (2026-08-22) — day-persistence: SQLite storage for the model

`day-persistence`, `day-persistence-macros`, and `day-sqlite-worker` live in
[daybrite/day-persistence](https://github.com/daybrite/day-persistence). The dependency remains
one-way: persistence consumes Day's public model, reactive, async, and optional list APIs.
Day retains `day-model` and `observable_impls!`; no persistence implementation is vendored back
into the framework. The extension owns the browser worker protocol and stages its JS through
`package.metadata.day.web`. It runs its own engine/derive/codec/worker tests and a portable demo
script; Day's app integration jobs continue to exercise its consumers.

> [!IMPORTANT]
> **Decoupled from the facade (2026-10-13), extracted (2026-10-15).** Four statements below describe the first shape
> and no longer hold. The `day` facade has no `persistence`, `sqlite-system` or `sqlite-cipher`
> feature and re-exports nothing: an app depends on `day-persistence` directly, picks the
> engine with that crate's `system`/`cipher` features, and writes `use
> day_persistence::prelude::*`. The crate paths below now refer to that external repository.
> `#[derive(Model)]` lives in `crates/day-persistence-macros`
> and expands to day-macros' `observable_impls!` for its observable half; day-macros keeps
> `Observable`, which still accepts `#[model(…)]` and reads only `id`. The `DayDate`/`DayTime`
> codecs are day-persistence's `datetime` feature, not a feature of day-pieces. The
> day-sql channel and worker script ship in `crates/day-sqlite-worker/web/` and reach the page
> through `[package.metadata.day.web]`. The result is three crates that use the framework's
> public API and that nothing in the framework depends on, now maintained and versioned in
> [daybrite/day-persistence](https://github.com/daybrite/day-persistence); [docs/persistence.md](docs/persistence.md) "The crate's boundary" lists the API
> they use.

Adopted as phase 2 of the same plan: the change log, folded into SQL.
[docs/persistence.md](docs/persistence.md) is normative. The API vocabulary is deliberately
SwiftData's (`ModelContainer`, `@Model`-style declarations, delete rules); the STORAGE
strategy as first shipped was not — a container opened a database and loaded each model's
table into an ordinary `Store<Keyed<M>>`, the document pattern, where SwiftData faults rows
in on demand. (This paragraph originally attributed the load-everything shape to SwiftData;
corrected 2026-08-27 — SwiftData is built on Core Data's faulting and never loads a store
whole. The lazy-engine note below replaced the strategy itself.) The schema is visible
instead of hidden, and the engine a cargo feature instead of a linked fate.

What shipped, and where:

- **`crates/day-persistence`** — `ModelContainer` (open → migrate → load → watch): a standing
  change sink (day-model grew `install_change_sink`/`store_id` for it) marks rows dirty as
  changes announce; a turn's end flushes the fold in one transaction. Merge rules: same-row
  changes coalesce onto one `UPDATE`, an insert absorbs the edits that fill it, a delete absorbs
  everything, a wholesale `Store::update` resyncs its table. Rows then merge across each other
  where one statement carries them: same-table deletes become one `… WHERE id IN (?, …)`, and
  updates join when they set the same columns to the same values (the multi-selection edit).
  Different values, and multi-column keys like a join row's, keep their own statements; a batch
  past the bound-parameter limit chunks inside the same transaction. Row values are read from
  the store at flush time; the change log never carries contents. `record_sql` returns one
  flush's SQL — the headless assert ("twenty keystrokes, one `UPDATE`" is a test, not a slogan).
- **Drivers** — the object-safe `SqliteConnection` seam under a `SqliteDriver` trait. Built-ins:
  `Sqlite` (rusqlite on native targets; on web-dom the same type proxies statements to the
  day-sql worker's OPFS-backed engine, `crates/day-sqlite-worker` — [docs/persistence.md](docs/persistence.md) §The
  web; `bundled` default / `system` / `cipher` as engine features;
  `at`/`memory`/`app_data` — the last opening a file in the app's data directory,
  `day_spec::storage::data_dir()`, [docs/fs.md](docs/fs.md) §Where files live) and `Recorder` (fixture-answering, statement-logging, always compiled). `capabilities()`
  reports what is real per build.
- **Schema** — derived DDL is `STRICT` where the engine allows, readable by any tool, and
  bookkept in one `_day_schema` table (fingerprint + version); every other table in the file is
  left alone, so hand-made tables coexist. Fingerprint drift runs lightweight migration
  (add + backfill with the field's `Default`, drop); renames and recodes are staged
  `MigrationPlan` stages, ascending, transactional, with newer-than-this-build files refused.
- **`#[derive(Model)]`** in day-macros (same no-syn construction): implies `Observable`, adds
  the trait half — `TABLE`/`KEY`/`COLUMNS` (each column carrying its field name, which is what
  lets `#[model(column = …)]` renames meet the change log's field labels), row↔struct mappers,
  `NULL`-reads-as-`Default` leniency. `Observable` also accepts `#[model(…)]`, so a web build
  swaps only the derive line. Codecs: `ColumnValue` (one impl per type) and named
  `ValueCodec`s (`#[model(with = …)]`, `#[model(json)]`); day-pieces ships
  `DayDate`/`DayTime` canonical `INTEGER` forms plus `Iso8601`/`EpochSeconds`/`EpochMillis`
  behind its `persistence` feature.
- **Cipher** — `.key(Secret)` (zeroed on drop, never stored by Day), `BadKey` at open,
  `rekey`/`encrypt_to`/`decrypt_to`; maintenance is `backup_to` (`VACUUM INTO`),
  `integrity_check`, `checkpoint`, `vacuum`, `size_bytes`.
- **The facade** — `persistence` implies `model`; `sqlite-system`/`sqlite-cipher` select
  engines; the prelude re-exports the API and the `day_persistence` crate name.

Adopter: Day-Showcase's Model page
runs on a container on every native target (web stays in memory), with insert/edit/delete and
the storage readout in the walkthrough.

**Phases 3–5 (2026-08-21).** Queries, the extensions, and undo landed as designed, one pass:

- **Queries** — predicates are DATA (`Pred`/`Fetch`, compiled to SQL once, evaluated in memory
  after), maintained by the ported `LiveSet`: a column the query never mentions costs zero
  evaluations, a predicate/sort column evaluates one row and emits `Insert`/`Remove`/`Move`
  deltas, windows re-derive. The derive emits `Trip::name()` column refs beside the binding
  accessors (no receiver, so the namespaces never collide); `container.query::<M>()` builds,
  `query_fn` re-derives from signals, `query_raw` re-runs per named-table flush,
  `with_connection` + `rescan` close the escape hatch. The 600-edit agreement test — and its
  undo-interleaved variant — pin the property that makes skipping the database safe.
- **Row deltas reached the toolkit line** — one new `ListPatch::Splice(Vec<RowDelta>)` with a
  reload fallback on every backend and true animated splices on appkit (insert/remove/moveRow)
  and uikit (performBatchUpdates-family); `RowConn::take_row_events` feeds it, so a
  query-backed `list` animates a row out instead of reloading (mock-asserted headlessly).
- **FTS5 + R*Tree** — struct-level `fts("a", "b")` / `spatial(lat, lon)` generate the
  external-content shadow table, the R*Tree, their `AFTER` triggers and first-create
  backfills; `matches`/`within`/`rank()` are typed predicates; capability checks refuse at
  open naming the missing module. Consequence worth recording: the fold's upsert became a true
  `ON CONFLICT DO UPDATE` — `INSERT OR REPLACE`'s implicit delete skips delete triggers unless
  `recursive_triggers` is on, and the FTS index would silently rot.
- **Sessions** — `Binding` grew `write_preview`/`write_commit` (defaulted to `write`); a
  day-model field implements them as a preview overlay: store updated, field triggers wake,
  nothing durable until commit seals ONE record whose prior predates the gesture. Sliders wire
  the pair from `ValueChanged`/`ValueCommitted`; text fields preview per keystroke and commit
  on Return/blur (the typing coalescer). Sixty previews = one unit, one UPDATE — asserted.
- **Undo** — `UndoStack` in day-model (persistence optional): units are turns, inverted from
  captured prior values (`restructure` now captures the deleted/inserted ROW when a values
  consumer stands); replay is author-tagged (`Change.author`) and applies through the
  derive-generated `ApplyField` seam; `container.undo(levels)` watches every store. The one
  day-spec touch shipped as designed: `UndoState` duty + `Event::Undo`/`BridgeKind::UndoInvoked
  = 28` + `Cap::UndoBridge` (§8 amendment; all three matrices regenerated). Native fronts: an
  `NSUndoManager` subclass answering canUndo/titles from mirrored state and forwarding
  invocations — the appkit window's `windowWillReturnUndoManager` and the uikit root VC's
  `undoManager` both yield it, so a focused text field's own manager keeps precedence (the
  typing rule, by construction). Transient UI state (a selection) rides the units via
  `set_transient_context`: captured as each unit seals, restored at the landing point of
  every undo/redo, never persisted ([docs/model.md](docs/model.md) "Transient UI state") —
  Day-Sketch wires its canvas selection through it.
- Also fixed en route: `Mapped` (`field.map(...)`) now carries the mapped field's LABEL into
  the change log — the literal "mapped" it wrote before was invisible to the SQL fold, so a
  converted binding over a container store silently never persisted.

Still deferred then: lazy faulting (landed 2026-08-27 — the lazy-engine note below),
external storage, session-suspend auto-commit and cross-window undo focus routing.

**Outcome (2026-08-22).** Cross-connection watching landed — not via the preupdate hook the
plan named (it reports only its own connection's writes and cannot see another process's), but
as `ModelContainer::check_external`: a `PRAGMA data_version` poll (the counter moves only when
another connection commits) followed by a per-table diff fed through a new
`Store::merge_row` seam — per-column announcements, authored `"database"`, dispatched to live
queries, declined by the autosave fold and by undo. The wasm driver leg had already landed via
day-sqlite-worker when the list above was written. day-lite's storage moved onto the shared
driver in the same change (`SqliteConnection` grew `execute_batch` and `query_named`), so a
superapp compiles one SQLite and the app's engine features govern miniapp storage too.

**Predicate vocabulary (2026-08-23).** `is_in`/`not_in` (sets sorted once at construction, so
membership is a binary search — the shape relation traversal will compile into), `IdIn` (the
row's own key, no column read at all), `starts_with`/`starts_with_ci` (deliberately not `LIKE`,
whose SQLite default is case-INsensitive for ASCII), and `is_null`/`is_not_null`/`is_set`/
`is_unset`/`is`/`is_one_of` as constructors over the existing `Eq(col, Null)` variant rather
than new arms. Two contracts came with them, both closing latent divergences between the
in-memory and SQL paths:

- **NULL follows SQL's three-valued logic in both paths.** A comparison against a NULL column is
  UNKNOWN, not false, and UNKNOWN propagates through `&`/`|`/`!` by Kleene's rules — so
  `ne`/`lt`/`between`/`contains` no longer select rows the SQL form would exclude.
  `compare_values` is untouched: NULL still sorts below numbers, because that is `ORDER BY`'s
  rule and ordering is a different question from comparison.
- **`Pred::sql_exact()`** says whether a predicate's SQL form would select the same rows its
  in-memory evaluation does; `to_sql` may only be used when it holds. Case-insensitive
  predicates answer false, because Rust folds case over all of Unicode while SQLite's `lower()`
  folds ASCII only — the `ÉCOLE` divergence recorded in the Room comparison, now named and
  guarded rather than latent.

`tests/predicates.rs` (26) covers the vocabulary, the three-valued table, the exactness flag and
the Unicode fold. (`sql_exact` itself was retired 2026-08-27: the lazy engine registers
`day_fold` — Rust's fold as a SQL function — so the case-insensitive forms compile exactly and
SQL became the one evaluation path; the three-valued contract carried over unchanged.)

**Predicates across relations (2026-08-25).** A query can now ask about a row's relatives:
`Trip::lodging().any(…)`, `.none(…)`, `.all(…)`, `.is_empty()`, `.count_ge(n)` — one quantifier
vocabulary over to-one, to-many, self-referential and many-to-many alike, because a to-one is a
to-many of at most one. The derive emits a receiver-less `Trip::lodging()` beside the instance
accessor, the same way `Trip::name()` sits beside `trip.name()`.

The point is that crossing a relation does not leave the incremental tier. `Deps` split into
`local` and `related` halves, so a related column the predicate never reads costs ZERO
evaluations exactly as a local one does; a column it does read resolves back through the
relation index — `parent_of` for a to-many, `holders_of` for a join, both O(1) — and
re-evaluates only the local rows that change could move, emitting row deltas rather than
re-deriving the set. `is_empty`/`count_ge` read no related row at all.

Maintenance is TWO phases around relation upkeep, because each half needs a different view of
the index: which local rows a related change can move is answered before it (a deleted child is
still filed under its parent), and whether they still match is answered after (a reparented
child must be under its new parent to be found there). Getting this wrong was the bug the
membership tests caught — single-phase dispatch evaluated against a stale index.

Two limits are declared rather than hidden: a relation inside a relation evaluates to any depth
but back-resolves only one hop (`Deps::deep` reports it, and such a fetch re-derives), and a
relation predicate is not `sql_exact` because its faithful SQL is a correlated `EXISTS` needing
the wiring's column names. `EvalCtx` replaced `RowsView` to carry the relation half of what an
evaluation can reach. `tests/relation_query.rs` (19) covers every shape and, more importantly,
the counting claims. (Superseded 2026-08-27: the lazy engine compiles exactly that correlated
`EXISTS`, nesting included, so the one-hop back-resolution limit and `Deps::deep` are gone —
the dependency gating survives as staleness marking.)

**Keys and relations (2026-08-23).** The two schema-shaping decisions, owner-ratified in
dialog and landed together:

- **Wide keys.** `#[obs(key)]`/`#[model(id)]` now take an integer, a `Uuid` (16-byte `BLOB`)
  or a `String` (`TEXT`), through a new `AsKey` trait. Integer keys are still their own path
  handle — no interner, no lock, nothing added to the hot path; wide keys intern
  process-globally (NOT thread-locally: a background transaction's reindex must mint the
  handles the main thread resolves) to a handle above a reserved top bit, so paths stay 12
  bytes and every collection index stays `u64`-keyed. `ModelId<M>` is the typed surface —
  `Copy`, opaque, 8 bytes — and `elem`/`ids`/query results/list slots all speak it, with
  `From` conversions so integer literals, `Uuid`s and `&str` keys all just work.
  `day_model::Uuid` re-exports `uuid::Uuid` and **v7 is the taught default** (time-ordered
  inserts, cross-device uniqueness — the sync groundwork); generation stays native-target
  only until the web pipeline's entropy import lands. Refusals rather than mis-service:
  `spatial(…)` needs an integer key, and a key field takes no codec. FTS supports all
  three key types through the mapping described below.
- **Relations, the full SwiftData-style vocabulary.** `One<M>` is the child's foreign-key
  column — the single source of truth — and `Many<M>` a marker field whose accessor reads an
  index the container maintains from the change log, which is how maintained inverses come out of the
  existing pipeline rather than parallel bookkeeping: writing either side wakes both, and
  `add` goes through the child's FK so it announces, captures for undo, folds to one
  statement, and animates live queries. Delete rules default to `nullify` (refused over a
  required reference, naming the fix), with `cascade` recursing through the same pipeline (one
  undo unit restores a whole subtree) and `deny` refusing through `container.delete`, the
  checked door. Generated DDL carries the matching `REFERENCES … ON DELETE …`, deferred, so
  another process honors the same rules. Ordered to-many keys a visible `f64` child field
  fractionally — a drag is ONE row, with an O(n) rebalance when a gap bisects away.
  Many-to-many generates the join table and keys its memberships by the PAIR
  (`Key::Pair`), so they fold, undo and merge through the same machinery every other row
  uses; declaring it on both models yields one relation with two views, and a join cascade
  takes only the rows no other row still holds. `Model::RELATIONS` exposes it all as data.

## Addendum (2026-08-27) — day-persistence: the lazy engine

The load-everything container was replaced wholesale; [docs/persistence.md](docs/persistence.md)
remains normative and now describes only this engine. The trigger was the Day-News redesign
surfacing that `ModelContainer::open` read every row of every table (`SELECT {cols} FROM {t}`
per model) and that queries evaluated in memory over the loaded rows — fine for a sketch
document, wrong for any store that grows. Breaking changes were accepted deliberately; the
in-repo adopters migrated in the same change.

What changed, and what it replaced:

- **Open reads no rows.** `attach` creates/migrates the table and registers hooks; every
  `Store<Keyed<M>>` starts empty and is renamed at the API — `container.cache::<M>()`, because
  `store()` implied "the table" and its `keys()` no longer are. Rows FAULT in: `get(id)`,
  `ensure_resident(&keys)` (one chunked `SELECT`), or a list materializing the window it binds
  (`Query::materialize(range)`; the `list(query, …)` glue faults around the bound row). The
  cache is bounded (`set_cache_limit`, default 8192/model): eviction spares dirty and observed
  rows (day-model grew `populate`/`depopulate`/`is_observed` — silent cache traffic, no
  announcements), and a row deleted this turn never resurrects through a fault.
- **Failure recovery.** A failed flush restores its pending change set; statement/commit
  errors attempt SQL rollback. The optimistic cache is retained, and a later save retries
  its current values. `try_get` distinguishes absence from failure, `try_with_connection`
  refuses maintenance after a failed flush, and checked query snapshots (`try_ids`,
  `try_collect`) propagate read failures. Query and count errors are observable separately;
  failed reads retain their last successful result. An explicit `refresh` retries them.
  The direct container API remains synchronous, including the blocking web worker bridge; native callers can now use `DatabaseWorker` (below). Web batch SQL
  uses the worker’s `Batch` request (also on in-memory connections), so multi-statement
  migrations execute every statement and propagate failures to the enclosing transaction.
  `day-sqlite-worker` tests batch migration rollback and reopen over its wire protocol. Regression
  coverage: `crates/day-persistence/tests/recovery.rs` (real-engine begin/statement/commit
  fault injection, query errors, and pre-commit reads).
- **Wide-key FTS.** Integer keys retain external-content FTS5. String/UUID keys use a
  contentful FTS index plus an indexed private key→rowid mapping, preserving public identity
  without collision-prone hashing and avoiding full index scans on updates/deletes. Both
  compile through the same predicates and relation crossings. FTS schema changes rebuild
  transactionally; `search(text)` safely quotes search-box terms while `matches` accepts FTS
  syntax. R*Tree still requires integer keys. `tests/fts_spatial.rs` and `tests/wide_keys.rs`
  cover identity, ranking, backfills, tokenizers, raw writes, deletion, reopen, and VACUUM.
- **Queries compile whole.** Predicate → WHERE (relation crossings as correlated `EXISTS` at
  any depth, joins through the join table, FTS as a shadow-table subquery, `rank()` as a join,
  `within` narrowed through the R*Tree then re-checked exactly), sorts → ORDER BY + key
  tie-break, limit → LIMIT. Case-insensitive predicates stay EXACT in SQL: the native driver
  registers `day_fold` (Rust's full-Unicode `to_lowercase`) at open —
  `Capabilities::unicode_fold`; a driver without it (the web engine, for now) takes a fallback
  that SQL-filters the exact conjuncts and re-checks the fold over the selected dependency
  columns. `sql_exact`, `evaluable`, `EvalCtx`, `OneRow` and `LiveSet` are gone.
- **Liveness = staleness + one requery + a verified diff.** The change sink marks a query
  stale only when a change touches its dependency set (own columns, relation fk/order fields,
  related columns, join-store membership); ONE requery after the turn's flush re-derives the
  ids, and `ResultSet::adopt` diffs old→new into `Insert`/`Remove`/`Move` deltas, verified by
  simulation before delivery (an un-narratable change reloads honestly). Every read
  (`ids`, `count`, `take_events`, the untracked forms) settles staleness first, so read-your-
  writes holds; with autosave off, queries answer from the last save. Reading that answer
  does not consume the post-commit invalidation, including for queries created while edits
  are pending. Initial query seeding never emits stale insert deltas to a later list. The 600-edit
  agreement tests were rewritten to mirror the delta feed and still pin id-for-id agreement.
- **Relations became lazy views.** The eager per-relation indexes (seeded O(n) at open) are
  per-parent memos over one indexed `SELECT`, overlaid with the turn's unflushed dirty rows so
  mid-turn reads are coherent without flushing; join membership stores start empty. Writes
  materialize their rows first; cascades walk children from the same indexed SELECT, fold to
  chunked deletes, materialize only when an undo stack is installed, and the engine's
  `ON DELETE` clauses backstop rows this process never faulted. A wholesale `Store::update`
  now upserts the RESIDENT rows only — a working set cannot infer deletions from absence, so
  emptying a table became an explicit act (the one deliberate behavior break).
- **External checks are O(working set).** `check_external`/`rescan` re-select only the
  resident keys, diff per column under the `"database"` author, and re-run every query;
  arrivals surface through the queries and fault like any row.
- Fixed en route: raw queries never re-ran on inserts (`statement_touches` predated the
  upsert form), and empty `NOT IN ()` compiles to `IS NOT NULL` so both paths keep the
  three-valued reading.

Adopters in the same change: Day-Showcase's Query page now caps its cache at 2,048 under the
10,000-row table and shows a residency readout where the evaluation counter was; its Model
page clears the demo file explicitly before reseeding; Day-Sketch (a document app) lifts the
cache bound and `warm`s its tables at open — the load-at-open shape, by choice. `tests/lazy.rs`
pins the contract (no row SELECT at open, batch faulting, bounded cache, eviction exemptions,
no zombie faults); the full suite runs 19 green targets.

One cliff found by benchmarking and fixed in the same change: eviction cost O(cache) PER
EVICTED ROW (`Keyed::remove` rebuilds its key map per call), which made a 50k-row relation
traversal over a 500k-row table take 8.3s at the default cache bound. day-model grew
`depopulate_many` (one retain, one reindex) and the enforcement pass gained hysteresis
(slack before it runs, then one batched pass to the limit); the same traversal is 68ms —
level with an unbounded cache. Day-Bench gained the measuring apparatus: `persist/` +
`versus/swiftdata/`, one schema and phase set over both engines
(`scripts/compare-persistence.sh`).

---

# Appendix A — The showcase app, end to end

> [!WARNING]
> **Status: superseded by the live app.** The design-era single-page sketch this appendix
> carried is long outgrown — **daybrite/Day-Showcase is the reference**, and it is deliberately
> self-documenting: every page's source comments name the docs/ file and DESIGN section it
> demonstrates. It moved out of this repository in 2026-08 (§20); CI checks it out to keep testing
> the framework against it.

What the shipped showcase covers, by sidebar group (a `nav` sidebar with section headers
on desktop, a list-push on mobile — [docs/navigation.md](docs/navigation.md); regrouped 2026-09):
**Overview** (About, with the live lifecycle readout); **Controls** (a catalogue of every control
Day ships, family by family, with the composition-tier pieces and the control crates; Text —
semantic styles, weights, runs, markdown; Text editing; Date & time; Focus, the
[§4.4](#44-events-and-controlled-inputs)/[docs/focus.md](docs/focus.md) permutations); **Layout**
(rows, columns and layers, the row-fit policies, cards and environment, a plain scroll with
targets, size classes; Grid); **Navigation & chrome** (Stack — push/pop bound to a path signal —
Tabs, Menus & dialogs, Toolbars); **Data** (List — native recycling — Tree, Model, Query);
**Graphics & media** (Canvas & shapes, Animation, Resources — bundled images/data, content modes —
Media, Lottie, Map, Web view); **Platform** (Device & sensors, Network & HTTP, Notifications &
badge, Speech, sound & haptics, Files & storage — the `parts/`); and **App & tooling** (Localization,
Scripting, Tweaks, Benchmark, Crash reporting). A page whose central feature a target cannot run
is not in that target's sidebar (Lottie is iOS and Android only, Map is Apple only, Toolbars
needs `Cap::Toolbar`, Crash reporting has no web arm); a section a target cannot run stays with a
banner.

Four locales ship (`en`, `fr`, `ar` — RTL, `zh-CN`); every user-facing string flows through
`res::str` typed keys. `dayscript/walkthrough.yaml` navigates every destination,
exercises every control, and screenshots each page — it runs per locale and per theme in CI on
macOS (AppKit/GTK/Qt), iOS, and Android, and is the acceptance gate for backend changes.

### Run it

```
$ day launch -t macos-appkit -t macos-gtk -t macos-qt -t ios-uikit -t android-material
$ day launch -t ios-uikit --locale fr --script dayscript/walkthrough.yaml
$ day launch -t android-material --locale ar --script dayscript/walkthrough.yaml   # RTL pass
$ day launch -t macos-appkit --variant dark --env DAY_THEME=dark --script dayscript/walkthrough.yaml
```

---

# Appendix B — Extension examples

> [!NOTE]
> **Status: design-era sketches with shipped outcomes.** Each example below now exists in the
> repo; the outcome lines say what changed. [docs/extending.md](docs/extending.md) is the how-to.

### B.1 ComboBox (tier 1 — Rust renderers, the pane-combobox pattern)

> [!NOTE]
> **Shipped** as `crates/day-pieces`. The `ForeignPiece` prop-bag sketch became
> **typed props + the `renderer!` macro**. Reworked 2026-07 ([docs/combobox.md](docs/combobox.md)) from a
> selection-only dropdown into a real combo box — free-form text plus a dropdown, the text
> being the value — on every toolkit that has such a control (iOS and ArkUI do not; the piece
> carries no renderer there and day renders its placeholder leaf).

```rust
// crates/day-pieces/src/combobox.rs (as shipped)
pub fn combo_box(items: Signal<Vec<String>>, text: Signal<String>) -> ComboBox { … }

// per-backend module, e.g. cfg(feature = "appkit"):
day_spec::renderer!(day_toolkit_appkit::RENDERERS, AppKit,
    kind: KIND, props: ComboProps, patch: ComboPatch,
    make: make, update: update, measure: measure);
// appkit → NSComboBox; gtk → GtkComboBoxText with entry; qt → editable QComboBox (own C++
// shim); android → AutoCompleteTextView (own Java factory); xaml → editable ComboBox (own
// C++/WinRT shim).
```

App usage: add the crate with the matching toolkit features. No edits to day.

### B.2 Battery (tier 2 — a *service*, polyglot, no UI)

```rust
// day-piece-battery/src/lib.rs
pub fn battery() -> BatteryHandle;             // BatteryHandle { pub level: Signal<f32>, pub charging: Signal<bool> }
```
> [!NOTE]
> **Shipped** as `crates/day-part-device` — the first **part** ([docs/battery.md](docs/battery.md)). Per-OS Rust
> halves selected by `cfg(target_os)` (IOKit on Apple targets — including `macos-gtk`/`-qt`,
> exactly the nav host case the design worried about; upower on Linux; `GetSystemPowerStatus`
> on Windows) plus a small Java shim staged via `[package.metadata.day.android]`. No dayffi:
> events re-enter through `Setter`/`on_main`, values are signals.

### B.3 WebView (tier 2 — complex: commands + events)

> [!NOTE]
> **Shipped** as `day-piece-webview`, since 2026-09 in its own repository
> ([daybrite/day-piece-webview](https://github.com/daybrite/day-piece-webview), [§15.2](#152-package-layout-and-aggregation)): WKWebView / android.webkit /
> WebKitGTK / QWebEngineView / WebView2 / ArkUI web, driven by tier-1 Rust renderers with C++
> shims where the toolkit needs one. Navigation events ride `Event::Custom`; the
> `evaluate_js(…).await`-over-dayffi design was not needed.
> `JsHandle::eval` returns JSON through request-keyed custom events. Linux GTK now uses
> WebKitGTK's evaluation callback; Web evaluates only same-origin frames and reports
> cross-origin access errors. macOS GTK hosts a WKWebView aligned to a GTK allocation
> anchor and detaches it on unmap. Its GTK capture controller forwards scroll events
> to native WKWebView hit targets, bridging GTK’s Cocoa event interception while
> preserving pixel/line units, modifiers, and gesture phases. Windows GTK and Qt without Qt WebEngine used Wry's
> WebView2 child-window host until those targets were removed (2026-10); its Windows runtime
> validation never happened. The piece owns these hosts and their
> disposal, so Day's core gains no browser dependency. See [webview evaluation](docs/webview.md#javascript-interaction)
> and the piece's `tests/browser.mjs` and demo dayscript for the request/link contracts.

Ordinary web documents can opt into `on_external_link` on AppKit/UIKit. The native delegate
cancels user link navigation and new-window requests, then delivers the policy callback on
the UI thread. Initial/reissued loads, subframes and same-document fragments stay in the view.
Session reuse refreshes both the destination node and this opt-in. Other backends retain their
existing ordinary-document behavior; inline/resource policies are unchanged.

### B.4 Lottie (tier 2 — bridging famous native libraries)

> [!NOTE]
> **Shipped** as `day-piece-lottie`, since 2026-09 in its own repository
> ([daybrite/day-piece-lottie](https://github.com/daybrite/day-piece-lottie), [§15.2](#152-package-layout-and-aggregation)): lottie-ios via
> `[package.metadata.day.ios]` `swift-packages`, lottie-android via
> `[package.metadata.day.android]` `gradle-dependencies` — the exact third-party-coordinate
> flow this example was designed to prove, minus `piece.yaml` ([§15.2](#152-package-layout-and-aggregation)). `Cap::Lottie` gates
> support per toolkit.

### B.5 RichText (tier 2 — deep native control)

> [!NOTE]
> **Shipped** as `crates/day-piece-text-editor` ([docs/texteditor.md](docs/texteditor.md)):
> `text_editor(Signal<StyledText>)` edits the same document a label renders and `.markdown()`
> produces, in each platform's own rich-text view. ALL EIGHT toolkits ship one — `NSTextView`,
> `UITextView`, `GtkTextView` over a tag table, `QTextEdit`, an `EditText` over its live span
> buffer, a `RichEditBox` driven through its TOM, the ArkTS `RichEditor`, and a `contenteditable`
> element — so the piece has no composed tier and must not have one: a hand-rolled editor loses
> IME, bidi, undo, dictation and the accessibility tree, invisibly.
>
> The design rule the arms are built on: **Day owns the attributes, the native view owns the
> characters.** An edit arrives as plain text, is diffed against the text the piece last knew, and
> the runs reflow over the delta — so the toolbar, the mixed-state read, the paragraph attributes
> and the import/export are pure Rust on all nine targets. Each platform's own formatting UI is
> turned off rather than read back, which [docs/texteditor.md](docs/texteditor.md) §3 states as
> the piece's cost.
>
> `TextRun` grew `background` and `underline`, `FontSpec` grew `scale` (a relative size, so a run
> still tracks the reader's text-size setting), and both reached all eight label paths. The
> document type, its paragraph runs and the Markdown / HTML / RTF codecs live in **day-spec**
> ([§8](#8-day-spec-the-contract)), not in the piece.

### B.6 PullRefresh (the reference CONTAINER piece — native/emulated hybrid)

> [!NOTE]
> **Shipped** as `crates/day-pieces` ([docs/pullrefresh.md](docs/pullrefresh.md)): pull-to-refresh for any
> scrollable, and the first external piece whose native view **hosts a Day child** — proving the
> container seam needs no framework hook (day-core mounts children by handle; the piece supplies
> a fill layout via `cx.native` + `cx.under` — [docs/extending.md](docs/extending.md) §5). Per toolkit it is a hybrid:
> NATIVE wrappers where the platform has them (`UIRefreshControl` attached on subview-add,
> `SwipeRefreshLayout` via `[package.metadata.day.android]`, `ARKUI_NODE_REFRESH` via its own NDK
> shim — the first external ArkUI renderer), EMULATED elsewhere (a composed spinner overlay plus
> overscroll observation: AppKit elastic-scroll bounds notifications, GTK `edge-overshot`). The
> two-way `refreshing: Signal<bool>` contract mirrors SwiftUI's `refreshable`; dayscript drives it
> through the existing `toggle:` step (`Event::ToggleChanged` as synthetic begin/end).

On UIKit the refresh host attaches the control to its direct scroll view and observes that
view’s existing pan recognizer. If UIKit reports a refresh while the drag is active, Day
delivers the request once on release. Cancelling the gesture dismisses the control without
starting work. This lets a short request replace rows and end refreshing without interrupting
the pull or leaving a navigation search bar over the content. Requests outside an active pan
still begin immediately. A refreshable list can use a scrolling list header for content that
should move with the rows.

### B.7 Date & time pickers (now core controls)

> [!NOTE]
> **Shipped** as `crates/day-pieces` ([docs/datepicker.md](docs/datepicker.md)): `date_picker(Signal<DayDate>)`
> and `time_picker(Signal<DayTime>)` — TWO pieces, because a combined date-time control exists on
> only 3 of the 7 toolkits while separate controls are native on all of them (combined = row
> composition). Two style intents (`Compact` = field → transient chooser, `Inline` = embedded
> calendar/wheels) map to `NSDatePicker`, `UIDatePicker`, Material dialogs launched through
> `DayActivity`'s FragmentManager, `QDateEdit`/`QCalendarWidget` (own shim), `CalendarDatePicker`/
> `CalendarView`/`TimePicker` (own shim), the ArkUI NDK picker nodes (own shim), and a
> GTK-composed `GtkMenuButton`+`GtkCalendar`/spin-button build (GTK4 has no stock picker —
> `support()` reports Emulated there). Originally the first external piece covering every native renderer; now a core control. Values are civil/zoneless; controls are pinned to a Gregorian-UTC calendar with the
> user's locale, so platforms localize month names while the value never shifts by zone; dayscript
> drives every picker via the existing `input:` step (`Event::TextChanged` with ISO text).
> `DayDate::today_local` and `DayTime::now_local` read the device time zone through the native
> C runtime or the browser's offset at the instant being converted. `today_utc` and `now_utc`
> use UTC. The date and time values themselves stay zoneless.

### B.9 Color picker (the piece that is native OR composed, per target and per call)

> [!NOTE]
> **Shipped** as `crates/day-pieces` ([docs/colorpicker.md](docs/colorpicker.md)):
> `color_picker(Signal<Color>)`, a color well bound two-way, and the first piece to ship TWO idioms
> behind one API. `PickerIdiom::Native` realizes a leaf that six toolkits render with the system
> chooser (`NSColorWell` → the shared `NSColorPanel`, `UIColorWell` → the iOS picker,
> `GtkColorDialogButton`, a `QColorDialog` shim, the XAML `ColorPicker` in a flyout,
> `<input type="color">`); `PickerIdiom::Composed` builds the whole picker out of ordinary Day
> pieces and a canvas — a saturation/brightness field, a hue strip, an opacity strip and a preset
> palette in a [`cover`](docs/cover.md) — so it needs no renderer arm and behaves identically on all
> nine targets. `Automatic` (the default) picks native where the toolkit has a chooser and composed
> where it does not, which is android-material and harmony-arkui: neither platform ships a color picker
> in its framework, its design library, or its NDK. Writing one twice in two foreign languages
> would have produced two dialogs that were neither the platform's nor each other's; one panel
> written once in Rust also gives every other target the option. This is the first piece whose
> "emulated" tier is a COMPOSITION rather than a per-backend hand-roll, and the pattern generalizes
> to any control the platforms disagree about.
>
> Two framework changes came with it, both small and both general: `Decorate::on_tap_at` reports
> the tap's location in the piece's own space (`Event::Tap` always carried the point; the
> decorator threw it away), which is what lets a canvas turn a press into a value; and
> `Dom::listen` gives a web piece the shim's event wiring that the built-in kinds already had.
> [docs/color.md](docs/color.md) records what a native pick can carry that `Color` cannot — wide-gamut
> spaces, the authoring model, dynamic system colors — and proposes what to do about it.

### B.8 SwiftUI embedding (user views inside a Day app)

> [!NOTE]
> **Shipped (2026-08)** as `crates/day-piece-swiftui` + build support ([docs/swiftui.md](docs/swiftui.md)). An app
> points `[package.metadata.day.ios/macos].swift-packages` at a local SwiftPM package; day-build
> scans its public `View` structs (text parse of a documented subset, validated by the Swift
> compile of the generated glue) and emits typed constructors (`crate::swiftui::MyView(…)`,
> arguments `IntoReactive` — the res::str model applied to views), while `day build` generates
> `@objc(DayView_<Module>_<View>)` provider classes wrapping each view in `NSHostingView` /
> `UIHostingController`. The providers subclass a hand-written escape hatch
> (`DaySwiftUIProvider` + `swiftui("name")`) that remains public for views the subset can't
> express. Params ride one JSON string; reactive changes swap `rootView`, and SwiftUI diffing
> preserves `@State`; an opt-in `.state_key(…)` retains the hosting view across unmount/remount,
> so `@State` also survives tab switches and page navigation. This shipped the
> `[package.metadata.day.macos]` leg (§15.2) — the first
> Swift compilation on a cargo-driven target — and the provider naming deliberately carries no
> Apple structure so an android-material Compose leg (`Class.forName` + `AbstractComposeView`) stays
> possible. First consumer: Day-Showcase's Benchmark page, hosting the SwiftUI twin of the
> Day-Bench Grids benchmark beside the Day-native one under a segmented picker.

---

# Appendix C — dayscript reference (v1)

> [!NOTE]
> **Status: rewritten to the shipped catalog** (`day-script`'s `Step` enum is normative; the
> website's dayscript page is the tutorial form). The designed catalog was larger in some
> directions (locator qualifiers, `clear`/`key`/`scroll_to`/`repeat` blocks/`run_flow`,
> runner-executed `launch`/`terminate`, native-injection tiers) and smaller in others — the
> shipped one gained navigation, dialogs, and focus steps the design predates. Unshipped
> designed steps return "unknown step" errors, exactly as the step-tier plan intended.

Scripts are YAML: `name`, `description`, and a `flow:` list of steps. Any string in a step may
carry `${project}`, which the CLI expands to the absolute path of the project root before the
step reaches the engine — the way a script names a fixture that lives in the REPOSITORY
(`respond: { path: "${project}/tests/data/sample.opml" }`), so a run works on any machine and
on CI. Test resources belong in the repository for exactly this reason; a path into a
developer's home directory compiles and runs nowhere else. Every element reference
is a Day `.id()` ([§5.5](#55-node-identity-ids-and-the-element-index)). Steps whose failure may resolve with time (element not found yet,
assertion pending) retry within a bounded implicit wait (5 s default) — no sleeps in
well-written scripts; `pause` exists for demos and settle-time.

`day launch` enables memory profiling by default (`--memory-profile=false` disables its
summary). Native apps sample once per second into constant-space, process-global statistics,
and append min/max/average/end MB to the normal lifecycle exit log. This never accesses TLS
or reactive state from the sampling thread. Abrupt termination cannot deliver that exit log;
a scripted launch also prints its host-collected statistics, marked as the last observation
when the connection is lost. Browser tab closure cannot deliver a process-exit summary.

Scripted launches with profiling, or with host `DAY_SCRIPT_REPORT=1`, save a version-1 JSON
report for **each script invocation** under `build/day/reports/dayscript/` (respecting
`DAY_BUILD_DIR`/flavors). Retries have unique run ids; scripts, device profiles and variants
never overwrite one another. Reports include script/name, target, locale, variant, flavor,
CI run/attempt, allowlisted host hardware and selected device facts, elapsed milliseconds,
step results/counts, status/error, and timestamped memory samples plus min/max/arithmetic
sample mean/end bytes. Failed hardware probes yield null, not an inferred device identity.
The CI matrix's requested profile is retained separately from observed hardware facts.

The authenticated `memory_watch {interval_ms}` transport control enables unsolicited
`Reply.memory_sample` messages (100–60000 ms; zero stops); it is runner control, not a UI
operation. Native sampling runs off the UI thread, sharing a locked socket writer with ordinary
replies. Web sampling uses a main-loop timer and can be delayed by a blocked/throttled browser.
A dedicated host reader demultiplexes samples from replies and checkpoints JSON immediately,
including during pauses, long UI steps and device captures. Stop sends a final sample before
acknowledgment. The host interval is `DAY_SCRIPT_MEMORY_INTERVAL_MS` (default 1000).

Reader teardown cancels the worker and shuts down both socket directions before joining it,
so the engine sees EOF even while the runner retains a writer clone. A 250 ms socket poll
bounds idle-worker cancellation on Windows; the channel's separate reply deadline still
honors the step/startup budgets above. Partial replies remain byte buffers across polls,
including split UTF-8 characters. `script_report` tests cover idle-peer teardown, fragmented
replies, and telemetry checkpointing; the stop/continue flow test also exercises cleanup.
On Windows, the reader also treats `WSA_IO_PENDING` (997) as a pending read, preserving
partial UTF-8 frames and the existing reply deadline. It neither replays commands nor
turns connection-reset errors into retries; the fragmented-read regression covers both.

The Showcase network page ties its statistics sampler, HTTP operations and WebSocket tasks to
their reactive scope with task-handle cleanup. Leaving the page or replacing an operation cancels
pending futures so they cannot resume against disposed signals; a detached sampler must not keep
reading a page-owned session after navigation. The network page's scope-disposal regression
verifies that cleanup drops pending work and marks its task finished.

In-process dayscript playback checks pause and stop after its inter-step delay, immediately
before dispatch. A pause arriving during that delay must hold the next step; otherwise a final
step could execute while paused, clear the transport state and remove the Resume command.
`record::tests::playback_honors_pause_and_stop_during_the_step_delay` uses a controlled sleeper
to cover both transitions without timing races or a live UI dispatcher.

The CLI's dayscript port selection probes up to 100 ports in a PID-based range below Linux's
default ephemeral floor (32768), choosing the first successful bind or falling back to the base
when all probes fail. The probe closes its listener: it observes availability without reserving
the port until the engine starts, and it cannot observe listeners inside a separate device.
`script::port_tests` injects synthetic occupancy to verify first-free selection, the bounded
search and fallback without racing other tests or processes for a socket after releasing it.

CI merges partial conformance results after failed test legs, but skips aggregation when
the conformance workflow itself never ran because a prerequisite failed. Android rebuild
failures retain both native libraries for comparison; upload paths are canonicalized before
passing them to the artifact action, including when the scaffold path contains spaces.

Every checkpoint is written to a temporary file then atomically renamed. On a normal return,
reports finish as passed/failed; transport errors finish as interrupted, and unstarted scripts
remain not_run. A killed CLI leaves a running checkpoint and its current step; consumers must
label it interrupted, never passed. End means the last observed reading, not a claim about
memory at the instant of a crash; sampled maxima are not continuous peaks. Unsupported older
engines still run scripts and report unavailable profiling explicitly. A variant relaunched
after the emulator image's known crash (§14.3) marks both attempts' reports with a top-level
`relaunch` object: `{attempt: 1, superseded: true, signature, reason}` on the interrupted one
and `{attempt: 2, superseded: false, signature, reason, after: [run_id…]}` on the relaunch,
whatever its outcome. A report the crashed launch never started (`not_run`) carries no mark.

`daybrite/actions` uploads these reports with `always()` independently of its default-true
`dayscript_report_summary` input. A dependent summary job also uses `always()` and downloads
reports after all build matrix legs finish, including failures. Its tables group by script and
keep each target/device/variant/retry separate, with sample statistics, duration, step counts,
and hardware. Job manifests expose missing/unstarted runs; malformed/missing artifacts are
reported rather than hidden. Disabling the summary does not disable collection or upload.
No workflow can recover artifacts from a destroyed runner that cannot execute its upload.

Regression coverage includes `day-script::memory_watch` socket tests, `day-cli::script_report`
checkpoint/transport tests, core profile statistics and CLI option parsing, plus the actions
summary/workflow tests. The engine only sends telemetry after explicit authenticated opt-in,
so existing `day drive` and older clients retain their single-reply protocol.

`memory_usage` samples `day_core::lifecycle::resident_memory()` once inside the app,
logs decimal MB and exact bytes in both the app log and the runner output, and returns
`data: {bytes, limit_bytes, metric, message}` (also available through `day drive`). Its
threshold is checked against exact bytes: equality passes, exceeding it fails without retry.
An unavailable reading fails explicitly, even for a report-only step. This is a snapshot,
not a peak or a continuous monitor; precede it with `wait_idle` when settling is desired.
Apple uses physical footprint (resident size fallback); Linux/Android/HarmonyOS use RSS;
Windows uses working set; web uses Wasm linear memory only, excluding JS/DOM/browser memory.
Native measurements cover the current process, excluding WebView/helper processes.

Size strings are case-insensitive: `K`/`KB`, `M`/`MB`, `G`/`GB`, `T`/`TB` are decimal;
`KiB`/`MiB`/`GiB`/`TiB` are binary. Fractions are accepted only when they resolve to whole
bytes. Negative, invalid and overflowing sizes fail document validation before execution.
A bare step has no limit. Existing host target gates support independent budgets without
changing the wire protocol's target resolution:

```yaml
- memory_usage: # Log on every target, without a limit.
- memory_usage: { fail_if_above: 250MB, only_on: [ios, android, harmony] }
- memory_usage: { fail_if_above: 1G, only_on: [macos-appkit] }
```

Unlisted targets in the gated checks remain unconstrained. Gates belong to the YAML host
runner; direct protocol/in-process playback supplies the already-selected limit.
Regression coverage lives in `day-script-protocol/tests/memory.rs`, `day-script/src/memory.rs`,
and `day-cli`'s `memory_budgets_are_target_gated_and_count_as_non_retryable_failures`.
The Showcase walkthrough samples after groups of screens and ends with a `1G` budget.

| step | fields | notes |
|---|---|---|
| `wait_for` | `id`, `timeout_secs?` | until the element has a visible frame; `timeout_secs` raises the implicit wait for elements gated on slow work (a login round-trip, a first sync) |
| `wait_idle` | — | flush the reactive drain and wait for native transitions |
| `memory_watch` | `interval_ms` | transport reporting control; 100–60000 ms starts background samples, zero sends a final sample and stops; not an in-process playback operation |
| `memory_usage` | `fail_if_above?` | log current app memory; optional limit accepts integer bytes or strings such as `500MB`, `1G`, `512MiB`; strictly above fails immediately (no retry); use `only_on`/`skip_on` for per-target budgets |
| `tap` | `id`, `repeat?`, `at?`, `modifiers?`, `if_present?` | waits for native settling, a nonzero frame, and enabled state; then delivers `Pressed` AND a gesture `Tap` at `at` (default the node's center); `modifiers: [shift]`/`[primary]`/`[alt]` stand held keys in through `day::modifiers()` while dispatching; `if_present: true` skips an absent node after settling (for fixture cleanup; wait for its containing screen first) |
| `drag` | `id`, `from`, `to`, `steps?`, `modifiers?`, `velocity?` | a whole gesture in the element's own coordinates: `Began` at `from`, `steps` (default 4) `Changed` samples along the way, `Ended` at `to`. `modifiers` are held for every phase — a drag reads them once, when it starts. `velocity: [vx, vy]` is the release velocity a platform recognizer would report (points per second); without it an injected drag measures zero |
| `hover` | `id`, `at?` \| `leave?` | the pointer entering the element at `at` (its center when omitted), or leaving it (`.on_hover`) |
| `press` | `id`, `at?`, `release?` | the pointer going down on the element, or with `release: true` the press ending (`.on_pressed`, `.interaction`) |
| `long_press` | `id`, `at?` | a long press at `at` (`.on_long_press`) |
| `double_tap` | `id`, `at?` | a double tap at `at` (`.on_double_tap`) |
| `touches` | `id`, `points`, `phase?` | one touch event carrying a contact per point, ids from 0, all in `phase` (`began` by default, `moved`, `ended`, `cancelled`) (`.on_touches`) |
| `pointer` | `kind` | the input kind changing to `touch`, `mouse` or `stylus` (`day::primary_pointer()`) |
| `drop` | `id`, `files?`, `text?`, `at?`, `phase?` | a drag session over the element's drop target carrying files (as `text/uri-list`) and/or text: `drop` (the default: hover, then deliver), `enter` (hover only) or `leave`; calls the target the app declared, not the platform's drag session |
| `pan` | `id`, `by`, `steps?` | a two-finger pan: `Began`, `steps` (default 4) `Changed` samples whose incremental deltas add up to `by`, `Ended` (`.on_pan`) |
| `pinch` | `id`, `scale`, `steps?` | a pinch centered on the element: `Began` at 1, `Changed` samples toward `scale`, `Ended` at `scale`, cumulative as the platforms report it (`.on_pinch`) |
| `rotate` | `id`, `rotation`, `steps?` | a two-finger turn centered on the element: `Began` at 0, `Changed` samples toward `rotation` (radians, clockwise positive), `Ended` at `rotation`, cumulative as the platforms report it (`.on_rotate`) |
| `key` | `key`, `id?`, `modifiers?`, `phase?` | a non-text key (`Event::Key`, web `KeyboardEvent.key` names — `ArrowRight`, …; `phase` is `down` by default, `repeat` for auto-repeat, `up` for the release that `.on_key_up` hears) delivered the way the platform delivers one: to the named piece, or to whatever holds FOCUS. Pair it with `focus:` to drive the whole route; with nothing focused and no `id` the step fails rather than dropping the key — [docs/menus.md](docs/menus.md) |
| `input` | `id`, `text?` \| `key?` + `args?` | `key:` resolves a Fluent key in the run's locale — locale-portable typing |
| `submit` | `id` | delivers `Event::Submitted` — the scripted stand-in for Enter in a `text_area` `.on_submit` (or a field's return key) |
| `set_value` | `id`, `value` | sliders et al. |
| `toggle` | `id`, `value?` | omitted value = flip |
| `select` | `id`, `index`, `if_present?` | pickers/tabs/list selection; `if_present: true` skips an absent element once UI transitions settle, for a control only some layouts have (a phone's pane switcher) |
| `activate` | `id`, `index` | invoke a list row without changing selection; out-of-range indices are ignored |
| `reorder` | `id`, `from`, `to` | drag-reorder a list row through the guard → commit seam ([docs/list.md](docs/list.md)); a guard denial fails the step, non-retryably. On a regrouping sidebar the row may cross header rows: down onto a header is that section's first row, up onto one the end of the section above ([docs/navigation.md](docs/navigation.md#moving-rows-between-sections)) |
| `delete_row` | `id`, `row` | delete a list row through the same guard → commit path a native swipe takes ([docs/list.md](docs/list.md)); a guard refusal fails the step, non-retryably |
| `swipe_row` | `id`, `row`, `edge?`, `action?`, `label?`/`key?` | activate a row's swipe action through the offer → commit seam ([docs/list.md](docs/list.md)): `edge` defaults to `trailing`, `action` to 0 (the full-swipe button); `label:`/`key:` (Fluent, run-locale) pins which button may be pressed — a mismatched offer refuses the press, leaving state untouched |
| `web_eval` | `id`, `script`, `contains?`, `text?`, `timeout_secs?` | evaluate JavaScript in a web-view node and assert on the result ([Web view scripting](docs/webview.md#javascript-interaction)) — proves a page RENDERED where `assert_visible` only proves the native view exists; retryable while pending/throwing/mismatching; `timeout_secs` raises the engine and runner wait budgets for cold browser startup or slow page loads (tested by `web_eval_honors_its_own_timeout`); gate with `only_on:` to the backends whose eval arm exists |
| `expand` | `id`, `row`, `expanded?` | disclose/collapse a tree row by its `.row_id` string — emits the same `TreeExpanded` a native disclosure does ([docs/tree.md](docs/tree.md)); omitted `expanded` = true |
| `tree_move` | `id`, `row`, `parent?`, `index?` | move a tree row through the guard → commit seam ([docs/tree.md](docs/tree.md)): absent `parent` = the root, absent `index` = dropped ONTO the parent; a guard denial fails the step, non-retryably |
| `menu` | `id` \| `item` \| `key`, `path?` | invoke an app-menu action. `id` names the item the app named with `MenuEntry::id` — the address that survives a locale change or a moving check mark, and the one to prefer; `item` matches a literal label, `key` a Fluent key (locale-portable; the auto Preferences/New Window items resolve by `day_preferences`/`day_new_window` even with no app menu). `path` narrows by ancestor submenu, each entry matching a literal label or a Fluent key — [docs/menus.md](docs/menus.md); a disabled item is retried until it enables or the step's wait runs out, as a disabled `tap` target is |
| `context_menu` | `id`, `item_id` \| `item` \| `key`, `path?`, `if_present?` | choose an item from the element's context menu (`.context_menu`, `.context_menu_fn`; a provider is asked at the element's origin), or from a `menu_button`'s menu when `id` names one, addressed as `menu` addresses one; `if_present` skips an absent element once the UI settles, as `tap`'s does. Day keeps each node's menu as the app gave it, so this runs the item's action the way the native choice would, without the native menu opening — [docs/menus.md](docs/menus.md); a disabled item is retried until it enables or the step's wait runs out, as a disabled `tap` target is |
| `toolbar` | `item`, `text?` \| `key?` + `args?` \| `on?`, `submit?` | drive a toolbar item by its id (`day::search` reaches the search field inline too, where a phone's bar holds none): bare = run a button's command, `text` types into a search item (`key` types a Fluent key resolved in the run's locale instead — locale-portable, as `input` takes one) and `submit: true` then submits it as its Return key does, `on` sets a toggle. Resolves against the window's COMPOSED bar, so it reaches only what is on screen — a list pane's command needs that list showing. Goes through the same dispatch the native control fires, so it exercises the app's wiring but does NOT prove the widget drew — [docs/toolbars.md](docs/toolbars.md) |
| `close_window` | `window` | close the secondary window opened under this key through the async confirm → teardown path ([docs/windows.md](docs/windows.md)); already-closed is a success |
| `focus` | `id`, `focused?` | drives the REAL `Toolkit::focus` duty (keyboards engage); `focused: false` resigns ([docs/focus.md](docs/focus.md)); then waits up to about a second for the toolkit's own focus report, which XAML delivers as a queued routed event, so the app's reaction to the focus lands before the next step types |
| `scroll_to` | `id`, `edge?` \| `x?`+`y?` | `edge: top\|bottom\|leading\|trailing` or an offset drives a `scroll` piece, and `top\|bottom` a `list` through `list_scroll`; bare `id` reveals that element in its nearest scroll, or the list row it sits in ([docs/scroll.md](docs/scroll.md), [docs/list.md](docs/list.md)); unanimated |
| `navigate` | `route` | reset-to semantics; `""` = root ([docs/navigation.md](docs/navigation.md)) |
| `deep_link` | `url` | deliver a deep-link URL in-process: the URL maps to its route through the same `day_spec::route_of_url` every platform intake uses, then navigates — a warm OS delivery minus the OS (which is the launch runner's tier; [docs/deep-links.md](docs/deep-links.md)) |
| `nav_back` | `native?` | pop one level through Day's rail, or run the app's `on_system_back` handler when nothing pops; `native: true` presses the platform's own back (`Toolkit::native_back`) so the backend's user-back path runs, the handler's included — mobile only, tolerated where the width class never pushed ([docs/navigation.md](docs/navigation.md)) |
| `assert_route` | `route` | current path |
| `assert_visible` | `id` | realized with a nonzero frame |
| `assert_missing` | `id` | the id is NOT in the tree — the assertion for a subtree a `when` has not mounted (a property row that does not apply). `assert_visible` cannot express it: a missing id is an error there |
| `assert_hidden` | `id` | the element is not on screen: missing, with an empty frame, or reported hidden by its native widget. For what a toolkit hides rather than removes (a collapsed inspector pane), where `assert_missing` would see it present |
| `assert_text` | `id`, `text?` \| `key?` + `args?`, `timeout_secs?` | FSI/PDI-normalized ([§12.2](#122-api)); `timeout_secs` raises the implicit wait for text that changes after slow work; a canvas's text is its accessibility value, else its label |
| `assert_value` | `id`, `value` | typed per piece kind: toggle = bool, slider = number, field = string |
| `assert_focused` | `id`, `focused?` | reads the probe's focus mirror; retryable |
| `dialog_mode` | `mode: scripted` or `native` | select presentation policy before opening Day dialogs/file pickers; switching with unanswered requests fails ([docs/dialogs.md](docs/dialogs.md)) |
| `assert_presented` | `title?` | a Day presentation request is pending (native or scripted); not a native-window visibility assertion |
| `assert_not_presented` | — | no Day presentation request remains unanswered; not an OS-window dismissal assertion |
| `respond` | `button?` \| `text?` \| `path?` \| `dismiss` | answer the open modal / file picker |
| `a11y_audit` | `id?` | diff the NATIVE accessibility tree against Day's expectations ([§13](#13-accessibility), [§14.2](#142-the-embedded-engine)) |
| `assert_frame` | `id`, `width?`, `height?`, `x?`, `y?`, `relative_to?`, `tolerance?` | check an element's frame in points (origin relative to `relative_to`'s, or the window content's), in Day's layout and, where the toolkit reads it back, natively; an unread native frame is listed in the reply's `data` ([docs/testing.md](docs/testing.md)) |
| `assert_displayed` | `id`, `opacity?`, `tx?`, `ty?`, `width?`, `height?`, `background?` (`#rrggbb`), `tolerance?` | what the element shows at this moment, an animation's in-between state included (`Toolkit::read_displayed`): opacity (the element's times its ancestors'), translation (the element's plus its ancestors'), frame size, and the nearest background color, each within `tolerance` in its own unit (opacity and color channels 0.05, points 1); read once, never retried; a field the toolkit cannot observe is listed as unread in the reply's `data` ([docs/testing.md](docs/testing.md), [§8.4](#84-animation-and-display-frames)) |
| `sample_pixel` | `id`, `x`, `y` (fractions of its frame), `color` (`#rrggbb`), `tolerance?` (default 64), `more?` (further `{x, y, color}` points) | the color at each point of one in-process capture, decoded by the engine's own PNG reader; unread where the toolkit has no capture ([docs/testing.md](docs/testing.md)) |
| `assert_opened_url` | `url` | the app asked to open `url` during the run; while `run_tests` runs, `open_url` records instead of opening ([docs/testing.md](docs/testing.md)) |
| `assert_announced` | `text` | the app announced `text` to the screen reader during the run (`day::announce`); the announcement still reaches the toolkit ([docs/testing.md](docs/testing.md)) |
| `assert_native` | `id`, `text?`, `number?`, `checked?`, `enabled?`, `visible?` | compare the NATIVE widget's own state (`Toolkit::read_native`) with the fields given; a field the toolkit cannot read passes and is listed as unread in the reply's `data`; `enabled` is checked against Day's tree too ([docs/testing.md](docs/testing.md)) |
| `tests` | — | the registered `#[day::test]` cases (name, kind, what each proves) in the reply's `data` ([docs/testing.md](docs/testing.md)) |
| `run_tests` | `filter?`, `shots?`, `timeout_secs?`, `case_timeout_secs?` | run the matching cases as one main-loop task, each drive op the dayscript step it names, each GUI case's page shown alone by the app's `test_host`, a panic or a case past its limit (30 s default, `0` none) failing that case only; retryable while running; the reply's `data` is the report the runner prints and writes as `conformance.json` ([docs/testing.md](docs/testing.md)) |
| `assert_no_placeholders` | `allow?` | fails if any kind rendered a `⟨kind⟩` placeholder — the one gap no screenshot or other assertion can see. `allow` is the per-target ledger; the generated [docs/coverage-matrix.md](docs/coverage-matrix.md) is its static twin |
| `screenshot` | name, `window?`, `title?`, `caption?`, `source?` | waits for `ui_idle`; `window` captures the secondary window opened under that key ([docs/windows.md](docs/windows.md)). Desktop captures in-process; macOS GTK first captures the composited native window and crops to the widget so embedded Cocoa views are included (GTK widget rendering remains the offscreen fallback). A device or simulator uses the platform's screen capture, falling back to the in-process one ([docs/window-image.md](docs/window-image.md)). On Android, window checks before and after capture refuse ANR/crash dialogs and failed probes; emulators first try dismissal. Unsafe device captures fall back to the app view, and total capture failure fails the step without retaining a stale PNG. `title`/`caption` (plain string or locale-keyed map) and `source` are runner-side gallery metadata (§14.7) — stripped before the engine, folded into the target's gallery.json; the retired `store` key is stripped with a warning |
| `pause` | `secs` | demos only |
| `size_class` | `width`, `height?` | REPORT a size class the window is not actually at, so a nav host re-presents and a piece reading `day::size_class()` rebuilds. Changes no pixels — a screenshot after it shows the new layout at the old size. The forced class holds through the backend's own reports until `width: auto` (or a `resize:`) restores what the backend reports ([docs/size-classes.md](docs/size-classes.md)) |
| `resize` | `width`, `height`, or `auto` | `size_class`'s complement: change the window's REAL geometry. Runner-side first (a device's window belongs to the system — android-material drives `adb shell wm size`), then the engine half waits for the app to report the new class. A target with no host-side lever FAILS the step rather than passing one that moved nothing ([docs/size-classes.md](docs/size-classes.md)) |
| `expect_exit` | `within?` | MUST be last: tolerates the app terminating — a dropped connection within `within` s (default 15) is success, surviving is failure. Runner-side; drives crash-reporting tests ([docs/break.md](docs/break.md)) |

Acting steps synthesize Day events (`tap` = the action path, `input` = the controlled-text
path) on the main thread between flushes — deterministic and toolkit-uniform, per DP-13. The
bundled Chromium driver grants clipboard read/write permissions for the test origin because
engine-driven Edit commands have no browser user gesture. They still use the real browser
clipboard; interactive launches retain the browser's permission policy ([docs/web.md](docs/web.md)). The
web byte clipboard adapter waits for preceding writes before programmatic reads, preserving
Copy → Paste ordering without a timer. Native paste events retain their captured payload and
do not wait; write failures cannot poison later reads. The promise-ordering regression in
`scripts/ci/webdom-clipboard-test.mjs` runs in the web-dom CI job ([docs/clipboard.md](docs/clipboard.md)). The
`focus` step is the deliberate exception that drives a real toolkit duty. `tap` checks the
control's enabled state and nonzero frame after native navigation settles. Occlusion checks
and automatic scrolling are not implemented; scripts scroll explicitly.

Any step may carry `skip_on: [<target-or-toolkit-or-platform>, …]` (2026-07): the RUNNER drops it on the
named targets before sending, so one script drives every platform while staying honest about
genuinely absent capabilities (the showcase walkthrough skips its file-picker and
loopback-HTTP steps on `web-dom` — [docs/web.md](docs/web.md)). Its mirror `only_on: [...]` (2026-07) runs a step
ONLY on the named targets, for a step whose expectation is per-target — the walkthrough's
`assert_no_placeholders` allow-lists differ sharply between, say, `macos-appkit` (none) and
`web-dom` (six). A token is a target name, a toolkit, or (2026-09) a platform — the target
name's first part, `ios`, `android`, `macos`, `linux`, `windows`, `harmony`, `web` — which is
what lets a step opt IN by where it belongs (`only_on: [ios, web]`) rather than opt out toolkit
by toolkit; a token naming none of these is warned about as a misspelling. Both gates also match the build flavor ([§16.6](#166-build-flavors)) as
`flavor:<name>`, with `flavor:none` standing for the base app, so one walkthrough covers a
flavored build and the plain one: the step that asserts the base title carries
`skip_on: [flavor:custom]` among its own fields, the one that asserts the flavor's carries
`only_on: [flavor:custom]`. They match an environment variable too (2026-10): `env:<NAME>` holds
while NAME is set to anything but empty, `0`, `false`, `no` or `off`, read from the run's
`--env NAME=…` (CI's `launch-env`) before the CLI's own environment, so a script can make a
section switchable without naming targets (the showcase walkthrough's Physics walk carries
`skip_on: [env:SHOWCASE_SKIP_PHYSICS]`). Day and Showcase CI set that switch only for the
Android `day-ci-medium-tablet` AVD, detected in `script-setup` after boot. Its known Physics
animation hang remains unresolved; the skip is reported as a warning and retains coverage on
phones and other platforms. Local runs leave the switch unset unless explicitly requested.
And (2026-11) they match the run's layout direction as `rtl` or `ltr`, from the language of the
run's locale (`--locale`, else the app's default locale), by the same language list as
`day_core::direction_of_locale`: a step whose expectation depends on reading direction (an
arrow key that moves toward the end of a mirrored row) carries `skip_on: [rtl]` beside a
mirrored copy under `skip_on: [ltr]`.

---

# Appendix D — `day` CLI transcripts

> [!NOTE]
> Illustrative (paths/versions/timings are representative, not verbatim); `day --help` and
> docs/cli.md (website) are authoritative.

```
$ day doctor
day 0.0.9 · project fieldnotes · targets: macos-appkit, ios-uikit, android-material
✓ rust        1.89 (rustup) + targets aarch64-apple-ios-sim, aarch64-linux-android
✓ xcode       16.3 · simulators: iPhone 16 (booted)
✗ android     JDK 26 found — AGP requires ≤21    → brew install openjdk@21
✓ gtk4        4.16 (homebrew) · pkg-config OK
! qt6         not found — target macos-qt disabled  → brew install qt@6

$ day launch -t macos-appkit -t ios-uikit -t android-material
  macos-appkit    cargo build … ✓ · launched
  ios-uikit       xcodebuild … ✓ · installed → launched on iPhone 16
  android-material  gradle :app:assembleDebug … ✓ · adb install → launched on emulator-5554

$ day launch -t ios-uikit --locale fr --script dayscript/walkthrough.yaml
  … ✓ 208/208 steps · 20 screenshots → build/day/screenshots/ios-uikit/fr/

$ day drive -t macos-appkit --steps-json \
  '[{"navigate":{"route":"controls"}},{"tap":{"id":"increment-button","repeat":2}},
    {"assert_text":{"id":"counter-label","key":"counter_value","args":{"count":2}}}]'

$ day lint
✓ no lint findings

$ day pack -t macos-appkit --profile release
✓ build → sign (Developer ID …) → notarize → build/day/dist/Fieldnotes.dmg
```

---

# Appendix E — Implementation notes for the builder (historical)

> [!NOTE]
> The build happened; these notes guided it. Kept because they explain the port order and the
> "copy pane's FFI verbatim" strategy that made eight backends tractable. Items that changed
> in flight: `day-meta` became day-cli's `meta` module + `day-build` ([§17.5](#175-metadata-conveyance-daytoml--each-build-system)); the
> registrant/aggregator codegen is the [§15.2](#152-package-layout-and-aggregation) metadata mechanism; the dayffi/piece-ci items were
> superseded ([§15.3](#153-dayffi-the-c-abi-superseded--never-built)).

1. Port order for `day-reactive`: start from `pane-graph` (arena, Copy handles, push-pull,
   batching) and add scopes/ownership, `Setter`, `watch`, and `bind` (floem `create_updater`
   semantics). Property tests for diamond deps, disposal-during-drain, write-during-drain,
   setter-after-dispose, the fixpoint re-run cap, and the reentrancy echo case ([§4.4](#44-events-and-controlled-inputs)).
2. `day-mock` op-log format is the contract for M1's "exactly one op per state change" **and
   "bounded measure calls"** tests — design it for golden-file diffs from day one.
3. Backends: copy pane's working FFI verbatim where possible (objc2 class registration pitfalls,
   `MainThreadOnly` app delegates, GTK layout-manager shrink fix, Qt/WinRT shim build scripts,
   Android absolute-layout ViewGroup + single JNI trampoline); the Day deltas are:
   measure-with-proposal, scroll protocol, a11y props, DrawOp replay, snapshot, adopt, lifecycle
   hooks, and the enqueue-only sink contract.
4. Keep `day-spec` additive-only from M2 onward (every new duty defaults to
   no-op/`Unsupported`); backends live in-tree but must compile against the spec's published
   semver. DP-16 (unified `ItemSlot`) and DP-23 (native navigation containers) are resolved — the
   freeze is unblocked; validate the `ItemSlot` contract on day-mock in M1–M2 as specified.
5. Implement `day-meta` before the CLI (the `day` crate's build script needs it at M2; the CLI
   reuses it at M4). Registrant/aggregator codegen ([§8.2](#82-the-open-renderer-registry), [§15.2](#152-package-layout-and-aggregation), [§15.3](#153-dayffi-the-c-abi-superseded--never-built)) is one subsystem — build
   it once with three emitters (Swift/C, Kotlin, Rust).
6. Every CI-critical toolchain fact (JDK version, `GSK_RENDERER=cairo`, rustup-not-homebrew,
   `aarch64-apple-ios-sim`, Gradle configuration-cache, `ENABLE_USER_SCRIPT_SANDBOXING`) is
   encoded in `day doctor` checks *and* asserted in CI, never tribal.
7. piece-ci runs the dayffi ASAN ownership-round-trip suite and the v1-pinned ABI cell from the
   first tier-2 piece onward ([§15.3](#153-dayffi-the-c-abi-superseded--never-built), [§20](#20-continuous-integration)).

### Undo group lifetimes across gestures

`day-model` exposes `UndoStack::begin_group(label) -> UndoGroup` for interactions
whose durable edits span multiple event turns. A depth count suppresses turn-end
sealing; nested closure groups join the outer label, and dropping the last guard
seals the unit. Empty groups clear their label without creating history. The guard
owns a stack clone, and its lifetime must cover only the interaction because all
watched edits during it join the unit. Day-Sketch uses this for creating exact node
copies at Option/Alt-drag start and committing their final position at release.
See [docs/model.md](docs/model.md#undo-groups-spanning-input-events) and
`crates/day-model/tests/undo.rs` for the contract and regressions. This is platform
independent; no toolkit-specific behavior changes.

Undo and redo return `false` while a group is active, preventing replay from invalidating
a live gesture. They become available again after its final guard drops.

### Bitmap teardown order at process exit

Core's safe-area seed, conformance runner, launcher shortcuts, and status items share
the existing `tls_root!` store through `tls_slots!`. Their initializers only construct
empty state; they do not access the root recursively. This avoids separate pthread
keys on Android and keeps their lifetime tied to the core root. It also avoids the
cross-target Clippy false positives on standalone const `thread_local!` declarations
without suppressing the lint.
`day-pieces` also shares one `tls_root!` between navigation state and the app-menu and
Dock-menu scope slots. The menu slots hold `Copy` scope handles in cells; replacement takes
the old handle before disposing it, so cleanup can reenter the shared store without a live
mutable borrow. Slot initialization only constructs empty state.
`day-toolkit-arkui` keeps all of its module state in one `tls_root!` the same way: OpenHarmony's
musl has the same 128-key table, and the in-process WebView takes its own keys from it.

Native Quit can destroy toolkit TLS before the reactive arena releases its cached
`Bitmap` handles. AppKit, GTK, and Qt image release therefore use fallible registry
access. GTK/AppKit registry destruction releases its images; Qt skips its C++ image
registry once toolkit TLS teardown has begun, leaving final reclamation to the native
registry's lifetime. Core also treats destroyed TLS as an absent tree so handles
dropped later do not access its dead root. The shared
`tls_root!`/`tls_slots!` macros expose `try_tls_root`/`try_with` for these destructor
paths while normal `.with` access retains its strict contract. See
[image shutdown semantics](docs/images.md#image-handles-during-thread-shutdown) and
the subprocess regressions in `day-core`, `day-toolkit-appkit`, `day-toolkit-gtk`, and `day-toolkit-qt`.
GTK/Qt tests release an image from a capture owned by their own TLS group, ensuring
the registry is unavailable without relying on cross-platform TLS destructor ordering.
Runtime image ownership and deferred releases are unchanged; this fix changes no
drawing or persistence API.

The core regression stores a bitmap in a pending callback owned by the core TLS root.
Dropping that callback during root destruction verifies that root access fails and bitmap
release completes. It also confirms that the destructor ran. This avoids assuming reverse
initialization order for unrelated TLS keys, which failed in the Windows GTK and Qt jobs;
production teardown behavior is unchanged.


### Typed clipboard representations

`day-part-clipboard` now exposes a single logical clipboard item with alternate MIME/byte
representations (`Content`, `Representation`). `day::clipboard` re-exports the API;
existing text functions remain available. Reads/writes start at the call site and return
local futures so the browser can capture a live clipboard event before its lifetime ends.
On iOS, typed reads run on the bounded blocking pool with their own autorelease pool;
`UIPasteboard` can wait for an external provider or paste authorization, so evaluating the
read synchronously before returning its future can deadlock the UI. The legacy synchronous
text helper retains its synchronous contract.
Writes report accepted MIME types, rather than claiming every platform supports arbitrary
formats, and reads negotiate in caller preference order. There is no stale-copy fallback
in the new API. Apps defer Cut deletion until successful publication.

AppKit canvas Paste validation checks for any advertised pasteboard type, alongside the
canvas's `can_paste` flag, so binary content can enable Paste. It no longer reads or imports
`NSPasteboardTypeString`; keeping the obsolete import breaks builds with warnings denied.

Apple platforms use native binary pasteboard values, Android uses a contributed read-only
URI provider backed by private cache files, Windows uses registered formats and an exact
length companion, Linux uses session clipboard tools, and HarmonyOS uses UDMF byte records.
Linux text and binary writes select the session's tool before executing: `wl-copy` first when
`WAYLAND_DISPLAY` is present, otherwise `xclip` first. The other tool runs only if the first
write fails; a successful write does not also publish through the fallback.
The web adapter owns asynchronous request state and late completion buffers. Resource,
format, permission, and native conversion limitations are explicit in
[docs/clipboard.md](docs/clipboard.md#typed-binary-content), along with regression entry
points and the local verification matrix. Day-Sketch publishes editable SVG alongside
native image representations and decodes foreign image bytes into SQLite-backed nodes.
UIKit canvas replay uses UIImage's explicit blend/alpha overload so copied image opacity
is reflected visually as well as preserved in the model.

General transfer implementation is underway; the full delivery plan remains in
[docs/drag-and-drop-plan.md](docs/drag-and-drop-plan.md). `day::transfer` now defines ordered
items with alternative MIME byte representations, a frozen source offer, target-local
hover policy, and owned drop receipt. A drop target is one builder value (`DropTarget::new(types)`
with `.accept`, `.on_enter`, `.on_leave`, `.on_drop`); the enter and leave callbacks are derived
in day-spec from the backend's `proposal`, `leave` and `deliver` calls, and every enter is paired
with one leave. `.on_files_dropped(f)` is the short form for files. `.drag_source(...)` and `.drop_target(...)` attach
native hosts; scoped guards reject callbacks after disposal and enter the owning reactive
scope for source, policy, and receipt callbacks, preserving per-window ambient state. Hover and drop both consult
the guard, and a guard cannot select an operation absent from the native allowed mask.

AppKit uses native dragging sessions/pasteboard items, GTK uses content providers and
asynchronous drop streams, Qt uses QDrag/QMimeData, and Web uses native HTML events.
UIKit uses UIDragInteraction/UIDropInteraction and NSItemProvider byte loads; Android uses
startDragAndDrop with read-only ContentProvider URI grants; ArkUI uses native drag events and
UDMF records. XAML uses DataPackage streams and native drag deferrals (Windows validation
pending). The adapters transport a bounded versioned multi-item MIME representation alongside
standard first-item image/file representations. AppKit and Qt custom MIME types use the same
system MIME/UTI mapping as GTK on macOS, enabling independent cross-toolkit processes.
No clipboard write or private inter-process service is involved. Platform-provided locality
is separate from user-supplied bytes; external operations advertise Copy only. A receiver's
boolean acknowledges owned receipt, not durable completion of subsequently launched work.

The browser captures Files and starts string reads synchronously in drop before awaiting
bytes. It transports binary Day data as base64 in HTML's string-only custom formats. This is
interoperable between Day browser pages, not a claim of arbitrary binary export to native
applications. Browser file reads reject completion into disposed elements. Capability flags
separate general transfer, external import/export, multiple items, file references, deferred
receipt, promised files, and external moves. Promised files and external moves are not yet
implemented. Async application readers/file leases remain plan work; UIKit provider loads
and GTK streams time out after 30 seconds, and Android releases permission grants after
receipt or timeout. The [API guide](docs/drag-and-drop.md) records native format boundaries; existing canvas gestures and collection reordering retain their separate contracts.

Regression entry points: `cargo test -p day-spec transfer` covers packet boundaries, binary
alternatives, URI decoding, guard revalidation, and operation escalation. Day-Showcase's
Drag & Drop page exercises images, file references, arbitrary binary data, rejected regions,
local moves, and independent-window copies. Native OS mouse dragging has verified an AppKit
local move; user testing confirmed same-window, separate-window, and cross-toolkit desktop
transfers. Native HTML tests also cover image/custom-byte moves and forbidden locations.
UIKit and Android app builds/page scripts pass, and Harmony compiles against API 18; these
checks do not establish the untested Windows/mobile cross-process matrix. Sketch receives
image bytes, editable SVG, and local file references at transformed canvas coordinates,
validates the whole batch within one byte budget, and commits one undo group. An explicit
selection drag handle exports editable/standard SVG without replacing canvas manipulation.
The original canvas identifier remains inside the drop wrapper, preserving gesture routing.
Sketch re-enters the captured target scope when an asynchronous import commits. The pieces
regression `transfer_callbacks_restore_owner_scope_and_reject_after_disposal` covers scope
restoration and stale callback rejection. Android native touch testing confirmed a local image
move after installing the provider through toolkit manifest contributions, including existing apps.

### Sandboxed AppKit file drops

The AppKit drop receiver reads native `NSURL` objects from the dragging pasteboard
before delivering either standard representations or Day's bundled offer, so AppKit
can acquire sandbox access for native file offers. Raw `public.file-url` bytes are
locators, not necessarily ready-to-open filesystem paths.
Native URLs are resolved with `filePathURL` and published as standard `text/uri-list`,
so Finder file-reference URLs and percent-encoded paths reach the same app-side loader.
Hover acceptance remains metadata-only; native file access is acquired only on drop.
This grants access to files actually offered by the native pasteboard, not arbitrary
paths embedded in custom Day data. Persistent access still requires a bookmark.
`transfer::tests::file_reference_url_resolves_to_readable_uri_list_path` covers
file-ID resolution and escaped Unicode filenames.

### Container horizontal navigation pans

`on_pan` on non-canvas containers now observes horizontal wheel movement through descendant
controls on AppKit, GTK, Qt and Web. Android containers also receive horizontal pointer-wheel input via
`dispatchGenericMotionEvent`; touch-only swipes remain separate from this pointer API. Vertical wheel scrolling keeps its native behavior.
AppKit uses a hit-tested local scroll monitor; GTK uses a capture-phase scroll controller; Qt
filters wheel events for the host subtree, preferring the nearest pan host; DOM uses the nearest
registered ancestor. Canvas pans retain both axes. Consumers accumulate content-displacement
deltas and debounce inertial tails; Stanza Redux exercises this for browser history. DOM sends
Changed events (no wheel phase API), while native backends retain their available phases.
Pointer keyboard routing still excludes text-editing controls. UIKit uses its existing two-finger
recognizer. Other backends retain their existing gesture coverage.

Focusable containers also deliver the existing non-text key route on UIKit, GTK, Qt, Android
and DOM (AppKit already did). Container focus is explicit; editable child controls keep their
editing keys. DOM shares the canvas key route with an idempotent listener and target check;
UIKit containers opt into responder methods only when registered. Stanza's catalog browser
requests focus after changing location, and real-input browser tests check arrows, horizontal
wheels, and text-field isolation in addition to dayscript's event injection.

Apple launch/profile lookup and scripted stop use the target-resolved app ID, including platform
and toolkit overrides, matching the built bundle. This prevents an iOS upgrade test from installing
the legacy-ID bundle but launching a separately installed default-ID app. The CLI regression
`apple_launch_uses_the_platform_override` covers the resolved device-launch identity.

### Single-line catalog labels

`Label::single_line()` and the forwarded `LabelBuilder` method lower to the existing
`LabelProps::wraps = false`. Mobile labels use UILabel numberOfLines/lineBreakMode and
TextView singleLine/ellipsize; reactive text patches preserve the native configuration.
GTK, AppKit, DOM, XAML and ArkUI also honor the flag; Qt clips without ellipsis.
The mock stores the wrap flag and bounds the measured width. The regression
`single_line_labels_stay_one_line_when_text_changes` covers constrained widths and recycled
text updates. See [docs/text.md](docs/text.md) for rich-text limitations. Mobile Stanza dayscripts and
native captures validate real list layouts; other toolkit runtimes were not exercised here.


### Document activation and file associations

`[[file_types]]` in Day.toml declares extension/MIME groups and an optional existing Apple
UTI. The CLI owns generated document entries (preserving unrelated Apple plist entries),
Android VIEW filters, Harmony file-opening skills, desktop package associations and PWA
`file_handlers`. The complete contract and platform limitations live in
[docs/documents.md](docs/documents.md).

> [!NOTE]
> Revised 2026-10: `[[file_types]]` gained `name` (a Fluent id for the type's description),
> `role` (`viewer`/`editor`/`none`), `rank` (`alternate`/`default`/`owner`/`none`), `exported`
> and `conforms_to`. An exported type is declared as the app's own: an exported UTI on Apple
> platforms and a shared-mime-info package on Linux. The original rule that registration never
> makes the app a default handler was dropped: `rank = "owner"` makes the NSIS installer take the
> extension's default (restoring the previous one on uninstall). Building still changes no
> default anywhere.

`day-core::documents` queues cold-start file batches independently of route navigation.
`day::on_open_files` installs one scope-owned receiver; UI-thread draining invokes it outside
locks, supporting reentrant requests. Native delegates, Activity Intents, scene URL contexts,
GTK open events, Qt file events, explicit desktop arguments, and web launchQueue feed this
queue. Android/Harmony providers are copied asynchronously before delivery. Failed staging
reaches the app as an unreadable locator. GTK claims command-line files before core startup
and passes them through GApplication, allowing session-bus forwarding without double delivery.
Scope cleanup tolerates core thread-local teardown. Apple reads balance scoped access through RAII;
`FileUrl::read_limited` performs bounded native I/O on a worker. File import, deduplication,
persistence, error presentation and window choice remain app policy. Temporary cache entries
are not persistent grants; staging retention and multi-process desktop activation are explicit
limitations. Windows development builds get registry files; macOS GTK/Qt get development
bundles, without extending Day's redistribution packer to bundle those toolkits. The development
launcher preserves the original Cargo executable when its display title differs only by case
(for example, `skipjack` / `Skipjack`) or resolves to the same filesystem path; alias creation
must never unlink that artifact on a case-insensitive volume. Other display titles use a
hard link beside the executable. `title_alias_preserves_case_only_build_artifacts` covers
this launch-and-bundle contract.

Regression coverage: `day-core` documents queue/lifetime tests, `day-pieces` bounded reads,
and `day-cli` document manifest/escaping/preservation tests. Platform-native activation is
also exercised through Stanza-Redux's EPUB import and reader windows.

AppKit navigation now detects top-level split hosts through transparent container ancestors
before reserving the titlebar inset, preventing a cover's z-stack from defeating that inset.
Fullscreen covers track per-window presentation counts: underlying toolbar controls (including
the split sidebar toggle) are removed until the last cover dismisses, with teardown handled
by the native handle side table. Text-only toolbar buttons render a labeled native button
instead of an empty slot in icon-only toolbar mode.

The web navigation shim compares its own route echo with the browser-normalized hash.
Spaces, quotes and Unicode can be percent-encoded by URL assignment; comparing the original
string incorrectly re-entered routing and popped data-bearing detail routes. The shipped-shim
regression is `scripts/ci/webdom-route-test.mjs`, run by the web-dom CI job.

`day-part-filesystem::open_read` exposes native app-local storage as a read-only, seekable file. It uses
exactly the same path validation and `day-fs/` root as buffer reads/writes. EPUB/ZIP consumers can
keep an archive handle and inflate requested entries without retaining the compressed file in
memory. Calls remain blocking and belong on a worker; web retains its existing async whole-file
buffer API. The part's storage round-trip test checks seek/read, read-only access, missing files
and path rejection. See [docs/fs.md](docs/fs.md).

### System application associations and explicit list focus (2026-09)

`day-spec::applications` owns platform-neutral `HandlerQuery`, `Application`,
`ApplicationHandlers` and typed errors. Day exposes `application_handlers`, `default_browser`
and async `open_url_with_application` through the core tree's toolkit dispatch.
`macos-appkit` uses NSWorkspace and UniformTypeIdentifiers for URL/scheme/MIME/extension
lookups. Results are fresh, deduplicated, and include the OS-selected default. Identifiers
are opaque, persistable file URLs on macOS; removed apps produce a typed failure. Discovery
never launches apps or changes OS defaults. Other backends, including UIKit, explicitly
return `Unsupported` because installed-app enumeration is not generally available there.
Core's std-only `day-async` oneshot returns native completion results to the UI executor;
AppKit's concurrent callback must not touch UI state. Receiving applications decide tab/window
presentation. See [applications](docs/applications.md) and `native_applications` tests.

AppKit lists keep selection and keyboard focus separate: `ListPatch::Selected` changes real
NSTableView selection without stealing focus from search or another pane. `.focused` resolves
the scroll-view handle to its table, and the table reports native responder gain/loss so the
binding stays two-way. Reading commands can explicitly request focus for the active blue
selection treatment, while background list updates preserve the user's current responder.
See [lists](docs/list.md), [focus](docs/focus.md), and `native_applications` tests.

Toolbar composition serializes native edits through recording their `DELIVERED` baseline.
Native layout/focus events drained by `with_tree` may request another composition; it is
coalesced into a following pass instead of diffing the old baseline and inserting the same
NSToolbar identifier twice. AppKit also removes a pre-existing non-repeatable identifier when
a synthesized separator moves. Regression: `native_events_recompose_after_the_delivered_baseline_is_recorded`.

Explicit list selection bindings apply on mount/remount and defer native application until
row-source reactions settle. AppKit reloads preserve selection by stable row token under
event suppression; dropped tokens clear selection and out-of-range indexes are ignored.
This prevents read-state refreshes from erasing the selected row. Regression coverage includes
mock remounts and native content refresh, reorder, deletion, and focus transitions.

AppKit plain labels resolve their enclosing native table row's selection and emphasis at
paint time, using system selected text colors without modifying the app's stored foreground.
This keeps custom row layouts readable during native keyboard selection and window focus
changes. Attributed runs retain their authored styling. See [docs/list.md](docs/list.md).

### Grouped native pickers (2026-09)

`picker(...).separators_before(indexes)` adds decorative boundaries without adding selectable
options or changing binding indexes. AppKit builds explicit tagged NSMenuItems (preserving
duplicate titles), and UIKit groups UIActions in inline UIMenus. Both retain the boundaries
when option labels or selection change. Invalid boundaries are ignored; segmented/inline
styles and other backends retain their ordinary ungrouped options. Native regression coverage
in `native_applications` checks duplicate titles, separator placement, patches, and the reverse
selection callback. See [picker](docs/picker.md).

UIKit menu pickers show the selected title on a button that opens the options.
On iOS 16 and later, the button uses [UIKit’s pop-up indicator](https://developer.apple.com/documentation/uikit/uibutton/configuration-swift.struct/indicator-swift.property).
On iOS 15, the same button displays a trailing SF Symbol for the chevrons.

UIKit navigation reads `UISplitViewController.isCollapsed` when choosing the active column
and applying queued page operations. Initial presentation callbacks can precede navigation
state registration, so caching their answer can strand a phone destination in a hidden
secondary column. The native container remains the authority for both initial presentation
and subsequent size-class changes.
When a collapsed destination stops using the content list, UIKit removes that list without
an independent pop animation before the queued destination push. Otherwise the outgoing
animation can complete after the push and hide the newly presented page.
Day-News’s `reader-styles.yaml` regression enters Settings from an article, performs native
Back, and verifies the Settings controls were removed before reopening them.

Plain labels support `.max_lines(n)` with zero meaning unlimited; `.single_line()`
takes precedence. AppKit, UIKit and Android enforce the limit and truncate the last line
natively, including during measurement. Other backends and selectable/link-backed text retain their
existing wrapping behavior. The limit is set at construction; a keyed subtree can rebuild
when a display preference changes. Outcome (2026-11): every toolkit now enforces the limit in measurement and drawing, and
`.max_lines` takes a signal ([docs/text.md](docs/text.md)).

Plain labels expose `.font_scale(factor)` to scale their base `FontSpec` after native semantic
font resolution, including accessibility sizing. Invalid or nonpositive factors use 1.0.
On Windows, both label creation and font patches resolve the relative scale from the
original style before setting `TextBlock.FontSize`. XAML applies the system text size.
Explicit styled runs retain their own font descriptors. Day-News uses this for its saved
article-list size, rebuilding the keyed list with matching row geometry while preserving
article selection. Its reader-style persistence scripts cover reset and cold-launch restore.

> Outcome (2026-11): both are reactive now, and the line limit is a duty of every toolkit with
> a truncation mode beside it; a keyed rebuild is no longer needed to change either
> ([docs/text.md](docs/text.md) "Line limits and truncation", "Font scale").

AppKit's initial list attachment uses the same deferred visible-row realization as reloads.
It runs outside the core tree borrow even for covered windows. If AppKit cached an empty
cell during a snapshot/layout while binding was unavailable, that pass completes its bind
instead of trusting `viewAtColumn:row:makeIfNecessary:` to call the delegate again. The
native list regression covers an occluded list with an initially skipped row bind.


## Persistence workers and search focus (2026-10-01)

`day-persistence::DatabaseWorker` owns a native thread, connection, reactive scope, cache and
optional undo history. All migrations, SQL, model mutations, read-only projections and backup
work execute there. Only owned values cross into UI tasks. Accepted jobs are FIFO and bounded;
write success acknowledges commit, rollback restores cache and history, and fatal recovery or
panic closes the queue. Reads have query-only transaction snapshots. Observations deliver
distinct committed values through a single latest-value mailbox. Close stops admission and
drains accepted work; termination hooks can use the explicitly blocking close variant.
The contracts, Core Data/Room research, cancellation rules and platform limits are normative
in [docs/persistence.md](docs/persistence.md#database-workers-native), with concurrency and
fault regressions in `crates/day-persistence/tests/worker.rs`.

The synchronous `ModelContainer` API remains supported for existing editors and wasm; this
is not an unsafe conversion of its `Rc` graph into a shared mutex. Native Day-News uses one
worker for its entire database and per-window subscriptions. Showcase's Query page exercises
worker queries and editing; Sketch uses a separate queued snapshot operation for exports.
Stanza-Redux, Day-Tunes and Day-Bench retain their existing container API. A source-compatible
app does not automatically move its own synchronous queries off the UI thread. Web's existing
OPFS protocol remains synchronous and needs a separate transferable-message design for workers.

`day::focus_search()` routes to the focused window's declared searchable surface, through
`ToolbarPatch::Focus` or `SearchPatch::Focus`. Focus is transient and does not mutate the query.
Desktop search contributes to the trailing Detail column. AppKit uses the target/action of
`NSSearchField`, the native path for toolbar search edits (the field sends it from the run loop
just after the keystroke), and begins search interaction on Find. UIKit releases navigation-state borrows before activating its controller, since activation
can synchronously reenter delegates. Other backends focus their existing native search control;
see [docs/search.md](docs/search.md).

A `nav_stack` page declares its own field with `.searchable(Search)` (2026-10): the reserved
`day::search` item on that page's chrome, which the desktops merge into the window bar while the
page is on top, UIKit installs as the page's `UISearchController`, and Android as its app bar's
search action. `Search::on_submit` runs on the field's Return or Search key, carried as
`ToolbarValue::Submit` from a bar item and `Event::SearchSubmitted` from an inline surface field,
for a search the server runs rather than a filter. `Search::available` offers a page's field only
once the page can be searched. `nav_stack` pages are gated so only the top page counts as showing,
so a desktop bar carries that page's items alone.

### Opt-in list viewport observation

`list(...).first_visible_row(Signal<usize>)` bridges native scroll position to floating
application group headers without timers or changing selectable row identity. ListSource
has an optional enqueue-only first-visible callback; day-core deduplicates indexes and
delivers a private custom event, and day-pieces updates the signal in the event pump.
AppKit and UIKit observe native scroll callbacks; Android and ArkUI report native visible
indexes; GTK, Qt, DOM and XAML/WinUI derive indexes from uniform row pitch before overscan.
MockProbe::list_first_visible exercises the same queue. No group model is embedded in the
framework. Applications clamp the index after reload and compose a top overlay. Variable
row heights are not covered by the pitch-based adapters. See [docs/list.md](docs/list.md) and the mock
viewport regression in crates/day-pieces/tests/mock_e2e.rs.

> [!NOTE]
> **Outcome (2026-10):** the framework now has a group model. `.sections(key, header)` makes
> headers native list rows that the platform pins ([§10](#10-native-list-integration),
> [docs/list.md](docs/list.md#sections)), and Day-News moved its feed headers from a
> first-visible overlay to it. `first_visible_row` remains for other viewport-driven UI and now
> reports rows only, never a header.

> [!NOTE]
> **Outcome (2026-11):** `.first_visible_row(Signal<usize>)` became
> `.visible_rows(binding)`, a `Range<usize>` of the visible items, fed by the fuller
> `ListSource::viewport` report (first row, last row, distance to the end) that also drives
> `.follow_end` and `.on_end_reached`. The private custom event became
> `Event::ListViewport`. A host that still reports only its first visible row yields a
> one-row range ([§10](#10-native-list-integration), [docs/list.md](docs/list.md#visible-rows)).

### Reorderable navigation sidebars

`Nav::reorder_items(eligible, moved)` makes a sidebar's rows drag. Where `Cap::NavReorder` is
Emulated it opts sidebar/root lists into the existing native `List`
driver rather than the fixed NAV_MENU widget. Section headers become fixed list rows;
contiguous eligible runs are the only valid drag range. The callback receives the moved key
and the destination key in the source order before removal; the application persists its
order. This uses the existing guard → synchronous snapshot move → deferred application commit
contract on GTK, Qt, XAML/WinUI, ArkUI, DOM, and mock (see
[docs/list.md](docs/list.md)). Selection follows route keys across moves and filtered sources;
images, badges, contextual menus and refresh indicators bind to recycled slots. Row roots
center their content vertically within the fixed 36-point selection rectangle on every toolkit;
inner icon/text alignment does not position the entire row. Tab/rail chrome
continues to use its fixed navigation rows. `Cap::NavReorder` distinguishes reorderable
navigation from `Cap::ListReorder` content lists. AppKit, UIKit and Android answer it Native
and keep their own sidebar (2026-12): the source-list outline, the UICollectionView sidebar
with UIKit's drag and drop, and Material's NavigationView with a drag drawn over it (`NavDrag`
in DayBridge.java, whose adapter cannot move a row before Day's rows do). Declaring reordering
never replaces those navigation surfaces. The three place a drop by the shared rules in
`day_spec::nav_drag` and report `Event::ListReorder` or `Event::NavRegroup`. The opt-in rows and their reactive subscriptions live under the
navigation page scope and are disposed with it. Regression: `nav_sidebar_reorder` in
`crates/day-pieces/tests/mock_e2e.rs`.

`Nav::regroup_items(drag, dropped)` (2026-10) is the alternative that lets rows cross section
headers ([docs/navigation.md](docs/navigation.md#moving-rows-between-sections)). Each row answers
a `NavDrag` (`Fixed`, `Reorder`, or `Regroup` for a row whose section keeps the app's sorted
order); a section takes a drop only when none of its rows is `Fixed`, and rows above the first
header form one unnamed section. A drop reports `NavDrop { moved, section, before }` with the
destination's `section_id`. One `RegroupRows` check in day-pieces holds every path to these rules:
the stand-in list's guard and commit and the dayscript `reorder` step convert a display-row move
(the row lands at `to`; its section is the nearest header above) into item indices, and the
native path receives them directly. No new `Cap`: `Cap::NavReorder` Native means the toolkit's
sidebar regroups too. `NavMenuProps` carries `regroup` and a per-row `sorted` beside `movable`
(`NavMenuPatch::Items` carries `sorted`), and a native sidebar offers the gaps of every section
that takes a drop (the pure `regroup_gap` in `day_spec::nav_drag`, unit-tested there) and reports
`Event::NavRegroup { from, section, before }`. Real-touch suites for UIKit and Android are in
[docs/backend-contracts/test-infrastructure.md](docs/backend-contracts/test-infrastructure.md). Regressions: `nav_regroup_*` and
`native_nav_regroup_*` in `crates/day-pieces/tests/mock_e2e.rs`.

`Prompt::ok_label` and `cancel_label` let an application supply localized command labels for
native URL/input sheets while retaining the existing awaitable cancel/dismiss contract.

### Native tree and list selection synchronization

WinUI native tree reloads clear `SelectedNodes` while the old nodes are still attached,
before clearing their content or `RootNodes`. WinUI owns reference-tracker subscriptions on
selected nodes; detaching them first can corrupt its native heap when selection is cleared
later. Reload notifications remain suppressed, and the Rust adapter restores the saved token
selection after adding replacement nodes. The `day-toolkit-xaml-sys` `native_tree_reload`
test exercises repeated selected hierarchical reloads through the real Windows message loop;
the Windows backend CI job runs it with the `winui` feature.

GTK recycling lists retain a native `GtkSingleSelection`, the last requested row index, and
a suppression flag in their host-lifetime list state. `ListPatch::Selected` defers application
until the main-loop idle after the tree borrow. Model splices also suppress selection callbacks
and reapply that row; user changes update it and report once. Empty selections clear GTK's
selection. GTK remains a single-selection backend, and syncing never takes keyboard focus.
`crates/day-toolkit-gtk/tests/native_list_selection.rs` exercises initial sync, row changes, reloads,
removals, clearing, and echo suppression on a real GTK selection model.

Reorderable sidebar rows forward a tap on the current row to the selection binding even
when its value is unchanged, so apps can respond to reselecting a feed. List on_selection
reports an empty vector for a native single-selection deselection (index -1), matching
the existing SelectionSet contract. Programmatic selection patches remain silent.

UIKit collapsed three-column navigation honors `ListInStack` by explicitly showing the
supplementary column. Returning to the root and selecting another list-backed destination
must reopen the list even when `ListVisible` remains true; it does not require a detail push.

The native fixed navigation row list is addressable as `nav-menu` for dayscript selection
regressions, and a reorderable sidebar as `nav-reorder-list`, whether the toolkit's own
(`Cap::NavReorder` Native, which also answers to `nav-menu`) or Day's stand-in list (Emulated).

UIKit native sidebar selection is delivered on the next main-queue turn. UIKit can invoke
`didSelectItemAtIndexPath` during a hardware-keyboard focus update; application navigation
and collection reloads must occur after that native transaction finishes, rather than
re-entering it through the synchronous Day event pump. Tap and keyboard selection use the
same ordered delivery; queued events for disposed nodes are ignored by the event pump.

### External protocol data and subscription sheets

Root `url_schemes = ["feed", "web+feed"]` declarations complement `[[file_types]]`.
Root `share_target = ["text/plain"]` (2026-11-10) puts the app in the share sheet for shared
text: android-material generates an `ACTION_SEND` filter, and DayActivity forwards `EXTRA_TEXT`
and `EXTRA_SUBJECT` (bridge kind `SharedText`) to `day_core::request_shared_text`, which sends the
first `http`/`https` link in them through `on_open_url` and other text to the scoped
`day::on_shared_text` handler ([docs/deep-links.md](docs/deep-links.md) "Receiving shared links"). Only text types are
accepted; the other targets ignore the key.
The CLI merges additional protocol candidates into Apple URL types, Android browsable VIEW
filters, Linux desktop MIME handlers, Windows MSIX protocol extensions / per-user installer
capabilities, and Harmony EntryAbility skills. Windows installer registration offers a candidate
without overwriting the user's chosen default. Development `.reg` files remain opt-in. An
installed PWA advertises only browser-permitted `web+` schemes; native names cannot be registered
by a web app. Ordinary HTTPS MIME handoff remains browser-dependent.

`day::on_open_url(|original| -> bool)` is scoped to the registering scope, like
`on_open_files`: cold-start URLs queue until mounting; warm URLs post to the UI thread. It preserves
scheme, query and escaping. Returning true consumes the data activation; false uses the existing
`route_of_url` / `request_route` rail. Registrations stack, newest first (2026-10): a part that
awaits a callback URL for the life of one operation (day-part-auth's sign-in redirect) registers
in its own scope and declines everything else, and the app's root handler keeps receiving what
the part declines. File URLs retain the document handler. Android launch and
warm Intents, UIKit scene URLs, AppKit openURLs, GTK GApplication open and Qt QFileOpenEvent
use this rail. Windows protocol commands explicitly pass `--day-open-url`; web PWA handlers use
`?day_url=`; `DAY_OPEN_URL` is the portable test launch override. The newest live handler owns
intake; disposing it removes its registration, so apps should register in their root, not in a
transient screen. Registration never subscribes or performs application operations implicitly.

`cover(...).sheet()` requests a modal sheet with the same signal-driven ownership and dismissal
contract as a cover. AppKit presents an attached NSWindow sheet and reclaims its parent/content
references on dismissal or handle release. UIKit uses FormSheet for modal sheets and PageSheet for half-height detents. Those two answer
`Cap::CoverSheet` = Native; everywhere else the `cover` piece composes the sheet (2026-10): on a
window wider than compact, a clear cover holding a dimmed fill and a card in the window's own
color (`SurfaceRole::Window`), centered at AppKit's sheet proportions; on a compact window, the
full-window cover as before. The fill is `SurfaceRole::Scrim`, which Web draws as a light
frost; there the sheet's toolbar strip is the card's header ([docs/cover.md](docs/cover.md)).
Escape closes a modal sheet on every desktop toolkit, as the cover's back request (2026-10-31).
`.large_sheet()` is the same sheet grown for a document or web page: up to
`props::LARGE_SHEET_MAX` (1040 by 880) on AppKit and the composed card, PageSheet on UIKit.
This hint does not change Cap::Cover.
Android half sheets use a full-height Material shell with half-expanded and expanded resting
positions. Its Day content viewport follows the visible height and system insets during a drag,
so controls and scroll ranges fit both positions. Opening starts at half height.
`cover(...).dismiss_on_outside_tap()` opts into consuming outside taps and closing through the
same binding as manual dismissal. UIKit leaves the sheet's dimming at its native default when
this option is enabled. UIKit consumes backdrop taps and dismisses the sheet itself; the existing
`presentationControllerDidDismiss` delegate clears the binding and confirms the hidden cover.
No custom tap recognizer is installed. Half sheets without this option retain their undimmed,
interactive medium detent. Android half sheets use a transparent sibling touch barrier;
composed wide sheets use their scrim. Every path honors the interactive-dismiss shield; UIKit
uses `isModalInPresentation`.
Other native sheet tiers retain their existing behavior; see [Outside taps](docs/cover.md#outside-taps).
Regression coverage includes the composed-sheet mock dismissal test and Android's native
`CoverInstrumentation` gesture and viewport checks.
AppKit scripted snapshots capture the active attached sheet, including the offscreen fallback.
Dialogs opened from a sheet attach to that modal surface, and dismissal uses the actual sheet parent.
Day-News uses an unrouted subscription sheet for toolbar/menu/URL activation, explicit Verify,
article preview, and Subscribe using the verified response and validators without a second fetch.
Downloaded feed documents use bounded, security-scoped async reads and recover a self link or discover from their
advertised publication site, because browsers usually discard the original feed URL.

Regression coverage: `day-core::urls` cold/reentrant/scope tests, `day-cli::url_handlers`
association candidate tests, and Day-News `subscription-discovery` / `feed-url-handler` dayscripts.
The `open_url` dayscript step delivers through the real data rail; `deep_link` retains its direct
route assertion semantics.

Native list regression coverage also verifies controlled selection without callback echo:
`crates/day-toolkit-gtk/tests/native_list_selection.rs` exercises batched reload/selection and an
actual GTK selection-model change; `crates/day-toolkit-appkit/tests/native_list_menus.rs` sends an
AppKit arrow-key event to NSTableView and verifies native selection and its callback. Dayscript
selection alone does not validate a toolkit's hit testing or keyboard recognizer.

Cover dismissal removes native child nodes and their event handlers before disposing the
presented content's reactive scope. Detaching a focused text field can enqueue a final edit
or blur; it must not write through a surviving handler into a disposed signal. Content and
signals both survive until `CoverHidden` completes the native dismissal animation.
Regression: `cover_removes_input_handlers_before_disposing_their_signals`.

Native event dispatch is non-reentrant: events enqueued by a handler's native mutations wait
until that handler completes. The pump also drains events produced by the final reactive
flush and route notifications before returning. This prevents a nested dismissal from
disposing signals midway through an input binding's write. The active-pump guard is reset on
unwind, preserving panic containment. Regression:
`queued_native_events_finish_the_current_handler_before_dispatch`.

Text fields seal unfinished typing with `Binding::write_teardown`, and close it with
`Binding::end_preview` when the app writes the bound text over it (the app's write records
itself; `day-pieces/tests/text_field_model.rs`). The default commits a
persistent binding's preview transaction. Plain `Signal` bindings do nothing: previews have
already stored the final value, and scope disposal removes signal nodes before cleanup runs.
This avoids writes into disposed signals when dismissing a sheet with an edited text field.
Reactive regressions cover both signal disposal and persistent preview sealing.

Navigation on Android (2026-10; detail in [docs/navigation.md](docs/navigation.md)). A
reorderable sidebar row selects its destination on a row-level tap, because a native gesture
recognizer can consume the touch before the list cell reports a selection
(`nav_sidebar_reorder_keeps_fixed_sections_and_selected_route`). Tap-only gestures use `View`
click handling with an observing touch listener, so long-press menus, ripples and RecyclerView
scroll interception keep working, and an emptied context menu clears only the click listener
it installed. Android answers `NavReorder` Native and keeps Material's NavigationView: its rows
drag in it, and a row with a menu drags once the finger moves on from the long press.
`ListReorder` stays native. An adaptive host keeps its selected section out of fragment
history (compact Back clears the selection and closes the locked pane); nested pages keep
FragmentManager history and predictive Back, and a native pop's acknowledgement belongs to the
page it removed. Each Material navigation host owns its pages in a child FragmentManager.
When a Settings cover closes, releasing its host discards its page history. Temporary
view detachment preserves that history. Android sends Back to the primary fragment for the
most recently pushed visible stack, including the underlying stack when a cover closes.
After Android saves an Activity, the host queues page changes in order and applies them
when its fragment starts again. A recreated Activity rebuilds its navigation from the
Day model. Warm intents and window insets resolve against a live host in that Activity.
The native `NavHostInstrumentation` test covers overlapping stacks, reattachment, and Back
after either stack is released. Real-touch coverage lives in Day-News `tests/android-navigation.py`. A
proposed follow-up for compact predictive Back and fold-aware pane placement, not implemented,
is [docs/android-adaptive-navigation-proposal.md](docs/android-adaptive-navigation-proposal.md).

### HTTP session routing and deterministic interception

`Method` includes OPTIONS and the DAV verbs PROPFIND, PROPPATCH, MKCOL, COPY, MOVE, LOCK,
UNLOCK and REPORT. Their uppercase tokens and request bodies traverse the existing native,
provider and simulation paths; HTTP does not interpret DAV XML or retry DAV mutations.
`Method::parse` accepts only the enumerated vocabulary. This supports higher-level protocol
parts without a second networking stack. DAV callers must select redirect/authentication policy,
inspect individual 207 outcomes, and respect platform method support and browser CORS.
`crates/day-part-http/tests/dav.rs` checks token parsing, intercepted XML and native exchanges.

HTTP requests carry independent expensive-path and data-saving allowances. URLSession selects
an eligible Apple path and returns a typed refusal when the OS supplies a reason. Other built-in
providers sample the default route before dispatch. Unknown observations permit a request.
The sample comes from `day-part-connectivity`, which `day-part-http` links only under its
`connectivity` feature: that part declares a permission on Android and on HarmonyOS, and an app
that makes plain requests should not carry it. With the feature off every observation is unknown.
The simulator supplies its own two signals, including on redirects and WebSocket opens.
[Network connectivity](docs/network.md#cost-and-data-saving) describes the observations on each
target. [HTTP](docs/http.md#network-policy) documents the request contract.

`day-part-http` now places a `Session` boundary between the public `Client` and its transport.
Default clients (including the cached crate-root stateless client) resolve `Session::global()`
at operation start; explicitly supplied sessions isolate test state. A snapshot pins a provider
and its capabilities for each logical request/socket. Per-client generation caches preserve
provider connection pools without mutating active transfers. Custom `ClientBuilder::transport`
remains an explicit fixed override. Cookie jars fall back portably when a selected provider has
no platform cookie store; unsupported pin/identity policies fail closed.

The portable `simulation` module implements the existing `Transport`/`Transfer`/`Socket`
contracts, including reader demand, cancellation and bounded WebSocket buffering. Handlers and
predicates run outside locks. Strict initial routing prevents accidental live traffic; an opted-in
passthrough rule selects the real provider only for unmatched initial requests. Simulated redirect
chains stay intercepted. Seeded faults use method/URL occurrence streams, and an injectable clock
supports deterministic delivery plus HTTP idle/total timeouts. Pause/offline/rate conditions model
application-visible behavior rather than OS background scheduling or physical packet loss.

The optional `reqwest` feature supplies async HTTP and tungstenite WebSockets on one process-wide
Tokio runtime; native remains the default. wasm excludes these dependencies and keeps native
transport plus portable simulation. It uses explicit rustls/WebPKI trust, reports only
implemented capabilities, and does not promise system PAC/caches/native-auth equivalence.

Transport observation maintains constant-size aggregate payload counters and the latest 256
transfer records per session/global scope. HTTP exchanges and WebSocket lifetimes are distinct
from physical sockets; rates include idle time and simulated bytes are labeled separately. Only
traffic through this part is observable. Details and examples live in [docs/http.md](docs/http.md) and
`crates/day-part-http/README.md`; regression tests are in `crates/day-part-http/tests/simulation.rs`.

### Mobile navigation badges

`NavMenuProps::badges` and `NavMenuPatch::Items::badges` carry the same reactive,
index-aligned text on mobile and desktop. UIKit uses `UICellAccessoryLabel` (iOS 14+)
beside optional status glyphs and the disclosure arrow; Android NavigationView uses
an action-view label beside any glyph; ArkUI inserts a themed trailing text node.
Empty badges draw nothing: the nav sends an empty text as `None`, so no platform shows a bare
dot. Counts are supplied/formatted by the app and do not alter route keys, row indices or
selection. A change that leaves the rows themselves as they were (a count ticking, a language
change) arrives with `NavMenuPatch::Items::rows_changed`, and a backend updates just those rows
in place (a `UITab`'s badge, a Material bar item's `BadgeDrawable`, an outline row reload)
rather than rebuilding the menu, which re-laid tab bars and replayed their selection animation.
The bottom bar and rail of Android's navigation suite draw counts as Material badges. See
[docs/navigation.md](docs/navigation.md).

Collapsed content-list navigation treats an empty selection after Back as the sidebar root.
Re-deriving rows (filtering, counts, locale changes) preserves that root instead of applying
the initial first-item fallback. Row activation and explicit routes still open the list.
Regression: `content_list_filter_after_back_stays_on_sidebar` in `day-pieces/tests/mock_e2e.rs`.

When an app supplies its own mobile Settings toolbar affordance instead of a navigation row,
`Prefs::open()` presents the existing native preferences cover. A newly opened cover starts
at the group list; focusing an already-open cover preserves its page, and `open_at` selects
the requested group after presentation. Done closes the cover without changing the app route.

UIKit collapsed triple-column changes share a transition gate across supplementary and
secondary columns, including the short interval before UIKit creates its coordinator after
`showColumn`. Detail pop/push operations coalesce into one secondary update; an already
visible secondary is updated without re-presenting its navigation controller. List visibility
requests coalesce for both show and hide, preventing duplicate UIKit pushes during rapid routes.

UIKit navigation bars use an opaque dynamic system background in standard, scroll-edge,
compact and compact-scroll-edge appearances (iOS 15+). Shared configuration covers split
columns, stack navigation, tab wrappers and docked window toolbars. Bars are non-translucent,
so native controller layout reserves their space. Nested scroll content such as a reader
webview inside a pager cannot show text behind navigation controls, even when UIKit cannot
infer its scroll-edge state. Dynamic colors follow system and window appearance changes.

Android adaptive navigation reconciles its measured stacked/tiled presentation after every
`SlidingPaneLayout.onLayout`, including passes whose outer bounds are unchanged. Child
remeasure can change `isSlideable`; an outer-bounds listener alone misses those changes.
Before measurement, chrome uses the model's conservative stacked default, not the native
container's unmeasured `false` value. Otherwise startup hides Up and the first compact layout
matches the cached default, skipping the repaint that would restore it. Compact destinations always
show a localized Up action; tiled nested destinations also show Up to their base section, while a tiled
base section has its root list alongside it. UIKit retains the native back item alongside app
toolbar items, and ArkUI hides Back only for a tiled base destination. Real-touch coverage is in
Day-News `tests/android-up.py` (including cold-launch selected Today) and
`tests/ios-navigation/NavigationTests.swift::testRootReachableFromSmartFeeds`.


Preferences modal fallback (2026-10): `WindowKind::Preferences` uses `CoverProps::sheet` on
regular-width primary windows and fullscreen covers on compact windows. This is the shared
default used by day-piece-settings, including its toolbar entry, without an app-specific flag.
UIKit uses its native form sheet, keeping tablet Settings narrower than a full page. Backends without `Cap::CoverSheet` use the same rounded
640-by-620 maximum card and modal scrim as `cover().sheet()`: `ComposedSheet` now lives in
day-core so both paths share its layout and semantic surface color. Actual cover bounds
continue to drive layout, keyboard dismissal and Back keep their existing lifecycle, and
other window kinds and embedded settings are unchanged. See [settings](docs/settings.md).

Scrolling navigation search (2026-10): `Nav::search_hides_on_scroll(bool)` is an opt-in
`SearchProps` contract, default false. UIKit uses `hidesSearchBarWhenScrolling` and identifies
the page's content scroll view explicitly, including multi-child root pages with headers or
pinned footers. Android uses a CoordinatorLayout/AppBarLayout scroll/enter-always host scoped
to root-list nested scrolls. The compact root lends its MaterialToolbar to the scrolling
app bar; destinations and tiled layouts keep that same toolbar outside CoordinatorLayout,
structurally pinning navigation even during late root fling/snap callbacks. Sidebar search
still scrolls on wide layouts. Every chrome reconciliation includes search visibility and
toolbar placement, including selected sections that deliberately do not create native
history entries. Editing expands search. Native Day-News regression tests exercise entering
feed and smart-feed lists with expanded, partially collapsed and collapsed root chrome and
actual Up taps. Android section trees (`ExpandableListView`) explicitly enable nested
scrolling so their scroll deltas reach the same Material app bar as RecyclerView-based
navigation. Without this, grouped navigation scrolls its rows but leaves opted-in search
pinned. Desktop search placement and query ownership remain unchanged. See
[search](docs/search.md).

Initially collapsed UIKit search (2026-10): `Nav::search_initially_hidden(bool)` is a separate,
default-false `SearchProps` preference. On UIKit it implies `hidesSearchBarWhenScrolling`,
selects a compact navigation title, and forces stacked search placement on iOS 16+ (the
native placement on iOS 15). That combination starts UIKit's own drawer collapsed and
reveals it on a pull down. The policy follows the sidebar through split/stack changes;
there is no one-shot scroll offset, delayed reattachment, or layout-time search reset.
The app-owned query, native first responder and subsequent scroll position remain intact.
Other backends ignore this preference and retain their existing search policies. Day-News
and Day-Showcase opt in. Native gesture coverage is in `tests/ios-search`.

UIKit split toolbar ownership follows each command's `ToolbarColumn`: sidebar and
content-list commands stay over those columns, while window commands share the detail
bar. Collapsing the split merges the visible contributions again. The expanded list
omits its duplicated root navigation title; the controller retains it for collapsed
navigation. On iOS 15 (and plain shared tab bars), a bounded three-control policy reserves
one slot for UIKit's localized More menu. Navigation, then Primary actions take priority;
other actions retain their labels, enabled/check state, submenus, and command dispatch
inside the menu. iOS 16+ navigation bars retain native optional item groups. Regression
coverage: `day-toolkit-uikit/src/toolbar_policy.rs` and Day-News' iPad toolbar UI checks.

Android's shared drawable resolver accepts absolute filesystem paths and local `file:`
URIs before bundled drawable/asset lookup. Downloaded images therefore render through
the same path in navigation icons, badges, toolbar images and ordinary image pieces;
missing or invalid files return no drawable, and remote URLs are not fetched by UI code.
Asset streams are closed after decoding. Day-News' cached PNG favicons exercise this
path on the Android emulator, with authored colors retained by untinted navigation rows.


### Grouped navigation headers

The ordinary `nav` sidebar is a noncollapsible grouped native list. UIKit builds native
list sections with supplementary headings explicitly pinned to visible bounds. Their
`UIBackgroundConfiguration` uses the native header style (adaptive on iOS 18+, sidebar-specific
on iOS 14–17) with an opaque `secondarySystemBackgroundColor` surface, zero corner radius and
no background insets. This is the default for Day's floating UIKit navigation headers:
scrolling rows must not show through the title. The retained semantic `UIColor` responds to
light/dark appearance changes in place; no resolved `CGColor` or app-specific patch is used.
Android keeps Material NavigationView's recycled rows and draws its native subheader layout in a
RecyclerView decoration. The next group pushes the floating heading away. Android resolves
headings from public menu group IDs rather than private adapter positions, so search filtering
and starred destinations can regroup without stale heading indices. Existing native search
scroll behavior remains on the list. `collapsed_sections` remains a separate, opt-in tree
presentation; Day-Showcase no longer opts into it or restores disclosure preferences.

## Process services and optional mobile integrations

`day-core::services` holds link-time initializers for optional process services. UIKit calls the
registry during application launch, before scene construction. Material calls it after attaching
the JVM, installing the class loader, and resolving the application's private files and cache
directories. A WorkManager job that starts the process before an Activity sees the same
persistent storage as the foreground UI. Initializers run once per process, return promptly,
and cannot access a reactive tree. [Background scheduling](docs/background.md), [Bluetooth](docs/bluetooth.md), and
[push notifications](docs/push.md) remain optional packages; core supplies startup hooks rather
than depending on their platform SDKs.

The [Bluetooth part](docs/bluetooth.md) routes native and simulated operations through the same
API. Scoped simulations intercept global calls; independent sessions isolate parallel tests.
Unmatched simulated requests fail without falling through to a native adapter.

Bridge arms can keep foreign source in crate-relative files. Both Cargo code generation and CLI
staging load these files; Cargo watches them for changes. Java source files contain imports and
class members; the generator supplies the package and enclosing class. Swift files contain their
imports and declarations. Missing files fail parsing rather than generating an empty adapter.

Authentication endpoint validation belongs to `day-part-auth`: parsed endpoints, exact callback
identity, duplicate response rejection, client-configuration binding, and bounded HTTP requests
without redirects. Native browser callbacks still pass through Rust validation. See
[authentication](docs/auth.md) for remaining session and platform limits.

Optional push transports live in `day-part-push-android-fcm` and `day-part-push-ios-apns`.
The facade selects them with Cargo features and target-specific optional dependencies. Disabling
`android-fcm` removes the Firebase Gradle dependency, service manifest, and generated Java bridge.
Bridge staging uses the same resolved feature closure as native package contributions; scanning
all Cargo features would silently add code from disabled providers. The regression test
`disabled_provider_and_unrelated_workspace_bridges_are_not_staged` checks that boundary.

UIKit forwards APNs registration and notification payloads through the process-service notification
handlers. Local and remote notifications share the existing UserNotifications delegate, installed
before UI creation so notification taps can reach optional parts during a cold launch.
The UIKit app delegate handles registration; the UserNotifications delegate forwards foreground
messages and taps. It does not advertise the background-fetch notification callback: silent-push
execution is outside the push API, and ordinary apps need no `remote-notification` background mode.
Native event debug output omits device tokens and notification payloads. The optional push facade
serializes each subscriber's callbacks, including replay, so a concurrently rotated token cannot
overtake an older token queued during subscription. Server enrollment and sending remain outside
the core service registry.
