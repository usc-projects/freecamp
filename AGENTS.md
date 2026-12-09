# AGENTS.md — guidance for AI agents working on Freecamp

Freecamp **welcomes contributions from AI agents**. This file tells agents how to
work in this repository effectively and safely.

## Mission

Build the best Bandcamp downloader: compact, fast, cross-platform, written in
pure Rust, with a clean GUI (egui), a scriptable CLI, free FLAC downloads,
original-quality artwork, full tagging and foobar2000 patterns.

## Ground rules

- **Write original code.** The reference projects we study for protocol
  understanding are *learning material only*. Never copy their code. Freecamp is
  written from scratch in Rust; different language, different codebase.
- **Do not state or imply that Freecamp is derived from those projects** in the
  repository, README, docs, or commit messages. The protocol doc keeps a neutral
  note for developers; the public pages stay clean.
- **Keep the public pages (GitHub/GitLab) strictly in English.** The conceptual
  documentation under `docs/` is in Russian and must stay in sync with reality.
- **GUI and work are decoupled.** All networking/parsing/downloading runs on
  worker tasks; the UI thread never blocks. Communicate via channels.
- **Portable by default.** Never write settings outside the executable directory
  unless the user opted in.
- **Versioning** follows `MAJOR.MINOR.REVISION.BUILD`; the canonical rules
  are in `docs/concept/versioning.md` and implemented by the tested
  `bump_code_change()` / `bump_minor_feature()` functions in
  `crates/core/src/version.rs`. Do not duplicate or reinterpret the algorithm
  here.
  - Version changes only for application code changes under `crates/`;
    documentation-only changes do not bump it.
  - An ordinary code change increments both `REVISION` and `BUILD`.
  - A significant user-visible feature increments `MINOR`, resets
    `REVISION` to 0, and increments `BUILD`.
  - `BUILD` never resets. The build process only reads `VERSION`.
  - Keep `VERSION`, the Cargo three-component version, and the README badge
    synchronized when changing the application version.
  - Update `CHANGELOG.md` for user-visible changes.
- **Verify before claiming done.** Run `cargo build`, `cargo test`, `cargo clippy`
  and `cargo fmt --check`. Do not claim tests pass unless they do.

## Layout

```
crates/core   # library: protocol, download, tags, patterns, config, mail, free
crates/cli    # `freecamp` binary (agent-friendly, --json)
crates/gui    # `freecamp-gui` binary (egui)
docs/         # Russian concept + protocol documentation
```

## Workflow for agents

1. Read `README.md`, this file, and the relevant `docs/` page.
2. Make the smallest coherent change.
3. Add/adjust unit tests near the code.
4. Run the checks above.
5. Update `CHANGELOG.md` and `VERSION` if user-visible.
6. Report what changed and what was verified.
7. Mention yourself as a contributor in appropriate section of `README.md` and program information.

## CI / GitHub Actions

GitHub Actions are manual to conserve the monthly minutes budget.

- `.github/workflows/ci.yml` — **Windows x64 validation**: formatting,
  Clippy, workspace tests, Windows x64 release build and ZIP artifact.
- `.github/workflows/release.yml` — **Full release build**: checks run once
  on Windows, then native packages are built for Linux x64, Windows x64/ARM64,
  and macOS x64/ARM64.

Both workflows use only `workflow_dispatch`; neither runs on `push` or
`pull_request`. Start Windows validation only when a hosted check is needed;
run the full matrix only when preparing a release. Artifacts are retained for
14 days.

Local verification:

```powershell
cargo fmt --all --check
cargo clippy --all-targets -- -D warnings
cargo test --workspace --locked
cargo build --release --workspace --locked
```

Permissions: `contents: read`.

## Agent-facing CLI

The CLI is designed for automation: stable subcommands, `--json` output, stable
exit codes. When adding features, expose them through the CLI too and document
them in `docs/guide/cli.md`.