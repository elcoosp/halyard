//! Bump application and the commit-type mapping (§10.1/§10.2) — the
//! canonical implementation (ADR-0008).
//!
//! Every operation is a pure function with saturating component
//! arithmetic: no panics, deterministic outputs. [`crate::planner`] composes
//! these directly; `halyard-version` re-exports them unchanged so its
//! public API (and test suite) stay where Slice A put them.

use std::collections::BTreeMap;

use semver::{BuildMetadata, Prerelease, Version};

use crate::plan::Bump;

/// Pre-1.0 bump remapping (§10.2): what a breaking change and a `feat`
/// become while `major == 0`. Defaults replicate release-please's
/// `bump-minor-pre-major` / `bump-patch-for-minor-pre-major`; the default
/// here is Cargo-compatible (`0.y.z`: `y` is the breaking axis).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PreMajorPolicy {
    /// Bump applied to breaking commits before 1.0 (default `minor`).
    pub breaking: Bump,
    /// Bump applied to `feat` commits before 1.0 (default `patch`).
    pub feat: Bump,
}

impl PreMajorPolicy {
    /// The Cargo-compatible default: breaking → minor, feat → patch.
    pub const CARGO_COMPATIBLE: Self = Self {
        breaking: Bump::Minor,
        feat: Bump::Patch,
    };

    /// Remaps a raw bump for a `0.y.z` version. Bumps on `1.y.z` versions
    /// pass through unchanged (see [`apply_bump`]).
    pub const fn remap(&self, raw: Bump) -> Bump {
        match raw {
            Bump::Major => self.breaking,
            Bump::Minor => self.feat,
            other => other,
        }
    }
}

/// Commit-type → bump mapping (§10.1, configurable through
/// `halyard.toml [commits.types]`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommitBumpMapping {
    entries: BTreeMap<String, Bump>,
    unknown: Bump,
}

impl Default for CommitBumpMapping {
    fn default() -> Self {
        Self::new()
    }
}

impl CommitBumpMapping {
    /// Built-in mapping (§10.1): `feat` → minor, `fix`/`perf` → patch,
    /// unknown types → none.
    pub fn new() -> Self {
        let mut entries = BTreeMap::new();
        entries.insert("feat".to_owned(), Bump::Minor);
        entries.insert("fix".to_owned(), Bump::Patch);
        entries.insert("perf".to_owned(), Bump::Patch);
        Self {
            entries,
            unknown: Bump::None,
        }
    }

    /// Overrides the bump for one commit type (config layering applies
    /// this before planning).
    pub fn set(&mut self, kind: &str, bump: Bump) {
        self.entries.insert(kind.to_owned(), bump);
    }

    /// The raw bump for one commit: breaking commits are always
    /// [`Bump::Major`] (the 0.x remap happens in [`apply_bump`], which
    /// knows the version), other types follow the mapping.
    pub fn bump_for(&self, kind: &str, breaking: bool) -> Bump {
        if breaking {
            Bump::Major
        } else {
            self.entries.get(kind).copied().unwrap_or(self.unknown)
        }
    }
}

/// Applies a bump to a version (§5.5/§10.2): versions with `major == 0`
/// go through the pre-major policy; any bump drops the prerelease/build
/// suffixes ([`Bump::None`] keeps the version exactly as it is). Component
/// arithmetic saturates at `u64::MAX` instead of panicking.
pub fn apply_bump(version: &Version, bump: Bump, policy: &PreMajorPolicy) -> Version {
    if bump.is_none() {
        return version.clone();
    }
    let effective = if version.major == 0 {
        policy.remap(bump)
    } else {
        bump
    };
    let major = version.major;
    let minor = version.minor;
    let patch = version.patch;
    // A Maven `X.Y.Z-SNAPSHOT` is the build qualifier of the upcoming
    // X.Y.Z release, not a published release tag: a patch bump releases
    // the stripped triple (`7.1.1-SNAPSHOT` → `7.1.1`), so the planner
    // never skips a release number.
    let snapshot_qualifier = version.pre.as_str() == "SNAPSHOT";
    match effective {
        Bump::None => version.clone(),
        Bump::Patch => Version {
            major,
            minor,
            patch: if snapshot_qualifier {
                patch
            } else {
                patch.saturating_add(1)
            },
            pre: Prerelease::EMPTY,
            build: BuildMetadata::EMPTY,
        },
        Bump::Minor => Version {
            major,
            minor: minor.saturating_add(1),
            patch: 0,
            pre: Prerelease::EMPTY,
            build: BuildMetadata::EMPTY,
        },
        Bump::Major => Version {
            major: major.saturating_add(1),
            minor: 0,
            patch: 0,
            pre: Prerelease::EMPTY,
            build: BuildMetadata::EMPTY,
        },
    }
}

/// A validated prerelease channel name (§10.3, ADR-0025): one semver
/// identifier — alphanumerics and hyphens, non-empty, no leading or
/// trailing hyphen. The planner's canonical home (the M1.3 algebra in
/// `halyard-version` re-exports this unchanged, per ADR-0008).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct PrereleaseChannel(String);

