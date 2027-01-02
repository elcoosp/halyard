//! Release gates as code (M12 step 1, ADR-0068): the pure evaluation of
//! the configured `[[policy]]` gates over the pending plan.
//!
//! Four declarative gate kinds, each a pure predicate over the plan's
//! releases, the workspace package names and an explicit `now` clock
//! input (§4 — the shell reads the system clock and passes it in, so the
//! engine itself is deterministic given its inputs):
//!
//! - `freeze` — no release may be cut inside the `[start, end)` UTC
//!   window;
//! - `min-bump` — selected packages, when releasing, must convey at
//!   least the `min` bump;
//! - `max-bump` — selected packages must not exceed the `max` bump;
//! - `hold` — selected packages must not release at all.
//!
//! Package selection is the shared [`crate::glob`] matcher over package
//! names (`core`, `halyard-*`). A pattern that matches no workspace
//! package **fails** its gate (fail-closed: a typo'd selector must not
//! silently pass as vacuous). A gate with nothing to judge — a freeze
//! window with no pending release, a bump gate with no matching release
//! — passes and says so in its detail.
//!
//! Time is RFC 3339 UTC (`YYYY-MM-DDTHH:MM:SSZ`), parsed/formatted with
//! plain civil-date arithmetic (no clock or timezone dependency; the
//! grammar is the one the config documents).

use crate::plan::{Bump, PlanRelease};

/// One configured release gate.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct PolicyGate {
    /// Stable gate id (unique in the configuration, printed in reports).
    pub id: String,
    /// The gate's kind and parameters.
    pub kind: GateKind,
}

/// The four gate kinds the engine evaluates.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub enum GateKind {
    /// No release inside `[start, end)` (Unix seconds, UTC).
    Freeze {
        /// Window start (inclusive).
        start: u64,
        /// Window end (exclusive).
        end: u64,
    },
    /// Selected packages, when releasing, must convey at least `min`.
    MinBump {
        /// Package-name globs.
        packages: Vec<String>,
        /// Minimum bump level.
        min: Bump,
    },
    /// Selected packages, when releasing, must not exceed `max`.
    MaxBump {
        /// Package-name globs.
        packages: Vec<String>,
        /// Maximum bump level.
        max: Bump,
    },
    /// Selected packages must not release.
    Hold {
        /// Package-name globs.
        packages: Vec<String>,
    },
    /// A CEL-subset boolean expression over the plan context (M12 step
    /// 2, ADR-0069): `releases`, `packages`, `now`.
    Cel {
        /// The expression text (validated at config resolve).
        expr: String,
    },
    /// Selected pending releases must not hit an advisory at the
    /// version being released (M12 step 7, ADR-0074).
    VulnScan {
        /// Package-name globs.
        packages: Vec<String>,
    },
    /// Every CODEOWNER of a selected pending release must have approved
    /// the pull request (M12 step 6, ADR-0073).
    Approvals {
        /// Package-name globs.
        packages: Vec<String>,
    },
    /// Every named check must have a `success` conclusion in the
    /// checks report (M12 step 4, ADR-0071).
    RequiredChecks {
        /// The required check names.
        checks: Vec<String>,
    },
    /// Every selected pending release's manifest path must be owned by
    /// a CODEOWNERS rule (M12 step 3, ADR-0070).
    Codeowners {
        /// Package-name globs.
        packages: Vec<String>,
        /// The CODEOWNERS path the config names (default: the repo's
        /// documented lookup order, resolved by the caller).
        file: Option<String>,
    },
}

impl GateKind {
    /// The stable kind name the report prints.
    pub fn name(&self) -> &'static str {
        match self {
            Self::Freeze { .. } => "freeze",
            Self::MinBump { .. } => "min-bump",
            Self::MaxBump { .. } => "max-bump",
            Self::Hold { .. } => "hold",
            Self::Cel { .. } => "cel",
            Self::Codeowners { .. } => "codeowners",
            Self::RequiredChecks { .. } => "required-checks",
            Self::Approvals { .. } => "approvals",
            Self::VulnScan { .. } => "vuln-scan",
        }
    }

    /// The package globs the gate selects by (`None` for `freeze`,
    /// which is workspace-wide).
    fn packages(&self) -> Option<&[String]> {
        match self {
            Self::Freeze { .. } | Self::Cel { .. } | Self::RequiredChecks { .. } => None,
            Self::MinBump { packages, .. }
            | Self::MaxBump { packages, .. }
            | Self::Hold { packages }
            | Self::Codeowners { packages, .. }
            | Self::Approvals { packages }
            | Self::VulnScan { packages } => Some(packages),
        }
    }
}

/// One gate's verdict.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GateVerdict {
    /// The configured gate id.
    pub id: String,
    /// The kind name (`freeze`, `min-bump`, `max-bump`, `hold`).
    pub kind: &'static str,
    /// Whether the gate passes.
    pub passed: bool,
    /// The packages the verdict is about (the failing release rows on a
    /// failure; empty when the gate passed without a subject).
    pub subjects: Vec<String>,
    /// One deterministic sentence for the report.
    pub detail: String,
}

/// The whole evaluation: one verdict per configured gate plus the
/// aggregate.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PolicyReport {
    /// The clock input the evaluation used (Unix seconds, UTC).
    pub now_unix: u64,
    /// Verdicts in configuration order.
    pub gates: Vec<GateVerdict>,
    /// True when every gate passed (`true` for an empty configuration —
    /// nothing configured gates nothing).
    pub passed: bool,
}

/// Everything a gate evaluation reads — all values, no I/O: the
/// workspace package names (`workspace_packages`, for fail-closed
/// selector validation), the repo-relative manifest path of each
/// package (`package_manifests`, the `codeowners` gate's subject), the
/// pending plan's `releases`, the repository's CODEOWNERS text (when it
/// has one) and the clock input `now_unix`.
#[derive(Clone, Copy, Debug)]
pub struct PolicyInputs<'a> {
    /// Workspace package names.
    pub workspace_packages: &'a [&'a str],
    /// `(package name, repo-relative manifest path)` rows.
    pub package_manifests: &'a [(&'a str, &'a str)],
    /// The pending releases.
    pub releases: &'a [PlanRelease],
    /// The CODEOWNERS document text, when the repository carries one.
    pub codeowners: Option<&'a str>,
    /// The checks report text (`halyard-checks/v1`), when one was given.
    pub checks: Option<&'a str>,
    /// The PR-review report text (`halyard-approvals/v1`), when one was
    /// given.
    pub approvals: Option<&'a str>,
    /// The advisory-database text (`halyard-advisories/v1`), when one
    /// was given.
    pub advisories: Option<&'a str>,
    /// The clock input (Unix seconds, UTC).
    pub now_unix: u64,
}

