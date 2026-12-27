# Contributing to Freecamp

Thanks for your interest in Freecamp. Contributions from human developers and
AI agents are welcome.

## Project overview

Freecamp is a cross-platform Bandcamp downloader implemented in Rust. The
Cargo workspace is split into three applications/libraries:

- `crates/core` — protocol, configuration, downloads, metadata, artwork,
  localization, ledger and shared application logic.
- `crates/cli` — the `freecamp-cli` command-line executable and stable automation
  interface.
- `crates/gui` — the `freecamp` desktop application.

The GUI is built with egui/eframe. Long-running network, parsing and download
operations run outside the GUI thread and communicate with it through worker
messages and events.

## Shared project principles

- **Original implementation.** Study other Bandcamp clients only to understand
  the unofficial protocol. Freecamp is written from scratch; do not copy
  another project's code or imply that Freecamp is derived from it.
- **Rust-first core.** Keep the core implementation in Rust and avoid
  heavyweight non-Rust dependencies without a concrete technical need.
- **Separation of concerns.** Keep protocol, persistence, download processing,
  CLI and GUI responsibilities in their existing workspace layers.
- **Responsive GUI.** Never block the GUI thread with network, parsing,
  database or long-running file operations.
- **Portability.** Preserve Windows, Linux and macOS support. Respect the
  user's selected configuration location and the portable-by-default behavior.
- **Focused changes.** Prefer the smallest coherent implementation that meets
  the task. Preserve established behavior and persistent data formats unless
  the requested change requires a migration.
- **Verifiable behavior.** Add focused automated coverage for bug fixes and
  behavior changes where practical.

### GUI engineering requirements

- Before implementing a common GUI behavior, inspect the APIs and official
  examples for the exact egui/eframe version used by the workspace. Prefer
  maintained built-in components and established crates over custom
  implementations.
- Do not recreate standard window, modal, layout, table, text-editing,
  scrolling, docking or accessibility behavior without first checking the
  framework and operating-system facilities.
- If a custom implementation is still necessary, document which standard
  options were evaluated, why they do not meet the requirements, and how the
  custom behavior will be tested.
- Use shared design tokens and reusable components for spacing, typography,
  dimensions, borders and interaction states. Avoid scattered magic numbers
  and per-screen variations of common controls.
- Hover must not change widget geometry or border thickness. Keyboard focus
  must remain visible and accessible without causing layout shifts.
- A successful build, Clippy run or unit-test suite does not prove GUI quality.
  Desktop window behavior, DPI scaling, focus, minimize/restore, resizing and
  visual layout must be checked on a real supported desktop platform.
- Do not report visual acceptance unless it was actually performed. Include
  reproducible screenshots for significant GUI changes.
- Platform checks that cannot be physically performed (e.g., Windows runtime
  verification without a Windows machine) must be marked as pending and not
  reported as completed.
- The current model for Settings/About is owned modeless native accessory
  windows (separate top-level windows with an owner relationship), not
  in-window `egui::Modal` overlays and not blocking the main window.

## Documentation policy and style

- Public repository documentation, including `README.md`,
  `CONTRIBUTING.md`, `AGENTS.md` and GitHub/GitLab pages, is written in
  English.
- Conceptual, architecture, implementation and protocol documentation under
  `docs/` is written in Russian.
- Documentation describes the current implementation. Mark planned work as
  planned; do not present proposals or historical plans as implemented
  behavior.
- Use ATX headings (`#`, `##`, `###`) with a consistent hierarchy. Do not
  skip heading levels.
- Use hyphen bullets (`-`) for unordered lists and fenced code blocks with a
  language identifier where applicable.
- Wrap prose and list items for readable diffs, normally around 80–100
  characters. Keep long URLs and protocol payloads intact when wrapping would
  make them harder to use.
- Use inline code for paths, commands, symbols, configuration keys and literal
  values.
- Use Markdown tables as Markdown. Do not wrap a Markdown table in HTML
  `<pre>` tags.
- Keep links relative inside the repository. When adding, moving or removing a
  documentation page, update the relevant index in `docs/README.md` or
  `README.md`.
