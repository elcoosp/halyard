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

use serde::{Deserialize, Serialize};

/// One reported check.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckResult {
    /// The check's name, as the CI reports it.
    pub name: String,
    /// Its conclusion (`success`, `failure`, `pending`, …).
    #[serde(default)]
    pub conclusion: String,
}

/// A parsed checks report.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckReport {
    /// The document's schema tag (informational; any value parses).
    #[serde(default)]
    pub schema: Option<String>,
    /// The reported checks, in document order.
    #[serde(default)]
    pub checks: Vec<CheckResult>,
}

/// The schema tag this parser reads.
pub const SCHEMA: &str = "halyard-checks/v1";

impl CheckResult {
    /// One reported check row.
    #[must_use]
    pub fn new(name: &str, conclusion: &str) -> Self {
        Self {
            name: name.to_owned(),
            conclusion: conclusion.to_owned(),
        }
    }
}

/// Renders a `halyard-checks/v1` document for `checks` (the shape the
/// `--checks-file` input reads — a fetch from the forge lands here so
/// the gate still consumes one documented value).
#[must_use]
pub fn render(checks: &[CheckResult]) -> String {
    let report = CheckReport {
        schema: Some(SCHEMA.to_owned()),
        checks: checks.to_vec(),
    };
    serde_json::to_string(&report)
        .unwrap_or_else(|_| format!("{{\"schema\":\"{SCHEMA}\",\"checks\":[]}}"))
}

/// Parses a checks report. Fail-closed: a document that is not the
/// documented shape, or that declares another schema tag, is an error
/// the gate reports.
pub fn parse(text: &str) -> Result<CheckReport, String> {
    let report = serde_json::from_str::<CheckReport>(text)
        .map_err(|error| format!("not a halyard-checks document: {error}"))?;
    if let Some(schema) = report.schema.as_deref().filter(|s| s.trim() != SCHEMA) {
        return Err(format!(
            "unsupported schema tag {schema:?} (this halyard reads {SCHEMA:?})"
        ));
    }
    Ok(report)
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

/// Every row the report carries for `name` (a matrix CI can report one
/// check name more than once).
#[must_use]
pub fn rows_named<'a>(report: &'a CheckReport, name: &str) -> Vec<&'a CheckResult> {
    report
        .checks
        .iter()
        .filter(|check| check.name.trim() == name.trim())
        .collect()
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
        assert!(
            parse(r#"{"schema":"halyard-checks/v2","checks":[]}"#).is_err(),
            "another schema tag refuses"
        );
        assert!(
            parse(r#"{"schema":"halyard-checks/v1","checks":[]}"#).is_ok(),
            "the documented tag parses"
        );
        let rows = parse(
            r#"{"checks":[{"name":"test","conclusion":"success"},
                {"name":"test","conclusion":"failure"}]}"#,
        )
        .expect("parses");
        let rendered = render(&[
            CheckResult::new("test", "success"),
            CheckResult::new("clippy", "failure"),
        ]);
        assert!(
            rendered.contains("\"schema\":\"halyard-checks/v1\""),
            "the rendered document carries the schema tag: {rendered}"
        );
        let reparsed = parse(&rendered).expect("the rendered document parses");
        assert_eq!(reparsed.checks.len(), 2);
        assert_eq!(
            find(&reparsed, "clippy").map(|check| check.conclusion.as_str()),
            Some("failure")
        );
        assert_eq!(
            rows_named(&rows, "test").len(),
            2,
            "both rows of a matrix check are visible"
        );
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
