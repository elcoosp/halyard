# ADR-0068: Release gates as code on `halyard check` (M12 step 1)

- **Status:** accepted
- **Date:** 2027-01-01
- **Milestone:** M12 "Policy & compliance" — "release gates as code"
  (§17 M12 row, docs/HALYARD_ARCHITECTURE.md)
- **Deciders:** autonomous implementation agent (per §0 rule 3)

## Context

The §17 M12 row names "Release gates as code (CEL expressions: required
checks, CODEOWNERS approval, freeze windows, vuln scan)". A full CEL
interpreter plus forge-side checks (required checks, CODEOWNERS, vuln
scan) is a network, policy-server and identity problem that cannot be
made deterministic and offline-testable in one step.

What the plan needs first is the **pure gate evaluator**: given the
pending plan and the clock, decide whether the release is allowed. That
part is deterministic and testable offline if the gate inputs are
values (the pending release rows, the workspace package names, a Unix
timestamp) rather than side effects.

## Decision

- **The engine is a pure function** (`halyard_core::policy::evaluate`):
  `evaluate(gates, workspace_packages, releases, now_unix) → PolicyReport`.
  No I/O, no clock read inside: the caller passes `now_unix`, so the
  tests pin time literally. The report is `{ now_unix, passed,
  gates: [{ id, kind, passed, subjects, detail }] }`.
- **Four declarative gate kinds** (`[[policy]]` in `halyard.toml`,
  validated fail-closed at resolve, `E-CFG-POLICY`):
  - `freeze` — `start`/`end` strict RFC 3339 UTC, half-open `[start,
    end)`: fails while a release is pending inside the window; passes
    with no pending release;
  - `min-bump` — `packages` globs plus `min`: fails when a selected
    release's bump is below the floor;
  - `max-bump` — `packages` globs plus `max`: fails when a selected
    release's bump exceeds the ceiling;
  - `hold` — `packages` globs: fails while any selected package has a
    pending release.
- **Fail-closed selectors**: a `packages` pattern that matches no
  workspace package fails its gate (a typo'd glob must not silently
  gate nothing); the selector matcher is whole-name globbing
  (`halyard_core::glob::matches_name`), so `*` also selects a scoped
  npm name like `@scope/name`; a gate whose `kind` fields are
  inconsistent — or vacuous (`min = "none"`, `max = "major"`, an empty
  `packages` list, an inverted freeze window) — refuses at config
  resolve, and an evaluation of a hand-built malformed gate fails
  closed.
- **`halyard check --gates`** is the CLI surface: it prints the report
  in all three formats (`halyard-policy/v1` JSON, human table, GHA
  summary with an `::error` annotation per failed gate) and exits 1
  when any gate failed, 0 when they all passed. An empty `[[policy]]`
  is a refusal (`E-CLI-GATES`), not a pass: a gate run that tested
  nothing is not a pass.
- **CEL is deferred** to a later M12 step: the expression language only
  buys expressiveness once the gate vocabulary above is in place, and
  it needs the same pure, clock-injected evaluator shape this step
  establishes (a `cel` gate would be one more `GateKind`).

## Consequences

- Policy evaluation is offline-testable (unit tests pin the clock) and
  deterministic (I3: the report's `detail` sentences and ordering are
  fixed by configuration order).
- Offline evaluator only: required checks, CODEOWNERS approval and vuln
  scan remain open M12 steps (they need the forge and network surfaces).
- `check --gates` does not lint a title or post a comment — it is a
  mode alongside `--commits`, with its own exit code.