- Avoid copying agent procedures or release-policy text into conceptual
  documentation. Link to this file for contributor policy instead.

## Getting started

```powershell
git clone https://github.com/usc-projects/freecamp.git
cd freecamp
cargo build --workspace --locked
cargo test --workspace --locked
```

A recent stable Rust toolchain is required. The Windows PowerShell environment
is the primary local development environment; GitHub Actions provides the
cross-platform build matrix.

## Development and verification workflow

1. Identify the requested behavior and inspect the relevant implementation
   and documentation.
2. Make the change on a task branch. Preserve unrelated working-tree changes.
3. Add or update tests and documentation for the affected behavior.
4. Run the applicable checks from the repository root:

   ```powershell
   cargo fmt --all --check
   cargo clippy --workspace --all-targets --locked -- -D warnings
   cargo test --workspace --locked
   cargo build --release --workspace --locked
   ```

5. Review the complete diff and verify that the CLI and GUI remain buildable.
6. Open or update a pull request targeting `master`.
7. Check the CI result for the exact final commit. Report platform results
   separately; do not describe pending or skipped jobs as successful.

## Contributor attribution

Every human contributor and every AI model whose work is included in the
project must be credited in the `## Authors` section of `README.md`. Add or
update the attribution in the same change, before the contribution is merged.
This applies to code, tests, documentation, translations, design and other
accepted project work.

Follow the format already used in `README.md`: a concise role or contribution,
followed by an em dash and the contributor's name:

- **<Role or contribution>** — <Public author name>.
- **<Role or contribution>** — <Model name> (<Provider>) (for AI agents).

For AI-assisted contributions, identify the actual model that produced the
included work, not merely the IDE, agent framework or tool used to invoke it.
Use the model name and version, plus its provider when known; do not replace
that information with a generic label such as "AI agent". Human contributors
should use the public name they choose to be credited by.

Describe the contribution accurately and specifically. Preserve existing
attributions; add a new entry for a distinct role rather than replacing or
removing earlier contributors. When several contributors share the same role,
they may be listed together on one line, separated by commas, as in the
existing README entries.

## Changelog policy

`CHANGELOG.md` is user-facing release history, not a development diary.

- Do not create an `Unreleased` section. Record user-visible changes directly
  under the version stored in `VERSION`.
- The first version heading must match `VERSION` exactly:
  `## [MAJOR.MINOR.REVISION.BUILD]`.
- Add a new version section at the top when the application version changes.
  Preserve all previous version headings and historical entries.
- Use only the following categories, and include a category only when it has
  entries:
  - `Added` — new user-facing functionality.
  - `Changed` — changes to existing user-facing behavior or interface.
  - `Fixed` — user-visible bug fixes.
  - `Removed` — removed user-facing functionality.
  - `Security` — user-relevant security fixes or changes.
- Keep entries concise and user-facing. Each bullet describes one logical
  change and its observable effect.
- Include changes to functionality, behavior, interface, compatibility,
  installation or documented usage.
- Exclude internal refactoring, tests, test counts, dependency maintenance,
  CI/workflow changes and agent activity unless they affect users.
- Do not add a bullet merely to report a version bump.
- Do not invent changes. Preserve historical release notes; never rewrite old
  version headings to retrofit later rules.
- The GitHub Release Builder extracts the current version section as release
  notes. Keep that section complete and suitable for users.

Documentation-only and workflow-only changes do not need a changelog entry.

## Versioning

Freecamp uses the four-component format:

`MAJOR.MINOR.REVISION.BUILD`

The top-level `VERSION` file is authoritative for the complete version.
Cargo accepts only three SemVer components, so `Cargo.toml` stores
`MAJOR.MINOR.REVISION`; the build scripts inject the full version into the
binaries.

- **MAJOR** has no fixed upper limit. Advance it for a deliberate major-version
  decision or when `MINOR` would overflow past 99. Reset `MINOR` and
  `REVISION` to 0.
