//! The Turborepo / Nx / Bazel graph helper contract (M10 step 3,
//! ADR-0066): the tool-emitted graph reconciles against halyard's
//! workspace graph, naming every edge either side lacks and never
//! reporting vacuous agreement.

use halyard_core::id::PkgId;
use halyard_core::package::{
    DepEdge, DepKind, Ecosystem, GroupId, ManifestSite, Package, PathFilter, RelPath, ReqSpec,
    Span, TagTemplate, VersionSource, Workspace,
};
use halyard_core::tool_graph::{ToolKind, parse, reconcile};
use semver::{Version, VersionReq};

fn push_pkg(ws: &mut Workspace, name: &str, root: &str) -> Option<PkgId> {
    let pkg = Package {
        id: PkgId::FIRST,
        name: ws.intern(name),
        ecosystem: Ecosystem::Npm,
        root: RelPath::new(root)?,
        manifest: RelPath::new(&format!("{root}/package.json"))?,
        version: Some(Version::parse("0.1.0").ok()?),
        version_source: VersionSource::Local,
        publishable: true,
        deps: Vec::new(),
        tag_template: TagTemplate::parse("{name}-v{version}").ok()?,
        changelog: None,
        version_site: None,
        include: PathFilter::new(Vec::new(), Vec::new()),
        group: GroupId::new(0),
        facets: halyard_core::Facets::default(),
    };
    Some(ws.push_package(pkg))
}

fn add_dep(ws: &mut Workspace, from: PkgId, to: PkgId) {
    let Some(req_spec) = VersionReq::parse(">=0.1.0").ok().map(ReqSpec::VersionReq) else {
        return;
    };
    let Some(site) = RelPath::new("package.json") else {
        return;
    };
    let Some(pkg) = ws.package_mut(from) else {
        return;
    };
    pkg.deps.push(DepEdge {
        to,
        kind: DepKind::Normal,
        req: req_spec,
        site: ManifestSite {
            file: site,
            spans: vec![Span { start: 0, end: 1 }],
        },
        raw: "0.1.0".into(),
    });
}

type BoxError = Box<dyn std::error::Error>;

/// `web` depends on `ui`; `ui` has no workspace deps.
fn web_ui_workspace() -> Result<Workspace, BoxError> {
    let mut ws = Workspace::new();
    let ui = push_pkg(&mut ws, "ui", "packages/ui").ok_or("ui registers")?;
    let web = push_pkg(&mut ws, "web", "apps/web").ok_or("web registers")?;
    add_dep(&mut ws, web, ui);
    Ok(ws)
}

#[test]
fn agreeing_tool_graph_reports_agreement() -> Result<(), BoxError> {
    let ws = web_ui_workspace()?;
    let graph = parse(
        ToolKind::Turbo,
        r#"{"data":{"packageGraph":{"nodes":{"items":[{"name":"web"},{"name":"ui"}]},
            "edges":{"items":[{"source":"web","target":"ui"}]}}}}"#,
    )?;
    let report = reconcile(&ws, ToolKind::Turbo, &graph);
    assert!(report.agreement, "{report:?}");
    assert_eq!(report.matched_nodes, 2);
    assert_eq!(report.matched_edges, 1);
    assert_eq!(report.missing_in_halyard, Vec::new());
    assert_eq!(report.missing_in_tool, Vec::new());
    Ok(())
}

#[test]
fn a_tool_edge_halyard_lacks_is_named_missing_in_halyard() -> Result<(), BoxError> {
    let ws = web_ui_workspace()?;
    let graph = parse(
        ToolKind::Nx,
        r#"{"graph":{"nodes":{"web":{},"ui":{}},
            "dependencies":{"ui":[{"source":"ui","target":"web"}]}}}"#,
    )?;
    let report = reconcile(&ws, ToolKind::Nx, &graph);
    assert!(!report.agreement);
    assert_eq!(
        report.missing_in_halyard,
        vec![("ui".to_owned(), "web".to_owned())]
    );
    assert_eq!(
        report.missing_in_tool,
        vec![("web".to_owned(), "ui".to_owned())]
    );
    Ok(())
}

#[test]
fn bazel_labels_compare_at_package_root_granularity() -> Result<(), BoxError> {
    let ws = web_ui_workspace()?;
    let graph = parse(
        ToolKind::Bazel,
        r#"digraph mygraph {
          node [shape=box];
          "//apps/web:web" -> "//packages/ui:ui"
          "//packages/ui:ui" -> "//packages/ui:util"
        }"#,
    )?;
    let report = reconcile(&ws, ToolKind::Bazel, &graph);
    assert!(
        report.agreement,
        "the intra-package ui -> ui edge is not a package edge: {report:?}"
    );
    assert_eq!(report.matched_nodes, 2);
    assert_eq!(report.matched_edges, 1);
    Ok(())
}

#[test]
fn unmatched_tool_nodes_never_produce_vacuous_agreement() -> Result<(), BoxError> {
    let ws = web_ui_workspace()?;
    let graph = parse(
        ToolKind::Turbo,
        r#"{"data":{"packageGraph":{"nodes":{"items":[{"name":"other"}]},
            "edges":{"items":[]}}}}"#,
    )?;
    let report = reconcile(&ws, ToolKind::Turbo, &graph);
    assert_eq!(report.matched_nodes, 0);
    assert!(!report.agreement, "no matched node means no agreement");
    Ok(())
}
