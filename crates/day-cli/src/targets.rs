// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

//! Target definitions: `<os>-<toolkit>` pairs (DESIGN.md §1) and their build/launch shapes.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TargetKind {
    Desktop,
    IosSim,
    Android,
    /// HarmonyOS Next / ArkUI: a Rust cdylib (`libentry.so`) loaded by an ArkTS host and mounted
    /// into a `NodeContent`, packaged into a `.hap` (see daybrite/Day-Showcase's platform/harmony). Cross-compiled
    /// with cargo-ohos against the OpenHarmony SDK it resolves; packaged/signed/run via DevEco Studio or hvigor.
    HarmonyOs,
    /// web-dom (DESIGN.md §9, docs/web.md): a wasm32 cdylib plus the day-toolkit-dom host page,
    /// assembled into a servable `dist/`; `day launch` serves it over loopback and opens
    /// the default browser.
    Web,
}

#[derive(Clone, Copy, Debug)]
pub struct Target {
    pub name: &'static str,
    pub toolkit: &'static str,
    pub kind: TargetKind,
    /// The platform key: the `platform/<os>/` scaffold dir, the `[app.<os>]` override table, and
    /// the per-platform namespace generally. Not derivable from `name`: `harmony-arkui`'s
    /// platform key is `ohos` for the signing table. Resolve platform paths through the target
    /// metadata rather than assuming every namespace uses the target name's first component.
    pub os: &'static str,
    /// Host OS that can build this target.
    pub host: &'static str,
    /// Other host OSes that can build, run and pack it unsigned as an experiment. Signing, and
    /// so anything to ship, stays on `host`.
    pub experimental_hosts: &'static [&'static str],
    /// Human-friendly label for pickers/menus (e.g. `day new`'s interactive target chooser).
    pub label: &'static str,
    /// Not yet production-ready; surfaced with an `[EXPERIMENTAL]` tag in menus.
    pub experimental: bool,
    /// Superseded: still builds, packs and runs, but new projects should not pick it. Names the
    /// target that replaces it, which menus and the build's warning point to.
    pub deprecated: Option<&'static str>,
}

impl Target {
    /// Whether this machine can build the target: it runs the target's host OS, or an
    /// experimental one with the toolchain that takes.
    pub fn builds_here(&self) -> bool {
        self.host == "any"
            || self.host == host_os()
            || (self.experimental_here() && crate::simulator::Toolchain::find().is_some())
    }

    /// Whether this host builds the target only as an experiment.
    pub fn experimental_here(&self) -> bool {
        self.experimental_hosts.contains(&host_os())
    }
}

// Ordered for presentation: the phone OSes first (iOS, Android, HarmonyOS), then the desktops
// grouped by OS (macOS, Linux, Windows), then the web. This is the order the `day new`
// interactive target menu shows and the column order `day screenshot index` writes into a
// gallery, so a published site reads the same way the menu does. `find()` is by name and
// `Day.toml` defaults are string literals, so the order is purely cosmetic elsewhere.
pub const TARGETS: &[Target] = &[
    Target {
        name: "ios-uikit",
        toolkit: "uikit",
        kind: TargetKind::IosSim,
        os: "ios",
        host: "macos",
        experimental_hosts: &["linux"],
        label: "iOS",
        experimental: false,
        deprecated: None,
    },
    Target {
        name: "android-material",
        toolkit: "material",
        kind: TargetKind::Android,
        os: "android",
        host: "any",
        experimental_hosts: &[],
        label: "Android",
        experimental: false,
        deprecated: None,
    },
    Target {
        name: "harmony-arkui",
        toolkit: "arkui",
        kind: TargetKind::HarmonyOs,
        os: "harmony",
        host: "any",
        experimental_hosts: &[],
        label: "OpenHarmony ArkUI",
        experimental: false,
        deprecated: None,
    },
    Target {
        name: "macos-appkit",
        toolkit: "appkit",
        kind: TargetKind::Desktop,
        os: "macos",
        host: "macos",
        experimental_hosts: &[],
        label: "macOS (AppKit)",
        experimental: false,
        deprecated: None,
    },
    Target {
        name: "macos-gtk",
        toolkit: "gtk",
        kind: TargetKind::Desktop,
        os: "macos",
        host: "macos",
        experimental_hosts: &[],
        label: "macOS (GTK)",
        experimental: false,
        deprecated: None,
    },
    Target {
        name: "macos-qt",
        toolkit: "qt",
        kind: TargetKind::Desktop,
        os: "macos",
        host: "macos",
        experimental_hosts: &[],
        label: "macOS (Qt)",
        experimental: false,
        deprecated: None,
    },
    Target {
        name: "linux-gtk",
        toolkit: "gtk",
        kind: TargetKind::Desktop,
        os: "linux",
        host: "linux",
        experimental_hosts: &[],
        label: "Linux (GTK)",
        experimental: false,
        deprecated: None,
    },
    Target {
        name: "linux-qt",
        toolkit: "qt",
        kind: TargetKind::Desktop,
        os: "linux",
        host: "linux",
        experimental_hosts: &[],
        label: "Linux (Qt)",
        experimental: false,
        deprecated: None,
    },
    // WinUI 3 (the Windows App SDK): the xaml backend with its shim built against
    // Microsoft.UI.Xaml (docs/winui.md). The Windows target a new project gets.
    Target {
        name: "windows-winui",
        toolkit: "winui",
        kind: TargetKind::Desktop,
        os: "windows",
        host: "windows",
        experimental_hosts: &[],
        label: "Windows (WinUI 3)",
        experimental: false,
        deprecated: None,
    },
    // System XAML (Windows.UI.Xaml hosted in XAML Islands): the same backend against the XAML
    // that ships in Windows. Deprecated in favor of windows-winui; it still builds, packs and
    // runs, for projects that have not moved yet.
    Target {
        name: "windows-xaml",
        toolkit: "xaml",
        kind: TargetKind::Desktop,
        os: "windows",
        host: "windows",
        experimental_hosts: &[],
        label: "Windows (XAML, deprecated)",
        experimental: false,
        deprecated: Some("windows-winui"),
    },
    Target {
        name: "web-dom",
        toolkit: "dom",
        kind: TargetKind::Web,
        os: "web",
        host: "any",
        experimental_hosts: &[],
        label: "Web (DOM)",
        experimental: true,
        deprecated: None,
    },
];

