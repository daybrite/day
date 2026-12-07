// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

//! Template-driven scaffolding for `day new app` (docs/cli.md).
//!
//! The default template is a real directory tree (`crates/day-cli/templates/app/`) embedded in
//! the binary, so a fresh `cargo install day-cli` scaffolds offline. `--template <dir>` swaps in
//! a local directory with the same conventions, and `--template <git-url>[#ref]` shallow-clones
//! a remote one (the create-tauri-app / flutter-create model: templates are ordinary projects
//! with placeholders, not code that prints projects).
//!
//! Conventions, applied uniformly to built-in and user templates:
//! * Every UTF-8 file has its placeholders (`{{name}}`, `{{title}}`, `{{id}}`, …) replaced in
//!   both its content and its path (so `src/{{name}}.rs` works). The tags are a subset of
//!   Handlebars ([`render_text`]): placeholders, `{{#if}}` and `{{#unless}}` blocks, comments,
//!   and `\{{` for a literal brace pair. A typo'd placeholder is an error, not silent empty
//!   output.
//! * Non-UTF-8 files (icons, jars) are copied verbatim.
//! * A trailing `.hbs` on a filename is stripped after rendering; used where the literal name
//!   would confuse tooling scanning the template tree (`Cargo.toml.hbs` keeps cargo from
//!   treating the template as a nested package).
//! * A file named `_gitignore` becomes `.gitignore`, and `_vscode/` and `_github/` become
//!   `.vscode/` and `.github/` (a real dot-file inside the template would be applied by git and
//!   `cargo package` instead of shipped, and a template repository's own `.github/` is its own
//!   CI rather than the scaffolded app's).

use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;

// The directory trees `build.rs` embeds, each a list of (forward-slash relative path, bytes)
// sorted by path: `APP_TEMPLATE` (templates/app/) and, in a macOS build, `IOS_CAPTURE`
// (resources/ios-capture/).
include!(concat!(env!("OUT_DIR"), "/embedded.rs"));

/// One template entry: a forward-slash relative path plus raw bytes.
pub struct TemplateFile {
    pub path: String,
    pub bytes: Vec<u8>,
}

/// The embedded default app template.
pub fn builtin_app() -> Vec<TemplateFile> {
    APP_TEMPLATE
        .iter()
        .map(|(path, bytes)| TemplateFile {
            path: (*path).to_string(),
            bytes: unix_newlines(bytes),
        })
        .collect()
}

/// Text with `\r\n` folded to `\n`; anything that is not UTF-8 (an icon) passes through untouched.
/// The template is embedded from the checkout that built the CLI, and a Windows checkout carries
/// CRLF endings (git's autocrlf), so without this a CLI built there would scaffold CRLF files
/// where one built anywhere else scaffolds LF — and a fresh scaffold is diffed against a
/// reference copy on a Linux runner, where that difference would read as drift in every file.
fn unix_newlines(bytes: &[u8]) -> Vec<u8> {
    match std::str::from_utf8(bytes) {
        Ok(text) if text.contains("\r\n") => text.replace("\r\n", "\n").into_bytes(),
        _ => bytes.to_vec(),
    }
}

