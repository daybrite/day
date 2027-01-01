// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

//! ios-uikit → App Store .ipa. With an App Store profile installed for the app id: an unsigned
//! arm64 device build, then `day sign apply` over that profile and its distribution identity,
//! which is how a release pipeline signs after the build. Without one: `xcodebuild archive` +
//! `-exportArchive` with automatic signing through an App Store Connect API key.
//! Without `signing.ios` config this degrades loudly to an unsigned device .ipa
//! (`-unsigned.ipa`): a real `-sdk iphoneos` Release build with code signing disabled,
//! packaged as `Payload/<App>.app`. It cannot launch as-is; the developer signs it
//! (codesign / Xcode's Devices window) or sideloads it with AltStore/SideStore, which re-sign
//! every binary with the user's own Apple ID anyway (§16.5).

use std::path::{Path, PathBuf};
use std::process::Command;

use super::settings::{PackOptions, resolve_degradable};
use super::{Artifact, PackError, SignTier, run_tool};
use crate::meta::Project;
use crate::ops::status;
use crate::targets::Target;

pub fn pack(
    project: &Project,
    target: &'static Target,
    opts: &PackOptions,
    dist: &Path,
) -> Result<Artifact, PackError> {
    let ios = project
        .manifest
        .signing
        .as_ref()
        .and_then(|s| s.ios.as_ref());
    // Linux builds the same bundle through x86Sim, and Apple's signing tools are on a Mac.
    if target.experimental_here() {
        status(
            "Warning",
            "packing an UNSIGNED device .ipa: signing one takes a macos host",
        );
        return unsigned_ipa(project, target, opts, dist);
    }
    if opts.no_sign || ios.is_none() {
        if ios.is_none() {
            status(
                "Warning",
                "no signing.ios config — packing an UNSIGNED device .ipa (sideload it with \
                 AltStore/SideStore or sign it yourself; a signed .ipa needs signing.ios: \
                 {team, key-id, issuer, key-path})",
            );
        }
        return unsigned_ipa(project, target, opts, dist);
    }
    let ios = ios.unwrap();

    // A team that references an unset secret degrades to the unsigned device .ipa (§20).
    let Some(team) = resolve_degradable(&ios.team, "signing.ios.team").map_err(PackError::Sign)?
    else {
        status(
            "Warning",
            "signing.ios.team unresolved — packing an UNSIGNED device .ipa instead of a signed one",
        );
        return unsigned_ipa(project, target, opts, dist);
    };
    // An App Store profile installed for the app id: the build is unsigned, and the .ipa is
    // then signed with that profile and its own distribution identity, exactly as `day sign
    // apply` does for a release pipeline that signs after the build. xcodebuild's own signing
    // never runs, so nothing is provisioned or minted. It has to be this way round: an
    // automatic archive on a CI runner's fresh keychain created a new development certificate
    // every run, until the account was full ("Your account has reached the maximum number of
    // certificates", Day-Showcase v0.4.13, 2026-09-24), and a manual archive cannot be scoped
    // to the app target, since the profile setting reaches the Swift package targets, which
    // refuse it ("does not support provisioning profiles").
    if let Some(profile) = crate::mobile::installed_store_profile(&project.manifest.app.id) {
        return signed_over_profile(project, target, opts, dist, &profile);
    }
    let method = ios
        .export_method
        .clone()
        .unwrap_or_else(|| "app-store-connect".into());
    // ASC API key: all-or-nothing triple; without it xcodebuild uses the local Xcode account session.
    let key_id = resolve_field(ios.key_id.as_ref(), "signing.ios.key-id")?;
    let issuer = resolve_field(ios.issuer.as_ref(), "signing.ios.issuer")?;
    let key_path = resolve_field(ios.key_path.as_ref(), "signing.ios.key-path")?;
    let asc = match (key_id, issuer, key_path) {
        (Some(k), Some(i), Some(p)) => {
            if !Path::new(&p).exists() {
                return Err(PackError::Sign(format!("ASC key file not found: {p}")));
            }
            Some((k, i, p))
        }
        (None, None, None) => None,
        _ => {
            return Err(PackError::Sign(
                "signing.ios: key-id, issuer and key-path must be set together".into(),
            ));
        }
    };
    // Without the ASC key, Automatic signing leans on the local Xcode account session, which
    // exists on a developer's Mac and never on a CI runner, where the archive can only end in
    // "No Accounts". A resolved team with an unresolved key trio on CI is therefore not a
    // signing configuration, it is half of one: degrade to the unsigned device .ipa the same
    // loud way every other unresolved signing input does (§20), instead of failing the tag
    // build inside xcodebuild.
    if asc.is_none() && std::env::var("CI").is_ok_and(|v| !v.is_empty() && v != "false") {
        status(
            "Warning",
            "signing.ios.team is set but key-id/issuer/key-path are not, and this is CI (no \
             Xcode account session for Automatic signing) — packing an UNSIGNED device .ipa",
        );
        return unsigned_ipa(project, target, opts, dist);
    }

    let name = &project.manifest.app.name;
    let version = &project.manifest.app.version;
    let title = project
        .manifest
        .app
        .title
        .clone()
        .unwrap_or_else(|| name.clone());

    // The DayPieces SwiftPM package must exist before xcodebuild resolves the project.
    let floor = crate::mobile::prepare_ios(project).map_err(PackError::Other)?;
    ensure_shared_scheme(project).map_err(PackError::Other)?;

    let build_dir = project.root.join("build/day/ios-uikit");
    let archive = build_dir.join(format!("{title}.xcarchive"));
    let _ = std::fs::remove_dir_all(&archive);
    let day_bin = std::env::current_exe().map_err(|e| PackError::Other(e.to_string()))?;

    // --- archive (device, Release, automatic signing) -----------------------
    status(
        "Building",
        "ios-uikit (xcodebuild archive, generic/platform=iOS)",
    );
    let mut cmd = Command::new("xcodebuild");
    crate::ops::apply_determinism(&mut cmd);
    crate::ops::apply_xcode_hygiene(&mut cmd);
    cmd.current_dir(project.root.join("platform/ios"))
        .arg("-project")
        .arg(crate::xcode::project_dir(&project.root, "ios"))
        .args(["-scheme", "Runner"])
        .args(["-configuration", "Release"])
        .args(["-destination", "generic/platform=iOS"])
        .arg("-archivePath")
        .arg(&archive)
        .arg("-derivedDataPath")
        .arg(build_dir.join("archive-dd"))
        .arg("-allowProvisioningUpdates")
        // The scaffold Xcode project disables signing for simulator development; the archive build
        // re-enables it from the command line (command-line settings override the project).
        .arg("CODE_SIGNING_ALLOWED=YES")
        .arg("CODE_SIGN_STYLE=Automatic")
        .arg("CODE_SIGN_IDENTITY=Apple Development")
        .arg(format!("DEVELOPMENT_TEAM={team}"))
        .arg(format!("MARKETING_VERSION={version}"))
        .arg(format!(
            "CURRENT_PROJECT_VERSION={}",
            project.manifest.app.build
        ))
        .arg(format!("DAY_BIN={}", day_bin.display()))
        // `archive` already implies DEPLOYMENT_POSTPROCESSING, but state it so the signed and
        // unsigned lanes ship the same shape of binary.
        .args(REPRODUCIBLE_BUILD_SETTINGS)
        .args(NO_SELECTOR_STUBS)
        .arg(crate::mobile::apple_linker_setting(&project.root));
    // Xcode exports its build settings to the script phases, which is how `day xcode-backend`
    // learns which flavor it is building. Without it that phase reads Day.toml alone and rewrites
    // the generated xcconfig with the base app's identity, which its freshness check reports as
    // "app metadata changed since Xcode read it" (§16.6).
    if let Some(setting) = crate::flavor::setting() {
        cmd.arg(setting);
    }
    // App extensions keep their own deployment target and entitlements (extensions::cli_setting).
    let has_extensions = !crate::extensions::resolve(project, crate::extensions::Os::Ios)
        .map_err(PackError::Other)?
        .is_empty();
    if let Some(f) = &floor {
        cmd.arg(crate::extensions::cli_setting(
            "IPHONEOS_DEPLOYMENT_TARGET",
            f,
            has_extensions,
        ));
    }
    // `[signing.ios] entitlements` wins over the xcconfig's own setting here too, so both lanes
    // sign with the same file; Xcode resolves its variables and checks it against the profile.
    if let Some(e) = &ios.entitlements {
        let path = super::settings::interpolate(e)
            .map_err(|e| PackError::Sign(format!("signing.ios.entitlements: {e}")))?;
        cmd.arg(crate::extensions::cli_setting(
            "CODE_SIGN_ENTITLEMENTS",
            &project.root.join(path).display().to_string(),
            has_extensions,
        ));
    }
    cmd.arg("archive");
    if let Some((k, i, p)) = &asc {
        cmd.args(["-authenticationKeyID", k])
            .args(["-authenticationKeyIssuerID", i])
            .arg("-authenticationKeyPath")
            .arg(std::fs::canonicalize(p).unwrap_or_else(|_| PathBuf::from(p)));
    }
    run_tool(&mut cmd, "xcodebuild archive").map_err(PackError::Sign)?;

    // --- export (.ipa) -------------------------------------------------------
    // Automatic: this path runs only without an installed App Store profile (the one above
    // signs over the profile without xcodebuild), so Xcode's cloud-managed signing supplies
    // the distribution certificate, which needs a developer's Xcode account session.
    let export_plist = build_dir.join("ExportOptions.plist");
    std::fs::write(
        &export_plist,
        export_options(&method, &team, &project.manifest.app.id, None),
    )
    .map_err(|e| PackError::Other(e.to_string()))?;
    let export_dir = build_dir.join("export");
    let _ = std::fs::remove_dir_all(&export_dir);
    status("Packing", &format!("xcodebuild -exportArchive ({method})"));
    let mut cmd = Command::new("xcodebuild");
    crate::ops::apply_determinism(&mut cmd);
    crate::ops::apply_xcode_hygiene(&mut cmd);
    cmd.current_dir(project.root.join("platform/ios"))
        .arg("-exportArchive")
        .arg("-archivePath")
        .arg(&archive)
        .arg("-exportPath")
        .arg(&export_dir)
        .arg("-exportOptionsPlist")
        .arg(&export_plist)
        .arg("-allowProvisioningUpdates");
    if let Some((k, i, p)) = &asc {
        cmd.args(["-authenticationKeyID", k])
            .args(["-authenticationKeyIssuerID", i])
            .arg("-authenticationKeyPath")
            .arg(std::fs::canonicalize(p).unwrap_or_else(|_| PathBuf::from(p)));
    }
    run_tool(&mut cmd, "xcodebuild -exportArchive").map_err(PackError::Sign)?;

    let ipa = std::fs::read_dir(&export_dir)
        .map_err(|e| PackError::Other(e.to_string()))?
        .flatten()
        .map(|e| e.path())
        .find(|p| p.extension().and_then(|x| x.to_str()) == Some("ipa"))
        .ok_or_else(|| {
            PackError::Other(format!("no .ipa exported under {}", export_dir.display()))
        })?;
    let out = dist.join(super::naming::artifact_file(
        project,
        target,
        opts,
        &[],
        "ipa",
    ));
    std::fs::copy(&ipa, &out).map_err(|e| PackError::Other(e.to_string()))?;
    Ok(Artifact {
        path: out,
        kind: "ipa",
        sha256: String::new(),
        tier: SignTier::Release,
    })
}

