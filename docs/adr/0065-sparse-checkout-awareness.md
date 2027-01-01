# ADR-0065: sparse-checkout awareness (M10 scale)

- **Status:** accepted
- **Date:** 2027-01-01
- **Milestone:** M10 "Scale & monorepo" — "sparse checkout aware"
- **Deciders:** autonomous implementation agent (per §0 rule 3)

## Context

Discovery walks the **working tree** (`ignore::WalkBuilder` in
`halyard-discover::collect_ctx`, §6.1). A `git sparse-checkout` keeps
the committed tree intact but checks out only a cone of directories.
Under a sparse slice, committed package manifests outside the cone are
simply absent from the walk:

- a glob-member workspace (`members = ["crates/*"]`, npm `workspaces:
  ["packages/*"]`, Gradle `include`) **silently shrinks** — the hidden
  packages disappear from the workspace, from the plan, and from the
  `affected` closure, with no error at all;
- an explicitly-listed member fails later with a misleading
  `E-DISC-GLOB` ("explicit member has no directory in the committed
  tree") when the directory *is* in the commit, only not checked out.

"Missing package dir" and "not-checked-out committed path" are
different facts, and only the second is recoverable by widening the
cone. Planned work (§14.1 budget row "sparse checkout aware") is to
refuse or degrade honestly instead of shrinking the workspace.

## Decision

- **The git engine owns the probe** (`halyard_git::sparse`,
  `sparse_status(root, is_package_manifest) -> SparseStatus { active,
  hidden }`). In-process gix only (invariant I6, no `git` subprocess):
  `core.sparseCheckout` set **or** a non-empty
  `$GIT_DIR/info/sparse-checkout` file marks sparse mode active; then
  the HEAD tree is walked and every committed path matching the shared
  manifest predicate that is not present as a file in the working tree
  is collected, sorted, deduped. Not sparse ⇒ `active: false`,
  `hidden` empty by construction (a deleted working-tree file outside
  sparse mode is **not** a sparse hiding).
- **One manifest predicate, shared**: `halyard_discover::is_manifest_path`
  is the walk's own predicate, made public. The hidden set therefore
  means exactly "the files the walk would have read".
- **Refuse when a committed manifest is hidden** (`E-DISC-SPARSE`,
  new page + index rows): the shared pipeline
  (`context_with_base` — `plan`, `status`, `affected`, `graph`,
  `apply`, `check`, `bench`, `pr`, `release`) refuses **before
  discovery** (so a hidden explicit member's misleading `E-DISC-GLOB`
  never masks the sparse fact), naming the count, up to five hidden
  paths and the fix (`git sparse-checkout add <first-dir>` /
  `git sparse-checkout disable`). The two commands that discover
  outside `context_with_base` — `init` (its survey) and `fetch` — run
  the same guard first. Commands never plan over a shrunken workspace.
- **Proceed when the cone covers every manifest**: a sparse checkout
  with zero hidden committed manifests is a complete workspace; it
  plans exactly as before. This is the honest "sparse checkout aware,
  not sparse checkout forbidden" line.
- **`doctor` reports the posture**: a `sparse-checkout` check row
  (`full working tree` / `sparse checkout active: every committed
  manifest is in the checkout` / `hides N … (see E-DISC-SPARSE)`).
  Doctor keeps reporting instead of refusing (its job is diagnostics).
- **No degradation with a silent-shape risk**: refusing is the only
  honest answer when the plan's input set is unknown; a warning would
  still produce a plan over the slice and `--format json` consumers
  would act on it.
- **Known limit (documented, not probed)**: manually set
  `skip-worktree` index bits **without** sparse-checkout configuration
  (`git update-index --skip-worktree <path>` + a deleted working-tree
  file) are not detected — the guard reads sparse-checkout
  configuration (`core.sparseCheckout` + a non-empty
  `info/sparse-checkout` file), not the index; the planning read path
  is in-process gix without the index feature. Such a slice is an
  explicit manual index state, not a sparse checkout.

## Alternatives rejected

- **Warn and continue**: the plan/`affected` JSON is consumed by CI and
  releases; a plan computed over a silently-sliced workspace is wrong
  output, not a degraded measurement.
- **Walk the committed tree instead of the working tree**: the
  committed tree carries uncommitted-work semantics (the working tree
  is the user's edit surface, §9) — discovery reads the working tree
  by contract; switching under sparse mode would change which files are
  authoritative for edited manifests.
- **Shell out to `git sparse-checkout list` / `git ls-files`**:
  invariant I6 forbids subprocesses on the planning path.
- **A general `.gitignore`-aware missing-file report**: unrelated — an
  ignored category (build dirs) is pruned on purpose; the sparse cone
  is a checkout posture, not an ignore rule.

## Consequences

- `E-DISC-SPARSE` joins the error taxonomy (page + index row +
  `docs/site` reference row).
- `halyard_git::sparse::sparse_status` becomes a reusable seam for
  future partial-clone/probeless-checkout work.
- The probe costs one gix open + one HEAD-tree walk (only when sparse
  mode is active — a non-sparse repository pays two metadata checks
  and returns).
- Tests: four unit tests in `halyard-git` (full checkout, hidden
  manifests, complete cone, non-sparse deletion), one discovery walk
  test (a symlinked manifest is still followed) and six CLI e2e
  (`plan` refusal, explicit-member sparse refusal, `init`/`fetch`
  refusals, complete-cone plan, `doctor` posture).