/// Temporary input compatibility for the Material naming migration. Never use these
/// spellings in generated output or as Cargo features. Remove after the announced
/// breaking tooling release following the migration release.
pub fn canonical(name: &str) -> &str {
    static WARN: std::sync::Once = std::sync::Once::new();
    let replacement = match name {
        "mdc" => "material",
        "android-mdc" => "android-material",
        _ => return name,
    };
    WARN.call_once(|| {
        eprintln!(
            "warning: `mdc` and `android-mdc` are deprecated; use `material` and `android-material`"
        );
    });
    replacement
}

pub fn find(name: &str) -> Option<&'static Target> {
    let name = canonical(name);
    TARGETS.iter().find(|t| t.name == name)
}

/// The target a `-t`/`--target` value names. A full `<os>-<toolkit>` name passes through as
/// written, external targets included (this catalog does not know them; external.rs resolves
/// them later). A toolkit alone expands to its target on this host: `dom` is `web-dom`
/// everywhere, `uikit` is `ios-uikit`, and `gtk` is `macos-gtk` on a Mac, `linux-gtk` on Linux.
/// A toolkit that exists on several platforms but has none on this host is an error that lists
/// the choices.
pub fn expand(name: &str) -> Result<String, String> {
    expand_on(name, host_os())
}

/// [`expand`] against an explicit host, so the mapping is testable off the host it runs on.
pub fn expand_on(name: &str, host: &str) -> Result<String, String> {
    let name = canonical(name);
    if name.is_empty() || name.contains('-') {
        return Ok(name.to_string());
    }
    let candidates: Vec<&Target> = TARGETS.iter().filter(|t| t.toolkit == name).collect();
    match candidates.as_slice() {
        [] => Ok(name.to_string()),
        [one] => Ok(one.name.to_string()),
        many => many
            .iter()
            .find(|t| t.host == host)
            .map(|t| t.name.to_string())
            .ok_or_else(|| {
                let names: Vec<&str> = many.iter().map(|t| t.name).collect();
                format!(
                    "`{name}` is a toolkit on several platforms; name the target: {}",
                    names.join(", ")
                )
            }),
    }
}

/// The `-t`/`--target` value parser: every comma-separated entry goes through [`expand`], so a
/// list (`day doctor verify -t gtk,dom`) expands the way single values do.
pub fn parse_arg(value: &str) -> Result<String, String> {
    let mut parts = Vec::new();
    for name in value.split(',') {
        let name = expand(name.trim())?;
        if !parts.contains(&name) {
            parts.push(name);
        }
    }
    Ok(parts.join(","))
}

pub fn host_os() -> &'static str {
    if cfg!(target_os = "macos") {
        "macos"
    } else if cfg!(target_os = "linux") {
        "linux"
    } else if cfg!(target_os = "windows") {
        "windows"
    } else {
        "other"
    }
}

