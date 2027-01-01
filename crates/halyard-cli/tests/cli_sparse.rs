//! CLI sparse-checkout awareness (M10 scale, ADR-0065): a sparse cone
//! that hides committed package manifests must never read as "these
//! packages do not exist".
//!
//! Pins the honest behaviour:
//!
//! * a sparse checkout hiding a committed manifest refuses the pipeline
//!   (`E-DISC-SPARSE`), naming the hidden paths — a glob-member
//!   workspace (`members = ["crates/*"]`) would otherwise silently
//!   shrink;
//! * a sparse cone covering every manifest is complete and plans
//!   normally;
//! * `doctor` reports the sparse-checkout posture.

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

/// A three-crate glob-member workspace (`members = ["crates/*"]`) with
/// one pending patch in `crates/a`.
fn three_crate_fixture(label: &str) -> Result<GitFixture, BoxError> {
    let mut fx = GitFixture::new(label)?;
    let scaffold = vec![
        (
            "Cargo.toml".to_owned(),
            "[workspace]\nresolver = \"2\"\nmembers = [\"crates/*\"]\n".to_owned(),
        ),
        (
            "crates/a/Cargo.toml".to_owned(),
            "[package]\nname = \"a\"\nversion = \"0.1.0\"\nedition = \"2021\"\n".to_owned(),
        ),
        (
            "crates/a/src/lib.rs".to_owned(),
            "pub const A: usize = 1;\n".to_owned(),
        ),
        (
            "crates/b/Cargo.toml".to_owned(),
            "[package]\nname = \"b\"\nversion = \"0.1.0\"\nedition = \"2021\"\n".to_owned(),
        ),
        (
            "crates/b/src/lib.rs".to_owned(),
            "pub const B: usize = 1;\n".to_owned(),
        ),
        (
            "crates/c/Cargo.toml".to_owned(),
            "[package]\nname = \"c\"\nversion = \"0.1.0\"\nedition = \"2021\"\n".to_owned(),
        ),
        (
            "crates/c/src/lib.rs".to_owned(),
            "pub const C: usize = 1;\n".to_owned(),
        ),
    ];
    fx.commit_with(&CommitSpec::files(scaffold, "feat: scaffold workspace"))?;
    fx.write("crates/a/src/lib.rs", "pub const A: usize = 2;\n")?;
    fx.stage_all()?;
    fx.commit("fix(a): patch")?;
    Ok(fx)
}

#[test]
fn plan_refuses_a_sparse_checkout_that_hides_package_manifests() -> Result<(), BoxError> {
    let fx = three_crate_fixture("cli-sparse-hidden")?;
    fx.run_git(&["sparse-checkout", "set", "crates/a"])?;
    assert!(
        !fx.root().join("crates/b/Cargo.toml").exists(),
        "the sparse cone really removed the sibling packages from the working tree"
    );
    let (ok, text) = halyard(fx.root(), &["plan"])?;
    assert!(!ok, "a workspace-shrinking sparse slice refuses: {text}");
    assert!(
        text.contains("E-DISC-SPARSE"),
        "the refusal carries the stable code: {text}"
    );
    assert!(
        text.contains("crates/b/Cargo.toml") && text.contains("crates/c/Cargo.toml"),
        "the refusal names the hidden committed manifests: {text}"
    );
    assert!(
        text.contains("git sparse-checkout add"),
        "the refusal names the fix: {text}"
    );
    Ok(())
}

#[test]
fn a_sparse_cone_covering_every_package_plans_normally() -> Result<(), BoxError> {
    let fx = three_crate_fixture("cli-sparse-complete")?;
    fx.run_git(&["sparse-checkout", "set", "crates"])?;
    let (ok, text) = halyard(fx.root(), &["plan"])?;
    assert!(
        ok,
        "a sparse checkout whose cone covers every committed manifest is complete: {text}"
    );
    assert!(
        text.contains("a-v0.1.1") && text.contains("c-v0.1.1"),
        "every package in the cone-covered workspace releases: {text}"
    );
    Ok(())
}

