# ADR-0069: CEL-subset expression gates (M12 step 2)

- **Status:** accepted
- **Date:** 2027-01-01
- **Milestone:** M12 "Policy & compliance" — "release gates as code (CEL
  expressions)" (ADR-0068's first deferred item)
- **Deciders:** autonomous implementation agent (per §0 rule 3)

## Context

ADR-0068 shipped the pure gate engine with four declarative kinds and
recorded **CEL expressions** as the next M12 step: the expression
language buys expressiveness once the vocabulary is in place. The
constraint that shaped step 1 still holds — evaluation must stay a pure
function of its inputs (the pending plan, the workspace package names,
an explicit clock) so it is deterministic and offline-testable (I5).

## Decision

- **A CEL-subset evaluator in core** (`halyard_core::cel`): a lexer, a
  precedence-climbing parser and a pure evaluator over a value model of
  bool, int, string, list and map. The subset:
  - boolean logic `&&`, `||`, `!` (short-circuiting), comparisons
    `==`, `!=`, `<`, `<=`, `>`, `>=`, membership `in`, int/string
    arithmetic `+`, `-`;
  - literals (int, string, bool, list, map), field access (`r.package`),
    free functions (`ts("2027-01-01T00:00:00Z")` → Unix seconds through
    the step-1 RFC 3339 parser);
  - the string methods `startsWith`, `endsWith`, `contains`, `size`
    and `matches` (the shared glob grammar, whole-name matching), the
    list/map methods `size`, `contains`, and the quantifiers
    `exists(x, body)` / `all(x, body)`.
- **One more gate kind**: `kind = "cel"` with one required `expr`
  field; the expression is syntax-checked at config resolve
  (`E-CFG-POLICY`: "does not parse"), and the kind rejects every other
  field. The context the expression reads is `now` (Unix seconds),
  `packages` (workspace package names) and `releases` (one map per
  pending release: `package`, `from`, `to`, `bump` and `bump_level`
  0–3). `halyard check --gates` renders it through the same three
  formats and exit code as every other kind.
- **Fail-closed evaluation**: a syntax error, an unknown variable, a
  type mismatch or a non-boolean result fails the gate with the reason
  in its detail — an expression that cannot be decided never passes.
- **Not implemented**: the full CEL standard library (regex `matches`,
  timestamps/durations as first-class values, macros beyond
  `exists`/`all`, protobuf bindings). Those stay out until a gate
  expression needs them.
- **Bounds and CEL semantics**: syntactic nesting is capped at 32
  levels and the tree at 128 nodes, so a runaway expression refuses
  `E-CFG-POLICY` instead of exhausting the stack; integer arithmetic is
  checked (an overflow is an evaluation error, never a wrap); a method
  call with the wrong argument count is an error; and the quantifiers
  follow CEL — `all` over an empty list is `true` and `exists` is
  `false`, so a `cel` gate with no pending release is a truth about an
  empty plan (use a selector gate such as `hold` when "nothing is
  pending" must fail closed).

## Consequences

- Policy authors can express conditions the four declared kinds cannot
  (`releases.exists(r, r.package.startsWith("core-") && r.bump_level >= 2)`,
  a date-bounded window through `now` and `ts`, a package-count check),
  at the cost of a small language to read.
- The evaluator is pure and clock-injected like the rest of the engine,
  so the tests pin every input literally and no network is needed.
- Required checks, CODEOWNERS approval and the vulnerability scan stay
  open M12 steps (network-bound: they need the forge and advisory
  databases).
