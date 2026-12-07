// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

//! Bake a rich version string into the `day` binary: `<version>[*] (<profile>[, <git ref>])`, where the
//! trailing `*` marks a debug build and the git ref names what HEAD was at build time, always
//! including the commit, and the tag or branch as well when there is one.
//!
//! This is purely additive metadata; it never affects the binary at runtime. Off a git checkout
//! (e.g. a crates.io build), the git lookups fail and the ref is omitted (`0.0.3 (release)`), so
//! the CLI stays fully portable.
//!
//! It also embeds the directory trees the CLI writes out again ([`embed_trees`]): the
//! `day new app` template, so a fresh `cargo install day-cli` scaffolds offline, and the XCTest
//! capture project.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Run `git <args>` and return its trimmed stdout, or `None` if git is absent / the command failed /
/// output is empty (e.g. building outside a git checkout).
fn git(args: &[&str]) -> Option<String> {
    let out = Command::new("git").args(args).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!s.is_empty()).then_some(s)
}

/// The ref HEAD points at, always ending in the commit: an exact tag or a named branch when there
/// is one, and the short SHA either way.
///
/// The name is a hint; the SHA is the fact. Two things made that distinction matter. A branch name
/// does not identify a build: every commit on `main` used to bake the same
/// `(release, branch main)`, so `day rebuild`, which compares recorded tool versions strictly,
/// read two different CLIs as the same one. And the name is not always even the right one: cargo
/// names the local branch of its own git checkout, so `cargo install --git --branch main` reported
/// `branch master` on a Windows runner while being a correct build of main.
///
/// No SHA means no git, which is a crates.io build; the ref is then omitted entirely, as before.
fn git_ref() -> Option<String> {
    let sha = git(&["rev-parse", "--short", "HEAD"])?;
    if let Some(tag) = git(&["describe", "--tags", "--exact-match", "HEAD"]) {
        return Some(format!("tag {tag}, {sha}"));
    }
    if let Some(branch) = git(&["symbolic-ref", "--short", "-q", "HEAD"]) {
        return Some(format!("branch {branch}, {sha}"));
    }
    Some(format!("commit {sha}"))
}

/// Every file under `dir`, as (forward-slash path relative to `root`, absolute path).
fn tree_files(root: &Path, dir: &Path, out: &mut Vec<(String, PathBuf)>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            tree_files(root, &path, out)?;
        } else if path.file_name().is_some_and(|name| name != ".DS_Store") {
            let relative = path
                .strip_prefix(root)
                .map_err(std::io::Error::other)?
                .components()
                .map(|part| part.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/");
            out.push((relative, path));
        }
    }
    Ok(())
}

/// Write `$OUT_DIR/embedded.rs`, which `src/template.rs` includes: one `static` per embedded
/// directory, a list of (relative path, `include_bytes!` of the file) sorted by path. The files
/// are read by the compiler, not copied, so the crate is rebuilt when one changes; the
/// directories are watched here so it is also rebuilt when one is added or removed.
fn embed_trees() -> std::io::Result<()> {
    let var = |name: &str| std::env::var(name).map_err(std::io::Error::other);
    let manifest_dir = PathBuf::from(var("CARGO_MANIFEST_DIR")?);
    let mut trees = vec![("APP_TEMPLATE", "templates/app")];
    // The capture runner drives the iOS simulator, which only a Mac has.
    if var("CARGO_CFG_TARGET_OS")? == "macos" {
        trees.push(("IOS_CAPTURE", "resources/ios-capture"));
    }
    let mut source = String::new();
    for (name, dir) in trees {
        let root = manifest_dir.join(dir);
        println!("cargo:rerun-if-changed={}", root.display());
        let mut files = Vec::new();
        tree_files(&root, &root, &mut files)?;
        files.sort();
        let _ = writeln!(source, "pub(crate) static {name}: &[(&str, &[u8])] = &[");
        for (relative, path) in files {
            let path = path
                .to_str()
                .ok_or_else(|| std::io::Error::other(format!("{} is not UTF-8", path.display())))?;
            let _ = writeln!(source, "    ({relative:?}, include_bytes!({path:?})),");
        }
        source.push_str("];\n");
    }
    std::fs::write(PathBuf::from(var("OUT_DIR")?).join("embedded.rs"), source)
}

fn main() -> std::io::Result<()> {
    embed_trees()?;

    // Rebuild when the checked-out ref changes so the baked ref stays accurate (best-effort; these
    // paths don't exist for a crates.io tarball, which has no .git).
    if let Some(gitdir) = git(&["rev-parse", "--absolute-git-dir"]) {
        println!("cargo:rerun-if-changed={gitdir}/HEAD");
        println!("cargo:rerun-if-changed={gitdir}/packed-refs");
        if let Some(head_ref) = git(&["symbolic-ref", "-q", "HEAD"]) {
            println!("cargo:rerun-if-changed={gitdir}/{head_ref}");
        }
    }
    println!("cargo:rerun-if-env-changed=PROFILE");

    // Windows/MSVC reserves a 1 MiB main-thread stack; Linux and macOS give 8 MiB. An
    // unoptimized build keeps every temporary of a large expression alive on the frame, and
    // `mcp::tool_list`'s single `json!` catalog literal needs more than 1 MiB built that way,
    // so `day mcp-server` answered `tools/list` on every host except a debug Windows/MSVC one,
    // where it died with "has overflowed its stack". The MCP tests spawn this binary and read
    // its stdout, so the crash reached them as "closed stdout without replying" with no hint of
    // a stack at all. Reserve the 8 MiB the other hosts already have so the binary behaves the
    // same everywhere. Release links fine either way, and MinGW's 2 MiB default already clears
    // it (the windows-gnu leg was green), so this is scoped to msvc.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc")
    {
        println!("cargo:rustc-link-arg-bins=/STACK:8388608");
    }

    let profile = std::env::var("PROFILE").unwrap_or_else(|_| "debug".into());
    let star = if profile == "debug" { "*" } else { "" };
    let version = std::env::var("CARGO_PKG_VERSION").unwrap_or_default();
    let git_suffix = git_ref().map_or_default(|r| format!(", {r}"));
    // e.g. "0.0.3* (debug, branch main, 9b8c387)" · "0.0.3 (release, tag v0.0.3, 1f2e3d4)"
    //    · "0.0.3 (release, commit 9b8c387)" (detached) · "0.0.3 (release)" (no git checkout)
    println!("cargo:rustc-env=DAY_VERSION_LONG={version}{star} ({profile}{git_suffix})");
    Ok(())
}
