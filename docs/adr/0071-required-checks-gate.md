# ADR-0071: Declarative required-checks gate (M12 step 4)

- **Status:** accepted
- **Date:** 2027-01-02
- **Milestone:** M12 "Policy & compliance" — the required-checks half of
  ADR-0068's deferred list
- **Deciders:** autonomous implementation agent (per §0 rule 3)

## Context

M12's row names "required checks". The authoritative state of a
repository's required status checks lives on the forge (branch
protection and the check-run API), which is network-bound and belongs
with the approval state. What can be decided offline, deterministically
and with no forge credentials is the **declarative** half: the policy
names the checks a release requires, and a CI run hands in a report of
what it ran (`halyard-checks/v1`). The gate judges the report.

## Decision

- **A checks report in core** (`halyard_core::checks`): the stable
  `halyard-checks/v1` document —
  `{"schema": "halyard-checks/v1", "checks": [{"name": …, "conclusion": …}]}` —
  parsed fail-closed (not the documented shape, or a `schema` tag other
  than `halyard-checks/v1`, is an error the gate reports). Only the
  exact conclusion `success` (case-insensitive) passes; `failure`,
  `pending`, `skipped`, an unknown value or an empty string does not.
  A matrix CI can report one check name more than once: **every** row
  named after a required check must be a success.
- **One more gate kind**: `kind = "required-checks"` with a non-empty,
  duplicate-free `checks` list and no other field (a `packages`, `min`,
  `max`, `start`, `end`, `expr` or `file` on it refuses
  `E-CFG-POLICY`, as does a `checks` list on any other kind).
- **The CLI input**: `halyard check --gates --checks-file <PATH>`
  (requires `--gates`; the report is read from disk, so the engine
  still sees only a string). An unreadable file refuses `E-CLI-GATES`.
- **Gate semantics**: no pending release → pass ("no pending release to
  gate"); a pending release with no report → fail closed (the detail
  names `--checks-file`); a report that does not parse → fail closed; a
  required check missing from the report or not `success` → fail, with
  the offenders as subjects and their conclusion (or `missing`) in the
  detail.
- **Not implemented**: fetching the check state from the forge (the API
  is network-bound); the approval state; the vulnerability scan. Those
  stay open M12 items.

## Consequences

- A CI job can produce the report from its own results and gate the
  release on it without a forge token; the gate is testable with a
  literal JSON string like every other gate.
- The report is a file the CI writes: the gate trusts what the file
  says — the trust boundary is the same as the executor's, which is the
  documented posture for every offline gate in this engine.
