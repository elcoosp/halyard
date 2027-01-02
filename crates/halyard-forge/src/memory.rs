//! The [`MemoryForge`] reference adapter (§7.1 "mock forge", §15.1 E2E
//! lane): a deterministic, in-memory [`Forge`] that models the forge
//! semantics the M4.2 state machine relies on — find-by-branch upserts
//! over *open* PRs, GET-by-tag-first release creation, synthetic signed
//! commits, open/closed PR state (§11.1 step 3 close semantics) — plus
//! the two observability surfaces the §11.5 budget work needs: the call
//! log (the "≤ 2 REST calls on the update path" assertion rides on it)
//! and the failpoint harness (§15.2 failure injection, first consumed by
//! the machine's own test matrix).
//!
//! Determinism (I3): no clock, no randomness — PR numbers and object ids
//! are assigned sequentially, URLs are synthetic `mem://` schemes, and
//! two equally-constructed forges produce identical outcomes.

use std::sync::Mutex;
use std::sync::MutexGuard;
use std::sync::PoisonError;

use halyard_core::reason::Oid;

use crate::Forge;
use crate::error::ForgeError;
use crate::spec::{
    ApiCommit, BranchName, CommentSpec, Pr, PrComment, PrSpec, RateInfo, Release, ReleaseSpec,
};

/// One recorded forge operation (the §11.5 "API usage summary" in
/// miniature). `target` is the branch or tag the call addressed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CallRecord {
    /// The trait method invoked (`"find_release_pr"`, …).
    pub method: &'static str,
    /// The branch/tag the call targeted.
    pub target: String,
}

#[derive(Debug)]
struct StoredPr {
    pr: Pr,
    /// Open/closed state (§11.1 step 3): a closed PR stops being found
    /// by [`Forge::find_release_pr`] and is never rewritten in place —
    /// a later upsert opens a fresh PR, as real forges cannot reopen a
    /// closed PR under its number.
    open: bool,
}

/// One API commit the reference forge minted ([`Forge::commit_via_api`]):
/// the spec it received plus the synthetic object id it returned — the
/// test-facing view behind the content-commit assertions (the §11.1
/// step-3 machine surfaces the oid through
/// [`MachineEffect::ContentCommitted`](crate::MachineEffect::ContentCommitted)).
#[derive(Clone, Debug)]
pub struct RecordedCommit {
    /// The commit spec the caller handed over (branch, message, files).
    pub spec: ApiCommit,
    /// The synthetic oid the forge minted for the commit.
    pub oid: Oid,
}

/// One stored PR comment (the §11.6 check comment the marker upsert
/// manages; comments ride the PR they belong to, open or closed — real
/// forges accept comments on closed PRs too). The marker lives in the
/// body (the scan is body-based), never stored separately.
#[derive(Debug)]
struct StoredComment {
    /// The PR the comment belongs to.
    pr_number: u64,
    /// The full comment body.
    body: String,
    /// The synthetic comment URL (`mem://pr/{n}/comment/{k}`).
    url: String,
}

#[derive(Debug, Default)]
struct Inner {
    failure: Option<ForgeError>,
    prs: Vec<StoredPr>,
    next_pr_number: u64,
    releases: Vec<Release>,
    comments: Vec<StoredComment>,
    checks: Vec<halyard_core::checks::CheckResult>,
    reviews: Vec<halyard_core::approvals::Review>,
    commits: Vec<RecordedCommit>,
    next_commit: u64,
    calls: Vec<CallRecord>,
}

/// The deterministic in-memory [`Forge`] — the reference implementation
/// of the seam and the §7.1 mock forge future E2E suites drive.
#[derive(Debug)]
pub struct MemoryForge {
    inner: Mutex<Inner>,
}

impl Default for MemoryForge {
    fn default() -> Self {
        Self::new()
    }
}

