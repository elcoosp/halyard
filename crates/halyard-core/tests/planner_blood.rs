//! The Blood planning contract (M8, ADR-0064): Blood packages are
//! tag-only rows with the repository-level `v{version}` tag template,
//! grouped in a discovery-level **fixed** group — one shared version and
//! one shared tag per release — the repo-root `CHANGELOG.md`, and **no
//! publish decision** (`publish: None`; the tag is the artifact).
//!
//! The fixtures mirror `planner_tag_only.rs`'s golden tests: synthetic
//! snapshots planned through the pure `plan()` — this file pins the
//! planner half of the cell; the adapter grammar lives in
//! `halyard-eco-blood`.

use halyard_core::history::{
    AuthorRef, BaseRef, FixedHistory, HistoryDigest, ParsedCommit, RelevantCommit,
};
use halyard_core::package::{
    Ecosystem, GroupId, GroupPolicy, Package, PathFilter, RelPath, TagTemplate, VersionSource,
    Workspace,
};
use halyard_core::planner::{PlanConfig, Snapshot, plan};
use halyard_core::{Oid, PkgId, ReleaseRefs};

/// `aaaaaaaa…0N`-style hex oid for tests (deterministic per suffix).
fn oid(suffix: u8) -> Option<Oid> {
    let mut hex = [b'a'; 40];
    if let Some(last) = hex.get_mut(39) {
        *last = b'0' + (suffix % 10);
    }
    Oid::from_hex(&hex)
}

/// One conventional commit row (attribution rides the digest's
/// `per_pkg`, like the golden fixtures).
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

/// Registers one Blood package row (the shape the blood adapter emits:
/// no manifest version, the repository-root `v{version}` tag template,
/// the repo-root changelog, no version site, no publish decision).
fn push_blood_pkg(ws: &mut Workspace, name: &str, root: &str, manifest: &str) -> Option<PkgId> {
    let pkg = Package {
        id: PkgId::FIRST,
        name: ws.intern(name),
        ecosystem: Ecosystem::Blood,
        root: RelPath::new(root)?,
        manifest: RelPath::new(manifest)?,
        version: None,
        version_source: VersionSource::Tag,
        publishable: false,
        deps: Vec::new(),
        tag_template: TagTemplate::parse("v{version}").ok()?,
        changelog: RelPath::new("CHANGELOG.md"),
        version_site: None,
        include: PathFilter::new(Vec::new(), Vec::new()),
        group: GroupId::new(0),
        facets: halyard_core::Facets::default(),
    };
    Some(ws.push_package(pkg))
}

/// The discovery-level fixed Blood group (ADR-0064 D4): every member
/// shares the strongest bump and one shared tag per release.
fn add_blood_group(ws: &mut Workspace, members: Vec<PkgId>) -> Option<GroupId> {
    let name = ws.intern("blood");
    let gid = ws.add_group(
        name,
        GroupPolicy::Fixed,
        members.clone(),
        TagTemplate::parse("v{version}").ok()?,
    );
    for id in members {
        if let Some(pkg) = ws.package_mut(id) {
            pkg.group = gid;
        }
    }
    Some(gid)
}

/// Assembles a snapshot from a workspace, commits and bases.
fn snapshot<'a>(
    ws: &'a Workspace,
    commits: Vec<RelevantCommit>,
    per_pkg: Vec<Vec<usize>>,
    bases: Vec<Option<BaseRef>>,
) -> Snapshot<'a> {
    let digest = HistoryDigest {
        commits,
        per_pkg,
        bases: bases.clone(),
    };
    let refs = ReleaseRefs::from_bases(bases);
    let head = oid(9).unwrap_or_else(|| fixture_fail("fixture oid"));
    let history = FixedHistory::new(Some(head), digest);
    let leaked: &'a FixedHistory = Box::leak(Box::new(history));
    let refs_leaked: &'a ReleaseRefs = Box::leak(Box::new(refs));
    let changes_leaked: &'a halyard_core::change_file::ChangeFiles =
        Box::leak(Box::new(halyard_core::change_file::ChangeFiles::new()));
    Snapshot {
        workspace: ws,
        history: leaked,
        refs: refs_leaked,
        change_files: changes_leaked,
    }
}

fn fixture_fail(what: &str) -> ! {
    eprintln!("the fixture must carry {what}");
    std::process::exit(101);
}

