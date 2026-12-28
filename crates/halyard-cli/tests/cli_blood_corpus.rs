//! Corpus dry-runs against real Blood repositories (ADR-0064): every
//! local Blood repository plans deterministically through the CLI, and
//! the planned `from` version equals the repository's latest `vX.Y.Z`
//! tag.
//!
//! The corpus roots come from `HALYARD_BLOOD_CORPUS` (colon-separated
//! directories) or default to `$HOME/Documents/repos`. Missing
//! repositories skip the check (the test is a no-op on a machine
//! without the Blood checkout).

use std::path::{Path, PathBuf};
use std::process::Command;

type BoxError = Box<dyn std::error::Error>;

const REPOS: &[&str] = &[
    "coag",
    "glotte",
    "clot",
    "thrombin",
    "trabecule",
    "aorte",
    "camarilla",
    "bjv",
    "fibrine",
    "cicatrix",
    "bsx",
];

fn corpus_roots() -> Vec<PathBuf> {
    if let Ok(value) = std::env::var("HALYARD_BLOOD_CORPUS") {
        return value
            .split(':')
            .filter(|part| !part.is_empty())
            .map(PathBuf::from)
            .collect();
    }
    match std::env::var("HOME") {
        Ok(home) => vec![Path::new(&home).join("Documents").join("repos")],
        Err(_) => Vec::new(),
    }
}

fn halyard(root: &Path, args: &[&str]) -> Result<std::process::Output, BoxError> {
    Ok(Command::new(env!("CARGO_BIN_EXE_halyard"))
        .arg("-C")
        .arg(root)
        .args(args)
        .env("NO_COLOR", "1")
        .output()?)
}

fn latest_tag(root: &Path) -> Option<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["tag", "--sort=-v:refname"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    text.lines()
        .map(str::trim)
        .find(|line| line.starts_with('v') && line.len() > 1)
        .map(ToOwned::to_owned)
}

#[test]
fn real_blood_repositories_plan_deterministically_from_their_tags() -> Result<(), BoxError> {
    let mut checked = 0usize;
    for root in corpus_roots() {
        for repo in REPOS {
            let dir = root.join(repo);
            if !dir.join("package.blood").exists() && !dir.join("workspace.blood").exists() {
                continue;
            }
            let out = halyard(&dir, &["plan", "--format", "json"])?;
            let text = format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            assert!(
                out.status.success(),
                "{repo} plans through the blood adapter: {text}"
            );
            let again = halyard(&dir, &["plan", "--format", "json"])?;
            assert_eq!(
                out.stdout, again.stdout,
                "{repo}: the plan is byte-identical across runs (I3)"
            );
            let value: serde_json::Value = serde_json::from_str(
                text.trim_start_matches(char::is_whitespace)
                    .trim_start_matches(|c: char| c != '{'),
            )
            .map_err(|e| format!("{repo}: the report is JSON: {e}\n{text}"))?;
            let releases = value
                .get("releases")
                .and_then(serde_json::Value::as_array)
                .ok_or_else(|| format!("{repo}: releases is an array"))?;
            if let Some(tag) = latest_tag(&dir) {
                let expected = tag.trim_start_matches('v');
                for row in releases {
                    assert_eq!(
                        row.get("ecosystem").and_then(serde_json::Value::as_str),
                        Some("blood"),
                        "{repo}: every row is a blood row"
                    );
                    assert_eq!(
                        row.get("from").and_then(serde_json::Value::as_str),
                        Some(expected),
                        "{repo}: the from version is the latest repository tag ({tag})"
                    );
                    let to = row
                        .get("to")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_default();
                    assert_eq!(
                        row.get("tag").and_then(serde_json::Value::as_str),
                        Some(format!("v{to}").as_str()),
                        "{repo}: the tag is the repository-level v{{version}}"
                    );
                    assert!(row.get("publish").is_none(), "{repo}: no publish decision");
                }
            }
            checked += 1;
        }
    }
    if checked == 0 {
        eprintln!("no local Blood repositories found; corpus check skipped");
    }
    Ok(())
}