impl MemoryForge {
    /// A fresh forge: no PRs, no releases, no armed failpoint.
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(Inner::default()),
        }
    }

    /// Seeds the check runs the forge reports (the `check_runs` seam,
    /// ADR-0072).
    pub fn set_check_runs(&self, checks: Vec<halyard_core::checks::CheckResult>) {
        self.state().checks = checks;
    }

    /// Seeds the pull request reviews the forge reports (the
    /// `pr_reviews` seam, ADR-0073).
    pub fn set_reviews(&self, reviews: Vec<halyard_core::approvals::Review>) {
        self.state().reviews = reviews;
    }

    /// Arms (`Some`) or disarms (`None`) the failpoint: while armed, every
    /// forge operation fails with a clone of the given error (§15.2
    /// failure injection). Disarming restores normal operation; state is
    /// never corrupted by an injected failure.
    pub fn set_failure(&self, failure: Option<ForgeError>) {
        self.state().failure = failure;
    }

    /// Snapshot of the PRs the forge currently holds, **open and
    /// closed** (the §11.1 close semantics are modeled; consumers that
    /// care about open-ness re-find through [`Forge::find_release_pr`],
    /// which returns open PRs only).
    pub fn prs(&self) -> Vec<Pr> {
        self.state()
            .prs
            .iter()
            .map(|stored| stored.pr.clone())
            .collect()
    }

    /// Snapshot of the releases the forge currently holds.
    pub fn releases(&self) -> Vec<Release> {
        self.state().releases.clone()
    }

    /// Snapshot of the API commits the forge minted
    /// ([`Forge::commit_via_api`]), oldest first — the test-facing view
    /// behind the §11.1 step-3 content-commit assertions.
    pub fn commits(&self) -> Vec<RecordedCommit> {
        self.state().commits.clone()
    }

    /// The comment bodies stored under `pr_number`, oldest first — the
    /// test-facing view behind the marker-upsert assertions (the seam
    /// itself reads comments only through the upsert's scan).
    pub fn pr_comments(&self, pr_number: u64) -> Vec<String> {
        self.state()
            .comments
            .iter()
            .filter(|comment| comment.pr_number == pr_number)
            .map(|comment| comment.body.clone())
            .collect()
    }

    /// Locks the state; poisoning cannot corrupt the invariants (every
    /// mutation is a total replace or append), so the guard is recovered
    /// and the panic propagates from the *original* site.
    fn state(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Records one call (after the failpoint check, so armed failures are
    /// logged too — a dropped call is an unobservable one, §11.5).
    fn record(state: &mut Inner, method: &'static str, target: &str) {
        state.calls.push(CallRecord {
            method,
            target: target.to_owned(),
        });
    }
}

impl Forge for MemoryForge {
    fn find_release_pr(&self, branch: &BranchName) -> Result<Option<Pr>, ForgeError> {
        let mut state = self.state();
        Self::record(&mut state, "find_release_pr", branch.as_str());
        if let Some(failure) = state.failure.clone() {
            return Err(failure);
        }
        Ok(state
            .prs
            .iter()
            .find(|stored| stored.open && stored.pr.branch == branch.as_str())
            .map(|stored| stored.pr.clone()))
    }

    fn upsert_pr(&self, spec: &PrSpec) -> Result<Pr, ForgeError> {
        let mut state = self.state();
        Self::record(&mut state, "upsert_pr", spec.branch.as_str());
        if let Some(failure) = state.failure.clone() {
            return Err(failure);
        }
        // Find-by-branch upsert (§11.4, I1) — open PRs only: a closed PR
        // is never rewritten in place (real forges cannot reopen a
        // closed PR under its number), so the upsert opens a fresh one.
        if let Some(stored) = state
            .prs
            .iter_mut()
            .find(|stored| stored.open && stored.pr.branch == spec.branch.as_str())
        {
            stored.pr.title.clone_from(&spec.title);
            stored.pr.body.clone_from(&spec.body);
            return Ok(stored.pr.clone());
        }
        state.next_pr_number += 1;
        let pr = Pr {
            number: state.next_pr_number,
            branch: spec.branch.as_str().to_owned(),
            title: spec.title.clone(),
            body: spec.body.clone(),
            url: format!("mem://pr/{}", state.next_pr_number),
        };
        state.prs.push(StoredPr {
            pr: pr.clone(),
            open: true,
        });
        Ok(pr)
    }

    fn close_pr(&self, branch: &BranchName) -> Result<bool, ForgeError> {
        let mut state = self.state();
        Self::record(&mut state, "close_pr", branch.as_str());
        if let Some(failure) = state.failure.clone() {
            return Err(failure);
        }
        // Not-found is a value, not an error (§11.4): closing a branch
        // without an open PR reports `false` and the re-close is a
        // no-op (I1).
        Ok(state
            .prs
            .iter_mut()
            .find(|stored| stored.open && stored.pr.branch == branch.as_str())
            .is_some_and(|stored| {
                stored.open = false;
                true
            }))
    }

    fn release_exists(&self, tag: &str) -> Result<bool, ForgeError> {
        let mut state = self.state();
        Self::record(&mut state, "release_exists", tag);
        if let Some(failure) = state.failure.clone() {
            return Err(failure);
        }
        Ok(state.releases.iter().any(|release| release.tag == tag))
    }

    fn create_release(&self, spec: &ReleaseSpec) -> Result<Release, ForgeError> {
        let mut state = self.state();
        Self::record(&mut state, "create_release", &spec.tag);
        if let Some(failure) = state.failure.clone() {
            return Err(failure);
        }
        if spec.tag.is_empty() {
            return Err(ForgeError::request("release tag is empty"));
        }
        // GET-by-tag-first idempotence (§11.1 step 2, I1): the re-run
        // finds the existing release and reports it as not-created.
        if let Some(existing) = state
            .releases
            .iter()
            .find(|release| release.tag == spec.tag)
        {
            let mut found = existing.clone();
            found.created = false;
            return Ok(found);
        }
        let release = Release {
            tag: spec.tag.clone(),
            url: format!("mem://release/{}", spec.tag),
            created: true,
        };
        state.releases.push(release.clone());
        Ok(release)
    }

    fn commit_via_api(&self, spec: &ApiCommit) -> Result<Oid, ForgeError> {
        let mut state = self.state();
        Self::record(&mut state, "commit_via_api", spec.branch.as_str());
        if let Some(failure) = state.failure.clone() {
            return Err(failure);
        }
        state.next_commit += 1;
        // Synthetic object id: lowercase hex, 40 digits, `fe`-prefixed so
        // it can never be mistaken for a real git object (a mock mints no
        // git objects). 38 hex digits hold a u64 counter without loss.
        let hex = format!("fe{:038x}", state.next_commit);
        let oid = Oid::from_hex(hex.as_bytes())
            .unwrap_or_else(|| unreachable!("counter-formatted oid is 40 hex digits"));
        state.commits.push(RecordedCommit {
            spec: spec.clone(),
            oid: oid.clone(),
        });
        Ok(oid)
    }

    fn upsert_pr_comment(&self, spec: &CommentSpec) -> Result<PrComment, ForgeError> {
        let mut state = self.state();
        Self::record(
            &mut state,
            "upsert_pr_comment",
            &format!("pr/{}", spec.pr_number),
        );
        spec.validate()?;
        if let Some(failure) = state.failure.clone() {
            return Err(failure);
        }
        // The marker scan (§11.4's find-first convention): the comment
        // the marker identifies is rewritten in place — same URL, no
        // duplicate (I1). Unknown PR numbers are refused fail-closed:
        // the reference adapter only stores what its callers created,
        // and a comment on a PR the model never saw is a caller bug the
        // caller reports, never a guess.
        if !state
            .prs
            .iter()
            .any(|stored| stored.pr.number == spec.pr_number)
        {
            return Err(ForgeError::request(format!(
                "PR {} does not exist in this forge — the comment targets a PR the caller \
                 resolved first (find_release_pr by head branch); resolve it before upserting",
                spec.pr_number
            )));
        }
        let marker_hit = state.comments.iter_mut().find(|comment| {
            comment.pr_number == spec.pr_number && comment.body.contains(&spec.marker)
        });
        if let Some(existing) = marker_hit {
            existing.body.clone_from(&spec.body);
            return Ok(PrComment {
                url: existing.url.clone(),
                created: false,
            });
        }
        let sequence = state
            .comments
            .iter()
            .filter(|comment| comment.pr_number == spec.pr_number)
            .count()
            + 1;
        let url = format!("mem://pr/{}/comment/{}", spec.pr_number, sequence);
        state.comments.push(StoredComment {
            pr_number: spec.pr_number,
            body: spec.body.clone(),
            url: url.clone(),
        });
        Ok(PrComment { url, created: true })
    }

    fn check_runs(
        &self,
        reference: &str,
    ) -> Result<Vec<halyard_core::checks::CheckResult>, ForgeError> {
        let mut state = self.state();
        Self::record(&mut state, "check_runs", reference);
        if let Some(failure) = state.failure.clone() {
            return Err(failure);
        }
        Ok(state.checks.clone())
    }

    fn pr_reviews(&self, number: u64) -> Result<Vec<halyard_core::approvals::Review>, ForgeError> {
        let mut state = self.state();
        Self::record(&mut state, "pr_reviews", &number.to_string());
        if let Some(failure) = state.failure.clone() {
            return Err(failure);
        }
        Ok(state.reviews.clone())
    }

    fn rate_limit(&self) -> RateInfo {
        let mut state = self.state();
        Self::record(&mut state, "rate_limit", "*");
        RateInfo::MODEL_DEFAULT
    }

    fn calls(&self) -> Vec<CallRecord> {
        self.state().calls.clone()
    }
}
