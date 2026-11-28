// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::Deserialize;

use super::{copy_locale_files, dir_locales, validate_tag};
use crate::store::default_locale;

#[derive(Deserialize)]
struct Metadata {
    packages: Vec<Package>,
    workspace_members: BTreeSet<String>,
}

#[derive(Deserialize)]
struct Package {
    id: String,
    manifest_path: PathBuf,
}

/// Ask Cargo to expand globs, implicit path members and exclusions. A sibling app or
/// vendored dependency inside a checkout need not be a member of its Cargo workspace.
pub(super) fn members(root: &Path) -> Result<Vec<PathBuf>, String> {
    let output = Command::new("cargo")
        .current_dir(root)
        .args([
            "metadata",
            "--format-version",
            "1",
            "--offline",
            "--no-deps",
        ])
        .output()
        .map_err(|e| format!("cargo metadata: {e}"))?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).into_owned());
    }
    let meta: Metadata =
        serde_json::from_slice(&output.stdout).map_err(|e| format!("cargo metadata: {e}"))?;
    // Cargo reports each manifest under the directory as it was spelled, which on Windows differs
    // from the canonical form by the `\\?\` prefix and by any short (`RUNNER~1`) name. Both sides
    // are canonicalized, so the app is recognized as itself and a member below it as below it.
    let canonical = |p: &Path| {
        p.canonicalize()
            .map(crate::meta::strip_verbatim)
            .map_err(|e| format!("{}: {e}", p.display()))
    };
    let base = canonical(root)?;
    let mut dirs = Vec::new();
    for pkg in meta.packages {
        if !meta.workspace_members.contains(&pkg.id) {
            continue;
        }
        let Some(dir) = pkg.manifest_path.parent() else {
            continue;
        };
        let dir = canonical(dir)?;
        if dir != base && dir.join("resource/locales").is_dir() {
            dirs.push(match dir.strip_prefix(&base) {
                Ok(rel) => root.join(rel),
                Err(_) => dir,
            });
        }
    }
    dirs.sort();
    Ok(dirs)
}

fn catalog_files(dir: &Path) -> Result<BTreeSet<OsString>, String> {
    let entries = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut names = BTreeSet::new();
    for entry in entries {
        let entry = entry.map_err(|e| format!("{}: {e}", dir.display()))?;
        if entry.path().extension().is_some_and(|e| e == "ftl") {
            names.insert(entry.file_name());
        }
    }
    Ok(names)
}

pub(super) fn inspect(root: &Path, member: &Path) -> Result<(Vec<String>, Vec<String>), String> {
    let dir = member.join("resource/locales");
    let tags = dir_locales(&dir).unwrap_or_default();
    let expected = dir_locales(&root.join("resource/locales")).unwrap_or_default();
    let mut issues = Vec::new();
    for tag in &expected {
        if !tags.contains(tag) {
            issues.push(format!("missing {}", dir.join(tag).display()));
        }
    }
    for tag in &tags {
        if !expected.contains(tag) {
            issues.push(format!(
                "{} is absent from the app catalog",
                dir.join(tag).display()
            ));
        }
    }
    let Some(default) = default_locale(&tags) else {
        issues.push(format!("{} has no default locale", dir.display()));
        return Ok((tags, issues));
    };
    if let Err(message) = day_build::render_crate_locales(&dir, "review") {
        issues.push(format!("{}: {message}", dir.display()));
    }
    let reference = dir.join(&default);
    let files = catalog_files(&reference)?;
    for tag in tags.iter().filter(|t| **t != default) {
        let actual = catalog_files(&dir.join(tag))?;
        for name in files.symmetric_difference(&actual) {
            issues.push(format!(
                "{}: file set differs from {default} at {}",
                dir.join(tag).display(),
                name.to_string_lossy()
            ));
        }
        for name in files.intersection(&actual) {
            let read_keys = |path: PathBuf| {
                std::fs::read_to_string(&path)
                    .map(|s| {
                        day_build::ftl_key_offsets(&s)
                            .into_iter()
                            .map(|(key, _)| key)
                            .collect::<BTreeSet<_>>()
                    })
                    .map_err(|e| format!("{}: {e}", path.display()))
            };
            let path = dir.join(tag).join(name);
            let keys = read_keys(path.clone())?;
            for key in read_keys(reference.join(name))?.symmetric_difference(&keys) {
                issues.push(format!(
                    "{}: message set differs from {default} at {key}",
                    path.display()
                ));
            }
        }
    }
    Ok((tags, issues))
}

pub(super) fn edit(
    root: &Path,
    members: &[PathBuf],
    tag: &str,
    removing: bool,
) -> Result<Vec<String>, String> {
    validate_tag(tag)?;
    let mut catalogs = Vec::new();
    for member in members {
        let dir = member.join("resource/locales");
        let default = default_locale(&dir_locales(&dir).unwrap_or_default())
            .ok_or_else(|| format!("{} has no default locale", dir.display()))?;
        if removing && default == tag {
            return Err(format!(
                "cannot remove the default locale {tag} of {}",
                member.display()
            ));
        }
        catalogs.push((dir, default));
    }
    let mut changes = if removing {
        super::remove(root, tag)?
    } else {
        super::add(root, tag)?
    };
    for (dir, default) in catalogs {
        let to = dir.join(tag);
        if removing {
            if to.is_dir() {
                std::fs::remove_dir_all(&to).map_err(|e| format!("{}: {e}", to.display()))?;
                changes.push(format!("removed {}", to.display()));
            }
        } else if tag != default {
            let header = format!(
                "# TODO: translate — copied from {default}/ by `day localize add {tag} --workspace`.\n"
            );
            let n = copy_locale_files(&dir.join(default), &to, "ftl", Some(&header), None)?;
            if n > 0 {
                changes.push(format!("copied {n} file(s) to {}", to.display()));
            }
        }
    }
    Ok(changes)
}