/// Evaluates `gates` over the plan's `releases`, the workspace's
/// `workspace_packages` (for fail-closed selector validation) at
/// `now_unix` — the selector/freeze/bump/cel view, without a CODEOWNERS
/// document.
///
/// The config layer (`halyard-config`) is what keeps a gate
/// well-formed (`start < end`, non-empty selectors, non-vacuous bump
/// bounds); a hand-built gate that breaks those invariants fails
/// closed here rather than passing vacuously.
#[must_use]
pub fn evaluate(
    gates: &[PolicyGate],
    workspace_packages: &[&str],
    releases: &[PlanRelease],
    now_unix: u64,
) -> PolicyReport {
    evaluate_with(
        gates,
        &PolicyInputs {
            workspace_packages,
            package_manifests: &[],
            releases,
            codeowners: None,
            checks: None,
            approvals: None,
            advisories: None,
            now_unix,
        },
    )
}

/// Evaluates `gates` over every input the gates can read.
#[must_use]
pub fn evaluate_with(gates: &[PolicyGate], inputs: &PolicyInputs<'_>) -> PolicyReport {
    let verdicts: Vec<GateVerdict> = gates
        .iter()
        .map(|gate| evaluate_one(gate, inputs))
        .collect();
    PolicyReport {
        now_unix: inputs.now_unix,
        passed: verdicts.iter().all(|verdict| verdict.passed),
        gates: verdicts,
    }
}

/// Evaluates one gate.
fn evaluate_one(gate: &PolicyGate, inputs: &PolicyInputs<'_>) -> GateVerdict {
    let (passed, subjects, detail) = match &gate.kind {
        GateKind::Freeze { start, end } => {
            freeze_verdict(*start, *end, inputs.releases, inputs.now_unix)
        }
        GateKind::Cel { expr } => cel_verdict(expr, inputs),
        GateKind::RequiredChecks { checks } => checks_verdict(checks, inputs),
        GateKind::Approvals { packages } => approvals_verdict(packages, inputs),
        GateKind::VulnScan { packages } => vuln_scan_verdict(packages, inputs),
        GateKind::Codeowners { packages, file } => {
            codeowners_verdict(packages, file.as_deref(), inputs)
        }
        _ => selection_verdict(gate, inputs),
    };
    GateVerdict {
        id: gate.id.clone(),
        kind: gate.kind.name(),
        passed,
        subjects,
        detail,
    }
}

/// The `freeze` verdict: the half-open `[start, end)` window blocks any
/// pending release; with nothing pending the gate passes.
fn freeze_verdict(
    start: u64,
    end: u64,
    releases: &[PlanRelease],
    now_unix: u64,
) -> (bool, Vec<String>, String) {
    if start >= end {
        return (
            false,
            Vec::new(),
            "the freeze window is empty or inverted (`start` must be before `end`)".to_owned(),
        );
    }
    if releases.is_empty() {
        return (true, Vec::new(), "no pending release to freeze".to_owned());
    }
    if now_unix >= start && now_unix < end {
        let mut subjects: Vec<String> = releases.iter().map(|r| r.package.clone()).collect();
        subjects.sort_unstable();
        return (
            false,
            subjects,
            format!(
                "freeze window {} .. {} is active; {} pending release(s) blocked",
                format_rfc3339_utc(start),
                format_rfc3339_utc(end),
                releases.len()
            ),
        );
    }
    let detail = if now_unix < start {
        format!("the freeze window opens {}", format_rfc3339_utc(start))
    } else {
        format!("the freeze window ended {}", format_rfc3339_utc(end))
    };
    (true, Vec::new(), detail)
}

/// The `cel` gate: a boolean expression over the plan context.
/// Fail-closed: a non-boolean result, a syntax error or an evaluation
/// error fails the gate with the reason in the detail.
fn cel_verdict(expr: &str, inputs: &PolicyInputs<'_>) -> (bool, Vec<String>, String) {
    let context = cel_context(inputs.workspace_packages, inputs.releases, inputs.now_unix);
    match crate::cel::evaluate(expr, &context) {
        Ok(crate::cel::Value::Bool(true)) => (
            true,
            Vec::new(),
            format!("expression `{expr}` evaluated true"),
        ),
        Ok(crate::cel::Value::Bool(false)) => (
            false,
            Vec::new(),
            format!("expression `{expr}` evaluated false"),
        ),
        Ok(other) => (
            false,
            Vec::new(),
            format!("expression `{expr}` is not a boolean (got {other:?})"),
        ),
        Err(error) => (
            false,
            Vec::new(),
            format!("expression `{expr}` failed to evaluate: {error}"),
        ),
    }
}

/// The variable map a `cel` gate reads: the clock input (`now`), the
/// workspace package names (`packages`) and the pending releases
/// (`releases`: `package`, `from`, `to`, `bump`, `bump_level`).
fn cel_context(
    workspace_packages: &[&str],
    releases: &[PlanRelease],
    now_unix: u64,
) -> std::collections::BTreeMap<String, crate::cel::Value> {
    use crate::cel::Value;
    let mut context = std::collections::BTreeMap::new();
    context.insert(
        "now".to_owned(),
        Value::Int(i64::try_from(now_unix).unwrap_or(i64::MAX)),
    );
    context.insert(
        "packages".to_owned(),
        Value::List(
            workspace_packages
                .iter()
                .map(|name| Value::Str((*name).to_owned()))
                .collect(),
        ),
    );
    let rows: Vec<Value> = releases
        .iter()
        .map(|release| {
            let mut row = std::collections::BTreeMap::new();
            row.insert("package".to_owned(), Value::Str(release.package.clone()));
            row.insert("from".to_owned(), Value::Str(release.from.clone()));
            row.insert("to".to_owned(), Value::Str(release.to.clone()));
            row.insert(
                "bump".to_owned(),
                Value::Str(bump_name(release.bump).to_owned()),
            );
            row.insert(
                "bump_level".to_owned(),
                Value::Int(match release.bump {
                    Bump::None => 0,
                    Bump::Patch => 1,
                    Bump::Minor => 2,
                    Bump::Major => 3,
                }),
            );
            Value::Map(row)
        })
        .collect();
    context.insert("releases".to_owned(), Value::List(rows));
    context
}