#[test]
fn doctor_reports_the_sparse_checkout_posture() -> Result<(), BoxError> {
    let fx = three_crate_fixture("cli-sparse-doctor")?;
    let (ok, text) = halyard(fx.root(), &["doctor"])?;
    assert!(ok, "doctor runs on a full checkout: {text}");
    assert!(
        text.contains("sparse-checkout") && text.contains("full working tree"),
        "doctor names the full-tree posture: {text}"
    );
    fx.run_git(&["sparse-checkout", "set", "crates/a"])?;
    let (ok, text) = halyard(fx.root(), &["doctor"])?;
    assert!(ok, "doctor still reports on a sparse checkout: {text}");
    assert!(
        text.contains("sparse checkout hides 2"),
        "doctor names the hidden-manifest count: {text}"
    );
    assert!(
        text.contains("E-DISC-SPARSE"),
        "doctor points at the refusal code: {text}"
    );
    Ok(())
}

/// A two-crate explicitly-listed workspace (`members = ["crates/a",
/// "crates/b"]`) so a sparse cone hiding `b` hits the explicit-member
/// path where the old E-DISC-GLOB would have masked the sparse fact.
fn explicit_member_fixture(label: &str) -> Result<GitFixture, BoxError> {
    let mut fx = GitFixture::new(label)?;
    let scaffold = vec![
        (
            "Cargo.toml".to_owned(),
            "[workspace]\nresolver = \"2\"\nmembers = [\"crates/a\", \"crates/b\"]\n".to_owned(),
        ),
        (
            "crates/a/Cargo.toml".to_owned(),
            "[package]\nname = \"a\"\nversion = \"0.1.0\"\nedition = \"2021\"\n".to_owned(),
        ),
        (
            "crates/a/src/lib.rs".to_owned(),
            "pub const A: usize = 1;\n".to_owned(),
        ),
        (
            "crates/b/Cargo.toml".to_owned(),
            "[package]\nname = \"b\"\nversion = \"0.1.0\"\nedition = \"2021\"\n".to_owned(),
        ),
        (
            "crates/b/src/lib.rs".to_owned(),
            "pub const B: usize = 1;\n".to_owned(),
        ),
    ];
    fx.commit_with(&CommitSpec::files(scaffold, "feat: scaffold workspace"))?;
    Ok(fx)
}

#[test]
fn an_explicit_member_hidden_by_sparse_checkout_reports_the_sparse_refusal() -> Result<(), BoxError>
{
    let fx = explicit_member_fixture("cli-sparse-explicit")?;
    fx.run_git(&["sparse-checkout", "set", "crates/a"])?;
    let (ok, text) = halyard(fx.root(), &["plan"])?;
    assert!(!ok, "a hidden explicit member refuses: {text}");
    assert!(
        text.contains("E-DISC-SPARSE") && text.contains("crates/b/Cargo.toml"),
        "the guard runs before discovery so the sparse fact wins over E-DISC-GLOB: {text}"
    );
    Ok(())
}

#[test]
fn init_refuses_a_sparse_checkout_that_hides_package_manifests() -> Result<(), BoxError> {
    let fx = three_crate_fixture("cli-sparse-init")?;
    fx.run_git(&["sparse-checkout", "set", "crates/a"])?;
    let (ok, text) = halyard(fx.root(), &["init"])?;
    assert!(
        !ok,
        "init does not persist a sliced workspace shape: {text}"
    );
    assert!(
        text.contains("E-DISC-SPARSE"),
        "init refuses with the sparse code: {text}"
    );
    assert!(
        !fx.root().join("halyard.toml").exists(),
        "no scaffold is written from a shrunken survey"
    );
    Ok(())
}

#[test]
fn fetch_refuses_a_sparse_checkout_that_hides_package_manifests() -> Result<(), BoxError> {
    let fx = three_crate_fixture("cli-sparse-fetch")?;
    fx.run_git(&["sparse-checkout", "set", "crates/a"])?;
    let (ok, text) = halyard(fx.root(), &["fetch"])?;
    assert!(
        !ok,
        "fetch does not select tags over a sliced workspace: {text}"
    );
    assert!(
        text.contains("E-DISC-SPARSE"),
        "fetch refuses with the sparse code: {text}"
    );
    Ok(())
}
