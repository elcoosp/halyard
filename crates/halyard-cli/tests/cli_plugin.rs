//! CLI e2e over the M9 plugin host seam (ADR-0075): `halyard plugin
//! check <PATH>` loads one component, applies the capability sandbox and
//! prints the descriptor it declares — human or `--format json`. A
//! refusal exits non-zero carrying the host's own `E-PLUGIN-*` code.

use std::process::Command;

type BoxError = Box<dyn std::error::Error>;

const CONFORMANCE: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../halyard-plugin-host/tests/fixtures/conformance.wat"
));
const IMPORTS: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../halyard-plugin-host/tests/fixtures/imports.wat"
));
const LOOP: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../halyard-plugin-host/tests/fixtures/loop.wat"
));

fn fixture_dir(label: &str) -> Result<std::path::PathBuf, BoxError> {
    let dir =
        std::env::temp_dir().join(format!("halyard-cli-plugin-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

fn halyard(args: &[&str]) -> Result<(bool, String), BoxError> {
    let out = Command::new(env!("CARGO_BIN_EXE_halyard"))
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

#[test]
fn plugin_check_prints_the_descriptor() -> Result<(), BoxError> {
    let dir = fixture_dir("ok")?;
    let path = dir.join("conformance.wat");
    std::fs::write(&path, CONFORMANCE)?;
    let (ok, text) = halyard(&["plugin", "check", path.to_str().unwrap_or_default()])?;
    assert!(ok, "{text}");
    assert!(
        text.contains("plugin conformance 0.4.2 (halyard:plugin 0.1.0)"),
        "{text}"
    );
    assert!(text.contains("kinds: adapter"), "{text}");
    Ok(())
}

#[test]
fn plugin_check_json_is_the_descriptor_document() -> Result<(), BoxError> {
    let dir = fixture_dir("json")?;
    let path = dir.join("conformance.wat");
    std::fs::write(&path, CONFORMANCE)?;
    let (ok, text) = halyard(&[
        "--format",
        "json",
        "plugin",
        "check",
        path.to_str().unwrap_or_default(),
    ])?;
    assert!(ok, "{text}");
    let value: serde_json::Value = serde_json::from_str(text.trim())?;
    assert_eq!(
        value,
        serde_json::json!({
            "name": "conformance",
            "version": "0.4.2",
            "api_version": "0.1.0",
            "kinds": ["adapter"],
        }),
        "the JSON form is exactly the descriptor document: {text}"
    );
    Ok(())
}

#[test]
fn plugin_check_refuses_an_import() -> Result<(), BoxError> {
    let dir = fixture_dir("cap")?;
    let path = dir.join("imports.wat");
    std::fs::write(&path, IMPORTS)?;
    let (ok, text) = halyard(&[
        "--format",
        "json",
        "plugin",
        "check",
        path.to_str().unwrap_or_default(),
    ])?;
    assert!(!ok, "{text}");
    let value: serde_json::Value = serde_json::from_str(text.trim())?;
    assert_eq!(
        value
            .pointer("/error/code")
            .and_then(serde_json::Value::as_str),
        Some("E-PLUGIN-CAP"),
        "{text}"
    );
    assert!(text.contains("wasi:filesystem/types@0.2.0"), "{text}");
    Ok(())
}

#[test]
fn plugin_check_refuses_a_plugin_that_never_returns() -> Result<(), BoxError> {
    let dir = fixture_dir("fuel")?;
    let path = dir.join("loop.wat");
    std::fs::write(&path, LOOP)?;
    let (ok, text) = halyard(&[
        "--format",
        "json",
        "plugin",
        "check",
        path.to_str().unwrap_or_default(),
    ])?;
    assert!(!ok, "{text}");
    assert!(text.contains("E-PLUGIN-FUEL"), "{text}");
    Ok(())
}

#[test]
fn plugin_check_refuses_a_missing_file() -> Result<(), BoxError> {
    let dir = fixture_dir("missing")?;
    let path = dir.join("absent.wasm");
    let (ok, text) = halyard(&[
        "--format",
        "json",
        "plugin",
        "check",
        path.to_str().unwrap_or_default(),
    ])?;
    assert!(!ok, "{text}");
    assert!(text.contains("E-PLUGIN-READ"), "{text}");
    Ok(())
}
