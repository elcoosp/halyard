//! CLI e2e over the M8 Blood cell (ADR-0064): a Blood repository
//! discovers through the walk, plans from its repository-level release
//! tag, and carries **no publish decision** (`publish: None` — Blood
//! has no registry; the tag is the artifact). A multi-package
//! `workspace.blood` plans one shared version and one `v{version}` tag
//! per release (the fixed Blood group); a single-package repository
//! plans the same shape from its root `package.blood`.

use std::process::Command;

use halyard_test_support::{CommitSpec, GitFixture};

type BoxError = Box<dyn std::error::Error>;

fn fixture_dir(label: &str) -> Result<std::path::PathBuf, BoxError> {
    let dir =
        std::env::temp_dir().join(format!("halyard-cli-blood-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

fn halyard(
    root: &std::path::Path,
    args: &[&str],
) -> Result<(std::process::Output, String), BoxError> {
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
    Ok((out, text))
}

fn plan_json(root: &std::path::Path) -> Result<serde_json::Value, BoxError> {
    let (out, text) = halyard(root, &["plan", "--format", "json"])?;
    assert!(out.status.success(), "the blood repository plans: {text}");
    let value = serde_json::from_str(
        text.trim_start_matches(char::is_whitespace)
            .trim_start_matches(|c: char| c != '{'),
    )
    .map_err(|e| format!("the report is JSON: {e}\n{text}"))?;
    Ok(value)
}

/// A Blood workspace: two members sharing the repo-level `v0.4.0` tag,
/// one feat commit under `lib/` after the tag.
fn build_blood_workspace(label: &str) -> Result<GitFixture, BoxError> {
    let dir = fixture_dir(label)?;
    let mut fx = GitFixture::init_in(&dir)?;
    fx.commit_with(&CommitSpec::files(
        vec![
            (
                "workspace.blood".to_owned(),
                "Workspace {\n    members: [\"app\", \"lib\"]\n    toolchain: \"0.0.25\"\n}\n"
                    .to_owned(),
            ),
            (
                "app/package.blood".to_owned(),
                "Package {\n    name: \"app\"\n    version: \"0.4.0\"\n    deps: [\n        Dep { name: \"lib\", source: .Path { path: \"../lib\" } }\n    ]\n}\n"
                    .to_owned(),
            ),
            (
                "lib/package.blood".to_owned(),
                "Package {\n    name: \"lib\"\n    version: \"0.4.0\"\n}\n".to_owned(),
            ),
            ("CHANGELOG.md".to_owned(), "# Changelog\n".to_owned()),
        ],
        "chore: scaffold the Blood workspace",
    ))?;
    fx.tag_annotated("v0.4.0", "blood v0.4.0")?;
    fx.commit_with(&CommitSpec::files(
        vec![(
            "lib/thing.blood".to_owned(),
            "pub fn thing() -> u64 { 1 }\n".to_owned(),
        )],
        "feat: add the lib thing",
    ))?;
    Ok(fx)
}

#[test]
fn a_blood_workspace_plans_one_shared_release_end_to_end() -> Result<(), BoxError> {
    let fx = build_blood_workspace("workspace-plan")?;
    let value = plan_json(fx.root())?;
    let releases = value
        .get("releases")
        .and_then(serde_json::Value::as_array)
        .ok_or("releases is an array")?;
    assert_eq!(releases.len(), 2, "both members release: app + lib");
    for row in releases {
        let package = row.get("package").and_then(serde_json::Value::as_str);
        assert!(
            package == Some("app") || package == Some("lib"),
            "the member rows: {value}"
        );
        assert_eq!(
            row.get("ecosystem").and_then(serde_json::Value::as_str),
            Some("blood"),
            "the ecosystem label"
        );
        assert_eq!(
            row.get("from").and_then(serde_json::Value::as_str),
            Some("0.4.0"),
            "the repository tag is the from version"
        );
        assert_eq!(
            row.get("to").and_then(serde_json::Value::as_str),
            Some("0.4.1"),
            "the fixed Blood group shares the strongest bump (0.x cargo-compatible: feat -> patch)"
        );
        assert_eq!(
            row.get("tag").and_then(serde_json::Value::as_str),
            Some("v0.4.1"),
            "one repository-level tag for the workspace"
        );
        assert!(
            row.get("publish").is_none(),
            "no publish decision: Blood has no registry"
        );
        assert_eq!(
            row.pointer("/changelog/file")
                .and_then(serde_json::Value::as_str),
            Some("CHANGELOG.md"),
            "the repo-root changelog"
        );
    }
    let edits = value
        .get("edits")
        .and_then(serde_json::Value::as_array)
        .ok_or("edits is an array")?;
    assert!(
        edits
            .iter()
            .all(|edit| edit.get("file").and_then(serde_json::Value::as_str)
                != Some("package.blood")),
        "tag-only: no manifest version patch"
    );

    // Determinism (I3): a second plan over the same repo is byte-identical.
    let again = plan_json(fx.root())?;
    assert_eq!(value, again, "the plan is deterministic");
    Ok(())
}

#[test]
fn a_blood_single_package_repo_plans_from_its_tag() -> Result<(), BoxError> {
    let dir = fixture_dir("single-plan")?;
    let mut fx = GitFixture::init_in(&dir)?;
    fx.commit_with(&CommitSpec::files(
        vec![
            (
                "package.blood".to_owned(),
                "Package {\n    name: \"trabecule\"\n    version: \"0.7.5\"\n}\n".to_owned(),
            ),
            ("CHANGELOG.md".to_owned(), "# Changelog\n".to_owned()),
        ],
        "chore: scaffold trabecule",
    ))?;
    fx.tag_annotated("v0.7.5", "trabecule v0.7.5")?;
    fx.commit_with(&CommitSpec::files(
        vec![(
            "src/tree.blood".to_owned(),
            "pub fn build() -> u64 { 1 }\n".to_owned(),
        )],
        "feat: add the index build",
    ))?;
    let value = plan_json(fx.root())?;
    let row = value
        .get("releases")
        .and_then(serde_json::Value::as_array)
        .and_then(|rows| rows.first())
        .ok_or("the single-package release row exists")?;
    assert_eq!(
        row.get("package").and_then(serde_json::Value::as_str),
        Some("trabecule")
    );
    assert_eq!(
        row.get("from").and_then(serde_json::Value::as_str),
        Some("0.7.5")
    );
    assert_eq!(
        row.get("to").and_then(serde_json::Value::as_str),
        Some("0.7.6"),
        "a feat at 0.x bumps patch under the default pre-major policy"
    );
    assert_eq!(
        row.get("tag").and_then(serde_json::Value::as_str),
        Some("v0.7.6")
    );
    Ok(())
}

#[test]
fn a_malformed_blood_manifest_fails_closed() -> Result<(), BoxError> {
    let dir = fixture_dir("malformed")?;
    let mut fx = GitFixture::init_in(&dir)?;
    fx.commit_with(&CommitSpec::files(
        vec![(
            "package.blood".to_owned(),
            "Package { name: \"broken\"".to_owned(),
        )],
        "chore: scaffold a broken manifest",
    ))?;
    let (out, text) = halyard(fx.root(), &["plan", "--format", "json"])?;
    assert!(
        !out.status.success(),
        "the malformed manifest refuses: {text}"
    );
    assert!(
        text.contains("package.blood"),
        "the manifest is named: {text}"
    );
    Ok(())
}

#[test]
fn a_blood_workspace_release_dry_owes_the_planned_tag() -> Result<(), BoxError> {
    // ADR-0064: a Blood package carries no manifest version, so the tag
    // phase reads the plan's version — `halyard release` tags a Blood
    // repository instead of leaving it to a hand-run `git tag`.
    let fx = build_blood_workspace("release-dry")?;
    let (out, text) = halyard(fx.root(), &["release", "--dry", "--format", "json"])?;
    assert!(out.status.success(), "the forecast exits 0: {text}");
    assert!(
        text.contains("\"tag\": \"v0.4.1\""),
        "the owed Blood tag is named: {text}"
    );
    assert!(
        text.contains("would_create"),
        "the outcome is a forecast: {text}"
    );
    assert!(
        text.contains("\"created\": 1"),
        "one directive for the shared workspace tag: {text}"
    );
    assert!(text.contains("\"already_tagged\": 0"), "{text}");
    assert!(text.contains("\"failed\": 0"), "{text}");
    Ok(())
}

#[test]
fn a_blood_workspace_release_dry_owes_nothing_once_tagged() -> Result<(), BoxError> {
    let mut fx = build_blood_workspace("release-dry-tagged")?;
    fx.tag_annotated("v0.4.1", "blood v0.4.1")?;
    let (out, text) = halyard(fx.root(), &["release", "--dry", "--format", "json"])?;
    assert!(out.status.success(), "the forecast exits 0: {text}");
    assert!(
        text.contains("\"created\": 0"),
        "the tag landed, nothing is owed (I1): {text}"
    );
    assert!(text.contains("\"failed\": 0"), "{text}");
    Ok(())
}

/// A bare `origin` wired into the fixture (the §11.2 push target).
fn with_origin(fx: &GitFixture, label: &str) -> Result<std::path::PathBuf, BoxError> {
    let origin = fx.root().join(format!("{label}-origin.git"));
    fx.run_git(&["init", "--bare", origin.to_string_lossy().as_ref()])?;
    fx.run_git(&["remote", "add", "origin", origin.to_string_lossy().as_ref()])?;
    Ok(origin)
}

#[test]
fn a_blood_workspace_live_release_creates_and_pushes_the_shared_tag() -> Result<(), BoxError> {
    // ADR-0064 + the amended tag phase: the live run creates the
    // workspace's one `v{version}` tag from the plan's version and pushes
    // it to `origin` — the whole point of the reconciliation change.
    let fx = build_blood_workspace("release-live")?;
    with_origin(&fx, "release-live")?;
    let identity = std::env::temp_dir().join(format!(
        "halyard-cli-blood-{}-live-gitconfig",
        std::process::id()
    ));
    std::fs::write(
        &identity,
        "[user]\n\tname = halyard fixture\n\temail = fixture@example.invalid\n",
    )?;
    let out = Command::new(env!("CARGO_BIN_EXE_halyard"))
        .args(["release", "--format", "json"])
        .current_dir(fx.root())
        .env("NO_COLOR", "1")
        .env("GIT_CONFIG_GLOBAL", identity.as_path())
        .output()?;
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.status.success(), "the live release succeeds: {text}");
    let value: serde_json::Value = serde_json::from_str(text.trim())?;
    assert_eq!(
        value.get("mode").and_then(serde_json::Value::as_str),
        Some("live")
    );
    assert_eq!(
        value.get("created").and_then(serde_json::Value::as_i64),
        Some(1),
        "one tag for the shared workspace version: {text}"
    );
    let remote = fx.run_git(&["ls-remote", "--tags", "origin"])?;
    assert!(
        remote.contains("refs/tags/v0.4.1"),
        "the Blood tag reached the remote: {remote}"
    );
    Ok(())
}
