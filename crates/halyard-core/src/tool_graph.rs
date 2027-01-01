//! Turborepo / Nx / Bazel graph helpers (M10 step 3, ADR-0066): read
//! the dependency graph the tool itself emits and reconcile it against
//! halyard's workspace graph.
//!
//! The CI-selector adapters (§16.3/M10 step 2, `ci_selector`) render a
//! selection in each tool's own argv grammar. What remains of "integration
//! helpers for Turborepo/Nx/Bazel graphs" is the **graph** half: those
//! tools each compute a dependency graph of the workspace from their own
//! inputs (package.json/lockfile, `nx.json`/`project.json`,
//! `BUILD`/`BUILD.bazel` rules), and halyard computes its own from the
//! manifests. When the two disagree, `halyard affected --ci turbo|nx|bazel`
//! selects the wrong set — silently. This module parses the tools'
//! documented outputs into one normalized [`ToolGraph`] and reconciles it
//! against the workspace graph, so the disagreement is a named report
//! instead of a wrong CI run.
//!
//! The three grammar sources are VERIFIED per §0.4 (quotes in
//! `docs/research/tool-graph-formats.md`):
//!
//! - **Turborepo**: `turbo query "query { packageGraph { nodes { items
//!   { name } } edges { items { source target } } } }"` — the documented
//!   GraphQL query surface returns `nodes.items[].name` and
//!   `edges.items[].{source,target}` (`source` = dependent, `target` =
//!   dependency).
//! - **Nx**: `nx graph --file=graph.json` writes a `GraphJson` document
//!   whose `graph` is a `ProjectGraph`: `nodes` is a record keyed by
//!   project name and `dependencies` a record of `{source, target,
//!   type}` rows (a bare array of dependency rows is accepted too — the
//!   printout some Nx versions emit).
//! - **Bazel**: `bazel query 'kind(rule, //...)' --output=graph
//!   --noimplicit_deps` writes a Graphviz `digraph` whose edges are
//!   `"//pkg:target" -> "//pkg:dep"` (label = dependent → dependency).
//!   Bazel labels are per-target; halyard packages are per-directory, so
//!   the comparison is at package-root granularity (`//pkg/a:lib` →
//!   `pkg/a`) and intra-package target edges are not package edges.
//!
//! Pure data in, pure data out (§4): the shell reads the file and
//! renders the report.

use std::collections::BTreeSet;
use std::fmt;

use serde_json::Value;

use crate::package::Workspace;

/// The three external graph producers M10 names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolKind {
    /// Turborepo (`turbo query` package graph).
    Turbo,
    /// Nx (`nx graph --file=graph.json` `ProjectGraph`).
    Nx,
    /// Bazel (`bazel query --output=graph` DOT).
    Bazel,
}

impl ToolKind {
    /// Parses the CLI spelling (`turbo` / `nx` / `bazel`).
    pub fn parse(name: &str) -> Option<Self> {
        match name.to_ascii_lowercase().as_str() {
            "turbo" => Some(Self::Turbo),
            "nx" => Some(Self::Nx),
            "bazel" => Some(Self::Bazel),
            _ => None,
        }
    }

    /// The stable tool name the report prints.
    pub fn name(self) -> &'static str {
        match self {
            Self::Turbo => "turbo",
            Self::Nx => "nx",
            Self::Bazel => "bazel",
        }
    }

    /// The documented command that emits the graph this parser reads.
    pub fn emit_command(self) -> &'static str {
        match self {
            Self::Turbo => {
                "turbo query \"query { packageGraph { nodes { items { name } } edges { items { source target } } } }\""
            }
            Self::Nx => "nx graph --file=graph.json",
            Self::Bazel => "bazel query 'kind(rule, //...)' --output=graph --noimplicit_deps",
        }
    }
}

impl fmt::Display for ToolKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// One normalized dependency graph as the external tool sees it:
/// node identifiers plus directed edges (`source` depends on `target`,
/// the same direction as halyard's `Package::deps`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ToolGraph {
    /// Node identifiers, sorted and deduplicated.
    pub nodes: Vec<String>,
    /// Directed `(source, target)` edges, sorted and deduplicated.
    pub edges: Vec<(String, String)>,
}

/// A tool-graph document that could not be parsed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolGraphError {
    /// What went wrong (names the expected shape).
    pub message: String,
}

