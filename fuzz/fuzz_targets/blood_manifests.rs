//! Fuzz target for the Blood manifest grammar (ADR-0064).
//!
//! Invariants: `parse_package` and `parse_workspace` are total over any
//! UTF-8 input — they return `Ok` or a positioned `ParseError`, never
//! panic, and they terminate in time linear to the manifest.

#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let package = halyard_eco_blood::grammar::parse_package(text);
    let workspace = halyard_eco_blood::grammar::parse_workspace(text);
    // A parse error always carries the byte offset of the token that
    // failed, never an offset past the manifest.
    for error in [package.err(), workspace.err()].into_iter().flatten() {
        assert!(
            error.offset <= text.len(),
            "the error offset must stay inside the manifest"
        );
        assert!(!error.message.is_empty(), "an error carries its message");
    }
});
