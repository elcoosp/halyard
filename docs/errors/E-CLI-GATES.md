# E-CLI-GATES

**Code:** `E-CLI-GATES` · **Area:** CLI (M12 step 1, ADR-0068) ·
**Raised by:** the `halyard check --gates` shell

## What it means

`halyard check --gates` has no gate to evaluate, or the system clock
cannot be read for the freeze windows.

## Cause

- no `[[policy]]` gate is configured in `halyard.toml` (or in any
  layer that reaches the effective config) — fail-closed: a gate run
  that tested nothing is not a pass, so the shell refuses instead of
  reporting green;
- the system clock sits before the Unix epoch (a broken clock cannot
  place a freeze window);
- `--checks-file` names a path that cannot be read (a missing file, a
  directory, a permission refusal) — the report must be a readable
  `halyard-checks/v1` document;
- `--checks-from-forge` was given without live forge credentials — the
  fetch is live-only and declines instead of pretending. (A forge that
  refuses the query reports its own `E-FORGE-*` code instead: `404` is
  `E-FORGE-AUTH`, a transport failure `E-FORGE-TRANSPORT`.)
- `--approvals-from-forge` was given without live forge credentials, or
  no open pull request exists on the head branch — the approvals gate
  reads the reviews of the PR under review and never invents a list;
- `--advisories-file` names a path that cannot be read — the advisory
  export must be a readable `halyard-advisories/v1` document (an
  unscanned release is not a clean release).

## Fix

Add at least one `[[policy]]` gate to `halyard.toml` (see
`docs/errors/E-CFG-POLICY.md` for the entry grammar), or pass a readable
`--checks-file` report, then re-run.

## Command

```bash
halyard check --gates
halyard check --gates --checks-file checks.json
halyard check --gates --checks-from-forge
halyard check --gates --approvals-from-forge
halyard check --gates --advisories-file advisories.json
```