- **MINOR** ranges from 0 to 99. Advance it for significant user-visible
  functionality, or when `REVISION` would overflow past 99. Reset
  `REVISION` to 0.
- **REVISION** ranges from 0 to 99. Advance it for an ordinary application-code
  change. When it would exceed 99, carry into `MINOR` and reset it to 0.
- **BUILD** is an ever-increasing counter. Ordinary code changes and feature
  bumps advance it by one; it never resets on a `MINOR` or automatic `MAJOR`
  carry. A deliberate manual major bump follows `Version::bump_major` and keeps
  the current build component. The version helper in
  `crates/core/src/version.rs` is the executable definition of these rules.

Examples:

| Change from | Change type | New version |
|---|---|---|
| `0.2.2.44` | Ordinary application-code change | `0.2.3.45` |
| `0.2.3.45` | Another ordinary application-code change | `0.2.4.46` |
| `0.2.4.46` | Significant user-visible feature | `0.3.0.47` |
| `0.2.99.99` | Ordinary change; revision carries | `0.3.0.100` |
| `0.99.5.100` | Feature change; minor carries | `1.0.0.101` |

Changes limited to documentation, tests or CI/workflow configuration do not
advance the application version. A repeated build or workflow rerun for the
same source does not advance it either.

Whenever the application version changes, keep these references synchronized:

- `VERSION` — full four-component version.
- `[workspace.package].version` in `Cargo.toml` — first three components.
- `Cargo.lock` — the `freecamp-core`, `freecamp-cli` and `freecamp`
  workspace package entries must all use the same first three components.
- `README.md` version badge — full four-component version.
- First version section in `CHANGELOG.md` — full four-component version.
- Git tag, when publishing — `v<VERSION>`.

After changing `[workspace.package].version`, refresh the lockfile from the
repository root with:

```powershell
cargo check --workspace
```

Run this command without `--locked` so Cargo can update the workspace package
entries in `Cargo.lock`. Inspect all three local package entries and commit
the resulting lockfile change. Do not leave this update to CI: each job starts
from a fresh checkout, so a lockfile corrected only in one job is not available
to the other jobs. Then verify the result with the normal `--locked` checks.

Package filename examples in `README.md` use the literal `<version>`
placeholder; they do not need to be edited for every release.

Preserve historical tags and version headings. Never retroactively change
versions associated with an existing release.

## Build and release process

GitHub Actions is the authoritative CI and release pipeline in
`.github/workflows/build.yml`.

- Pull requests targeting `master` and pushes to `master` run formatting,
  Clippy, workspace tests and a Windows release build.
- Pushing a tag matching `v*` runs the same check gate, validates that the tag
  equals `v<VERSION>`, validates the version metadata and current changelog
  section, then builds and publishes all supported release packages.
- Release assets contain both executables: `freecamp` (GUI) and
  `freecamp-cli` (CLI).
- Linux x86_64 is built in Ubuntu 22.04 to retain the glibc 2.35 baseline.
  Windows and macOS packages use native runners.
- Re-running a platform build uploads or replaces that platform's asset on the
  matching GitHub Release without removing other platform assets.

Release targets and archive formats:

| Platform | Architecture | Release asset |
|---|---|---|
| Windows | x64 | `freecamp-v<VERSION>-win-x64.zip` |
| Windows | ARM64 | `freecamp-v<VERSION>-win-arm64.zip` |
| Linux | x64 (glibc 2.35) | `freecamp-v<VERSION>-linux-x64.tar.gz` |
| macOS | x64 (Intel) | `freecamp-v<VERSION>-mac-x64.tar.gz` |
| macOS | ARM64 (Apple Silicon) | `freecamp-v<VERSION>-mac-arm64.tar.gz` |

The GitLab pipeline in `.gitlab-ci.yml` is a validation mirror only. It does
not publish GitHub Releases or release assets.

To publish a release, merge the intended code and version metadata into
`master`, then push the matching `v<VERSION>` tag. The tag push starts the
release workflow automatically. Do not create a tag for documentation-only
or workflow-only changes.

## License

By contributing, you agree that your contributions are licensed under
GPL-3.0-or-later.
