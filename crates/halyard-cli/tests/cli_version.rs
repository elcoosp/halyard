//! CLI `--version` (§16.2): the shipped binary answers with the release
//! tag it was built for. The build script stamps `HALYARD_RELEASE_VERSION`
//! (the release workflow's `github.ref_name`) into `HALYARD_VERSION`; a
//! plain workspace build falls back to the crate version.

use std::process::Command;

type BoxError = Box<dyn std::error::Error>;

fn version_output(flag: &str) -> Result<String, BoxError> {
    let out = Command::new(env!("CARGO_BIN_EXE_halyard"))
        .arg(flag)
        .env("NO_COLOR", "1")
        .output()?;
    assert!(out.status.success(), "`halyard {flag}` exits 0");
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

#[test]
fn version_reports_the_stamped_release_version() -> Result<(), BoxError> {
    let expected = format!("halyard {}", env!("HALYARD_VERSION"));
    assert_eq!(version_output("--version")?, expected);
    assert_eq!(version_output("-V")?, expected);
    Ok(())
}