/// The default target for the current host: the sensible preselection for `day new app`'s target
/// menu, the fallback when a non-interactive `day new app` gets no `--toolkit`, and what
/// `day launch`/`day build` run when given no `-t`.
///
/// Each OS has one obvious native answer except Linux, where the toolkit follows the DESKTOP the
/// user is actually running: a Qt desktop gets `linux-qt`, everything else `linux-gtk`. Getting
/// this wrong is not cosmetic: a GTK build under Plasma (or vice versa) is the one that looks
/// foreign, which is the whole thing Day exists to avoid.
pub fn host_default() -> &'static str {
    match host_os() {
        "linux" => linux_default_desktop(),
        "windows" => "windows-winui",
        _ => "macos-appkit",
    }
}

/// The target to suggest running, out of the ones an app declares.
///
/// The first declared target used to be the answer, and the scaffold's default list opens with
/// `ios-uikit`, so a fresh `day new app` on a Linux desktop finished by advising a build that
/// needs Xcode, on a machine that has none.
///
/// Preference order: the [`host_default`] when the app declares it, which is the common case and
/// the one that follows the Linux desktop's own toolkit; failing that, the first declared target
/// this host can build at all, so an app scaffolded `--toolkit ios-uikit --toolkit linux-qt` on a
/// GNOME box is still pointed at the Qt build rather than at Xcode; failing that, the first
/// declared, which is the only answer left when nothing here can build any of them.
pub fn suggested(targets: &[String]) -> &str {
    let default = host_default();
    if targets.iter().any(|t| t == default) {
        return default;
    }
    let host = host_os();
    let buildable_here = targets
        .iter()
        .find(|t| find(t).is_some_and(|t| t.host == "any" || t.host == host));
    buildable_here
        .or_else(|| targets.first())
        .map_or(default, String::as_str)
}

/// Qt or GTK for the running Linux desktop.
///
/// `XDG_CURRENT_DESKTOP` is the freedesktop-specified answer and is colon-separated for
/// derivatives (`ubuntu:GNOME`), so every component is checked; `DESKTOP_SESSION` is the older
/// fallback still set by some display managers. Unknown or unset means a plain GTK build, which is
/// the safer default: GTK is present on more Linux systems than Qt, and a headless/CI shell has no
/// desktop to match anyway.
fn linux_default_desktop() -> &'static str {
    desktop_toolkit(&[
        std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default(),
        std::env::var("XDG_SESSION_DESKTOP").unwrap_or_default(),
        std::env::var("DESKTOP_SESSION").unwrap_or_default(),
    ])
}

