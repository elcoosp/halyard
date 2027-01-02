//! CLI `check --gates` e2e (M12 step 1, ADR-0068): the `[[policy]]`
//! release gates as code — the four gate kinds evaluated against a
//! real pending plan, the fail-closed selector, the exit code and the
//! three report formats.

use std::process::Command;

use halyard_test_support::{CommitSpec, GitFixture};

type BoxError = Box<dyn std::error::Error>;

fn fixture_dir(label: &str) -> Result<std::path::PathBuf, BoxError> {
    let dir = std::env::temp_dir().join(format!(
        "halyard-cli-policy-gates-{label}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

/// One crate at `1.0.0` tagged `v1.0.0` — releases after the tag are
/// pending. `halyard.toml` is committed before the tag so the config
/// itself is never pending.
fn build_workspace(label: &str, config: &str) -> Result<GitFixture, BoxError> {
    let dir = fixture_dir(label)?;
    let mut fx = GitFixture::init_in(&dir)?;
    fx.write("halyard.toml", config)?;
    fx.commit_with(&CommitSpec::files(
        vec![
            (
                "Cargo.toml".to_owned(),
                "[package]\nname = \"solo\"\nversion = \"1.0.0\"\nedition = \"2021\"\n".to_owned(),
            ),
            (
                "src/lib.rs".to_owned(),
                "pub const C: usize = 1;\n".to_owned(),
            ),
        ],
        "chore: scaffold the crate",
    ))?;
    fx.tag_annotated("v1.0.0", "solo v1.0.0")?;
    Ok(fx)
}

fn halyard(root: &std::path::Path, args: &[&str]) -> Result<(u8, String), BoxError> {
    let out = Command::new(env!("CARGO_BIN_EXE_halyard"))
        .arg("-C")
        .arg(root)
        .args(args)
        .env("NO_COLOR", "1")
        .env_remove("GITHUB_HEAD_REF")
        .output()?;
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let code = u8::try_from(out.status.code().unwrap_or_default()).unwrap_or_default();
    Ok((code, text))
}

/// A `feat` commit on the tagged crate: one pending minor release.
fn pending_feat(fx: &mut GitFixture) -> Result<(), BoxError> {
    fx.commit_with(&CommitSpec::files(
        vec![(
            "src/lib.rs".to_owned(),
            "pub const C: usize = 2;\n".to_owned(),
        )],
        "feat: grow the surface",
    ))?;
    Ok(())
}

#[test]
fn a_freeze_window_covering_now_fails_while_a_pending_release_exists() -> Result<(), BoxError> {
    let mut fx = build_workspace(
        "freeze-active",
        "[[policy]]\nid = \"code-freeze\"\nkind = \"freeze\"\nstart = \"2020-01-01T00:00:00Z\"\nend = \"2999-01-01T00:00:00Z\"\n",
    )?;
    pending_feat(&mut fx)?;
    let (code, text) = halyard(fx.root(), &["check", "--gates", "--format", "json"])?;
    assert_eq!(code, 1, "a failed gate exits 1: {text}");
    assert!(
        text.contains("\"schema\": \"halyard-policy/v1\""),
        "the report carries its schema: {text}"
    );
    assert!(
        text.contains("\"passed\": false"),
        "the aggregate verdict is false: {text}"
    );
    assert!(
        text.contains("\"kind\": \"freeze\""),
        "the gate kind rides: {text}"
    );
    assert!(
        text.contains("\"solo\""),
        "the blocked release is the subject: {text}"
    );
    Ok(())
}

#[test]
fn a_freeze_window_outside_now_passes() -> Result<(), BoxError> {
    let mut fx = build_workspace(
        "freeze-past",
        "[[policy]]\nid = \"old-freeze\"\nkind = \"freeze\"\nstart = \"2020-01-01T00:00:00Z\"\nend = \"2020-01-15T00:00:00Z\"\n",
    )?;
    pending_feat(&mut fx)?;
    let (code, text) = halyard(fx.root(), &["check", "--gates"])?;
    assert_eq!(code, 0, "an inactive window passes: {text}");
    assert!(
        text.contains("pass freeze `old-freeze`"),
        "the human row names the gate and its verdict: {text}"
    );
    Ok(())
}

#[test]
fn a_hold_gate_fails_a_pending_release_and_passes_without_one() -> Result<(), BoxError> {
    let mut fx = build_workspace(
        "hold",
        "[[policy]]\nid = \"pinned\"\nkind = \"hold\"\npackages = [\"solo\"]\n",
    )?;
    let (code, text) = halyard(fx.root(), &["check", "--gates"])?;
    assert_eq!(code, 0, "nothing pending: the hold gate passes: {text}");
    pending_feat(&mut fx)?;
    let (code, text) = halyard(fx.root(), &["check", "--gates", "--format", "json"])?;
    assert_eq!(code, 1, "a held package refusing to release fails: {text}");
    assert!(
        text.contains("\"id\": \"pinned\""),
        "the failing gate is named: {text}"
    );
    assert!(
        text.contains("\"kind\": \"hold\""),
        "the kind is named: {text}"
    );
    Ok(())
}

#[test]
fn a_min_bump_gate_fails_a_patch_when_minor_is_the_floor() -> Result<(), BoxError> {
    let mut fx = build_workspace(
        "min-bump",
        "[[policy]]\nid = \"core-minor\"\nkind = \"min-bump\"\npackages = [\"solo\"]\nmin = \"major\"\n",
    )?;
    pending_feat(&mut fx)?;
    let (code, text) = halyard(fx.root(), &["check", "--gates", "--format", "json"])?;
    assert_eq!(code, 1, "minor under a major floor fails: {text}");
    assert!(
        text.contains("\"detail\": \"1 release(s) below major: solo\""),
        "the failing release is named in the detail: {text}"
    );
    Ok(())
}

#[test]
fn a_max_bump_gate_fails_a_minor_when_patch_is_the_ceiling() -> Result<(), BoxError> {
    let mut fx = build_workspace(
        "max-bump",
        "[[policy]]\nid = \"sdk-ceiling\"\nkind = \"max-bump\"\npackages = [\"solo\"]\nmax = \"patch\"\n",
    )?;
    pending_feat(&mut fx)?;
    let (code, text) = halyard(fx.root(), &["check", "--gates", "--format", "gha"])?;
    assert_eq!(code, 1, "minor over a patch ceiling fails: {text}");
    assert!(
        text.contains("## halyard check (policy gates)"),
        "the gha summary renders: {text}"
    );
    assert!(
        text.contains("::error title=policy gate sdk-ceiling::"),
        "the failed gate annotates the job: {text}"
    );
    Ok(())
}

#[test]
fn an_unmatched_selector_fails_closed() -> Result<(), BoxError> {
    let mut fx = build_workspace(
        "unmatched",
        "[[policy]]\nid = \"ghost\"\nkind = \"hold\"\npackages = [\"no-such-package\"]\n",
    )?;
    pending_feat(&mut fx)?;
    let (code, text) = halyard(fx.root(), &["check", "--gates", "--format", "json"])?;
    assert_eq!(
        code, 1,
        "a selector matching nothing fails the gate: {text}"
    );
    assert!(
        text.contains("\"passed\": false"),
        "the verdict is a failure: {text}"
    );
    assert!(
        text.contains("no-such-package"),
        "the unmatched pattern is named: {text}"
    );
    Ok(())
}

#[test]
fn no_configured_gates_is_a_refusal_not_a_pass() -> Result<(), BoxError> {
    let fx = build_workspace("no-gates", "")?;
    let (code, text) = halyard(fx.root(), &["--format", "json", "check", "--gates"])?;
    assert_eq!(code, 1, "an empty policy cannot pass: {text}");
    let value: serde_json::Value = serde_json::from_str(text.trim())?;
    assert_eq!(
        value
            .get("error")
            .and_then(|error| error.get("code"))
            .and_then(serde_json::Value::as_str),
        Some("E-CLI-GATES"),
        "the refusal carries its stable code: {text}"
    );
    assert!(
        text.contains("fail-closed"),
        "the refusal explains the fail-closed rule: {text}"
    );
    Ok(())
}

#[test]
fn a_star_selector_holds_a_scoped_npm_package() -> Result<(), BoxError> {
    let dir = fixture_dir("scoped-star")?;
    let mut fx = GitFixture::init_in(&dir)?;
    fx.write(
        "halyard.toml",
        "[[policy]]\nid = \"freeze-everything\"\nkind = \"hold\"\npackages = [\"*\"]\n",
    )?;
    fx.commit_with(&CommitSpec::files(
        vec![
            (
                "package.json".to_owned(),
                "{ \"name\": \"root\", \"private\": true, \"workspaces\": [\"pkgs/*\"] }\n"
                    .to_owned(),
            ),
            (
                "pkgs/alpha/package.json".to_owned(),
                "{ \"name\": \"@scope/alpha\", \"version\": \"1.0.0\" }\n".to_owned(),
            ),
            (
                "pkgs/alpha/index.js".to_owned(),
                "export const a = 1;\n".to_owned(),
            ),
        ],
        "chore: scaffold the scoped package",
    ))?;
    fx.tag_annotated("v1.0.0", "release")?;
    fx.commit_with(&CommitSpec::files(
        vec![(
            "pkgs/alpha/index.js".to_owned(),
            "export const a = 2;\n".to_owned(),
        )],
        "feat: grow the scoped package",
    ))?;
    let (code, text) = halyard(fx.root(), &["check", "--gates", "--format", "json"])?;
    assert_eq!(
        code, 1,
        "`*` matches a scoped npm name, so the hold gate blocks it: {text}"
    );
    assert!(
        text.contains("@scope/alpha"),
        "the scoped package is the subject: {text}"
    );
    Ok(())
}

#[test]
fn gates_conflict_with_exit_code() -> Result<(), BoxError> {
    let mut fx = build_workspace(
        "gates-exit-code",
        "[[policy]]\nid = \"pinned\"\nkind = \"hold\"\npackages = [\"solo\"]\n",
    )?;
    pending_feat(&mut fx)?;
    let (code, text) = halyard(fx.root(), &["check", "--gates", "--exit-code"])?;
    assert_ne!(code, 0, "the conflicting flags are refused: {text}");
    assert!(
        text.contains("--exit-code") && text.contains("--gates"),
        "the clap conflict names both flags: {text}"
    );
    Ok(())
}

#[test]
fn a_cel_gate_evaluates_over_the_pending_plan() -> Result<(), BoxError> {
    let mut fx = build_workspace(
        "cel",
        "[[policy]]\nid = \"needs-minor\"\nkind = \"cel\"\nexpr = 'releases.exists(r, r.bump == \"minor\")'\n",
    )?;
    pending_feat(&mut fx)?;
    let (code, text) = halyard(fx.root(), &["check", "--gates"])?;
    assert_eq!(code, 0, "a pending minor satisfies the expression: {text}");
    assert!(
        text.contains("pass cel `needs-minor`"),
        "the human row names the cel gate: {text}"
    );

    let mut fx = build_workspace(
        "cel-fail",
        "[[policy]]\nid = \"needs-major\"\nkind = \"cel\"\nexpr = 'releases.exists(r, r.bump == \"major\")'\n",
    )?;
    pending_feat(&mut fx)?;
    let (code, text) = halyard(fx.root(), &["check", "--gates", "--format", "json"])?;
    assert_eq!(
        code, 1,
        "a pending minor fails the major expression: {text}"
    );
    assert!(
        text.contains("\"kind\": \"cel\""),
        "the kind rides the report: {text}"
    );
    Ok(())
}

/// A tagged crate with a CODEOWNERS document committed before the tag
/// (`None` = no document at all).
fn build_owned_workspace(
    label: &str,
    config: &str,
    codeowners: Option<&str>,
) -> Result<GitFixture, BoxError> {
    let dir = fixture_dir(label)?;
    let mut fx = GitFixture::init_in(&dir)?;
    fx.write("halyard.toml", config)?;
    let mut files = vec![
        (
            "Cargo.toml".to_owned(),
            "[package]\nname = \"solo\"\nversion = \"1.0.0\"\nedition = \"2021\"\n".to_owned(),
        ),
        (
            "src/lib.rs".to_owned(),
            "pub const C: usize = 1;\n".to_owned(),
        ),
    ];
    if let Some(document) = codeowners {
        files.push((".github/CODEOWNERS".to_owned(), document.to_owned()));
    }
    fx.commit_with(&CommitSpec::files(files, "chore: scaffold the crate"))?;
    fx.tag_annotated("v1.0.0", "solo v1.0.0")?;
    Ok(fx)
}

#[test]
fn a_codeowners_gate_passes_when_the_manifest_is_owned() -> Result<(), BoxError> {
    let mut fx = build_owned_workspace(
        "codeowners-owned",
        "[[policy]]\nid = \"owners\"\nkind = \"codeowners\"\npackages = [\"solo\"]\n",
        Some("*.toml @root-team\n"),
    )?;
    pending_feat(&mut fx)?;
    let (code, text) = halyard(fx.root(), &["check", "--gates"])?;
    assert_eq!(code, 0, "an owned manifest passes the gate: {text}");
    assert!(
        text.contains("pass codeowners `owners`"),
        "the human row names the codeowners gate: {text}"
    );
    Ok(())
}

#[test]
fn a_codeowners_gate_fails_an_unowned_manifest() -> Result<(), BoxError> {
    let mut fx = build_owned_workspace(
        "codeowners-unowned",
        "[[policy]]\nid = \"owners\"\nkind = \"codeowners\"\npackages = [\"solo\"]\n",
        Some("/docs/ @docs-team\n"),
    )?;
    pending_feat(&mut fx)?;
    let (code, text) = halyard(fx.root(), &["check", "--gates", "--format", "json"])?;
    assert_eq!(code, 1, "an unowned manifest fails the gate: {text}");
    assert!(
        text.contains("\"kind\": \"codeowners\""),
        "the kind rides the report: {text}"
    );
    assert!(
        text.contains("no CODEOWNER"),
        "the detail names the uncovered path: {text}"
    );
    Ok(())
}

#[test]
fn a_codeowners_gate_without_a_document_fails_closed() -> Result<(), BoxError> {
    let mut fx = build_owned_workspace(
        "codeowners-missing",
        "[[policy]]\nid = \"owners\"\nkind = \"codeowners\"\npackages = [\"solo\"]\n",
        None,
    )?;
    pending_feat(&mut fx)?;
    let (code, text) = halyard(fx.root(), &["check", "--gates"])?;
    assert_eq!(
        code, 1,
        "no CODEOWNERS document: the gate fails closed: {text}"
    );
    assert!(
        text.contains("no CODEOWNERS document"),
        "the detail says what is missing: {text}"
    );
    Ok(())
}

#[test]
fn a_codeowners_gate_reads_the_named_file() -> Result<(), BoxError> {
    let mut fx = build_owned_workspace(
        "codeowners-named",
        "[[policy]]\nid = \"owners\"\nkind = \"codeowners\"\npackages = [\"solo\"]\nfile = \"OWNERS\"\n",
        None,
    )?;
    fx.write("OWNERS", "Cargo.toml @root-team\n")?;
    fx.stage_all()?;
    fx.commit("chore: configure the owners")?;
    pending_feat(&mut fx)?;
    let (code, text) = halyard(fx.root(), &["check", "--gates", "--format", "json"])?;
    assert_eq!(
        code, 0,
        "the named CODEOWNERS path is read (the manifest is listed there): {text}"
    );
    Ok(())
}

#[test]
fn the_codeowners_lookup_prefers_the_github_path() -> Result<(), BoxError> {
    let mut fx = build_owned_workspace(
        "codeowners-lookup",
        "[[policy]]\nid = \"owners\"\nkind = \"codeowners\"\npackages = [\"solo\"]\n",
        Some("/docs/ @docs-team\n"),
    )?;
    // A root document that WOULD own the manifest: `.github/CODEOWNERS`
    // is read first, so the gate must still fail on the unowned path.
    fx.write("CODEOWNERS", "* @root-team\n")?;
    fx.stage_all()?;
    fx.commit("chore: add a root CODEOWNERS")?;
    pending_feat(&mut fx)?;
    let (code, text) = halyard(fx.root(), &["check", "--gates", "--format", "json"])?;
    assert_eq!(
        code, 1,
        "the .github/CODEOWNERS document wins over the root one: {text}"
    );
    assert!(
        text.contains("no CODEOWNER"),
        "the manifest is unowned under the document read first: {text}"
    );
    Ok(())
}

/// Writes a `halyard-checks/v1` report into the fixture and returns its
/// path (the file is not part of any package: it sits in the fixture
/// dir, outside the crate's manifest walk).
fn write_checks_report(
    fx: &GitFixture,
    name: &str,
    checks: &[(&str, &str)],
) -> Result<std::path::PathBuf, BoxError> {
    let rows: Vec<String> = checks
        .iter()
        .map(|(check, conclusion)| {
            format!("{{\"name\":\"{check}\",\"conclusion\":\"{conclusion}\"}}")
        })
        .collect();
    let body = format!(
        "{{\"schema\":\"halyard-checks/v1\",\"checks\":[{}]}}\n",
        rows.join(",")
    );
    let path = fixture_dir(name)?.join("checks.json");
    std::fs::write(&path, body)?;
    let _ = fx;
    Ok(path)
}

#[test]
fn a_required_checks_gate_passes_when_every_check_succeeded() -> Result<(), BoxError> {
    let mut fx = build_workspace(
        "checks-pass",
        "[[policy]]\nid = \"ci\"\nkind = \"required-checks\"\nchecks = [\"test\", \"clippy\"]\n",
    )?;
    pending_feat(&mut fx)?;
    let report = write_checks_report(
        &fx,
        "checks-pass-report",
        &[("test", "success"), ("clippy", "success")],
    )?;
    let (code, text) = halyard(
        fx.root(),
        &[
            "check",
            "--gates",
            "--checks-file",
            report.to_str().unwrap_or_default(),
            "--format",
            "json",
        ],
    )?;
    assert_eq!(code, 0, "every required check succeeded: {text}");
    assert!(
        text.contains("\"kind\": \"required-checks\""),
        "the kind rides the report: {text}"
    );
    Ok(())
}

#[test]
fn a_required_checks_gate_fails_on_a_failed_or_missing_check() -> Result<(), BoxError> {
    let mut fx = build_workspace(
        "checks-fail",
        "[[policy]]\nid = \"ci\"\nkind = \"required-checks\"\nchecks = [\"test\", \"clippy\"]\n",
    )?;
    pending_feat(&mut fx)?;
    let report = write_checks_report(&fx, "checks-fail-report", &[("test", "failure")])?;
    let (code, text) = halyard(
        fx.root(),
        &[
            "check",
            "--gates",
            "--checks-file",
            report.to_str().unwrap_or_default(),
        ],
    )?;
    assert_eq!(code, 1, "a failed / missing check fails the gate: {text}");
    assert!(
        text.contains("did not succeed"),
        "the detail names the failures: {text}"
    );
    Ok(())
}

#[test]
fn a_required_checks_gate_without_a_report_fails_closed() -> Result<(), BoxError> {
    let mut fx = build_workspace(
        "checks-none",
        "[[policy]]\nid = \"ci\"\nkind = \"required-checks\"\nchecks = [\"test\"]\n",
    )?;
    pending_feat(&mut fx)?;
    let (code, text) = halyard(fx.root(), &["check", "--gates"])?;
    assert_eq!(code, 1, "no checks report: the gate fails closed: {text}");
    assert!(
        text.contains("--checks-file"),
        "the detail names the missing input: {text}"
    );
    Ok(())
}

#[test]
fn an_unreadable_checks_file_is_an_e_cli_gates_refusal() -> Result<(), BoxError> {
    let mut fx = build_workspace(
        "checks-unreadable",
        "[[policy]]\nid = \"ci\"\nkind = \"required-checks\"\nchecks = [\"test\"]\n",
    )?;
    pending_feat(&mut fx)?;
    let (code, text) = halyard(
        fx.root(),
        &[
            "--format",
            "json",
            "check",
            "--gates",
            "--checks-file",
            "/nonexistent/halyard-checks.json",
        ],
    )?;
    assert_eq!(code, 1, "an unreadable report refuses: {text}");
    let value: serde_json::Value = serde_json::from_str(text.trim())?;
    assert_eq!(
        value
            .get("error")
            .and_then(|error| error.get("code"))
            .and_then(serde_json::Value::as_str),
        Some("E-CLI-GATES"),
        "the refusal carries its stable code: {text}"
    );
    Ok(())
}

#[test]
fn a_vuln_scan_gate_fails_on_a_hit_and_closes_without_data() -> Result<(), BoxError> {
    let mut fx = build_workspace(
        "vuln-scan",
        "[[policy]]\nid = \"scan\"\nkind = \"vuln-scan\"\npackages = [\"solo\"]\n",
    )?;
    pending_feat(&mut fx)?;
    let report = write_advisory_export(&fx, "vuln-scan-hits", "solo", "1.0.0")?;
    let (code, text) = halyard(
        fx.root(),
        &[
            "check",
            "--gates",
            "--advisories-file",
            report.to_str().unwrap_or_default(),
            "--format",
            "json",
        ],
    )?;
    assert_eq!(
        code, 1,
        "an advisory covering the target fails the gate: {text}"
    );
    assert!(
        text.contains("RUSTSEC-2026-0001"),
        "the advisory id is named: {text}"
    );
    let clean = write_advisory_export(&fx, "vuln-scan-clean", "other", "0.1.0")?;
    let (code, text) = halyard(
        fx.root(),
        &[
            "check",
            "--gates",
            "--advisories-file",
            clean.to_str().unwrap_or_default(),
        ],
    )?;
    assert_eq!(
        code, 0,
        "an advisory for another package does not fire: {text}"
    );
    let (code, text) = halyard(fx.root(), &["check", "--gates"])?;
    assert_eq!(code, 1, "no advisory data fails closed: {text}");
    assert!(
        text.contains("--advisories-file"),
        "the detail names the missing input: {text}"
    );
    Ok(())
}

/// Writes a `halyard-advisories/v1` export with one advisory covering
/// `package` `>=0.0.0, <9.0.0` (a wide range that hits a 1.0.0 target).
fn write_advisory_export(
    fx: &GitFixture,
    name: &str,
    package: &str,
    _version: &str,
) -> Result<std::path::PathBuf, BoxError> {
    let body = format!(
        "{{\"schema\":\"halyard-advisories/v1\",\"advisories\":[{{\"id\":\"RUSTSEC-2026-0001\",\
         \"package\":\"{package}\",\"affected\":[\">=0.0.0, <9.0.0\"],\"severity\":\"high\"}}]}}\n"
    );
    let path = fixture_dir(name)?.join("advisories.json");
    std::fs::write(&path, body)?;
    let _ = fx;
    Ok(path)
}
