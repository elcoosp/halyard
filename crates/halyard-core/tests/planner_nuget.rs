//! The `NuGet` planning contract (M8, the §17 **`NuGet`** cell —
//! ADR-0059):
//! a nuget package with a canonical `PackageVersion`/`Version` plans a
//! normal release row whose publish decision carries the engine's
//! **disabled shape** — `registry: "nuget.org"` (the ecosystem's
//! canonical registry, truthful the day the argv arm lands) with
//! `enabled: false` (the adapter discovers `publishable = false` until a
//! `dotnet` argv grammar exists), and the plan's edit set aims the
//! version patch at the csproj's own-version site.
//!
//! The fixtures mirror `planner_maven.rs`: synthetic snapshots planned
//! through the pure `plan()` — this file pins the planner half of the
//! cell; the adapter grammar lives in `halyard-eco-nuget`.

use halyard_core::history::{AuthorRef, FixedHistory, HistoryDigest, ParsedCommit, RelevantCommit};
use halyard_core::package::{
    DepEdge, DepKind, Ecosystem, GroupId, ManifestSite, Package, PathFilter, RelPath, ReqSpec,
    Span, VersionSource, Workspace,
};
use halyard_core::planner::{PlanConfig, Snapshot, plan};
use halyard_core::{Oid, PkgId, ReleaseRefs};
use semver::Version;

/// `aaaaaaaa…0N`-style hex oid for tests (deterministic per suffix).
/// `None` only if the constructed bytes were not hex, which the fixed
/// 40-byte layout makes impossible.
fn oid(suffix: u8) -> Option<Oid> {
    let mut hex = [b'a'; 40];
    hex[39] = b'0' + (suffix % 10);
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

/// Registers one manifest-versioned nuget package (the shape the nuget
/// adapter emits for a canonical `PackageVersion`/`Version`: local
/// source, an edit site on the value span, `publishable = false` —
/// ADR-0059's disabled publish posture).
fn push_nuget_pkg(ws: &mut Workspace, name: &str, version: &str) -> Option<PkgId> {
    let pkg = Package {
        id: PkgId::FIRST,
        name: ws.intern(name),
        ecosystem: Ecosystem::Nuget,
        root: RelPath::new("src/lib")?,
        manifest: RelPath::new("src/lib/Lib.csproj")?,
        version: Some(Version::parse(version).ok()?),
        version_source: VersionSource::Local,
        publishable: false,
        deps: Vec::new(),
        // The group default (`{name}-v{version}`) — the nuget adapter
        // invents no nuget-specific tag shape.
        tag_template: halyard_core::package::TagTemplate::independent_default(),
        changelog: None,
        version_site: Some(ManifestSite {
            file: RelPath::new("src/lib/Lib.csproj")?,
            spans: vec![halyard_core::package::Span { start: 40, end: 45 }],
        }),
        include: PathFilter::new(Vec::new(), Vec::new()),
        group: GroupId::new(0),
        facets: halyard_core::Facets::default(),
    };
    Some(ws.push_package(pkg))
}

/// Registers one manifest-versioned Cargo package (the control row: the
/// nuget arm never disturbs the other ecosystems' publish shapes).
fn push_cargo_pkg(ws: &mut Workspace, name: &str, version: &str) -> Option<PkgId> {
    let pkg = Package {
        id: PkgId::FIRST,
        name: ws.intern(name),
        ecosystem: Ecosystem::Cargo,
        root: RelPath::new("crates/app")?,
        manifest: RelPath::new("crates/app/Cargo.toml")?,
        version: Some(Version::parse(version).ok()?),
        version_source: VersionSource::Local,
        publishable: true,
        deps: Vec::new(),
        tag_template: halyard_core::package::TagTemplate::parse("app-v{version}").ok()?,
        changelog: None,
        version_site: Some(ManifestSite {
            file: RelPath::new("crates/app/Cargo.toml")?,
            spans: vec![halyard_core::package::Span { start: 40, end: 45 }],
        }),
        include: PathFilter::new(Vec::new(), Vec::new()),
        group: GroupId::new(0),
        facets: halyard_core::Facets::default(),
    };
    Some(ws.push_package(pkg))
}

/// Assembles a snapshot from a workspace, commits and bases.
fn snapshot<'a>(
    ws: &'a Workspace,
    commits: Vec<RelevantCommit>,
    per_pkg: Vec<Vec<usize>>,
    bases: Vec<Option<halyard_core::history::BaseRef>>,
) -> Result<Snapshot<'a>, Box<dyn std::error::Error>> {
    let digest = HistoryDigest {
        commits,
        per_pkg,
        bases: bases.clone(),
    };
    let refs = ReleaseRefs::from_bases(bases);
    let head = oid(9).ok_or("fixture oid")?;
    let history = FixedHistory::new(Some(head), digest);
    // The snapshot borrows; leak the boxed provider for the test lifetime
    // (each test builds one snapshot).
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

