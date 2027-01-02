# HALYARD — Architecture & Multi-Year Master Plan

> **Working name:** `halyard` (binary `halyard`, alias `hly`). Rename freely; nothing below depends on it.
> **Mission:** The fastest, most correct, most pleasant polyglot release engine in the world. Zero-config for Cargo + pnpm + single-package repos, extensible to every ecosystem, with a *Release PR* UX better than release-please and a runtime measured in milliseconds.
> **Audience of this document:** a human tech lead **and** autonomous AI coding agents. Every section is written so an agent can implement it without further questions. Where a decision is open it is marked `DECISION-NEEDED` with a default.

---

## 0. How to read / use this document (Agent Protocol)

1. **Source of truth order:** `§2 Invariants` > `§5 Data model` > `§6–§12 Subsystem specs` > `§17 Milestones` > everything else. If two sections conflict, the earlier wins and you open an ADR.
2. **Task format.** Every milestone task has an ID `M<n>.<k>`. A task is *done* only when its **Acceptance** list passes in CI, including perf gates (§14) and tests (§15).
3. **ADRs.** Any deviation or new decision → `docs/adr/NNNN-title.md` (context, decision, consequences). Never silently deviate.
4. **Never invent facts about external tools/registries.** Items tagged `VERIFY` (e.g., registry APIs, trusted-publishing details, competitor behaviour) must be checked against live docs/real behaviour before coding, and the result recorded in `docs/research/`.
5. **Determinism is a feature.** Same repo state + same config ⇒ byte-identical output. No clock, no randomness, no hash-map iteration order in any output path.
6. **Pure core, effectful shell.** Planning is a pure function (§4). Agents must not add I/O to core crates.
7. **Commit discipline for agents:** small PRs, one task per PR, conventional-commit titles (we dogfood the tool).

---

## 1. Product thesis

### 1.1 What exists, and what we take from each (hypotheses to verify in M0)

| Tool | Steal | Limit we beat |
|---|---|---|
| release-please | Living Release PR; merge ⇒ tag + GitHub Release; manifest mode | Node runtime, API-heavy commit/file inspection, slow on big repos, config-heavy for polyglot |
| release-plz | Cargo-aware cascade, registry-aware diffing, semver-checks integration | Shells out to `cargo metadata`, downloads crate tarballs, rustdoc JSON per crate ⇒ minutes |
| Knope | Hybrid conventional-commits + change files; composable steps | Different perf profile; GitHub API use for PR inspection |
| Cocogitto | Git trailers, templated changelogs, zero API for enrichment | No living Release PR |
| Sampo | Polyglot auto-discovery; action outputs; **resumable partial-failure recovery** | Manual change files as primary input |
| Changesets | Human-written release notes, pre-release mode | JS-only, no commit-derived bumps |

> The competitor weaknesses above come from the seed research and are **unverified**. Milestone M0 turns each into a measured benchmark (`bench/competitors/`). Marketing claims are only made from those numbers.

### 1.2 Differentiators (the "moat")

1. **Single-pass bitset-painted git walk** over a commit-graph, with **trie-guided tree diffing** and a **persistent per-commit cache** ⇒ no-op runs are O(new commits).
2. **Stateless reconciliation** (`manifest version` vs `tags`) instead of fragile trailer/label state ⇒ self-healing, idempotent, resumable.
3. **Plan as a first-class artifact:** `halyard plan --json` is the contract between CLI, Action, PR body, tests, and third-party integrations. Free dry-run, free `explain`.
4. **Zero-config polyglot graph** (Cargo + pnpm/npm, napi-rs/wasm-pack binding links auto-detected).
5. **Minimal forge calls** (≤2 REST calls on the no-op/update path, 0 on exit-early) with ETag/conditional requests.
6. **Smart minimal fetch** (`--shallow-exclude` tag-bounded history, blob-less) so even CI checkout time shrinks.
7. **Open plan spec** (`halyard-plan/v1` JSON schema) so others can build on it.

---

## 2. Invariants (non-negotiable)

| # | Invariant |
|---|---|
| I1 | **Idempotence:** running any command twice on unchanged state is a no-op (no new commits, tags, releases, API writes). |
| I2 | **Resumability:** every multi-step operation (tag, publish, release) can be interrupted at any instruction and re-run to completion without duplicate or corrupted artifacts. |
| I3 | **Determinism:** identical inputs ⇒ byte-identical `Plan`, file edits, PR body, changelog. |
| I4 | **Format preservation:** edits to manifests/lockfiles/changelogs are byte-range patches; untouched bytes never change (comments, ordering, whitespace, EOLs, BOM). |
| I5 | **No unsolicited network:** discovery, planning, applying locally never touch the network. Network is used only by `fetch`, `pr`, `release`, `publish`, and opt-in features. |
| I6 | **No subprocess in the hot path:** planning spawns zero processes. Subprocesses (`cargo`, `pnpm`, `git`) only in explicitly listed *effect* steps with fallbacks. |
| I7 | **Least privilege & safe-by-default:** untrusted text (PR titles, commit messages) is never interpolated into a shell. Overrides (`Release-As`) are honoured only from commits already on the protected base branch. |
| I8 | **Never publish what wasn't planned:** `publish` consumes a verified Plan (hash-checked against HEAD manifests). |
| I9 | **Forge-agnostic core:** GitHub is an adapter, not an assumption. |
| I10 | **`unsafe` is forbidden** except in an allow-listed crate (`halyard-cache` mmap) with Miri/loom coverage. |

---

## 3. System context

```
                       ┌───────────────────────────────────────────────┐
  developer / CI ────► │                 halyard CLI                    │
                       │  plan │ pr │ release │ publish │ check │ ...   │
                       └───────┬───────────────────────────────────────┘
                               │
        ┌──────────────────────┼─────────────────────────────┐
        ▼                      ▼                             ▼
  Snapshot Builder        Planner (PURE)                Effect Executors
  (discover+git walk)  Snapshot+Config → Plan        (apply files, git, forge,
        │                      │                       registries, lockfiles)
        ▼                      ▼                             ▼
  gix / fs / cache       halyard-plan/v1 JSON         GitHub·GitLab·crates.io·npm
```

---

## 4. Core architectural pattern: Functional core / imperative shell

```rust
// halyard-core — NO I/O, no clocks, no env
pub struct Snapshot { pub workspace: Workspace, pub history: HistoryDigest, pub refs: ReleaseRefs }
pub struct Plan     { /* §5.8 */ }

pub fn plan(snapshot: &Snapshot, cfg: &ResolvedConfig) -> Result<Plan, PlanError>;
```

Pipeline (each stage a separate crate/module, each independently testable and benchmarkable):

1. **discover** → `Workspace` (packages, edges, groups)
2. **history** → `HistoryDigest` (per-package list of relevant, parsed commits since base)
3. **plan** → `Plan` (versions, reasons, edits, changelog entries, tags)
4. **render** → `EditSet` (byte patches), PR body, changelog text
5. **apply** → effects (write files, commit, push, PR, tag, release, publish)

`Plan` is serializable, hashable (`blake3` over canonical JSON), and embedded in the Release PR body so later runs can verify and `release`/`publish` can trust it (I8).

---

## 5. Data model (authoritative)

### 5.1 Identity & interning

```rust
#[derive(Copy, Clone, Eq, PartialEq, Hash, Ord, PartialOrd)]
pub struct PkgId(u32);                 // dense index into Workspace.packages
pub struct Interner { /* arena-backed, returns &'static-like Sym(u32) */ }
```
All names/paths are interned once at discovery. Hot loops use `PkgId`/`Sym`, never `String`.

### 5.2 Ecosystem

```rust
#[non_exhaustive]
pub enum Ecosystem { Cargo, Npm /* npm|pnpm|yarn|bun share manifest */, Custom(Sym) }
```
Ecosystems implement the `EcosystemAdapter` trait (§7.3). Built-ins: `cargo`, `npm`. Later (Year 2+): `pypi`, `go`, `maven`, `nuget`, `dart`, `gem`, `docker`, `generic`.

### 5.3 Package

```rust
pub struct Package {
    pub id: PkgId,
    pub name: Sym,
    pub ecosystem: Ecosystem,
    pub root: RelPath,                 // directory, forward-slash, relative to repo root
    pub manifest: RelPath,             // e.g. crates/a/Cargo.toml
    pub version: Version,              // current version in manifest (resolved through inheritance)
    pub version_source: VersionSource, // Local | WorkspaceInherited{ file, key_path } | Dynamic(unsupported)
    pub publishable: bool,             // publish=false / private:true / config
    pub deps: Vec<DepEdge>,            // OUT edges to workspace members only
    pub tag_template: TagTemplate,
    pub changelog: Option<RelPath>,
    pub include: PathFilter,           // which files count as "changes to this package"
    pub group: GroupId,
}

pub struct DepEdge {
    pub to: PkgId,
    pub kind: DepKind,                 // Normal | Build | Dev | Peer | Optional
    pub req: ReqSpec,                  // VersionReq | WorkspaceProtocol(Star|Caret|Tilde|Exact) | Catalog | PathOnly
    pub site: ManifestSite,            // byte span(s) where the requirement is written
}
```

### 5.4 Groups (versioning policy units)

```rust
pub enum GroupPolicy { Independent, Fixed /* same version */, Linked /* same bump level */ }
```
A `Group` also carries the tag template (e.g. `v{version}` for single-package/fixed, `{name}-v{version}` default for independent).

### 5.5 Version & bump

```rust
pub enum Bump { None, Patch, Minor, Major }          // totally ordered
pub struct VersionResolution { pub from: Version, pub to: Version, pub bump: Bump, pub reason: ReasonChain }
```
`Version` wraps `semver::Version` plus ecosystem-specific rendering (PEP 440 later). Strategy trait `VersionStrategy` (`semver`, `calver`, `simple`) — only `semver` ships in v1.

### 5.6 Reason chain (powers `explain`)

```rust
pub enum Reason {
    Commit { oid: Oid, kind: CommitKind, breaking: bool },
    ReleaseAs { oid: Oid, version: Version },
    Changeset { file: RelPath },
    Cascade { via: PkgId, edge: DepKind, why: CascadeWhy }, // RequirementUnsatisfied | PolicyAlways | LockstepGroup
    InitialRelease,
}
pub struct ReasonChain(Vec<Reason>);
```

### 5.7 History digest

```rust
pub struct RelevantCommit {
    pub oid: Oid, pub subject: BString, pub body_range: Range<u32>,
    pub parsed: ConventionalCommit,    // type, scope, breaking, description, footers
    pub pr: Option<u64>, pub author: AuthorRef, pub trailers: SmallVec<[Trailer; 4]>,
    pub touched: PkgBitset,
}
pub struct HistoryDigest { pub per_pkg: Vec<Vec<CommitIdx>>, pub commits: Vec<RelevantCommit>, pub bases: Vec<Option<BaseRef>> }
```
`PkgBitset` = `bitvec`/custom `SmallBitset` (inline up to 128 pkgs, heap beyond). **Do not use a fixed `u64`** (the seed design caps at 64 packages).

### 5.8 Plan (the public contract — `halyard-plan/v1`)

```jsonc
{
  "schema": "halyard-plan/v1",
  "base_branch": "main",
  "head": "9f2c…",                       // commit this plan was computed from
  "plan_hash": "blake3:…",
  "releases": [
    { "package": "core", "ecosystem": "cargo", "from": "0.4.1", "to": "0.5.0", "bump": "minor",
      "tag": "core-v0.5.0",
      "reasons": [ { "type": "commit", "oid": "ab12…", "kind": "feat", "breaking": false } ],
      "changelog": { "file": "crates/core/CHANGELOG.md", "entry_md": "…" },
      "publish": { "registry": "crates.io", "enabled": true } }
  ],
  "edits": [ { "file": "crates/core/Cargo.toml", "patches": [ { "start": 123, "end": 128, "text": "0.5.0" } ] } ],
  "order": ["core", "cli"],              // topological publish order
  "skipped": [ { "package": "docs", "reason": "no_changes" } ]
}
```
Schema published via `halyard schema plan` and checked in CI with `schemars`.

---

## 6. Discovery subsystem (`halyard-discover`)

### 6.1 Topology detection (zero-config)

Order, stop-and-merge semantics:

1. Find repo root = nearest ancestor with `.git` (use `gix::discover`, no subprocess).
2. Read **only if present** (single `read` each, parallel when > 1):
   - `Cargo.toml` → `[workspace] members/exclude/default-members`, `[workspace.package]`, `[workspace.dependencies]`, or single `[package]`.
   - `pnpm-workspace.yaml` → `packages` globs (negations supported) and `catalog(s)`.
   - `package.json` → `workspaces` (npm/yarn/bun) or single package.
   - `halyard.toml` / `.config/halyard.toml` (overrides).
3. Merge into one `Workspace`. If neither a workspace nor multiple packages exist → **single-package mode**: tag `v{version}`, changelog at root.

### 6.2 Performance requirements
- **Never** run `cargo metadata`. Parse manifests directly.
- Glob expansion: build a single `globset` over member patterns and walk with `ignore::WalkBuilder` **parallel**, pruning at `target/`, `node_modules/`, `.git/`, and any path excluded by `.gitignore` *only when walking the filesystem*. For committed-tree discovery (CI), prefer enumerating the **git tree at HEAD** (no FS walk at all) — see §8.6.
- Parse `Cargo.toml` with `toml_edit` (spans enabled) in a `rayon` scope only when package count > 16; otherwise sequential (thread startup ≈ cost of parse).
- Memory budget: manifests are read into one arena `Bytes` pool; edit sites are `(file_idx, Range<u32>)`.

