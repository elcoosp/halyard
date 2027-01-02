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

/// The sha256 of a component's bytes, in the index's `sha256:<hex>`
/// spelling.
fn digest_of(bytes: &[u8]) -> String {
    // The library's own sha256 helper (its known-vector test pins the
    // algorithm); this test is about the CLI wiring, not the hash.
    format!("sha256:{}", halyard_plugin_host::index::sha256_hex(bytes))
}

fn index_document(digest: &str) -> String {
    format!(
        "{{\"schema\":\"halyard-plugins/v1\",\"plugins\":[{{\"name\":\"conformance\",\"version\":\"0.4.2\",\"api_version\":\"0.1.0\",\"kinds\":[\"adapter\"],\"digest\":\"{digest}\"}}]}}"
    )
}

#[test]
fn plugin_check_verifies_a_pinned_index() -> Result<(), BoxError> {
    let dir = fixture_dir("index-ok")?;
    let path = dir.join("conformance.wat");
    std::fs::write(&path, CONFORMANCE)?;
    let index = dir.join("index.json");
    std::fs::write(&index, index_document(&digest_of(CONFORMANCE.as_bytes())))?;
    let (ok, text) = halyard(&[
        "plugin",
        "check",
        path.to_str().unwrap_or_default(),
        "--index",
        index.to_str().unwrap_or_default(),
    ])?;
    assert!(ok, "{text}");
    assert!(
        text.contains(&format!(
            "index: pinned at {}",
            digest_of(CONFORMANCE.as_bytes())
        )),
        "{text}"
    );
    Ok(())
}

#[test]
fn plugin_check_refuses_a_tampered_component() -> Result<(), BoxError> {
    let dir = fixture_dir("index-digest")?;
    let path = dir.join("conformance.wat");
    std::fs::write(&path, CONFORMANCE)?;
    let index = dir.join("index.json");
    // The digest of other bytes than the component on disk.
    std::fs::write(&index, index_document(&digest_of(b"something else")))?;
    let (ok, text) = halyard(&[
        "--format",
        "json",
        "plugin",
        "check",
        path.to_str().unwrap_or_default(),
        "--index",
        index.to_str().unwrap_or_default(),
    ])?;
    assert!(!ok, "{text}");
    let value: serde_json::Value = serde_json::from_str(text.trim())?;
    assert_eq!(
        value
            .pointer("/error/code")
            .and_then(serde_json::Value::as_str),
        Some("E-PLUGIN-DIGEST"),
        "{text}"
    );
    Ok(())
}

#[test]
fn plugin_index_lists_the_document() -> Result<(), BoxError> {
    let dir = fixture_dir("index-list")?;
    let index = dir.join("index.json");
    let digest = digest_of(CONFORMANCE.as_bytes());
    std::fs::write(&index, index_document(&digest))?;
    let (ok, text) = halyard(&["plugin", "index", index.to_str().unwrap_or_default()])?;
    assert!(ok, "{text}");
    assert!(
        text.contains(&format!("conformance 0.4.2 [adapter] {digest}")),
        "{text}"
    );
    let (ok, text) = halyard(&[
        "--format",
        "json",
        "plugin",
        "index",
        index.to_str().unwrap_or_default(),
    ])?;
    assert!(ok, "{text}");
    let value: serde_json::Value = serde_json::from_str(text.trim())?;
    assert_eq!(
        value
            .pointer("/plugins/0/name")
            .and_then(serde_json::Value::as_str),
        Some("conformance"),
        "{text}"
    );
    Ok(())
}

#[test]
fn plugin_index_refuses_a_malformed_document() -> Result<(), BoxError> {
    let dir = fixture_dir("index-bad")?;
    let index = dir.join("index.json");
    std::fs::write(&index, r#"{"schema":"halyard-plugins/v1","plugins":[]}"#)?;
    let (ok, text) = halyard(&[
        "--format",
        "json",
        "plugin",
        "index",
        index.to_str().unwrap_or_default(),
    ])?;
    assert!(!ok, "{text}");
    let value: serde_json::Value = serde_json::from_str(text.trim())?;
    assert_eq!(
        value
            .pointer("/error/code")
            .and_then(serde_json::Value::as_str),
        Some("E-PLUGIN-INDEX"),
        "{text}"
    );
    Ok(())
}