fn cfg() -> PlanConfig {
    PlanConfig {
        base_branch: Some("main".to_owned()),
        // The publish gates: default-off in the config (the e2e fixtures
        // set `[publish] enabled = true`); the control pins the shape
        // under an enabled run.
        publish_enabled: true,
        ..PlanConfig::default_values()
    }
}

/// A canonical nuget package plans a normal release row with the
/// engine's disabled publish shape: `registry` names the canonical
/// nuget.org, `enabled` is false (the adapter's `publishable = false`
/// posture — no `dotnet` argv grammar exists yet, ADR-0059), and the
/// edit set aims the version patch at the csproj's own-version site.
#[test]
fn a_nuget_row_plans_with_the_disabled_publish_shape() -> Result<(), Box<dyn std::error::Error>> {
    let mut ws = Workspace::new();
    let lib = push_nuget_pkg(&mut ws, "Contoso.Lib", "1.0.0").expect("fixture package");
    let commits = vec![commit(1, "feat").expect("fixture commit")];
    let snapshot = snapshot(&ws, commits, vec![vec![0]], vec![None])?;
    let plan = plan(&snapshot, &cfg()).expect("the nuget row plans");
    assert_eq!(plan.releases.len(), 1, "the nuget package releases");
    let row = &plan.releases.first().expect("a release row");
    assert_eq!(row.ecosystem, "nuget");
    assert_eq!(row.from, "1.0.0");
    assert_eq!(row.to, "1.1.0", "a feat bump is minor");
    let publish = row.publish.as_ref().expect("a publish decision exists");
    assert_eq!(publish.registry, "nuget.org", "the canonical registry");
    assert!(
        !publish.enabled,
        "the disabled shape: no dotnet publish grammar exists yet"
    );
    assert!(publish.access.is_none() && publish.provenance.is_none());
    // The edit set: the version patch aims at the csproj's own site and
    // carries the target text.
    let edit = plan
        .edits
        .iter()
        .find(|edit| edit.file.as_str() == "src/lib/Lib.csproj")
        .expect("the csproj edit is planned");
    assert_eq!(edit.patches.len(), 1, "one value patch");
    let patch = edit.patches.first().expect("one value patch");
    assert_eq!(patch.start, 40);
    assert_eq!(patch.end, 45);
    assert_eq!(patch.text, "1.1.0");
    let _ = lib;
    Ok(())
}

/// The control: a publishable cargo package keeps its enabled shape — the
/// nuget arm's disabled posture changes nothing else (the
/// manifest-versioned ecosystems' shapes are pinned).
#[test]
fn the_cargo_control_keeps_its_enabled_shape() -> Result<(), Box<dyn std::error::Error>> {
    let mut ws = Workspace::new();
    push_cargo_pkg(&mut ws, "app", "1.0.0").expect("fixture control");
    let commits = vec![commit(1, "feat").expect("fixture commit")];
    let snapshot = snapshot(&ws, commits, vec![vec![0]], vec![None])?;
    let plan = plan(&snapshot, &cfg()).expect("the control plans");
    let row = plan
        .releases
        .iter()
        .find(|row| row.package == "app")
        .expect("the cargo row exists");
    let publish = row.publish.as_ref().expect("the cargo publish decision");
    assert_eq!(
        publish.registry, "crates.io",
        "the cargo control is untouched"
    );
    assert!(publish.enabled, "the enabled shape is preserved");
    Ok(())
}

