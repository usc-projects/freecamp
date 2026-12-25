//! Freecamp version bump utility.
//!
//! Uses the same `freecamp-core::Version` rules as the rest of the project,
//! so there is exactly one authoritative implementation of the version
//! algorithm — not two independent copies.
//!
//! Modes:
//!   patch   Ordinary application change: REVISION + 1, BUILD + 1
//!   minor   Significant new feature: MINOR + 1, REVISION = 0, BUILD + 1
//!   --check Verify VERSION == Cargo.toml consistency
//!
//! Synchronises:
//!   VERSION                      (single source of truth, 4-component)
//!   Cargo.toml workspace.version (3-component MAJOR.MINOR.REVISION)
//!
//! Does NOT create Git tags or releases.
//!
//! Usage:
//!   cargo run --bin bump-version patch   # ordinary code change
//!   cargo run --bin bump-version minor   # significant new feature
//!   cargo run --bin bump-version --check # verify consistency

use freecamp_core::version::{parse, Version};
use std::env;
use std::fs;
use std::path::PathBuf;

fn main() {
    let args: Vec<String> = env::args().collect();
    if args.len() != 2 {
        eprintln!("Usage: bump-version {{patch|minor|--check}}");
        std::process::exit(2);
    }
    let mode = &args[1];

    let root_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf();
    let version_file = root_dir.join("VERSION");
    let cargo_toml = root_dir.join("Cargo.toml");

    let ver = fs::read_to_string(&version_file)
        .expect("VERSION file must exist")
        .trim()
        .to_string();

    let parsed = parse(&ver).expect("VERSION must be a valid dotted version");

    match mode.as_str() {
        "patch" => {
            let next = parsed.bump_code_change();
            write_version(&version_file, &cargo_toml, &next);
            println!(
                "Bumped patch: {} -> {} (Cargo: {})",
                ver,
                next.to_full_string(),
                next.to_semver()
            );
        }
        "minor" => {
            let next = parsed.bump_minor_feature();
            write_version(&version_file, &cargo_toml, &next);
            println!(
                "Bumped minor: {} -> {} (Cargo: {})",
                ver,
                next.to_full_string(),
                next.to_semver()
            );
        }
        "--check" => {
            let cargo_version = fs::read_to_string(&cargo_toml)
                .expect("Cargo.toml must exist")
                .lines()
                .find(|l| l.trim_start().starts_with("version ="))
                .and_then(|l| l.split('=').nth(1))
                .map(|s| s.trim().trim_matches('"').to_string())
                .expect("Cargo.toml must contain a version line");
            let expected = parsed.to_semver();
            if cargo_version != expected {
                eprintln!(
                    "ERROR: Cargo.toml version '{}' does not match VERSION '{}' (expected '{}')",
                    cargo_version, ver, expected
                );
                std::process::exit(1);
            }
            println!("OK: VERSION={}  Cargo.toml={}", ver, cargo_version);
        }
        _ => {
            eprintln!("Unknown mode: {mode}");
            eprintln!("Usage: bump-version {{patch|minor|--check}}");
            std::process::exit(2);
        }
    }
}

fn write_version(version_file: &PathBuf, cargo_toml: &PathBuf, next: &Version) {
    let next_full = next.to_full_string();
    let next_semver = next.to_semver();

    fs::write(version_file, format!("{next_full}\n")).expect("write VERSION");

    let cargo_content = fs::read_to_string(cargo_toml).expect("read Cargo.toml");
    let new_content = cargo_content
        .lines()
        .map(|l| {
            if l.trim_start().starts_with("version =") {
                format!("version = \"{next_semver}\"")
            } else {
                l.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    fs::write(cargo_toml, new_content).expect("write Cargo.toml");
}
