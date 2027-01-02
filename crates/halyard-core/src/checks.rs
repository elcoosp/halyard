//! The checks-report document behind the `[[policy]]` `required-checks`
//! gate (M12 step 4, ADR-0071).
//!
//! A CI run reports the state of each check it ran; the gate decides
//! whether every check the repository requires succeeded. The report is
//! a value (the CLI reads the file and hands the text in), so parsing
//! and judging stay pure and offline-testable:
//!
//! ```json
//! {
//!   "schema": "halyard-checks/v1",
//!   "checks": [
//!     { "name": "cargo test (ubuntu-latest)", "conclusion": "success" },
//!     { "name": "clippy", "conclusion": "failure" }
//!   ]
//! }
//! ```
//!
//! Only an exact `success` conclusion passes (case-insensitive); every
//! other spelling — `failure`, `pending`, `skipped`, an unknown value —
//! is not a success.

use serde::Deserialize;

/// One reported check.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct CheckResult {
    /// The check's name, as the CI reports it.
    pub name: String,
    /// Its conclusion (`success`, `failure`, `pending`, …).
    #[serde(default)]
    pub conclusion: String,
}

/// A parsed checks report.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct CheckReport {
    /// The document's schema tag (informational; any value parses).
    #[serde(default)]
    pub schema: Option<String>,
    /// The reported checks, in document order.
    #[serde(default)]
    pub checks: Vec<CheckResult>,
}

/// Parses a checks report. Fail-closed: a document that is not the
/// documented shape is an error the gate reports.
pub fn parse(text: &str) -> Result<CheckReport, String> {
    serde_json::from_str::<CheckReport>(text)
        .map_err(|error| format!("not a halyard-checks document: {error}"))
}

/// Whether one conclusion counts as a passing check — only `success`
/// (case-insensitive) does.
#[must_use]
pub fn is_success(conclusion: &str) -> bool {
    conclusion.trim().eq_ignore_ascii_case("success")
}

/// The result the report carries for `name` (`None` when the check did
/// not run).
#[must_use]
pub fn find<'a>(report: &'a CheckReport, name: &str) -> Option<&'a CheckResult> {
    report
        .checks
        .iter()
        .find(|check| check.name.trim() == name.trim())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_report_parses_and_a_bad_document_does_not() {
        let report = parse(
            r#"{"schema":"halyard-checks/v1","checks":[
                {"name":"clippy","conclusion":"success"},
                {"name":"cargo test (ubuntu-latest)","conclusion":"failure"}]}"#,
        )
        .expect("the document parses");
        assert_eq!(report.checks.len(), 2);
        assert_eq!(
            find(&report, "clippy").map(|check| check.conclusion.as_str()),
            Some("success")
        );
        assert!(find(&report, "missing").is_none());
        assert!(parse("not json").is_err());
        assert!(parse(r#"{"checks":[{"name":1}]}"#).is_err());
        assert_eq!(
            parse(r#"{"checks":[]}"#)
                .expect("an empty list parses")
                .checks
                .len(),
            0
        );
    }

    #[test]
    fn only_success_counts_as_a_passing_conclusion() {
        assert!(is_success("success"));
        assert!(is_success("SUCCESS"));
        assert!(is_success(" Success "));
        for other in ["failure", "pending", "skipped", "neutral", ""] {
            assert!(!is_success(other), "{other:?} is not a success");
        }
    }
}
