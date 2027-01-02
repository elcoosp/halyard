# E-CFG-POLICY

**Code:** `E-CFG-POLICY` · **Area:** config (M12 step 1, ADR-0068) ·
**Raised by:** `halyard_config::resolve` (the `[[policy]]` gates)

## What it means

A `[[policy]]` entry does not fit its documented grammar. One entry is
one release gate evaluated by `halyard check --gates` against the
pending plan (AGENTS.md M12 step 1: release gates as code).

## Cause

- the `id` is missing, empty, carries whitespace, or repeats an earlier
  gate's `id`;
- the `kind` is missing or is not one of `freeze`, `min-bump`,
  `max-bump`, `hold`, `cel`, `codeowners`, `required-checks`,
  `approvals`, `vuln-scan`;
- a `freeze` gate has a `start` or `end` that is not a strict RFC 3339
  UTC timestamp (`YYYY-MM-DDTHH:MM:SSZ`), has `start >= end`, or carries
  `packages`/`min`/`max` (a freeze is workspace-wide, half-open
  `[start, end)`);
- a `min-bump` gate lacks `min` or `packages`, carries
  `start`/`end`/`max`, or sets `min = "none"` (a floor of none gates
  nothing);
- a `max-bump` gate lacks `max` or `packages`, carries
  `start`/`end`/`min`, or sets `max = "major"` (a ceiling of major can
  never fail);
- a `hold` gate lacks `packages`, or carries `start`/`end`/`min`/`max`;
- any `packages` entry is an empty string;
- a `cel` gate lacks `expr`, carries another kind's fields, or its
  `expr` does not parse as the CEL subset, nests deeper than 32
  levels or carries more than 128 nodes (ADR-0069);
- a `codeowners` gate lacks `packages`, carries another kind's fields,
  names an absolute or `..` `file` path, or two codeowners gates name
  different files (ADR-0070);
- a `required-checks` gate lacks `checks`, repeats a check, carries
  another kind's fields, or any other kind carries `checks` (ADR-0071);
- an `approvals` gate lacks `packages`, or carries anything else
  (ADR-0073);
- a `vuln-scan` gate lacks `packages`, or carries anything else
  (ADR-0074).

## Fix

Give each gate a unique `id`, one `kind`, and only that kind's fields:

```toml
[[policy]]
id = "code-freeze"
kind = "freeze"
start = "2026-12-20T00:00:00Z"
end = "2027-01-04T00:00:00Z"

[[policy]]
id = "core-minor"
kind = "min-bump"
packages = ["core-*"]
min = "minor"

[[policy]]
id = "pinned"
kind = "hold"
packages = ["pinned-*"]

[[policy]]
id = "core-minor-anywhere"
kind = "cel"
expr = 'releases.exists(r, r.package.startsWith("core-") && r.bump_level >= 2)'

[[policy]]
id = "release-owners"
kind = "codeowners"
packages = ["*"]

[[policy]]
id = "ci"
kind = "required-checks"
checks = ["cargo test (ubuntu-latest)", "clippy"]
```

## Command

```bash
halyard check --gates
```
