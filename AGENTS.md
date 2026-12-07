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
- **Versioning** follows `MAJOR.MINOR.REVISION.BUILD`.
  - The only canonical rules are `docs/concept/versioning.md` and the tested
    `bump_code_change()` / `bump_minor_feature()` in
    `crates/core/src/version.rs`. Do not restate, reinterpret, or "improve"
    them in this file or anywhere else.
  - Version changes only with application code (files in `crates/`);
    documentation-only changes never bump the version. The build script
    only reads `VERSION`; it never mutates it.
  - On ordinary code changes `REVISION` and `BUILD` always move together.
    If a mistaken bump diverges them, correct the current `VERSION` once
    before release; do not carry the divergence forward.
  - In a code-change commit, keep `VERSION`, the first three components in
    `Cargo.toml`, and the README version badge in sync.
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
5. Update `CHANGELOG.md` if user-visible; bump the version only for code
   changes, per the canonical rules above.
6. Report what changed and what was verified.

## CI / GitHub Actions

Single workflow `.github/workflows/ci.yml` (separate `release.yml` removed). Two jobs:

**`check`** (ubuntu-latest):
- `actions/checkout@v7`
- `dtolnay/rust-toolchain@v1` (stable, clippy + rustfmt)
- `actions/cache@v6` (cargo registry + target via `Swatinem/rust-cache@v2`)
- `cargo fmt --all --check`
- `cargo clippy --all-targets -- -D warnings`
- `cargo test --workspace --locked`

**`build`** (matrix: ubuntu-latest, windows-latest, macos-latest; `needs: check`):
- Same checkout / toolchain / cache steps
- `cargo build --release --workspace --locked` (Linux and non-Linux variants)
- Package: `freecamp-${{ runner.os }}-${{ runner.arch }}.tar.gz` / `.zip`
- `actions/upload-artifact@v7` with `retention-days: 14`

Triggers: `push` (any branch/tag), `pull_request`, `workflow_dispatch`.
Permissions: `contents: read`.

Local verification must match CI: `cargo fmt --all --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --workspace --locked`.

## Agent-facing CLI

The CLI is designed for automation: stable subcommands, `--json` output, stable
exit codes. When adding features, expose them through the CLI too and document
them in `docs/guide/cli.md`.