/// The selector gates (`min-bump`, `max-bump`, `hold`): validate every
/// pattern against the workspace fail-closed, then judge the selected
/// releases.
fn selection_verdict(gate: &PolicyGate, inputs: &PolicyInputs<'_>) -> (bool, Vec<String>, String) {
    let Some(patterns) = gate.kind.packages() else {
        return (true, Vec::new(), "no condition".to_owned());
    };
    if patterns.is_empty() {
        return (
            false,
            Vec::new(),
            "the gate selects no package (an empty `packages` list can never pass)".to_owned(),
        );
    }
    if let Some(unmatched) = unmatched_pattern(patterns, inputs.workspace_packages) {
        return (
            false,
            Vec::new(),
            format!("package pattern {unmatched:?} matches no workspace package"),
        );
    }
    let selected = selected_releases(patterns, inputs.releases);
    match &gate.kind {
        GateKind::MinBump { min, .. } => bump_verdict(&selected, *min, &BumpOrder::AtLeast),
        GateKind::MaxBump { max, .. } => bump_verdict(&selected, *max, &BumpOrder::AtMost),
        GateKind::Hold { .. } => {
            if selected.is_empty() {
                return (true, Vec::new(), "no held package is releasing".to_owned());
            }
            let mut subjects: Vec<String> = selected
                .iter()
                .map(|release| release.package.clone())
                .collect();
            subjects.sort_unstable();
            let detail = format!(
                "{} held package(s) pending release: {}",
                selected.len(),
                join_names(&selected)
            );
            (false, subjects, detail)
        }
        GateKind::Freeze { .. }
        | GateKind::Cel { .. }
        | GateKind::Codeowners { .. }
        | GateKind::RequiredChecks { .. }
        | GateKind::Approvals { .. }
        | GateKind::VulnScan { .. } => (true, Vec::new(), "no condition".to_owned()),
    }
}

/// Which side of `bound` a release may stray to.
enum BumpOrder {
    /// `min-bump`: releases at or above the bound pass; below fails.
    AtLeast,
    /// `max-bump`: releases at or below the bound pass; above fails.
    AtMost,
}

/// The fail-closed selector check every pattern-selecting gate runs:
/// the first pattern matching no workspace package (`None` when every
/// pattern selects something).
fn unmatched_pattern<'a>(
    patterns: &'a [String],
    workspace_packages: &[&str],
) -> Option<&'a String> {
    if patterns.is_empty() {
        return None;
    }
    patterns.iter().find(|pattern| {
        !workspace_packages
            .iter()
            .any(|name| crate::glob::matches_name(pattern, name))
    })
}

/// The selector gate's selected pending releases, in plan order.
fn selected_releases<'a>(patterns: &[String], releases: &'a [PlanRelease]) -> Vec<&'a PlanRelease> {
    releases
        .iter()
        .filter(|release| {
            patterns
                .iter()
                .any(|pattern| crate::glob::matches_name(pattern, &release.package))
        })
        .collect()
}

/// The `required-checks` gate: every named check must be present in the
/// checks report with a `success` conclusion. No report, an unparseable
/// report, a missing check and a non-success conclusion all fail closed.
fn checks_verdict(required: &[String], inputs: &PolicyInputs<'_>) -> (bool, Vec<String>, String) {
    if required.is_empty() {
        return (
            false,
            Vec::new(),
            "the gate requires no check (an empty `checks` list can never pass)".to_owned(),
        );
    }
    if inputs.releases.is_empty() {
        return (true, Vec::new(), "no pending release to gate".to_owned());
    }
    let Some(text) = inputs.checks else {
        return (
            false,
            Vec::new(),
            "no checks report was given — pass one with `--checks-file <PATH>`".to_owned(),
        );
    };
    let report = match crate::checks::parse(text) {
        Ok(report) => report,
        Err(reason) => {
            return (
                false,
                Vec::new(),
                format!("the checks report does not parse: {reason}"),
            );
        }
    };
    let mut failed: Vec<String> = Vec::new();
    let mut subjects: Vec<String> = Vec::new();
    for name in required {
        let rows = crate::checks::rows_named(&report, name);
        if rows.is_empty() {
            failed.push(format!("{name} (missing)"));
            subjects.push(name.clone());
            continue;
        }
        // Every row named `name` must be a success: a matrix CI can
        // report one check name several times and one failing run is
        // enough to block.
        if let Some(bad) = rows
            .iter()
            .find(|check| !crate::checks::is_success(&check.conclusion))
        {
            failed.push(format!("{name} ({})", bad.conclusion.trim()));
            subjects.push(name.clone());
        }
    }
    if failed.is_empty() {
        return (
            true,
            Vec::new(),
            format!("{} required check(s) succeeded", required.len()),
        );
    }
    subjects.sort_unstable();
    (
        false,
        subjects,
        format!(
            "{} required check(s) did not succeed: {}",
            failed.len(),
            failed.join(", ")
        ),
    )
}

/// The `vuln-scan` gate: no selected pending release may hit an
/// advisory at the version being released. No advisory data, an
/// unreadable document or any hit fails closed.
fn vuln_scan_verdict(
    patterns: &[String],
    inputs: &PolicyInputs<'_>,
) -> (bool, Vec<String>, String) {
    if patterns.is_empty() {
        return (
            false,
            Vec::new(),
            "the gate selects no package (an empty `packages` list can never pass)".to_owned(),
        );
    }
    if let Some(unmatched) = unmatched_pattern(patterns, inputs.workspace_packages) {
        return (
            false,
            Vec::new(),
            format!("package pattern {unmatched:?} matches no workspace package"),
        );
    }
    let selected = selected_releases(patterns, inputs.releases);
    if selected.is_empty() {
        return (
            true,
            Vec::new(),
            "no selected package is releasing".to_owned(),
        );
    }
    let Some(text) = inputs.advisories else {
        return (
            false,
            Vec::new(),
            "no advisory data was given — pass an export with `--advisories-file <PATH>` \
             (an unscanned release is not a clean release)"
                .to_owned(),
        );
    };
    let report = match crate::advisories::parse(text) {
        Ok(report) => report,
        Err(reason) => {
            return (
                false,
                Vec::new(),
                format!("the advisory document does not parse: {reason}"),
            );
        }
    };
    let mut hits: Vec<String> = Vec::new();
    let mut subjects: Vec<String> = Vec::new();
    for release in &selected {
        for advisory in crate::advisories::affecting(&report, &release.package, &release.to) {
            hits.push(format!(
                "{} {} affected by {}",
                release.package, release.to, advisory.id
            ));
            subjects.push(release.package.clone());
        }
    }
    if hits.is_empty() {
        return (
            true,
            Vec::new(),
            format!(
                "{} pending release(s) checked against the advisory data",
                selected.len()
            ),
        );
    }
    subjects.sort_unstable();
    subjects.dedup();
    (
        false,
        subjects,
        format!("{} advisory hit(s): {}", hits.len(), hits.join(", ")),
    )
}

