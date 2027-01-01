# E-CLI-GRAPH

**Code:** `E-CLI-GRAPH` · **Area:** CLI (M10 step 3) · **Raised by:** the
`halyard graph --compare` shell

## What it means

The tool graph `--tool-graph` names could not be read or parsed as the
`--compare` tool's documented output, or `--compare` was given without
`--tool-graph`.

## Cause

- the file path does not exist or is unreadable;
- the document is not the tool's graph shape: `turbo query "query {
  packageGraph { … } }"` (JSON), `nx graph --file=graph.json`
  (`{"graph": {"nodes": …, "dependencies": …}}`), or
  `bazel query --output=graph` (Graphviz DOT);
- `--compare <tool>` was passed alone.

## Fix

Emit the tool's own graph document with its documented command, then
pass the path with the matching `--compare` tool.

## Command

```bash
nx graph --file=graph.json && halyard graph --compare nx --tool-graph graph.json
turbo query "query { packageGraph { nodes { items { name } } edges { items { source target } } } }" > turbo-graph.json
halyard graph --compare turbo --tool-graph turbo-graph.json
bazel query 'kind(rule, //...)' --output=graph --noimplicit_deps > bazel-graph.dot
halyard graph --compare bazel --tool-graph bazel-graph.dot
```