impl PrereleaseChannel {
    /// Validates a channel name; `None` when invalid.
    pub fn new(raw: &str) -> Option<Self> {
        let valid = !raw.is_empty()
            && !raw.starts_with('-')
            && !raw.ends_with('-')
            && raw.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
        if valid {
            Some(Self(raw.to_owned()))
        } else {
            None
        }
    }

    /// Channel name.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// The next prerelease on `channel` for `base` (§10.3): the counter is
/// derived from `existing` versions — the highest `base-{channel}.N` with
/// the same base numbers — with no state file. A new base starts at 1.
pub fn advance_prerelease(
    base: &Version,
    channel: &PrereleaseChannel,
    existing: &[Version],
) -> Version {
    let mut highest: Option<u64> = None;
    for version in existing {
        let same_base = version.major == base.major
            && version.minor == base.minor
            && version.patch == base.patch
            && version.build.is_empty();
        if !same_base {
            continue;
        }
        let idents: Vec<&str> = version.pre.as_str().split('.').collect();
        let channel_matches = idents
            .first()
            .is_some_and(|ident| *ident == channel.as_str());
        let counter = idents
            .get(1)
            .and_then(|c| c.parse::<u64>().ok())
            .filter(|_| idents.len() == 2 && channel_matches);
        if let Some(counter) = counter {
            highest = highest.max(Some(counter));
        }
    }
    let counter = highest.unwrap_or(0).saturating_add(1);
    let text = format!(
        "{}.{}.{}-{}.{}",
        base.major,
        base.minor,
        base.patch,
        channel.as_str(),
        counter
    );
    // `channel` is a validated identifier and the counter is a plain
    // number, so the composed version always parses; fall back to the
    // base itself on the impossible path instead of panicking.
    Version::parse(&text).unwrap_or_else(|_| base.clone())
}

/// Drops the prerelease/build suffixes (§10.3 `rc → stable` promotion).
pub fn promote_to_stable(version: &Version) -> Version {
    Version {
        major: version.major,
        minor: version.minor,
        patch: version.patch,
        pre: Prerelease::EMPTY,
        build: BuildMetadata::EMPTY,
    }
}

/// Whether two versions share the same `major.minor.patch` triple.
pub(crate) fn same_triple(a: &Version, b: &Version) -> bool {
    a.major == b.major && a.minor == b.minor && a.patch == b.patch
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_triple_matches_only_when_all_three_components_agree() {
        let stable = Version::parse("1.2.3").expect("fixture version");
        assert!(same_triple(
            &Version::parse("1.2.3-rc.1").expect("fixture version"),
            &stable
        ));
        assert!(!same_triple(
            &Version::parse("1.2.4").expect("fixture version"),
            &stable
        ));
        assert!(!same_triple(
            &Version::parse("1.3.3").expect("fixture version"),
            &stable
        ));
        assert!(!same_triple(
            &Version::parse("2.2.3").expect("fixture version"),
            &stable
        ));
    }

    #[test]
    fn pre_major_remap_matches_documented_defaults() {
        let policy = PreMajorPolicy::CARGO_COMPATIBLE;
        assert_eq!(policy.remap(Bump::Major), Bump::Minor);
        assert_eq!(policy.remap(Bump::Minor), Bump::Patch);
        assert_eq!(policy.remap(Bump::Patch), Bump::Patch);
    }

    #[test]
    fn default_mapping_matches_section_10_1() {
        let mapping = CommitBumpMapping::default();
        assert_eq!(mapping.bump_for("feat", false), Bump::Minor);
        assert_eq!(mapping.bump_for("fix", false), Bump::Patch);
        assert_eq!(mapping.bump_for("perf", false), Bump::Patch);
        assert_eq!(mapping.bump_for("ci", false), Bump::None);
    }

    #[test]
    fn channel_names_validate() {
        assert!(PrereleaseChannel::new("beta").is_some());
        assert!(PrereleaseChannel::new("alpha-2").is_some());
        assert!(PrereleaseChannel::new("rc.").is_none());
        assert!(PrereleaseChannel::new("-rc").is_none());
        assert!(PrereleaseChannel::new("rc-").is_none());
        assert!(PrereleaseChannel::new("").is_none());
        assert!(PrereleaseChannel::new("1").is_some());
    }

    #[test]
    fn advance_prerelease_counts_existing_tags() {
        let channel = PrereleaseChannel::new("rc").unwrap_or_else(|| unreachable!("rc"));
        let v = |raw: &str| Version::parse(raw).unwrap_or_else(|_| unreachable!("fixture"));
        let existing = vec![v("1.3.0-rc.1"), v("1.3.0-rc.2"), v("1.2.0")];
        assert_eq!(
            advance_prerelease(&v("1.3.0"), &channel, &existing),
            v("1.3.0-rc.3")
        );
        // A new base starts at one; foreign channels and prereleases of
        // other triples never contribute a counter.
        assert_eq!(
            advance_prerelease(&v("1.4.0"), &channel, &existing),
            v("1.4.0-rc.1")
        );
        let beta = PrereleaseChannel::new("beta").unwrap_or_else(|| unreachable!("beta"));
        assert_eq!(
            advance_prerelease(&v("1.3.0"), &beta, &existing),
            v("1.3.0-beta.1")
        );
    }
}