/// The release .ipa from an unsigned build and an installed App Store profile: `unsigned_ipa`
/// builds and packages with signing off, `sign::apply` signs the package with the profile and
/// the SHA-1 of its certificate (which names one identity in a keychain holding several), and
/// the unsigned intermediate is removed so the dist holds one .ipa.
fn signed_over_profile(
    project: &Project,
    target: &'static Target,
    opts: &PackOptions,
    dist: &Path,
    profile: &crate::mobile::InstalledStoreProfile,
) -> Result<Artifact, PackError> {
    status(
        "Signing",
        &format!(
            "over the installed App Store profile {} ({}), after an unsigned build",
            profile.name, profile.uuid
        ),
    );
    // Each app extension is signed over its own installed App Store profile.
    let mut extension_profiles = Vec::new();
    for r in
        crate::extensions::resolve(project, crate::extensions::Os::Ios).map_err(PackError::Other)?
    {
        let ext = crate::mobile::installed_store_profile(&r.bundle_id).ok_or_else(|| {
            PackError::Sign(format!(
                "no installed App Store profile covers the app extension {} ({}); create one \
                 for that app id and install it, or remove the app's App Store profile to let \
                 Xcode sign the archive",
                r.bundle_id, r.name
            ))
        })?;
        extension_profiles.push((r.name.clone(), ext.path));
    }
    let unsigned = unsigned_ipa(project, target, opts, dist)?;
    let out = dist.join(super::naming::artifact_file(
        project,
        target,
        opts,
        &[],
        "ipa",
    ));
    crate::sign::apply(
        Some(project),
        &unsigned.path,
        Some(&out),
        crate::sign::AppleOverrides {
            profile: Some(&profile.path),
            identity: Some(&profile.cert_sha1),
            // The project's own: `[signing.ios] entitlements`, else the xcconfig's
            // `CODE_SIGN_ENTITLEMENTS`, within what the profile grants (`sign::apply`).
            entitlements: None,
            installer_identity: None,
            extension_profiles: &extension_profiles,
        },
        crate::sign::AndroidOverrides::default(),
        crate::sign::OhosOverrides::default(),
        false,
    )
    .map_err(|e| PackError::Sign(e.to_string()))?;
    let _ = std::fs::remove_file(&unsigned.path);
    Ok(Artifact {
        path: out,
        kind: "ipa",
        sha256: String::new(),
        tier: SignTier::Release,
    })
}

