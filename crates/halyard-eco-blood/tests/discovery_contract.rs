//! The Blood ecosystem's discovery contract (M8, ADR-0064): a
//! `workspace.blood` workspace's members join as **tag-only** rows with
//! the repository-level `v{version}` tag template, the repo-root
//! `CHANGELOG.md`, and no publish decision; member globs expand; the
//! workspace-proven internal edges feed the cascade; malformed or
//! incomplete manifests fail closed.

use halyard_core::EcosystemAdapter;
use halyard_core::discover::{DiscoverCtx, DiscoverError, ManifestFormat, RawVersionSource};
use halyard_core::package::{DepKind, Ecosystem};
use halyard_eco_blood::BloodAdapter;

fn ctx_of(files: &[(&str, &str)]) -> DiscoverCtx {
    let mut ctx = DiscoverCtx::new();
    for (path, body) in files {
        assert!(ctx.insert_file(path, body.as_bytes().to_vec()), "{path}");
    }
    ctx
}

const COAG_ROOT: &str = r#"/// `coag`: the campaign engine.
Package {
    name: "coag"
    version: "0.1.0"
    caps: []
    test_caps: [.Clock, .Env, .Fs, .Scheduler, .Stdio]
    test_deps: [
        Dep { name: "coag.corpus", source: .Path { path: "corpus" }, caps: [.Fs] },
        Dep { name: "verify", source: .Blood },
    ]
}
"#;

const COAG_WORKSPACE: &str = r#"/// The coag workspace.
Workspace {
    members: [".", "corpus", "campaign", "cli", "cli/api"]
    toolchain: "0.0.25"
}
"#;

fn coag_corpus() -> &'static str {
    r#"Package {
    name: "coag.corpus"
    version: "0.1.0"
    caps: [.Fs]
}
"#
}

fn coag_campaign() -> &'static str {
    r#"Package {
    name: "coag.campaign"
    version: "0.1.0"
    deps: [
        Dep { name: "coag.corpus", source: .Path { path: "../corpus" }, caps: [.Fs] }
    ]
}
"#
}

#[test]
fn the_blood_workspace_discovers_tag_only_rows_with_repo_tags() {
    let ctx = ctx_of(&[
        ("workspace.blood", COAG_WORKSPACE),
        ("package.blood", COAG_ROOT),
        ("corpus/package.blood", coag_corpus()),
        ("campaign/package.blood", coag_campaign()),
        ("cli/package.blood", "Package { name: \"coag.cli\" }\n"),
        ("cli/api/package.blood", "Package { name: \"coag.api\" }\n"),
    ]);
    let rows = BloodAdapter::new().discover(&ctx).expect("discovery");
    assert_eq!(rows.len(), 5, "root + corpus + campaign + cli + cli/api");

    for row in &rows {
        assert_eq!(row.ecosystem, Ecosystem::Blood);
        assert_eq!(
            row.version, None,
            "tag-only: the manifest version is not trusted"
        );
        assert_eq!(row.version_source, RawVersionSource::Tag);
        assert!(!row.publishable, "Blood has no registry publish decision");
        assert!(row.version_site.is_none(), "no editable version site");
        assert_eq!(
            row.tag_template
                .as_ref()
                .map(halyard_core::package::TagTemplate::as_str),
            Some("v{version}"),
            "the repository-root tag template for every member"
        );
        assert_eq!(row.changelog.as_deref(), Some("CHANGELOG.md"));
    }

    let root = rows.first().expect("the root row, sorted first");
    assert_eq!(root.name, "coag");
    assert_eq!(root.root, "");
    assert_eq!(root.manifest, "package.blood");

    let corpus = rows
        .iter()
        .find(|row| row.name == "coag.corpus")
        .expect("the corpus row");
    assert_eq!(corpus.root, "corpus");
    assert_eq!(corpus.manifest, "corpus/package.blood");

    let api = rows
        .iter()
        .find(|row| row.name == "coag.api")
        .expect("the nested member row");
    assert_eq!(api.root, "cli/api");
}

