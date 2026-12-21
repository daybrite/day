---
navTitle: "Local development"
title: Developing Day and an app together
description: Build an app against a local day checkout with day patch, and the workflow for changing a framework crate and the app that demonstrates it in the same sitting.
order: 35
section: Contributing
---

<!--
Copyright © The Daybrite Project
SPDX-License-Identifier: CC-BY-SA-4.0
-->

`cargo add 'day-app@0.*' --rename day` adds the published Day framework to your app.
Use `day patch --local` when you want to edit the framework and your app together.
The app keeps its published dependency versions in `Cargo.lock`. Your local builds use a
separate lockfile. Cargo 1.97 or later supports the
[`resolver.lockfile-path` setting](https://doc.rust-lang.org/cargo/reference/config.html#resolverlockfile-path)
that makes this possible.

## Use local checkouts

Run these commands from the app directory. Replace the paths with your checkout locations.

```sh
day patch --local ../day
day patch --check
cargo test
day launch
```

Repeat `--local` in one command to work on several repositories. Each invocation writes
the complete table, so include every checkout you want to keep.

```sh
day patch --local ../day --local ../day-piece-lottie
```

Day recognizes the framework by its `day-app` package and a piece or part by its manifest's
`repository`. The generated `.cargo/config.toml` applies to later builds and launches,
ordinary Cargo commands, and editors running Cargo from the app or its member directories.
You can keep it in place across restarts.

## Which lockfile is active?

Run `day patch --status` from the project to see the current Cargo configuration and
check the workspace lock independently. You can run it before migrating an older project.
It leaves the configuration and both locks alone.

```sh
day patch --status
day patch --status --format json
```

The mode is `workspace` for ordinary resolution, `local` for checkout paths, `patched`
for other source overrides, or `custom` for a different lockfile alone. The active path
describes ordinary Cargo commands from the project. A one-off build applies its own
configuration only for that run.

The release check runs `cargo metadata --locked` from outside the project with the
workspace manifest and lock explicitly selected. It returns zero for `valid` and one
for `missing` or `failed`. Read the diagnostic before changing a lock. A missing dependency
in an offline cache can also cause a failure. A valid result checks resolution. Release
CI additionally checks Git tracking and crates.io provenance.

| How you build | Lockfile Cargo uses |
| --- | --- |
| Clean checkout with published dependencies | `Cargo.lock` at the workspace root |
| After `day patch --local` | `build/day/local/Cargo.lock` |
| One `day build` or `day launch` with `--day-src` or `--patch-local` | `build/day/day-src/<slug>/Cargo.lock` |

When a development lockfile is missing, Day copies the workspace lockfile if it exists.
Cargo resolves the patched packages against the checkouts and keeps other compatible pins.
Without a workspace lockfile, Cargo creates the development lockfile from the manifests.
Later builds reuse it. Edits to the release lockfile do not replace an existing development
lockfile. To start again with the current release pins, remove only the development lockfile
and run `day patch --check` for the persistent patch, or repeat the one-off command.

Check the sources and the tracked diff from the app directory.

```sh
day patch --check
cargo metadata --locked --format-version 1 > /dev/null
git diff HEAD -- Cargo.lock
```

With the local config active, `--locked` validates the **development** lockfile. The Git diff
should show only changes that were already present before patching. If you have a separate
demo workspace under the repository, Day gives it its own development lockfile. Bare Cargo
inherits the nearest config, so run `day patch --local` in the demo itself if you also want
an independent lock when running Cargo there directly.

## Upgrade an existing local patch

Run `day patch --check` once before using bare Cargo with an older checkout. Day recognizes
its generated local header and adds the lockfile setting. A Day build or launch with the
persistent patch also performs this upgrade. It preserves custom lockfile paths and leaves
hand-written configs alone. Migration does not undo earlier edits to the release lockfile.
For a hand-written patch, keep your existing tables and add the `[resolver]` setting
shown below. If the table already exists, add just the key. Run `cargo metadata
--format-version 1` to populate the development lock, then check it with `--locked`.

Cargo can record unused overrides in `[[patch.unused]]`. Some are expected when one
patch table covers several projects. Removing the records from a development lock by
hand is temporary because Cargo writes them again. For the release lock, refresh it
without overrides as described below and review any changes to package versions.

## Trying a version for one build

`day patch` changes the project until you undo it. To build against another version once (to check
whether a branch fixes a bug, say), pass `--day-src` to `day build` or `day launch` instead:

```sh
day launch --day-src ../day                                               # a local checkout
day launch --day-src https://github.com/daybrite/day.git@experimental-nav  # a branch
day launch --day-src https://github.com/someone/day.git@fix-482            # a PR fork
```

`--patch-local` does the same for any checkout `day patch --local` would take, and repeats, so a
piece under development can ride along with the framework for one run:

```sh
day launch --patch-local ../day --patch-local ../day-piece-lottie         # day patch --local ×2, once
day launch --day-src https://github.com/daybrite/day.git@experimental-nav \
           --patch-local ../day-piece-lottie                               # a branch, plus the piece
```

Day passes the patch table and lockfile selection to Cargo for that invocation. Each set
of checkouts has its own build directory. A one-off override takes priority over a persistent
patch for the same crates. Omit the flags to return to your previous setup, even if you
interrupted the build.
A git URL is cloned into the shared cache and cached per ref, so a second look at the same branch
skips the clone.

Each day-src also gets its own build tree, so you can leave two versions of the app running at
once and switching between them is an incremental compile. In a debug build the window titles say
which is which: `Day Rise (0.1.0+main-2d77edbf/appkit)` beside
`Day Rise (0.1.0+experimental-nav-9f8e7d6c/appkit)`.
[CLI & projects](/docs/reference/cli#trying-another-version-of-day-itself) has the full flag.

Reach for `day patch` when you're working on the framework and the app together over a session,
and `--day-src` or `--patch-local` when you're comparing.

## Dependency versions before Day 1.0

Daybrite crates and apps use `"0.*"` for dependencies on Day and other Daybrite-owned 0.x
crates, including external parts and pieces. This permits updates across 0.x minor versions;
source changes may still be needed after an update. Package release versions and third-party
dependency requirements are unchanged by this policy.

Commit an app's `Cargo.lock` to retain its tested dependency set, and build with `--locked`.
Update the lock when you want newer releases, then test the app. A library's lockfile does not
pin dependencies for apps that use the library. Day still checks for duplicate framework crates
because a broad requirement alone does not guarantee that Cargo selects one version throughout
the graph.

## What Day writes

The generated config selects the development lockfile and maps packages to checkouts with a
Cargo [patch table](https://doc.rust-lang.org/cargo/reference/overriding-dependencies.html).
For example, a project using the framework might have these entries.

```toml
[resolver]
lockfile-path = "build/day/local/Cargo.lock"

[patch.crates-io]
day-app = { path = "/home/you/src/day/crates/day" }
day-toolkit-material = { path = "/home/you/src/day/crates/day-toolkit-material" }
```

Writing that table by hand is risky because a missing entry does not fail: cargo resolves the
missing crate from crates.io, and the build mixes your checkout with a published release, so
part of it is not the code you are editing. The table is also hard to keep right:

- The crate set is bigger than the app's manifest. Toolkit backends like `day-toolkit-material` reach
  the app through the `day` umbrella crate's per-target dependency tables, so the app never
  names them. `day patch` starts from every crate the checkout carries, resolves the full graph
  for every platform Day targets with every backend feature on, and drops the entries cargo did
  not use.
- The crate set changes. Add a `day-part-*` dependency, or pull in a new framework crate,
  and a hand-maintained table is out of date, with no error to tell you so.

After writing the table, the command verifies it: it asks cargo for the resolved graph of
every platform and fails if a crate from a patched repository still comes from crates.io. If table construction fails, Day
restores the previous config and the lockfiles used to construct the table.

Every later `day build`, `day launch`, `day test` and `day pack` asks the same question. When
you add a dependency on another crate from a checkout the table already uses, the build adds it
to the table from the same checkouts and prints `Repatched`. A table written by `--git` or
`--main` gets a warning instead, because it is committed or written by CI.

Cargo uses a `[patch]` entry only when its version is one the app accepts. Two cases fail the
check, and it reports both versions:

- The checkout is older than the newest release. Cargo selects the newest compatible version, so
  it takes the release. Update the checkout.
- The checkout carries a version your requirement does not accept, such as `0.7.0` while the
  app asks for `"0.6"`. Raise the requirement in `Cargo.toml`.

## Working on the framework and an app in parallel

This is the workflow for adding a feature to a day crate alongside its demonstration in an
app. [Day-Showcase](https://github.com/daybrite/Day-Showcase) is the framework's example
of the pattern (every new piece and part includes a showcase screen that exercises it),
but any app works the same way.

1. **Patch once.** In the app, run `day patch --local <path-to-day>`. Every later build
   compiles the framework from the checkout: edit a day crate, re-run `day launch` (or
   `day relaunch`), and the change is in the app, with cargo's usual incremental rebuild.
2. **Develop both sides.** Change the framework crate, change the app's screen, build,
   repeat. There is no publish step in the loop.
3. **Re-run `day patch` when the crate set changes.** A new day dependency in the app's
   `Cargo.toml`, or a new crate in the framework workspace that the app pulls in, needs a
   new table entry. Re-running the command rewrites the whole table.
4. **Publish the framework change first.** Test the app with the published version before
   submitting a release. A passing local build can depend on unpublished APIs.

## Switch back to published crates

Remove the generated local configuration when you finish working with the checkout.
If you added your own settings to that file, keep them and remove the generated patch
tables and lockfile setting instead. You may leave the development lockfile in place.

```sh
rm .cargo/config.toml
cargo metadata --locked --format-version 1 > /dev/null
```

Run the locked check in a project that tracks a release lockfile. For release validation,
use a clean checkout with no source overrides. Keep the project's tested `Cargo.lock`
under version control for store releases. Exclude the generated local `.cargo/config.toml`
and `build/` directory from Git.

If an older build changed the release lockfile, review `git diff HEAD -- Cargo.lock` first.
Restore the known-good version only if the diff contains no changes you want to keep.
If the committed lockfile also contains local sources, resolve once with the overrides
removed, review the dependency changes, then repeat the locked check.

```sh
cargo metadata --format-version 1 > /dev/null
git diff HEAD -- Cargo.lock
cargo metadata --locked --format-version 1 > /dev/null
```

## Test a branch or maintain a fork

Use `day patch --main` to test the heads of Day repositories, or `day patch --git` for
a fork. Without a local checkout these commands use the workspace lockfile. Run them in
a separate checkout to keep a release tree clean. Combining either flag with `--local`
uses the development lockfile for the entire graph.

```sh
day patch --main
# Or choose a fork and branch.
day patch --git https://github.com/acme/day.git@acme
```

A project that permanently uses a fork can track its Git patch table. App Fair releases
require published external dependencies from crates.io.