/// A configured-but-optional signing field: absent config stays None; an unset secret degrades.
fn resolve_field(raw: Option<&String>, what: &str) -> Result<Option<String>, PackError> {
    match raw {
        None => Ok(None),
        Some(r) => resolve_degradable(r, what).map_err(PackError::Sign),
    }
}

/// `ExportOptions`; Xcode ≥15.4 method names ("app-store-connect", "release-testing"). Automatic
/// signing, or manual over an installed App Store `profile` for `app_id` (its UUID and the
/// SHA-1 of its certificate, which names one identity even when the keychain holds several).
pub(crate) fn export_options(
    method: &str,
    team: &str,
    app_id: &str,
    profile: Option<&crate::mobile::InstalledStoreProfile>,
) -> String {
    let signing = match profile {
        Some(p) => format!(
            r"  <key>signingStyle</key><string>manual</string>
  <key>signingCertificate</key><string>{}</string>
  <key>provisioningProfiles</key><dict>
    <key>{app_id}</key><string>{}</string>
  </dict>
",
            p.cert_sha1, p.uuid
        ),
        None => "  <key>signingStyle</key><string>automatic</string>\n".to_string(),
    };
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>method</key><string>{method}</string>
  <key>teamID</key><string>{team}</string>
{signing}  <key>uploadSymbols</key><true/>
  <key>destination</key><string>export</string>
</dict></plist>
"#
    )
}

