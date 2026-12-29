//! Robustness contract of the Blood manifest grammar (ADR-0064).
//!
//! The manifests are untrusted repository input: the parser is total
//! over any UTF-8 text — every input yields `Ok` or a positioned
//! `ParseError`, never a panic — and the adversarial shapes (deep
//! nesting, unterminated literals, huge flat lists) stay linear. The
//! `blood_manifests` fuzz target sweeps the same invariant; these cases
//! are the deterministic floor that runs without a fuzzer.

use std::fmt::Write as _;

use halyard_eco_blood::grammar::{parse_package, parse_workspace};

fn assert_total(text: &str) {
    for error in [parse_package(text).err(), parse_workspace(text).err()]
        .into_iter()
        .flatten()
    {
        assert!(
            error.offset <= text.len(),
            "error offset {} past a {}-byte manifest",
            error.offset,
            text.len()
        );
        assert!(!error.message.is_empty(), "an error carries its message");
    }
}

#[test]
fn malformed_manifests_never_panic() {
    let cases = [
        "",
        "   \n\t\n",
        "Package",
        "Package {",
        "Package { name: }",
        "Package { name: \"unterminated",
        "Package { name: \"a\\\"b\" }",
        "Package { name: \"\\",
        "Package { name: \"é\" }",
        "Package { name: \"\\é\" }",
        "Package { name: 'single' }",
        "Workspace { members: [\"pkg/*\" }",
        "Workspace { members: [ }",
        "Package { deps: [Dep { name: \"a\", source: .Path { path: \"../b\" } }] }",
        "/* block */ Package { name: \"a\" }",
        "Package { name: \"a\" } trailing",
        "@attr Package { name: \"a\" }",
        "@ Package { name: \"a\" }",
        "@attr( Package { name: \"a\" }",
        "Package { name: \"\0\" }",
        "\u{feff}Package { name: \"a\" }",
        "Package { name: \"a\", , , }",
        "Workspace { members: [\".\", \"pkg/**\", \"\"] }",
        "Package { version: 12 }",
        "Package { deps: [Dep { git: .Git { url: \"x\", rev: \"y\" } }] }",
    ];
    for case in cases {
        assert_total(case);
    }
}

#[test]
fn deep_and_wide_manifests_stay_iterative() {
    // Balanced and unbalanced repetition of the group openers the
    // value-skipper walks; recursion here would overflow the stack.
    let deep = format!("Package {{ deps: {} }}", "{".repeat(50_000));
    assert_total(&deep);
    let deep_lists = format!("Package {{ deps: {} }}", "[".repeat(50_000));
    assert_total(&deep_lists);
    let unclosed = format!("Workspace {{ members: [{}", "\"a\", ".repeat(20_000));
    assert_total(&unclosed);
    // A wide but flat dependency list parses whole.
    let mut entries = String::new();
    for i in 0..5_000 {
        let _ = write!(
            entries,
            "Dep {{ name: \"d{i}\", source: .Path {{ path: \"../d{i}\" }} }}, "
        );
    }
    let wide = format!("Package {{ name: \"x\", deps: [{entries}] }}");
    let parsed = parse_package(&wide).expect("the wide manifest parses");
    assert_eq!(parsed.deps.len(), 5_000);
}

#[test]
fn a_long_identifier_or_string_is_one_token() {
    let ident = "a".repeat(100_000);
    let text = format!("Package {{ name: \"{ident}\" }}");
    let parsed = parse_package(&text).expect("the manifest parses");
    assert_eq!(parsed.name.as_deref(), Some(ident.as_str()));
    let bare = format!("Package {{ {ident}: \"x\" }}");
    assert_total(&bare);
}