impl fmt::Display for ToolGraphError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ToolGraphError {}

/// Parses one tool's emitted graph document into the normalized
/// [`ToolGraph`].
///
/// # Errors
///
/// [`ToolGraphError`] when the document is not the tool's documented
/// shape (malformed JSON, missing graph container, non-string names).
pub fn parse(tool: ToolKind, text: &str) -> Result<ToolGraph, ToolGraphError> {
    match tool {
        ToolKind::Turbo => parse_turbo(text),
        ToolKind::Nx => parse_nx(text),
        ToolKind::Bazel => parse_bazel_dot(text),
    }
}

/// The normalized graph from collected nodes and edges (endpoints join
/// the node set; everything sorted).
fn finalize(
    nodes: impl IntoIterator<Item = String>,
    edges: impl IntoIterator<Item = (String, String)>,
) -> ToolGraph {
    let mut node_set: BTreeSet<String> = nodes.into_iter().collect();
    let mut edge_set: BTreeSet<(String, String)> = BTreeSet::new();
    for (source, target) in edges {
        node_set.insert(source.clone());
        node_set.insert(target.clone());
        edge_set.insert((source, target));
    }
    ToolGraph {
        nodes: node_set.into_iter().collect(),
        edges: edge_set.into_iter().collect(),
    }
}

/// `items` array of one GraphQL connection (`None` when absent or not
/// an array).
fn connection_items<'a>(value: &'a Value, key: &str) -> Option<&'a Vec<Value>> {
    value.get(key)?.get("items")?.as_array()
}

/// `name` field of one node object.
fn item_name(value: &Value) -> Result<String, ToolGraphError> {
    value
        .get("name")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| ToolGraphError {
            message: "turbo graph node has no string `name`".to_owned(),
        })
}

/// `source`/`target` pair of one edge object.
fn edge_pair(value: &Value, tool: ToolKind) -> Result<(String, String), ToolGraphError> {
    let source = value.get("source").and_then(Value::as_str);
    let target = value.get("target").and_then(Value::as_str);
    match (source, target) {
        (Some(source), Some(target)) => Ok((source.to_owned(), target.to_owned())),
        _ => Err(ToolGraphError {
            message: format!("{tool} graph edge has no string `source`/`target` pair"),
        }),
    }
}

/// The Turborepo `turbo query` response: `{"data": {"packageGraph": {
/// "nodes": {"items": [{"name": …}]}, "edges": {"items": [{"source": …,
/// "target": …}]}}}}` (the `data` envelope is optional — the inner
/// object parses too).
fn parse_turbo(text: &str) -> Result<ToolGraph, ToolGraphError> {
    let value: Value = serde_json::from_str(text).map_err(|e| ToolGraphError {
        message: format!("turbo query output is not JSON: {e}"),
    })?;
    let root = value.get("data").unwrap_or(&value);
    let graph = root
        .get("packageGraph")
        .ok_or_else(|| ToolGraphError {
            message:
                "turbo query output has no `packageGraph` (run: turbo query \"query { packageGraph { nodes { items { name } } edges { items { source target } } } }\")"
                    .to_owned(),
        })?;
    let nodes = connection_items(graph, "nodes")
        .ok_or_else(|| ToolGraphError {
            message: "turbo packageGraph has no `nodes.items` array".to_owned(),
        })?
        .iter()
        .map(item_name)
        .collect::<Result<Vec<_>, _>>()?;
    let edges = connection_items(graph, "edges")
        .ok_or_else(|| ToolGraphError {
            message: "turbo packageGraph has no `edges.items` array".to_owned(),
        })?
        .iter()
        .map(|edge| edge_pair(edge, ToolKind::Turbo))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(finalize(nodes, edges))
}