/// Adds one internal nuget dependency edge carrying a plain version pin
/// at `site_file` (the central `Directory.Packages.props` row).
fn add_nuget_pin(
    ws: &mut Workspace,
    from: PkgId,
    to: PkgId,
    pin: &str,
    site_file: &str,
    span: (u32, u32),
) -> bool {
    let Some(site) = RelPath::new(site_file) else {
        return false;
    };
    let Some(pkg) = ws.package_mut(from) else {
        return false;
    };
    pkg.deps.push(DepEdge {
        to,
        kind: DepKind::Normal,
        req: ReqSpec::Other {
            raw: pin.to_owned().into(),
        },
        site: ManifestSite {
            file: site,
            spans: vec![Span {
                start: span.0,
                end: span.1,
            }],
        },
        raw: pin.to_owned().into(),
    });
    true
}

/// CPM slice 4: a central `Directory.Packages.props` row naming a
/// workspace member is reachable from the planner — the bump of the
/// member rewrites the row's version text in place.
#[test]
fn a_central_row_for_a_member_is_rewritten_to_the_new_version()
-> Result<(), Box<dyn std::error::Error>> {
    let mut ws = Workspace::new();
    let lib = push_nuget_pkg(&mut ws, "Contoso.Lib", "1.2.3").expect("fixture lib");
    let app = push_nuget_pkg(&mut ws, "Contoso.App", "1.0.0").expect("fixture app");
    assert!(add_nuget_pin(
        &mut ws,
        app,
        lib,
        "1.2.3",
        "Directory.Packages.props",
        (100, 106)
    ));
    let commits = vec![commit(1, "feat").expect("fixture commit")];
    let snapshot = snapshot(&ws, commits, vec![vec![0], Vec::new()], vec![None, None])?;
    let plan = plan(&snapshot, &cfg()).expect("the nuget workspace plans");
    let edit = plan
        .edits
        .iter()
        .find(|edit| edit.file.as_str() == "Directory.Packages.props")
        .expect("the central row edit is planned");
    assert_eq!(edit.patches.len(), 1, "one central patch");
    let patch = edit.patches.first().expect("one central patch");
    assert_eq!((patch.start, patch.end), (100, 106));
    assert_eq!(
        patch.text, "1.3.0",
        "the row takes the member's new version"
    );
    Ok(())
}

/// The pin already carrying the target version plans no central patch,
/// and a range grammar stays verbatim (never rewritten).
#[test]
fn a_central_row_carrying_the_target_or_a_range_plans_no_patch()
-> Result<(), Box<dyn std::error::Error>> {
    let mut ws = Workspace::new();
    let lib = push_nuget_pkg(&mut ws, "Contoso.Lib", "1.2.3").expect("fixture lib");
    let app = push_nuget_pkg(&mut ws, "Contoso.App", "1.0.0").expect("fixture app");
    assert!(add_nuget_pin(
        &mut ws,
        app,
        lib,
        "1.3.0",
        "Directory.Packages.props",
        (100, 106)
    ));
    let commits = vec![commit(1, "feat").expect("fixture commit")];
    let pinned = snapshot(&ws, commits, vec![vec![0], Vec::new()], vec![None, None])?;
    let pinned_plan = plan(&pinned, &cfg()).expect("the nuget workspace plans");
    assert!(
        pinned_plan
            .edits
            .iter()
            .all(|edit| edit.file.as_str() != "Directory.Packages.props"),
        "no central patch when the pin already carries the target"
    );

    let mut ws = Workspace::new();
    let lib = push_nuget_pkg(&mut ws, "Contoso.Lib", "1.2.3").expect("fixture lib");
    let app = push_nuget_pkg(&mut ws, "Contoso.App", "1.0.0").expect("fixture app");
    assert!(add_nuget_pin(
        &mut ws,
        app,
        lib,
        "[1.0,2.0)",
        "Directory.Packages.props",
        (100, 106)
    ));
    let commits = vec![commit(1, "feat").expect("fixture commit")];
    let ranged = snapshot(&ws, commits, vec![vec![0], Vec::new()], vec![None, None])?;
    let ranged_plan = plan(&ranged, &cfg()).expect("the nuget workspace plans");
    assert!(
        ranged_plan
            .edits
            .iter()
            .all(|edit| edit.file.as_str() != "Directory.Packages.props"),
        "a nuget range grammar stays verbatim"
    );
    Ok(())
}