/// `xcodebuild archive` needs a scheme (targets aren't archivable). The scaffold ships none, but
/// the host carries a stable Runner id. Read its product and id from project.xcproj.
fn ensure_shared_scheme(project: &Project) -> Result<(), String> {
    let xcodeproj = crate::xcode::ensure(project, "ios")?;
    let scheme = xcodeproj.join("xcshareddata/xcschemes/Runner.xcscheme");
    if scheme.exists() {
        return Ok(());
    }
    let (target_id, product) = crate::xcode::scheme_identity(&xcodeproj.join("project.xcproj"))?;
    let target_id = xml_attribute(&target_id);
    let product = xml_attribute(&product);
    std::fs::create_dir_all(scheme.parent().unwrap()).map_err(|e| e.to_string())?;
    let xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<Scheme LastUpgradeVersion="1500" version="1.7">
  <BuildAction parallelizeBuildables="YES" buildImplicitDependencies="YES">
    <BuildActionEntries>
      <BuildActionEntry buildForTesting="YES" buildForRunning="YES" buildForProfiling="YES" buildForArchiving="YES" buildForAnalyzing="YES">
        <BuildableReference BuildableIdentifier="primary" BlueprintIdentifier="{target_id}" BuildableName="{product}" BlueprintName="Runner" ReferencedContainer="container:DayApp.xcodeproj"/>
      </BuildActionEntry>
    </BuildActionEntries>
  </BuildAction>
  <ArchiveAction buildConfiguration="Release" revealArchiveInOrganizer="YES"/>
  <LaunchAction buildConfiguration="Debug" selectedDebuggerIdentifier="Xcode.DebuggerFoundation.Debugger.LLDB" selectedLauncherIdentifier="Xcode.DebuggerFoundation.Launcher.LLDB" launchStyle="0" useCustomWorkingDirectory="NO" ignoresPersistentStateOnLaunch="NO" debugDocumentVersioning="YES" debugServiceExtension="internal" allowLocationSimulation="YES">
    <BuildableProductRunnable runnableDebuggingMode="0">
      <BuildableReference BuildableIdentifier="primary" BlueprintIdentifier="{target_id}" BuildableName="{product}" BlueprintName="Runner" ReferencedContainer="container:DayApp.xcodeproj"/>
    </BuildableProductRunnable>
  </LaunchAction>
</Scheme>
"#
    );
    std::fs::write(&scheme, xml).map_err(|e| e.to_string())?;
    status("Generated", &format!("{}", scheme.display()));
    Ok(())
}