fn cfg() -> PlanConfig {
    PlanConfig {
        base_branch: Some("main".to_owned()),
        ..PlanConfig::default_values()
    }
}

/// A Blood workspace plans one shared release: the base tag `v1.4.0`
/// carries every member's `from`, a feat in one member lifts the fixed
/// group to 1.5.0, both rows carry the repository-level `v1.5.0` tag,
/// the repo-root changelog and no publish decision; no manifest edits.
#[test]
fn a_blood_workspace_plans_one_shared_release() {
    let mut ws = Workspace::new();
    let app = push_blood_pkg(&mut ws, "app", "app", "app/package.blood").expect("fixture app");
    let lib = push_blood_pkg(&mut ws, "lib", "lib", "lib/package.blood").expect("fixture lib");
    add_blood_group(&mut ws, vec![app, lib]).expect("fixture group");

    let commits = vec![
        commit(1, "feat").expect("fixture commit"),
        commit(2, "fix").expect("fixture commit"),
    ];
    let base = BaseRef {
        tag: "v1.4.0".into(),
        oid: oid(0).expect("fixture oid"),
    };
    let snapshot = snapshot(
        &ws,
        commits,
        vec![vec![0], vec![1]],
        vec![Some(base.clone()), Some(base)],
    );
    let plan = plan(&snapshot, &cfg()).expect("the blood workspace plans");
    assert_eq!(plan.releases.len(), 2, "both fixed-group members release");
    for row in &plan.releases {
        assert_eq!(row.ecosystem, "blood");
        assert_eq!(
            row.from, "1.4.0",
            "the repository tag carries the from version"
        );
        assert_eq!(row.to, "1.5.0", "the fixed group shares the strongest bump");
        assert_eq!(row.tag, "v1.5.0", "one repository-level tag");
        assert!(
            row.publish.is_none(),
            "Blood has no registry publish decision"
        );
        let changelog = row.changelog.as_ref().expect("the changelog preview");
        assert_eq!(changelog.file, "CHANGELOG.md", "the repo-root changelog");
    }
    assert!(
        plan.edits
            .iter()
            .all(|edit| !edit.file.ends_with("package.blood")),
        "tag-only: no manifest version patch"
    );
}

/// An initial Blood release (no base tag) starts from the zero version.
#[test]
fn an_initial_blood_release_starts_from_zero() {
    let mut ws = Workspace::new();
    let app = push_blood_pkg(&mut ws, "app", "", "package.blood").expect("fixture package");
    add_blood_group(&mut ws, vec![app]).expect("fixture group");
    let commits = vec![commit(1, "feat").expect("fixture commit")];
    let snapshot = snapshot(&ws, commits, vec![vec![0]], vec![None]);
    let plan = plan(&snapshot, &cfg()).expect("the initial row plans");
    let row = plan.releases.first().expect("the item");
    assert_eq!(row.from, "0.0.0", "zero-version start");
    assert_eq!(row.to, "0.0.1", "the cargo-compatible 0.0.x policy");
    assert_eq!(row.tag, "v0.0.1", "the repository tag shape");
    assert!(row.publish.is_none());
}

/// A prerelease base tag (`v1.4.0-rc.1`) is a tag-only starting point:
/// the plan promotes it deterministically and never regresses.
#[test]
fn a_prerelease_base_tag_plans_forward() {
    let mut ws = Workspace::new();
    let app = push_blood_pkg(&mut ws, "app", "", "package.blood").expect("fixture package");
    add_blood_group(&mut ws, vec![app]).expect("fixture group");
    let commits = vec![commit(1, "fix").expect("fixture commit")];
    let base = BaseRef {
        tag: "v1.4.0-rc.1".into(),
        oid: oid(0).expect("fixture oid"),
    };
    let snapshot = snapshot(&ws, commits, vec![vec![0]], vec![Some(base)]);
    let plan = plan(&snapshot, &cfg()).expect("the prerelease row plans");
    let row = plan.releases.first().expect("the item");
    assert_eq!(row.from, "1.4.0-rc.1", "the prerelease base tag");
    let target = semver::Version::parse(&row.to).expect("a semver target");
    assert!(
        target > semver::Version::parse("1.4.0-rc.1").expect("fixture version"),
        "the target moves forward from the prerelease: {}",
        row.to
    );
    assert_eq!(row.tag, format!("v{}", row.to));
    assert!(row.publish.is_none());
}