/// The toolkit for a set of desktop-identifying strings. Pure, so the mapping is testable
/// without mutating the process environment.
fn desktop_toolkit(values: &[String]) -> &'static str {
    const QT_DESKTOPS: [&str; 6] = ["kde", "plasma", "lxqt", "deepin", "razor", "trinity"];
    for value in values {
        for part in value.split(':') {
            let part = part.trim().to_ascii_lowercase();
            if QT_DESKTOPS.iter().any(|d| part.contains(d)) {
                return "linux-qt";
            }
        }
    }
    "linux-gtk"
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A toolkit alone names this host's target for it; full names and names outside the
    /// catalog pass through untouched.
    #[test]
    fn a_toolkit_alone_expands_to_the_hosts_target() {
        assert_eq!(expand_on("gtk", "macos").unwrap(), "macos-gtk");
        assert_eq!(expand_on("gtk", "linux").unwrap(), "linux-gtk");
        assert_eq!(expand_on("qt", "linux").unwrap(), "linux-qt");
        for (toolkit, target) in [
            ("dom", "web-dom"),
            ("uikit", "ios-uikit"),
            ("material", "android-material"),
            ("arkui", "harmony-arkui"),
            ("appkit", "macos-appkit"),
            ("winui", "windows-winui"),
            ("xaml", "windows-xaml"),
        ] {
            assert_eq!(expand_on(toolkit, "linux").unwrap(), target, "{toolkit}");
        }
        assert_eq!(expand_on("linux-gtk", "macos").unwrap(), "linux-gtk");
        assert_eq!(
            expand_on("netbsd-wxwidgets", "macos").unwrap(),
            "netbsd-wxwidgets"
        );
        assert_eq!(expand_on("wxwidgets", "macos").unwrap(), "wxwidgets");
        assert_eq!(expand_on("", "macos").unwrap(), "");
        // GTK and Qt have no Windows target; a Windows host is told which ones exist.
        for host in ["windows", "other"] {
            let err = expand_on("gtk", host).unwrap_err();
            assert!(
                err.contains("macos-gtk") && err.contains("linux-gtk"),
                "{err}"
            );
        }
        // A comma list expands entry by entry.
        let list = parse_arg("dom,uikit,web-dom").unwrap();
        assert_eq!(list, "web-dom,ios-uikit");
    }

    /// Every default names a real target; a typo here would only surface as a launch failure on
    /// the one OS that hits that arm.
    /// The desktops a Linux user actually runs, as their session variables report them.
    #[test]
    fn linux_desktops_map_to_their_toolkit() {
        let v = |s: &str| vec![s.to_string()];
        for qt in ["KDE", "plasma", "KDE:plasma", "LXQt", "Deepin"] {
            assert_eq!(desktop_toolkit(&v(qt)), "linux-qt", "{qt}");
        }
        for gtk in [
            "GNOME",
            "ubuntu:GNOME",
            "XFCE",
            "MATE",
            "Cinnamon",
            "sway",
            "",
        ] {
            assert_eq!(desktop_toolkit(&v(gtk)), "linux-gtk", "{gtk}");
        }
        // The first variable may be empty while a later one names the desktop.
        assert_eq!(
            desktop_toolkit(&[String::new(), String::new(), "plasmawayland".into()]),
            "linux-qt"
        );
        // Nothing set at all (a CI shell, a bare TTY) is GTK, not a panic.
        assert_eq!(desktop_toolkit(&[]), "linux-gtk");
    }

    #[test]
    fn the_suggested_target_is_one_this_machine_can_run() {
        let list = |names: &[&str]| -> Vec<String> {
            names.iter().map(std::string::ToString::to_string).collect()
        };

        // The scaffold's own list, which opens with `ios-uikit`. Whatever this host is, the
        // suggestion is its native target; advising an Xcode build on a Linux desktop is the
        // bug this exists to prevent.
        let scaffold = list(&[
            "ios-uikit",
            "android-material",
            "macos-appkit",
            "macos-gtk",
            "linux-gtk",
            "linux-qt",
            "windows-winui",
            "web-dom",
        ]);
        assert_eq!(suggested(&scaffold), host_default());

        // The host default is not declared, so fall to the first target this host can build,
        // not to `ios-uikit` just because it is written first.
        let host = host_os();
        let elsewhere: Vec<String> = TARGETS
            .iter()
            .filter(|t| t.host != "any" && t.host != host)
            .map(|t| t.name.to_string())
            .collect();
        if let Some(native) = TARGETS
            .iter()
            .find(|t| t.host == host && t.name != host_default())
        {
            let mut mixed = elsewhere.clone();
            mixed.push(native.name.to_string());
            assert_eq!(suggested(&mixed), native.name, "{mixed:?}");
        }

        // Nothing here can build any of them: naming the first is the only answer left,
        // and it must not invent a target the app does not declare.
        if !elsewhere.is_empty() {
            assert_eq!(suggested(&elsewhere), elsewhere[0]);
        }

        // `web-dom` declares `host: "any"`, so it counts as runnable everywhere. Put a target
        // this host cannot build in front of it, so passing means the host check chose it rather
        // than the first-declared fallback landing on it by accident.
        if let Some(foreign) = elsewhere.first() {
            let pair = list(&[foreign, "web-dom"]);
            assert_eq!(suggested(&pair), "web-dom", "{pair:?}");
        }

        // No targets at all still answers something usable rather than an empty string.
        assert_eq!(suggested(&[]), host_default());
    }

    /// An experimental host builds the target when asked to, but is never offered it by default.
    #[test]
    fn linux_builds_ios_only_as_an_experiment() {
        let ios = find("ios-uikit").unwrap();
        assert_eq!(
            (ios.host, ios.experimental_hosts),
            ("macos", &["linux"][..])
        );
        let others = TARGETS.iter().filter(|t| !t.experimental_hosts.is_empty());
        assert_eq!(others.count(), 1);
        assert_eq!(ios.experimental_here(), host_os() == "linux");
        if host_os() == "linux" {
            let declared = ["ios-uikit".to_string(), "web-dom".to_string()];
            assert_eq!(suggested(&declared), "web-dom");
        }
    }

    #[test]
    fn host_defaults_name_real_targets() {
        for name in ["macos-appkit", "windows-winui", "linux-gtk", "linux-qt"] {
            assert!(find(name).is_some(), "{name} is not in the target table");
        }
        assert!(find(host_default()).is_some());
    }
}

#[cfg(test)]
mod material_alias_tests {
    use super::*;

    #[test]
    fn aliases_expand_before_lookup_and_deduplicate() {
        assert_eq!(expand_on("mdc", "linux").unwrap(), "android-material");
        assert_eq!(
            expand_on("android-mdc", "macos").unwrap(),
            "android-material"
        );
        assert_eq!(find("android-mdc").unwrap().toolkit, "material");
        assert_eq!(
            parse_arg("mdc,android-material,android-mdc").unwrap(),
            "android-material"
        );
        assert_eq!(TARGETS.iter().filter(|t| t.os == "android").count(), 1);
    }
}