fn xml_attribute(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

/// Build settings that keep the shipped iOS binary reproducible (DESIGN.md §20.3).
///
/// Without these, `ld` leaves a debug map in the linked Mach-O: one `N_OSO` stab per object file,
/// each holding that `.o`'s absolute path under `SYMROOT`. `SYMROOT` derives from the project root,
/// so the same commit built in two different directories yields two different binaries: 267
/// differing entries for the showcase app. Stripping the debug map removes them (and ~700 KB).
///
/// Xcode runs `dsymutil` before `strip`, so the `.dSYM` is still produced and crash symbolication
/// is unaffected: the debug info moves out of the shipped binary rather than being discarded.
/// `STRIP_STYLE=debugging` keeps the dynamic symbol table intact, so backtraces still resolve
/// exported frames.
/// The compiler flags suppress selector stubs in sources built by Xcode. Native objects from
/// Cargo or prebuilt libraries can still reference `_objc_msgSend$<selector>`. Both pack paths
/// also apply [`crate::mobile::apple_linker_setting`] at the final link so these stubs share
/// the ordinary `_objc_msgSend` entry.
const REPRODUCIBLE_BUILD_SETTINGS: [&str; 3] = [
    "DEPLOYMENT_POSTPROCESSING=YES",
    "STRIP_INSTALLED_PRODUCT=YES",
    "STRIP_STYLE=debugging",
];

/// The part of [`REPRODUCIBLE_BUILD_SETTINGS`] only Apple's clang takes. The open-source clang on
/// Linux rejects the flag, and does not make these stubs unless it is told a linker version.
const NO_SELECTOR_STUBS: [&str; 2] = [
    "OTHER_CFLAGS=$(inherited) -fno-objc-msgsend-selector-stubs",
    "OTHER_SWIFT_FLAGS=$(inherited) -Xcc -fno-objc-msgsend-selector-stubs",
];

/// Zip what `root` holds into `out`, where `ditto` is not there to: names sorted, links kept as
/// links, and no owner or access time, so the same tree always makes the same file.
fn zip_tree(root: &Path, out: &Path) -> Result<(), String> {
    use std::io::Write as _;

    let mut names = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let read =
            std::fs::read_dir(&dir).map_err(|e| format!("reading {}: {e}", dir.display()))?;
        for entry in read {
            let entry = entry.map_err(|e| format!("reading {}: {e}", dir.display()))?;
            let path = entry.path();
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                stack.push(path.clone());
            }
            if let Some(name) = path.strip_prefix(root).ok().and_then(Path::to_str) {
                names.push(name.to_string());
            }
        }
    }
    names.sort();
    let mut zip = Command::new("zip")
        .args(["-q", "-X", "-y", "-@"])
        .arg(out)
        .current_dir(root)
        .env("TZ", "UTC") // a zip's times are local ones
        .stdin(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| format!("could not run `zip` (apt install zip): {e}"))?;
    if let Some(mut stdin) = zip.stdin.take() {
        stdin
            .write_all((names.join("\n") + "\n").as_bytes())
            .map_err(|e| format!("zip: {e}"))?;
    }
    let status = zip.wait().map_err(|e| format!("zip: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("zip {} failed ({status})", out.display()))
    }
}

