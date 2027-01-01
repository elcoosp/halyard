# ADR-0070: CODEOWNERS coverage gate (M12 step 3)

- **Status:** accepted
- **Date:** 2027-01-01
- **Milestone:** M12 "Policy & compliance" — the CODEOWNERS half of
  ADR-0068's deferred list
- **Deciders:** autonomous implementation agent (per §0 rule 3)

## Context

M12's row names "CODEOWNERS approval". The approval state itself is a
forge fact (who reviewed the pull request) and stays a later,
network-bound step; what can be decided offline, deterministically and
without any forge contact is the **coverage** question: does every
package about to release have an owner according to the repository's
own CODEOWNERS document? That is the precondition an approval gate
would later act on, and it is testable offline like the rest of the
gate engine (I5).

## Decision

- **A CODEOWNERS parser in core** (`halyard_core::codeowners`): the
  documented line grammar (`pattern owner…`, whole-line and trailing
  inline `#` comments, blank lines, `[section]` headers ignored) and
  GitHub's **last match wins** rule.
  Patterns follow the documented gitignore-like shape: a leading `/`
  anchors to the root, a trailing `/` means everything under that
  directory, `*` matches within a segment and `**` crosses segments
  (the shared [`crate::glob`] grammar), and a pattern with no `/`
  matches a basename at any depth. Fail-closed: a rule line with no
  owner (after any inline comment strips) or a `!` negation pattern is
  an error, not a silent skip — GitHub reads an ownerless rule as
  "explicitly unowned", this parser refuses the document instead so an
  unowned path can never pass.
- **One more gate kind**: `kind = "codeowners"` with `packages` globs
  (which pending releases to check) and an optional `file` (the
  CODEOWNERS path; otherwise GitHub's documented lookup order —
  `.github/CODEOWNERS`, `CODEOWNERS`, `docs/CODEOWNERS`). One document
  governs a repository, so two gates naming different files refuse
  `E-CFG-POLICY`.
- **The gate's subject** is each selected pending release's manifest
  path. It fails closed when the document is missing, unparseable, when
  a manifest path matches no rule, or when the manifest path is unknown.
  It passes when no selected package is releasing (nothing to own) or
  when every selected path resolves to an owner.
- **Evaluation inputs** grow one field: `PolicyInputs` carries the
  workspace package names, the `(name, manifest path)` rows, the pending
  releases, the CODEOWNERS text and the clock. `evaluate` keeps its
  step-1 signature as a convenience wrapper without a document, and
  `evaluate_with` takes the full input — both pure.
- **Not implemented**: the approval state (who approved), so a gate
  cannot yet answer "CODEOWNERS owners approved this PR"; required
  checks and the vulnerability scan stay open too.

## Consequences

- A repository can gate its releases on ownership coverage today, with
  no network and no forge credentials; the CLI reads the document, the
  engine stays pure and testable with literal inputs.
- The CODEOWNERS grammar subset is documented here; a pattern form the
  subset does not cover falls through to the other rules (an unowned
  path fails closed rather than passing silently).
