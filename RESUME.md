# RESUME — Halyard: Blood language support

Written 2026-12-28 ~13:45 Europe/Paris (machine shutdown at 15:20 Paris).

## State

- Repo: `~/Documents/repos/halyard`, branch `feat/blood-ecosystem`.
- Head commit pushed: `afbe8a6` (`test(halyard-cli): keep the channel fixture subprocess hermetic in Actions`),
  before that `173cca5` (ADR remainder note) and `94ec5a4` (`feat(halyard-eco-blood): the Blood language adapter (M8, ADR-0064)`).
- PR: https://github.com/elcoosp/halyard/pull/59 — open, mergeable; Louis said "can merge the pr"
  (merge once CI is green; `gh pr merge 59 --repo elcoosp/halyard --match-head-commit <sha>`).
- CI: last check on `afbe8a6` was mostly pending/queued (the elcoosp Actions queue was ~45 min behind
  all afternoon). The first run failed only `cli_channel::branch_binding_plans_its_channel` because
  GitHub Actions exports `GITHUB_HEAD_REF` on pull_request; fixed by `env_remove("GITHUB_HEAD_REF")`
  in that test's subprocess helper (commit `afbe8a6`).
- All local tests green: `halyard-eco-blood` (25), `halyard-core --test planner_blood` (3),
  `halyard-cli --test cli_blood` (3), `cli_blood_corpus` (11 real repos), `cli_channel` (8),
  clippy `-D warnings`, `xtask check-layers` (31 crates), `check-docs-site`, `forge fmt --check`.

## What is done

- `crates/halyard-eco-blood` (new): Blood adapter (parser `src/grammar.rs`, `src/tag.rs` `v{version}`,
  `src/edit.rs` fail-closed tag-only seam, `src/lib.rs` discovery: member globs `pkg/*`, `pkg/**`, `.`;
  internal edges by name / `.Path`; repo-root `CHANGELOG.md`; tag-only rows, no publish decision).
- Core: `Ecosystem::Blood` (tag-only), `ManifestFormat::Blood`, `E-DISC-NO-PACKAGE` message.
- `halyard-discover`: adapter registered, walk collects `package.blood`/`workspace.blood`,
  discovery-level Fixed "blood" group (one shared version+tag per release).
- `halyard-edit` routing for both manifests; CLI probe arm; xtask layer rule; README; error page;
  init message; architecture note.
- Docs: `docs/adr/0064-blood-language-adapter.md`, `docs/research/blood-manifests.md`.
- Dogfood: 10 GitHub-backed Blood lib threads pinged (bjv, clot, coag, thrombin, fibrine, trabecule,
  aorte, cicatrix, glotte, moroi). Results so far: aorte CI green, fibrine CI green, moroi local green
  (not pushed — hold), trabecule local green + CI run 52298687395 queued, bjv/thrombin/coag/glotte
  local green and CI queued behind the Actions backlog. NOTE: their workflows currently install
  halyard from `--branch feat/blood-ecosystem`; after merge, tell them to switch to `main`
  (and optionally drop `continue-on-error`).

## Next steps when the machine is back

1. `gh pr checks 59 --repo elcoosp/halyard`; if green, merge PR #59 with `--match-head-commit` on the
   current head SHA; if a job failed, read its log with `gh api repos/elcoosp/halyard/actions/jobs/<id>/logs`.
2. Confirm the queued lib CI runs (trabecule 52298687395, aorte, etc.) show the halyard job green;
   reply to the sending threads.
3. Post-merge: ping the libs to point their halyard job at `--branch main` (or a pinned tag) and drop
   `continue-on-error` once they are comfortable.
4. Recorded-open (ADR-0064): §11.1 tag-phase reconciliation is manifest-version-based (Go tag-only
   shape); no Blood lockfile patcher (`package.lock` has no members); `grants`/`batches` and the
   `toolchain` pin are parsed but unmodeled.
