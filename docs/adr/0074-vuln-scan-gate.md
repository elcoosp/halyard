# ADR-0074: Vuln-scan gate over an advisory-database export (M12 step 7)

- **Status:** accepted
- **Date:** 2027-01-02
- **Milestone:** M12 "Policy & compliance" — the vulnerability scan (the
  last item of ADR-0068's list)
- **Deciders:** autonomous implementation agent (per §0 rule 3)

## Context

The M12 row names a "vuln scan". The advisory data itself lives in the
databases (RUSTSEC, OSV, an internal feed) — a network source; the
pipeline rule is that it enters as a value behind a seam and the engine
stays pure (I5). What the gate must decide offline, deterministically
and testable with literal strings is: does a pending release's target
version fall inside an advisory's affected range?

## Decision

- **An advisory document in core** (`halyard_core::advisories`): the
  `halyard-advisories/v1` shape
  `{"schema": "halyard-advisories/v1", "advisories": [{"id": …,
  "package": …, "affected": [">=0.1.0, <0.2.0"], "severity": …}]}`.
  Parsed fail-closed: a wrong shape, another `schema` tag or an
  `affected` range the semver requirement grammar cannot read is an
  error the gate reports (an advisory with no `affected` range is
  malformed, not harmless). Matching is `semver::VersionReq` against the
  release's `to` version — note that a bare version in a range (`1.2.3`)
  carries caret semantics in that grammar; write `=1.2.3` for exact. A
  version the matcher cannot parse, or a **prerelease** target (the
  semver matcher never matches a prerelease unless a comparator names
  the same prerelease), counts as affected by every advisory for that
  package (fail-closed: it is not proven safe).
- **One more gate kind**: `kind = "vuln-scan"` with `packages` globs and
  nothing else. Every selected pending release is checked at the
  version being released. No advisory data, an unreadable document or
  any hit fails the gate closed, naming the advisory id in the detail
  and the package as the subject. Nothing selected is releasing → pass.
- **The CLI input**: `halyard check --gates --advisories-file <PATH>`
  (requires `--gates`; an unreadable file refuses `E-CLI-GATES`).
- **Not implemented**: fetching the advisory data from RUSTSEC/OSV (a
  network source — a `vuln-advisories` seam would be the next step, the
  same shape as `Forge::check_runs`/`pr_reviews`), severity thresholds
  (any hit fails), transitive dependencies (the gate judges the package
  being released, not its dependency tree).

## Consequences

- The whole M12 gate family is now declarative, pure and offline
  testable: `freeze`, `min-bump`, `max-bump`, `hold`, `cel`,
  `codeowners`, `required-checks`, `approvals`, `vuln-scan`.
- A CI job exports the advisory database to a file (any fetch it likes)
  and the gate judges the export; the live fetch stays a seam-sized
  follow-up.
