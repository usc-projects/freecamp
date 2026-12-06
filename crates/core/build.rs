//! Build script: expose the full four-component version.
//!
//! The build script only **reads** `VERSION`; it never mutates it. Version
//! changes are made explicitly in the repository on code changes.

use std::{env, fs, path::PathBuf};

fn main() {
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let version_file = manifest.join("../../VERSION");
    println!("cargo:rerun-if-changed={}", version_file.display());

    let full = fs::read_to_string(&version_file)
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|_| "0.0.0.0".to_string());

    let semver = full.split('.').take(3).collect::<Vec<_>>().join(".");
    println!("cargo:rustc-env=FREECAMP_FULL_VERSION={full}");
    println!("cargo:rustc-env=FREECAMP_SEMVER={semver}");
    println!("cargo:rerun-if-changed=build.rs");
}
