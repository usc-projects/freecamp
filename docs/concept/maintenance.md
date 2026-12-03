# Maintenance policy — build artifacts & disk

Freecamp's `target/` can grow large (Rust debug builds of egui/reqwest/image/lofty
are heavy). This document defines how to inspect and clean it safely. Cargo has
**no** native max-target-size setting; this is an explicit policy, not a config flag.

## Normal development build

```sh
cargo build            # dev build (line-tables-only debug info)
cargo test             # tests
cargo run -p freecamp-gui
```

Dev profile settings (workspace `Cargo.toml`):

- `debug = 1` (line-tables-only) — small, fast to link, backtraces still useful.
- `[profile.dev.build-override] debug = 0, incremental = false` — build scripts
  and proc-macros are compiled without debug info and without incremental
  artifacts (they are rebuilt rarely; this shrinks `target/debug/build`).

These reduce **future** growth; they do not delete existing artifacts.

## Inspecting target growth

```sh
du -sh target            # total
du -sh target/debug/*    # breakdown (build, incremental, deps, binaries)
scripts/maintenance/clean-build-cache.sh   # dry run: sizes + breakdown
```

The largest contributors are `target/debug/build` (compiled build scripts and
per-fingerprint binary copies) and `target/debug/incremental`.

## When to clean

- **Incremental cache** (`target/debug/incremental`) — safe to remove anytime a
  build is not running; it only affects the *next* build's incremental speed
  (the next build is a bit slower, then incremental resumes).
  ```sh
  scripts/maintenance/clean-build-cache.sh --incremental
  ```
- **Full target** — when disk is critically low or after major toolchain/flag
  changes; forces a full rebuild next time.
  ```sh
  scripts/maintenance/clean-build-cache.sh --full
  ```

The script is **dry-run by default**, refuses to run during an active build,
shows the scope before confirmation, and prints reclaimed space. It never
touches source, the Cargo registry, Git history, other projects, or individual
OUT_DIR hash directories by age/size.

## Generated artifacts vs persistent project data

- **Generated (safe to delete):** everything under `target/` (build outputs,
  incremental cache, compiled binaries). Recreated by `cargo build`.
- **Persistent (never delete):** `src/`, `Cargo.toml`, `Cargo.lock`, `docs/`,
  `assets/`, `scripts/`, `.git/`, and the user's data (downloads, config).
- **Shared cache (do not delete):** `~/.cargo/registry` (downloaded crates).

## Effect on subsequent builds

- After `--incremental`: one slower (non-incremental) build, then incremental
  compilation resumes normally.
- After `--full`: a full rebuild from scratch (slowest, but cleanest).
- Profile settings (debug=1, build-override debug=0) keep **future** builds
  smaller and faster to link without harming debuggability of application code.