/// The `approvals` gate: every CODEOWNER of each selected pending
/// release's manifest must have approved the pull request (the forge's
/// "require review from Code Owners" rule). No review report, no
/// CODEOWNERS document, an unowned path, a missing approval or a team
/// owner (whose membership cannot be resolved offline) all fail closed.
fn approvals_verdict(
    patterns: &[String],
    inputs: &PolicyInputs<'_>,
) -> (bool, Vec<String>, String) {
    if patterns.is_empty() {
        return (
            false,
            Vec::new(),
            "the gate selects no package (an empty `packages` list can never pass)".to_owned(),
        );
    }
    if let Some(unmatched) = unmatched_pattern(patterns, inputs.workspace_packages) {
        return (
            false,
            Vec::new(),
            format!("package pattern {unmatched:?} matches no workspace package"),
        );
    }
    let selected = selected_releases(patterns, inputs.releases);
    if selected.is_empty() {
        return (
            true,
            Vec::new(),
            "no selected package is releasing".to_owned(),
        );
    }
    let Some(text) = inputs.approvals else {
        return (
            false,
            Vec::new(),
            "no review report was given — pass one with `--approvals-from-forge`".to_owned(),
        );
    };
    let report = match crate::approvals::parse(text) {
        Ok(report) => report,
        Err(reason) => {
            return (
                false,
                Vec::new(),
                format!("the review report does not parse: {reason}"),
            );
        }
    };
    let Some(owners_text) = inputs.codeowners else {
        return (
            false,
            Vec::new(),
            "no CODEOWNERS document is readable — the approvals gate cannot tell who must \
             approve"
                .to_owned(),
        );
    };
    let rules = match crate::codeowners::parse(owners_text) {
        Ok(rules) => rules,
        Err(reason) => {
            return (
                false,
                Vec::new(),
                format!("the CODEOWNERS document does not parse: {reason}"),
            );
        }
    };
    let approved = crate::approvals::approved_by(&report);
    let mut failures: Vec<String> = Vec::new();
    let mut subjects: Vec<String> = Vec::new();
    for release in &selected {
        let mut missing = missing_approvals(&rules, inputs, &approved, &release.package);
        if !missing.is_empty() {
            subjects.push(release.package.clone());
            failures.append(&mut missing);
        }
    }
    if failures.is_empty() {
        return (
            true,
            Vec::new(),
            format!(
                "{} pending release path(s) approved by their CODEOWNER",
                selected.len()
            ),
        );
    }
    subjects.sort_unstable();
    subjects.dedup();
    (
        false,
        subjects,
        format!(
            "{} approval(s) missing: {}",
            failures.len(),
            failures.join(", ")
        ),
    )
}

/// The approval failures for one releasing package: its manifest's
/// CODEOWNERS rule, each owner's approval (a team owner cannot be
/// resolved from the review list — fail closed), and the no-manifest /
/// unowned paths.
fn missing_approvals(
    rules: &[crate::codeowners::Rule],
    inputs: &PolicyInputs<'_>,
    approved: &std::collections::BTreeSet<String>,
    package: &str,
) -> Vec<String> {
    let manifest = inputs
        .package_manifests
        .iter()
        .find(|(name, _)| *name == package)
        .map(|(_, path)| *path);
    let Some(manifest) = manifest else {
        return vec![format!("{package} (no manifest path)")];
    };
    let Some(rule) = crate::codeowners::owner_of(rules, manifest) else {
        return vec![format!("{package} ({manifest}) has no CODEOWNER")];
    };
    let mut failures = Vec::new();
    for owner in &rule.owners {
        if owner.trim_start_matches('@').contains('/') {
            failures.push(format!(
                "{package}: team owner {owner} cannot be verified from the review list"
            ));
            continue;
        }
        if !approved.contains(&crate::approvals::normalize(owner)) {
            failures.push(format!("{package}: {owner} has not approved"));
        }
    }
    failures
}

/// The `codeowners` gate: every selected pending release's manifest
/// path must resolve to a CODEOWNERS rule (last match wins). Missing
/// document, unparseable document, an unowned path or an unknown
/// manifest path all fail closed.
fn codeowners_verdict(
    patterns: &[String],
    file: Option<&str>,
    inputs: &PolicyInputs<'_>,
) -> (bool, Vec<String>, String) {
    if patterns.is_empty() {
        return (
            false,
            Vec::new(),
            "the gate selects no package (an empty `packages` list can never pass)".to_owned(),
        );
    }
    if let Some(unmatched) = unmatched_pattern(patterns, inputs.workspace_packages) {
        return (
            false,
            Vec::new(),
            format!("package pattern {unmatched:?} matches no workspace package"),
        );
    }
    let selected = selected_releases(patterns, inputs.releases);
    if selected.is_empty() {
        return (
            true,
            Vec::new(),
            "no selected package is releasing".to_owned(),
        );
    }
    let Some(text) = inputs.codeowners else {
        let expected = file.map_or_else(
            || "the documented lookup (.github/CODEOWNERS, CODEOWNERS, docs/CODEOWNERS)".to_owned(),
            |path| format!("`{path}`"),
        );
        return (
            false,
            Vec::new(),
            format!("no CODEOWNERS document was read — expected {expected}"),
        );
    };
    let rules = match crate::codeowners::parse(text) {
        Ok(rules) => rules,
        Err(reason) => {
            return (
                false,
                Vec::new(),
                format!("the CODEOWNERS document does not parse: {reason}"),
            );
        }
    };
    let mut unowned: Vec<String> = Vec::new();
    let mut subjects: Vec<String> = Vec::new();
    for release in &selected {
        let manifest = inputs
            .package_manifests
            .iter()
            .find(|(name, _)| *name == release.package)
            .map(|(_, path)| *path);
        let Some(manifest) = manifest else {
            unowned.push(format!("{} (no manifest path)", release.package));
            subjects.push(release.package.clone());
            continue;
        };
        if crate::codeowners::owner_of(&rules, manifest).is_none() {
            unowned.push(format!("{} ({manifest})", release.package));
            subjects.push(release.package.clone());
        }
    }
    if unowned.is_empty() {
        return (
            true,
            Vec::new(),
            format!(
                "{} pending release path(s) carry a CODEOWNER",
                selected.len()
            ),
        );
    }
    subjects.sort_unstable();
    (
        false,
        subjects,
        format!(
            "{} pending release path(s) have no CODEOWNER: {}",
            unowned.len(),
            unowned.join(", ")
        ),
    )
}

