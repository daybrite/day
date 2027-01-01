---
title: GitHub Actions
description: Build and test a Day app in CI, publish release packages, and deploy its website with the shared dayapp workflow.
order: 32.5
section: How-to guides
---

<!--
Copyright © The Daybrite Project
SPDX-License-Identifier: CC-BY-SA-4.0
-->

The reusable [`dayapp.yml`](https://github.com/daybrite/actions/blob/main/.github/workflows/dayapp.yml)
workflow installs Day and the platform toolchains, builds your app, runs dayscripts, captures
screenshots and packages supported targets. Version tags also produce GitHub releases. Store
uploads and website deployment use the same build outputs.

## The workflow

`day new app` writes `.github/workflows/ci.yml`, so a fresh app builds and tests on its first
push. The file, named after the project, calls the shared workflow on the targets the app
was scaffolded with:

```yaml
name: "Field-Notes"

on:
  push:
    branches: ["**"]
    tags: ["v[0-9]+.[0-9]+.[0-9]+*"]
  pull_request:
  workflow_dispatch:

permissions:
  contents: read

jobs:
  app:
    uses: daybrite/actions/.github/workflows/dayapp.yml@v1
    permissions:
      contents: write # release assets on a tag build
      pages: write    # web-dom → GitHub Pages (deploy-web)
      id-token: write # deploy-pages OIDC token (deploy-web)
    secrets: inherit
    with:
      targets: all
      scripts: auto
      locales: all
      themes: light dark
      deploy-web: true
```

An app that predates the scaffolded file, or one from another template, adds the same file by
hand. `targets: all` builds every target `Day.toml` declares, so `day project add-target`
reaches CI on its own. To refine what CI builds, add or remove targets in `Day.toml`, or name
them in the workflow instead, such as
`targets: macos-appkit, windows-winui, linux-gtk, ios-uikit, android-material, web-dom`.
`scripts: auto` runs the project's
`dayscript/*.yaml` files, or `scripts/*.yaml` when that is the script directory. Use a
space-separated list of paths to run selected tests, or `none` to build without running tests.
`deploy-web` is scaffolded as `true` when [`web-dom`](https://daybrite.dev/docs/reference/platforms/web-dom "toolkit:web-dom") is a target; it needs the one-time Pages
setting below, and until then the deploy job fails while the builds pass.

The write grants sit on the job that calls the shared workflow, not at the top of the file. The
shared workflow's build legs, which run your code, narrow their token to `contents: read`
themselves, and only its release and Pages jobs use the grants. Any job you add beside `app`
therefore runs read-only. Fork pull requests receive a read-only token and no repository
secrets.

## Choose which Day version CI tests

The shared workflow detects an App Fair app by `Day-appfair.toml` in the project directory.
Other Day apps can opt into the same policy with `day-deps: app`. The caller's triggers
determine which dependencies and CLI the workflow uses.

| App Fair workflow event | Dependencies and CLI |
| --- | --- |
| Branch push, pull request, or ordinary manual run | Checked-in crates.io lock and matching published Day CLI |
| Scheduled run, if the caller configures one | Newest compatible published Day crates and matching published CLI |
| Manual branch run with **day-main** selected | Day main and its CLI |
| Tag, release event, or manual run on a tag | Checked-in crates.io lock and matching published CLI |

For a new App Fair app, run `cargo generate-lockfile` once in a clean checkout and include
`Cargo.lock` in the first commit. Keep external pre-1.0 Day requirements at `"0.*"`.
Release CI validates the committed graph with `cargo metadata --locked`. A missing or stale
lock, an external Git or path dependency, or a local source override fails the build.
App Fair submission rebuilds use the same lock and CLI.

With its default crates.io dependencies, the built-in Day app template uses the general
development defaults. Branch pushes and pull
requests test Day main. Scheduled runs, version-tag pushes, and ordinary manual runs test
compatible published releases. The run summary records which Day revision was used.

### Keep the app’s Cargo.lock current

The built-in Day app template and the App Fair template generate `.github/dependabot.yml`
for GitHub projects. Dependabot checks the committed lockfile once a week, on Monday unless
you add a `day` to the schedule. The `day-crates` group covers `day-*` crates. The
`dependencies` group covers the remaining Cargo dependencies. Both include compatible
transitive updates and preserve manifest requirements. App Fair apps also check GitHub
Actions weekly.

Daybrite’s standalone sample apps, except Day-Showcase, ignore the Day app’s `Cargo.lock`.
Their clean builds resolve the latest compatible published crates. Their Dependabot
configuration uses `increase-if-necessary` so new releases within the manifest’s existing
ranges need no pull request. Store-distributed apps and Day-Showcase keep a committed lockfile.
[Cargo configuration for existing apps](https://github.com/daybrite/actions/blob/main/.github/actions/day-deps/dependabot.yml)

For App Fair releases, stage the version or build-number change, run `git day-lock refresh`, review and
stage `Cargo.lock`, and run `git day-lock check`. The shared hooks provide these commands.
[Hook setup and release policy](https://github.com/daybrite/actions/blob/v1/README.md#app-release-dependencies)

> [!NOTE] Runner requirements
> The current shared workflow requests the `xcode-27` runner label for macOS builds, iOS builds
> and Apple upload jobs. Your repository must have access to that label. It is selected in the
> workflow's preflight job, not by the caller's operating system. See the
> [runner reference](https://github.com/daybrite/actions#targets-and-runners) before enabling
> those targets.

> [!WARNING] Experimental: iOS on a Linux runner
> The shared workflow runs its iOS jobs on macOS. To build and test an iOS app on a Linux runner, add
> a job of your own. See [Test on a CI runner](/docs/how-to/guide-ios-linux#test-on-a-ci-runner).

## Read the results

Open the repository's **Actions** tab and select a run. The jobs execute in this order:

1. **Preflight** checks formatting and prepares the build matrix. `preflight-checks` selects the
   Rust checks from `fmt`, `clippy`, `check` and `test`. The shared workflow defaults to
   `fmt test` for App Fair apps and `fmt` for other apps. Both app templates explicitly select
   `fmt, clippy, test`, so a Clippy warning or a failing test stops the run before any target builds.
2. **Build jobs** run `day lint`, build, package and execute the selected dayscripts. Each selected
   locale/theme combination runs separately. Mobile targets use phone and tablet profiles by default.
3. **Release and deployment jobs** consume the packages and screenshots after the required builds succeed.

Download `dist-<target>` for packages and `screenshots-<target>` for captures. Additional mobile
profiles have separate screenshot artifacts. Branch and pull-request packages use development
signing or remain unsigned; they are test artifacts. See [signing tiers](/docs/how-to/packaging#signing-tiers).

If a job fails, fix the reported error or use GitHub's **Re-run failed jobs** for a transient
failure. Release and website jobs wait for the required build jobs. `tolerate-failures` is off
by default; enabling it permits failures in the workflow's designated best-effort steps.

## Create a release

Update the app version, build number and release notes, then commit the changes. From that commit:

```sh
git tag -a v1.0.1 -m "Release 1.0.1"
git push origin v1.0.1
```

The tag run attaches packages, checksums, build provenance, screenshot bundles, `gallery.json`
and `storefront.json` to the GitHub release. Screenshot validation can fail the release if a
declared store listing lacks required captures. The default release mode publishes immediately.
Set `release-mode: pre-release` for a public preview, or `release-mode: draft` for a private draft.

These modes control the GitHub release only. They do not delay configured store uploads. See
[App Store Submissions](/docs/how-to/app-store-submissions) for credentials and upload lanes.

For a pre-release that will later become the latest release, add this event alongside `push`:

```yaml
  release:
    types: [released]
```

Promoting the pre-release then rebuilds and deploys the website without uploading to stores again.
Do not add this event for the default `publish` mode; it would trigger a redundant run.

## Deploy to GitHub Pages

The scaffolded workflow grants the `app` job what a deploy needs:

```yaml
    permissions:
      contents: write
      pages: write
      id-token: write
```

In the repository settings, select **Pages → Source → GitHub Actions**. Under
**Environments → github-pages → Deployment branches and tags**, allow the default branch and
release tags such as `v*`.

Choose what to deploy in the job's `with` block:

| Output | Configuration |
| --- | --- |
| App website with listings, downloads and screenshots | Add `website/site.toml` and remove `deploy-website: "false"`; the workflow detects it automatically. |
| Custom Astro pages or a reusable website theme | Keep `website/site.toml`, then add a daysite customization module or project Astro configuration. |
| Web app only | Delete `website/site.toml`, keep [`web-dom`](https://daybrite.dev/docs/reference/platforms/web-dom "toolkit:web-dom") in `targets`, and keep `deploy-web: true`. |

The generated site uses the [daysite template](https://github.com/daybrite/daysite), with
optional component overrides, reusable themes, and project-owned Astro pages.
Follow [App websites](/docs/how-to/websites) for initial setup, customization, local previews,
GitHub Pages publication, and an optional custom domain. Existing default sites keep their
appearance without configuration changes.

Deployment normally follows a successful default-branch push; the app website also deploys for
release tags. A `github-pages` environment that excludes tags prevents release-tag deployment.
`web-deploy-tag-pattern` can restrict automatic publication to matching tags.
See the [website workflow reference](https://github.com/daybrite/actions#project-website-daysite)
for deployment filters and multiple workflow calls. Even a project-owned Astro configuration
uses `website/site.toml` and the workflow's generated app data and output directories.

## Other workflow inputs

| Input | Use |
| --- | --- |
| `project-path` | Build a project below the repository root. |
| `target-scripts` | Override the test scripts for particular targets. |
| `ios-devices`, `android-devices` | Choose simulator/emulator profiles, orientations and artifact names. |
| `flavors`, `release-flavor`, `store-flavor` | Build and distribute [app variants](/docs/how-to/flavors). |
| `target-packages`, `target-setup` | Install additional packages or run target-specific setup. |
| `signing-environment` | Use a separate environment for [macOS](https://daybrite.dev/docs/reference/platforms/macos-appkit "toolkit:macos-appkit") release signing and notarization. |
| `validate-rebuild` | Rebuild packages from their recorded provenance and compare results. |

See the [input reference](https://github.com/daybrite/actions#inputs) for defaults and constraints.
The repository also provides [composite actions](https://github.com/daybrite/actions#composite-actions)
for toolchain setup, signing and store uploads when you need a custom workflow.
