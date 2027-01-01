//! Deterministic serialization and hashing helpers (§5.8, invariant I3).
//!
//! The [`Plan`] contract is hashable: `plan_hash` is blake3 over the
//! *canonical JSON* of the plan, so the same content always produces the
//! same bytes regardless of how the value was constructed. Canonical JSON
//! here means: object keys sorted lexicographically, no insignificant
//! whitespace, strings escaped per RFC 8785 (`\b`, `\f`, `\n`, `\r`, `\t`
//! short forms; other control characters as `\uXXXX` with lowercase hex).
//! UTF-8 non-ASCII characters are emitted as-is (they are already
//! deterministic).

use std::fmt::Write as _;

use serde_json::Value;

use crate::plan::Plan;

/// Serializes `value` as canonical JSON (see module docs for the exact
/// grammar). Arrays keep their order; object keys are sorted; nested values
/// recurse.
pub fn canonical_json(value: &Value) -> String {
    let mut out = String::new();
    write_canonical(value, &mut out);
    out
}

/// Appends the canonical JSON of `value` to `out` — one buffer, no
/// per-node `String` intermediate (a 10k-package plan's skipped list is
/// 10k nested objects; M10 scale).
fn write_canonical(value: &Value, out: &mut String) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => {
            let _ = write!(out, "{n}");
        }
        Value::String(s) => write_escaped(s, out),
        Value::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_canonical(item, out);
            }
            out.push(']');
        }
        Value::Object(map) => {
            // `serde_json` maps are `BTreeMap` unless `preserve_order` is
            // enabled by *some* dependency; sorting explicitly keeps the
            // output canonical regardless of that feature flag.
            let mut keys: Vec<&str> = map.keys().map(String::as_str).collect();
            keys.sort_unstable();
            out.push('{');
            for (i, k) in keys.iter().enumerate() {
                let Some(v) = map.get(*k) else {
                    continue;
                };
                if i > 0 {
                    out.push(',');
                }
                write_escaped(k, out);
                out.push(':');
                write_canonical(v, out);
            }
            out.push('}');
        }
    }
}

/// Appends the quoted, RFC 8785-escaped form of `s` to `out` (the short
/// escape forms for `\b`, `\f`, `\n`, `\r`, `\t`, `\uXXXX` lowercase hex
/// for other control characters, and literal UTF-8 for everything else).
fn write_escaped(s: &str, out: &mut String) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// blake3 digest of `bytes`, lowercase hex.
pub fn blake3_hex(bytes: &[u8]) -> String {
    blake3::hash(bytes).to_hex().to_string()
}

/// The `blake3:<64 hex>` hash of a plan (§5.8): blake3 over the canonical
/// JSON of the plan with the `plan_hash` field scrubbed to the empty
/// string, so the hash cannot cover itself.
///
/// Serialization of the frozen v1 wire types cannot fail (no floats, no
/// non-string map keys); should it ever fail, the hash of the empty string
/// is returned deterministically rather than panicking — the determinism
/// tests pin the real path.
pub fn plan_hash(plan: &Plan) -> String {
    let Ok(value) = serde_json::to_value(plan) else {
        return format!("blake3:{}", blake3_hex(&[]));
    };
    let mut value = value;
    if let Some(obj) = value.as_object_mut() {
        obj.insert("plan_hash".to_owned(), Value::String(String::new()));
    }
    format!("blake3:{}", blake3_hex(canonical_json(&value).as_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Quoted escape form of `s` through the canonical writer.
    fn escaped(s: &str) -> String {
        let mut out = String::new();
        write_escaped(s, &mut out);
        out
    }

    #[test]
    fn escape_string_handles_rfc8785_cases() {
        assert_eq!(escaped("a\"b"), "\"a\\\"b\"");
        assert_eq!(escaped("a\\b"), "\"a\\\\b\"");
        assert_eq!(escaped("a\u{8}b"), "\"a\\bb\"");
        assert_eq!(escaped("a\u{c}b"), "\"a\\fb\"");
        assert_eq!(escaped("a\u{1}b"), "\"a\\u0001b\"");
        assert_eq!(escaped("mé"), "\"mé\"");
    }

    #[test]
    fn canonical_json_scalars() {
        assert_eq!(canonical_json(&Value::Null), "null");
        assert_eq!(canonical_json(&Value::Bool(true)), "true");
        assert_eq!(
            canonical_json(&serde_json::from_str::<Value>("42").unwrap_or_default()),
            "42"
        );
    }
}