#[test]
fn internal_edges_are_workspace_proven() {
    let ctx = ctx_of(&[
        ("workspace.blood", COAG_WORKSPACE),
        ("package.blood", COAG_ROOT),
        ("corpus/package.blood", coag_corpus()),
        ("campaign/package.blood", coag_campaign()),
        ("cli/package.blood", "Package { name: \"coag.cli\" }\n"),
        ("cli/api/package.blood", "Package { name: \"coag.api\" }\n"),
    ]);
    let rows = BloodAdapter::new().discover(&ctx).expect("discovery");

    // `.Path { path: "corpus" }` in a test_dep resolves to the member.
    let root = rows.first().expect("the root row");
    let corpus_dep = root
        .deps
        .iter()
        .find(|dep| dep.name == "coag.corpus")
        .expect("the corpus test dep");
    assert_eq!(corpus_dep.kind, DepKind::Dev);
    assert!(
        corpus_dep.internal,
        "the .Path dep resolves to a member root"
    );
    let verify_dep = root
        .deps
        .iter()
        .find(|dep| dep.name == "verify")
        .expect("the verify test dep");
    assert!(!verify_dep.internal, ".Blood pins are external");

    // `../corpus` resolves relative to the package root.
    let campaign = rows
        .iter()
        .find(|row| row.name == "coag.campaign")
        .expect("the campaign row");
    let dep = campaign.deps.first().expect("the corpus dep");
    assert_eq!(dep.kind, DepKind::Normal);
    assert!(dep.internal, "the relative .Path dep resolves to a member");
}

#[test]
fn by_name_deps_are_internal_and_git_pins_are_external() {
    let ctx = ctx_of(&[
        ("workspace.blood", "Workspace { members: [\"a\", \"b\"] }\n"),
        (
            "a/package.blood",
            r#"Package {
    name: "a"
    deps: [
        Dep { name: "b", caps: [] }
        Dep { name: "coag.campaign", source: .Git { url: "https://github.com/elcoosp/coag", rev: "v0.1.0", path: "campaign" } }
    ]
}
"#,
        ),
        ("b/package.blood", "Package { name: \"b\" }\n"),
    ]);
    let rows = BloodAdapter::new().discover(&ctx).expect("discovery");
    let a = rows.iter().find(|row| row.name == "a").expect("a");
    let by_name = a.deps.first().expect("by-name dep");
    assert!(
        by_name.internal,
        "a no-source dep naming a member is internal"
    );
    let git = a.deps.get(1).expect("git dep");
    assert!(!git.internal, ".Git pins are external");
    assert_eq!(git.kind, DepKind::Normal);
}

#[test]
fn member_globs_expand_one_level_and_recursively() {
    let ctx = ctx_of(&[
        (
            "workspace.blood",
            "Workspace { members: [\"pkg/*\", \"deep/**\"] }\n",
        ),
        ("pkg/a/package.blood", "Package { name: \"a\" }\n"),
        ("pkg/b/package.blood", "Package { name: \"b\" }\n"),
        ("deep/x/package.blood", "Package { name: \"x\" }\n"),
        ("deep/x/y/package.blood", "Package { name: \"y\" }\n"),
        // Not matched by `pkg/*` (one level) and not claimed by anything.
        (
            "pkg/a/nested/package.blood",
            "Package { name: \"nested\" }\n",
        ),
    ]);
    let rows = BloodAdapter::new().discover(&ctx).expect("discovery");
    let mut names: Vec<&str> = rows.iter().map(|row| row.name.as_str()).collect();
    names.sort_unstable();
    assert_eq!(names, vec!["a", "b", "x", "y"]);
}

#[test]
fn the_root_package_joins_only_when_members_name_the_root() {
    let base = [
        ("package.blood", "Package { name: \"app\" }\n"),
        ("lib/package.blood", "Package { name: \"lib\" }\n"),
    ];
    let mut without = base
        .iter()
        .map(|(p, b)| (*p, *b))
        .collect::<Vec<(&str, &str)>>();
    without.push(("workspace.blood", "Workspace { members: [\"lib\"] }\n"));
    let rows = BloodAdapter::new()
        .discover(&ctx_of(&without))
        .expect("discovery");
    assert_eq!(rows.len(), 1, "the unlisted root package is not a member");
    assert_eq!(rows.first().map(|row| row.name.as_str()), Some("lib"));

    let mut with = base.to_vec();
    with.push((
        "workspace.blood",
        "Workspace { members: [\".\", \"lib\"] }\n",
    ));
    let rows = BloodAdapter::new()
        .discover(&ctx_of(&with))
        .expect("discovery");
    assert_eq!(rows.len(), 2);
    assert_eq!(rows.first().map(|row| row.root.as_str()), Some(""));
}

