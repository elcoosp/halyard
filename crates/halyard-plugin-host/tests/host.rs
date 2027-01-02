//! The M9 plugin host conformance (ADR-0075): a component that satisfies
//! the `halyard:plugin` world is inspected and its descriptor validated;
//! a component that asks for a capability, breaks the contract, burns its
//! budget, or speaks another api version is refused with its own
//! `E-PLUGIN-*` code.

use halyard_plugin_host::CODE_API;
use halyard_plugin_host::CODE_CAP;
use halyard_plugin_host::CODE_CONTRACT;
use halyard_plugin_host::CODE_FUEL;
use halyard_plugin_host::CODE_LOAD;
use halyard_plugin_host::CODE_READ;
use halyard_plugin_host::PluginError;
use halyard_plugin_host::PluginHost;
use halyard_plugin_host::PluginKind;

type BoxError = Box<dyn std::error::Error>;

const CONFORMANCE: &str = include_str!("fixtures/conformance.wat");
const IMPORTS: &str = include_str!("fixtures/imports.wat");
const IMPORTS_OTHER: &str = include_str!("fixtures/imports-other.wat");
const LOOP: &str = include_str!("fixtures/loop.wat");
const START_LOOP: &str = include_str!("fixtures/start-loop.wat");
const MEMORY_DECL: &str = "(memory (export \"memory\") 1)";

fn host() -> Result<PluginHost, PluginError> {
    PluginHost::new()
}

#[test]
fn a_conformance_plugin_is_inspected() -> Result<(), BoxError> {
    let descriptor = host()?.inspect(CONFORMANCE.as_bytes())?;
    assert_eq!(descriptor.name, "conformance");
    assert_eq!(descriptor.version, "0.4.2");
    assert_eq!(descriptor.api_version, "0.1.0");
    assert_eq!(descriptor.kinds, vec![PluginKind::Adapter]);
    Ok(())
}

#[test]
fn a_plugin_that_asks_for_a_capability_is_refused() -> Result<(), BoxError> {
    let error = host()?.inspect(IMPORTS.as_bytes()).err();
    let error = error.ok_or("an importing component must be refused")?;
    assert_eq!(error.code(), CODE_CAP);
    assert!(
        error.message().contains("wasi:filesystem/types@0.2.0"),
        "the refusal names the import: {}",
        error.message()
    );
    Ok(())
}

#[test]
fn a_component_without_the_metadata_interface_is_refused() -> Result<(), BoxError> {
    let error = host()?
        .inspect(b"(component)")
        .err()
        .ok_or("an empty component is not a plugin")?;
    assert_eq!(error.code(), CODE_CONTRACT);
    Ok(())
}

#[test]
fn bytes_that_are_not_a_component_are_refused() -> Result<(), BoxError> {
    let error = host()?
        .inspect(b"not wasm at all")
        .err()
        .ok_or("garbage bytes must be refused")?;
    assert_eq!(error.code(), CODE_LOAD);
    Ok(())
}

#[test]
fn a_plugin_that_never_returns_is_stopped_at_the_fuel_budget() -> Result<(), BoxError> {
    let error = host()?
        .inspect(LOOP.as_bytes())
        .err()
        .ok_or("an endless loop must be stopped")?;
    assert_eq!(error.code(), CODE_FUEL);
    assert!(
        error.message().contains("fuel"),
        "the refusal names the fuel budget: {}",
        error.message()
    );
    Ok(())
}

#[test]
fn a_foreign_api_version_is_refused() -> Result<(), BoxError> {
    let foreign = CONFORMANCE.replace("\"0.1.0\"", "\"9.9.9\"");
    assert_ne!(foreign, CONFORMANCE);
    let error = host()?
        .inspect(foreign.as_bytes())
        .err()
        .ok_or("a foreign api version must be refused")?;
    assert_eq!(error.code(), CODE_API);
    assert!(error.message().contains("9.9.9"), "{}", error.message());
    Ok(())
}

#[test]
fn a_non_semver_plugin_version_is_refused() -> Result<(), BoxError> {
    let odd = CONFORMANCE.replace("\"0.4.2\"", "\"four\"");
    assert_ne!(odd, CONFORMANCE);
    let error = host()?
        .inspect(odd.as_bytes())
        .err()
        .ok_or("a non-semver version must be refused")?;
    assert_eq!(error.code(), CODE_CONTRACT);
    assert!(error.message().contains("four"), "{}", error.message());
    Ok(())
}

#[test]
fn a_blank_name_is_refused() -> Result<(), BoxError> {
    // Same byte length as "conformance" so the guest's return area
    // stays valid: eleven spaces.
    let blank = CONFORMANCE.replace("\"conformance\"", "\"           \"");
    assert_ne!(blank, CONFORMANCE);
    let error = host()?
        .inspect(blank.as_bytes())
        .err()
        .ok_or("a blank name must be refused")?;
    assert_eq!(error.code(), CODE_CONTRACT);
    assert!(error.message().contains("blank"), "{}", error.message());
    Ok(())
}

