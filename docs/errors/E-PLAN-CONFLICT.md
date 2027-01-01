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

Packages that share one version site (a `Directory.Build.props`
`<Version>`, a shared `Directory.Packages.props` row, a shared
`gradle.properties` `version`, a Maven parent pom's inherited
`<version>`) are lockstepped: the strongest bump in the group is
applied to every member and they release together at one target, so
the ordinary mixed-bump case no longer conflicts. The guard still fires
when the targets themselves differ, for example:

- two rows on the shared site carry different starting versions
  (`1.0.0` and `2.0.0`), so the same bump level computes two texts;
- a dependent cascade targets a different version than the member's own
  bump at the same site.

## Fix

Give the rows on the shared site the same starting version (they
normally inherit one), or give each package its own version site.
Identical targets at one site dedupe cleanly — only differing targets
refuse.

## Command

```bash
# the plan refuses before any edit is produced:
halyard plan --format json
# inspect which packages share a site:
halyard plan --format human
```
