// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

//! Keep Cargo's resolution and the CLI's inspection of it on the same file.
//! Even the metadata queries that discover what to patch can write a lock.
use super::{git_keys, local_header, patch_doc, registry_entries, relock, status};
use std::path::{Path, PathBuf};
use std::process::Command;

const LOCAL_LOCK: &str = "build/day/local/Cargo.lock";

/// A local config is read by bare Cargo too. A one-run config lives in the
/// checkout-specific build tree and travels to each backend via `--config`.
#[derive(Clone, Copy)]
pub(super) enum Locks<'a> {
    Standard,
    Local,
    Run(&'a Path),
}

impl Locks<'_> {
    pub(super) fn path(self, root: &Path, project: &Path) -> PathBuf {
        match self {
            Self::Standard => project.join("Cargo.lock"),
            Self::Local => project.join(LOCAL_LOCK),
            Self::Run(dir) => dir
                .join(project.strip_prefix(root).expect("project beneath root"))
                .join("Cargo.lock"),
        }
    }

    pub(super) fn header(self, header: &str) -> String {
        let path = match self {
            Self::Standard => return header.to_owned(),
            Self::Local => LOCAL_LOCK.to_owned(),
            Self::Run(dir) => dir.join("Cargo.lock").display().to_string(),
        };
        format!(
            "{header}[resolver]\nlockfile-path = {}\n\n",
            toml::Value::String(path)
        )
    }
}

/// Cargo finds a parent config in a nested demo, but the demo is an
/// independent workspace. Override the inherited lock for each such query.
pub(super) fn select(cmd: &mut Command, path: &Path) {
    cmd.arg("--config").arg(format!(
        "resolver.lockfile-path={}",
        toml::Value::String(path.display().to_string())
    ));
}

/// Seed once, keeping unrelated pins. Do not overwrite an existing local
/// resolution, including one another Day process has already initialized.
pub(super) fn seed(project: &Path, lock: &Path) -> Result<bool, String> {
    use std::fs;
    use std::io::{ErrorKind, Write};
    let original = project.join("Cargo.lock");
    if original == lock || lock.exists() {
        return Ok(false);
    }
    let parent = lock.parent().expect("lock directory");
    fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    let bytes = match fs::read(&original) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(format!("{}: {e}", original.display())),
    };
    match fs::File::create_new(lock) {
        Ok(mut file) => file
            .write_all(&bytes)
            .map_err(|e| format!("{}: {e}", lock.display()))?,
        Err(e) if e.kind() == ErrorKind::AlreadyExists => return Ok(false),
        Err(e) => return Err(format!("{}: {e}", lock.display())),
    }
    Ok(true)
}

/// Upgrade only configurations whose header identifies a Day local checkout.
/// Preserve hand-written config, including a user's own lockfile selection.
pub(super) fn prepare(root: &Path) -> Result<Option<PathBuf>, String> {
    for owner in root.ancestors() {
        let config = owner.join(".cargo/config.toml");
        if !config.is_file() {
            continue;
        }
        let text =
            std::fs::read_to_string(&config).map_err(|e| format!("{}: {e}", config.display()))?;
        let Some(header) = local_header(&config, &text) else {
            return Ok(None);
        };
        let mut doc = text[header.len()..]
            .parse::<toml_edit::DocumentMut>()
            .map_err(|e| format!("{}: {e}", config.display()))?;
        if doc.get("resolver").is_some_and(|r| !r.is_table_like()) {
            return Err(format!("{}: expected a resolver table", config.display()));
        }
        let setting = doc.get("resolver").and_then(|r| r.get("lockfile-path"));
        let migrate = setting.is_none();
        if !migrate && setting.and_then(toml_edit::Item::as_str) != Some(LOCAL_LOCK) {
            return Ok(None);
        }
        let project = if root != owner
            && patch_doc(&root.join("Cargo.toml")).is_some_and(|m| m.get("workspace").is_some())
        {
            root
        } else {
            owner
        };
        let lock = project.join(LOCAL_LOCK);
        let seeded = seed(project, &lock)?;
        if migrate {
            if !doc.contains_key("resolver") {
                doc["resolver"] = toml_edit::table();
            }
            doc["resolver"]["lockfile-path"] = toml_edit::value(LOCAL_LOCK);
            std::fs::write(&config, format!("{header}{doc}"))
                .map_err(|e| format!("{}: {e}", config.display()))?;
            status(
                "Migrated",
                &format!("{} now uses {LOCAL_LOCK}", config.display()),
            );
        }
        if migrate || seeded {
            relock(
                project,
                &git_keys(&config),
                &registry_entries(&config),
                None,
                &lock,
            )?;
        }
        return Ok(Some(lock));
    }
    Ok(None)
}
