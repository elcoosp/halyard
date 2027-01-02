# ADR-0072: Forge check-runs seam for the required-checks gate (M12 step 5)

- **Status:** accepted
- **Date:** 2027-01-02
- **Milestone:** M12 "Policy & compliance" — the forge-fetched half of
  the required-checks gate (ADR-0071 follow-up)
- **Deciders:** autonomous implementation agent (per §0 rule 3)

## Context

ADR-0071 shipped the declarative `required-checks` gate over a
`halyard-checks/v1` report file. The remaining half is the state the
forge holds: the check runs on the commit under review. Those live behind
the forge API — and the pipeline's rule is that network state enters
through a seam, never straight into a pure engine (I5).

## Decision

- **A seam method on the forge trait**: `Forge::check_runs(reference)`
  returns `Vec<halyard_core::checks::CheckResult>` — the check's name and
  its conclusion (`pending` while a run has not concluded). `reference`
  is a commit SHA, branch or tag. The trait default is the documented
  honest decline (`ForgeError::Unsupported`, `E-FORGE-UNSUPPORTED`),
  mirroring `close_pr` / `upsert_pr_comment`: adapters without a
  check-run endpoint name themselves.
- **The GitHub adapter implements it** against the documented REST
  endpoint `GET /repos/{owner}/{repo}/commits/{ref}/check-runs`
  (`per_page=100`, the reference percent-encoded as one path segment so
  a branch carrying `#`, `%` or `/` still addresses the route), parsing
  `check_runs[].name` / `.conclusion` (a null conclusion — queued or in
  progress — reads as `pending`). The
  governor forwards the call (paced, budgeted like every other read).
- **The memory forge reports seeded check runs**
  (`MemoryForge::set_check_runs`), so the seam is testable without the
  network; the CLI e2e drives the compiled binary against a loopback
  mock forge.
- **The CLI input**: `halyard check --gates --checks-from-forge` fetches
  the check runs for the head under review (the same head selection the
  `--comment` mode uses: `GITHUB_HEAD_REF`, else the checked-out
  branch), renders them as a `halyard-checks/v1` document
  (`halyard_core::checks::render`) and hands that text to the gate —
  the engine still consumes one documented value. It conflicts with
  `--checks-file`. Without forge credentials the command declines
  `E-CLI-GATES` naming the env (never a pretended fetch); a forge that
  refuses the query keeps its own `E-FORGE-*` code (`404` → `E-FORGE-AUTH`).
- **Not implemented**: the approval state (who approved, from the PR
  reviews), the vulnerability scan, and check-runs for the non-GitHub
  adapters (their trait default declines honestly).

## Consequences

- The required-checks gate can judge live forge state with no change to
  the pure engine, and the same test suite covers the seam offline
  (memory forge) and end to end over loopback.
- **The check-runs walk is paginated**: `per_page=100&page=N` until a
  short page ends the walk or the response's `total_count` is covered,
  bounded at 50 pages (a longer list refuses with a transport error
  rather than looping). Verified against a two-page loopback response.
