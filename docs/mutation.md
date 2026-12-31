# Mutation testing (cargo-mutants)

The nightly `mutation testing (rotating crate)` job runs one slice of
`halyard-core` per night (`--shard k/8`, `k = day-of-year % 8`; the slices
are 0-indexed and cargo-mutants rejects `k == n`). All eight slices run
locally the same way:

```bash
cargo mutants --in-place --no-shuffle -p halyard-core --features ci-bundle \
  --timeout 120 --shard <0..7>/8
```

Always check `git status` afterwards: `--in-place` edits the worktree while
it runs.

## Known-equivalent survivors

Fourteen mutants survive on `main`. Each is a comparison that no test can
observe — either the branch is unreachable through the public API or the
mutated expression computes the same value:

| Slice | Site | Why it survives |
|---|---|---|
| 0/8 | `affected.rs` `idx >= graph.len() \|\| reasons.get(idx).is_none()` | `reasons` is built with `graph.len()` slots, so the right disjunct is false for every in-range id; `&&` only changes the out-of-range case, which the `reasons` guard already catches |
| 0/8 | `bitset.rs` `ensure_spill_words` `spill.len() < words` → `<=` | reallocating to the same length copies the same bits |
| 5/8 | `planner.rs` `direct_bumps` `initial && released_commits > 0` → `>=` | with zero released commits no bump is raised, so the package never reaches the release list |
| 6/8 | `planner.rs` `promote_pending_stable` `\|\| out.contains_key(&pkg.id)` | a package with a configured channel already carries a target row, so the first two disjuncts decide |
| 6/8 | `planner.rs` `collect_rewrites` `dedup_by` (three comparisons) | the rewrite list is already unique per site by construction, so the dedup call is defensive |
| 6/8 | `planner.rs` `release_bump` `!target.pre.is_empty() && same_triple(..)` → `\|\|` | on every reachable channel advance the derived bump equals `minimal_bump` |
| 7/8 | `release_state.rs` `reconcile_package` (five comparisons) | equal-version tag ties never occur for one template; `>` vs `>=` on distinct tags and the `==` guard order are unobservable |
| 7/8 | `rewrite.rs` `format_comparator` precision arm `1 =>` | a one-segment raw comparator always rewrites through the same branch as the default arm |

If a future change makes any of these reachable, the mutation job will start
reporting it as `MISSED` again — that is the signal, not a regression.
