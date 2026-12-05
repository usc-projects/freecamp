//! The Freecamp versioning scheme.
//!
//! Freecamp uses a four-component version: `MAJOR.MINOR.REVISION.BUILD`.
//!
//! * `MAJOR` only advances once `MINOR` would overflow past 99.
//! * `MINOR` advances for significant, user-visible feature work. When it does,
//!   `REVISION` resets to 0 (a "minor reset"). `MINOR` is bounded to `0..=99`;
//!   when it would pass 99 it carries into `MAJOR` and resets to 0.
//! * `REVISION` advances for ordinary code changes. It is always incremented
//!   together with `BUILD`. `REVISION` is bounded to `0..=99`; when it would
//!   pass 99 it carries into `MINOR` and resets to 0.
//! * `BUILD` is an ever-increasing counter of code-edit sessions. It never
//!   resets and is incremented on every code change together with `REVISION`.
//!   A preemptive `MINOR` bump for new features also increments `BUILD`
//!   (build always grows).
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
    /// `build` is preserved as-is (it never resets).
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

    /// Advance `REVISION` and `BUILD` together for an ordinary code change.
    ///
    /// `REVISION` increments by 1; if it passes 99 it carries into `MINOR`
    /// and resets to 0. `BUILD` always grows by 1 and never resets.
    pub fn bump_code_change(self) -> Self {
        let build = self.build.saturating_add(1);
        if self.revision >= COMPONENT_MAX {
            Self::normalize(self.major, self.minor + 1, 0, build)
        } else {
            Self {
                revision: self.revision + 1,
                build,
                ..self
            }
        }
    }

    /// Advance `MINOR` for significant feature work, resetting `REVISION` to 0.
    ///
    /// `MINOR` increments by 1; `REVISION` resets to 0; `BUILD` always grows
    /// by 1 and never resets. If `MINOR` passes 99 it carries into `MAJOR`.
    pub fn bump_minor_feature(self) -> Self {
        let build = self.build.saturating_add(1);
        Self::normalize(self.major, self.minor + 1, 0, build)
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
    fn code_change_increments_revision_and_build_together() {
        let v = Version::new(1, 2, 3, 7).bump_code_change();
        assert_eq!(v, Version::new(1, 2, 4, 8));
    }

    #[test]
    fn revision_carries_into_minor_at_99() {
        let v = Version::new(1, 2, 99, 7).bump_code_change();
        assert_eq!(v, Version::new(1, 3, 0, 8));
    }

    #[test]
    fn minor_feature_resets_revision_and_grows_build() {
        let v = Version::new(1, 2, 42, 7).bump_minor_feature();
        assert_eq!(v, Version::new(1, 3, 0, 8));
    }

    #[test]
    fn minor_carries_into_major_at_99() {
        let v = Version::new(1, 99, 5, 0).bump_minor_feature();
        assert_eq!(v, Version::new(2, 0, 0, 1));
    }

    #[test]
    fn build_never_resets() {
        let v = Version::new(1, 2, 99, 100).bump_code_change();
        assert_eq!(v, Version::new(1, 3, 0, 101));
        let v2 = v.bump_minor_feature();
        assert_eq!(v2, Version::new(1, 4, 0, 102));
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
