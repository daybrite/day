// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

//! Read-only inspection. Never prepare or migrate a config to answer --status.

use super::{CliError, locks, read_lock};
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(serde::Serialize)]
struct Report {
    mode: &'static str,
    active_lock: PathBuf,
    release_lock: PathBuf,
    release_status: &'static str,
    unused_patches: usize,
    diagnostic: Option<String>,
}

/// Inspect Cargo's ordinary project configuration in order of precedence.
/// An ancestor can contribute a patch even when a nearer file selects the lock.
fn active(root: &Path, release: &Path) -> Result<(&'static str, PathBuf), String> {
    let mut selected = std::env::var_os("CARGO_RESOLVER_LOCKFILE_PATH").map(|p| root.join(p));
    let mut local = false;
    let mut patched = false;
    let home = std::env::var_os("CARGO_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::home_dir().map(|p| p.join(".cargo")));
    for dir in root.ancestors().map(|p| p.join(".cargo")).chain(home) {
        let Some(file) = ["config", "config.toml"]
            .map(|f| dir.join(f))
            .into_iter()
            .find(|p| p.is_file())
        else {
            continue;
        };
        let doc =
            super::patch_doc(&file).ok_or_else(|| format!("Cannot read {}", file.display()))?;
        if let Some(path) = doc
            .get("resolver")
            .and_then(|r| r.get("lockfile-path"))
            .and_then(toml::Value::as_str)
        {
            selected.get_or_insert_with(|| dir.parent().unwrap_or(root).join(path));
        }
        if let Some(tables) = doc.get("patch").and_then(toml::Value::as_table) {
            patched |= !tables.is_empty();
            local |= tables
                .values()
                .filter_map(toml::Value::as_table)
                .flat_map(toml::Table::values)
                .any(|entry| entry.get("path").is_some());
        }
        local |= doc.get("paths").is_some();
        patched |= doc.get("source").is_some();
    }
    let lock = selected.unwrap_or_else(|| release.to_path_buf());
    let mode = if local {
        "local"
    } else if patched {
        "patched"
    } else if lock != release {
        "custom"
    } else {
        "workspace"
    };
    Ok((mode, lock))
}

fn inspect(root: &Path) -> Result<Report, String> {
    let located = Command::new("cargo")
        .current_dir(root)
        .args(["locate-project", "--workspace", "--message-format", "plain"])
        .output()
        .map_err(|e| format!("cargo locate-project: {e}"))?;
    if !located.status.success() {
        return Err(String::from_utf8_lossy(&located.stderr).trim().to_owned());
    }
    let manifest = PathBuf::from(String::from_utf8_lossy(&located.stdout).trim());
    let release_lock = manifest.with_file_name("Cargo.lock");
    let (mode, active_lock) = active(root, &release_lock)?;
    let unused_patches = read_lock(&release_lock)
        .and_then(|d| Some(d.get("patch")?.get("unused")?.as_array()?.len()))
        .unwrap_or(0);

    // Cargo discovers config from the working directory, independent of --manifest-path.
    // Also select the exact lock explicitly, even if the environment overrides its location.
    let (release_status, diagnostic) = if release_lock.is_file() {
        let mut cmd = Command::new("cargo");
        locks::select(&mut cmd, &release_lock);
        let out = cmd
            .current_dir(std::env::temp_dir())
            .env_remove("CARGO_RESOLVER_LOCKFILE_PATH")
            .args([
                "metadata",
                "--locked",
                "--format-version",
                "1",
                "--manifest-path",
            ])
            .arg(&manifest)
            .stdout(std::process::Stdio::null())
            .output()
            .map_err(|e| format!("cargo metadata: {e}"))?;
        if out.status.success() {
            ("valid", None)
        } else {
            (
                "failed",
                Some(String::from_utf8_lossy(&out.stderr).trim().to_owned()),
            )
        }
    } else {
        ("missing", None)
    };
    Ok(Report {
        mode,
        active_lock,
        release_lock,
        release_status,
        unused_patches,
        diagnostic,
    })
}

pub fn report(root: &Path, json: bool) -> Result<i32, CliError> {
    let r = inspect(root)?;
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&r).map_err(|e| CliError::failure(e.to_string()))?
        );
    } else {
        println!("Resolution     {}", r.mode);
        println!("Active lock    {}", r.active_lock.display());
        println!(
            "Release lock   {} ({})",
            r.release_lock.display(),
            r.release_status
        );
        if r.mode == "local" && r.active_lock == r.release_lock {
            println!("Warning        Local overrides share the release lock.");
        }
        if r.unused_patches > 0 {
            println!("Unused patches in release lock    {}", r.unused_patches);
        }
        if let Some(message) = r.diagnostic {
            eprintln!("{message}");
        }
    }
    Ok(i32::from(r.release_status != "valid"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_checks_the_unpatched_workspace_without_writing_either_lock() {
        let temp = std::env::temp_dir().join(format!("day-status-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&temp);
        std::fs::create_dir_all(temp.join("member/src")).unwrap();
        let root = crate::meta::strip_verbatim(temp.canonicalize().unwrap());
        let member = root.join("member");
        std::fs::write(
            root.join("Cargo.toml"),
            "[workspace]\nmembers=['member']\nresolver='2'\n",
        )
        .unwrap();
        std::fs::write(
            member.join("Cargo.toml"),
            "[package]\nname='sample'\nversion='0.1.0'\n",
        )
        .unwrap();
        std::fs::write(member.join("src/lib.rs"), "").unwrap();
        let release = root.join("Cargo.lock");
        let config = root.join(".cargo/config.toml");
        std::fs::create_dir_all(config.parent().unwrap()).unwrap();
        let legacy = format!(
            "{}[patch.crates-io]\nunused={{path='absent'}}\n",
            super::super::LOCAL_HEADER
        );
        std::fs::write(&config, &legacy).unwrap();
        let missing = inspect(&member).unwrap();
        assert_eq!(missing.mode, "local");
        assert_eq!(missing.active_lock, release);
        assert_eq!(missing.release_status, "missing");
        assert!(!release.exists());
        assert_eq!(std::fs::read_to_string(&config).unwrap(), legacy);
        let local = locks::Locks::Local.header(&legacy);
        std::fs::write(&config, &local).unwrap();
        let stale = "version = 4\n";
        std::fs::write(&release, stale).unwrap();
        let failed = inspect(&member).unwrap();
        assert_eq!(failed.release_status, "failed");
        assert_eq!(std::fs::read_to_string(&release).unwrap(), stale);
        assert_eq!(failed.active_lock, root.join("build/day/local/Cargo.lock"));
        assert!(!failed.active_lock.exists());
        let valid = "version = 4\n\n[[package]]\nname = \"sample\"\nversion = \"0.1.0\"\n";
        std::fs::write(&release, valid).unwrap();
        assert_eq!(inspect(&member).unwrap().release_status, "valid");
        assert_eq!(std::fs::read_to_string(&release).unwrap(), valid);
        assert_eq!(std::fs::read_to_string(&config).unwrap(), local);
        std::fs::remove_dir_all(temp).unwrap();
    }
}