/// The Nx `nx graph --file` document: `{"graph": {"nodes": {name: …},
/// "dependencies": {source: [{"source": …, "target": …}]}}}`; an array
/// of dependency rows is accepted in place of the record, and node
/// records may be arrays of `{name}`.
fn parse_nx(text: &str) -> Result<ToolGraph, ToolGraphError> {
    let value: Value = serde_json::from_str(text).map_err(|e| ToolGraphError {
        message: format!("nx graph output is not JSON: {e}"),
    })?;
    let graph = value.get("graph").ok_or_else(|| ToolGraphError {
        message: "nx graph output has no `graph` object (run: nx graph --file=graph.json)"
            .to_owned(),
    })?;
    let nodes_value = graph.get("nodes").ok_or_else(|| ToolGraphError {
        message: "nx graph output has no `graph.nodes`".to_owned(),
    })?;
    let mut nodes: Vec<String> = Vec::new();
    match nodes_value {
        Value::Object(map) => nodes.extend(map.keys().cloned()),
        Value::Array(items) => {
            for item in items {
                nodes.push(item_name(item)?);
            }
        }
        _ => {
            return Err(ToolGraphError {
                message: "nx `graph.nodes` is neither a record nor an array".to_owned(),
            });
        }
    }
    let deps_value = graph.get("dependencies").ok_or_else(|| ToolGraphError {
        message: "nx graph output has no `graph.dependencies`".to_owned(),
    })?;
    let mut edges: Vec<(String, String)> = Vec::new();
    let mut push_row = |row: &Value| -> Result<(), ToolGraphError> {
        edges.push(edge_pair(row, ToolKind::Nx)?);
        Ok(())
    };
    match deps_value {
        Value::Object(map) => {
            for rows in map.values() {
                let rows = rows.as_array().ok_or_else(|| ToolGraphError {
                    message: "nx `graph.dependencies` entry is not an array".to_owned(),
                })?;
                for row in rows {
                    push_row(row)?;
                }
            }
        }
        Value::Array(rows) => {
            for row in rows {
                push_row(row)?;
            }
        }
        _ => {
            return Err(ToolGraphError {
                message: "nx `graph.dependencies` is neither a record nor an array".to_owned(),
            });
        }
    }
    Ok(finalize(nodes, edges))
}

/// A Bazel `--output=graph` Graphviz document: `"A" -> "B"` edges, one
/// quoted label per node. Attribute blocks `[...]` and the digraph
/// header/node-shape lines are ignored.
fn parse_bazel_dot(text: &str) -> Result<ToolGraph, ToolGraphError> {
    let mut nodes: Vec<String> = Vec::new();
    let mut edges: Vec<(String, String)> = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with('"') {
            continue;
        }
        let labels = quoted_labels(trimmed);
        if trimmed.contains("->") {
            if let [source, target, ..] = labels.as_slice() {
                nodes.push(source.clone());
                nodes.push(target.clone());
                edges.push((source.clone(), target.clone()));
            }
        } else if let Some(single) = labels.first() {
            // The node's own label is the first quoted string; an
            // attribute block (`"//pkg:t" [label="t"];`) contributes
            // further quoted strings that are attributes, not nodes.
            nodes.push(single.clone());
        }
    }
    if nodes.is_empty() && edges.is_empty() {
        return Err(ToolGraphError {
            message: "bazel graph output has no quoted `\"a\" -> \"b\"` edges (run: bazel query 'kind(rule, //...)' --output=graph --noimplicit_deps)".to_owned(),
        });
    }
    Ok(finalize(nodes, edges))
}

/// Every double-quoted substring of `line`, in order.
fn quoted_labels(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = line;
    while let Some(start) = rest.find('"') {
        let after = &rest[start + 1..];
        let Some(end) = after.find('"') else {
            break;
        };
        out.push(after[..end].to_owned());
        rest = &after[end + 1..];
    }
    out
}

/// The Bazel package root a label names: `//pkg/sub:target` → `pkg/sub`,
/// `//pkg/sub` → `pkg/sub`, the root package `//:x` → `""`; `None` for
/// non-main-repository labels (`@repo//…`, plain file labels).
pub fn bazel_label_root(label: &str) -> Option<String> {
    let rest = label.strip_prefix("//")?;
    let path = rest.split_once(':').map_or(rest, |(path, _)| path);
    Some(path.trim_matches('/').to_owned())
}

/// One node identifier mapped to the workspace key it can be compared
/// by: the package root for Bazel (labels are per-target), the node
/// name for Turborepo/Nx.
fn tool_node_key(tool: ToolKind, node: &str) -> String {
    match tool {
        ToolKind::Bazel => bazel_label_root(node).unwrap_or_else(|| node.to_owned()),
        ToolKind::Turbo | ToolKind::Nx => node.to_owned(),
    }
}