/// Registers one manifest-versioned nuget package at `manifest` (distinct
/// files for multi-package workspaces) with its own-version edit site.
fn push_nuget_pkg_at(
    ws: &mut Workspace,
    name: &str,
    version: &str,
    manifest: &str,
) -> Option<PkgId> {
    let pkg = Package {
        id: PkgId::FIRST,
        name: ws.intern(name),
        ecosystem: Ecosystem::Nuget,
        root: RelPath::new(manifest.rsplit_once('/').map_or("", |(dir, _)| dir))?,
        manifest: RelPath::new(manifest)?,
        version: Some(Version::parse(version).ok()?),
        version_source: VersionSource::Local,
        publishable: false,
        deps: Vec::new(),
        tag_template: halyard_core::package::TagTemplate::independent_default(),
        changelog: None,
        version_site: Some(ManifestSite {
            file: RelPath::new(manifest)?,
            spans: vec![Span { start: 40, end: 45 }],
        }),
        include: PathFilter::new(Vec::new(), Vec::new()),
        group: GroupId::new(0),
        facets: halyard_core::Facets::default(),
    };
    Some(ws.push_package(pkg))
}

/// CPM slice 5: an exact nuget pin (here the central `Directory.Packages.props`
/// row) is unsatisfied when the member bumps, so the dependent cascades a
/// patch release, its central row is rewritten, and its own version site
/// moves — the same shape as a crossed semver requirement.
#[test]
fn a_member_bump_cascades_a_dependent_pinning_it_by_exact_version()
-> Result<(), Box<dyn std::error::Error>> {
    let mut ws = Workspace::new();
    let lib = push_nuget_pkg_at(&mut ws, "Contoso.Lib", "1.2.3", "src/lib/Lib.csproj")
        .expect("fixture lib");
    let app = push_nuget_pkg_at(&mut ws, "Contoso.App", "1.0.0", "src/app/App.csproj")
        .expect("fixture app");
    assert!(add_nuget_pin(
        &mut ws,
        app,
        lib,
        "1.2.3",
        "Directory.Packages.props",
        (100, 106)
    ));
    let commits = vec![commit(1, "feat").expect("fixture commit")];
    let snapshot = snapshot(&ws, commits, vec![vec![0], Vec::new()], vec![None, None])?;
    let plan = plan(&snapshot, &cfg()).expect("the nuget workspace plans");
    let app_row = plan
        .releases
        .iter()
        .find(|row| row.package == "Contoso.App")
        .expect("the pinned dependent cascades a release");
    assert_eq!(app_row.from, "1.0.0");
    assert_eq!(app_row.to, "1.0.1", "the cascade is a patch bump");
    assert!(
        app_row
            .reasons
            .iter()
            .any(|reason| matches!(reason, halyard_core::PlanReason::Cascade { .. })),
        "reasons = {:?}",
        app_row.reasons
    );
    let central = plan
        .edits
        .iter()
        .find(|edit| edit.file.as_str() == "Directory.Packages.props")
        .expect("the central row rewrite is planned");
    let patch = central.patches.first().expect("one central patch");
    assert_eq!((patch.start, patch.end), (100, 106));
    assert_eq!(
        patch.text, "1.3.0",
        "the pin moves to the member's new version"
    );
    let own = plan
        .edits
        .iter()
        .find(|edit| edit.file.as_str() == "src/app/App.csproj")
        .expect("the dependent's own version edit is planned");
    assert_eq!(
        own.patches.first().map(|patch| patch.text.as_str()),
        Some("1.0.1")
    );
    Ok(())
}
