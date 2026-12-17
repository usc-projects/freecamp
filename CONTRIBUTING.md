# Contributing to Freecamp

Thanks for your interest in Freecamp! We welcome human and agent contributors
alike.

## Getting started

```sh
git clone https://github.com/usc-projects/freecamp.git
cd freecamp
cargo build
cargo test
```

## Principles

- **Original code only.** Study other Bandcamp clients to understand the
  unofficial protocol, but Freecamp is written from scratch in Rust. Do not
  copy code or imply derivation from other projects.
- **Pure Rust.** Keep the core free of heavyweight non-Rust dependencies.
- **Decoupled UI.** Long-running work runs on worker tasks; never block the GUI.
- **Portable by default.** Respect the user's selected configuration location.
- **English in public.** GitHub/GitLab pages and the README are English.
  Conceptual documentation under `docs/` is Russian; keep it current.

## Making a change

1. Open an issue describing the change, or identify the existing task.
2. Create a branch, implement the smallest coherent change and add or update
   focused tests.
3. Run the local checks (PowerShell on Windows is the primary development and
   test environment):
   ```powershell
   cargo fmt --all --check
   cargo clippy --all-targets -- -D warnings
   cargo test --workspace --locked
   cargo build --release --workspace --locked
   ```
4. Update `CHANGELOG.md` for user-visible changes. Follow the categories and
   release-section rules in `AGENTS.md`; do not add an `Unreleased` section.
5. Apply the four-component version algorithm in only for application-code changes
   under `crates/`. Documentation-only and CI/workflow-only changes do not bump the
   application version. When a version changes, synchronize `VERSION`,
   `Cargo.toml` and the `README.md` badge.
6. Open a pull request.

## Versioning

A 4-part scheme: `MAJOR.MINOR.REVISION.BUILD`:

- `MAJOR` — [range 0-∞] — increments when `MINOR` overflows past 99 or manually
   on special decision, then — `MINOR` and `REVISION` are reset to 0;
- `MINOR` — [range 0–99] — increments when `REVISION` overflows past 99 or manually
   when significant new functionality added, then `REVISION` is reset to 0;
- `REVISION` — [range 0–99] — increments with each code change, except
   when it is reset to 0 by `MAJOR` or `MINOR` advancement;
- `BUILD` — [range 0-∞] — increments with each code change and never resets.

## Changelog

`CHANGELOG.md` is user-facing release history, not a development diary.
Use only `Added`, `Changed`, `Fixed`, `Removed` and `Security` categories.
Do not list test counts, internal refactoring or build-system maintenance.
The current version section must match `VERSION`. See
[`AGENTS.md`](AGENTS.md) for the complete rules.

## License

By contributing you agree your contributions are licensed under
GPL-3.0-or-later.
