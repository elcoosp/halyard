# Turborepo / Nx / Bazel graph formats (M10 step 3, ADR-0066)

Fetched 2027-01-01 for the graph helper's parsers. Each tool emits its
dependency graph in its own documented form; halyard reads that output
and reconciles it against its workspace graph.

## Turborepo — `turbo query` (package graph)

- The query API exposes the package graph through the GraphQL surface
  `turbo query` (turborepo.dev "query" reference; the query text in
  the upstream `crates/turborepo/tests/query.rs` test table):
  `query { packageGraph { nodes { items { name } } edges { items {
  source target } } } }`.
- Response shape: `{"data": {"packageGraph": {"nodes": {"items":
  [{"name": …}]}, "edges": {"items": [{"source": …, "target": …}]}}}}`
  — the standard GraphQL `data` envelope around the connection objects.
- Direction: `source` is the dependent package, `target` its dependency
  (upstream `crates/turborepo-devtools/src/types.rs`:
  `GraphEdge { source: "Source node ID (the dependent package)",
  target: "Target node ID (the dependency)" }`).
- `--graph` on `turbo run` prints a dot/svg/html/mermaid task graph,
  not the package graph; the JSON `.json` graph output is deprecated
  upstream — `turbo query` is the documented programmatic surface.

## Nx — `nx graph --file=graph.json`

- nx.dev "Nx CLI Command Reference": `nx graph --file=output.json`
  saves the project graph as JSON (`--file=output.html` writes a static
  site, `--print` prints to stdout).
- The document is `GraphJson`: `{ graph: ProjectGraph, taskPlans?,
  tasks? }` (nx.dev `GraphJson` reference).
- `ProjectGraph` (nx.dev reference): `nodes: Record<string,
  ProjectGraphProjectNode>`, `dependencies: Record<string,
  ProjectGraphDependency[]>` (rows `{ source, target, type }`),
  `externalNodes?` (external npm nodes, prefixed `npm:`),
  `version?`.
- Some Nx versions / prints show `dependencies` as an array of rows and
  `nodes` as an array; the parser accepts both.

## Bazel — `bazel query --output=graph`

- bazel.build "The Bazel Query Reference" → Output formats:
  `--output=graph` generates a Graphviz `.dot` document.
- Shape (bazel.build query guide / the Graphviz gallery example):
  ```
  digraph mygraph {
    node [shape=box];
    "//app:server" -> "//lib/http:http"
    "//lib/http:http" -> "//lib/strings:strings"
  }
  ```
  One quoted label per node; `"a" -> "b"` means `a` depends on `b`.
- Labels are per-target: `//<package>:<target>` (the package path is
  the directory). Halyard packages are per-directory, so the
  comparison maps each label to its package root (`//pkg/sub:lib` →
  `pkg/sub`) and drops intra-package target edges. External repository
  labels (`@repo//…`) are not workspace packages.
