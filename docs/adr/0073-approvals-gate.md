# ADR-0073: Approvals gate over the forge review state (M12 step 6)

- **Status:** accepted
- **Date:** 2027-01-02
- **Milestone:** M12 "Policy & compliance" — the approval state
  (ADR-0068's last CODEOWNERS item)
- **Deciders:** autonomous implementation agent (per §0 rule 3)

## Context

ADR-0070 shipped the CODEOWNERS **coverage** gate (does every pending
release have an owner). The other half of "CODEOWNERS approval" is the
review state: has that owner actually approved the pull request? The
forge holds that state; the pipeline's rule is that network state enters
through a seam and the engine stays pure (I5).

## Decision

- **A reviews document in core** (`halyard_core::approvals`): the
  `halyard-approvals/v1` shape
  `{"schema": "halyard-approvals/v1", "reviews": [{"author": "@alice", "state": "approved"}]}`,
  parsed fail-closed (a wrong shape or another `schema` tag is an
  error the gate reports). Handles are lowered and `@`-stripped;
  **the latest decisive review per author decides** — a later
  `changes_requested` or `dismissed` withdraws an earlier approval,
  while a plain comment (`commented`, `pending`) leaves it standing, as
  the forge's own review semantics rule — and only the `approved` state
  counts.
- **A seam method**: `Forge::pr_reviews(number)` returns the review rows
  (default honest decline `E-FORGE-UNSUPPORTED`); the GitHub adapter
  walks `GET /repos/{owner}/{repo}/pulls/{number}/reviews?per_page=100&page=N`
  (the list is chronological, so a withdrawal can sit on a later page;
  the walk ends on a short page, bounded at 50 pages) mapping login →
  `@login` and `APPROVED` → `approved`, …; the governor forwards it as a
  budgeted read and `MemoryForge::set_reviews` seeds it for offline
  tests.
- **One more gate kind**: `kind = "approvals"` with `packages` globs
  and nothing else. For each selected pending release its manifest's
  CODEOWNERS rule names the owners, and **every** owner must appear in
  the approved set (stricter than GitHub's any-one-owner rule). No
  review report, no CODEOWNERS document, an unowned path, an unknown
  manifest path, a missing approval and a **team owner** (`@org/team` —
  membership cannot be resolved without the forge's team API) all fail
  closed, naming the offending package/owner in the detail. An **email
  owner** (`a@b.com`) can never equal a review login, so it fails the
  same way: the gate cannot verify it offline.
- **The CLI input**: `halyard check --gates --approvals-from-forge`
  resolves the PR on the head branch through `find_release_pr`, reads
  its reviews, renders the `halyard-approvals/v1` document and hands
  that text to the gate. Live-only: without credentials the decline
  names the env `E-CLI-GATES`; no open PR on the head branch is a
  refusal too (inventing an approval list would defeat the gate).
- **Not implemented**: team-owner and email-owner resolution (the gate
  refuses them fail-closed), the vulnerability scan.

## Consequences

- `approvals` plus `codeowners` give the offline-testable half of the
  GitHub "require review from Code Owners" branch-protection rule, with
  the live state behind the same seam as the check runs.
- A repository whose CODEOWNERS uses teams cannot pass the gate until
  team resolution lands; the detail says so instead of guessing.