#[test]
fn an_empty_kind_list_is_refused() -> Result<(), BoxError> {
    // len 1 -> len 0 in the kinds return area at offset 24.
    let empty = CONFORMANCE.replace(
        r#"(data (i32.const 24) "\60\00\00\00\01\00\00\00")"#,
        r#"(data (i32.const 24) "\60\00\00\00\00\00\00\00")"#,
    );
    assert_ne!(empty, CONFORMANCE);
    let error = host()?
        .inspect(empty.as_bytes())
        .err()
        .ok_or("an empty kind list must be refused")?;
    assert_eq!(error.code(), CODE_CONTRACT);
    assert!(error.message().contains("kind"), "{}", error.message());
    Ok(())
}

#[test]
fn a_missing_file_is_a_read_error() -> Result<(), BoxError> {
    let path = std::path::Path::new("/nonexistent/halyard/plugin.wasm");
    let error = host()?
        .inspect_file(path)
        .err()
        .ok_or("a missing file must be refused")?;
    assert_eq!(error.code(), CODE_READ);
    Ok(())
}

#[test]
fn a_file_on_disk_is_inspected_the_same_way() -> Result<(), BoxError> {
    let dir = std::env::temp_dir().join(format!("halyard-plugin-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    let path = dir.join("conformance.wat");
    std::fs::write(&path, CONFORMANCE)?;
    let descriptor = host()?.inspect_file(&path)?;
    assert_eq!(descriptor.name, "conformance");
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn a_non_wasi_import_is_refused_too() -> Result<(), BoxError> {
    let error = host()?
        .inspect(IMPORTS_OTHER.as_bytes())
        .err()
        .ok_or("any declared import must be refused")?;
    assert_eq!(error.code(), CODE_CAP);
    assert!(
        error.message().contains("halyard:plugin/extra@0.1.0"),
        "the refusal names the import: {}",
        error.message()
    );
    Ok(())
}

#[test]
fn an_instantiation_that_burns_the_fuel_budget_is_a_fuel_error() -> Result<(), BoxError> {
    let error = host()?
        .inspect(START_LOOP.as_bytes())
        .err()
        .ok_or("a spinning start function must be stopped")?;
    assert_eq!(error.code(), CODE_FUEL, "{}", error.message());
    Ok(())
}

#[test]
fn a_small_fuel_budget_stops_a_conforming_plugin() -> Result<(), BoxError> {
    // One unit cannot cover instantiate + four metadata calls.
    let error = PluginHost::with_budgets(1, halyard_plugin_host::DEFAULT_MEMORY_BYTES)?
        .inspect(CONFORMANCE.as_bytes())
        .err()
        .ok_or("a one-unit fuel budget must stop the guest")?;
    assert_eq!(error.code(), CODE_FUEL, "{}", error.message());
    Ok(())
}

#[test]
fn a_memory_past_the_ceiling_is_refused() -> Result<(), BoxError> {
    // 300 pages = 19.6 MiB, past the 16 MiB ceiling.
    let big = CONFORMANCE.replace(MEMORY_DECL, "(memory (export \"memory\") 300)");
    assert_ne!(big, CONFORMANCE);
    let error = host()?
        .inspect(big.as_bytes())
        .err()
        .ok_or("a memory past the ceiling must be refused")?;
    assert_eq!(error.code(), CODE_CONTRACT, "{}", error.message());
    Ok(())
}

#[test]
fn a_table_past_the_ceiling_is_refused() -> Result<(), BoxError> {
    let table = CONFORMANCE.replace(
        MEMORY_DECL,
        "(memory (export \"memory\") 1)\n    (table 20000000 funcref)",
    );
    assert_ne!(table, CONFORMANCE);
    let error = host()?
        .inspect(table.as_bytes())
        .err()
        .ok_or("a table past the ceiling must be refused")?;
    assert_eq!(error.code(), CODE_CONTRACT, "{}", error.message());
    Ok(())
}

#[test]
fn a_padded_or_control_character_name_is_refused() -> Result<(), BoxError> {
    // Same byte length as "conformance" (11) so the return area stays
    // valid: ten characters plus a trailing space.
    let padded = CONFORMANCE.replace("\"conformance\"", "\"conformanc \"");
    assert_ne!(padded, CONFORMANCE);
    let error = host()?
        .inspect(padded.as_bytes())
        .err()
        .ok_or("a padded name must be refused")?;
    assert_eq!(error.code(), CODE_CONTRACT, "{}", error.message());
    // A newline inside an eleven-byte name ("evil\nplugin").
    let control = CONFORMANCE.replace("\"conformance\"", "\"evil\\0aplugin\"");
    assert_ne!(control, CONFORMANCE);
    let error = host()?
        .inspect(control.as_bytes())
        .err()
        .ok_or("a control-character name must be refused")?;
    assert_eq!(error.code(), CODE_CONTRACT, "{}", error.message());
    Ok(())
}

#[test]
fn the_descriptor_json_uses_the_wit_kind_names() -> Result<(), BoxError> {
    let descriptor = host()?.inspect(CONFORMANCE.as_bytes())?;
    let value = serde_json::to_value(&descriptor)?;
    assert_eq!(
        value.get("api_version").and_then(|v| v.as_str()),
        Some("0.1.0")
    );
    assert_eq!(
        value.get("kinds"),
        Some(&serde_json::json!(["adapter"])),
        "{value}"
    );
    let kinds = serde_json::to_value([
        PluginKind::Adapter,
        PluginKind::ChangelogRenderer,
        PluginKind::Policy,
    ])?;
    assert_eq!(
        kinds,
        serde_json::json!(["adapter", "changelog-renderer", "policy"])
    );
    Ok(())
}
