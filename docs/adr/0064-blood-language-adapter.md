# ADR-0064: the Blood ecosystem cell — `halyard-eco-blood`, repository-tag versioning, and the fixed workspace group

- **Status:** accepted
- **Date:** 2026-12-28
- **Milestone:** §17 YEAR 2, **M8** *"More ecosystems"* — the
  `blood` cell (Louis's Blood language portfolio, toolchain 0.0.25).
  Gate: discover/edit/publish(resume)/plan tests plus replay on real
  Blood repositories (`elcoosp` org: coag, glotte, thrombin, clot,
  bjv, trabecule, aorte, camarilla, …).
- **Deciders:** autonomous implementation agent (per §0 rule 3)

## Context

The `EcosystemAdapter` seam (`halyard_core::discover::EcosystemAdapter`,
§7.3) carries ten built-in ecosystems (Cargo, npm, PyPI, Go,
Maven/Gradle, NuGet, Dart, RubyGems, generic, Docker). The Blood
ecosystem is the language Louis's portfolio is written in: `.blood`
sources grouped by `package.blood` manifests and `workspace.blood`
workspaces, distributed by git tags rather than a registry.

The verified grammar and distribution facts live in
`docs/research/blood-manifests.md` (from `blood guide packages` on
toolchain 0.0.25 and the real repositories on disk). The facts that
shape this ADR:

- **No registry.** The publish flow is *"push it to Git and tag it
  (`git tag v0.1.0 && git push --tags`). Others add
  `github:owner/mylib@v0.1.0`, with `--path` for a folder in a bigger
  repository."*
- **One repository tag per repository.** A workspace member in a
  subdirectory is consumed through the same repo-level tag plus
  `--path`; there are no subdirectory tags (unlike Go modules). One
  `vX.Y.Z` tag is the release of the whole repository, and the real
  repositories keep one repo-root `CHANGELOG.md`.
- **The manifest `version:` row is optional and stale.** `glotte`'s
  `package.blood` stays at `version: "0.1.0"` through `v0.5.0`; `clot`
  manifests carry no `version:` row. The tag is the only maintained
  version truth.
- **Members globs**: `workspace.blood` names members (`"app"`,
  `"pkg/*"` one level, `"pkg/**"` all, `"."` the root) — the same
  glob family the Go `use` list uses.
- **Dependency sources**: `.Blood` (the compiler's own packages),
  `.Path { path }` (a workspace folder relative to the package),
  `.Git { url, tag | branch | rev, path? }` (an external git pin), or
  no source at all (find a workspace member by name).
- **Lockfile**: `package.lock` lists external fetched packages only;
  workspace members never appear in it, so the plan's version moves
  never rewrite it.

## Decision

### D1 — `Ecosystem::Blood`, tag-only

`Ecosystem` gains the `Blood` variant (`resolve` → `"blood"`). It is
**tag-only** like Go (`is_tag_only()`): the release version comes from
the repository's release base tag through the package's tag template
(`v{version}`), the manifest carries no version the planner trusts,
and the plan row has no editable version site. A plan row carries
**no publish decision** (`publish: None`) — the tag is the artifact
and there is no registry (the existing tag-only planner gate covers
this; the publish engine's documented skip keeps the row out of every
forecast).

The optional `package.blood` `version:` row is parsed and validated by
the grammar, and it is **not** used as a version source (the evidence
above); `manifest_version` returns `None` so the tag-target pinpoint
walk keeps its documented HEAD fallback. `VERSION` files are ignored
(they track neither the package version nor the current toolchain).

### D2 — Discovery: workspaces, single packages, orphans

`halyard-discover`'s walk collects `package.blood` and `workspace.blood`
files. `BloodAdapter::discover`:

- With a root `workspace.blood`: expand `members` against the committed
  tree's directories (`"."` = root, `*` = one segment, `**` = any
  segments, partial-segment `*` allowed). A members entry with no
  `package.blood` in the committed tree is skipped with a
  `missing-member` discovery warning (the real glotte workspace names
  a gitignored vendored directory); a glob expands over the directories
  that do hold a manifest. A root `package.blood` joins the workspace
  only when `"."` names it.
- Without a `workspace.blood`: the root `package.blood`, when present,
  is the single package; nested `package.blood` files nothing claims
  are skipped (the orphan-manifest posture).
- Malformed manifests fail closed as `E-DISC-MANIFEST` with a new
  `ManifestFormat::Blood` variant (hand-rolled block-literal lexer,
  no new dependency — the Go adapter's precedent).

### D3 — Rows

Each member is one `RawPackage`: name from the manifest (required),
root = member directory, manifest path, `version: None` +
`RawVersionSource::Tag`, `publishable: false`, no version site, the
**repository-level** tag template `v{version}`, and the repo-root
changelog `CHANGELOG.md` (the changelog stage groups releases sharing
one file into one document). `test_deps` become `DepKind::Dev` rows;
`deps` are `Normal`.

Internal edges are the workspace-proven ones: a dep with no source
resolves by name to a member, and `.Path` resolves relative to the
package root to a member directory. `.Blood` and `.Git` rows stay
external.

### D4 — One release per repository: a discovery-level Fixed group

Because one `vX.Y.Z` tag releases every package in the repository,
discovery puts all Blood packages in a `Fixed` group (`"blood"`, tag
template `v{version}`). The planner's existing group normalization
then raises every member to the strongest bump, so a Blood workspace
plans one shared version and one shared tag by default (no config
needed); `pending_releases` already deduplicates rows sharing a
rendered tag. Other ecosystems in the same repository are untouched
(their default independent group stays as it was).

### D5 — Release/edit seam

`halyard-edit` routes `package.blood` / `workspace.blood` to the
`blood` adapter; the tag-only edit seam fails closed on any patch
(`E-EDIT-PATCHES`) and returns an empty pass verbatim (the Go
adapter's exact posture). The CLI's `ManifestVersionProbe` gains the
`blood` arm returning `None` (HEAD fallback). `package.lock` is not a
`LOCKFILE_TARGETS` entry: its rows never carry workspace member
versions.

### D6 — Layering and wire-up

New crate `halyard-eco-blood` (layer rule: workspace dep `halyard-core`
only; external `semver`), registered in the fixed adapter dispatch
order after Docker, in `Cargo.toml`, the discover/CLI dependency
tables, and the layer table. No plan-schema keys change (the stability
contract, ADR-0055, is untouched); no new error code is needed.

## Consequences

- Positive: a Blood repository — single package or workspace —
  discovers, plans (conventional-commit bumps over the repo-level tag),
  renders the repo changelog, and releases (tag-only) with zero
  configuration; multi-package workspaces plan one shared version and
  one `vX.Y.Z` tag; internal `.Path`/by-name edges feed the cascade.
- Neutral: Blood rows carry no publish decision (`publish: None`, the
  Go shape); `ManifestFormat::Blood` joins the manifest-format enum;
  `E-DISC-NO-PACKAGE`'s display, docs page and `halyard init`'s
  refusal list name the Blood grammar.
- Recorded-open remainders (not silently re-scoped): a `blood`-native
  lockfile patcher is unnecessary (members are not in `package.lock`)
  and no native refresh is wired; `workspace.blood` `grants`/`batches`
  and `package.blood` capabilities are consumed unmodeled (they never
  affect versioning); the `toolchain` pin is parsed and validated but
  no toolchain-version planning exists.
- **Amended 2026-12-29 — the tag phase reconciles tag-only rows.**
  The §11.1 step-2 reconciliation now takes the plan's own release rows
  for version-less packages (`halyard_core::release_state::PlannedRelease`,
  built from `Plan::releases`), so a tag-only package (Blood here, and
  the Go cell with it) is classified exactly like a manifest-versioned
  one: the planned version ahead of the latest matching tag is
  `pending`, `halyard release` creates the `v{version}` tag, and a
  re-run after the tag landed is `tagged` (I1). A package with neither a
  manifest version nor a planned release still owes nothing. The plan's
  version is now the tag phase's input, not just the contract.

## Alternatives considered

- **Use the manifest `version:` row as the version source** (like most
  adapters). Rejected: real Blood repositories do not maintain it —
  glotte's manifest stays at 0.1.0 through tag v0.5.0 and clot has no
  `version:` at all — so planning would compute wrong `from` versions
  and the reconciliation would report every real repo "behind".
- **Per-subdirectory tags** (`{dir}/v{version}`, the Go module
  shape). Rejected: Blood's `github:owner/repo@tag --path dir` pins a
  subfolder package through the repository tag; there is no subdir tag
  grammar.
- **One halyard package per repository** (collapsing the workspace).
  Rejected: it loses per-member dependency edges and names, and the
  workspace root has no identity field to name the collapsed package;
  a Fixed group gives the same one-version-one-tag outcome while
  keeping the real package graph.
