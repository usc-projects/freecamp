# AGENTS.md — guidance for AI agents working on Freecamp

Freecamp welcomes contributions from human developers and AI agents. Follow
these rules to keep changes focused, verifiable and consistent.

## Mission

Build a compact, fast, cross-platform Bandcamp downloader in Rust, with an
egui GUI, a scriptable CLI, resumable downloads, artwork handling, tagging and
foobar2000-compatible title formatting.

## Ground rules

- **Write original code.** Study other Bandcamp clients only to understand the
  unofficial protocol. Do not copy their code or imply that Freecamp is derived
  from them.
- **Keep public pages in English.** GitHub/GitLab pages, README and agent
  instructions are English. Conceptual documentation under `docs/` is Russian
  and must stay synchronized with the implementation.
- **Keep GUI and work decoupled.** Networking, parsing and downloads run on
  worker tasks. Never block the GUI thread; communicate through channels.
- **Portable by default.** Do not write settings outside the executable
  directory unless the user explicitly selects another configuration location.
- **Preserve the project architecture.** The workspace contains `core`, `cli`
  and `gui`; do not merge their responsibilities or introduce heavyweight
  dependencies without a concrete need.
- **Make the smallest coherent change.** Do not perform unrelated refactoring,
  rename stable interfaces or alter persistent user data as incidental cleanup.
- **Verify before claiming completion.** Report only checks that were actually
  run and their real results.

## Versioning

Freecamp uses `MAJOR.MINOR.REVISION.BUILD`. The canonical algorithm is
documented in the generalized knowledge-base standard
`20-knowledge/development/tools/application-versioning.md` (summary and
Freecamp instantiation in `docs/concept/versioning.md`) and implemented by
the tested `bump_code_change()` and `bump_minor_feature()` functions in
`crates/core/src/version.rs`. Do not duplicate or reinterpret that algorithm.

- The version changes only when application code under `crates/` changes.
  Documentation-only, CI, workflow and maintenance-script changes do not bump
  the application version.
- An ordinary application-code change increments `REVISION` and `BUILD`.
- A significant user-visible feature increments `MINOR`, resets
  `REVISION` to 0 and increments `BUILD`.
- `BUILD` is an ever-increasing counter and never resets.
- The build process only reads `VERSION`; it must never increment or write it.
- When the application version changes, keep these values synchronized:
  - root `VERSION`: full four-component version;
  - `Cargo.toml` workspace package version: first three components;
  - README version badge: full four-component version.
- Do not bump the version just because a release is built or published.

## Changelog rules

`CHANGELOG.md` is release history only. Keep agent instructions and maintenance
rules in this file, not in the changelog.

- Do not use an `Unreleased` section. Record user-visible changes directly
  under the version currently stored in `VERSION`.
- The top version heading must match `VERSION` exactly:
  `## [MAJOR.MINOR.REVISION.BUILD]`.
- Add a new version section at the top when the version changes. Preserve all
  previous version sections and their historical entries.
- Use only these category headings, and include a category only when it has
  entries:
  - `Added` — new user-facing functionality.
  - `Changed` — changes to existing user-facing behavior or interface.
  - `Fixed` — user-visible bug fixes.
  - `Removed` — removed user-facing functionality.
  - `Security` — user-relevant security fixes or changes.
- Write concise, user-facing entries. Each bullet should describe one logical
  change and its observable effect.
- Include only changes affecting functionality, behavior, interface,
  compatibility, installation or documented usage.
- Do not list internal refactoring, tests, test counts, dependency maintenance,
  CI/build-system changes or agent activity unless they affect users.
- Do not add a bullet merely saying that the version was bumped.
- Do not invent changes. If the user-visible effect is unclear, ask before
  recording it.
- The Release Builder extracts the current version section for GitHub Release
  notes. Keep that section complete, clear and suitable for users.

## Workflow for agents

1. Read `README.md`, this file and the relevant documentation under `docs/`.
2. Make the smallest coherent implementation change.
3. Add or update focused tests near the affected code.
4. Run the applicable checks:
   ```powershell
   cargo fmt --all --check
   cargo clippy --all-targets -- -D warnings
   cargo test --workspace --locked
   cargo build --release --workspace --locked
   ```
5. Update `CHANGELOG.md` for user-visible changes. Apply the version algorithm
   only when application code under `crates/` changes; do not bump for
   documentation-only or workflow-only work.
6. When changing the application version, synchronize `VERSION`,
   `Cargo.toml`, and the README badge.
7. Review the final diff, report what changed and what was actually verified.
8. Keep the README contributor credits and program information accurate; add
   yourself only when you made a substantive contribution that belongs there.

## GitHub Release Builder

Release automation is manual to conserve CI minutes. The single workflow is
`.github/workflows/build.yml`; do not recreate separate validation or release
workflows.

Run it from the repository's **Actions** tab:

- `check` — source checks only; does not create a GitHub Release;
- `all` — checks, prepares the versioned GitHub Release and builds all
  supported packages;
- `release-linux-x64`, `release-windows-x64`,
  `release-windows-arm64`, `release-macos-x64`,
  `release-macos-arm64` — checks, prepares the release and builds only the
  selected platform.

The workflow uses native runners for Windows and macOS. Linux is built in an
Ubuntu 22.04 environment to retain the glibc 2.35 compatibility baseline.
Every package contains both `freecamp` (CLI) and `freecamp-gui` (GUI).
Packages are uploaded to the matching GitHub Release; rerunning a platform
updates that asset without removing the other platform assets.

The GitLab pipeline in `.gitlab-ci.yml` is a separate mirror and is not part
of the GitHub Release Builder.

## Repository layout

```
crates/core   # protocol, configuration, downloads, tags, patterns and ledger
crates/cli    # freecamp command-line executable; stable automation interface
crates/gui    # freecamp-gui desktop application
docs/         # Russian conceptual, architecture and protocol documentation
i18n/         # Lua localization catalogs
scripts/      # project maintenance utilities
```

## Agent-facing CLI

The CLI is designed for automation: keep subcommands, `--json` output and exit
codes stable. When adding functionality, expose the appropriate operation
through the CLI and document it in `docs/guide/cli.md`.
