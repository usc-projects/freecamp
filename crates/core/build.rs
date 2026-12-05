//! Build script: expose the full four-component version.
//!
//! Cargo only understands three-component semver, so the `BUILD` component lives
//! in the top-level `VERSION` file (`MAJOR.MINOR.REVISION.BUILD`). The build
//! script reads `VERSION` and emits `FREECAMP_FULL_VERSION` plus
//! `FREECAMP_SEMVER`. It never mutates `VERSION` — version bumps are a manual
//! release step (see `docs/concept/versioning.md`).

use std::{env, fs, path::PathBuf};

fn main() {
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let version_file = manifest.join("../../VERSION");
    let full = fs::read_to_string(&version_file)
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|_| "0.0.1.0".to_string());

    let parts: Vec<&str> = full.split('.').collect();
    let semver = parts.iter().take(3).copied().collect::<Vec<_>>().join(".");

    // Re-run the build script whenever VERSION changes so the baked-in
    // version stays in sync with the file.
    println!("cargo:rerun-if-changed=../../VERSION");
    println!("cargo:rustc-env=FREECAMP_FULL_VERSION={full}");
    println!("cargo:rustc-env=FREECAMP_SEMVER={semver}");
}