/// Load a `--template` source: a local directory, or a git URL (optionally `#ref`) that is
/// shallow-cloned to a temp dir. Returns the file set with `.git`, `target` and `.github` pruned.
pub fn load(source: &str) -> Result<Vec<TemplateFile>, String> {
    if !is_git_url(source) {
        let root = Path::new(source);
        if !root.is_dir() {
            return Err(format!("template directory {source:?} not found"));
        }
        return read_tree(root);
    }
    let (url, reference) = match source.split_once('#') {
        Some((u, r)) if !r.is_empty() => (u, Some(r)),
        _ => (source, None),
    };
    let tmp = std::env::temp_dir().join(format!("day-template-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let mut cmd = Command::new("git");
    cmd.args(["clone", "--depth", "1"]);
    if let Some(r) = reference {
        cmd.args(["--branch", r]);
    }
    cmd.arg(url).arg(&tmp);
    let status = cmd
        .status()
        .map_err(|e| format!("running git clone: {e} (is git installed?)"))?;
    if !status.success() {
        return Err(format!("git clone of {url:?} failed"));
    }
    let files = read_tree(&tmp);
    let _ = std::fs::remove_dir_all(&tmp);
    files
}

fn is_git_url(s: &str) -> bool {
    s.starts_with("http://")
        || s.starts_with("https://")
        || s.starts_with("git@")
        || s.starts_with("ssh://")
        || s.starts_with("git+")
}

fn read_tree(root: &Path) -> Result<Vec<TemplateFile>, String> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<TemplateFile>) -> Result<(), String> {
        let entries = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        for e in entries.flatten() {
            let p = e.path();
            let name = e.file_name().to_string_lossy().to_string();
            if p.is_dir() {
                // `.git` and `target` are the checkout's own; `.github` is the TEMPLATE
                // repository's CI, which has nothing to do with the app being scaffolded — an
                // app's workflows travel as `_github/` and are mapped on the way out.
                if name == ".git" || name == "target" || name == ".github" {
                    continue;
                }
                walk(root, &p, out)?;
            } else {
                let rel = p
                    .strip_prefix(root)
                    .unwrap_or(&p)
                    .to_string_lossy()
                    .replace('\\', "/");
                let bytes = std::fs::read(&p).map_err(|e| format!("{}: {e}", p.display()))?;
                out.push(TemplateFile { path: rel, bytes });
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    walk(root, root, &mut out)?;
    out.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(out)
}

/// The platform (OS) a `platform/<os>/…` template path belongs to, or None for a
/// target-agnostic file. Matches the target naming convention: `android-material`'s platform is
/// `android`, so it owns `platform/android/`.
fn file_platform(path: &str) -> Option<&str> {
    path.strip_prefix("platform/")?.split('/').next()
}

/// Keep the target-agnostic files plus the `platform/<os>/` subtrees belonging to `targets`
/// (`day new app` scaffolds only the host projects its targets need; `day project add-target`
/// materializes the rest later from the same template).
pub fn filter_for_targets(files: Vec<TemplateFile>, targets: &[String]) -> Vec<TemplateFile> {
    // Resolve through the target table, not by splitting the name: `harmony-arkui`'s platform
    // dir is `ohos` (see `Target::os`).
    let resolved: Vec<&'static crate::targets::Target> = targets
        .iter()
        .filter_map(|t| crate::targets::find(t))
        .collect();
    let platforms: Vec<&str> = resolved.iter().map(|t| t.os).collect();
    // `store/` is the App Store / Play listing (§16.6). An app that ships to neither store has no
    // use for it, and scaffolding TODOs nobody will ever fill in is how a lint gets ignored.
    let ships_to_a_store = resolved.iter().any(|t| crate::store::is_store_target(t));
    files
        .into_iter()
        .filter(|f| {
            if f.path == "store" || f.path.starts_with("store/") {
                return ships_to_a_store;
            }
            match file_platform(&f.path) {
                Some(os) => platforms.contains(&os),
                None => true,
            }
        })
        .collect()
}

/// The `platform/<os>/` subtrees belonging to `targets`, which is what `day project add-target` adds
/// to an existing project (the target-agnostic files already exist there), plus the `store/`
/// listing skeleton when any of them ships to a store: an app scaffolded desktop-only never
/// got one, and gaining its first store target is exactly when it becomes needed. (The caller
/// never overwrites, so a project that already has `store/` keeps it untouched.)
pub fn platform_files_for_targets(
    files: Vec<TemplateFile>,
    targets: &[String],
) -> Vec<TemplateFile> {
    let resolved: Vec<&'static crate::targets::Target> = targets
        .iter()
        .filter_map(|t| crate::targets::find(t))
        .collect();
    let platforms: Vec<&str> = resolved.iter().map(|t| t.os).collect();
    let ships_to_a_store = resolved.iter().any(|t| crate::store::is_store_target(t));
    files
        .into_iter()
        .filter(|f| {
            file_platform(&f.path).is_some_and(|os| platforms.contains(&os))
                || (ships_to_a_store && f.path.starts_with("store/"))
        })
        .collect()
}

/// Render a template against `ctx`, the value of each placeholder by name: paths and UTF-8
/// contents have their tags replaced ([`render_text`]); binary files pass through. Returns
/// (relative path, bytes) pairs.
pub fn render(
    files: &[TemplateFile],
    ctx: &BTreeMap<&str, String>,
) -> Result<Vec<(String, Vec<u8>)>, String> {
    let mut out = Vec::with_capacity(files.len());
    for f in files {
        let mut path =
            render_text(&f.path, ctx).map_err(|e| format!("template path {:?}: {e}", f.path))?;
        if let Some(stripped) = path.strip_suffix(".hbs") {
            path = stripped.to_string();
        }
        if let Some(rest) = path.strip_suffix("_gitignore") {
            path = format!("{rest}.gitignore");
        }
        if let Some(rest) = path.strip_prefix("_vscode/") {
            path = format!(".vscode/{rest}");
        }
        if let Some(rest) = path.strip_prefix("_github/") {
            path = format!(".github/{rest}");
        }
        let bytes = match std::str::from_utf8(&f.bytes) {
            Ok(text) => render_text(text, ctx)
                .map_err(|e| format!("template {:?}: {e}", f.path))?
                .into_bytes(),
            Err(_) => f.bytes.clone(), // binary (icons, …): copy verbatim
        };
        out.push((path, bytes));
    }
    Ok(out)
}

/// The tags [`render_text`] takes, for the error that meets any other.
const TAGS: &str = "a template takes {{name}}, {{#if name}} … {{else}} … {{/if}}, \
                    {{#unless name}} … {{/unless}} and {{! a comment }}";

/// One `{{#if}}` or `{{#unless}}` that is open.
struct Block {
    /// `if` or `unless`: what the closing tag has to name.
    kind: &'static str,
    /// The line it opened on, for the error when nothing closes it.
    line: usize,
    /// Whether the text up to `{{else}}` is the part that is kept.
    holds: bool,
    /// Whether `{{else}}` has been passed.
    inverted: bool,
}

/// Replace the tags in `source` with their values from `ctx`. The tags are the subset of
/// Handlebars that scaffolds need, with its spelling and its whitespace rules, so a template
/// written for either reads the same:
///
/// * `{{name}}` is the value of `name`, inserted as it is (a scaffold is code, not HTML, so
///   nothing is escaped and `{{{name}}}` means the same). A name `ctx` does not have is an
///   error wherever it appears: a misspelled placeholder never becomes empty output.
/// * `{{#if name}} … {{else}} … {{/if}}` keeps the first part when the value is not empty and
///   the second, which is optional, when it is. `{{#unless name}} … {{/unless}}` is the reverse.
///   Blocks nest.
/// * `{{! text }}` and `{{!-- text --}}` are comments and produce nothing.
/// * `\{{` is a literal `{{`, which is how a template carries another system's braces (a
///   GitHub workflow's `${{ … }}` is written `$\{{ … }}`).
///
/// A block tag or a comment that is alone on its line takes the whole line with it, so the
/// lines around a conditional part keep their indentation and no blank line is left behind.
fn render_text(source: &str, ctx: &BTreeMap<&str, String>) -> Result<String, String> {
    let blank = |c: char| c == ' ' || c == '\t';
    let line_of = |at: usize| source[..at].matches('\n').count() + 1;
    let written = |blocks: &[Block]| blocks.iter().all(|b| b.holds != b.inverted);
    let value = |name: &str, at: usize| {
        ctx.get(name).ok_or_else(|| {
            let simple = !name.is_empty()
                && name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
            if simple {
                format!(
                    "line {}: no placeholder is named {{{{{name}}}}}",
                    line_of(at)
                )
            } else {
                format!("line {}: {{{{{name}}}}} is not a tag; {TAGS}", line_of(at))
            }
        })
    };

    let mut out = String::with_capacity(source.len());
    let mut blocks: Vec<Block> = Vec::new();
    // The literal text since the last tag, and whether that tag took its line with it.
    let mut text = String::new();
    let mut after_standalone = false;
    let mut at = 0;
    while let Some(found) = source[at..].find("{{") {
        let open = at + found;
        let before = &source[at..open];
        let backslashes = before.len() - before.trim_end_matches('\\').len();
        if backslashes == 1 {
            // `\{{` is a literal `{{`, and so is a second pair directly behind it.
            let end = open
                + if source[open + 2..].starts_with("{{") {
                    4
                } else {
                    2
                };
            text.push_str(&before[..before.len() - 1]);
            text.push_str(&source[open..end]);
            at = end;
            continue;
        }
        // Two or more backslashes are one fewer, and the tag behind them is a tag.
        text.push_str(&before[..before.len() - usize::from(backslashes > 1)]);

        let body = &source[open + 2..];
        let (inner, end) = if let Some(comment) = body.strip_prefix("!--") {
            let len = comment
                .find("--}}")
                .ok_or_else(|| format!("line {}: this comment is never closed", line_of(open)))?;
            ("!", open + 5 + len + 4)
        } else {
            let (close, skip) = if body.starts_with('{') {
                ("}}}", 3)
            } else {
                ("}}", 2)
            };
            let len = source[open + skip..].find(close).ok_or_else(|| {
                format!(
                    "line {}: this {{{{ is never closed (a literal one is written \\{{{{)",
                    line_of(open)
                )
            })?;
            (
                source[open + skip..open + skip + len].trim(),
                open + skip + len + skip,
            )
        };
        let is_variable = !inner.starts_with(['!', '#', '/']) && inner != "else";
        // Alone on its line: nothing but blanks back to the line's start, and on to its end.
        let standalone = !is_variable && {
            let after = &source[end..];
            let lead = source[..open].trim_end_matches(blank);
            (after.is_empty() || after.trim_start_matches(blank).starts_with(['\n', '\r']))
                && (lead.is_empty() || lead.ends_with(['\n', '\r']))
        };

        // The text before the tag, less the rest of the last tag's line and the indentation of
        // this one's when either stood alone.
        let mut piece = text.as_str();
        if after_standalone {
            piece = piece.trim_start_matches(blank);
            piece = piece
                .strip_prefix("\r\n")
                .or_else(|| piece.strip_prefix('\n'))
                .unwrap_or(piece);
        }
        if standalone {
            piece = piece.trim_end_matches(blank);
        }
        if written(&blocks) {
            out.push_str(piece);
        }
        text.clear();
        after_standalone = standalone;
        at = end;

        if is_variable {
            let value = value(inner, open)?;
            if written(&blocks) {
                out.push_str(value);
            }
        } else if let Some(opening) = inner.strip_prefix('#') {
            let mut words = opening.split_whitespace();
            let (kind, name) = match (words.next(), words.next(), words.next()) {
                (Some("if"), Some(name), None) => ("if", name),
                (Some("unless"), Some(name), None) => ("unless", name),
                _ => {
                    return Err(format!(
                        "line {}: {{{{{inner}}}}} is not a tag; {TAGS}",
                        line_of(open)
                    ));
                }
            };
            blocks.push(Block {
                kind,
                line: line_of(open),
                holds: value(name, open)?.is_empty() != (kind == "if"),
                inverted: false,
            });
        } else if inner == "else" {
            match blocks.last_mut() {
                Some(block) if !block.inverted => block.inverted = true,
                _ => {
                    return Err(format!(
                        "line {}: {{{{else}}}} has no {{{{#if}}}} or {{{{#unless}}}} to divide",
                        line_of(open)
                    ));
                }
            }
        } else if let Some(closing) = inner.strip_prefix('/') {
            match blocks.pop() {
                Some(block) if block.kind == closing.trim() => {}
                Some(block) => {
                    return Err(format!(
                        "line {}: {{{{{inner}}}}} closes the {{{{#{}}}}} of line {}",
                        line_of(open),
                        block.kind,
                        block.line
                    ));
                }
                None => {
                    return Err(format!(
                        "line {}: {{{{{inner}}}}} closes nothing",
                        line_of(open)
                    ));
                }
            }
        }
    }
    if let Some(block) = blocks.last() {
        return Err(format!(
            "line {}: {{{{#{}}}}} is never closed",
            block.line, block.kind
        ));
    }
    text.push_str(&source[at..]);
    let mut piece = text.as_str();
    if after_standalone {
        piece = piece.trim_start_matches(blank);
        piece = piece
            .strip_prefix("\r\n")
            .or_else(|| piece.strip_prefix('\n'))
            .unwrap_or(piece);
    }
    out.push_str(piece);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx() -> BTreeMap<&'static str, String> {
        let mut m = BTreeMap::new();
        m.insert("name", "hello-world".to_string());
        // The repository name, which keeps the case the user typed (new.rs `Repl::repo`).
        m.insert("repo", "Hello-World".to_string());
        m.insert("ident", "hello_world".to_string());
        m.insert("snake", "hello_world".to_string());
        m.insert("pascal", "HelloWorld".to_string());
        m.insert("title", "Hello World".to_string());
        m.insert("id", "dev.example.hello_world".to_string());
        // The app id's organization segment, which website/site.toml builds its Pages host from.
        m.insert("org", "example".to_string());
        m.insert("scheme", "helloworld".to_string());
        m.insert(
            "day_dep",
            "day = { package = \"day-app\", version = \"0.0.0\" }".to_string(),
        );
        m.insert(
            "day_build_dep",
            "day-build = { version = \"0.0.0\" }".to_string(),
        );
        m.insert(
            "app_clippy_lints",
            crate::lint::APP_CLIPPY_LINTS.to_string(),
        );
        m.insert("targets_toml", "\"macos-appkit\"".to_string());
        // The same targets unquoted, for a workflow input (new.rs `targets_list`), with the CLI
        // that workflow installs and whether it deploys the web build (new.rs `template_context`).
        m.insert("targets_list", "macos-appkit".to_string());
        m.insert("day_ci_version", "main".to_string());
        m.insert("day_ci_pinned", String::new());
        m.insert("deploy_web", "false".to_string());
        m.insert("first_target", "macos-appkit".to_string());
        m.insert(
            "day_piece_deps",
            "day-piece-settings = { version = \"0.0.0\" }".to_string(),
        );
        m
    }

    /// The tags, each against the output Handlebars gives for the same text (these were
    /// checked against it when this renderer replaced it), unpinned and then pinned.
    #[test]
    fn tags_render_as_handlebars_renders_them() {
        let unpinned = ctx();
        let mut pinned = ctx();
        pinned.insert("day_ci_pinned", "true".into());
        for (source, without, with) in [
            // A block tag alone on its line takes the line with it.
            (
                "a\n{{#if day_ci_pinned}}\n  yes\n{{else}}\n  no\n{{/if}}\nb\n",
                "a\n  no\nb\n",
                "a\n  yes\nb\n",
            ),
            // So does an indented one, with blanks after it, at either end of the text.
            (
                "  {{#if day_ci_pinned}}  \n    a\n  {{else}}\n    b\n  {{/if}}",
                "    b\n",
                "    a\n",
            ),
            // A tag that shares its line takes nothing but itself.
            (
                "x {{#if day_ci_pinned}}yes{{else}}no{{/if}} y\n",
                "x no y\n",
                "x yes y\n",
            ),
            (
                "a {{#if name}}\nb\n{{/if}} c\n",
                "a \nb\n c\n",
                "a \nb\n c\n",
            ),
            // Line endings are kept as they are.
            (
                "a\r\n{{#if day_ci_pinned}}\r\nyes\r\n{{else}}\r\nno\r\n{{/if}}\r\nb\r\n",
                "a\r\nno\r\nb\r\n",
                "a\r\nyes\r\nb\r\n",
            ),
            (
                "{{#unless day_ci_pinned}}\nU\n{{else}}\nV\n{{/unless}}\n",
                "U\n",
                "V\n",
            ),
            // Blocks nest, and a part that is left out leaves its inner tags unread.
            (
                "{{#if name}}\n{{#if day_ci_pinned}}\nP\n{{else}}\nQ\n{{/if}}\nN\n{{/if}}\nend\n",
                "Q\nN\nend\n",
                "P\nN\nend\n",
            ),
            (
                "{{#if day_ci_pinned}}\n{{#unless name}}\nP\n{{/unless}}\n{{title}}\n{{/if}}\nz",
                "z",
                "Hello World\nz",
            ),
            // Comments, in both spellings; one alone on its line takes the line.
            (
                "a\n{{! note }}\nb\n{{!-- long }} note --}}\nc {{! inline }} d\n",
                "a\nb\nc  d\n",
                "a\nb\nc  d\n",
            ),
            // A backslash keeps a brace pair literal; two are one, and the tag is a tag.
            (
                "$\\{{ github.ref }} and \\\\{{name}} and {{{name}}} {{ name }}\n",
                "${{ github.ref }} and \\hello-world and hello-world hello-world\n",
                "${{ github.ref }} and \\hello-world and hello-world hello-world\n",
            ),
            (
                "\\{{{{name}}}} \\{{#if name}} {{name}}",
                "{{{{name}}}} {{#if name}} hello-world",
                "{{{{name}}}} {{#if name}} hello-world",
            ),
        ] {
            assert_eq!(
                render_text(source, &unpinned).as_deref(),
                Ok(without),
                "{source:?}"
            );
            assert_eq!(
                render_text(source, &pinned).as_deref(),
                Ok(with),
                "{source:?}"
            );
        }
    }

    /// A mistake in a template is reported with its line, never rendered as nothing.
    #[test]
    fn a_malformed_template_is_an_error() {
        for (source, want) in [
            (
                "a\n{{nickname}}",
                "line 2: no placeholder is named {{nickname}}",
            ),
            // Also inside a part that is left out, and as a condition.
            (
                "{{#if day_ci_pinned}}\n{{nickname}}\n{{/if}}",
                "line 2: no placeholder is named {{nickname}}",
            ),
            (
                "{{#if nickname}}x{{/if}}",
                "line 1: no placeholder is named {{nickname}}",
            ),
            ("{{#if name}}\nx", "line 1: {{#if}} is never closed"),
            ("p\n{{/if}}", "line 2: {{/if}} closes nothing"),
            (
                "{{#if name}}\n{{/unless}}",
                "line 2: {{/unless}} closes the {{#if}} of line 1",
            ),
            (
                "p\n{{else}}",
                "line 2: {{else}} has no {{#if}} or {{#unless}} to divide",
            ),
            (
                "{{#if name}}{{else}}{{else}}{{/if}}",
                "line 1: {{else}} has no {{#if}} or {{#unless}} to divide",
            ),
            (
                "{{name",
                "line 1: this {{ is never closed (a literal one is written \\{{)",
            ),
            ("{{!-- note", "line 1: this comment is never closed"),
        ] {
            assert_eq!(
                render_text(source, &ctx()),
                Err(want.to_string()),
                "{source:?}"
            );
        }
        // The rest of Handlebars is named as what it is, with what a template does take.
        for source in [
            "{{#each name}}x{{/each}}",
            "{{> partial}}",
            "{{name.len}}",
            "{{upper name}}",
            "{{#if name title}}x{{/if}}",
        ] {
            let error = render_text(source, &ctx()).expect_err(source);
            assert!(error.contains("is not a tag; a template takes"), "{error}");
        }
    }

    /// A CLI built from a CRLF checkout (Windows, git autocrlf) scaffolds the same bytes as one
    /// built from an LF checkout; a binary file is never rewritten, and a lone `\r` is kept.
    #[test]
    fn embedded_text_is_normalized_to_unix_newlines() {
        assert_eq!(
            unix_newlines(b"name: ci\r\non:\r\n  push:\r\n"),
            b"name: ci\non:\n  push:\n"
        );
        assert_eq!(unix_newlines(b"already\nunix\n"), b"already\nunix\n");
        assert_eq!(unix_newlines(b"a\rb\n"), b"a\rb\n");
        let png = [0x89u8, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n', 0xff];
        assert_eq!(unix_newlines(&png), png.to_vec());
        for (path, bytes) in builtin_app().iter().map(|f| (&f.path, &f.bytes)) {
            if let Ok(text) = std::str::from_utf8(bytes) {
                assert!(!text.contains("\r\n"), "{path} carries CRLF");
            }
        }
    }

    #[test]
    #[expect(
        clippy::case_sensitive_file_extension_comparisons,
        reason = "template sources are marked by the exact lowercase `.hbs` suffix"
    )]
    fn builtin_template_renders() {
        let files = builtin_app();
        assert!(!files.is_empty(), "embedded template is not empty");
        let rendered = render(&files, &ctx()).expect("builtin template renders cleanly");
        let paths: Vec<&str> = rendered.iter().map(|(p, _)| p.as_str()).collect();
        for expected in [
            "Day.toml",
            "Cargo.toml", // .hbs stripped
            ".gitignore", // _gitignore mapped
            ".github/dependabot.yml",
            ".github/workflows/ci.yml", // _github/ mapped
            "website/site.toml",        // the daysite config `day new app` ships by default
            "website/theme.css",
            "src/main.rs",
            "src/lib.rs",
        ] {
            assert!(paths.contains(&expected), "missing {expected} in {paths:?}");
        }
        // No unrendered placeholders or convention suffixes survive.
        for (p, bytes) in &rendered {
            assert!(!p.contains("{{") && !p.ends_with(".hbs"), "path {p}");
            if let Ok(text) = std::str::from_utf8(bytes) {
                assert!(!text.contains("{{name}}"), "unrendered placeholder in {p}");
            }
        }
        let cargo = rendered.iter().find(|(p, _)| p == "Cargo.toml").unwrap();
        let cargo = std::str::from_utf8(&cargo.1).unwrap();
        assert!(cargo.contains("name = \"hello-world\""));
        assert!(cargo.contains("day = { package = \"day-app\", version = \"0.0.0\" }"));
    }

    /// The dot-directory conventions: a template repository keeps its own CI under `.github/`,
    /// so the app's travels as `_github/` and is mapped on the way out — the same trick
    /// `_gitignore` and `_vscode/` use.
    #[test]
    fn underscore_directories_become_dot_directories() {
        let files = vec![
            TemplateFile {
                path: "_github/workflows/ci.yml".into(),
                bytes: b"name: ci\n".to_vec(),
            },
            TemplateFile {
                path: "_vscode/extensions.json".into(),
                bytes: b"{}".to_vec(),
            },
            TemplateFile {
                path: "_gitignore".into(),
                bytes: b"/target\n".to_vec(),
            },
        ];
        let rendered = render(&files, &ctx()).expect("renders");
        let paths: Vec<&str> = rendered.iter().map(|(p, _)| p.as_str()).collect();
        assert_eq!(
            paths,
            vec![
                ".github/workflows/ci.yml",
                ".vscode/extensions.json",
                ".gitignore"
            ]
        );
    }

    /// A template repository's own CI, and the app's. Only the second is the app's business.
    #[test]
    fn a_templates_own_github_directory_is_not_the_apps() {
        let tmp = std::env::temp_dir().join(format!("day-template-github-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        for (rel, body) in [
            (".github/workflows/template.yml", "name: template\n"),
            (".github/README.md", "the template's own docs\n"),
            ("_github/workflows/ci.yml", "name: ci\n"),
            ("Day.toml", "schema = 1\n"),
        ] {
            let path = tmp.join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, body).unwrap();
        }
        let files = load(tmp.to_str().unwrap()).expect("loads");
        let paths: Vec<&str> = files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(paths, vec!["Day.toml", "_github/workflows/ci.yml"]);
        let rendered = render(&files, &ctx()).expect("renders");
        assert!(
            rendered
                .iter()
                .any(|(p, _)| p == ".github/workflows/ci.yml"),
            "the app's workflow arrives as .github/: {rendered:?}",
            rendered = rendered.iter().map(|(p, _)| p).collect::<Vec<_>>()
        );
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn target_filtering_scopes_platform_subtrees() {
        let files = builtin_app();
        let ios_only = filter_for_targets(builtin_app(), &["ios-uikit".to_string()]);
        assert!(ios_only.iter().any(|f| f.path.starts_with("platform/ios/")));
        assert!(
            !ios_only
                .iter()
                .any(|f| f.path.starts_with("platform/android/"))
        );
        assert!(
            !ios_only
                .iter()
                .any(|f| f.path.starts_with("platform/harmony/"))
        );
        assert!(ios_only.iter().any(|f| f.path == "Day.toml")); // agnostic files stay
        assert!(
            !ios_only
                .iter()
                .any(|f| f.path.starts_with("platform/macos/"))
        );

        // macos-appkit ships the Xcode host project (platform/macos/) and nothing else's.
        let desktop = filter_for_targets(builtin_app(), &["macos-appkit".to_string()]);
        assert!(
            desktop
                .iter()
                .any(|f| f.path.starts_with("platform/macos/"))
        );
        assert!(!desktop.iter().any(|f| f.path.starts_with("platform/ios/")));

        // The other desktop targets still need no platform subtree at all.
        let gtk = filter_for_targets(builtin_app(), &["linux-gtk".to_string()]);
        assert!(!gtk.iter().any(|f| f.path.starts_with("platform/")));

        // add-target's view: the new target's subtree plus (for a store target) the store/
        // listing skeleton, and nothing else agnostic.
        let add = platform_files_for_targets(files, &["android-material".to_string()]);
        assert!(!add.is_empty());
        assert!(
            add.iter()
                .all(|f| f.path.starts_with("platform/android/") || f.path.starts_with("store/"))
        );
        assert!(add.iter().any(|f| f.path.starts_with("store/")));

        // A desktop-only addition brings no store skeleton along.
        let add_desktop = platform_files_for_targets(builtin_app(), &["macos-appkit".to_string()]);
        assert!(
            add_desktop
                .iter()
                .all(|f| f.path.starts_with("platform/macos/"))
        );
    }

    #[test]
    fn strict_mode_rejects_unknown_placeholders() {
        let files = vec![TemplateFile {
            path: "a.txt".into(),
            bytes: b"{{not_a_real_key}}".to_vec(),
        }];
        assert!(render(&files, &ctx()).is_err());
    }

    #[test]
    fn binary_files_copy_verbatim() {
        let png = vec![0x89u8, b'P', b'N', b'G', 0xFF, 0xFE];
        let files = vec![TemplateFile {
            path: "icon.png".into(),
            bytes: png.clone(),
        }];
        let out = render(&files, &ctx()).unwrap();
        assert_eq!(out[0].1, png);
    }
}
