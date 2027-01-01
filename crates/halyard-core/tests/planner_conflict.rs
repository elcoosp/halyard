//! The planner's shared-edit-site conflict contract: two releases that
//! write different targets to one shared version site (a
//! `Directory.Build.props` `<Version>`, a shared central row) refuse
//! with `E-PLAN-CONFLICT`; identical targets dedupe cleanly.

use halyard_core::history::Trailer;
use halyard_core::history::{AuthorRef, FixedHistory, HistoryDigest, ParsedCommit, RelevantCommit};
use halyard_core::package::{
    DepEdge, DepKind, Ecosystem, GroupId, ManifestSite, Package, PathFilter, RelPath, ReqSpec,
    Span, VersionSource, Workspace,
};
use halyard_core::planner::{PlanConfig, PlanError, Snapshot, plan};
use halyard_core::{Oid, PkgId, ReleaseRefs};
use semver::Version;
use semver::VersionReq;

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

fn push_own_site_pkg(ws: &mut Workspace, name: &str, version: &str) -> Option<PkgId> {
    let dir = format!("crates/{name}");
    let manifest = format!("crates/{name}/Cargo.toml");
    let pkg = Package {
        id: PkgId::FIRST,
        name: ws.intern(name),
        ecosystem: Ecosystem::Cargo,
        root: RelPath::new(&dir)?,
        manifest: RelPath::new(&manifest)?,
        version: Some(Version::parse(version).ok()?),
        version_source: VersionSource::Local,
        publishable: true,
        deps: Vec::new(),
        tag_template: halyard_core::package::TagTemplate::parse(&format!("{name}-v{{version}}"))
            .ok()?,
        changelog: None,
        version_site: Some(ManifestSite {
            file: RelPath::new(&manifest)?,
            spans: vec![Span { start: 9, end: 14 }],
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
    let bases_count = ws.packages().len();
    let bases = vec![None; bases_count];
    let digest = HistoryDigest {
        commits,
        per_pkg,
        bases: bases.clone(),
    };
    let refs = ReleaseRefs::from_bases(bases);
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

/// A cascade-raised bump on one member of a shared site releases the
/// whole site together: the no-change sibling is raised to the group's
/// patch and rides the same target.
#[test]
fn a_cascade_raised_member_locksteps_the_shared_site() -> Result<(), Box<dyn std::error::Error>> {
    let mut ws = Workspace::new();
    let a = push_shared_site_pkg(&mut ws, "a", "1.0.0").expect("fixture a");
    push_shared_site_pkg(&mut ws, "b", "1.0.0").expect("fixture b");
    let c = push_own_site_pkg(&mut ws, "c", "1.0.0").expect("fixture c");
    let req = VersionReq::parse("=1.0.0").expect("fixture requirement");
    if let Some(pkg) = ws.package_mut(a) {
        pkg.deps.push(DepEdge {
            to: c,
            kind: DepKind::Normal,
            req: ReqSpec::VersionReq(req),
            site: ManifestSite {
                file: RelPath::new("src/a/a.csproj").expect("fixture path"),
                spans: vec![Span { start: 60, end: 66 }],
            },
            raw: "=1.0.0".into(),
        });
    }
    let commits = vec![commit(1, "feat").expect("fixture commit")];
    let snapshot = snapshot(&ws, commits, vec![vec![], vec![], vec![0]])?;
    let plan = plan(&snapshot, &cfg()).expect("the cascade locksteps the site");
    let mut targets: Vec<(&str, &str)> = plan
        .releases
        .iter()
        .map(|row| (row.package.as_str(), row.to.as_str()))
        .collect();
    targets.sort_unstable();
    assert_eq!(
        targets,
        vec![("c", "1.1.0"), ("src/a", "1.0.1"), ("src/b", "1.0.1")],
        "the cascade-raised member drags its site sibling to the same patch"
    );
    let props = plan
        .edits
        .iter()
        .find(|edit| edit.file.as_str() == "Directory.Build.props")
        .expect("the shared props edit");
    assert_eq!(props.patches.len(), 1);
    assert_eq!(
        props.patches.first().map(|patch| patch.text.as_str()),
        Some("1.0.1")
    );
    Ok(())
}

/// A `Release-As` forced target on one member forces every member of
/// the shared site to that same version.
#[test]
fn a_forced_target_locksteps_the_shared_site() -> Result<(), Box<dyn std::error::Error>> {
    let mut ws = Workspace::new();
    push_shared_site_pkg(&mut ws, "a", "1.0.0").expect("fixture a");
    push_shared_site_pkg(&mut ws, "b", "1.0.0").expect("fixture b");
    let mut forced = commit(1, "chore").expect("fixture commit");
    forced.trailers.push(Trailer {
        key: "Release-As".into(),
        value: "2.0.0".into(),
    });
    let snapshot = snapshot(&ws, vec![forced], vec![vec![0], vec![]])?;
    let plan = plan(&snapshot, &cfg()).expect("the forced target locksteps");
    let mut targets: Vec<(&str, &str)> = plan
        .releases
        .iter()
        .map(|row| (row.package.as_str(), row.to.as_str()))
        .collect();
    targets.sort_unstable();
    assert_eq!(targets, vec![("src/a", "2.0.0"), ("src/b", "2.0.0")]);
    let props = plan
        .edits
        .iter()
        .find(|edit| edit.file.as_str() == "Directory.Build.props")
        .expect("the shared props edit");
    assert_eq!(props.patches.len(), 1);
    assert_eq!(
        props.patches.first().map(|patch| patch.text.as_str()),
        Some("2.0.0")
    );
    Ok(())
}

/// A shared site with rows that carry different starts still refuses
/// when their plans would write different targets (the guard behind
/// `E-PLAN-CONFLICT`).
#[test]
fn divergent_targets_on_one_shared_site_refuse() -> Result<(), Box<dyn std::error::Error>> {
    let mut ws = Workspace::new();
    push_shared_site_pkg(&mut ws, "a", "1.0.0").expect("fixture a");
    push_shared_site_pkg(&mut ws, "b", "2.0.0").expect("fixture b");
    let commits = vec![
        commit(1, "feat").expect("fixture commit"),
        commit(2, "feat").expect("fixture commit"),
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
    let committed = vec![
        commit(1, "feat").expect("fixture commit"),
        commit(2, "feat").expect("fixture commit"),
    ];
    let snapshot = snapshot(&ws, committed, vec![vec![0], vec![1]])?;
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

/// Shared version sites release in lockstep at the strongest bump: a
/// `feat` on one member plus a `fix` on another plans both at 1.1.0,
/// and a member with no commits rides the shared site's release too.
#[test]
fn a_shared_version_site_releases_in_lockstep() -> Result<(), Box<dyn std::error::Error>> {
    let mut ws = Workspace::new();
    push_shared_site_pkg(&mut ws, "a", "1.0.0").expect("fixture a");
    push_shared_site_pkg(&mut ws, "b", "1.0.0").expect("fixture b");
    let commits = vec![
        commit(1, "feat").expect("fixture commit"),
        commit(2, "fix").expect("fixture commit"),
        commit(3, "feat").expect("fixture commit"),
    ];
    let snapshot = snapshot(&ws, commits, vec![vec![0], vec![1], vec![]])?;
    let plan = plan(&snapshot, &cfg()).expect("the shared site locksteps");
    let mut targets: Vec<(&str, &str)> = plan
        .releases
        .iter()
        .map(|row| (row.package.as_str(), row.to.as_str()))
        .collect();
    targets.sort_unstable();
    assert_eq!(
        targets,
        vec![("src/a", "1.1.0"), ("src/b", "1.1.0")],
        "both members release at the strongest bump"
    );
    let props = plan
        .edits
        .iter()
        .find(|edit| edit.file.as_str() == "Directory.Build.props")
        .expect("the shared props edit");
    assert_eq!(props.patches.len(), 1);
    assert_eq!(
        props.patches.first().map(|patch| patch.text.as_str()),
        Some("1.1.0")
    );
    Ok(())
}
