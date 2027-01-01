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
  place a freeze window).

## Fix

Add at least one `[[policy]]` gate to `halyard.toml` (see
`docs/errors/E-CFG-POLICY.md` for the entry grammar), then re-run.

## Command

```bash
halyard check --gates
```