/// The workspace key of one halyard package: its root for Bazel, its
/// name for Turborepo/Nx.
fn package_key(tool: ToolKind, ws: &Workspace, pkg: &crate::package::Package) -> String {
    match tool {
        ToolKind::Bazel => pkg.root.as_str().to_owned(),
        ToolKind::Turbo | ToolKind::Nx => {
            ws.interner().get(pkg.name).unwrap_or_default().to_owned()
        }
    }
}

/// The reconciliation of one tool graph against the workspace graph.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reconciliation {
    /// Which tool emitted the graph.
    pub tool: ToolKind,
    /// Nodes in the tool graph (before restriction to workspace keys).
    pub tool_nodes: usize,
    /// Edges in the tool graph (before restriction).
    pub tool_edges: usize,
    /// Workspace packages whose key the tool graph also names.
    pub matched_nodes: usize,
    /// Edges both graphs agree on (among the matched nodes).
    pub matched_edges: usize,
    /// Tool edges (among matched nodes) halyard's graph lacks.
    pub missing_in_halyard: Vec<(String, String)>,
    /// Halyard edges (among matched nodes) the tool graph lacks.
    pub missing_in_tool: Vec<(String, String)>,
    /// True when both difference lists are empty **and** at least one
    /// node matched (an empty intersection has no agreement to report).
    pub agreement: bool,
}