/// The unsigned fallback: a real device build (`-sdk iphoneos`, Release) with code signing
/// disabled, packaged as `Payload/<App>.app` inside a `-unsigned.ipa`. It cannot launch until
/// signed; AltStore/SideStore re-sign it with the user's own Apple ID on install, or the
/// developer signs it directly (codesign / Xcode's Devices window).
fn unsigned_ipa(
    project: &Project,
    target: &'static Target,
    opts: &PackOptions,
    dist: &Path,
) -> Result<Artifact, PackError> {
    let version = &project.manifest.app.version;

    // The same pre-build staging the signed path (and build_ios) performs.
    let floor = crate::mobile::prepare_ios(project).map_err(PackError::Other)?;

    let build_dir = project.root.join("build/day/ios-uikit");
    let symroot = build_dir.join("pack-unsigned");
    let day_bin = std::env::current_exe().map_err(|e| PackError::Other(e.to_string()))?;
    status("Building", "ios-uikit (xcodebuild, iphoneos, unsigned)");
    let (mut cmd, runner) = crate::simulator::xcodebuild_runner().map_err(PackError::Other)?;
    crate::ops::apply_determinism(&mut cmd);
    crate::ops::apply_xcode_hygiene(&mut cmd);
    cmd.current_dir(project.root.join("platform/ios"))
        .arg("-project")
        .arg(crate::xcode::ensure(project, "ios").map_err(PackError::Other)?)
        .args(runner)
        .args(["-configuration", "Release", "-sdk", "iphoneos"])
        .args(["-arch", "arm64"])
        .arg(format!("SYMROOT={}", symroot.display()))
        .arg("CODE_SIGNING_ALLOWED=NO")
        .arg("CODE_SIGNING_REQUIRED=NO")
        .arg(format!("MARKETING_VERSION={version}"))
        .arg(format!(
            "CURRENT_PROJECT_VERSION={}",
            project.manifest.app.build
        ))
        .arg(format!("DAY_BIN={}", day_bin.display()))
        .args(REPRODUCIBLE_BUILD_SETTINGS)
        .arg(crate::mobile::apple_linker_setting(&project.root));
    if !target.experimental_here() {
        cmd.args(NO_SELECTOR_STUBS);
    }
    // The same crossing as the archive build above: the script phase calls `day` back.
    if let Some(setting) = crate::flavor::setting() {
        cmd.arg(setting);
    }
    if let Some(f) = &floor {
        let has_extensions = !crate::extensions::resolve(project, crate::extensions::Os::Ios)
            .map_err(PackError::Other)?
            .is_empty();
        cmd.arg(crate::extensions::cli_setting(
            "IPHONEOS_DEPLOYMENT_TARGET",
            f,
            has_extensions,
        ));
    }
    run_tool(cmd.arg("build"), "xcodebuild (iphoneos, unsigned)").map_err(PackError::Other)?;

    let products = symroot.join("Release-iphoneos");
    let app = std::fs::read_dir(&products)
        .map_err(|e| PackError::Other(format!("reading {}: {e}", products.display())))?
        .flatten()
        .map(|e| e.path())
        .find(|p| p.extension().and_then(|x| x.to_str()) == Some("app"))
        .ok_or_else(|| PackError::Other(format!("no .app bundle in {}", products.display())))?;

    // .ipa layout: a zip whose root holds Payload/<App>.app.
    let staging = build_dir.join("ipa-staging");
    let payload = staging.join("Payload");
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(&payload).map_err(|e| PackError::Other(e.to_string()))?;
    let staged = payload.join(app.file_name().unwrap_or_default());
    if target.experimental_here() {
        super::copy_tree(&app, &staged).map_err(PackError::Other)?;
    } else {
        run_tool(Command::new("ditto").arg(&app).arg(&staged), "ditto stage")
            .map_err(PackError::Other)?;
    }
    // The `unsigned` token survives into the release name; release CI strips it so the
    // published asset keeps one name whether or not the run had signing material.
    let out = dist.join(super::naming::artifact_file(
        project,
        target,
        opts,
        &["unsigned"],
        "ipa",
    ));
    let _ = std::fs::remove_file(&out);
    super::normalize_mtimes(&staging).map_err(PackError::Other)?;
    if target.experimental_here() {
        zip_tree(&staging, &out).map_err(PackError::Other)?;
    } else {
        run_tool(
            Command::new("ditto")
                .args(["-c", "-k"])
                .arg(&staging)
                .arg(&out),
            "ditto zip",
        )
        .map_err(PackError::Other)?;
    }
    Ok(Artifact {
        path: out,
        kind: "ipa-unsigned",
        sha256: String::new(),
        tier: SignTier::Unsigned,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn export_options_plist_shape() {
        let plist = export_options("app-store-connect", "TEAM123", "dev.example.app", None);
        assert!(plist.contains("<key>method</key><string>app-store-connect</string>"));
        assert!(plist.contains("<key>teamID</key><string>TEAM123</string>"));
        assert!(plist.contains("<key>signingStyle</key><string>automatic</string>"));
        assert!(!plist.contains("provisioningProfiles"));
    }

    #[test]
    fn export_options_manual_over_installed_profile() {
        let profile = crate::mobile::InstalledStoreProfile {
            name: "Example AppStore".into(),
            uuid: "f33f4b74-2104-48e9-808c-ed82515fa918".into(),
            cert_sha1: "0FD8A837309AC6BC2675F014736B8BE4E9AEF17C".into(),
            path: PathBuf::from("/tmp/example.mobileprovision"),
        };
        let plist = export_options(
            "app-store-connect",
            "TEAM123",
            "dev.example.app",
            Some(&profile),
        );
        assert!(plist.contains("<key>signingStyle</key><string>manual</string>"));
        assert!(plist.contains(
            "<key>signingCertificate</key><string>0FD8A837309AC6BC2675F014736B8BE4E9AEF17C</string>"
        ));
        assert!(plist.contains(
            "<key>dev.example.app</key><string>f33f4b74-2104-48e9-808c-ed82515fa918</string>"
        ));
    }

    #[test]
    fn shared_scheme_preserves_readable_and_legacy_json_target_ids() {
        // Synthetic app fixture; no repository or Git commands are involved.
        let root = std::env::temp_dir().join(format!("day-scheme-json-{}", std::process::id()));
        std::fs::create_dir_all(root.join("platform/ios/DayApp.xcodeproj")).unwrap();
        let project = Project {
            root: root.clone(),
            manifest: toml::from_str(
                "schema = 1\n[app]\nid = 'dev.example.fixture'\ntitle = 'Fixture'\n",
            )
            .unwrap(),
        };
        let source = crate::template::builtin_app()
            .into_iter()
            .find(|f| f.path == "platform/ios/DayApp.xcodeproj/project.xcproj")
            .unwrap();
        let json = root.join(&source.path);
        let scheme =
            root.join("platform/ios/DayApp.xcodeproj/xcshareddata/xcschemes/Runner.xcscheme");
        for id in ["Runner", "DA0000000000000000000020"] {
            let mut doc = ycode_project::ProjectDocument::parse(
                String::from_utf8(source.bytes.clone()).unwrap(),
            )
            .unwrap();
            doc.set("/targets/0/id", id.into()).unwrap();
            std::fs::write(&json, doc.source()).unwrap();
            let _ = std::fs::remove_file(&scheme);
            ensure_shared_scheme(&project).unwrap();
            let xml = std::fs::read_to_string(&scheme).unwrap();
            assert!(xml.contains(&format!("BlueprintIdentifier=\"{id}\"")));
            assert!(xml.contains("BuildableName=\"DayApp.app\""));
            // Existing shared schemes, including custom actions, remain untouched.
            let customized = format!("{xml}<!-- fixture custom action -->");
            std::fs::write(&scheme, &customized).unwrap();
            ensure_shared_scheme(&project).unwrap();
            assert_eq!(std::fs::read_to_string(&scheme).unwrap(), customized);
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn archive_scheme_is_written_beside_the_generated_host() {
        let root = std::env::temp_dir().join(format!("day-scheme-derived-{}", std::process::id()));
        let host = root.join("platform/ios");
        std::fs::create_dir_all(host.join("Runner")).unwrap();
        for file in ["Runner/main.swift", "Runner/Info.plist"] {
            std::fs::write(host.join(file), "synthetic fixture").unwrap();
        }
        std::fs::write(host.join("DayApp.xcconfig"), "PRODUCT_NAME = Fixture\n").unwrap();
        let project = Project {
            root: root.clone(),
            manifest: toml::from_str("schema = 1\n[app]\nid = 'dev.example.fixture'\n").unwrap(),
        };
        ensure_shared_scheme(&project).unwrap();
        assert!(!host.join("DayApp.xcodeproj").exists());
        let scheme = root
            .join("build/day/xcode/ios/DayApp.xcodeproj/xcshareddata/xcschemes/Runner.xcscheme");
        let xml = std::fs::read_to_string(scheme).unwrap();
        assert!(xml.contains("BlueprintIdentifier=\"Runner\""));
        assert!(xml.contains("BuildableName=\"Fixture.app\""));
        std::fs::remove_dir_all(root).unwrap();
    }
}
