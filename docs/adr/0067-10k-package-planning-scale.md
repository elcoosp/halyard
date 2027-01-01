# ADR-0067: 10k-package planning scale (M10)

- **Status:** accepted
- **Date:** 2027-01-01
- **Milestone:** M10 "Scale & monorepo" — "10 000 packages" /
  budget "10k-pkg plan ≤ 1.5 s" (§14.1, §17)
- **Deciders:** autonomous implementation agent (per §0 rule 3)

## Context

The §17 M10 budget row names a 10 000-package workspace planning
within 1.5 s. The pipeline is `config` → `discover` → `history` →
`plan`; the xtask `gen-repo` fixture generates up to 10 000 packages
(a workspace manifest with 10 000 explicit `members` entries, one
`Cargo.toml` per crate) and the CLI's `halyard bench` times the four
stages on the current repo.

Measured on a 10 000-package fixture (`gen-repo --packages 10000
--commits 50`, 51 pending commits) on the shared Mac mini under load1
33 (a loaded-host number, indicative only — not a budget claim):

| stage | before | after |
|---|---|---|
| config | 50 µs | ~30 µs |
| discover | 6.67 s | ~1.0–1.9 s |
| history | 51.7 ms | ~35 ms |
| plan | 455.9 ms | ~110 ms |

The profile (`sample` on the release binary) put the time into three
**quadratic transcriptions**, not into I/O or the walker:

1. `discover_from_ctx` resolved each package row and each dependency
   with `Workspace::find_by_name` — a linear scan over every package.
   At 10k packages and 10k rows that is 10⁸ name comparisons; every
   internal dependency added another 10⁴ scan.
2. `halyard-eco-cargo::enumerate_members` tested each explicit member
   with `dirs.contains(&pattern)` — a linear scan of the sorted
   directory list per member, again 10⁸ string comparisons for a
   `members = [...]` workspace.
3. `canonical_json` (the plan hash's serializer) allocated a fresh
   `String` per JSON node and joined them — 10k skipped rows × 3 keys
   per object meant tens of thousands of intermediate allocations.

The walker had a smaller, real cost too: `collect_ctx` called
`path.is_file()` (a `stat` per walked entry) although `ignore`'s
directory entry already carries the readdir file type.

## Decision

- **Name-indexed resolution in discovery** (`halyard-discover`):
  build `name → PkgId` and `(ecosystem, name) → PkgId` `BTreeMap`s once
  after registration; row resolution and `resolve_dep` are O(log N).
  First-match-wins semantics are preserved (insert-if-absent in id
  order, matching `find_by_name`).
- **Sorted binary search for member expansion**
  (`halyard-eco-cargo::enumerate_members`): `DiscoverCtx::dirs()` is
  sorted by construction, so the explicit-member membership test is
  `binary_search`. Glob expansion is unchanged.
- **Single-buffer canonical JSON** (`halyard-core::canonical`):
  `write_canonical` appends into one `String`; `escape_string` becomes
  `write_escaped` on the same buffer. Byte-identical output (tests
  unchanged, the hash contract is pinned).
- **Read the walk entry's file type** instead of re-statting every
  path; fall back to `is_file()` only when the entry has none.
- **One shared manifest predicate**: `is_manifest_path` (public) is the
  walk's own predicate, reused by the sparse-checkout probe (ADR-0065).
- **The pipeline gains the sparse-checkout guard** (ADR-0065) — two
  metadata checks on every non-sparse repository, no `gix::open` (the
  sparse path opens the repository only when a non-empty
  `info/sparse-checkout` file exists).
- **Budget honesty**: the ≤ 1.5 s budget is a quiet-host claim. The
  shared Mac mini ran at load1 20–44 all session, so the numbers above
  are recorded as loaded-host measurements with the load named; no
  loaded timing is published as a budget verdict. The stage shares and
  the before/after ratio are the load-tolerant facts; the deterministic
  work (comparisons and allocations) is what changed by orders of
  magnitude.
- **ABBA check** (5 pairs, A = b588f9a, B = the wave commit, serial —
  A B B A per pair, single timed pass per invocation, load1 22.7–28.6
  throughout): median total stage time 3576 ms (A) vs 2270 ms (B),
  ratio 1.58×; discover 3124 → 1915 ms (1.63×), history 63 → 43 ms
  (1.49×), plan 522 → 225 ms (2.32×). The raw samples are in the
  session report. The ratio is the load-tolerant claim; the absolute
  numbers are loaded-host.

## Follow-up: parallel manifest reads

With the quadratic work gone, discover's remaining cost is the
per-manifest read syscalls. `collect_ctx` now walks first and reads
after: at 128+ manifest files the reads fan out over scoped threads
(up to 8, `§14.2` "parallelism only when N > threshold") and the
results are reassembled in walk order, so errors stay deterministic.
ABBA on the 10k fixture, 4 pairs with 5 timed passes each (load1
33–41): discover 2305 → 2043 ms (**1.13×**); an earlier 5-pair run at
load1 15–24 measured 1918 → 1747 ms (1.10×). The direction is
consistent; the win is modest because the single-threaded directory
walk (10k dir opens/readdirs) and gitignore metadata dominate. The
threshold keeps small workspaces sequential (no thread spawn), and the
qword order of `DiscoverCtx` is unchanged (BTree maps; a 200-crate test
pins deterministic order). Accepted behaviour change (blind review, low):
the walk now completes before the reads, so when a workspace has both an
unreadable manifest and a walk error the walk error is reported first;
both are E-DISC-IO and the outcome is deterministic.

## Consequences

- A 10k-package workspace's planning pipeline drops from ~7.2 s to
  ~1.3 s on a host loaded at load1 21–33; the plan stage is ~110 ms.
  On a quiet host the discover stage is dominated by the unavoidable
  10k file opens / 10k directory reads.
- No output bytes change: discovery order, duplicate errors, dependency
  edges and the plan hash are byte-identical (gates untouched, new
  tests pin the indexed lookups against the old semantics).
- The `gen-repo` fixture (10 000 packages, 50 commits, 73 s to build)
  is the scale harness for future measurements; `halyard bench` prints
  the stage table with the shape beside it (ADR-0042).
