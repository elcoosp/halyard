//! The `gradle.properties` reader (Maven/Gradle cell's recorded-open
//! version site): the documented project-property file Gradle reads
//! from the build directory, where a `version` property maps directly
//! onto the `Project`'s own `version` property (the Build Environment
//! guide: *"The current Project object's own properties. This includes
//! the Gradle properties version, group, status, buildDir, and
//! description, which Gradle applies directly to the Project object."*).
//!
//! The line grammar follows the Java `.properties` format Gradle uses:
//! `#`/`!` comment lines, `key=value` / `key: value` / `key value`,
//! leading whitespace skipped, trailing whitespace trimmed, the last
//! `version` row wins. The captured value keeps its raw bytes and byte
//! span (the edit site) — escapes and continuations stay verbatim and
//! are simply non-canonical to the plan contract's semver (never
//! rewritten).

use halyard_core::package::Span;

/// One captured `gradle.properties` row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PropertyValue {
    /// The trimmed raw value text.
    pub value: String,
    /// Byte span of the trimmed value text (the edit target).
    pub span: Span,
}

/// The planning-relevant subset of one `gradle.properties` file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GradleProperties {
    /// The LAST `version` property row (later definitions override
    /// earlier ones) — `None` when the file declares no `version`.
    pub version: Option<PropertyValue>,
}

/// Parses a `gradle.properties` text at the subset the version site
/// uses (the Java properties line grammar; a non-UTF-8 file is never
/// passed here — the caller consumes it unmodeled).
#[must_use]
pub fn parse_gradle_properties(text: &str) -> GradleProperties {
    let bytes = text.as_bytes();
    let mut out = GradleProperties::default();
    let mut at = 0usize;
    while at < bytes.len() {
        let line_start = at;
        let line_end = text
            .get(line_start..)
            .and_then(|rest| rest.find('\n'))
            .map_or(bytes.len(), |offset| line_start + offset);
        let line = text.get(line_start..line_end).unwrap_or_default();
        let trimmed = line.trim_start();
        let lead = line.len() - trimmed.len();
        if !trimmed.is_empty()
            && !trimmed.starts_with('#')
            && !trimmed.starts_with('!')
            && let Some(split) = trimmed.find(['=', ':', ' ', '\t'])
        {
            let key = trimmed.get(..split).unwrap_or_default();
            if key == "version" {
                let rest = trimmed.get(split..).unwrap_or_default();
                let sep_len = rest
                    .find(|c: char| c != '=' && c != ':' && !c.is_whitespace())
                    .unwrap_or(rest.len());
                let value_raw = rest.get(sep_len..).unwrap_or_default();
                let value = value_raw.trim_end();
                let value_start = line_start + lead + split + sep_len;
                let end = value_start + value.len();
                if let (Ok(start32), Ok(end32)) = (u32::try_from(value_start), u32::try_from(end)) {
                    out.version = Some(PropertyValue {
                        value: value.to_owned(),
                        span: Span {
                            start: start32,
                            end: end32,
                        },
                    });
                }
            }
        }
        at = line_end.saturating_add(1);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn captures_the_last_version_row_with_its_span() {
        let text = "# comment\nversion=1.0.0\norg.gradle.jvmargs=-Xmx1g\nversion = 2.1.0 \n";
        let props = parse_gradle_properties(text);
        let version = props.version.expect("a version row");
        assert_eq!(version.value, "2.1.0");
        let start = usize::try_from(version.span.start).unwrap_or_default();
        let end = usize::try_from(version.span.end).unwrap_or_default();
        assert_eq!(&text[start..end], "2.1.0");
    }

    #[test]
    fn colon_and_whitespace_separators_work() {
        let text = "version: 3.0.0\nother=x\n";
        let props = parse_gradle_properties(text);
        assert_eq!(props.version.expect("version").value, "3.0.0");
        let text = "version 4.0.0\n";
        let props = parse_gradle_properties(text);
        assert_eq!(props.version.expect("version").value, "4.0.0");
    }

    #[test]
    fn commented_rows_do_not_count() {
        let text = "# version=9.9.9\n!version=8.8.8\nother=1\n";
        let props = parse_gradle_properties(text);
        assert!(props.version.is_none());
    }
}