#[test]
fn a_single_package_repo_without_a_workspace_is_one_root_row() {
    let ctx = ctx_of(&[(
        "package.blood",
        "Package {\n    name: \"trabecule\"\n    version: \"0.7.5\"\n}\n",
    )]);
    let rows = BloodAdapter::new().discover(&ctx).expect("discovery");
    assert_eq!(rows.len(), 1);
    let row = rows.first().expect("the root row");
    assert_eq!(row.name, "trabecule");
    assert_eq!(row.root, "");
    assert_eq!(row.manifest, "package.blood");
    assert_eq!(
        row.version, None,
        "the manifest version is not the source of truth"
    );
    assert_eq!(row.version_source, RawVersionSource::Tag);
}

#[test]
fn orphan_nested_manifests_are_skipped_without_a_workspace() {
    let ctx = ctx_of(&[
        ("lib/package.blood", "Package { name: \"lib\" }\n"),
        ("docs/readme.md", "hello\n"),
    ]);
    let rows = BloodAdapter::new().discover(&ctx).expect("discovery");
    assert!(
        rows.is_empty(),
        "no workspace and no root package: no Blood rows"
    );
}

#[test]
fn malformed_manifests_fail_closed_with_the_blood_format() {
    let ctx = ctx_of(&[("package.blood", "Package { name: \"app\"")]);
    let err = BloodAdapter::new()
        .discover(&ctx)
        .expect_err("unterminated");
    match &err {
        DiscoverError::Manifest { file, format, .. } => {
            assert_eq!(file, "package.blood");
            assert_eq!(*format, ManifestFormat::Blood);
        }
        other => panic!("expected a manifest error, got {other:?}"),
    }
    assert_eq!(err.code(), "E-DISC-MANIFEST");

    let ctx = ctx_of(&[("package.blood", "Package { version: \"0.1.0\" }")]);
    let err = BloodAdapter::new().discover(&ctx).expect_err("no name");
    assert_eq!(err.code(), "E-DISC-MANIFEST");
    assert!(err.to_string().contains("no `name`"), "{err}");

    let ctx = ctx_of(&[
        ("workspace.blood", "Workspace { members: [\"a\"] }\n"),
        ("a/package.blood", "Package { name: \"a\" }\n"),
        ("workspace.blood.bak", "not a manifest\n"),
    ]);
    assert!(BloodAdapter::new().discover(&ctx).is_ok());
}

#[test]
fn incomplete_workspaces_fail_closed() {
    // A members entry with no committed manifest (the real glotte
    // workspace names a gitignored vendored directory) is skipped with
    // a `missing-member` warning — discovered packages still plan.
    let ctx = ctx_of(&[
        (
            "workspace.blood",
            "Workspace { members: [\"a\", \"missing\"] }\n",
        ),
        ("a/package.blood", "Package { name: \"a\" }\n"),
    ]);
    let rows = BloodAdapter::new().discover(&ctx).expect("discovery");
    assert_eq!(rows.len(), 1, "only the member with a manifest");
    assert!(
        rows.first()
            .is_some_and(|row| row.warnings.iter().any(|w| w.code == "missing-member")),
        "the skipped member is warned"
    );

    // A glob matching nothing yields no rows (the CLI's no-package
    // error reports the empty repository).
    let ctx = ctx_of(&[
        ("workspace.blood", "Workspace { members: [\"pkg/*\"] }\n"),
        ("lib/package.blood", "Package { name: \"lib\" }\n"),
    ]);
    let rows = BloodAdapter::new().discover(&ctx).expect("discovery");
    assert!(rows.is_empty(), "a glob with no manifest yields no rows");

    // Malformed workspace / member escapes still fail closed.
    let ctx = ctx_of(&[("workspace.blood", "Workspace {\n")]);
    let err = BloodAdapter::new()
        .discover(&ctx)
        .expect_err("malformed workspace");
    assert_eq!(err.code(), "E-DISC-MANIFEST");

    let ctx = ctx_of(&[("workspace.blood", "Workspace { members: [\"../x\"] }\n")]);
    let err = BloodAdapter::new()
        .discover(&ctx)
        .expect_err("escaping member");
    assert_eq!(err.code(), "E-DISC-GLOB");

    let ctx = ctx_of(&[("workspace.blood", "Workspace { members: [] }\n")]);
    let rows = BloodAdapter::new()
        .discover(&ctx)
        .expect("no members: no rows");
    assert!(rows.is_empty(), "an empty members list yields no rows");
}

#[test]
fn manifest_version_probe_is_none_tag_only() {
    assert_eq!(
        halyard_eco_blood::manifest_version(b"Package { name: \"a\" version: \"1.2.3\" }"),
        None,
        "the tag is the version truth: no manifest pairing (HEAD fallback)"
    );
}
