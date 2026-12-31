//! The planner's shared-edit-site conflict contract: two releases that
//! write different targets to one shared version site (a
//! `Directory.Build.props` `<Version>`, a shared central row) refuse
//! with `E-PLAN-CONFLICT`; identical targets dedupe cleanly.

use halyard_core::history::{AuthorRef, FixedHistory, HistoryDigest, ParsedCommit, RelevantCommit};
use halyard_core::package::{
    Ecosystem, GroupId, ManifestSite, Package, PathFilter, RelPath, Span, VersionSource, Workspace,
};
use halyard_core::planner::{PlanConfig, PlanError, Snapshot, plan};
use halyard_core::{Oid, PkgId, ReleaseRefs};
use semver::Version;

fn oid(suffix: u8) -> Option<Oid> {
    let mut hex = [b'a'; 40];
    hex[39] = b'0' + (suffix % 10);
    Oid::from_hex(&hex)
}

fn commit(suffix: u8, kind: &str) -> Option<RelevantCommit> {
    Some(RelevantCommit {
        oid: oid(suffix)?,
        subject: format!("{kind}: a change").into(),
        body_range: 0..0,
        parsed: ParsedCommit {
            kind: kind.into(),
            scope: None,
            breaking: false,
            description: "a change".into(),
        },
        pr: None,
        author: AuthorRef {
            name: "Tester".into(),
            email: "tester@example.com".into(),
        },
        trailers: Vec::new().into(),
        touched: halyard_core::SmallBitset::new(),
    })
}

fn push_shared_site_pkg(ws: &mut Workspace, name: &str, version: &str) -> Option<PkgId> {
    let dir = ws.intern(&format!("src/{name}"));
    let manifest = RelPath::new(&format!("src/{name}/{name}.csproj"))?;
    let pkg = Package {
        id: PkgId::FIRST,
        name: dir,
        ecosystem: Ecosystem::Nuget,
        root: RelPath::new(&format!("src/{name}"))?,
        manifest,
        version: Some(Version::parse(version).ok()?),
        version_source: VersionSource::Local,
        publishable: false,
        deps: Vec::new(),
        tag_template: halyard_core::package::TagTemplate::independent_default(),
        changelog: None,
        version_site: Some(ManifestSite {
            file: RelPath::new("Directory.Build.props")?,
            spans: vec![Span { start: 20, end: 25 }],
        }),
        include: PathFilter::new(Vec::new(), Vec::new()),
        group: GroupId::new(0),
        facets: halyard_core::Facets::default(),
    };
    Some(ws.push_package(pkg))
}

fn cfg() -> PlanConfig {
    PlanConfig {
        base_branch: Some("main".to_owned()),
        ..PlanConfig::default_values()
    }
}

fn snapshot<'a>(
    ws: &'a Workspace,
    commits: Vec<RelevantCommit>,
    per_pkg: Vec<Vec<usize>>,
) -> Result<Snapshot<'a>, Box<dyn std::error::Error>> {
    let digest = HistoryDigest {
        commits,
        per_pkg,
        bases: vec![None, None],
    };
    let refs = ReleaseRefs::from_bases(vec![None, None]);
    let head = oid(9).ok_or("fixture oid")?;
    let history = FixedHistory::new(Some(head), digest);
    let leaked: &'a FixedHistory = Box::leak(Box::new(history));
    let refs_leaked: &'a ReleaseRefs = Box::leak(Box::new(refs));
    let changes_leaked: &'a halyard_core::change_file::ChangeFiles =
        Box::leak(Box::new(halyard_core::change_file::ChangeFiles::new()));
    Ok(Snapshot {
        workspace: ws,
        history: leaked,
        refs: refs_leaked,
        change_files: changes_leaked,
    })
}

#[test]
fn divergent_targets_on_one_shared_site_refuse() -> Result<(), Box<dyn std::error::Error>> {
    let mut ws = Workspace::new();
    push_shared_site_pkg(&mut ws, "a", "1.0.0").expect("fixture a");
    push_shared_site_pkg(&mut ws, "b", "1.0.0").expect("fixture b");
    let commits = vec![
        commit(1, "feat").expect("fixture commit"),
        commit(2, "fix").expect("fixture commit"),
    ];
    let snapshot = snapshot(&ws, commits, vec![vec![0], vec![1]])?;
    let err = plan(&snapshot, &cfg()).expect_err("divergent targets refuse");
    assert!(
        matches!(err, PlanError::EditConflict { .. }),
        "E-PLAN-CONFLICT: {err}"
    );
    assert_eq!(err.code(), "E-PLAN-CONFLICT");
    Ok(())
}

#[test]
fn identical_targets_on_one_shared_site_dedupe() -> Result<(), Box<dyn std::error::Error>> {
    let mut ws = Workspace::new();
    push_shared_site_pkg(&mut ws, "a", "1.0.0").expect("fixture a");
    push_shared_site_pkg(&mut ws, "b", "1.0.0").expect("fixture b");
    let commits = vec![
        commit(1, "feat").expect("fixture commit"),
        commit(2, "feat").expect("fixture commit"),
    ];
    let snapshot = snapshot(&ws, commits, vec![vec![0], vec![1]])?;
    let plan = plan(&snapshot, &cfg()).expect("identical targets plan");
    let props = plan
        .edits
        .iter()
        .find(|edit| edit.file.as_str() == "Directory.Build.props")
        .expect("the shared props edit");
    assert_eq!(props.patches.len(), 1, "one deduped patch");
    assert_eq!(
        props.patches.first().map(|patch| patch.text.as_str()),
        Some("1.1.0")
    );
    Ok(())
}