### 6.3 Cargo specifics (must all be tested)
- `version.workspace = true` → resolve through `[workspace.package].version`; edit goes to the **workspace** manifest, once, and all inheriting packages are one lockstep unit automatically.
- Dependency requirement forms: `dep = "1.2"`, `{ version, path }`, `{ workspace = true }` → edge resolved via `[workspace.dependencies]` whose requirement site is the edit location.
- Renames (`package = "real-name"`), `[target.'cfg(..)'.dependencies]`, `[build-dependencies]`, `[dev-dependencies]` (dev edges don't force cascades by default, configurable).
- Optional deps / `dep:` features, `[patch]`/`[replace]` ignored with a warning.
- `publish = false` or `publish = ["other-registry"]`, `package.metadata.halyard` overrides.
- Cargo.lock v3/v4 (§9.2). Virtual workspaces. Nested workspaces (detect, error with guidance). Packages without `version` (treated as unpublishable, warn).

### 6.4 npm/pnpm specifics
- Dependency fields: `dependencies`, `devDependencies`, `peerDependencies`, `optionalDependencies`.
- Protocols: `workspace:*`, `workspace:^`, `workspace:~`, `workspace:1.2.3`, `catalog:` / `catalog:name`, `file:`/`link:`.
- `private: true` ⇒ not publishable (still versioned if configured).
- pnpm `publishConfig`, `files`, provenance flags are *read* (not interpreted) and passed to the publish step.
- Preserve indentation (detect 2/4/tab), trailing newline, key order. Use a **lossless JSON parser** with spans (`biome_json_parser`, or a small hand-written span scanner — `DECISION-NEEDED`, default: hand-written scanner, ~400 LOC, fuzzed).

### 6.5 Polyglot linking (auto, with `explain`)
Link rules (each emits an edge `Cargo → Npm` or `Npm → Cargo`, visible via `halyard graph`):

| Rule | Heuristic |
|---|---|
| napi-rs | `package.json` has `napi` key or `@napi-rs/cli` dep **and** sibling/pointed `Cargo.toml` with `crate-type = ["cdylib"]` |
| wasm-pack / wasm-bindgen | npm package dir contains/consumes `pkg/` output of crate; or crate has `wasm-bindgen` + `package.json` in same dir |
| Explicit | `halyard.toml: [[link]] from = "crate-x" to = "@scope/pkg" mode = "lockstep" \| "cascade"` |
| Path/workspace | npm dep using `workspace:` to a package whose dir also contains a Cargo.toml |

Default mode: **cascade** (bump to the dependent is at least `patch`). `lockstep` ⇒ same version (bindings pattern). Platform sub-packages for napi (`npm/*`) are auto-grouped lockstep with the main package.

### 6.6 Output
`Workspace { packages, topo_order, scc_cycles, edges_in/out CSR, trie }` where the **path trie** (§8.4) is built here.

Cycle policy: dev-dependency cycles are allowed (Cargo allows them); other cycles → `E-GRAPH-CYCLE` with a printed cycle path.

---

## 7. Extensibility architecture

### 7.1 Crate layout (Cargo workspace)

```
halyard/
├─ crates/
│  ├─ halyard-core/        types, Plan, planner (pure) — #![no_std]-friendly where practical
│  ├─ halyard-version/     semver policy (0.x rules, prerelease channels), Bump algebra
│  ├─ halyard-conventional/ hand-written zero-alloc conventional-commit + trailer parser (winnow)
│  ├─ halyard-discover/    topology + manifests → Workspace
│  ├─ halyard-eco-cargo/   EcosystemAdapter for Cargo (toml_edit spans, Cargo.lock patcher)
│  ├─ halyard-eco-npm/     EcosystemAdapter for npm/pnpm (JSON spans, pnpm-lock handling)
│  ├─ halyard-eco-pypi/    EcosystemAdapter for PyPI/uv (toml_edit spans, PEP 440 strategy, M8 step 1+2)
│  ├─ halyard-eco-gomod/   EcosystemAdapter for Go modules (hand-rolled go.mod/go.work lexer, tag-only planning, subdir tags, M8)
│  ├─ halyard-eco-maven/   EcosystemAdapter for Maven (hand-rolled pom.xml scanner, parent inheritance, semver-canonical versions, M8)
│  ├─ halyard-eco-nuget/   EcosystemAdapter for NuGet (hand-rolled .csproj scanner, pack-slot versions, semver-canonical spellings, M8)
│  ├─ halyard-eco-dart/    EcosystemAdapter for Dart/pub (hand-rolled pubspec.yaml scanner, pub workspaces, semver-canonical versions, M8)
│  ├─ halyard-git/         gix integration: refs, painter walk, trie tree-diff, fetch planner
│  ├─ halyard-cache/       persistent mmap per-commit cache (only crate permitted `unsafe`)
│  ├─ halyard-changelog/   minijinja templates, Keep-a-Changelog/default styles, merge of change files
│  ├─ halyard-edit/        EditSet (byte patches), atomic apply, EOL/BOM handling
│  ├─ halyard-forge/       trait Forge + MemoryForge/PreviewForge + the §11.1 machine + transport vocabulary
│  ├─ halyard-forge-github/ GitHub REST adapter (M4.1b) + App-JWT auth (M4.1c) + ureq transport
│  ├─ halyard-forge-gitlab/ GitLab REST adapter (M7 step 1, ADR-0049) + ureq transport
│  ├─ halyard-registry/    crates.io + npm + PyPI clients (sparse index polling, existence checks)
│  ├─ halyard-publish/     topological publisher (layers, resume, visibility wait, auth + OIDC trusted publishing)
│  ├─ halyard-plugin-host/ WASM component-model host over the `halyard:plugin` world (M9 step 1, ADR-0075)
│  ├─ halyard-config/      halyard.toml + JSON Schema, layered resolution, env overrides
│  ├─ halyard-cli/         clap, miette, output formats (human/json/github-actions)
│  ├─ halyard-test-support/ git fixture builder, mock forge, golden helpers
│  └─ xtask/               codegen (schemas), bench orchestration, release of halyard itself
├─ bench/  corpus/  fuzz/  docs/{adr,research,errors}/
```

*(As-built note, 2026-11-26 (ADR-0056): the 23-member workspace is
this list plus the M8 step 1+2 adapter `halyard-eco-pypi` (PyPI/uv
discovery + edit + publish argv, the registry's `PyPi` JSON-API probe
joining the routing map); `halyard-forge-forgejo`/`-bitbucket` (ADR-0050/0051)
and `halyard-forge-gitlab`'s M7 slices landed in their sessions. The
one remaining planned-but-unbuilt slot — `halyard-plugin-host`
(Year 2) — lands with its milestone and is absent rather than stubbed;
`halyard-action` (the §12 action-output seam, ADR-0037) joined in its
session; `docs/` carries `adr/`,
`research/` and `errors/` — no `spec/` — and the `action/` directory
landed with the composite distribution (M5.4's own-artifact slice,
ADR-0052: `action/action.yml` + `.github/workflows/release.yml`,
pinned to `halyard_action::distribution` by `cargo run -p xtask --
check-release`).)*
```

*(As-built note, 2026-11-26 (ADR-0057): the workspace's 24th member is
the M8 **Go modules** adapter `halyard-eco-gomod` — the hand-rolled
`go.mod`/`go.work` lexer (offset-preserving comment blanking, the
VERIFIED grammar in `docs/research/go-module-grammars.md`), tag-only
rows (`RawVersionSource::Tag`/`VersionSource::Tag`, no version site,
`publishable = false`), the planner's tag-only materialization (the
release base tag carries `from` per §8.2; `Ecosystem::is_tag_only()`
gates the path, and `halyard_core::package::major_version_suffix`
backs the `/vN` release guard the adapter re-exports), and the
per-package subdir tag templates (`v{version}` at the root,
`{dir}/v{version}` elsewhere — the shared appendix-A.3 grammar, no
Go-specific syntax). A Go release row carries `publish: None` — the
plan contract's no-registry-decision shape; there is no `go` registry
name, publish-effect arm or auth arm to invent.)*

*(As-built note, 2026-11-26 (ADR-0058): the workspace's 25th member is
the M8 **Maven** half of the Maven/Gradle cell — the `halyard-eco-maven`
adapter (the hand-rolled pom.xml scanner, the VERIFIED grammar in
`docs/research/maven-pom-grammars.md`), recursive aggregator discovery
(`<modules>`, the documented parent-coordinates match refusing
mismatches), parent inheritance through the existing
workspace-inheritance machinery (one edit site, on the aggregator pom),
the semver-canonical version strategy (ADR-0056's fail-closed
discipline — Maven qualifier forms that parse as semver stay canonical,
two-component and property-reference spellings are warned and never
rewritten), the coordinate-proven internal edges (a `<dependency>`
whose (groupId, artifactId) names a member), the byte-preserving edit
seam (read-back verified), the `pom.xml` routing in the apply manifest
map, the tag-target probe's explicit `maven` arm, and the publish
posture: rows carry `publishable = false` until a `mvn` argv grammar
exists — the planner's registry arm names `maven-central`, the engine
records the `publish_disabled` skip, no tool is spawned. The **Gradle**
half of the cell stays the recorded-open remainder (a
`build.gradle(.kts)` version is arbitrary Groovy/Kotlin build code —
extracting one without an evaluated, VERIFIED grammar would guess),
with the corpus-lane replay and the `mvn deploy` argv arm.)*

*(As-built note, 2026-11-26 (ADR-0059): the workspace's 26th member is
the M8 **NuGet** cell — the `halyard-eco-nuget` adapter (the
hand-rolled SDK-style `.csproj` scanner, the VERIFIED grammar in
`docs/research/nuget-grammars.md` from `learn.microsoft.com`), the
documented identity chain (`PackageId` → `$(AssemblyName)` → the
manifest file stem), the pack-slot version strategy (`PackageVersion`
→ `Version` per the pack target's documented resolution; the
ADR-0056 fail-closed discipline — NuGet spellings like `1.0.0.0` and
the `VersionPrefix`/`VersionSuffix` composite are warned and never
rewritten), the path-proven internal edges (`<ProjectReference
Include>` naming a member manifest; `<PackageReference>` stays
registry-resolved), the conditioned-value taints (conditions are
evaluation semantics — consumed unmodeled with warnings), the
byte-preserving edit seam (read-back verified), the `*.csproj` routing
in the apply manifest map, the tag-target probe's explicit `nuget`
arm, and the publish posture: rows carry `publishable = false` until a
`dotnet` argv grammar exists — the planner's registry arm names
`nuget.org`, the engine records the `publish_disabled` skip, no tool
is spawned. The `dotnet pack`/`dotnet nuget push` argv arm, the
nuget.org probe, the non-`.csproj` project types and the corpus-lane
replay stay the recorded-open remainders.)*

*(As-built note, 2026-11-27 (ADR-0060): the workspace's 27th member is
the M8 **Dart/pub** cell — the `halyard-eco-dart` adapter (the
hand-rolled `pubspec.yaml` scanner, the VERIFIED grammar in
`docs/research/dart-pub-grammars.md` from `dart.dev/tools/pub`), the
pub-workspace discovery (the root's `workspace` entries walked
recursively — nested workspaces per the documented *"Pub discovers auth
and api through the workspace entry of the server package"* — members
gated on `resolution: workspace`, the documented `packages/*` glob
expanded over the committed tree, the stray-file refusal scoped to
pubspecs **between** the root and a member), the three-number semver
version strategy (ADR-0056's discipline — every pub spelling the plan
contract's semver parses is canonical; two-component spellings are
warned and never rewritten), the two-proven internal edges (a dep
**naming** a member — *"they will automatically resolve to the one in
the workspace, regardless of the source"* — and a `path:` dep whose
resolved path names a member manifest), the byte-preserving edit seam
(read-back verified; only the `version` value span is the slot), the
`pubspec.yaml` routing in the apply manifest map, the tag-target
probe's explicit `dart` arm, and the publish posture: rows carry
`publishable = false` until a pub.dev auth grammar exists — the
documented pub environment surface (`PUB_CACHE`, `PUB_HOSTED_URL`)
carries **no token variable**, so there is no auth arm to wire; the
planner's registry arm names `pub.dev`, the engine records the
`publish_disabled` skip, no tool is spawned (the VERIFIED
`dart pub publish` argv stays the recorded-open remainder alongside
the pub.dev probe arm, the `dart pub get` lockfile refresh, the glob
superset beyond the single-`*` form, and the corpus-lane replay).)*

*(As-built note, 2026-11-27 (ADR-0062): the workspace's 29th member is
the M8 **`generic`** cell — the `halyard-eco-generic` adapter (the
config-declared escape hatch: `[[generic]]` entries in `halyard.toml` —
`name`/`file`/`pattern` — validated at load with the new `E-CFG-GENERIC`
code; the locator pattern compiles under the `regex` crate's syntax and
carries exactly one capture group named `version`, the VERIFIED
prior-art grammar in `docs/research/generic-version-files.md`), the
config→discovery channel made real (`DiscoverInput.generic`; the shell
resolves config **before** discovery and feeds `[[link]]` entries
through the same channel — the surface had been resolved-but-unwired
since M4.7), the semver-canonical capture strategy (ADR-0056's
fail-closed discipline — non-parseable captures are warned, no edit
site, never rewritten), the no-publish-decision row shape (`publish:
None` — the plan names no registry for the generic ecosystem, and
inventing one is precisely what the escape hatch must not do; the
engine records the `no_publish_contract` skip), and the xtask layer
rule (`halyard-eco-generic`: core + `semver` + `regex`;
`halyard-config` consciously gains `regex`; 29 crates ✓). The
multi-file package form, shared version files, multiple-match
grammars, and the corpus-lane replay stay the recorded-open
remainders.)*

*(As-built note, 2026-11-27 (ADR-0063): the workspace's 30th member is
the M8 **`Docker image tags`** cell — the `halyard-eco-docker` adapter
(the hand-rolled `Dockerfile` scanner — offset-preserving comment
skipping and continuation joining, the VERIFIED grammar in
`docs/research/docker-image-tags.md` from the Dockerfile reference and
the OCI Image Spec's annotations table), the per-file package row shape
(every `Dockerfile` in the committed tree is a standalone package row —
the ADR-0061 RubyGems shape), the identity chain (the OCI
`org.opencontainers.image.title` label → the containing directory's
name → the manifest path; collisions ride the orchestrator's
`E-DISC-DUPLICATE` refusal), the OCI version-label strategy
(`org.opencontainers.image.version` — *"version of the packaged
software"* — is the edit site; only semver-parseable values are
canonical per ADR-0056's fail-closed discipline — every other spelling
is warned, unpublishable, never rewritten; a `FROM` row's tag names the
**base** image and is consumed unmodeled; Docker's own override rule
(*"the most-recently-applied value overrides any previously-set
value"*) makes the LAST version label the site, superseded rows warn),
the byte-preserving edit seam (read-back re-scan verified; the verify
pins the text, never the offset), the `Dockerfile` routing in the apply
manifest map, the tag-target probe's explicit `docker` arm, and the
publish posture: rows carry `publishable = false` until a
`docker build`/`docker push` argv grammar exists (building and pushing
an image spawns the local daemon) — the planner's registry arm names
the documented default registry host `docker.io` (an unqualified
`docker pull debian` resolves to `docker.io/library/debian:latest`),
the engine records the `publish_disabled` skip, no tool is spawned. The
xtask layer rule (`halyard-eco-docker`: core + `semver`; 30 crates ✓).
The suffixed/`-f` manifest variants, stage-reachability modeling
(multi-stage labels reaching the final image only through a
`FROM`-based chain), the argv arm, the docker.io probe, and the
corpus-lane replay stay the recorded-open remainders.)*

*(As-built note, 2026-12-28 (ADR-0064): the workspace's 31st member is
the M8 **Blood language** cell — the `halyard-eco-blood` adapter (the
hand-rolled `package.blood` / `workspace.blood` block-literal parser,
the VERIFIED grammar in `docs/research/blood-manifests.md` from `blood
guide packages` on toolchain 0.0.25 and the real `elcoosp`
repositories), the tag-only repository-tag versioning (`v{version}`
evaluation at the repository root for every workspace member — Blood
has no registry: *"push it to Git and tag it (`git tag v0.1.0 && git
push --tags`). Others add `github:owner/mylib@v0.1.0`, with `--path`
for a folder in a bigger repository."* — and the optional manifest
`version:` row is not maintained in the real libraries), the member
glob expansion (`pkg/*` one level, `pkg/**` all, `.` the root; a
members entry with no committed manifest is skipped with a
`missing-member` warning), the workspace-proven internal edges
(no-source deps by member name, `.Path` resolved relative to the
package root; `.Blood` and `.Git` pins stay external), the discovery-
level **fixed** Blood group so a workspace plans one shared version and
one tag per release, the repo-root `CHANGELOG.md`, the tag-only
fail-closed edit seam (`package.blood`/`workspace.blood` routed to
`blood`; the tag-target probe's explicit `blood` arm returns `None`),
and the no-publish-decision row shape (`publish: None`, the Go shape).
The xtask layer rule (`halyard-eco-blood`: core + `semver`; 31 crates
✓). A `blood`-native lockfile patcher (members never appear in
`package.lock`), `grants`/`batches` modeling, and toolchain-version
planning stay the recorded-open remainders.)*

### 7.2 Dependency rules (enforced by `cargo-deny` + a custom `xtask check-layers`)
`core` depends on nothing but `semver`, `smallvec`, `bstr`, `blake3`, `serde`. `eco-*`, `git`, `forge`, `registry` depend on `core` only. `cli` depends on all. No crate depends on `cli`.

### 7.3 Ecosystem adapter trait

As-built signature set (M3.2; the M1.9-era sketch differed — the edit
subset routes per-file patches rather than a whole-workspace pass, which
keeps the adapters pure and testable):

```rust
pub trait EcosystemAdapter: Send + Sync {
    fn id(&self) -> &'static str;
    /// Identify member manifests given the repo's committed tree or FS. Pure parse, no process spawn.
    fn discover(&self, ctx: &DiscoverCtx) -> Result<Vec<RawPackage>, DiscoverError>;
    /// Re-apply the plan's byte patches for ONE manifest semantically (M3.1/M3.3).
    fn edit_versions(&self, file: &RelPath, content: &[u8], patches: &[PlanPatch]) -> Result<EditOutcome, EditFailure>;
    /// Patch ONE lockfile for the plan's version moves (M3.2, §9.2); decline to
    /// `NeedsNative` when cargo-identical bytes cannot be guaranteed.
    fn patch_lockfile(&self, file: &RelPath, content: &[u8], changes: &[LockfileVersionChange])
        -> Result<LockfileOutcome, LockfileFailure>;
    /// Native refresh fallback (effect step; spawns the ecosystem tool; the
    /// caller verifies only workspace members moved, §9.2 rule 4).
    fn refresh_lockfile_native(&self, ws_root: &Path) -> Result<(), NativeRefreshError>;
    // `publish`/`published` (§13) join the trait with their engines in M5:
    // a trait method without an end-to-end implementation would be a stub.
}
```
Year-2 plugin system (WASM component model, WIT interface mirroring this trait) lets third parties ship adapters without recompiling.

---

## 8. Git engine (`halyard-git`) — the performance heart

### 8.1 Requirements
- Use `gix` with **minimal features** (`default-features = false`, enable only `revision`, `blob-diff`/tree-diff as needed, `max-performance-safe`). No `git2`, no `libgit2`, no `git` subprocess in planning. *(As-built note, 2026-11: `max-performance-safe` no longer exists in gix 0.90 — the shipped minimal functional set is `features = ["sha1"]`, no network client, no index, no worktree machinery; see `crates/halyard-git/Cargo.toml`.)*
- Must handle: shallow clones (detect and emit actionable error or auto-deepen), partial (`--filter=blob:none`) clones, packed-refs, commit-graph (v1 with generation numbers v2), alternates, worktrees, submodules (ignored).

### 8.2 Resolving base refs
For each package, find the latest *release tag* reachable from HEAD:
1. Enumerate refs once (`packed-refs` + loose) under `refs/tags/`.
2. Match names against compiled tag templates using one **Aho-Corasick / prefix-trie** pass (templates like `{name}-v{version}`, `v{version}`, `@scope/name@{version}`).
3. Parse version with semver (ignore invalid), group by package.
4. Candidates sorted descending; choose first whose commit is an ancestor of HEAD (ancestor test via generation numbers; `O(1)` rejection when `gen(tag) > gen(head)`).
5. Annotated tags are peeled once; peel results cached by tag OID.
6. Packages with no tag ⇒ `Base::Initial`.

### 8.3 The painter walk (replaces the seed's "u64 bitmask until zero")

The seed algorithm terminates when each package's tag has been *encountered* while walking from HEAD. That is **incorrect on non-linear history** (merge commits can reach a tag via one parent while commits on another parent are still unreleased). The correct generalization is Git's own `rev-list HEAD ^tagA ^tagB…` computed **once for all packages** with per-commit bitsets:

```text
flags: Map<Oid, PkgBitset>     // bit i set ⇒ commit is reachable from base_i (STALE for pkg i)
heap : MaxHeap<(generation, commit_time, oid)>
push(HEAD, flags=∅)
for each pkg i with base: push(base_i, flags={i})        // paint
ALL = bits of packages that have a base
loop:
  pop c with highest (generation, time)
  if flags[c] ⊇ ALL and heap contains only commits with flags ⊇ ALL: break    // "everybody uninteresting"
  fresh_for = (ALL_PKGS \ flags[c])                       // packages for which c is NEW (includes Initial pkgs)
  if fresh_for ≠ ∅: emit c with fresh_for to the diff stage
  for parent p of c: flags[p] |= flags[c]; push p if first visit or flags grew (re-propagate)
```
Correctness requires processing in **non-increasing generation order**. With a commit-graph (gen numbers) a commit is popped only after all its children ⇒ flags final ⇒ single pass. Without commit-graph: compute generation lazily with memoized DFS over the *visited frontier* or, as fallback, use Git's date-slop heuristic and mark the result `degraded` (warn). `halyard doctor` suggests `git commit-graph write --reachable --changed-paths`.

Complexity: O(commits strictly between HEAD and the *oldest relevant* base + frontier slop). For packages with `Base::Initial` the walk goes to root; mitigated by `initial_release.max_commits` config (default 10 000) and by the cache.

### 8.4 Path → package mapping: trie-guided tree diff

The seed claimed "O(1) per file"; a prefix trie is O(path depth). We do better by **never enumerating files** for unaffected subtrees:

1. Build a trie of package roots (and *global* paths such as root `Cargo.lock`, `Cargo.toml`, `pnpm-workspace.yaml`, configured `shared_paths`).
2. For commit `c` and first parent `p` (see merge policy §8.5) compare `tree(c)` vs `tree(p)`:
   - Walk the two trees **in lockstep, restricted to trie nodes**. If entry OIDs are equal ⇒ prune. If they differ and the path is a trie node ⇒ descend. If the path is inside a package root ⇒ collect **only** differing paths there (for `include`/`exclude` filtering), else mark the package touched.
   - Entries outside any trie node (e.g. `docs/`, `.github/`) are never opened.
3. Memoize `(tree_oid_c, tree_oid_p, trie_node_id) → PkgBitset` in a small LRU (sibling commits often share subtrees).
4. If commit-graph contains **Bloom changed-path filters** (`--changed-paths`), consult them first: a negative for all package-root prefixes ⇒ skip the tree comparison entirely.
5. Per-package `include`/`exclude` globs (e.g. ignore `**/*.md`, `tests/**`, `benches/**`) compile into a `globset` evaluated only on already-changed paths inside that package.

Blobs are **never read** in this stage ⇒ works with `--filter=blob:none` clones.

### 8.5 Merge commits & history shapes (configurable `merge_policy`)
- Default `first_parent_diff = true` for squash/rebase-merge repos: each commit is diffed against its first parent. For true merge commits, the merge commit itself is **not** counted as a change (its constituent commits are walked individually); the merge *message* is parsed only if it is a conventional commit and `count_merge_messages = true`.
- Reverts: `revert:` / `Revert "…"` commits cancel a prior commit within the same window when `This reverts commit <oid>` matches; otherwise treated as `fix`.
- Squash-merge PR numbers: regex-free scan for trailing `(#NNN)` in subject (byte scan from the end).
- Fixup/autosquash commits ignored (`fixup!`, `squash!`).

### 8.6 Reading content at HEAD without a working tree
Discovery in CI reads the manifest blobs from `HEAD`'s tree via `gix` (ODB read, mmap) — uniform with local mode where the working tree is authoritative (dirty tree ⇒ warn, `--allow-dirty`).

### 8.7 Persistent cache (`halyard-cache`)
- Location: `$GIT_DIR/halyard/cache/v1/`. Append-only, mmap'd, versioned header, checksummed records.
- Key: `blake3(commit_oid ‖ layout_hash ‖ config_hash)`; Value: `{ touched: PkgBitset, parsed_commit_header_offsets }`.
- `layout_hash` = hash of trie (package roots + includes). Package layout changes invalidate cleanly.
- Safe to delete; concurrent processes use advisory locking; corrupted records are skipped, never fatal.
- In CI, optionally persisted by `actions/cache` or by the Action's built-in cache restore (§12).

### 8.8 Smart minimal fetch (`halyard fetch`, used by the Action)
Goal: make CI checkout ≈ proportional to unreleased history.
1. `git ls-remote --tags origin` (one cheap round trip) → compute per-package latest tag.
2. `git fetch --filter=blob:none --no-tags origin <base-branch> <selected tag refs>` with `--shallow-exclude=<tag>` for each selected base tag (multiple allowed). `VERIFY` server support/behaviour on GitHub, GitLab, Gitea.
3. Fall back to `--deepen` loops, then to full fetch.
4. Never use `--filter=tree:0` (planning needs trees).

*(As-built note, 2026-11-14: the fetch subsystem ships as `halyard_git::fetch` — the pure planner (`latest_tags_for`, `deepen_boundaries_for`, `plan_fetch`, `fetch_attempts`, all resolving templates through the planner's own `effective_template` rule so fetch, plan and tag phase cannot disagree) and the live `TagFetcher`/`GixTagFetcher` effect (probe → select → classify → one fetch, full-fetch fallback, I1-idempotent). Three recipe points were settled empirically and pinned by tests (ADR-0016): the shallow machinery rides only on shallow repositories (on a complete clone `--shallow-exclude` fails the whole fetch with `no commits selected for shallow requests`); the exclude boundary is each package's **previous** release tag (excluding the fetched tag itself swallows the request — probed, exit 128); and the §17 M4.6 corpus checkout-time acceptance stays deferred to the corpus lane. There is no preview adapter by design — the remote listing is the one input an offline forecast cannot have; `fetch` therefore has no `--dry`. The `--deepen` loops of step 3 stay deferred; the terminal fallback is the documented full fetch of the same refs.)*

---

## 9. Mutation subsystem: edits, lockfiles, changelogs

### 9.1 `EditSet` (halyard-edit)
```rust
pub struct Patch { pub start: u32, pub end: u32, pub text: SmolStr }
pub struct EditSet { files: IndexMap<RelPath, FilePatches> }   // sorted, non-overlapping, validated
```
- Patches are computed from parser spans, applied right-to-left, verified by **re-parse + semantic check** (the new version is read back and compared to the plan) before writing.
- Write protocol: write temp file in same dir → fsync → rename; Windows-safe (retry on `ERROR_ACCESS_DENIED`). Preserve file mode and line endings (CRLF detected per file).
- All edits across files are staged in memory; either all apply or none (rollback by keeping originals).

### 9.2 Cargo.lock
Direct patch rules (must match what `cargo` would write; **differentially tested** in CI against `cargo update -w --offline`):
1. For each bumped *workspace member without `source`*, rewrite its `[[package]]` `version`.
2. For dependents referencing it as `"name version"` (only emitted by Cargo when the name is ambiguous), rewrite the version string; plain `"name"` entries need no change.
3. Handle lockfile `version = 3|4`, checksum-less path packages, alt registries.
4. If anything is unrecognized or a requirement change would alter resolution (a dependency's *external* req changed), return `NeedsNative` ⇒ run `cargo update --workspace --offline` (effect step) then re-verify only workspace members changed.

### 9.3 pnpm-lock.yaml
- `workspace:` deps are recorded as `link:` with no version ⇒ typically **no lockfile change** needed. Detect precisely which importers record a `specifier` that changed (e.g., `workspace:^` replaced by explicit range configs, `catalog:` entries) and patch only those spans with a **lossless YAML span scanner** (restricted to the `importers:` and `catalogs:` sections).
- Else fall back: `pnpm install --lockfile-only --offline` **only if** at least one npm manifest changed in a way the patcher could not cover. Also support `package-lock.json`, `yarn.lock`, `bun.lock` in Year 2 (native fallback only at first).

### 9.4 Changelog (halyard-changelog)
- Template engine: `minijinja` (compiled once, embedded defaults + user override path).
- Built-in styles: `keep-a-changelog`, `conventional` (grouped by type), `compact`, `github-release-notes`.
- Sections: configurable type→section map (`feat`→"Features", `fix`→"Bug Fixes", `perf`, `refactor` (hidden by default), `docs` (hidden)…), "⚠ BREAKING CHANGES" always first.
- Enrichment **without API calls**: PR numbers from subjects, authors from commit headers, trailers (`Co-authored-by`, `Reviewed-by`, `Release-Note`, `Fixes #n`), compare links computed from tag names + remote URL.
- Insert position: after a stable marker (`<!-- halyard:insert -->`) or after the title block; idempotent (re-run replaces the unreleased section only).
- Optional **change files** `.halyard/changes/*.md` (front-matter: `packages: {core: minor}`), merged into notes, consumed on release.

*(As-built note, 2026-11: the shipped styles are `keep-a-changelog`, `conventional`, `compact` and `github-release-notes` — the last through the notes pipeline (`release_notes.rs`): `compare_url` normalizes the four GitHub remote shapes into a compare link (foreign forges render none — no guessed shapes), `render_release_notes` renders the plan's entry preview and `render_release_notes_for_version` extracts the package changelog's own version section (the tag phase's `create_release` payload, §11.1 — the merged release PR wrote the section). The §9.4 user-template path (`minijinja`) shipped with the M4.1b session. The change-files input (ADR-0028) shipped as the M3.5 completion: the TOML-style grammar `packages = { core = "minor" }` (the architecture's colon spelling above is illustrative), parsed in `halyard-changelog::change_files`, the explicit bump replacing the commit-derived level in the planner's `direct_bumps` (§10.1 precedence below), the notes merging verbatim into the plan's changelog preview (one merge point feeding the §11.3 body, the CHANGELOG.md write and the `create_release` payload), unknown names refusing with `E-PLAN-CHANGE-FILE`. "Consumed on release" is the maintainer's contract: the plan never deletes files, so landing a release means removing the consumed files — a leftover file keeps proposing its bump, deterministically.)*

---

## 10. Versioning & cascade engine (`halyard-version`, planner)

### 10.1 Bump derivation
Precedence (highest wins, per package): `Release-As` footer > change-file explicit bump > conventional commits > cascade > none.

Conventional mapping (configurable): `feat`→minor, `fix`/`perf`→patch, any `!`/`BREAKING CHANGE`→major, others→none (or patch with `bump_unknown = "patch"`).

### 10.2 0.x policy
`pre_major`: `{ breaking → minor, feat → patch }` toggles replicate release-please's `bump-minor-pre-major` / `bump-patch-for-minor-pre-major`. Default **Cargo-compatible**: in `0.y.z`, `y` is the breaking axis.

### 10.3 Prerelease channels
`1.2.0-rc.3`, `-beta.n`, `-alpha.n`; promotion `rc → stable` drops suffix. Branch-bound channels (`next` branch ⇒ `rc`). Counter derived from existing tags — no state file.

*(As-built note, 2026-11 (ADR-0025, M5.6 step 1): the channel policy ships
as `[versioning].channel` — one semver identifier, validated at resolve
time (`E-CFG-CHANNEL`) — and the planner applies it end-to-end:
`materialize_versions` is train-aware (an active train = the release
base tag is a prerelease; non-breaking steps are absorbed into the
train's committed triple, a breaking step opens a new base),
`promote_pending_stable` fills the promotion gap when the key is
removed with nothing new landed, and `channelize_targets` derives the
counter from the release base's and the manifest's own versions before
requirement rewrites (dependent manifests carry the exact prerelease
triple). `Release-As` targets are exempt; channels are parallel tracks,
not an order (`rc.1` → `beta.1` is a legal switch); `config_hash`
includes the channel. The tag phase and §11.1 reconciliation needed no
changes — they already compare full semver versions. The algebra moved
to `halyard-core::bump` (ADR-0008 precedent) with `halyard-version`
re-exporting unchanged. Step 2 (same ADR): branch-bound channels ship
as `[versioning].channel_branches = { next = "rc" }` — branch name →
channel, validated at resolve time, merged per-key low→high; the shell
resolves the checked-out branch (`GITHUB_HEAD_REF` wins, detached HEAD
plans with the default) in `context()` *before* the cache key is
computed, so the §8.7 `config_hash` carries the effective channel and
`next` (bound `rc`) and `main` (stable) never share attributions. The
`ResolvedConfig::channel_for_branch` resolution is pure — the caller
owns the branch lookup. Step 3 (ADR-0026, M5.6 continued): the
per-package override ships as `[[package]] channel = "rc"` — exact-name
matched like `release = false`, validated at resolve time into
`ResolvedConfig::package_channels` (an invalid value or a name-less
override is `E-CFG-CHANNEL` naming the package), merged low→high with
later entries winning. `PlanConfig::channel_for_package` is the one
resolution point (override > branch binding > default); the three
channel decision points — the active-train absorption rule, promotion
(now per package: a trained package continues its train while a
channel-less package promotes) and `channelize_targets` — consult it,
so a mixed repo plans each package on its own policy in one pass. The
override rides `config_hash`; the frozen wire format needed no change.
Step 4 (ADR-0027, M5.6 completion): the maintenance-branch half ships as
`[versioning].maintenance_branches = ["1.x", "1.2.x"]` — each entry is
the literal branch name AND the pinned line (`MAJOR.x` /
`MAJOR.MINOR.x`), validated at resolve time (`E-CFG-MAINTENANCE`),
merged per-key low→high. `ResolvedConfig::maintenance_line_for(branch)`
is pure; the shell resolves the checked-out branch in `context()` and
applies the pin *before* the cache key, so a pinned branch and the
default branch never share attributions. The planner's guard
(`enforce_maintenance_line`) runs ONCE over the final targets — the
channelized triple is what is checked — and refuses a target that
leaves the line (`E-PLAN-MAINTENANCE`, the package, line and target
named) instead of clamping; `Release-As` stays exempt; the §10.2
pre-major remap applies first (on `0.1.x` the remapped `0.2.0` still
leaves the line and refuses).)*

### 10.4 Cascade (dependency-aware)
Processed in **reverse topological order** with SCC handling:
- Dependent `D` of bumped `U` is bumped (`patch` default) iff **(a)** `D`'s requirement on `U` no longer admits `U.new` (e.g. `^0.4` and `U` → `0.5.0`), or **(b)** `cascade = "always"` for normal deps of publishable crates (released artifact would otherwise embed a stale internal dep), or **(c)** group policy requires it.
- `workspace:*`/path-only deps don't "mismatch" but `(b)` still applies to the *published* manifest.
- The requirement text is rewritten minimally preserving operator style: `^0.4`→`^0.5`, `=0.4.1`→`=0.5.0`, `"0.4"`→`"0.5"`, `~1.2.3`→`~1.3.0`.
- Fixpoint iteration bounded by `n_packages`; proptest asserts monotonicity and termination.

### 10.5 Optional semver verification (tiers)
| Tier | Mechanism | Cost | Ship |
|---|---|---|---|
| 0 | none (default) | 0 | v1 |
| 1 | opt-in `cargo-semver-checks` subprocess, only for crates with commits touching `src/**` and only if the plan says non-major | minutes | v1.x |
| 2 | **native public-API fingerprint** (Year 3, §17 Y3): syntax-level extraction of `pub` surface via `ra_ap_syntax`, hashed per item; diff vs previous tag *advisory* | ms | Y3 |

---

## 11. Forge & release-state machine

### 11.1 Stateless reconciliation (replaces the seed's trailer-only detection)
On every push to the base branch the **same command** (`halyard release --auto`) runs:

```text
1. Snapshot HEAD.
2. TAG PHASE (always first):
   for each package: manifest_version V, is there tag(template, V)?
        no tag AND V > latest_tag_version  →  package is "pending tag"
   if any pending:  (this is exactly the state after merging a Release PR, or after a partial failure)
        create annotated tags at the commit that introduced V (found by painter walk on manifest blob OID change; fallback HEAD),
        push tags (single `git push`), create forge releases (idempotent: GET-by-tag first),
        publish if enabled (resumable, §13), write outputs; PROPAGATE to step 3 only if nothing pending.
3. PREPARE PHASE (only when nothing pending):
   plan = plan(snapshot, cfg)
   if plan is empty: close stale Release PR if one exists; exit (0 API calls when no PR exists)
   apply EditSet in memory → build tree → compare tree OID with remote release branch tip (`ls-remote`, 0 REST)
   if equal: update PR body only if plan_hash differs; else commit & `push --force-with-lease`
   upsert Release PR (find via branch name; ≤2 REST calls)
```
A `Release-Commit: true` trailer is *emitted* for human readability but **never required**: squash merges can discard it.

*(As-built note, 2026-11: the git-side half of step 2 is shipped — `halyard-git::tag` (the `TagWriter` write seam) and `halyard-git::tag_target` (the precision rule: a bounded first-parent walk on manifest blob-OID change, verified by a caller-supplied version probe; unreadable objects — the `--filter=blob:none` case — degrade to the documented HEAD fallback instead of guessing). The `release --dry` forecast runs the same executor over the preview writer; the live `release` command runs the same executor over the real writer and pushes the created tags through `halyard-git::push` (the §11.2 effect: one `git push --porcelain`, argv arrays, no force, no prompt — ADR-0012), with the shell owning the tagger identity (git config + clock). The forge half of step 2 — GET-by-tag-first release creation — runs live over the resolved adapter (M4.1b GitHub or M7 step 1 GitLab, ADR-0049, per the origin's shape) when credentials allow it and is an honest skip otherwise; publish remains the M5 work and is reported as deferred, never faked.)*

### 11.2 Branches & labels
- Release branch: `halyard/release/<base>` (e.g. `halyard/release/main`). Multiple release trains (maintenance branches `1.x`) get independent branches.
- Labels `halyard: pending` → `halyard: tagged` mark PR lifecycle (cosmetic; logic is stateless).
- Concurrency: GitHub `concurrency: group: halyard-${{ github.ref }}`, plus **CAS on the release branch ref** (`--force-with-lease=<expected-oid>`), so two racers can't corrupt it.

### 11.3 Release PR body (stable, parseable)

```markdown
## 🚀 Release plan

| Package | Current | Next | Bump | Why |
|---|---|---|---|---|
| `core` | 0.4.1 | **0.5.0** | minor | `feat(parser): …` (#412) |
| `cli`  | 1.0.3 | **1.0.4** | patch | cascade: `core` 0.4→0.5 |

<details><summary>Changelog preview</summary> … </details>

> Override: add `Release-As: 2.0.0` to a commit on `main`, or edit labels. Run `halyard explain core` locally.

<!-- halyard:plan v1 blake3:… (compressed base64 plan JSON) -->
```
The embedded plan lets `release`/`publish` verify I8 and lets bots/IDEs read the PR.

### 11.4 Forge trait

```rust
pub trait Forge {
    fn find_release_pr(&self, branch: &BranchName) -> Result<Option<Pr>, ForgeError>;   // ETag-conditional
    fn upsert_pr(&self, spec: &PrSpec) -> Result<Pr, ForgeError>;
    fn release_exists(&self, tag: &str) -> Result<bool, ForgeError>;
    fn create_release(&self, spec: &ReleaseSpec) -> Result<Release, ForgeError>;       // idempotent
    fn commit_via_api(&self, spec: &ApiCommit) -> Result<Oid, ForgeError>;              // verified/signed commits
    fn rate_limit(&self) -> RateInfo;
}
```
Adapters: `github` (REST; GraphQL only where it reduces calls), `gitlab` (REST v4, M7 step 1), `forgejo` (REST v1, M7 step 2), `bitbucket` (REST 2.0, M7 step 3). *(As-built note, 2026-11: the shipped trait carries two further methods — `close_pr` and `calls()` (the §11.5 call log), the latter two with honest `E-FORGE-UNSUPPORTED` defaults — and two adapters: `MemoryForge` (deterministic reference + failpoint harness) and `PreviewForge` (the dry-run forecast, real probes / forecasted mutations); the REST adapter is M4.1b — as-built (ADR-0013): the transport vocabulary (plain-data `HttpRequest`/`HttpResponse` + the `HttpTransport` seam + the scripted `MemoryTransport`) lives in this crate, the adapter itself is the `halyard-forge-github` crate (layer rule widened consciously), `ForgeError::Transport`/`E-FORGE-TRANSPORT` joined the taxonomy, and the nightly `forge-smoke` job runs through the adapter. M4.1c (ADR-0014) ships the §11.5 App auth natively in the adapter: `AppCredentials` (PKCS#1/PKCS#8 PEM → `ring` RS256 signer), the JWT → installation-token mint with a conservative 45-minute TTL, the `ForgeCredentials::{Token,App}` vocabulary with an injected `EpochClock` for testable determinism, and the shell's `HALYARD_APP_*` env wire-up across `pr` (live), the release forge half and `forge-smoke`. M4.5 step 1 (ADR-0020) adds `upsert_pr_comment` (§11.6's check comment): the marker-based idempotent upsert — scan the PR's comments for the stable `<!-- halyard:check v1 -->` marker, rewrite the hit in place, create when the scan is empty — with the shared `CommentSpec::validate` fail-closed contract, the honest-decline default, the `MemoryForge` reference implementation, the `PreviewForge` forecast, the REST exchange (`GET/POST/PATCH …/issues/{n}/comments`), and the governor treating the upsert as a content call. M7 step 1 (ADR-0049) ships the shared conformance suite and the GitLab lane: `halyard_forge::conformance` is the §17 gate made executable — the nine-scenario matrix ('same e2e matrix passes per forge') over a per-scenario adapter factory, with the honest `ForgeError::Unsupported` decline reported as a `Declined` verdict (§7.3) — and it runs green over `MemoryForge`, `PreviewForge`, the GitHub REST adapter and the new `halyard-forge-gitlab` crate alike. The GitLab adapter implements the MR flow over REST v4 (shapes VERIFIED in `docs/research/gitlab-rest-forge.md`: find by `source_branch`, create / rewrite `PUT …/:merge_request_iid`, close via `state_event`, the releases API's GET-by-tag-first, the notes marker scan with the `sort=asc` the GitLab default ordering makes mandatory, and the commits API's base64 actions for the §11.5 `commit_mode = "api"` half), rides `PRIVATE-TOKEN` auth over the URL-encoded project path, and records two conscious differences from the GitHub lane — no ETag conditionals (not documented on this surface) and an honest-zero `RateInfo` until a deployment sends quota headers. The shell resolves the lane from the origin's shape (the adapter's own remote grammar, `GITLAB_API_URL` base override, `GITLAB_TOKEN` then the `HALYARD_FORGE_TOKEN` contract); `forge-smoke` stays the GitHub probe and the GitLab live proof is the `pr` loopback e2e plus the matrix.)*

### 11.5 GitHub specifics
- **Token:** default `GITHUB_TOKEN`; known limitation: PRs/pushes made with it don't trigger other workflows ⇒ support GitHub App auth natively (JWT → installation token minted by the binary; no extra Action step) and PAT. *(As-built, M4.1c/ADR-0014: both ship — `HALYARD_APP_*` env wins over the token when present, the adapter mints `POST /app/installations/{id}/access_tokens` itself and rides the installation token on a conservative 45-minute TTL; `forge-smoke`'s JSON carries the resolved `auth_mode`.)*
- **Commit mode:** `git` (push, unsigned with GITHUB_TOKEN) or `api` (tree/commit via Git Data API ⇒ GitHub-signed "Verified" commits). Default `api` when App token present.
- Secondary rate limits: serialize content-creating calls with pacing, honor `Retry-After`, exponential backoff with jitter, per-run call budget with an end-of-run **API usage summary** in the job summary. *(As-built, M5.5/ADR-0015: the `halyard_forge::governor::Governor` — a `Forge` decorator — enforces this: content-creating calls are paced start-to-start at the policy spacing, `Retry-After` is honored exactly, transport failures back off deterministically (`base × 2^attempt`, capped — no jitter, the I3-deterministic deviation ADR-0015 documents), and the per-run budget refuses with `E-FORGE-BUDGET` before the call reaches the forge. The shell wires it into `pr` (live), the release forge half and `forge-smoke` with `HALYARD_FORGE_MIN_CALL_SPACING_MS` / `HALYARD_FORGE_MAX_CALLS` / `HALYARD_FORGE_MAX_RETRIES` over `GovernorPolicy::shell_default()`, and the live reports carry the `governor` summary (policy + spend + event log) — the end-of-run usage summary.)*
- Release notes via `generate_release_notes=false`; we supply our own markdown.

### 11.6 PR title linting — `halyard check`
Squash-merge repos get the bump from the **PR title**. `halyard check --pr-title "…"` runs as a PR workflow job (no checkout needed) and fails with a precise, friendly diagnosis. Optional PR comment showing "if merged, this will release: core minor".

*(As-built note, 2026-11-15, M4.5 step 1 / ADR-0020: the optional PR comment ships as `check --pr-title --comment` — the verdict is posted to the PR found by its head branch (`GITHUB_HEAD_REF`, else the checked-out branch) through the seam's marker-based `upsert_pr_comment`, so every push rewrites the same comment in place (I1, no duplicates) — and both verdict shapes post: an accepted title renders the per-package prediction table (the §10.2 pre-major remap taught per row), a rejected one posts its `E-CLI-TITLE` diagnosis and the command still fails. The renderer is `halyard_changelog::check_comment` (marker-first markdown, deterministic, `CHECK_MARKER` = `<!-- halyard:check v1 -->`); the target probe reuses the find-by-head exchange, a missing PR or a forked head is an honest skip in the report, and the mode is live-only — without credentials it declines fail-closed `E-CLI-COMMENT` naming the fix (the `pr` live gate's shape), and the call rides the §11.5 governor as a content call.)*

---

## 12. GitHub Action (`halyard-action`)

- **Distribution:** tiny JS-free *composite* action that (1) resolves OS/arch, (2) downloads the pre-built static binary from GitHub Releases (≈5–8 MB), (3) verifies checksum **and** GitHub artifact attestation, (4) caches by version, (5) execs `halyard action`.
  Target: action overhead ≤ 300 ms warm / ≤ 1.5 s cold on `ubuntu-latest`.
- **Inputs:** `mode` (`auto|pr|release|plan|check`), `token`, `app-id`/`app-private-key`, `config`, `publish` (bool), `dry-run`, `working-directory`.
- **Outputs (superset of release-please & Sampo):**
  `released` (bool), `published` (bool), `pr_number`, `pr_url`, `releases_json` (array: name, version, tag, ecosystem, url), `plan_json` (path), plus per-package keys `core--version`, `core--tag`, `paths_released`.
- **Job summary:** markdown table of actions taken, API calls used, timing breakdown.
- **Annotations:** warnings for degraded modes (no commit-graph, shallow clone).
- **Gating example:**
  ```yaml
  - id: hly
    uses: halyard/action@v1
  - if: steps.hly.outputs.released == 'true'
    run: ./build-docker.sh
  ```

*(As-built note, 2026-11 (ADR-0037): the outputs contract ships as the
`halyard-action` crate — the §12 outputs vocabulary over the injected
`ActionWriter` (`set_output` / `append_summary` / `emit_warning`): the
real `GithubActionsWriter` rides the `GITHUB_OUTPUT` env file (the
documented `{name}={value}` line and the documented
`{name}<<{delimiter}` heredoc for multi-line values, fixed `HALYARD`
delimiter, values that cannot ride verbatim refuse `E-ACTION-OUTPUT`
— never rewritten) and the `GITHUB_STEP_SUMMARY` env file (the §12 job
summary, the runner's automatic-newline append semantics honored), and
the `PreviewActionWriter` records the ordered call log (the
`MemoryForge` convention) so local runs observe exactly what a real
step would receive — `from_env()` is honestly `None` outside a
workflow step. The §12 `plan` mode lands as `halyard action [--mode
plan] [--plan-out PATH]`: plan → the canonical plan file (the
`plan_json` pointer's target, `E-ACTION-PLAN` on an unwritable path) →
the outputs (`released`/`published` honestly `false`, `releases_json`
with the url empty until a forge mode fills it, the per-package
`--version`/`--tag` keys, `paths_released` = the distinct edit sites
sorted and deduplicated) → the job summary (the release table, the
honest counts, the walk's own work counters standing in for the timing
breakdown — wall-clock would break I3). The degraded-mode annotation
wires to the walk's own `HistoryStats::degraded` marker (`::warning::`,
never a guess). The composite distribution (binary download, checksum +
attestation) landed with M5.4's own-artifact slice (ADR-0052 — see the
as-built note at this section's end), and the §12 modes
landed with their executors — `check` (ADR-0044), `release` (ADR-0046),
`auto` (ADR-0047); the input list is complete, no mode stubbed;
VERIFIED quotes in
`docs/research/github-actions-outputs.md`.*

*(As-built note, 2026-11 (ADR-0043): the §12 `pr` mode ships — the
§11.1 release machine's pass view rendered through the same seam as
`halyard action [--mode pr] [--dry] [--plan-out PATH]`. The executor
extracts from `cmd_pr` into the shell-internal `run_pr_pass` (one
§11.1 machine pass, two renderers — `pr`'s report and the §12 outputs;
the adapter swap stays the only posture difference), and the machine
report now carries the forge's own URL beside the PR number
(`MachineEffect::PrOpened`/`PrUpdated`/`PrUnchanged`/`PrClosed` gained
`url` — the `pr_url` output renders what the forge minted, never a
composed guess; the `pr` report's JSON effect rows carry the same key,
the human/GHA forecast lines byte-identical). The `halyard-action`
side is a plain forge-free view — `PrEffect`/`PrPass` +
`pr_outputs`/`pr_summary`: `released` is the pass's honest execution
value (`true` only when the live tag phase created a release; a dry
forecast stays `false`, I5), the `pr_number`/`pr_url` pair rides only
when the pass has a Release PR to report (absent on the PROPAGATE and
no-op passes), `releases_json` fills the pass's minted URLs by tag
match over the plan rows (ADR-0037's "a forge mode fills it"), and the
summary's pass line names the effect, the minted releases and the
forecast posture. The dry posture rides `--dry` over the preview
adapter (the `preview://`/`0` shapes mark it); live runs fail-closed
on credentials exactly like `halyard pr`.)*

*(As-built note, 2026-11 (ADR-0044): the §12 `check` mode ships — the
§11.6 check surface's verdict through the same seam as `halyard action
--mode check [--pr-title TITLE]`: the squash-merge title lint (the
shell's own `classify_title`/`predict` — the planner's mapping and the
§10.2 pre-major remap, single-sourced) beside the pending forecast's
plan vocabulary (`plan_outputs` reused verbatim — the §12 shape stays
mode-independent), the verdict rendered as the summary's line
(`title accepted: <kind> → <level> · conveyed <pkg> <bump>, …`, the
rejection's diagnosis, or the no-title posture) over the plain
forge-free view `CheckVerdict`/`TitleOutcome`/`CheckRow` +
`check_summary`. Fail-closed ordering is the contract: the
classification precedes every effect, so a rejected title refuses
`E-CLI-TITLE` before the plan file or any sink call exists. The §12
`release` mode ships with its executor (ADR-0046, as-built): the release
pass (`run_release_pass` — one plan, one reconciliation, the §11.1
step-2 tag phase, the §11.2 push, the forge half) extracted from
`cmd_release` renders as the §12 vocabulary through the same seam
(`released` honest, the minted URLs by tag, the `ForgePosture` skip
reason verbatim, no PR keys); the §12 `auto` mode stayed absent rather
than stubbed until its own ADR landed.)*

*(As-built note, 2026-11-24 (ADR-0047): the §12 `auto` mode ships — the
§11.1 stateless reconciliation as one mode, the composition policy over
the two shipped executors, `halyard action [--mode auto] [--dry]
[--plan-out PATH]`. The composed `run_auto_pass` runs §11.1's own
order: one context → plan → manifest-vs-tags reconciliation; the
release executor's git-side tag effects first (the tag phase over the
posture-selected writer, the §11.2 push — an empty pending is an honest
no-op); then the §11.1 machine pass with both halves' inputs
(`pending_releases` and the Release-PR spec), so the half selection is
the machine's own PROPAGATE rule and never a caller guess — pending
releases gate the prepare phase (§11.1 step 2, the Release PR lands on
the next pass), nothing pending upserts or closes the Release PR
(§11.1 step 3). One plan, one reconciliation, one machine pass (the
ADR-0046 lesson carried across the composition: the auto pass never
re-plans between the halves and never runs the release executor's
separate forge half, whose machine input carries no Release-PR spec).
The §12 view is the plain `AutoPass` (`halyard-action` stays git-free
and forge-free): the git-side `created_tags`, the machine's
`propagated`, the `pr_effect` when the prepare phase ran, the minted
URLs by tag, the forge posture and the honest `released`; the outputs
are the pr/release superset — the PR keys ride only when the pass has a
Release-PR effect. `--dry` forecasts the whole pass offline (I5 —
preview writer, pusher, forge); live runs fail-closed on credentials
like the `pr` executor and the §11.5 governor governs the machine's
calls. §11.1's `halyard release --auto` phrasing resolves here — the
mode is the same command a push workflow runs. *(As-built note,
2026-11-24: the §11.1 step-3 content half — the remainder the ADR-0047
note left open — rides the auto pass now: the same
`content_commit_for_plan`/`live_content_commit` helpers the `pr`
executor feeds the machine carry `content_commit`, so the plan's edits
stage in memory, the content tree hashes, and the live run lands the
content before the machine sees the input — under `commit_mode = "git"`
the shell stages the commit and pushes the release branch under the
§11.2 CAS lease (the machine reports the I1 match and spends no content
call), under `api` the probe supplies the remote tip and the machine
commits through `commit_via_api` (the GitLab and GitHub lanes; the
Forgejo lane declines it honestly — the lane rides `git`). The content
verdict rides the `AutoPass` view (`content_effect` — the pass line
names it in the §11.1 order, the content step before the PR it
enables) and the JSON report carries the `content` block only when a
verdict exists; the PROPAGATE and close-probe passes keep their
documented shape. The release executor's separate forge half stays
out — its machine input carries no Release-PR spec, and its
PROPAGATE-pass content input stays `None` by the machine's own
gating.)*

*(As-built note, 2026-11-24 (ADR-0052): the composite distribution
ships — the M4.5 row's remaining half and M5.4's own-artifact slice.
`action/action.yml` is the §12 "tiny JS-free composite action": the
five documented steps (resolve OS/arch → download → verify checksum
**and** attestation → cache by version → exec `halyard action`), the
step grammar VERIFIED (composite steps carry `shell`/`if`/`env`/
`working-directory`; `actions/attest@v4` produces the attestation the
M5.4 acceptance's `gh attestation verify <asset> -R elcoosp/halyard`
consumes inside the action). `.github/workflows/release.yml` is the
producer pipeline: the pinned static targets built on their runners,
packaged under the grammar's asset names, attested, the `SHA256SUMS`
manifest assembled in the grammar's canonical order and uploaded with
the release. Every piece the three artifacts (template, pipeline,
binary) must agree on is single-sourced in `halyard_action::
distribution` — the §12 input list with each input's surface (`--mode`/
`--config`/`--dry`, the `GITHUB_TOKEN`+`HALYARD_FORGE_TOKEN` and
`HALYARD_APP_*` env pairs, the `halyard publish` executor, the
`working-directory` step key), the §12 output keys, the five pinned
targets with the `RUNNER_OS`/`RUNNER_ARCH` mapping, the
`halyard-<triple>.tar.gz`/`.zip` asset grammar, and the
`<digest>␣␣<file>` checksum manifest (parse/render/verify/coverage —
`E-ACTION-DISTRIBUTION` page joins the taxonomy). The drift gate is
`cargo run -p xtask -- check-release` (the `schema-check` discipline
over the templates, wired into CI); the runner checkers branch
(`sha256sum`/`shasum -a 256`/`Get-FileHash` — VERIFIED in
`docs/research/own-artifact-attestation.md`); `sha2` joins the
halyard-action layer consciously. *(As-built note, 2026-11-25
(ADR-0054): M5.4's cosign and SBOM rows ship — the keyless cosign
signatures over every release blob and the CycloneDX SBOM artifact:
`halyard_action::signing` (the sign/verify/sbom line builders, the
pinned installer, the repo-scoped identity regexp and the GitHub
Actions OIDC issuer — VERIFIED in
`docs/research/cosign-sbom-grammar.md`) is the single source the
release pipeline (the `sign-blob` producer over `signed_blobs()` —
the five pinned assets plus the SBOM) and the composite action (the
`verify-blob` consumer over the bundle downloaded beside the asset)
both pin; the `check-release` gate's `check_signing` refuses a
dropped sign line or a missing verify token. The SBOM is a signed
release artifact (`halyard-cyclonedx.json`, the shipped binary's
crate graph) — the documented `gh` SBOM predicate is SPDX-only, so it
is not a `gh` SBOM attestation. The GitLab component's cosign verify
joins the attestation verify as the recorded GitHub-lane decline.)*
The live attested-release run stays open, recorded.)*

---

## 13. Publish engine (`halyard-publish`)

1. **Order:** topological layers from the dependency graph; packages within a layer publish **concurrently** (bounded).
2. **Idempotent resume (I2):** before each publish, `published(pkg, version)` via registry (crates.io **sparse index** `index.crates.io/<prefix>/<name>`, npm `registry.npmjs.org/<name>` conditional GET). Already published ⇒ skip.
3. **Visibility wait:** after `cargo publish`, poll the sparse index (backoff, max wait configurable) before publishing dependents that need to resolve it.
4. **Tooling:** shell out to `cargo publish` / `pnpm publish` (they own packaging semantics: `files`, `publishConfig`, `workspace:` rewriting). Our job: ordering, resume, auth plumbing, provenance.
5. **Auth:** prefer **OIDC trusted publishing** for crates.io and npm where supported (`VERIFY` current availability, claims, and workflow requirements), fallback to tokens. Never log tokens; env-scrub subprocesses.
6. **Provenance:** pass `--provenance` for npm; generate SLSA attestations for our own binaries.
   *(As-built note, 2026-11 (ADR-0033): the npm half ships — the plan contract carries `publish.npm.access`/`provenance` (unset is semantic, the tool's own trusted-publishing posture governs), the pnpm argv table emits `--access`/`--provenance`/`--no-provenance` only on explicit values, and an explicit `provenance = true` live run refuses `E-PUB-AUTH` outside a detected supported cloud runtime (the GHA OIDC context or the GitLab marker) before any call. Our own SLSA attestations stay M5.4.)*
7. **Failure model:** each package outcome ∈ `{Published, AlreadyPublished, Skipped, Failed{retryable}}`. Result persisted in `releases_json` + job summary. A rerun after failure of package *k* continues from *k* (Sampo-style).
8. **Dry run:** `cargo publish --dry-run` / `pnpm publish --dry-run`, plus packaging checks (`cargo package --list` diff vs expectations, optional).

*(As-built note, 2026-11: step 2's primitive ships as the `halyard-registry` crate (M5.1, ADR-0017) — the `Registry` seam over the forge's `HttpTransport` (the client owns no HTTP client; the runtime injects `UreqTransport`, tests `MemoryTransport`), the `CratesIo` sparse-index and `Npm` packument adapters with fail-closed status semantics (`404` ⇒ not published — verified live; anything uninterpretable ⇒ `E-REG-PROTOCOL`, never silently "not published"), the §13 step-3 `wait_until_visible` with deterministic doubling-capped backoff (ADR-0015's I3 reasoning) and the `doctor --registries` opt-in reachability probe. The orchestration half ships as the `halyard-publish` crate (M5.2 step 1, ADR-0018): `plan_publication` validates the plan (recomputed `plan_hash`, I8) and layers the targets over the workspace graph's non-dev edges (dependencies first; a target cycle is `E-PUB-ORDER`, dev-only cycles stay legal), `run_publication` routes registries before any call (`E-PUB-REGISTRY` on a routing gap, zero side effects), runs the resume probe (`AlreadyPublished` = the I1 no-op), the injected `PublishEffect` tool seam and the visibility wait — outcomes are rows per §13.7 (`Published`/`AlreadyPublished`/`Skipped`/`Failed{retryable}`), failed/invisible/skipped upstreams gate their dependents (`upstream_failed:`/`upstream_invisible:`/`upstream_skipped:`), within-layer parallelism is bounded by `PublishPolicy::max_parallel` with the report name-sorted regardless (I3), and the §15.2 matrix demonstrates failure-injection after each package converging with zero duplicates. The real tool spawn (the argv tables + the §16.2 `publish` command) is M5.2 step 2. Step 4/5's **auth plumbing** ships as the `PublishAuth` seam (M5.3 step 1, ADR-0019): the shell-owned `EnvPublishAuth` resolves the VERIFIED env grammar (cargo `CARGO_REGISTRY_TOKEN` / `CARGO_REGISTRIES_<NAME>_TOKEN`; npm `NPM_TOKEN` → `NODE_AUTH_TOKEN` via the user-level auth-file interpolation — halyard never writes auth files, the project-file interpolation being exactly the leak vector pnpm's docs refuse), absence is honest (`AuthOutcome::Absent`, the tool's own credential store governs), a present-but-empty token is refused `E-PUB-AUTH` before any spawn, the spawn injects the resolved pair, and `scrub_secrets` keeps every resolved token out of surfaced tool output (§13.5's "never log tokens" is enforced at the report-row boundary, not by convention). Step 5's OIDC trusted publishing ships as the `PublishAuth` OIDC fallback (M5.3 step 3, ADR-0031: `gha_oidc_context` detects the GitHub Actions runtime context — half-configured or empty refuses `E-PUB-AUTH` before any network; the exchange rides the forge `HttpTransport` vocabulary over the VERIFIED reference shapes — audience = the registry URL sans scheme, `POST {url}/api/v1/trusted_publishing/tokens` with `{"jwt"}` → `{"token"}` — the short-lived token injected as `CARGO_REGISTRY_TOKEN` through the documented grammar, memoized per run, scrub-listed, with the `PublishAuth::provenance` widening spelling `oidc:<audience>` as a projection so the dry forecast (I5) renders auth without network; trusted publishing is GitHub-Actions + crates.io today — npm targets and custom registries keep the env grammar). Step 6's provenance ships as ADR-0033 (the tri-state npm options end to end — config → plan contract → argv → report rows, with the live runtime gate); the npm-side OIDC needs no halyard exchange — under trusted publishing the tool attaches provenance and authenticates tokenlessly on its own (VERIFIED 2026-11-16, the research note), so halyard's honest posture is non-interference: no npm token is ever injected or scrub-listed by the OIDC provider. The `--registry` flag mapping (M5.3 continued, VERIFIED against the Cargo Book — `docs/research/publish-tooling.md`) closes the spawn-side gap: the plan's publish contract names the registry (`publish.cargo.registry`, default `crates.io`), the cargo argv table emits `--registry <name>` only for a non-default name (the two default spellings — `crates.io`/`crates-io` — ride the tool's documented `registry.default` with no flag, the same rule the auth seam's token grammar applies), and the live resume-probe routing for third-party cargo indexes ships as the `[registries.<name>]` config resolution (M5.2 continued, ADR-0021): `halyard_eco_cargo::registry_config` reads the cargo configuration the spawned tool itself reads (`$CARGO_HOME/config.toml`, `<project>/.cargo/config.toml`, the `CARGO_REGISTRIES_<NAME>_INDEX` override — VERIFIED quotes in `docs/research/publish-tooling.md`) and joins every sparse-HTTP index into the routing map as a `CratesIo` client; a git-protocol index, a malformed config or an unconfigured name keeps the `E-PUB-REGISTRY` fail-closed decline with the case named.)*

---

## 14. Performance engineering

### 14.1 Honest budgets (measured on a 40-crate workspace, 5 000 commits since last tags, Linux, warm page cache; excludes process spawn jitter)

| Scenario | Budget (p50) | Budget (p99) |
|---|---|---|
| No-op (no new commits, release PR exists), warm cache | **≤ 8 ms** | ≤ 20 ms |
| No-op, cold cache (first run in CI) | ≤ 40 ms | ≤ 90 ms |
| Plan with 200 new commits, 40 crates | ≤ 25 ms | ≤ 60 ms |
| Plan, 1 000-package synthetic monorepo, 50 000 commits since bases | ≤ 400 ms | ≤ 900 ms |
| Apply edits (40 files) incl. fsync+rename | ≤ 15 ms | ≤ 40 ms |
| Peak RSS (all above) | ≤ 64 MB / ≤ 300 MB (1 000 pkgs) | |
| Binary size (musl, stripped) | ≤ 8 MB | |
| Process startup to first useful work | ≤ 2 ms | |

CI **fails** a PR that regresses any p50 budget by > 5 % (§15.6).

### 14.2 Techniques (checklist for agents)
- `[profile.release] lto="fat", codegen-units=1, panic="abort"` (CLI), `opt-level=3`; PGO + BOLT in the release pipeline (`xtask pgo`).
- Global allocator: `mimalloc` (musl default allocator is slow). Arena (`bumpalo`) per pipeline stage; reset between stages.
- No `tokio` in the planning path. HTTP via blocking `ureq` (or `hyper` minimal) in forge/registry crates; parallelism via `rayon`/scoped threads **only** when N > threshold; thread pool lazily created.
- Parse with `winnow`/hand-rolled scanners over `&[u8]` (`bstr`, `memchr`); **no `regex`** in hot paths; no `String` per commit (borrow from ODB mmap'd buffers; copy only emitted fields).
- `gix` configured for object-cache sizing tuned for tree reads; pack delta-cache sized from `--memory-budget`.
- Interned ids; CSR adjacency arrays; `SmallBitset`; sorted `Vec` + binary search instead of `HashMap` for small N.
- Logging via `tracing` with **compile-time disabled** `trace` in release; spans behind `HALYARD_PROFILE=1` emit Chrome-trace JSON.
- Cache (§8.7) makes steady-state O(new commits).
- Avoid `canonicalize`/`current_dir` syscalls in loops; single `openat` per file with `O_NOATIME` where permitted.

### 14.3 Profiling toolchain
`hyperfine` (end-to-end), `divan`/`criterion` (micro), `iai-callgrind` (deterministic instruction counts, used for CI gating since wall-time is noisy), `samply`/`perf` flamegraphs, `dhat` (alloc counts: **zero allocations per commit in the painter walk** is a tracked metric), `strace -c`/`bpftrace` (syscall counts; planning must show **0 `execve`**).

---

## 15. Quality engineering

### 15.1 Test pyramid

| Layer | Tools | Scope |
|---|---|---|
| Unit | `cargo nextest` | version algebra, parsers, patchers |
| Property | `proptest` | cascade monotonic/terminating; EditSet patches commute & roundtrip; conventional parser total (never panics); semver req rewrite preserves operator |
| Snapshot/golden | `insta` | PR body, changelog, plan JSON, error messages |
| Fuzz | `cargo-fuzz` + OSS-Fuzz | conventional parser, tag-template matcher, JSON span scanner |
| Differential | custom harness | (a) Cargo.lock patcher vs `cargo update -w --offline`; (b) our bump vs release-plz/release-please on shared fixtures (intentional diffs documented) ; (c) JSON span editor vs `serde_json` roundtrip semantic equality |
| Git fixtures | `halyard-test-support::GitFixture` | declarative DSL builds repos (linear, merge-heavy, octopus, squash, shallow, partial, commit-graph on/off, worktrees) |
| **History replay ("time machine")** | corpus runner | for N real OSS repos (tokio, serde, bevy, swc, rust-analyzer, turborepo, biome…) replay *every historical release*: run `plan` at the commit before each tag and compare to the actual released versions. Reports agreement %, drives policy defaults |
| E2E | mock forge server (`wiremock`/custom) + real git | full Release PR lifecycle incl. partial-failure injection at every step |
| Real forge smoke | dedicated GitHub org/repos, nightly | create PR, merge, tag, release, publish to crates.io *sandbox*/npm `--dry-run`/Verdaccio |
| Mutation | `cargo-mutants` | on `core`, `version`, `edit`, `conventional` (target ≥ 85 % killed) |
| Concurrency | `loom` | cache crate (documented-exclusive with `miri` and machine-enforced — a combined build is a `compile_error!`, ADR-0030; the CI loom job runs the documented invocation `cargo test -p halyard-cache --features loom --release`) |
| Soundness | `miri` | cache crate (the nightly job; the interpreter defines `cfg(miri)`, no feature flag needed) |
| Perf | §14 | gated |
| Cross-platform | Linux/macOS/Windows × x86_64/aarch64 | CRLF, path separators, long paths, case-insensitive FS |

### 15.2 Failure injection matrix (I2)
For each effect sequence (`write files → commit → push → create PR`; `tag → push tags → release → publish A → publish B`) a test kills the process (or returns error) **after every individual step**, reruns, and asserts the final state equals the uninterrupted run with zero duplicates.

### 15.3 Engineering standards
`#![forbid(unsafe_code)]` (except cache), `clippy::pedantic` + selected `restriction` (`unwrap_used`, `expect_used`, `panic`, `indexing_slicing` in non-test code), `rustfmt`, `cargo-deny`, `cargo-audit`, `cargo-vet` (Year 1 end), MSRV policy (N-3 stable), semver-checks on our own library crates, 100 % documented public items (`missing_docs`), error taxonomy below.

### 15.4 Error taxonomy (stable codes, documented at `docs/errors/E-XXXX.md`)
`E-CFG-*` config, `E-DISC-*` discovery, `E-GRAPH-*` graph, `E-GIT-*` (shallow, no tags, graph degraded), `E-EDIT-*`, `E-LOCK-*`, `E-FORGE-*`, `E-REG-*`, `E-PUB-*`, `E-PLAN-*`. Each has: cause, how to fix, a copy-pasteable command. Rendered with `miette` (source spans into user files). Exit codes: `0` ok / nothing to do, `1` generic failure (every stable code, `E-FORGE-RATE-LIMIT` included), `2` usage/config, `3` plan has pending release (for `check --exit-code`), `4` partial publish (retryable).

### 15.5 Security
Threat model in `docs/security.md`: malicious PR title/body, malicious manifests in forks (never execute, only parse), token exfiltration via subprocess env, tag/branch spoofing, dependency-confusion on publish, cache poisoning (cache keyed by content hash + checksummed; never trusted across forks). `Release-As` accepted only from commits reachable from the protected base. No `eval`/shell string building; subprocess via argv arrays. Supply chain for halyard itself: reproducible builds, SLSA L3 provenance, signed releases (cosign), SBOM (CycloneDX), `cargo-vet`.

### 15.6 CI for halyard itself
- PR: fmt, clippy, nextest (3 OS), deny, doc, schema-drift, **perf gate (iai-callgrind instruction counts ±2 %)**, size gate. *(As-built note, 2026-11: the perf gate is wall-clock p50/p99 budgets — `bench/budgets.toml` checked by `xtask perf-gate` — because iai-callgrind is unavailable in this environment, ADR-0010; nextest runs ubuntu-only; the doc job builds with `-D warnings`.)*
- Nightly: fuzz (time-boxed), replay corpus, differential suite, real-forge smoke, competitor benchmarks, Miri, mutation (rotating crate). *(As-built note, 2026-11: the wired jobs are fuzz, Miri (`halyard-cache`), a corpus fetch smoke (`--only fd`), the differential cargo-test suites (eco-cargo, eco-npm, discover; ground truth skipped honestly when the binary is absent), opt-in forge-smoke (armed with the M4.1b adapter) and mutation — no competitor-benchmarks job yet; full corpus replay lands with M2.7.)*
- Release: dogfood (halyard releases halyard), cross-build matrix, PGO, attest, publish.

---

## 16. Developer experience

### 16.1 Zero-config first run
```bash
$ halyard plan            # works in any Cargo/pnpm/single-package repo, no config
$ halyard explain core    # reason chain with commit links
$ halyard graph --graph-format mermaid
```
Add the workflow (generated by `halyard init --github` ⇒ one file `.github/workflows/release.yml`):
```yaml
on: { push: { branches: [main] } }
permissions: { contents: write, pull-requests: write, id-token: write }
jobs:
  release:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
        with: { fetch-depth: 0, filter: blob:none }
      - uses: halyard/action@v1
        with: { publish: true }
```
(`halyard fetch` replaces the checkout step when minimal fetch is desired.)

*(As-built note, 2026-11: `halyard init [--github]` ships (ADR-0029) —
the config skeleton is comment-only (loading it yields the built-in
defaults exactly; the scaffold never sets keys) and the workflow above
lands create-only, verbatim, with the parent directories created.)*

### 16.2 CLI surface

| Command | Purpose |
|---|---|
| `plan [--json] [--package P]` | compute and print the plan (pure, offline) |
| `explain <pkg>` | why this version; reason chain; skipped commits and why |
| `apply` | write plan edits to working tree (local release flow) |
| `pr` | prepare/update Release PR |
| `release` | tag + forge release (+ publish with `--publish`) |
| `publish [--dry]` | publish pending packages (the engine always resumes, I2 — `--resume` is deliberately not a flag) |
| `check` | lint PR title/commits; `--exit-code` if release pending; `--comment` posts the §11.6 verdict comment |
| `status` | table: package, version, last tag, unreleased commits, pending state |
| `graph` | print dependency graph (`text|mermaid|dot|json`) |
| `fetch` | smart minimal fetch (§8.8) |
| `doctor` | env diagnostics: shallow?, commit-graph?, tags?, token scopes?, config lint |
| `migrate` | import from release-please/changesets/knope/release-plz configs, write `halyard.toml` + report of semantic differences |
| `init` | scaffold workflow/config (never required) |
| `affected [--base <ref>] [--ci SYSTEM]` | the affected-package selector (§16.3): `--ci` renders the selection in a CI system's own grammar (ADR-0032 + ADR-0034/0035/0036/0038/0039/0040/0041/0045) |
| `schema` | emit JSON Schemas (config, plan) |
| `bench` | run built-in micro/macro benchmarks on the current repo |
| `completions`, `man` | shell integration |

Global flags: `--format human|json|gha`, `--color`, `-C <dir>`, `--config`, `--offline`, `--no-cache`, `--profile`.

*(As-built note, 2026-11: the wired commands are `plan`, `apply [--dry]`, `pr [--dry | live]`, `release [--dry | live] [--no-push]`, `fetch` (§8.8), `publish [--dry | live]` (M5.2: the §13 engine — verified-plan layers, registry resume, the visibility wait, the verified-argv tool spawn; ADR-0018), `explain`, `check`, `status`, `graph`, `doctor`, `schema`, `completions`, `forge-smoke`, `migrate` (M4.7, ADR-0022 + ADR-0023 + ADR-0024 — the
release-please/changesets/knope/release-plz configs are surveyed into
mapped rows, semantic differences and a validated draft `halyard.toml`; `--write` lands the reviewed draft at `halyard.toml` through the injected `DraftSink` — atomic, create-only, a refusal when the target exists or two tools are configured) — the live `pr`/`release` modes run the §11.1 machine over the M4.1b GitHub REST adapter, the release live mode writes tags and pushes (ADR-0012) and creates forge releases when credentials allow; and `init` (ADR-0029, §16.1: discovery surveys the repo, the engine plans the create-only zero-config scaffold — the documented `halyard.toml` skeleton whose commented defaults load as the built-in defaults exactly, plus the one-file release workflow with `--github`; refusals carry `E-CFG-INIT` and never leave a half-scaffold); `check --commits` (M2: the §16.2 row's commits half — the pending history's own subjects through the same title machinery, the typo gate refusing `E-CLI-COMMIT`) landed with its session; `affected [--base <ref>] [--ci SYSTEM]` (ADR-0032, §16.3/M10 step 1: the CI selector — the pending-commit attribution closed over the workspace's reverse dependency edges, dev edges included, `--base` walking one explicit ref instead of the release bases with `E-GIT-REF` fail-closed on an unresolvable one); and `man [<command>]` (§16.2 shell integration: the `halyard(1)` page and one page per subcommand, roff, derived from the clap definition itself — the completions renderer's single-source-of-truth rule — pages byte-stable I3, printed to stdout); `bench` (§16.2, ADR-0042: the built-in measurement of the planning pipeline over the current repo — the §14 model stages (`discover` → `config` → `history` → `plan`) timed per pass over this repo's real shape, one untimed warmup before the timed passes (the no-op-warm model; `--no-cache` is the cold measurement), the nearest-rank percentiles the §14.1 budget table speaks, all three formats, a measurement never a gate — the budgets stay shape-bound to the xtask fixtures; a zero-iteration request refuses `E-CLI-BENCH`); and `action` (§12 step 1, ADR-0037: the plan-mode forecast — plan → the canonical plan file → the §12 outputs (`released`/`published` honestly `false`, `releases_json`, the per-package `--version`/`--tag` keys, `paths_released`) and the §12 job summary through the action-output seam, the env-file sinks inside a workflow step, the preview call log outside, `--plan-out` naming the plan file) joined in its session — see `crates/halyard-cli/README.md`.)*

### 16.3 DX principles
- Errors teach: every error includes *what we looked at*, *what we expected*, *the exact fix*.
- Output is skimmable (aligned tables, color with `NO_COLOR` support) and machine-readable (`--format json` stable).
- `halyard plan` always shows **what was ignored and why** (`docs:`, `chore:`, outside include paths) behind `-v`.
- First-class monorepo ergonomics: `--package`, `--since`, `--changed` selectors.
  *(As-built note, 2026-11 (ADR-0032): the `--changed` selector ships as the `affected` command — `halyard_core::affected` closes the pending-commit attribution (`changed_from_digest`) over the workspace's reverse dependency edges (`affected_selection`, dev edges included, the nearest affected ancestor as `via`), and `--base` selects against an explicit ref through the git engine's `base_override` walk option; `--package` exists on `plan`, `--since` stays open with its milestone. The CI adapters (M10 step 2, ADR-0034 + the matrix-jobs adapters of ADR-0035 + the azure/teamcity adapters of ADR-0036, the circleci adapter of ADR-0038, the buildkite adapter of ADR-0039, the jenkins adapter of ADR-0040, the bitbucket adapter of ADR-0041) render the selection in the CI systems' own grammars — `affected --ci turbo|nx|bazel|gha|gitlab|azure|teamcity|circleci|buildkite|jenkins|bitbucket` (Turborepo's `--filter=...pkg` dependent filters, Nx's `run-many --projects=` list, Bazel's `rdeps(//…)` query over the recursive patterns, GitHub Actions' matrix-output value — the affected closure as one compact JSON array fed to `fromJSON` inside the downstream `strategy.matrix` — GitLab's `parallel:matrix` hashes, one `- HALYARD_PKG: <name>` line per affected package, Azure Pipelines' `##vso[task.setvariable variable=HALYARD_PKGS;isOutput=true]` output variable — the closure comma-joined, consumed with the documented `split` + `${{ each }}` shape — and TeamCity's Matrix Build `param("env.HALYARD_PKG", listOf(value(…), …))` line, CircleCI's dynamic-config continuation `parameters: '{ "halyard_pkgs": [...] }'` line — the documented continuation-orb `parameters` value (a JSON object as a string, pasted into the setup workflow and declared as a pipeline parameter in the continuation config) — Buildkite's build-matrix `matrix: setup: halyard_pkg:` dimension block (one quoted-string element per affected package, pasted under a step, each cell interpolating `{{ matrix.halyard_pkg }}`; the documented 25-elements-per-dimension / 50-jobs caps are the consumer's policy) — Jenkins' declarative `axis { name 'HALYARD_PKG' values 'app', 'lib' }` block (one statement per line per the grammar's own no-semicolon rule, pasted inside `matrix { axes { … } }`, each cell reading `$HALYARD_PKG`) — and Bitbucket's `parallel:` block (the required `steps:` property, one step per affected package whose script carries the literal `export HALYARD_PKG=<name>` — the documented grammar has no per-step `env`, so the assignment rides the script line the consumer's tool invocation reads; the relative indentation follows the documented example); VERIFIED quotes in `docs/research/ci-selector-grammars.md`) — the closed `CiSelectorAdapter` seam in `halyard_core::ci_selector`, an empty selection rendering nothing; the closure-vs-roots split follows the consuming system (turbo/bazel compute dependencies themselves and take the change roots; nx/gha/gitlab/azure/teamcity/circleci/buildkite/jenkins/bitbucket compute nothing and take the full closure).)*
- Editor integration (Year 2): JSON Schema for `halyard.toml` published to SchemaStore, VS Code extension showing the live plan, LSP for PR title lint.

### 16.4 Configuration (`halyard.toml`, everything optional)

```toml
# All keys optional. Defaults in parentheses.
[repo]
base_branch = "main"                    # (auto: remote HEAD)
tag_style   = "auto"                    # auto | "{name}-v{version}" | "v{version}"  (single pkg ⇒ v{version})

[versioning]
policy      = "independent"             # independent | fixed | linked
pre_major   = { breaking = "minor", feat = "patch" }   # (cargo-compatible)
cascade     = "when-unsatisfied"        # always | when-unsatisfied | never
channel     = "rc"                      # (unset) §10.3 prerelease channel; removing it promotes
maintenance_branches = ["1.x"]          # (unset) ADR-0027: entry = branch name AND the line it pins

[commits]
types.feat  = "minor"
types.fix   = "patch"
types.perf  = "patch"
types.refactor = "none"
merge_policy = "first-parent"
initial_release = { max_commits = 10000 }

[changelog]
style = "keep-a-changelog"              # or path to minijinja template
hidden_types = ["chore", "docs", "ci", "test", "style"]

[publish]
enabled = false                         # opt-in
cargo = { registry = "crates.io", wait_for_index = "90s" }
npm   = { access = "public", provenance = true }

[forge]
kind = "github"                         # github | gitlab | gitea
commit_mode = "auto"                    # git | api

[[package]]                             # per-package override (match by name or path glob)
name = "internal-tool"
release = false
channel = "rc"                          # (unset) per-package §10.3 train; wins over [versioning] (ADR-0026)
include = ["src/**", "Cargo.toml"]
exclude = ["**/*.md"]

[[link]]                                # explicit polyglot link
from = "my-crate"
to   = "@scope/my-crate-node"
mode = "lockstep"
```
Resolution layers (low→high): built-in defaults < `halyard.toml` < `package.metadata.halyard` / `package.json#halyard` < env `HALYARD_*` < CLI flags. `config_hash` feeds the cache key. Unknown keys are errors with did-you-mean.

---

## 17. Roadmap, milestones & work breakdown

> Time scale assumes a small core team *plus* heavy AI-agent leverage. Dates are relative (`T+months`). Each milestone ends with a **release gate** (tests, perf, docs) and a tagged version. "Agent-ready" tasks are sized ≤ ~1 500 LOC with unambiguous acceptance.

### YEAR 1 — Foundation → Parity → Speed

#### M0 — Research, spec, harness (T+0 → T+1.5 mo) · v0.0
| ID | Task | Acceptance |
|---|---|---|
| M0.1 | Repo scaffold: workspace, CI, lints, deny, ADR template, `xtask` | CI green on 3 OS |
| M0.2 | **Corpus**: pin 12+ real repos (Cargo-only, pnpm-only, polyglot napi/wasm, single-package, huge monorepo) as git submodules or shallow bundles with `corpus/manifest.toml` | `xtask corpus fetch` reproducible by commit SHA |
| M0.3 | **Competitor benchmark harness**: run release-please, release-plz, Knope, Cocogitto, Sampo on corpus; record time, API calls (via mitmproxy/recorded), memory, output versions | `bench/competitors/REPORT.md` generated; every claim in §1.1 marked verified/refuted |
| M0.4 | **Synthetic repo generator** (`xtask gen-repo --packages 1000 --commits 1e6 --shape squash|merge|octopus`) deterministic by seed | generated repo hash stable |
| M0.5 | `GitFixture` DSL in test-support | 20 fixture scenarios incl. shallow/partial |
| M0.6 | Research notes (`docs/research/*`): crates.io/npm trusted publishing `VERIFY`, `--shallow-exclude` support matrix, gix feature/perf spike (tree diff, commit-graph, Bloom), Cargo.lock grammar, pnpm-lock grammar | each note ends with decisions + links to ADRs |
| M0.7 | Freeze `halyard-plan/v1` JSON schema + `halyard.toml` v1 schema | schemas checked in, drift test |

#### M1 — Model, discovery, Cargo & npm adapters, conventional commits (T+1.5 → T+4) · v0.1-alpha
| ID | Task | Acceptance |
|---|---|---|
| M1.1 | `halyard-core` types (§5), interner, `SmallBitset`, `ReasonChain` | 100 % doc, proptest on bitset |
| M1.2 | `halyard-conventional`: spec-compliant parser + trailers + `(#123)` extractor | fuzz 1 h clean; 99.99 % agreement with `conventional-commits-parser` on 1 M real subjects (differential) |
| M1.3 | `halyard-version`: bump algebra, 0.x policy, prerelease channels, requirement rewriter | proptest suite; golden table of 300 cases |
| M1.4 | `halyard-edit`: `EditSet`, atomic apply, CRLF/BOM | roundtrip proptest; Windows CI |
| M1.5 | `eco-cargo` discovery incl. inheritance, renames, targets, workspace deps | 25 fixture workspaces + all corpus repos discovered identical to `cargo metadata` (members, versions, internal edges) — differential test |
| M1.6 | `eco-npm` discovery (npm/yarn/bun workspaces, pnpm, catalogs, protocols) + JSON span editor | corpus parity vs `pnpm m ls --json` ; fuzz span scanner |
| M1.7 | Graph: CSR, topo, SCC, polyglot links (§6.5) | `graph` command; napi/wasm fixtures link correctly |
| M1.8 | Config loader + JSON schema + `did-you-mean` | invalid configs produce snapshot-tested diagnostics |
| M1.9 | Planner v1 (pure): bumps + cascade, using a **naive** history provider (simple rev-walk) to unblock end-to-end | `plan` works on corpus; golden plans |
| M1.10 | CLI skeleton: `plan`, `explain`, `status`, `graph`, `doctor`, `schema` | `--format json` stable |

#### M2 — The fast git engine (T+4 → T+7) · v0.2-alpha
| ID | Task | Acceptance |
|---|---|---|
| M2.1 | Ref enumeration + tag-template matcher + base resolution (§8.2) | matches `git describe`-style ground truth on corpus |
| M2.2 | Painter walk (§8.3) with commit-graph generation numbers + degraded fallback | **differential vs `git rev-list HEAD ^tag…`** on 10 000 random (repo, base-set) samples = identical commit sets |
| M2.3 | Trie-guided tree diff + Bloom filter use + memo LRU (§8.4) | differential vs `git diff-tree --name-only` mapped to packages; ≥ 10× fewer tree entries read than naive diff (counted) |
| M2.4 | Merge policy, revert handling, fixup skipping | fixture matrix |
| M2.5 | Persistent cache (§8.7) incl. Miri/loom | corruption fuzz; kill-during-write test |
| M2.6 | Perf pass: allocation audit, `dhat` = 0 alloc/commit in walk; PGO prototype | §14.1 no-op & plan budgets met on 40-crate corpus |
| M2.7 | Time-machine replay v1 on 5 repos | ≥ 95 % historical version agreement for conventional-commit repos; disagreements triaged in `docs/replay.md` |

#### M3 — Mutations: lockfiles & changelogs (T+7 → T+9.5) · v0.3-alpha
| ID | Task | Acceptance |
|---|---|---|
| M3.1 | Cargo manifest patcher (own version, inherited, dependents' reqs, workspace deps) | semantic read-back equality; no-diff outside edited spans (byte compare) |
| M3.2 | Cargo.lock patcher + native fallback | differential vs `cargo update -w --offline` on 200 mutated fixtures: identical bytes, or `NeedsNative` |
| M3.3 | package.json patcher; `workspace:`/catalog handling | idempotent; style-preserving on 50 real manifests |
| M3.4 | pnpm-lock span patcher + `--lockfile-only --offline` fallback; npm/yarn/bun native-only fallback | pnpm differential on corpus |
| M3.5 | Changelog engine + styles + change-file support | golden snapshots; re-run idempotent |
| M3.6 | `apply` command (local flow) | working tree result == plan edits |

#### M4 — Release PR + tagging + GitHub + Action (T+9.5 → T+13) · v0.4-beta (**public alpha announcement**)
| ID | Task | Acceptance |
|---|---|---|
| M4.1 | Forge trait + GitHub REST adapter, ETag, backoff, App-JWT auth | wiremock suites; ≤ 2 REST calls on update path (asserted) |
| M4.2 | State machine §11.1: tag-phase + prepare-phase, CAS branch push, tree-OID compare | failure-injection matrix (§15.2) green |
| M4.3 | PR body renderer + embedded plan + labels; `check` command | snapshot tests |
| M4.4 | Releases + annotated tags + `commit_mode=api` | verified-commit e2e on real GitHub nightly |
| M4.5 | Composite Action, binary distribution, attestation verify, outputs, summary | e2e in a public sandbox repo; overhead budget met |
| M4.6 | `halyard fetch` smart minimal fetch | CI checkout time reduced ≥ 50 % on large corpus repo vs full clone; fallback paths tested |
| M4.7 | `migrate` from release-please & changesets (read configs, emit report) | 20 real-world configs migrated; diffs documented |
| M4.8 | Docs site v1 (mdBook/Starlight): quickstart, concepts, reference, errors | link-checked in CI |

#### M5 — Publishing & resilience (T+13 → T+16) · v0.5-beta
| ID | Task | Acceptance |
|---|---|---|
| M5.1 | crates.io + npm registry clients (existence, sparse index polling) | contract tests against recorded responses + nightly live checks |
| M5.2 | Publisher: topo layers, bounded concurrency, resume, visibility wait | failure-injection after each package; no duplicates |
| M5.3 | OIDC trusted publishing flows (`VERIFY`) + token fallback + secret scrubbing | e2e on sandbox; log-scan test proves no secrets |
| M5.4 | npm provenance, SLSA for our binaries, cosign signing, SBOM | `gh attestation verify` passes |
| M5.5 | Rate-limit governor, call budget, summary | simulated 403/secondary-limit scenarios pass |
| M5.6 | Prerelease channels + maintenance-branch release trains | fixtures: `next`/`rc`, `1.x` backports |

#### M6 — Hardening → 1.0 (T+16 → T+18) · **v1.0**
| ID | Task | Acceptance |
|---|---|---|
| M6.1 | Replay corpus ≥ 30 repos; fix top disagreements; defaults finalized | ≥ 97 % agreement where repos follow conventional commits |
| M6.2 | 1 000-package synthetic benchmark within budget; RSS gates | §14.1 table all green |
| M6.3 | Security review (external audit), fuzz at scale (OSS-Fuzz onboarded) | audit findings closed |
| M6.4 | Stability promises: CLI JSON, plan schema, exit codes, config semver policy | `docs/stability.md`; schema-compat tests |
| M6.5 | Publish public benchmark site (reproducible, `xtask bench-public`) | third parties can rerun and match ±10 % |
| M6.6 | Dogfood: halyard releases itself for ≥ 3 months | no manual interventions |

*(As-built note, 2026-11-25 (ADR-0055): M6.4 ships — `docs/stability.md`
(the four-area contract: exit codes 0/1/2, the `human|json|gha` CLI
JSON vocabulary + the `{"error":{"code","message"}}` envelope, the
frozen `halyard-plan/v1` identity + its generated schema, the
`halyard.toml` v1 fail-closed config semver policy) and the
schema-compat tests (`crates/halyard-cli/tests/cli_stability.rs`: six
gates driving the built binary — exit codes, the JSON error envelope,
the format vocabulary, the plan-schema identity, the config
unknown-key refusal). The M6 row's corpus/hardware/time-bound siblings
(M6.1's replay corpus, M6.2's budget rerun, M6.3's external audit,
M6.5's public site, M6.6's dogfood) stay recorded-open.)*

### YEAR 2 — Breadth & ecosystem

| Milestone | Scope | Gate |
|---|---|---|
| **M7 (T+18→T+21)** More forges | GitLab (MR flow, CI component), Gitea/Forgejo, Bitbucket; forge conformance test-suite shared across adapters | same e2e matrix passes per forge |
| **M8 (T+21→T+25)** More ecosystems | PyPI (`pyproject`, `uv`, PEP 440 strategy, trusted publishing), Go modules (tag-only, `go.work`, subdir tags), Maven/Gradle, NuGet, Dart/pub, RubyGems, `generic` (regex-edited version files), Docker image tags | each: discover/edit/publish/resume tests + replay on 2 real repos |
| **M9 (T+25→T+28)** Plugin system | WASM component model host (`wasmtime`), WIT API mirroring `EcosystemAdapter` + `ChangelogRenderer` + `Policy`; capability-based sandbox (no ambient FS/network) ; plugin registry index | third-party plugin written in Rust & JS passes conformance |
*(As-built note, 2027-01-02 (ADR-0075): **M9 step 1 — the plugin host seam** ships: the 32nd workspace crate `halyard-plugin-host` on `wasmtime` (default features off: component-model, cranelift, runtime, std, wat — no WASI) hosts the WIT package `halyard:plugin@0.1.0` (`wit/plugin.wit`: the `metadata` interface with `name`/`version`/`api-version`/`kinds` over the `plugin-kind` enum `adapter | changelog-renderer | policy`, and the world `plugin` that exports it and declares **no imports** — the empty import list IS the capability sandbox). `PluginHost::inspect` compiles the component (`E-PLUGIN-LOAD`), refuses any declared import naming it (`E-PLUGIN-CAP`), instantiates under a 16 MiB memory ceiling and a 100 M-instruction fuel budget (`E-PLUGIN-FUEL`), and validates the descriptor fail-closed (blank name / non-semver version / empty kinds → `E-PLUGIN-CONTRACT`, a foreign api-version → `E-PLUGIN-API`, an unreadable path → `E-PLUGIN-READ`); `halyard plugin check <PATH>` prints the descriptor in human or JSON form. The conformance guest is `tests/fixtures/conformance.wat` (text, compiled by the host — no committed binary) with adversarial fixtures for the capability, fuel and contract refusals. As-built 2027-01-02 (ADR-0076): **the registry index** ships — `halyard_plugin_host::index` parses the `halyard-plugins/v1` document fail-closed (`{schema, plugins: [{name, version, api_version, kinds, digest, source?}]}`; wrong schema tag, empty list, duplicate name, bad entry or a digest that is not `sha256:<64 hex>` → `E-PLUGIN-INDEX`), and `PluginIndex::verify` pins a loaded component to its entry (name listed → else `E-PLUGIN-NOT-INDEXED`; entry agrees with the descriptor → else `E-PLUGIN-INDEX`; sha256 equals the pinned digest → else `E-PLUGIN-DIGEST`). The CLI gains `halyard plugin check <PATH> --index <INDEX>` and `halyard plugin index <INDEX>`. The WIT mirrors of `EcosystemAdapter`/`ChangelogRenderer`/`Policy`, an HTTP index client and a JS guest toolchain stay open M9 slices.)*

| **M10 (T+28→T+31)** Scale & monorepo | 10 000 packages, sparse checkout aware, affected-package selectors for CI (`halyard affected --base origin/main`), integration helpers for Turborepo/Nx/Bazel graphs | 10k-pkg plan ≤ 1.5 s |

*(As-built note, 2027-01-01 (ADR-0065/0066/0067): the M10 row's remaining halves ship — **sparse checkout aware**: `halyard_git::sparse::sparse_status` probes sparse mode in-process (gix, no subprocess) and the shared planning pipeline refuses a cone that hides committed manifest-shaped paths (`E-DISC-SPARSE`, naming the paths and the `git sparse-checkout add` fix) while a cone covering every manifest plans normally; `doctor` reports the posture. **Turborepo/Nx/Bazel graph helpers**: `halyard graph --compare turbo|nx|bazel --tool-graph <path>` parses the graph each tool emits (`turbo query`, `nx graph --file`, `bazel query --output=graph`), reconciles it against the workspace graph at the keys both sides name, and reports `missing_in_halyard`/`missing_in_tool`/`agreement` in all three formats (`E-CLI-GRAPH` on a malformed document). **10k-package scale**: the quadratic transcriptions the profile found — linear `find_by_name` resolution per row/dependency, linear `dirs.contains` per explicit member, per-node `String` allocation in the canonical JSON hash, and a redundant `stat` per walked entry — are replaced by name indexes, binary search, a single-buffer writer and the walk entry's file type; a 10k-package fixture (`gen-repo --packages 10000 --commits 50`) goes from ~7.2 s to ~1.3 s under load1 21–33, with the discover stage now dominated by the 10k manifest reads. The ≤ 1.5 s budget claim stays a quiet-host claim: no loaded-host timing is published as a verdict.)*
| **M11 (T+31→T+34)** Bot & IDE | PR comment bot mode (optional GitHub App), VS Code extension + LSP (live plan, title lint), SchemaStore, JetBrains plugin | marketplace-published |
| **M12 (T+34→T+36)** Policy & compliance | Release gates as code (CEL expressions: required checks, CODEOWNERS approval, freeze windows, vuln scan), audit log export, org-wide config inheritance | policy conformance tests |

*(As-built note, 2027-01-01 (ADR-0068): M12 step 1 ships — **release gates as code** on `halyard check --gates`: the pure, clock-injected evaluator `halyard_core::policy::evaluate(gates, workspace_packages, releases, now_unix) → PolicyReport` over four declarative gate kinds declared in `[[policy]]` (`freeze` with strict RFC 3339 UTC half-open `[start, end)`, `min-bump`, `max-bump` over `packages` globs, `hold`), validated fail-closed at config resolve (`E-CFG-POLICY`), a selector matching no workspace package failing the gate, the report rendered in human, `halyard-policy/v1` JSON and GHA formats with exit 1 on any failure (`E-CLI-GATES` for an empty `[[policy]]` — a gate run that tested nothing is not a pass). CEL expressions, required checks, CODEOWNERS approval and the vuln scan stay open M12 steps. As-built 2027-01-01 (ADR-0069): **CEL-subset expression gates** ship — `halyard_core::cel` is a pure lexer/parser/evaluator over bool/int/string/list/map values (`&&`/`||`/`!`, comparisons, `in`, `+`/`-`, literals, field access, `ts("...")`, the string/list methods, `exists`/`all`), exposed as `kind = "cel"` with one `expr` over `now`, `packages` and `releases` (`package`, `from`, `to`, `bump`, `bump_level`); syntax is refused at resolve (`E-CFG-POLICY`), evaluation errors and non-boolean results fail closed. Required checks, CODEOWNERS approval and the vuln scan stay open (network-bound). As-built 2027-01-01 (ADR-0070): **the CODEOWNERS coverage gate** ships — `halyard_core::codeowners` parses the documented CODEOWNERS line grammar (last match wins, anchored/directory/basename/`**` patterns, fail-closed on an ownerless or negated rule) and `kind = "codeowners"` checks that every selected pending release's manifest path resolves to an owner (missing/unparseable document or an unowned path fails closed; the approval state stays a later network-bound step). As-built 2027-01-02 (ADR-0071): **the declarative required-checks gate** ships — `halyard_core::checks` parses the `halyard-checks/v1` report (`{name, conclusion}` rows, only `success` passes) and `kind = "required-checks"` with a `checks` list judges it (`--checks-file <PATH>`; no report, an unparseable report, a missing check or a non-success conclusion fails closed). Fetching check state from the forge and the vulnerability scan stay open (network-bound). As-built 2027-01-02 (ADR-0072): **the forge check-runs seam** ships — `Forge::check_runs(reference)` returns the `CheckResult` rows (default honest decline), the GitHub adapter reads `GET /repos/{owner}/{repo}/commits/{ref}/check-runs` (a null conclusion reads as `pending`), the memory forge seeds them for offline tests, and `halyard check --gates --checks-from-forge` renders the live runs as the `halyard-checks/v1` document the gate already reads (live-only; the decline names the missing credential). The approval state and the vulnerability scan stay open. As-built 2027-01-02 (ADR-0073): **the approvals gate** ships — `halyard_core::approvals` parses the `halyard-approvals/v1` review document (latest review per author decides, only `approved` counts), `Forge::pr_reviews(number)` reads `GET .../pulls/{number}/reviews` (GitHub; the others decline), and `kind = "approvals"` requires every CODEOWNER of a releasing manifest to have approved (`--approvals-from-forge`; a team owner or a missing report fails closed). The vulnerability scan stays open. As-built 2027-01-02 (ADR-0074): **the vuln-scan gate** ships — `halyard_core::advisories` parses the `halyard-advisories/v1` export (semver ranges, fail-closed on an unparseable range or version) and `kind = "vuln-scan"` fails when a selected pending release's target version falls inside an advisory's range (`--advisories-file <PATH>`; absent or unreadable data fails closed). Fetching the advisory database live stays a recorded seam-sized follow-up.)*

*(As-built note, 2026-11-24 (ADR-0049): M7 step 1 ships — the shared forge conformance suite (`halyard_forge::conformance`, the "same e2e matrix passes per forge" gate made executable over `MemoryForge`/`PreviewForge`/GitHub/GitLab) and the GitLab MR-flow adapter (`halyard-forge-gitlab`, VERIFIED shapes in `docs/research/gitlab-rest-forge.md`), wired into the shell's origin resolution (`GITLAB_TOKEN`, `GITLAB_API_URL`). As-built 2026-11-24 (ADR-0050): M7 step 2 ships the Forgejo/Gitea adapter (`halyard-forge-forgejo`, VERIFIED in `docs/research/forgejo-rest-forge.md`; the lane rides `commit_mode = "git"` — the surface has no atomic multi-file commit). As-built 2026-11-24 (ADR-0051): M7 step 3 ships the Bitbucket adapter (`halyard-forge-bitbucket`, VERIFIED in `docs/research/bitbucket-rest-forge.md`): the pull flow by the documented `q` grammar, the close verb is the decline POST, the release act is the tag probe (the API group index documents no Releases group — the git tag is the release marker, halyard invents none, §7.3), `commit_via_api` is the documented honest decline (the commits resource "does NOT support new commit creation"), and the lane rides the OAuth 2.0 Bearer scheme (`BITBUCKET_TOKEN`; API tokens' Basic auth needs a second credential and stays out of the single-token grammar). The GitLab CI component and the corpus-lane e2e stay the M7 rows' remaining open items — recorded, not silently re-scoped.)*

*(As-built note, 2026-11-24 (ADR-0053): the M7 row's GitLab **CI component** ships — `templates/halyard.yml` (the documented component layout: the `spec:`/`inputs` header above the `---`, `$[[ inputs.* ]]` interpolation, VERIFIED in `docs/research/own-artifact-attestation.md`'s GitLab section): the job consumes the same distribution the composite action does (the pinned musl static binary from `elcoosp/halyard`'s GitHub Releases over an `alpine:3.20` runner, the `SHA256SUMS` line verified with `sha256sum -c`), the §12 five-mode vocabulary with the `stage`/`mode`/`dry-run` inputs, the token riding the pipeline's own `HALYARD_FORGE_TOKEN`/`GITHUB_TOKEN` contract, and the attestation verify recorded as the GitHub lane's honest decline on this lane. The `check-release` drift gate pins the component beside the action template and the release pipeline. The corpus-lane e2e stays the M7 row's remaining open item — forge-token-bound, recorded.)*

*(As-built note, 2026-11-24 (ADR-0052): M5.4's own-artifact slice
ships — the composite distribution (the M4.5 row's remaining half):
`action/action.yml` (the §12 composite action: download, checksum +
attestation verify, version-keyed cache, exec), the
`.github/workflows/release.yml` producer pipeline, the
single-sourced grammar (`halyard_action::distribution`: §12
inputs/outputs, pinned targets, asset names, the SHA256SUMS manifest)
and the `check-release` drift gate. The npm-provenance half of M5.4
landed with ADR-0033. *(As-built note, 2026-11-25 (ADR-0054): the
row's cosign-signing and SBOM artifacts ship — the keyless cosign
signatures over every release blob (the producer in the release
pipeline, the consumer in the composite action, both pinned to
`halyard_action::signing`, the identity regexp scoped to
`elcoosp/halyard`) and the signed CycloneDX SBOM artifact
(`halyard-cyclonedx.json`, the shipped binary's crate graph). The
live attested-release run (a real `v*` tag push) stays open —
recorded, not silently re-scoped.)*

*(As-built note, 2026-11-26 (ADR-0056): the M8 row's **PyPI** cell
ships — step 1 the `halyard-eco-pypi` adapter (PEP 621 discovery over
the uv workspace grammar, the PEP 440 strategy pairing canonical
spellings with the semver-typed plan contract, byte-preserving
`pyproject.toml` edits) and step 2 the publish half (the VERIFIED
`uv publish` argv grammar, the `halyard_registry::PyPi` JSON-API probe
registered under the plan contract's `pypi` registry name, the
`UV_PUBLISH_TOKEN` auth arm, the `pypi` row in the doctor's
publish-auth table). As-built 2026-11-27: the cell's **uv.lock lockfile
half** ships — the root `uv.lock` joins the orchestrator's lockfile
targets (`halyard_edit::LOCKFILE_TARGETS`), the adapter's
`patch_lockfile` declines at uv's own documented posture (*"managed by
uv and should not be edited manually"*, VERIFIED in
`docs/research/pypi-uv-grammars.md` §8 — the npm family's
package-lock/yarn/bun native-only shape), and the §9.2 rule-4 native
refresh ships (`uv lock --offline`, the installed tool's documented
refresh) with the caller-side verifier pinning the observed fidelity: a
member bump moves exactly the member's `version` row, everything else
refuses `E-LOCK-NATIVE`. The cell's recorded-open remainders: the
corpus-lane replay on 2 real repos (token/network-bound, the M7 lane
discipline), and the custom-index/trusted-publishing config surface
(the plan schema is frozen, ADR-0055; the argv stays bare — uv's own
posture governs).)*

*(As-built note, 2026-11-26 (ADR-0057): the M8 row's **Go modules**
cell ships — the `halyard-eco-gomod` adapter (the §7.3 discovery
subset at the VERIFIED go.mod/go.work grammar: `use`-directive
workspaces with the root claimed only by `use .`, the single-module
posture without a go.work, workspace-proven internal edges — a use
member require or a local-path replace — and `ReqSpec::Other`
verbatim requirements per ADR-0006), **tag-only planning** (the
`Tag` version sources, the planner's tag-only materialization from
the §8.2 release base tag, the zero-version initial release, the
`major_version_suffix` release guard refusing below-major targets as
recorded skips), and the **subdir tag shapes** (`v{version}` /
`{dir}/v{version}` through the shared appendix-A.3 template grammar).
The release half: Go rows carry `publish: None` (no registry decision
exists — the publish engine's skip is pinned), the tag-target probe's
explicit `go` arm (the documented HEAD fallback, now the adapter's own
contract), and the apply shell's manifest map routes `go.mod` → the
fail-closed tag-only edit seam. The cell's recorded-open remainders:
the corpus-lane replay on 2 real repos (token/network-bound, the M7
lane discipline), and the GOPROXY existence-probe arm (a tag-only
ecosystem has no publish step to resume — unstarted, recorded).)*

*(As-built note, 2026-11-26 (ADR-0058): the M8 row's **Maven** half
ships — the `halyard-eco-maven` adapter (the §7.3 discovery subset at
the VERIFIED pom.xml grammar: recursive `<modules>` aggregation, the
parent-coordinates match refusing mismatches, parent inheritance
through the workspace-inheritance machinery, the semver-canonical
version strategy per ADR-0056's discipline, the coordinate-proven
internal edges), the byte-preserving edit seam (read-back verified,
the apply shell's manifest map routes `pom.xml`), the tag-target
probe's explicit `maven` arm, and the publish posture — rows carry
`publishable = false` until a `mvn` argv grammar exists; the
planner's registry arm names `maven-central` and the engine records
the `publish_disabled` skip. The cell's recorded-open remainders: the
**Gradle** half (a `build.gradle(.kts)` version is arbitrary
Groovy/Kotlin build code — an evaluated, VERIFIED grammar gates it),
the corpus-lane replay on 2 real repos (token/network-bound, the M7
lane discipline), and the `mvn deploy` publish argv arm.)*

*(As-built note, 2026-11-28 (ADR-0058 continued): the Maven/Gradle
cell's **Gradle** half ships — the gate ADR-0058's Consequences named
(*"a `build.gradle(.kts)` version is arbitrary Groovy/Kotlin build code
… extracting one without an evaluated, VERIFIED grammar would guess"*)
is lifted by `docs/research/gradle-grammars.md` (the Project API's
writable `Object` `version` property — *"The version of this project.
Gradle always uses the `toString()` value of the version. The version
defaults to `unspecified`."*; the Building Java Projects guide's
`version = '1.2.1'` / `version = "1.2.1"` pair). The `halyard-eco-maven`
crate gains a `gradle` grammar module (the hand-rolled, offset-preserving
literal-assignment scanner — `//` line and `/* */` block comments
skipped in place, sibling string literals skipped, the documented bare
`version = <string-literal>` assignment captured with its inner-byte
span; a double-quoted value carrying `$` is a Groovy `GString` / Kotlin
template — interpolation, non-literal; every other right-hand side — a
property reference, `gradle.properties` lookup, version-catalog
accessor, plugin convention, closure — recognized but non-canonical).
The Gradle half rides `Ecosystem::Maven` (the Maven/Gradle cell's single
ecosystem — both publish to Maven Central) with a new
`ManifestFormat::GradleBuild` variant; every `build.gradle` /
`build.gradle.kts` in the committed tree is a standalone Maven row (the
per-file shape the Dockerfile and gemspec cells established), the last
`version = …` assignment in document order wins (the Project setter's
ordinary overwrite — no override *rule*, no superseded warning), only
semver-parseable literals are canonical (the ADR-0056 fail-closed
discipline), the byte-preserving edit seam (read-back re-scan verified,
the apply shell routes `build.gradle` / `build.gradle.kts` → the maven
adapter's Gradle patch), the tag-target probe's `maven` arm branches by
manifest path, and the publish posture rides the Maven cell's disabled
shape (`publishable = false`, `maven-central`, no `gradle` argv grammar
— the credential surface is `~/.gradle/gradle.properties` + the
`publishing` block, no documented env-var grammar). The Gradle half's
recorded-open remainders: the `settings.gradle` `rootProject.name` /
`include` grammar (the multi-project aggregator shape), the
`project(":sub")` dependency edge (cross-package cascade rides the
explicit `[[link]]` config surface in the meantime), the `gradle
publish` / `gradle build` argv arm, the `gradle.properties` version
site, and the corpus-lane replay on 2 real repos.)*

*(As-built note, 2026-11-28 (ADR-0058 continued): the Gradle half's
first two recorded-open remainders lift — the **settings-file
governance** (the multi-project aggregator shape) and the
**`project(":sub")` dependency edge** land at the VERIFIED grammar
(`docs/research/gradle-grammars.md` §6/§7: the Settings API's
*"The root project's name defaults to the name of the directory
containing the settings file"*, the descriptor's writable `name`
setter, `include`'s *"The last element of the supplied path is used as
the project name"* with the root-project-relative directory conversion
and the implicit-parent rule). The settings files join the discovery
walk (never package manifests — no version slot); a settings file
governs its directory subtree: the root build file is named by
`rootProject.name` (last literal assignment wins, the descriptor
setter's overwrite; a non-literal row warns and falls to the documented
directory default), each include-proven member is named by its path's
last element (implicit parents included), an unincluded build file
keeps the standalone row with a warning (`unincluded-gradle-build`), a
proven member without a build file warns on the root row
(`include-without-manifest` — Gradle permits build-less projects), and
an ambiguous settings pair (`settings.gradle` + `settings.gradle.kts`)
declines all provenance (`ambiguous-settings` — fail-closed, nothing
guessed). The dependency edge: only a top-level `dependencies { … }`
block is the owner's (nested `allprojects`/`subprojects` blocks are
consumed unmodeled; `evaluationDependsOn` is a build-order declaration,
not a cascade edge), only the leading-`:` root-relative literal is the
proven shape (relative paths and `$` templates warn
`non-canonical-project-dep`), a proven path resolving to an
include-proven member rides `ReqSpec::PathOnly` as an internal edge
(the plan contract's no-version-constraint shape — nothing to rewrite;
the graph, the `affected` closure and the plan's topological publish
order consume it; the cascade policy stays the planner's own and
`[[link]]` remains the forced-cascade surface), and a path nothing
proves warns `unresolved-project-dep`. One full red→green cycle per
slice; the grammar/discovery contract tests, the CLI e2e (the governed
names end-to-end; the edge's differential — the plan's `order` puts the
dependency before its dependent against the no-edge control),
bench `settings_scan` / `gradle_deps`, examples `scan_settings` /
`gradle_deps`. The Maven/Gradle cell's recorded-open remainders: the
`mvn deploy` / `gradle publish` argv arms (no documented env-var auth
grammar), the `gradle.properties` version site, and the corpus-lane
replay on 2 real repos.)*

*(As-built note, 2026-11-26 (ADR-0059): the M8 row's **NuGet** cell
ships — the `halyard-eco-nuget` adapter (the §7.3 discovery subset at
the VERIFIED SDK-style `.csproj` grammar: the `Sdk` attribute gate, the
documented identity chain `PackageId` → `$(AssemblyName)` → the
manifest file stem, the pack-slot version strategy `PackageVersion` →
`Version`, the path-proven `<ProjectReference>` internal edges), the
byte-preserving edit seam (read-back verified, the apply shell's
manifest map routes `*.csproj`), the tag-target probe's explicit
`nuget` arm, and the publish posture — rows carry `publishable = false`
until a `dotnet` argv grammar exists; the planner's registry arm names
`nuget.org` and the engine records the `publish_disabled` skip.
As-built 2026-11-27 (ADR-0059 continued): the cell's **publish half**
ships — the `dotnet pack`/`dotnet nuget push` argv arm (the documented
two-step flow the push reference states itself: *"It doesn't create a
package. To create a package, use `dotnet pack`."* — VERIFIED in
`docs/research/nuget-grammars.md` §11; bare pack, then the documented
official-server push, the credential riding the documented
`NUGET_API_KEY` env pair, the dry forecast running the packaging half
only — the push has no documented dry form), the nuget.org
flat-container probe (the VERIFIED `PackageBaseAddress` grammar:
`GET {base}/{LOWER_ID}/index.json`, 404 ⇒ none) registered under the
plan contract's `nuget.org` registry name, rows `publishable` at the
documented packability gate (`<IsPackable>false</IsPackable>` keeps the
row unpublishable), and the nuget.org row in the doctor's publish-auth
table. The cell's recorded-open remainders: the non-`.csproj` project
types, CPM version resolution, and the corpus-lane replay on 2 real
repos.)*

*(As-built note, 2026-12-31: the remainders above are lifted —
`halyard-eco-nuget` plans every SDK-style project type (`.csproj`,
`.vbproj`, `.fsproj`; case-insensitive extension, the identity falls to
the file stem) and Central Package Management: the nearest-scope
`Directory.Packages.props` `PackageVersion` rows resolve version-less
`<PackageReference>` rows with the props row as the edit site, a
`VersionOverride` attribute or element child wins over the central row,
`<GlobalPackageReference>` rows apply to every project in scope, a
`<PackageReference>` naming a member identity is the internal edge, an
exact semver pin cascades and is rewritten when its member bumps, and
commented/conditioned rows, non-UTF-8 props files and tainted
element-body values are unmodeled. `halyard-discover` collects
`Directory.Packages.props` and the three project extensions, and the
apply shell routes them to the nuget patch. The corpus-lane replay on 2
real repos stays recorded-open.)*

*(As-built note, 2026-11-27 (ADR-0060): the M8 row's **Dart/pub** cell
ships — the `halyard-eco-dart` adapter (the §7.3 discovery subset at
the VERIFIED `pubspec.yaml` grammar: the pub-workspace discovery with
recursive `workspace` entries, members gated on `resolution: workspace`,
the documented `packages/*` single-glob form expanded over the
committed tree, the stray-file refusal scoped to pubspecs between the
root and a member, the three-number semver version strategy per
ADR-0056's discipline, the two-proven internal edges — a dep **naming**
a member resolves to the workspace copy regardless of its declared
source, and a `path:` dep resolving to a member manifest), the
byte-preserving edit seam (read-back verified, the apply shell's
manifest map routes `pubspec.yaml`), the tag-target probe's explicit
`dart` arm, and the publish posture — rows carry `publishable = false`
until a pub.dev auth grammar exists (the documented pub environment
surface carries no token variable); the planner's registry arm names
`pub.dev` and the engine records the `publish_disabled` skip. The
cell's recorded-open remainders: the VERIFIED `dart pub publish` argv
arm, the pub.dev probe arm, the `dart pub get` lockfile refresh, the
glob superset beyond the single-`*` form, and the corpus-lane replay
on 2 real repos.)*

*(As-built note, 2026-11-27 (ADR-0061): the M8 row's **RubyGems** cell
ships — the `halyard-eco-rubygems` adapter (the §7.3 discovery subset at
the VERIFIED gemspec grammar, `docs/research/rubygems-grammars.md`: the
specification-reference's *"Versions shall be represented by three
non-negative integers"* strategy — two-component and four-segment
spellings warned and never rewritten per ADR-0056's discipline; the
deterministic-specs literal-assignment grammar — a computed or
conditionally guarded `version` row is consumed unmodeled, never a
slot; every gemspec in the committed tree is a standalone package row —
the gem is the package, the manifest is the gemspec file; name-proven
internal edges: a dependency **naming** another discovered gemspec
drives the cascade, every RubyGems requirement — `~>` included — rides
verbatim), the byte-preserving edit seam (read-back verified, the apply
shell routes through the owning package's ecosystem), the tag-target
probe's explicit `rubygems` arm, and the publish posture — rows carry
`publishable = false` until the `gem push` argv arm lands (ADR-0061
D5's documented posture: the credential surface is the local
`~/.gem/credentials` file, no env-var grammar); the planner's registry
arm names `rubygems.org` and the engine records the `publish_disabled`
skip. This note landed 2026-11-27 (the drift the ADR-0062 session and
the Docker session each recorded — the row belongs to the ADR-0061
session's author); the cell's recorded-open remainders: the
`gem build`/`gem push` argv arm, the rubygems.org probe arm, and the
corpus-lane replay on 2 real repos.)*

*(As-built note, 2026-11-27 (ADR-0062): the M8 row's **`generic`** cell
ships — the config-declared escape hatch for repositories no manifest
grammar covers: the `[[generic]]` config surface (`name`/`file`/
`pattern`, one entry = one package over one regex-edited version file),
the load-time validation with the new `E-CFG-GENERIC` code (the pattern
compiles under the `regex` crate's syntax and carries exactly one
capture group named `version`; names and files are unique), the
config→discovery channel (`DiscoverInput.generic`; the shell resolves
config before discovery — the `[[link]]` entries ride the same channel
into `detect_links` for the first time), the semver-canonical capture
strategy per ADR-0056's discipline, the row shape (`publishable =
false`, the release carries **no publish decision** — the plan names no
registry, the tag is the artifact; the engine records the
`no_publish_contract` skip), the planner gates, the apply-shell routing
through the owning package's ecosystem, and the path-aware tag-target
probe arm. The cell's recorded-open remainders: the multi-file package
form and pattern arrays, shared version files, multiple-match grammars,
and the corpus-lane replay on 2 real repos.)*

*(As-built note, 2026-11-27 (ADR-0063): the M8 row's **`Docker image
tags`** cell ships — the last M8 ecosystem cell: the `Dockerfile`
grammar (the hand-rolled, offset-preserving scanner — the VERIFIED
quote set in `docs/research/docker-image-tags.md`), the per-file
package row shape (every `Dockerfile` in the committed tree is a
standalone package row), the identity chain (the OCI
`org.opencontainers.image.title` label → the containing directory → the
manifest path), the OCI version-label strategy
(`org.opencontainers.image.version` is the edit site; only
semver-parseable values are canonical per ADR-0056's discipline; a
`FROM` row's tag names the **base** image and is consumed unmodeled;
Docker's documented override rule makes the LAST version label the
site, superseded rows warn), the byte-preserving edit seam (read-back
re-scan verified), the apply-shell routing (`Dockerfile` → `docker`),
the tag-target probe's explicit `docker` arm, and the publish posture
(the engine's disabled shape — the registry arm names the documented
default host `docker.io`, the engine records the `publish_disabled`
skip, no tool is spawned). The cell's recorded-open remainders: the
suffixed/`-f` manifest variants, stage-reachability modeling, the
`docker build`/`docker push` argv arm, the docker.io probe, and the
corpus-lane replay on 2 real repos.)*

*(As-built note, 2026-12-31 (ADR-0058/0059/0061/0063 continued): the
real-manifest replay and the recorded-open remainders close. The NuGet
cell inherits a project's pack version from the nearest
`Directory.Build.props` when the project declares none (the props file
is the edit site, apply routes it to the nuget patch; non-semver
inherited spellings warn), MSBuild property-expression central rows
warn `unevaluated-property`, and the real public CPM replay is recorded
in `docs/replay-nuget-cpm.md` (GeoTimeZone, TwilightBoxart; slngen and
DedicatedThreadPool triage). The Docker cell discovers the suffixed
manifest variants (`Dockerfile.<suffix>`, `<stem>.Dockerfile`) across the
walk, adapter and apply-shell routing, with the variant discriminator
qualifying the directory-derived identity (`services/api/Dockerfile.dev`
→ `api.dev`; a root variant keeps its manifest path). The Maven/Gradle
cell reads the inherited `version` project property from the nearest
`gradle.properties` (edit site in the props file; the build file's own
`version = …` wins) and ships the `mvn deploy` (dry: `package`) /
`gradle publish` (dry: `--dry-run`) argv grammar plus the exact Maven
Central probe (the group is resolved per target from the pom's
project/parent groupId or the Gradle build file's literal `group = …`;
the repository path is probed for 200/404), flipping Maven/Gradle rows
to publishable. The RubyGems cell
ships `gem build` / `gem push` (dry: build only), the `GEM_HOST_API_KEY`
auth variable, the rubygems.org API v2 version probe, and flips
`publishable = true`. The planner's synchronized-version model unions
every package whose `version_site` is the same file + span (a
`Directory.Build.props` `<Version>`, a `gradle.properties` `version`, a
Maven parent pom's inherited `<version>`): all members take the
strongest bump (the `lockstep_group` cascade reason) and release
together at one target, with `E-PLAN-CONFLICT` left as the guard when
rows compute differing targets. The Maven/Gradle/RubyGems corpus replay
is recorded in `docs/replay-other-cells.md` (gson and mockk now plan
lockstep). The Docker cell's publish half
ships: `docker build -t <registry>/<repository>:<version> [-f <variant>] .`
(dry runs the build half only; `docker push` has no documented dry form)
then `docker push <image>`, the Docker Hub API 2-beta tag probe
(`HEAD hub.docker.com/v2/namespaces/<namespace>/repositories/<repository>/tags/<tag>`,
an unqualified name resolving to the `library` namespace) registered
under the plan contract's `docker.io` registry name, and rows whose
identity is a valid Docker repository name and whose version is a valid
Docker tag flip to `publishable = true`. A bare unquoted label value
running to the end of the line parses (the span closes one byte past the
last value byte). The Docker grammar models `ARG` scope
and the stage-reachability rule: an exact `$NAME` / `${NAME}` label
value resolves through the same stage's `ARG` default (a value-less
redeclaration inherits the global default) with the `ARG` default as
the edit site, and a label carried by a stage the final `FROM` chain
does not reach warns `unreachable-stage-label` and is ignored. The
Docker corpus replay is recorded in `docs/replay-docker.md`. The NuGet
CPM reader resolves a central row's exact `$(Prop)` through a literal
property defined in the same `Directory.Packages.props` (the property
value's span is the edit site; chained, conditioned or imported
expressions stay raw and warn `unevaluated-property`), and a
conditioned `<ItemGroup>` is detected from the group's own open tag
rather than from the text of earlier rows. The RubyGems adapter
resolves a dynamic gemspec version expression through the gem's own
files: a constant path (`Rack::VERSION`, `Sinatra::Contrib::VERSION`)
through a `version.rb` under the gem root (nested `module` nesting
builds the qualified name; the literal span in `version.rb` is the edit
site) and a local variable bound to a `File.read(...'VERSION'...)` call
through the gem-root `VERSION` file (its trimmed content is the edit
site); the apply shell routes `version.rb` and `VERSION` to the
rubygems patch, and the discovery walk collects both files. The
Dart/pub cell's publish half ships: `dart pub publish` (dry: the
documented `--dry-run`), the pub.dev Hosted Pub Repository API V2
package probe (`GET pub.dev/api/packages/<name>`, a `versions` row
match), registered under `pub.dev`, and rows flip `publishable = true`
unless the pubspec opts out with `publish_to: none`.
)*

### YEAR 3 — Moat & platform

| Milestone | Scope | Gate |
|---|---|---|
| **M13 (T+36→T+42)** **Native Rust API differ** | `halyard-api`: syntax-level public-surface extraction (`ra_ap_syntax`, macro-aware for common derive/`pub use` patterns), per-item signature hashing, feature-gated item tracking, semver classification (add/remove/change, trait impl blast radius). Advisory tier first, then enforcing; confidence score; escape hatch to `cargo-semver-checks` for full fidelity | vs cargo-semver-checks on top-500 crates' real release pairs: ≥ 95 % recall on breaking changes, ≥ 90 % precision, ≥ 50× faster |
| **M14 (T+42→T+46)** Embeddable library & bindings | Stabilize `halyard-core`/`plan` as semver'd library; Node (napi) & Python (PyO3) bindings; WASM build for browser planning (paste repo URL → remote plan via forge API in "no-clone" read-only mode) | docs + examples; bindings published by halyard itself |
| **M15 (T+46→T+50)** Distributed/shared cache & remote mode | Optional cache sync (OCI registry / S3 / GH cache), content-addressed cache compatible with `sccache`-style backends; **no-clone planning** via forge Git protocol v2 `filter=tree:0 + fetch-by-path` experiment | cold-CI no-op ≤ 150 ms incl. fetch (target) |
| **M16 (T+50→T+54)** Release orchestration | Multi-repo release trains (cross-repo cascade), staged rollouts, canary → GA promotion, rollback assist (`yank`/`deprecate` workflows), provenance-gated promotion | demo with 3-repo dependency chain |
| **M17 (T+54→T+60)** Optional AI assist (offline-first, BYO model, never required, never in the critical path) | Draft human-quality release notes/migration guides from plan + diffs; PR title suggestion; breaking-change detector *advisory* feeding §M13; deterministic fallback always available; outputs flagged and reviewable in the PR | evaluation harness with human-rated corpus |

### YEAR 4+ — Standardization & sustainability (optional)
Open spec for `halyard-plan` as vendor-neutral release-intent format; conformance suite; governance (foundation / CNCF-style sandbox), long-term support branches, commercial support/hosted offering (strictly optional, core stays OSS).

---

## 18. Risk register

| Risk | Impact | Mitigation |
|---|---|---|
| `gix` API churn / missing features (Bloom, tree-diff memo) | Perf plan slips | M0 spike; thin `halyard-git` abstraction; ability to contribute upstream; fallback path using plumbing subprocess behind a feature flag **for diagnostics only** |
| Lockfile patcher diverges from Cargo output | Corrupt/noisy lockfiles | Differential CI on every Cargo release (beta/nightly channels), automatic `NeedsNative` fallback on any unrecognized shape |
| Shallow/partial clone variability across CI providers | Wrong plans | `doctor`, degraded-mode warnings, `halyard fetch`, tests per provider |
| Squash-merge repos lacking conventional titles | Zero bumps / confusion | `check` job, `explain` shows "ignored: non-conventional", `bump_unknown` policy, change-files as escape hatch |
| Registry/OIDC behaviour changes | Publish failures | `VERIFY` research notes, contract tests, nightly live probes, token fallback |
| GitHub secondary rate limits | Failed runs | Pacing, call budget, minimal calls by design, resumable |
| Scope explosion (ecosystems/forges) | Quality dilution | Year-1 scope fixed to Cargo+npm+GitHub; adapters gated by conformance suites; plugin system moves long-tail out of core |
| Perf claims unprovable | Credibility | Public reproducible benchmark site, fixed corpus by SHA, methodology doc |
| Single-maintainer bus factor | Project risk | ADR discipline, agent-ready tasks, docs-first, contributor ladder |

---

## 19. Open decisions (`DECISION-NEEDED`, with defaults)

1. JSON editing: hand-written span scanner vs `biome_json_parser`. **Default:** hand-written, fuzzed.
2. YAML (pnpm-lock) editing: restricted span scanner vs full lossless YAML crate. **Default:** restricted scanner + native fallback.
3. Cache format: bespoke append-only mmap vs `redb`/`sled`-like KV. **Default:** bespoke (only crate with `unsafe`).
4. HTTP client: `ureq` vs `reqwest`-blocking vs `hyper`. **Default:** `ureq` + rustls (smallest, no async runtime).
5. Tag/branch naming defaults: `halyard/release/<base>`. **Default:** keep.
6. Default `cascade`: `when-unsatisfied` vs `always`. **Default:** `when-unsatisfied` for libs; `always` for workspaces publishing binaries — determined by M6.1 replay data.
7. License: **Default:** MIT OR Apache-2.0 (Rust ecosystem norm).

---

## 20. Definition of Done (global checklist for every PR by a human or agent)

- [ ] Task ID referenced; acceptance criteria in the milestone table met and demonstrated by tests.
- [ ] No new `unwrap/expect/panic/index` outside tests; no `unsafe` outside `halyard-cache`.
- [ ] Public items documented; error variants have codes + docs page.
- [ ] Deterministic output verified (run twice, byte-compare; run with shuffled FS order).
- [ ] Added/updated: unit + property + (if parser) fuzz target + (if output) snapshot.
- [ ] Perf: relevant `iai-callgrind` benches updated; no regression > 2 % instructions; zero planning-path `execve` (strace test).
- [ ] Idempotence + failure-injection tests for any new effect step.
- [ ] Docs updated (`docs/`), ADR written if a decision was made, schema regenerated.
- [ ] `halyard plan` on `corpus/` shows no unexplained diffs vs golden.

---

## 21. Appendix A — Reference pseudocode

### A.1 Planner (pure)
```text
fn plan(snap, cfg):
  bumps[pkg] = Bump::None; reasons[pkg] = []
  # 1. direct bumps
  for pkg in snap.workspace.packages:
     for c in snap.history.per_pkg[pkg]:
         if c.release_as_for(pkg) → force(pkg, that_version, ReleaseAs)
         else bumps[pkg] = max(bumps[pkg], cfg.map(c.parsed)); push Reason::Commit
     for cf in snap.change_files targeting pkg: bumps[pkg] = max(bumps[pkg], cf.bump)
     if pkg.base == Initial and no explicit: version = cfg.initial_version(pkg)   # e.g. current manifest version unchanged, tag only
  # 2. groups (fixed/linked) normalize
  # 3. cascade, reverse topo with SCC collapse
  changed = true
  while changed:                      # bounded by |V|
     changed = false
     for U in reverse_topo(bumped):
        for D in dependents(U):
            if needs_cascade(D, U, cfg) and bumps[D] < Patch:
                 bumps[D] = Patch; push Reason::Cascade{via:U}; changed = true
  # 4. materialize versions, tags, changelog entries, edit requests
  # 5. canonicalize (sort), hash → Plan
```

### A.2 Requirement rewriter (examples that must be test vectors)
| Old req | `U` new | Result |
|---|---|---|
| `0.4` | 0.5.0 | `0.5` |
| `^0.4.1` | 0.5.0 | `^0.5.0` |
| `=0.4.1` | 0.4.2 | `=0.4.2` |
| `~1.2.3` | 1.3.0 | `~1.3.0` |
| `>=1.0, <2` | 1.4.0 | unchanged (still satisfied) |
| `>=1.0, <2` | 2.0.0 | `>=2.0, <3` (policy: widen upper bound) *or* error `E-EDIT-UNREWRITABLE` — configurable |
| `workspace:^` | any | unchanged (resolved at publish) |

### A.3 Tag template grammar
`{name}` `{version}` `{major}` `{minor}` `{patch}` `{ecosystem}`; literal text otherwise. Matching compiles each template into `(prefix, suffix)` plus a version capture validated by `semver`. Scoped npm names (`@scope/name@1.2.3`) supported with `@` literal. Single-package default `v{version}`; independent default `{name}-v{version}`.

---

## 22. Appendix B — First 10 agent tasks to start (ordered)

1. `M0.1` scaffold (workspace, lints, CI, deny, ADR template).
2. `M0.7` schemas for plan + config (so everything else types against them).
3. `M1.1` core types, interner, `SmallBitset` with proptests.
4. `M1.2` conventional-commit parser + fuzz target.
5. `M1.3` version algebra + requirement rewriter vectors (A.2).
6. `M1.4` `EditSet` atomic apply.
7. `M0.5` `GitFixture` DSL.
8. `M1.5` Cargo discovery + differential test vs `cargo metadata`.
9. `M1.6` npm discovery + JSON span editor.
10. `M1.9` Planner v1 with naive history provider → first end-to-end `halyard plan` demo.

---

*End of document. Treat this as a living spec: every change to an invariant, schema, or budget requires an ADR and a version bump of this file.*
