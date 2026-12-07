# Contributing to Freecamp

Thanks for your interest in Freecamp! We welcome human and agent contributors
alike.

## Getting started

```sh
git clone https://github.com/freecamp/freecamp
cd freecamp
cargo build
cargo test
```

## Principles

- **Original code only.** We study other Bandcamp clients to understand the
  (unofficial) protocol, but Freecamp is written from scratch in Rust. Do not
  copy code or imply derivation from other projects.
- **Pure Rust.** Keep the core free of heavyweight non-Rust dependencies.
- **Decoupled UI.** Long-running work goes on worker tasks; never block the UI.
- **Portable by default.**
- **English in public.** GitHub/GitLab pages and the README are English-only.
  Conceptual docs under `docs/` are Russian; keep them current.

## Making a change

1. Open an issue describing the change (or pick an existing one).
2. Branch, implement, add tests.
3. Run the checks locally (PowerShell on Windows is the primary development and test environment):

   ```powershell
   cargo fmt --all --check
   cargo clippy --all-targets -- -D warnings
   cargo test --workspace --locked
   cargo build --release --workspace --locked
   ```

4. GitHub Actions are manual to conserve the monthly minutes budget:
   - **Windows x64 validation** runs formatting, Clippy, tests and a Windows x64
     release build, then uploads `freecamp-windows-x64.zip`.
   - **Full release build** runs the checks once, then builds Linux x64,
     Windows x64/ARM64 and macOS x64/ARM64 packages.
   - Neither workflow runs automatically on pushes or pull requests. Start
     them from the repository's **Actions** tab when needed.
5. Update `CHANGELOG.md` and the `VERSION` file for user-visible changes
   (see versioning in `docs/concept`).
6. Open a pull request.

## Versioning

Freecamp versions as `MAJOR.MINOR.REVISION.BUILD`:

- `REVISION` — ordinary changes, 0–99, carries into `MINOR`.
- `MINOR` — significant features; resets `REVISION` to 0; 0–99, carries into
  `MAJOR`.
- `MAJOR` — only when `MINOR` would overflow past 99.
- `BUILD` — ever-increasing build counter.

## License

By contributing you agree your contributions are licensed under
GPL-3.0-or-later.