//! CLI `graph --compare` gates (M10 step 3, ADR-0066): the Turborepo /
//! Nx / Bazel graph helpers reconcile a tool-emitted graph against the
//! workspace graph and name every disagreement.

use std::process::Command;

use halyard_test_support::fixture::{CommitSpec, GitFixture};

type BoxError = Box<dyn std::error::Error>;

fn halyard(root: &std::path::Path, args: &[&str]) -> Result<(bool, String), BoxError> {
    let out = Command::new(env!("CARGO_BIN_EXE_halyard"))
        .arg("-C")
        .arg(root)
        .args(args)
        .env("NO_COLOR", "1")
        .output()?;
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    Ok((out.status.success(), text))
}

/// An npm workspace with `web` depending on `ui` (`workspace:*`).
fn web_ui_fixture(label: &str) -> Result<GitFixture, BoxError> {
    let mut fx = GitFixture::new(label)?;
    let files = vec![
        (
            "package.json".to_owned(),
            "{\"name\":\"root\",\"private\":true,\"workspaces\":[\"packages/*\",\"apps/*\"]}\n"
                .to_owned(),
        ),
        (
            "packages/ui/package.json".to_owned(),
            "{\"name\":\"ui\",\"version\":\"0.1.0\"}\n".to_owned(),
        ),
        (
            "apps/web/package.json".to_owned(),
            "{\"name\":\"web\",\"version\":\"0.1.0\",\"dependencies\":{\"ui\":\"workspace:*\"}}\n"
                .to_owned(),
        ),
    ];
    fx.commit_with(&CommitSpec::files(files, "feat: scaffold workspace"))?;
    Ok(fx)
}

#[test]
fn compare_reports_agreement_for_a_matching_turbo_graph() -> Result<(), BoxError> {
    let fx = web_ui_fixture("cli-graph-compare-turbo")?;
    let graph_path = fx.root().join("turbo-graph.json");
    std::fs::write(
        &graph_path,
        r#"{"data":{"packageGraph":{"nodes":{"items":[{"name":"web"},{"name":"ui"}]},
            "edges":{"items":[{"source":"web","target":"ui"}]}}}}"#,
    )?;
    let (ok, text) = halyard(
        fx.root(),
        &[
            "graph",
            "--compare",
            "turbo",
            "--tool-graph",
            graph_path.to_str().unwrap_or_default(),
        ],
    )?;
    assert!(ok, "{text}");
    assert!(
        text.contains("agreement: yes") && text.contains("matched: 2 nodes, 1 edges"),
        "the matching graph agrees: {text}"
    );
    let (ok, json) = halyard(
        fx.root(),
        &[
            "graph",
            "--format",
            "json",
            "--compare",
            "turbo",
            "--tool-graph",
            graph_path.to_str().unwrap_or_default(),
        ],
    )?;
    assert!(ok, "{json}");
    let value: serde_json::Value = serde_json::from_str(json.trim())?;
    assert_eq!(
        value.get("schema"),
        Some(&serde_json::json!("halyard-graph-compare/v1"))
    );
    assert_eq!(value.get("tool"), Some(&serde_json::json!("turbo")));
    assert_eq!(value.get("agreement"), Some(&serde_json::json!(true)));
    assert_eq!(value.get("matched_nodes"), Some(&serde_json::json!(2)));
    assert_eq!(value.get("matched_edges"), Some(&serde_json::json!(1)));
    Ok(())
}

#[test]
fn compare_names_an_edge_only_the_tool_graph_has() -> Result<(), BoxError> {
    let fx = web_ui_fixture("cli-graph-compare-nx")?;
    let graph_path = fx.root().join("nx-graph.json");
    std::fs::write(
        &graph_path,
        r#"{"graph":{"nodes":{"web":{},"ui":{}},
            "dependencies":{"ui":[{"source":"ui","target":"web","type":"static"}]}}}"#,
    )?;
    let (ok, text) = halyard(
        fx.root(),
        &[
            "graph",
            "--compare",
            "nx",
            "--tool-graph",
            graph_path.to_str().unwrap_or_default(),
        ],
    )?;
    assert!(ok, "{text}");
    assert!(
        text.contains("agreement: no"),
        "a disagreeing graph is named: {text}"
    );
    assert!(
        text.contains("edges only in the tool graph (missing in halyard): 1")
            && text.contains("ui -> web"),
        "the reverse edge the tool sees is reported: {text}"
    );
    assert!(
        text.contains("web -> ui"),
        "halyard's own edge the tool lacks is reported too: {text}"
    );
    Ok(())
}

#[test]
fn compare_refuses_an_unparseable_tool_graph_with_its_code() -> Result<(), BoxError> {
    let fx = web_ui_fixture("cli-graph-compare-bad")?;
    let graph_path = fx.root().join("bazel-graph.dot");
    std::fs::write(&graph_path, "not a digraph\n")?;
    let (ok, text) = halyard(
        fx.root(),
        &[
            "graph",
            "--compare",
            "bazel",
            "--tool-graph",
            graph_path.to_str().unwrap_or_default(),
        ],
    )?;
    assert!(!ok, "an unparseable document refuses: {text}");
    assert!(
        text.contains("bazel graph output has no quoted"),
        "the refusal names the expected shape (E-CLI-GRAPH): {text}"
    );
    Ok(())
}

#[test]
fn compare_without_a_tool_graph_is_a_usage_refusal() -> Result<(), BoxError> {
    let fx = web_ui_fixture("cli-graph-compare-usage")?;
    let (ok, _) = halyard(fx.root(), &["graph", "--compare", "turbo"])?;
    assert!(!ok, "--compare requires --tool-graph");
    Ok(())
}
