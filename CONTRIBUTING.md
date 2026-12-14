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
5. Apply the four-component version algorithm in
   `docs/concept/versioning.md` only for application-code changes under
   `crates/`. Documentation-only and CI/workflow-only changes do not bump the
   application version. When a version changes, synchronize `VERSION`,
   `Cargo.toml` and the README badge.
6. Open a pull request.

## Versioning

Freecamp uses `MAJOR.MINOR.REVISION.BUILD`:

- `REVISION` — ordinary application-code changes, 0–99, carries into
  `MINOR`.
- `MINOR` — significant user-visible features; resets `REVISION` to 0;
  0–99, carries into `MAJOR`.
- `MAJOR` — advances only when `MINOR` would overflow past 99.
- `BUILD` — ever-increasing counter; it never resets.

The canonical algorithm and examples are in
[`docs/concept/versioning.md`](docs/concept/versioning.md).

## GitHub Actions

GitHub Actions are manual to conserve the monthly minutes budget. Use the
single [Release Builder](.github/workflows/build.yml) workflow from the
repository's **Actions** tab:

- `check` validates the source without creating a release;
- `all` prepares the versioned GitHub Release and builds all supported
  platform packages;
- a `release-*` choice builds only the selected platform after checks.

The release matrix builds Linux x64, Windows x64/ARM64 and macOS x64/ARM64.
Each package contains both the CLI and GUI executables. Published packages are
attached to the corresponding GitHub Release. The separate GitLab mirror is
configured in `.gitlab-ci.yml`.

## Changelog

`CHANGELOG.md` is user-facing release history, not a development diary.
Use only `Added`, `Changed`, `Fixed`, `Removed` and `Security` categories.
Do not list test counts, internal refactoring or build-system maintenance.
The current version section must match `VERSION`. See
[`AGENTS.md`](AGENTS.md) for the complete rules.

## License

By contributing you agree your contributions are licensed under
GPL-3.0-or-later.
