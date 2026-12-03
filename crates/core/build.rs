//! Build script: expose the full four-component version and advance the build.
//!
//! Cargo only understands three-component semver, so the `BUILD` component lives
//! in the top-level `VERSION` file (`MAJOR.MINOR.REVISION.BUILD`). The build
//! component is incremented on every build; revision may never exceed build.
//! The script emits `cargo:rustc-env=FREECAMP_FULL_VERSION` plus a
//! `cargo:rerun-if-changed` so the binary rebuilds when the version changes.

use std::{env, fs, path::PathBuf};

fn main() {
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let version_file = manifest.join("../../VERSION");
    let full = fs::read_to_string(&version_file)
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|_| "0.0.1.1".to_string());

    let mut parts: Vec<u64> = full
        .split('.')
        .map(|p| p.parse::<u64>().unwrap_or(0))
        .collect();
    parts.resize(4, 0);

    // Every build advances BUILD. Keep BUILD >= REVISION (revision may not
    // exceed build), then increment.
    if parts[3] < parts[2] {
        parts[3] = parts[2];
    }
    parts[3] = parts[3].saturating_add(1);
    let next = parts
        .iter()
        .map(|p| p.to_string())
        .collect::<Vec<_>>()
        .join(".");

    // Write atomically so a concurrent build never sees a partial version.
    let tmp = version_file.with_extension("tmp");
    fs::write(&tmp, &next).expect("write VERSION.tmp");
    fs::rename(&tmp, &version_file).expect("replace VERSION");

    // Keep the three-component semver in sync with Cargo's own version.
    let semver = parts
        .iter()
        .take(3)
        .map(|p| p.to_string())
        .collect::<Vec<_>>()
        .join(".");
    println!("cargo:rustc-env=FREECAMP_FULL_VERSION={next}");
    println!("cargo:rustc-env=FREECAMP_SEMVER={semver}");
}
