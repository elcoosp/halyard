# ADR-0066: Turborepo / Nx / Bazel graph helpers (M10 step 3)

- **Status:** accepted
- **Date:** 2027-01-01
- **Milestone:** M10 "Scale & monorepo" — "integration helpers for
  Turborepo/Nx/Bazel graphs" (the graph half, beside the step-2 CI
  selector grammars: ADR-0034/0035/0036/0038/0039/0040/0041/0045)
- **Deciders:** autonomous implementation agent (per §0 rule 3)

## Context

M10 step 2 rendered halyard's affected selection in each CI system's
own argv grammar (`halyard affected --ci turbo|nx|bazel|…`). Those
adapters answer *how to spell the selection*; they do not answer the
other half of the integration: Turborepo, Nx and Bazel each compute
their **own** dependency graph (from package.json/lockfiles,
`nx.json`/`project.json`, `BUILD` rules). When that graph disagrees
with halyard's workspace graph, a CI selection is silently wrong for
one side or the other — there was no way to ask "does halyard see the
same graph the tool does?".

The remaining M10 scope is therefore the *graph* helper: read the graph
the tool itself emits, normalize it, and reconcile it against the
workspace graph — the same differential posture the cargo metadata
comparison uses (§15.1). The three documented output formats are
VERIFIED in `docs/research/tool-graph-formats.md`:

- Turborepo: `turbo query "query { packageGraph { nodes { items {
  name } } edges { items { source target } } } }"` (JSON).
- Nx: `nx graph --file=graph.json` (a `GraphJson` document whose
  `graph` is a `ProjectGraph`).
- Bazel: `bazel query 'kind(rule, //...)' --output=graph
  --noimplicit_deps` (Graphviz DOT).

No tool accepts an external graph document as *input* (Turborepo
derives its graph from the package manager, Nx from its project
configuration/plugins, Bazel from `BUILD` files), so "emit a graph they
can consume" would invent a format; reading their emitted graphs is
the honest seam.

## Decision

- **A pure module in core** (`halyard_core::tool_graph`): `ToolKind
  {Turbo, Nx, Bazel}`, `ToolGraph { nodes, edges }` (sorted, deduped,
  edge direction = dependent → dependency, the same as
  `Package::deps`), `parse(ToolKind, &str)`, and
  `reconcile(&Workspace, ToolKind, &ToolGraph) -> Reconciliation`.
  I/O stays in the shell (§4).
- **Parsers are shape-exact and fail closed**: malformed JSON, a
  missing graph container, or a DOT document with no quoted edges is a
  `ToolGraphError` naming the expected shape and the documented
  command that produces it. Turbo accepts both the `data` envelope and
  the inner object; Nx accepts a record or an array for `nodes` and
  `dependencies`; Bazel reads quoted `"a" -> "b"` edges and standalone
  node lines, ignoring `[...]` attributes and the digraph header.
- **Reconciliation is restricted to workspace keys both sides name**:
  Turborepo/Nx nodes compare by package name, Bazel labels compare by
  package root (`//pkg/sub:lib` → `pkg/sub`; `@repo//…` is foreign).
  Edges touching a node only one side knows are outside the contract
  (a polyglot workspace legitimately holds packages a JS-only tool
  never sees); intra-package self-edges and duplicate edges are
  dropped. `agreement` requires at least one matched node **and** empty
  difference lists — an empty intersection never reports vacuous
  agreement.
- **The report names every disagreement**: counts (tool nodes/edges,
  matched nodes/edges), `missing_in_halyard` (edges the tool has and
  halyard lacks), `missing_in_tool` (edges halyard has and the tool
  lacks), and `agreement`, rendered in all three formats (§16.3 —
  human table, stable JSON `halyard-graph-compare/v1`, GHA job
  summary).
- **The CLI surface rides `halyard graph`**:
  `halyard graph --compare <turbo|nx|bazel> --tool-graph <path>` — the
  existing graph command's own flag pair, leaving `--graph-format`
  (renderings) and the global `--format` (human|json|gha) untouched.
  `--compare` without `--tool-graph` (and vice versa) is a clap usage
  refusal; an unreadable/unparseable document refuses `E-CLI-GRAPH`.
  The command exits 0 with the verdict inside the document (like
  `doctor`): it is a diagnostic report, not a gate; CI reads
  `"agreement"` from the JSON.
- **New error code** `E-CLI-GRAPH` (page + index row + site reference
  row) for the read/parse refusal.

## Alternatives rejected

- **Emitting `turbo.json`/`project.json`/`BUILD` files from halyard**:
  none of the three tools ingests a dependency graph from those files
  in a documented way (they derive it); writing config would be
  invention and would fight the user's own configuration.
- **Recomputing the tools' graph inside halyard**: duplicates the tools
  and still cannot see plugin-derived Nx edges or Bazel macro
  expansion; only the tool itself knows.
- **A new subcommand (`halyard compare-graph`)**: the surface is a
  graph question and `halyard graph` already owns it; one flag pair
  keeps the command count flat (man/completions stay derived from the
  command tree).
- **A non-zero exit on disagreement**: the renderings must stay
  machine-readable for CI; a mismatch is data in the report (CI greps
  `"agreement": false`), not an error code.

## Consequences

- The M10 row's three halves are now as-built: scale (§14.1 budget
  work, ADR-0067's profiling), sparse-checkout awareness (ADR-0065)
  and the graph helpers (this ADR).
- `halyard graph --compare` gives `affected --ci turbo|nx|bazel` a
  verification step: run the tool's own graph emitter, reconcile, and
  read the named edges before trusting the CI selection.
- Tests: five unit tests in core (three parser shapes, malformed
  refusal, tool names), four reconciliation contract tests, and four
  CLI e2e (`graph --compare` human/json, disagreement naming, bad
  document refusal, usage refusal).