/// The `min-bump` / `max-bump` verdict over the selected releases.
fn bump_verdict(
    selected: &[&PlanRelease],
    bound: Bump,
    order: &BumpOrder,
) -> (bool, Vec<String>, String) {
    let offending: Vec<&PlanRelease> = match order {
        BumpOrder::AtLeast => selected
            .iter()
            .copied()
            .filter(|release| release.bump < bound)
            .collect(),
        BumpOrder::AtMost => selected
            .iter()
            .copied()
            .filter(|release| release.bump > bound)
            .collect(),
    };
    let (word, side) = match order {
        BumpOrder::AtLeast => ("below", "at or above"),
        BumpOrder::AtMost => ("above", "at or below"),
    };
    if offending.is_empty() {
        let detail = if selected.is_empty() {
            "no selected package is releasing".to_owned()
        } else {
            format!(
                "{} selected release(s) {side} {}",
                selected.len(),
                bump_name(bound)
            )
        };
        return (true, Vec::new(), detail);
    }
    let mut subjects: Vec<String> = offending
        .iter()
        .map(|release| release.package.clone())
        .collect();
    subjects.sort_unstable();
    let detail = format!(
        "{} release(s) {word} {}: {}",
        offending.len(),
        bump_name(bound),
        join_names(&offending)
    );
    (false, subjects, detail)
}

/// `a, b, c` (deterministic release order, capped for readability).
fn join_names(releases: &[&PlanRelease]) -> String {
    let mut names: Vec<&str> = releases.iter().map(|r| r.package.as_str()).collect();
    names.sort_unstable();
    if names.len() > 8 {
        let first: Vec<&str> = names.iter().take(8).copied().collect();
        format!("{} (+{} more)", first.join(", "), names.len() - 8)
    } else {
        names.join(", ")
    }
}

/// The wire name of a bump level (`none` / `patch` / `minor` / `major`).
fn bump_name(bump: Bump) -> &'static str {
    match bump {
        Bump::None => "none",
        Bump::Patch => "patch",
        Bump::Minor => "minor",
        Bump::Major => "major",
    }
}

/// Parses the documented RFC 3339 UTC grammar
/// (`YYYY-MM-DDTHH:MM:SSZ`, year 1970–9999) into Unix seconds.
#[must_use]
pub fn parse_rfc3339_utc(text: &str) -> Option<u64> {
    let bytes = text.as_bytes();
    if bytes.len() != 20 {
        return None;
    }
    let separator = |index: usize, byte: u8| bytes.get(index) == Some(&byte);
    if !(separator(4, b'-')
        && separator(7, b'-')
        && separator(10, b'T')
        && separator(13, b':')
        && separator(16, b':')
        && separator(19, b'Z'))
    {
        return None;
    }
    let num = |range: std::ops::Range<usize>| -> Option<i64> {
        let part = text.get(range)?;
        if !part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        part.parse::<i64>().ok()
    };
    let year = num(0..4)?;
    let month = num(5..7)?;
    let day = num(8..10)?;
    let hour = num(11..13)?;
    let minute = num(14..16)?;
    let second = num(17..19)?;
    if year < 1970
        || !(1..=12).contains(&month)
        || day < 1
        || day > days_in_month(year, month)
        || hour > 23
        || minute > 59
        || second > 59
    {
        return None;
    }
    let days = days_from_civil(year, month, day);
    let seconds = days * 86_400 + hour * 3_600 + minute * 60 + second;
    u64::try_from(seconds).ok()
}

/// Formats Unix seconds as the RFC 3339 UTC spelling (`YYYY-MM-DDTHH:MM:SSZ`).
#[must_use]
pub fn format_rfc3339_utc(unix: u64) -> String {
    let days = i64::try_from(unix / 86_400).unwrap_or(i64::MAX);
    let rem = unix % 86_400;
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rem / 3_600,
        (rem % 3_600) / 60,
        rem % 60
    )
}

