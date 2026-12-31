# E-PLAN-CONFLICT

**Code:** `E-PLAN-CONFLICT` · **Area:** planner edit-set assembly ·
**Raised by:** `halyard_core::planner::plan` (the same-site conflict
check when a shared version site receives two different targets)

## What it means

Two releases aim two different version texts at the same edit site
(for example, two SDK-style projects that inherit one
`Directory.Build.props` `<Version>`, bumped independently to `1.1.0` and
`1.0.1`). A shared version site cannot carry both — the plan refuses
before producing an edit set instead of letting the last write win.

## Cause

- packages that share one version site (a `Directory.Build.props`
  `<Version>`, a shared `Directory.Packages.props` row, a shared
  `gradle.properties` `version`) plan different bump levels in the same
  run;
- a dependent cascade targets a different version than the member's own
  bump at the same site.

## Fix

Release the packages that share the site at one version (same bump
level), or give each package its own version site. Identical targets at
one site dedupe cleanly — only differing targets refuse.

## Command

```bash
# the plan refuses before any edit is produced:
halyard plan --format json
# inspect which packages share a site:
halyard plan --format human
```
