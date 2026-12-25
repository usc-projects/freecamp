//! Build script: expose the full four-component version.
//!
//! The `VERSION` file is the single source of truth for the application
//! version (`MAJOR.MINOR.REVISION.BUILD`, SemVer-derived). Cargo's package
//! version (`workspace.package.version`) holds the three-component
//! `MAJOR.MINOR.REVISION` and must stay in sync with `VERSION` — CI verifies
//! this against the Git tag at release.
//!
//! The build script only **reads** `VERSION`; it never mutates it. Version
//! changes are made explicitly in the repository on code changes, following
//! SemVer (MAJOR / MINOR / PATCH). A normal build never rewrites project
//! files or creates commits just to bump the number.
//!
//! Development builds (any checkout that is not exactly on a release tag)
//! receive a distinguishable `-dev.<short-sha>` suffix so test builds can be
//! told apart. Release builds use the clean `VERSION` string.

use std::{env, fs, path::PathBuf, process::Command};

fn main() {
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let version_file = manifest.join("../../VERSION");
    println!("cargo:rerun-if-changed={}", version_file.display());

    let base = fs::read_to_string(&version_file)
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|_| "0.0.0.0".to_string());

    // A development build (not on a release tag) appends a distinguishable
    // `-dev.<short-sha>` suffix so test builds differ from one another and
    // from a real release. On an exact tag match we ship the clean version.
    let full = match short_sha() {
        Some(sha) if release_tag().is_none() => format!("{base}-dev.{sha}"),
        _ => base.clone(),
    };

    let semver = base.split('.').take(3).collect::<Vec<_>>().join(".");
    println!("cargo:rustc-env=FREECAMP_FULL_VERSION={full}");
    println!("cargo:rustc-env=FREECAMP_SEMVER={semver}");
    println!("cargo:rerun-if-changed=build.rs");
}

/// Short (7-char) Git SHA of HEAD, when available.
fn short_sha() -> Option<String> {
    Command::new("git")
        .args(["rev-parse", "--short=7", "HEAD"])
        .output()
        .ok()
        .and_then(|o| {
            if o.status.success() {
                Some(String::from_utf8_lossy(&o.stdout).trim().to_string())
            } else {
                None
            }
        })
}

/// The release tag HEAD points to, if any (exact match).
fn release_tag() -> Option<String> {
    Command::new("git")
        .args(["describe", "--tags", "--exact-match", "HEAD"])
        .output()
        .ok()
        .and_then(|o| {
            if o.status.success() {
                Some(String::from_utf8_lossy(&o.stdout).trim().to_string())
            } else {
                None
            }
        })
}