/// Days since 1970-01-01 for a civil date (Howard Hinnant's algorithm).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let yoe = year - era * 400;
    let shifted_month = if month > 2 { month - 3 } else { month + 9 };
    let doy = (153 * shifted_month + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Civil date for days since 1970-01-01 (the inverse of
/// [`days_from_civil`]).
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (if month <= 2 { y + 1 } else { y }, month, day)
}

/// Days in `month` of `year` (Gregorian leap rule).
fn days_in_month(year: i64, month: i64) -> i64 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 {
                29
            } else {
                28
            }
        }
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc3339_round_trips_the_documented_grammar() {
        assert_eq!(parse_rfc3339_utc("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(
            parse_rfc3339_utc("2027-01-01T00:00:00Z"),
            Some(1_798_761_600)
        );
        assert_eq!(
            parse_rfc3339_utc("2024-02-29T12:34:56Z"),
            Some(1_709_210_096)
        );
        assert_eq!(format_rfc3339_utc(1_798_761_600), "2027-01-01T00:00:00Z");
        assert_eq!(format_rfc3339_utc(1_709_210_096), "2024-02-29T12:34:56Z");
        for text in [
            "2027-01-01",
            "2027-01-01 00:00:00Z",
            "2027-13-01T00:00:00Z",
            "2027-02-29T00:00:00Z",
            "2027-04-31T00:00:00Z",
            "2100-02-29T00:00:00Z",
            "2027-01-01T24:00:00Z",
            "2027-01-01T00:00:00+00:00",
            "not a date",
        ] {
            assert_eq!(parse_rfc3339_utc(text), None, "{text}");
        }
    }

    #[test]
    fn freeze_window_is_half_open_and_only_blocks_pending_releases() {
        let gate = PolicyGate {
            id: "winter".to_owned(),
            kind: GateKind::Freeze {
                start: 100,
                end: 200,
            },
        };
        let release = |package: &str, bump: Bump| PlanRelease {
            package: package.to_owned(),
            ecosystem: "cargo".to_owned(),
            from: "0.1.0".to_owned(),
            to: "0.2.0".to_owned(),
            bump,
            tag: format!("{package}-v0.2.0"),
            reasons: Vec::new(),
            changelog: None,
            publish: None,
        };
        assert!(evaluate(std::slice::from_ref(&gate), &[], &[], 150).passed);
        assert!(
            evaluate(
                std::slice::from_ref(&gate),
                &[],
                &[release("core", Bump::Minor)],
                99
            )
            .passed
        );
        assert!(
            !evaluate(
                std::slice::from_ref(&gate),
                &[],
                &[release("core", Bump::Minor)],
                100
            )
            .passed
        );
        assert!(
            !evaluate(
                std::slice::from_ref(&gate),
                &[],
                &[release("core", Bump::Minor)],
                199
            )
            .passed
        );
        assert!(evaluate(&[gate], &[], &[release("core", Bump::Minor)], 200).passed);
    }

    #[test]
    fn bump_gates_select_by_glob_and_fail_closed_on_unmatched_patterns() {
        let release = |package: &str, bump: Bump| PlanRelease {
            package: package.to_owned(),
            ecosystem: "cargo".to_owned(),
            from: "0.1.0".to_owned(),
            to: "0.2.0".to_owned(),
            bump,
            tag: format!("{package}-v0.2.0"),
            reasons: Vec::new(),
            changelog: None,
            publish: None,
        };
        let min_gate = PolicyGate {
            id: "core-minor".to_owned(),
            kind: GateKind::MinBump {
                packages: vec!["core*".to_owned()],
                min: Bump::Minor,
            },
        };
        let names = ["core", "core-utils", "app"];
        let ok = evaluate(
            std::slice::from_ref(&min_gate),
            &names,
            &[release("core", Bump::Minor), release("app", Bump::Patch)],
            0,
        );
        assert!(ok.passed, "{ok:?}");
        let blocked = evaluate(
            std::slice::from_ref(&min_gate),
            &names,
            &[release("core-utils", Bump::Patch)],
            0,
        );
        assert!(!blocked.passed);
        assert_eq!(
            blocked.gates.first().map(|g| g.subjects.clone()),
            Some(vec!["core-utils".to_owned()])
        );
        assert!(
            blocked
                .gates
                .first()
                .is_some_and(|g| g.detail.contains("below minor"))
        );
        let typo_gate = PolicyGate {
            id: "typo".to_owned(),
            kind: GateKind::Hold {
                packages: vec!["nope-*".to_owned()],
            },
        };
        let typo = evaluate(&[typo_gate], &names, &[], 0);
        assert!(
            !typo.passed,
            "a selector matching no workspace package fails"
        );
        assert!(
            typo.gates
                .first()
                .is_some_and(|g| g.detail.contains("matches no workspace package"))
        );
    }

    #[test]
    fn hold_blocks_only_selected_releases_and_max_bump_caps() {
        let release = |package: &str, bump: Bump| PlanRelease {
            package: package.to_owned(),
            ecosystem: "cargo".to_owned(),
            from: "0.1.0".to_owned(),
            to: "0.2.0".to_owned(),
            bump,
            tag: format!("{package}-v0.2.0"),
            reasons: Vec::new(),
            changelog: None,
            publish: None,
        };
        let gates = [
            PolicyGate {
                id: "hold-app".to_owned(),
                kind: GateKind::Hold {
                    packages: vec!["app".to_owned()],
                },
            },
            PolicyGate {
                id: "no-major".to_owned(),
                kind: GateKind::MaxBump {
                    packages: vec!["*".to_owned()],
                    max: Bump::Minor,
                },
            },
        ];
        let names = ["core", "app"];
        let pass = evaluate(&gates, &names, &[release("core", Bump::Minor)], 0);
        assert!(pass.passed, "{pass:?}");
        let fail = evaluate(&gates, &names, &[release("app", Bump::Major)], 0);
        assert!(!fail.passed);
        assert_eq!(fail.gates.len(), 2);
        assert!(fail.gates.iter().all(|gate| !gate.passed));
        assert_eq!(
            fail.gates.get(1).map(|g| g.subjects.clone()),
            Some(vec!["app".to_owned()]),
            "both gates name the offending package"
        );
    }

    #[test]
    fn an_empty_configuration_is_an_honest_pass() {
        let report = evaluate(&[], &["core"], &[], 0);
        assert!(report.passed);
        assert_eq!(report.gates.len(), 0);
    }

    #[test]
    fn a_star_selector_matches_scoped_names() {
        let gate = PolicyGate {
            id: "no-hold".to_owned(),
            kind: GateKind::Hold {
                packages: vec!["*".to_owned()],
            },
        };
        let release = PlanRelease {
            package: "@scope/alpha".to_owned(),
            ecosystem: "npm".to_owned(),
            from: "0.1.0".to_owned(),
            to: "0.1.1".to_owned(),
            bump: Bump::Patch,
            tag: "@scope/alpha@0.1.1".to_owned(),
            reasons: Vec::new(),
            changelog: None,
            publish: None,
        };
        let report = evaluate(&[gate], &["@scope/alpha"], &[release], 0);
        assert!(
            !report.passed,
            "`*` selects a scoped npm name (a name is not a path): {report:?}"
        );
    }

    #[test]
    fn a_malformed_gate_fails_closed() {
        let inverted = PolicyGate {
            id: "inverted".to_owned(),
            kind: GateKind::Freeze {
                start: 200,
                end: 100,
            },
        };
        let release = PlanRelease {
            package: "core".to_owned(),
            ecosystem: "cargo".to_owned(),
            from: "0.1.0".to_owned(),
            to: "0.2.0".to_owned(),
            bump: Bump::Minor,
            tag: "core-v0.2.0".to_owned(),
            reasons: Vec::new(),
            changelog: None,
            publish: None,
        };
        let report = evaluate(&[inverted], &["core"], std::slice::from_ref(&release), 150);
        assert!(!report.passed, "an inverted freeze window fails closed");
        let empty_hold = PolicyGate {
            id: "empty".to_owned(),
            kind: GateKind::Hold {
                packages: Vec::new(),
            },
        };
        let report = evaluate(&[empty_hold], &["core"], &[release], 0);
        assert!(!report.passed, "a selector-less hold gate fails closed");
    }

    #[test]
    fn a_cel_gate_evaluates_the_plan_context_and_fails_closed() {
        let release = |package: &str, bump: Bump| PlanRelease {
            package: package.to_owned(),
            ecosystem: "cargo".to_owned(),
            from: "1.0.0".to_owned(),
            to: "2.0.0".to_owned(),
            bump,
            tag: format!("{package}-v2.0.0"),
            reasons: Vec::new(),
            changelog: None,
            publish: None,
        };
        let gate = |expr: &str| PolicyGate {
            id: "custom".to_owned(),
            kind: GateKind::Cel {
                expr: expr.to_owned(),
            },
        };
        let releases = [release("core", Bump::Minor), release("app", Bump::Patch)];
        let names = ["core", "app"];
        assert!(
            evaluate(
                &[gate("releases.exists(r, r.bump == \"minor\")")],
                &names,
                &releases,
                0
            )
            .passed
        );
        assert!(
            !evaluate(
                &[gate("releases.all(r, r.bump == \"major\")")],
                &names,
                &releases,
                0
            )
            .passed
        );
        assert!(
            evaluate(
                &[gate(
                    "packages.size() == 2 && now > ts(\"2027-01-01T00:00:00Z\")"
                )],
                &names,
                &releases,
                1_800_000_000
            )
            .passed
        );
        assert!(
            !evaluate(
                &[gate("now < ts(\"1970-01-01T00:00:01Z\")")],
                &names,
                &releases,
                5
            )
            .passed
        );
        let not_a_bool = evaluate(&[gate("1 + 1")], &names, &releases, 0);
        assert!(!not_a_bool.passed, "a non-boolean expression fails closed");
        assert!(
            not_a_bool
                .gates
                .first()
                .is_some_and(|g| g.detail.contains("not a boolean")),
            "{not_a_bool:?}"
        );
        let broken = evaluate(&[gate("releases.exists(")], &names, &releases, 0);
        assert!(!broken.passed, "a syntax error fails closed");
        assert!(
            broken
                .gates
                .first()
                .is_some_and(|g| g.detail.contains("failed to evaluate")),
            "{broken:?}"
        );
    }

    #[test]
    fn a_codeowners_gate_requires_a_documented_owner_and_fails_closed() {
        let release = |package: &str| PlanRelease {
            package: package.to_owned(),
            ecosystem: "cargo".to_owned(),
            from: "1.0.0".to_owned(),
            to: "1.1.0".to_owned(),
            bump: Bump::Minor,
            tag: format!("{package}-v1.1.0"),
            reasons: Vec::new(),
            changelog: None,
            publish: None,
        };
        let gate = PolicyGate {
            id: "owners".to_owned(),
            kind: GateKind::Codeowners {
                packages: vec!["core*".to_owned()],
                file: None,
            },
        };
        let names = ["core", "app"];
        let manifests = [
            ("core", "crates/core/Cargo.toml"),
            ("app", "crates/app/Cargo.toml"),
        ];
        let releases = [release("core")];
        let inputs = |codeowners: Option<&'static str>| PolicyInputs {
            workspace_packages: &names,
            package_manifests: &manifests,
            releases: &releases,
            codeowners,
            checks: None,
            approvals: None,
            advisories: None,
            now_unix: 0,
        };
        let owned = evaluate_with(
            std::slice::from_ref(&gate),
            &inputs(Some("* @default\n/crates/core/** @core-team\n")),
        );
        assert!(owned.passed, "{owned:?}");
        let unowned = evaluate_with(
            std::slice::from_ref(&gate),
            &inputs(Some("/crates/app/** @app-team\n")),
        );
        assert!(!unowned.passed, "an unowned manifest fails the gate");
        assert!(
            unowned
                .gates
                .first()
                .is_some_and(|g| g.detail.contains("no CODEOWNER")),
            "{unowned:?}"
        );
        let missing = evaluate_with(std::slice::from_ref(&gate), &inputs(None));
        assert!(
            !missing.passed,
            "a missing CODEOWNERS document fails closed"
        );
        let broken = evaluate_with(
            std::slice::from_ref(&gate),
            &inputs(Some("/crates/core/**\n")),
        );
        assert!(!broken.passed, "an ownerless rule fails closed");
        let no_release = evaluate_with(
            std::slice::from_ref(&gate),
            &PolicyInputs {
                releases: &[],
                ..inputs(None)
            },
        );
        assert!(
            no_release.passed,
            "nothing pending: the gate has nothing to own"
        );
        let typo_gate = PolicyGate {
            id: "typo".to_owned(),
            kind: GateKind::Codeowners {
                packages: vec!["nope-*".to_owned()],
                file: None,
            },
        };
        let typo = evaluate_with(
            std::slice::from_ref(&typo_gate),
            &inputs(Some("* @default\n")),
        );
        assert!(
            !typo.passed,
            "a selector matching no workspace package fails closed: {typo:?}"
        );
        let unknown_manifest = evaluate_with(
            std::slice::from_ref(&gate),
            &PolicyInputs {
                package_manifests: &[],
                ..inputs(Some("* @default\n"))
            },
        );
        assert!(
            !unknown_manifest.passed,
            "a selected release with no manifest path fails closed: {unknown_manifest:?}"
        );
    }

    #[test]
    fn a_required_checks_gate_reads_the_report_and_fails_closed() {
        let gate = PolicyGate {
            id: "ci".to_owned(),
            kind: GateKind::RequiredChecks {
                checks: vec!["test".to_owned(), "clippy".to_owned()],
            },
        };
        let release = PlanRelease {
            package: "core".to_owned(),
            ecosystem: "cargo".to_owned(),
            from: "1.0.0".to_owned(),
            to: "1.1.0".to_owned(),
            bump: Bump::Minor,
            tag: "core-v1.1.0".to_owned(),
            reasons: Vec::new(),
            changelog: None,
            publish: None,
        };
        let releases = [release];
        let inputs = |checks: Option<&'static str>| PolicyInputs {
            workspace_packages: &["core"],
            package_manifests: &[],
            releases: &releases,
            codeowners: None,
            checks,
            approvals: None,
            advisories: None,
            now_unix: 0,
        };
        let ok = evaluate_with(
            std::slice::from_ref(&gate),
            &inputs(Some(
                r#"{"schema":"halyard-checks/v1","checks":[
                    {"name":"test","conclusion":"success"},
                    {"name":"clippy","conclusion":"SUCCESS"}]}"#,
            )),
        );
        assert!(ok.passed, "{ok:?}");
        let failed = evaluate_with(
            std::slice::from_ref(&gate),
            &inputs(Some(
                r#"{"checks":[{"name":"test","conclusion":"success"},
                    {"name":"clippy","conclusion":"failure"}]}"#,
            )),
        );
        assert!(!failed.passed);
        assert_eq!(
            failed.gates.first().map(|g| g.subjects.clone()),
            Some(vec!["clippy".to_owned()])
        );
        let missing = evaluate_with(
            std::slice::from_ref(&gate),
            &inputs(Some(
                r#"{"checks":[{"name":"test","conclusion":"success"}]}"#,
            )),
        );
        assert!(!missing.passed, "a missing required check fails");
        assert!(
            missing
                .gates
                .first()
                .is_some_and(|g| g.detail.contains("clippy (missing)")),
            "{missing:?}"
        );
        let no_report = evaluate_with(std::slice::from_ref(&gate), &inputs(None));
        assert!(!no_report.passed, "no checks report fails closed");
        let broken = evaluate_with(std::slice::from_ref(&gate), &inputs(Some("nope")));
        assert!(!broken.passed, "an unparseable report fails closed");
        assert!(
            broken
                .gates
                .first()
                .is_some_and(|g| g.detail.contains("does not parse")),
            "{broken:?}"
        );
        let mixed = evaluate_with(
            std::slice::from_ref(&gate),
            &inputs(Some(
                r#"{"checks":[{"name":"test","conclusion":"success"},
                    {"name":"test","conclusion":"failure"},
                    {"name":"clippy","conclusion":"success"}]}"#,
            )),
        );
        assert!(
            !mixed.passed,
            "a failure row for a required check fails even after a success row: {mixed:?}"
        );
        let idle = evaluate_with(
            std::slice::from_ref(&gate),
            &PolicyInputs {
                releases: &[],
                ..inputs(None)
            },
        );
        assert!(idle.passed, "nothing pending: nothing to gate");
    }

    #[test]
    fn an_approvals_gate_requires_every_codeowner_to_approve() {
        let release = |package: &str| PlanRelease {
            package: package.to_owned(),
            ecosystem: "cargo".to_owned(),
            from: "1.0.0".to_owned(),
            to: "1.1.0".to_owned(),
            bump: Bump::Minor,
            tag: format!("{package}-v1.1.0"),
            reasons: Vec::new(),
            changelog: None,
            publish: None,
        };
        let gate = PolicyGate {
            id: "owners-approved".to_owned(),
            kind: GateKind::Approvals {
                packages: vec!["core*".to_owned()],
            },
        };
        let names = ["core"];
        let manifests = [("core", "crates/core/Cargo.toml")];
        let releases = [release("core")];
        let owners = Some("* @lead @backup\n/crates/core/** @lead\n");
        let inputs = |approvals: Option<&'static str>| PolicyInputs {
            workspace_packages: &names,
            package_manifests: &manifests,
            releases: &releases,
            codeowners: owners,
            checks: None,
            approvals,
            advisories: None,
            now_unix: 0,
        };
        let approved = evaluate_with(
            std::slice::from_ref(&gate),
            &inputs(Some(
                r#"{"reviews":[{"author":"@Lead","state":"approved"}]}"#,
            )),
        );
        assert!(approved.passed, "{approved:?}");
        let missing = evaluate_with(
            std::slice::from_ref(&gate),
            &inputs(Some(
                r#"{"reviews":[{"author":"@backup","state":"approved"}]}"#,
            )),
        );
        assert!(
            !missing.passed,
            "the CODEOWNER has not approved: {missing:?}"
        );
        assert!(
            missing
                .gates
                .first()
                .is_some_and(|g| g.detail.contains("@lead has not approved")),
            "{missing:?}"
        );
        let withdrawn = evaluate_with(
            std::slice::from_ref(&gate),
            &inputs(Some(
                r#"{"reviews":[{"author":"@lead","state":"approved"},
                    {"author":"@lead","state":"changes_requested"}]}"#,
            )),
        );
        assert!(
            !withdrawn.passed,
            "a later changes_requested withdraws the approval: {withdrawn:?}"
        );
        let no_report = evaluate_with(std::slice::from_ref(&gate), &inputs(None));
        assert!(!no_report.passed, "no review report fails closed");
        let nothing = evaluate_with(
            std::slice::from_ref(&gate),
            &PolicyInputs {
                releases: &[],
                ..inputs(None)
            },
        );
        assert!(nothing.passed, "nothing pending: nothing to approve");
        let team_gate = PolicyGate {
            id: "team".to_owned(),
            kind: GateKind::Approvals {
                packages: vec!["core".to_owned()],
            },
        };
        let team = evaluate_with(
            std::slice::from_ref(&team_gate),
            &PolicyInputs {
                codeowners: Some("* @org/team\n"),
                ..inputs(Some(
                    r#"{"reviews":[{"author":"@lead","state":"approved"}]}"#,
                ))
            },
        );
        assert!(!team.passed, "a team owner cannot be verified offline");
        assert!(
            team.gates
                .first()
                .is_some_and(|g| g.detail.contains("team owner @org/team")),
            "{team:?}"
        );
    }

    #[test]
    fn a_vuln_scan_gate_matches_the_release_target_and_fails_closed() {
        let release = |package: &str, to: &str| PlanRelease {
            package: package.to_owned(),
            ecosystem: "cargo".to_owned(),
            from: "0.1.0".to_owned(),
            to: to.to_owned(),
            bump: Bump::Patch,
            tag: format!("{package}-v{to}"),
            reasons: Vec::new(),
            changelog: None,
            publish: None,
        };
        let gate = PolicyGate {
            id: "scan".to_owned(),
            kind: GateKind::VulnScan {
                packages: vec!["core".to_owned()],
            },
        };
        let names = ["core"];
        let releases = [release("core", "0.1.5")];
        let advisories = Some(
            r#"{"schema":"halyard-advisories/v1","advisories":[
                {"id":"RUSTSEC-2026-0001","package":"core","affected":[">=0.1.0, <0.2.0"],"severity":"high"}]}"#,
        );
        let inputs = |advisories: Option<&'static str>| PolicyInputs {
            workspace_packages: &names,
            package_manifests: &[],
            releases: &releases,
            codeowners: None,
            checks: None,
            approvals: None,
            advisories,
            now_unix: 0,
        };
        let hit = evaluate_with(std::slice::from_ref(&gate), &inputs(advisories));
        assert!(
            !hit.passed,
            "an advisory covering the target fails: {hit:?}"
        );
        assert!(
            hit.gates
                .first()
                .is_some_and(|g| g.detail.contains("RUSTSEC-2026-0001")),
            "{hit:?}"
        );
        let clean = evaluate_with(
            std::slice::from_ref(&gate),
            &PolicyInputs {
                releases: &[release("core", "0.2.0")],
                ..inputs(advisories)
            },
        );
        assert!(
            clean.passed,
            "the release target is outside the range: {clean:?}"
        );
        let absent = evaluate_with(std::slice::from_ref(&gate), &inputs(None));
        assert!(!absent.passed, "no advisory data fails closed");
        let broken = evaluate_with(std::slice::from_ref(&gate), &inputs(Some("not json")));
        assert!(!broken.passed, "an unreadable export fails closed");
        let typo_gate = PolicyGate {
            id: "typo".to_owned(),
            kind: GateKind::VulnScan {
                packages: vec!["nope-*".to_owned()],
            },
        };
        let typo = evaluate_with(std::slice::from_ref(&typo_gate), &inputs(advisories));
        assert!(
            !typo.passed,
            "a selector matching no workspace package fails closed: {typo:?}"
        );
        let nothing = evaluate_with(
            std::slice::from_ref(&gate),
            &PolicyInputs {
                releases: &[],
                ..inputs(None)
            },
        );
        assert!(nothing.passed, "nothing pending: nothing to scan");
    }
}