/// Reconciles `graph` against the workspace's dependency edges.
///
/// Comparison is restricted to the workspace keys both sides name:
/// edges touching a node only one side knows are outside the contract
/// (a polyglot workspace legitimately holds packages a JS-only tool
/// never sees). Edges are compared as sets of `(source, target)` pairs
/// and deduplicated; self-edges (a Bazel target inside one package
/// directory depending on another target in the same directory) are not
/// package edges and are dropped.
pub fn reconcile(ws: &Workspace, tool: ToolKind, graph: &ToolGraph) -> Reconciliation {
    let tool_keys: BTreeSet<String> = graph
        .nodes
        .iter()
        .map(|node| tool_node_key(tool, node))
        .collect();
    let mut matched: BTreeSet<String> = BTreeSet::new();
    let mut package_keys: Vec<Option<String>> = Vec::with_capacity(ws.packages().len());
    for pkg in ws.packages() {
        let key = package_key(tool, ws, pkg);
        if tool_keys.contains(&key) {
            matched.insert(key.clone());
        }
        package_keys.push(Some(key));
    }
    let key_of = |pkg: &crate::package::Package| -> Option<String> {
        package_keys.get(pkg.id.to_usize()).cloned().flatten()
    };
    let mut halyard_edges: BTreeSet<(String, String)> = BTreeSet::new();
    for pkg in ws.packages() {
        let Some(from) = key_of(pkg) else { continue };
        if !matched.contains(&from) {
            continue;
        }
        for dep in &pkg.deps {
            let Some(target_pkg) = ws.package(dep.to) else {
                continue;
            };
            let Some(to) = key_of(target_pkg) else {
                continue;
            };
            if matched.contains(&to) && from != to {
                halyard_edges.insert((from.clone(), to));
            }
        }
    }
    let mut tool_edges: BTreeSet<(String, String)> = BTreeSet::new();
    for (source, target) in &graph.edges {
        let from = tool_node_key(tool, source);
        let to = tool_node_key(tool, target);
        if from != to && matched.contains(&from) && matched.contains(&to) {
            tool_edges.insert((from, to));
        }
    }
    let matched_edges = halyard_edges.intersection(&tool_edges).count();
    let missing_in_halyard: Vec<(String, String)> =
        tool_edges.difference(&halyard_edges).cloned().collect();
    let missing_in_tool: Vec<(String, String)> =
        halyard_edges.difference(&tool_edges).cloned().collect();
    let agreement =
        !matched.is_empty() && missing_in_halyard.is_empty() && missing_in_tool.is_empty();
    Reconciliation {
        tool,
        tool_nodes: graph.nodes.len(),
        tool_edges: graph.edges.len(),
        matched_nodes: matched.len(),
        matched_edges,
        missing_in_halyard,
        missing_in_tool,
        agreement,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TURBO_QUERY: &str = r#"{
        "data": {
            "packageGraph": {
                "nodes": { "items": [ {"name": "web"}, {"name": "ui"}, {"name": "docs"} ] },
                "edges": { "items": [
                    {"source": "web", "target": "ui"},
                    {"source": "docs", "target": "ui"}
                ] }
            }
        }
    }"#;

    const NX_GRAPH: &str = r#"{
        "graph": {
            "nodes": { "web": {"type": "app", "name": "web"}, "ui": {"type": "lib", "name": "ui"} },
            "dependencies": {
                "web": [ {"source": "web", "target": "ui", "type": "static"} ],
                "ui": []
            }
        },
        "tasks": {}
    }"#;

    const BAZEL_DOT: &str = r#"digraph mygraph {
      node [shape=box];
      "//app:server"
      "//app:server" -> "//lib/http:http"
      "//lib/http:http" -> "//lib/strings:strings"
      "//lib/strings:strings"
      "//lib/http:http" -> "//lib/http:internal"
    }"#;

    #[test]
    fn turbo_query_output_parses_into_nodes_and_edges() {
        let graph = parse(ToolKind::Turbo, TURBO_QUERY).expect("turbo graph");
        assert_eq!(graph.nodes, vec!["docs", "ui", "web"]);
        assert_eq!(
            graph.edges,
            vec![
                ("docs".to_owned(), "ui".to_owned()),
                ("web".to_owned(), "ui".to_owned())
            ]
        );
    }

    #[test]
    fn nx_graph_output_parses_into_nodes_and_edges() {
        let graph = parse(ToolKind::Nx, NX_GRAPH).expect("nx graph");
        assert_eq!(graph.nodes, vec!["ui", "web"]);
        assert_eq!(graph.edges, vec![("web".to_owned(), "ui".to_owned())]);
    }

    #[test]
    fn nx_dependency_rows_as_a_bare_array_parse_too() {
        let text = r#"{"graph": {"nodes": {"web": {}, "ui": {}},
            "dependencies": [{"source": "web", "target": "ui"}]}}"#;
        let graph = parse(ToolKind::Nx, text).expect("nx array graph");
        assert_eq!(graph.edges, vec![("web".to_owned(), "ui".to_owned())]);
    }

    #[test]
    fn bazel_dot_graph_parses_labels_and_maps_to_package_roots() {
        let graph = parse(ToolKind::Bazel, BAZEL_DOT).expect("bazel graph");
        assert_eq!(graph.nodes.len(), 4, "nodes dedupe across edges: {graph:?}");
        assert_eq!(
            graph.edges,
            vec![
                ("//app:server".to_owned(), "//lib/http:http".to_owned()),
                (
                    "//lib/http:http".to_owned(),
                    "//lib/http:internal".to_owned()
                ),
                (
                    "//lib/http:http".to_owned(),
                    "//lib/strings:strings".to_owned()
                ),
            ]
        );
        assert_eq!(
            bazel_label_root("//lib/http:http").as_deref(),
            Some("lib/http")
        );
        assert_eq!(bazel_label_root("//lib/http").as_deref(), Some("lib/http"));
        assert_eq!(bazel_label_root("//:root").as_deref(), Some(""));
        assert_eq!(bazel_label_root("@npm//pkg:lib"), None);
    }

    #[test]
    fn bazel_standalone_nodes_with_attribute_blocks_parse() {
        let text = "digraph g {\n  node [shape=box];\n  \"//packages/ui:ui\" [label=\"ui\"];\n  \"//packages/web:web\" [label=\"web\"];\n}";
        let graph = parse(ToolKind::Bazel, text).expect("bazel node-only graph");
        assert_eq!(
            graph.nodes,
            vec![
                "//packages/ui:ui".to_owned(),
                "//packages/web:web".to_owned()
            ]
        );
        assert_eq!(graph.edges, Vec::new());
    }

    #[test]
    fn malformed_documents_refuse_with_the_expected_shape() {
        assert!(parse(ToolKind::Turbo, "{").is_err());
        assert!(parse(ToolKind::Turbo, "{}").is_err());
        assert!(parse(ToolKind::Nx, r#"{"graph": {}}"#).is_err());
        assert!(parse(ToolKind::Bazel, "not a digraph").is_err());
    }

    #[test]
    fn tool_names_round_trip() {
        for name in ["turbo", "nx", "bazel"] {
            let tool = ToolKind::parse(name).expect("known tool");
            assert_eq!(tool.name(), name);
            assert!(tool.emit_command().contains(tool.name()) || !tool.emit_command().is_empty());
        }
        assert_eq!(ToolKind::parse("make"), None);
    }
}
