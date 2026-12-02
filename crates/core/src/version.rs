//! The Freecamp versioning scheme.
//!
//! Freecamp uses a four-component version: `MAJOR.MINOR.REVISION.BUILD`.
//!
//! * `MAJOR` only advances once `MINOR` would overflow past 99.
//! * `MINOR` advances for significant, user-visible feature work. When it does,
//!   `REVISION` resets to 0 (a "minor reset").
//! * `REVISION` advances for ordinary changes and is bounded to `0..=99`. When it
//!   would pass 99 it carries into `MINOR` and resets to 0.
//! * `BUILD` is an ever-increasing build counter (CI / local builds). It does not
//!   participate in the carry chain.
//!
//! The rules are implemented in pure functions so they can be unit-tested and
//! reused by tooling (release scripts, the About dialog, the CLI `--version`).

use serde::{Deserialize, Serialize};

/// A parsed four-component Freecamp version.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Version {
    pub major: u16,
    pub minor: u16,
    pub revision: u16,
    pub build: u32,
}

/// The maximum value of the `MINOR` and `REVISION` components before a carry.
pub const COMPONENT_MAX: u16 = 99;

impl Version {
    /// Construct a new version, clamping nothing (callers are expected to pass
    /// in-range values; use [`Version::normalize`] to enforce invariants).
    pub const fn new(major: u16, minor: u16, revision: u16, build: u32) -> Self {
        Self {
            major,
            minor,
            revision,
            build,
        }
    }

    /// The version baked into the binary at compile time (full four components).
    pub fn current() -> Self {
        parse(env!("FREECAMP_FULL_VERSION")).expect("VERSION file is always valid")
    }

    /// Enforce the carry invariants on a raw tuple, returning a normalized version.
    ///
    /// Any overflow of `revision` past [`COMPONENT_MAX`] carries into `minor`;
    /// any overflow of `minor` past [`COMPONENT_MAX`] carries into `major`.
    pub fn normalize(major: u16, minor: u16, revision: u16, build: u32) -> Self {
        let mut major = major;
        let mut minor = minor;
        let mut revision = revision;

        if revision > COMPONENT_MAX {
            minor = minor.saturating_add(revision / (COMPONENT_MAX + 1));
            revision %= COMPONENT_MAX + 1;
        }
        if minor > COMPONENT_MAX {
            major = major.saturating_add(minor / (COMPONENT_MAX + 1));
            minor %= COMPONENT_MAX + 1;
        }

        Self {
            major,
            minor,
            revision,
            build,
        }
    }

    /// Advance the revision by one, carrying into the minor version on overflow.
    pub fn bump_revision(self) -> Self {
        if self.revision >= COMPONENT_MAX {
            Self::normalize(self.major, self.minor + 1, 0, self.build)
        } else {
            Self {
                revision: self.revision + 1,
                ..self
            }
        }
    }

    /// Advance the minor version for significant feature work, resetting the
    /// revision to zero ("minor reset"). Carries into the major on overflow.
    pub fn bump_minor(self) -> Self {
        Self::normalize(self.major, self.minor + 1, 0, self.build)
    }

    /// Advance the major version, resetting minor and revision to zero.
    pub fn bump_major(self) -> Self {
        Self {
            major: self.major.saturating_add(1),
            minor: 0,
            revision: 0,
            build: self.build,
        }
    }

    /// Set the build counter (does not affect the carry chain).
    pub fn with_build(self, build: u32) -> Self {
        Self { build, ..self }
    }

    /// Render as `MAJOR.MINOR.REVISION.BUILD`.
    pub fn to_full_string(self) -> String {
        format!(
            "{}.{}.{}.{}",
            self.major, self.minor, self.revision, self.build
        )
    }

    /// Render as the three-component `MAJOR.MINOR.REVISION` (for Cargo tags).
    pub fn to_semver(self) -> String {
        format!("{}.{}.{}", self.major, self.minor, self.revision)
    }
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.to_full_string())
    }
}

/// Parse a dotted version string. Accepts three or four components; a missing
/// build component defaults to 0.
pub fn parse(s: &str) -> Option<Version> {
    let mut parts = s.trim().split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let revision = parts.next()?.parse().ok()?;
    let build = match parts.next() {
        Some(b) => b.parse().ok()?,
        None => 0,
    };
    if parts.next().is_some() {
        return None;
    }
    Some(Version::normalize(major, minor, revision, build))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_three_and_four_components() {
        assert_eq!(parse("1.2.3"), Some(Version::new(1, 2, 3, 0)));
        assert_eq!(parse("1.2.3.4"), Some(Version::new(1, 2, 3, 4)));
        assert_eq!(parse("0.0.0.0"), Some(Version::new(0, 0, 0, 0)));
        assert_eq!(parse("nope"), None);
    }

    #[test]
    fn revision_carries_into_minor() {
        let v = Version::new(1, 2, 99, 7).bump_revision();
        assert_eq!(v, Version::new(1, 3, 0, 7));
    }

    #[test]
    fn minor_reset_zeroes_revision() {
        let v = Version::new(1, 2, 42, 7).bump_minor();
        assert_eq!(v, Version::new(1, 3, 0, 7));
    }

    #[test]
    fn minor_carries_into_major() {
        let v = Version::new(1, 99, 5, 0).bump_minor();
        assert_eq!(v, Version::new(2, 0, 0, 0));
    }

    #[test]
    fn normalize_handles_overflow() {
        assert_eq!(Version::normalize(0, 0, 100, 1), Version::new(0, 1, 0, 1));
        assert_eq!(Version::normalize(0, 100, 0, 1), Version::new(1, 0, 0, 1));
    }

    #[test]
    fn display_is_full() {
        assert_eq!(Version::new(0, 1, 2, 3).to_string(), "0.1.2.3");
        assert_eq!(Version::new(0, 1, 2, 3).to_semver(), "0.1.2");
    }
}
