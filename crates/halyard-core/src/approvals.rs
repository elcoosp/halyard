//! The PR-review document behind the `[[policy]]` `approvals` gate
//! (M12 step 6, ADR-0073).
//!
//! A CI run (or the CLI's forge fetch) reports the pull request's
//! reviews; the gate decides whether every CODEOWNER of a pending
//! release has approved. The report is a value, so parsing and judging
//! stay pure and offline-testable:
//!
//! ```json
//! {
//!   "schema": "halyard-approvals/v1",
//!   "reviews": [
//!     { "author": "@alice", "state": "approved" },
//!     { "author": "@bob", "state": "changes_requested" }
//!   ]
//! }
//! ```
//!
//! Only the `approved` state counts (case-insensitive). A later review
//! by the same author supersedes an earlier one (the forge's own
//! semantics: a `changes_requested` after an `approved` withdraws it).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// The schema tag this parser reads.
pub const SCHEMA: &str = "halyard-approvals/v1";

/// One review the pull request received.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Review {
    /// The reviewer's handle (`@alice`).
    pub author: String,
    /// The review's state (`approved`, `changes_requested`, `commented`).
    #[serde(default)]
    pub state: String,
}

impl Review {
    /// One review row.
    #[must_use]
    pub fn new(author: &str, state: &str) -> Self {
        Self {
            author: author.to_owned(),
            state: state.to_owned(),
        }
    }
}

/// A parsed reviews report.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewReport {
    /// The document's schema tag (must be `halyard-approvals/v1` when
    /// present).
    #[serde(default)]
    pub schema: Option<String>,
    /// The reviews, in the order the document lists them.
    #[serde(default)]
    pub reviews: Vec<Review>,
}

/// Parses a reviews report. Fail-closed: a document that is not the
/// documented shape, or that declares another schema tag, is an error
/// the gate reports.
pub fn parse(text: &str) -> Result<ReviewReport, String> {
    let report = serde_json::from_str::<ReviewReport>(text)
        .map_err(|error| format!("not a halyard-approvals document: {error}"))?;
    if let Some(schema) = report.schema.as_deref().filter(|s| s.trim() != SCHEMA) {
        return Err(format!(
            "unsupported schema tag {schema:?} (this halyard reads {SCHEMA:?})"
        ));
    }
    Ok(report)
}

/// Renders a `halyard-approvals/v1` document for `reviews`.
#[must_use]
pub fn render(reviews: &[Review]) -> String {
    let report = ReviewReport {
        schema: Some(SCHEMA.to_owned()),
        reviews: reviews.to_vec(),
    };
    serde_json::to_string(&report)
        .unwrap_or_else(|_| format!("{{\"schema\":\"{SCHEMA}\",\"reviews\":[]}}"))
}

/// The reviewers whose **latest decisive** review is an approval: a
/// later `changes_requested` or `dismissed` withdraws an earlier
/// approval, while a plain comment (`commented`, `pending`) does not
/// change the reviewer's standing — the forge's own review semantics.
/// Handles are lowered and stripped of a leading `@` so `@Alice` and
/// `alice` name one reviewer.
#[must_use]
pub fn approved_by(report: &ReviewReport) -> std::collections::BTreeSet<String> {
    let mut latest: BTreeMap<String, bool> = BTreeMap::new();
    for review in &report.reviews {
        let state = review.state.trim();
        let decisive = state.eq_ignore_ascii_case("approved")
            || state.eq_ignore_ascii_case("changes_requested")
            || state.eq_ignore_ascii_case("dismissed");
        if !decisive {
            continue;
        }
        let handle = normalize(&review.author);
        latest.insert(handle, state.eq_ignore_ascii_case("approved"));
    }
    latest
        .into_iter()
        .filter(|(_, approved)| *approved)
        .map(|(handle, _)| handle)
        .collect()
}

/// The canonical form of an owner/reviewer handle (`@Alice` → `alice`).
#[must_use]
pub fn normalize(handle: &str) -> String {
    handle.trim().trim_start_matches('@').to_ascii_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_report_parses_and_a_bad_document_does_not() {
        let report = parse(
            r#"{"schema":"halyard-approvals/v1","reviews":[
                {"author":"@alice","state":"approved"},
                {"author":"@bob","state":"changes_requested"}]}"#,
        )
        .expect("the document parses");
        assert_eq!(report.reviews.len(), 2);
        assert!(parse("not json").is_err());
        assert!(parse(r#"{"schema":"halyard-approvals/v2","reviews":[]}"#).is_err());
        assert_eq!(
            parse(r#"{"reviews":[]}"#)
                .expect("no schema parses")
                .reviews
                .len(),
            0
        );
    }

    #[test]
    fn the_latest_review_decides_and_handles_normalize() {
        let report = parse(
            r#"{"reviews":[
                {"author":"@Alice","state":"approved"},
                {"author":"bob","state":"approved"},
                {"author":"@BOB","state":"changes_requested"},
                {"author":"carol","state":"commented"}]}"#,
        )
        .expect("parses");
        let approved = approved_by(&report);
        assert!(
            approved.contains("alice"),
            "case and @ normalize: {approved:?}"
        );
        assert!(
            !approved.contains("bob"),
            "a later changes_requested withdraws the approval: {approved:?}"
        );
        assert!(!approved.contains("carol"), "a comment is not an approval");
        assert_eq!(normalize("@Alice"), "alice");

        let commented_after = parse(
            r#"{"reviews":[
                {"author":"@lead","state":"approved"},
                {"author":"@lead","state":"commented"}]}"#,
        )
        .expect("parses");
        assert!(
            approved_by(&commented_after).contains("lead"),
            "a later comment leaves the approval standing (the forge's own rule)"
        );
        let dismissed = parse(
            r#"{"reviews":[
                {"author":"@lead","state":"approved"},
                {"author":"@lead","state":"dismissed"}]}"#,
        )
        .expect("parses");
        assert!(
            !approved_by(&dismissed).contains("lead"),
            "a dismissal withdraws the approval"
        );
    }

    #[test]
    fn render_round_trips() {
        let rendered = render(&[Review::new("@alice", "approved")]);
        assert!(rendered.contains("\"schema\":\"halyard-approvals/v1\""));
        let reparsed = parse(&rendered).expect("the rendered document parses");
        assert!(
            approved_by(&reparsed).contains("alice"),
            "the rendered document keeps the approval"
        );
    }
}
