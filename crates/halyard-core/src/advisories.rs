//! The advisory-database document behind the `[[policy]]` `vuln-scan`
//! gate (M12 step 7, ADR-0074).
//!
//! A local export of the advisory database (RUSTSEC, OSV, an internal
//! feed) is a value the gate reads; parsing and matching stay pure and
//! offline-testable:
//!
//! ```json
//! {
//!   "schema": "halyard-advisories/v1",
//!   "advisories": [
//!     {
//!       "id": "RUSTSEC-2026-0001",
//!       "package": "core",
//!       "affected": [">=0.1.0, <0.2.0"],
//!       "severity": "high"
//!     }
//!   ]
//! }
//! ```
//!
//! `affected` holds semver requirement ranges (the `semver` crate's own
//! grammar, one range per list entry). A version the matcher cannot
//! parse is **not** proven safe: every advisory for that package is
//! treated as affecting it (fail-closed).

use semver::{Version, VersionReq};
use serde::{Deserialize, Serialize};

/// The schema tag this parser reads.
pub const SCHEMA: &str = "halyard-advisories/v1";

/// One advisory row.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Advisory {
    /// The advisory's id (`RUSTSEC-2026-0001`, `GHSA-…`).
    pub id: String,
    /// The package the advisory names.
    pub package: String,
    /// The affected version ranges (semver requirement grammar).
    #[serde(default)]
    pub affected: Vec<String>,
    /// The advisory's severity, when the source carries one.
    #[serde(default)]
    pub severity: Option<String>,
}

/// A parsed advisory document.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdvisoryReport {
    /// The document's schema tag (must be `halyard-advisories/v1` when
    /// present).
    #[serde(default)]
    pub schema: Option<String>,
    /// The advisories, in document order.
    #[serde(default)]
    pub advisories: Vec<Advisory>,
}

/// Parses an advisory document. Fail-closed: a document that is not the
/// documented shape, declares another `schema` tag, or carries an
/// `affected` range the semver grammar cannot read is an error the gate
/// reports.
pub fn parse(text: &str) -> Result<AdvisoryReport, String> {
    let report = serde_json::from_str::<AdvisoryReport>(text)
        .map_err(|error| format!("not a halyard-advisories document: {error}"))?;
    if let Some(schema) = report.schema.as_deref().filter(|s| s.trim() != SCHEMA) {
        return Err(format!(
            "unsupported schema tag {schema:?} (this halyard reads {SCHEMA:?})"
        ));
    }
    for advisory in &report.advisories {
        for range in &advisory.affected {
            VersionReq::parse(range.trim()).map_err(|error| {
                format!(
                    "advisory {}: bad affected range {range:?}: {error}",
                    advisory.id
                )
            })?;
        }
    }
    Ok(report)
}

/// The advisories that affect `package` at `version`: an advisory names
/// the package and one of its ranges matches the version — or, when the
/// version does not parse as semver, every advisory for the package
/// counts (the matcher cannot prove the version safe).
#[must_use]
pub fn affecting<'a>(
    report: &'a AdvisoryReport,
    package: &str,
    version: &str,
) -> Vec<&'a Advisory> {
    let parsed = Version::parse(version.trim()).ok();
    report
        .advisories
        .iter()
        .filter(|advisory| advisory.package.trim() == package)
        .filter(|advisory| match &parsed {
            None => true,
            Some(version) => advisory
                .affected
                .iter()
                .any(|range| VersionReq::parse(range.trim()).is_ok_and(|req| req.matches(version))),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOCUMENT: &str = r#"{
        "schema": "halyard-advisories/v1",
        "advisories": [
            {"id": "RUSTSEC-2026-0001", "package": "core", "affected": [">=0.1.0, <0.2.0"], "severity": "high"},
            {"id": "RUSTSEC-2026-0002", "package": "sdk", "affected": ["<1.0.0", ">=2.0.0, <2.1.0"]}
        ]
    }"#;

    #[test]
    fn a_document_parses_and_bad_input_refuses() {
        let report = parse(DOCUMENT).expect("the document parses");
        assert_eq!(report.advisories.len(), 2);
        assert!(parse("not json").is_err());
        assert!(parse(r#"{"schema":"halyard-advisories/v2","advisories":[]}"#).is_err());
        assert!(
            parse(r#"{"advisories":[{"id":"A","package":"x","affected":["not a range"]}]}"#)
                .is_err(),
            "an unreadable range refuses the document"
        );
        assert_eq!(
            parse(r#"{"advisories":[]}"#)
                .expect("empty parses")
                .advisories
                .len(),
            0
        );
    }

    #[test]
    fn matching_is_semver_and_fails_closed_on_an_unparseable_version() {
        let report = parse(DOCUMENT).expect("parses");
        assert_eq!(
            affecting(&report, "core", "0.1.5")
                .iter()
                .map(|advisory| advisory.id.as_str())
                .collect::<Vec<_>>(),
            vec!["RUSTSEC-2026-0001"]
        );
        assert_eq!(
            affecting(&report, "core", "0.2.0").len(),
            0,
            "the range is exclusive"
        );
        assert_eq!(affecting(&report, "core", "1.0.0").len(), 0);
        assert_eq!(
            affecting(&report, "sdk", "2.0.5").len(),
            1,
            "the second range matches"
        );
        assert_eq!(
            affecting(&report, "other", "0.1.0").len(),
            0,
            "another package"
        );
        assert_eq!(
            affecting(&report, "core", "not-a-version").len(),
            1,
            "an unparseable version is treated as affected"
        );
    }
}
