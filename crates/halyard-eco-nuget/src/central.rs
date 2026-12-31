//! `NuGet` Central Package Management (CPM): the `Directory.Packages.props`
//! reader (slice 1 of the CPM wave).
//!
//! The file carries one `<PackageVersion Include="X" Version="1.2.3"/>`
//! row per centrally-managed package; a project's `<PackageReference
//! Include="X"/>` without a `Version` attribute then takes its version
//! from that row (`MSBuild`'s last-wins property evaluation). This module
//! is the pure parser: it captures each row's `Include` and `Version`
//! values with their byte spans (the edit target) and notes the rows it
//! consumes unmodeled.

use halyard_core::package::Span;

/// One parsed `<PackageVersion>` row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CentralVersion {
    /// The `Include` attribute (the package identity).
    pub include: String,
    /// The `Version` attribute text.
    pub version: String,
    /// Byte span of the trimmed version text (the edit target).
    pub version_span: Span,
}

/// One parsed `Directory.Packages.props`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CentralProps {
    /// True when `<ManagePackageVersionsCentrally>true</...>` is set.
    pub manage_centrally: bool,
    /// The `<PackageVersion>` rows in document order.
    pub versions: Vec<CentralVersion>,
    /// The `<GlobalPackageReference>` rows in document order (applied
    /// to every project in the props file's scope).
    pub globals: Vec<CentralVersion>,
    /// Rows consumed unmodeled (a conditioned row is never rewritten).
    pub conditioned_rows: Vec<String>,
}

impl CentralProps {
    /// The last row for `name` — the one `MSBuild`'s last-wins evaluation
    /// keeps. `NuGet` package identities are case-insensitive.
    pub fn version_of(&self, name: &str) -> Option<&CentralVersion> {
        self.versions
            .iter()
            .rev()
            .find(|row| row.include.eq_ignore_ascii_case(name))
    }
}

/// Parses a `Directory.Packages.props` text at the subset CPM uses.
/// Comments are blanked first: a commented row or switch is not live.
pub fn parse_central_props(text: &str) -> CentralProps {
    let masked = mask_comments(text);
    let mut props = CentralProps {
        manage_centrally: switch_is_true(&masked, "ManagePackageVersionsCentrally"),
        ..CentralProps::default()
    };
    let (versions, mut conditioned) = scan_rows(&masked, "PackageVersion");
    let (globals, global_conditioned) = scan_rows(&masked, "GlobalPackageReference");
    conditioned.extend(global_conditioned);
    props.versions = versions;
    props.globals = globals;
    props.conditioned_rows = conditioned;
    props
}

/// Scans one row element's live `<Tag Include="..." Version="..."/>`
/// occurrences: rows with a `Condition` or inside a conditioned
/// `<ItemGroup>` are recorded unmodeled.
fn scan_rows(masked: &str, name: &str) -> (Vec<CentralVersion>, Vec<String>) {
    let open = format!("<{name}");
    let mut rows = Vec::new();
    let mut conditioned = Vec::new();
    let mut rest = masked;
    let mut consumed = 0usize;
    while let Some(start) = rest.find(open.as_str()) {
        let Some(end) = rest.get(start..).and_then(|s| s.find('>')) else {
            break;
        };
        let tag = rest.get(start..start + end).unwrap_or_default();
        let base = consumed + start;
        let include = attribute(tag, base, "Include");
        let version = attribute(tag, base, "Version");
        let inherited = in_conditioned_group(masked, base);
        match (include, version) {
            (Some((include, _)), Some((version, span)))
                if !tag.contains("Condition") && !inherited =>
            {
                rows.push(CentralVersion {
                    include,
                    version,
                    version_span: span,
                });
            }
            (Some((include, _)), _) => conditioned.push(include),
            _ => {}
        }
        consumed = base + end;
        rest = rest.get(start + end..).unwrap_or_default();
    }
    (rows, conditioned)
}

/// Replaces every XML comment's bytes with spaces — same length, so the
/// offsets still index the original text.
fn mask_comments(text: &str) -> String {
    let mut out = text.as_bytes().to_vec();
    let mut from = 0usize;
    while let Some(relative) = text.get(from..).and_then(|rest| rest.find("<!--")) {
        let start = from + relative;
        let close = text
            .get(start..)
            .and_then(|rest| rest.find("-->"))
            .map_or(text.len(), |relative| start + relative + 3);
        for byte in out.get_mut(start..close).into_iter().flatten() {
            if *byte != b'\n' {
                *byte = b' ';
            }
        }
        from = close;
    }
    String::from_utf8(out).unwrap_or_else(|_| text.to_owned())
}

/// True when the `<PackageVersion>` row at `at` sits inside an
/// `<ItemGroup Condition="...">` — the condition is inherited onto the
/// rows (nothing inside a conditioned group is a live row).
fn in_conditioned_group(text: &str, at: usize) -> bool {
    let Some(before) = text.get(..at) else {
        return false;
    };
    let Some(open_at) = before.rfind("<ItemGroup") else {
        return false;
    };
    if before
        .rfind("</ItemGroup>")
        .is_some_and(|close| close > open_at)
    {
        return false;
    }
    before
        .get(open_at..)
        .is_some_and(|open| open.contains("Condition"))
}

/// True when `<Name>true</Name>` appears (the boolean is trimmed and
/// compared case-insensitively).
fn switch_is_true(text: &str, name: &str) -> bool {
    let open = format!("<{name}>");
    let close = format!("</{name}>");
    let Some((_, rest)) = text.split_once(open.as_str()) else {
        return false;
    };
    let Some((value, _)) = rest.split_once(close.as_str()) else {
        return false;
    };
    value.trim().eq_ignore_ascii_case("true")
}

/// Reads one `Name="value"` attribute out of a start-tag slice, with the
/// byte span of the trimmed value (offset by the tag's position in the
/// document).
fn attribute(tag: &str, tag_start: usize, name: &str) -> Option<(String, Span)> {
    let needle = format!("{name}=\"");
    let (at, rest) = tag.split_once(needle.as_str())?;
    let (value, _) = rest.split_once('"')?;
    let value_start = tag_start + at.len() + needle.len();
    let trimmed = value.trim();
    let leading = value.len() - value.trim_start().len();
    let start = value_start + leading;
    let span = Span {
        start: u32::try_from(start).unwrap_or(u32::MAX),
        end: u32::try_from(start + trimmed.len()).unwrap_or(u32::MAX),
    };
    Some((trimmed.to_owned(), span))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PROPS: &str = r#"<Project>
  <PropertyGroup>
    <ManagePackageVersionsCentrally>true</ManagePackageVersionsCentrally>
  </PropertyGroup>
  <ItemGroup>
    <PackageVersion Include="Serilog" Version="3.1.1" />
    <PackageVersion Include="Newtonsoft.Json" Version="13.0.3" />
  </ItemGroup>
</Project>
"#;

    #[test]
    fn rows_are_captured_with_their_version_spans() {
        let props = parse_central_props(PROPS);
        assert!(props.manage_centrally);
        assert_eq!(props.versions.len(), 2);
        let serilog = props.version_of("Serilog").expect("a Serilog row");
        assert_eq!(serilog.version, "3.1.1");
        let start = usize::try_from(serilog.version_span.start).unwrap_or_default();
        let end = usize::try_from(serilog.version_span.end).unwrap_or_default();
        assert_eq!(PROPS.get(start..end), Some("3.1.1"));
    }

    #[test]
    fn the_last_row_wins_and_conditioned_rows_are_unmodeled() {
        let text = r#"<Project><ItemGroup>
    <PackageVersion Include="Lib" Version="1.0.0" />
    <PackageVersion Include="Lib" Version="2.0.0" />
    <PackageVersion Include="Cond" Condition="'$(Foo)' == 'true'" Version="9.9.9" />
  </ItemGroup></Project>"#;
        let props = parse_central_props(text);
        assert_eq!(
            props.version_of("Lib").map(|row| row.version.as_str()),
            Some("2.0.0"),
            "the last row wins"
        );
        assert_eq!(props.version_of("Cond"), None);
        assert_eq!(props.conditioned_rows, vec!["Cond".to_owned()]);
        assert!(
            !props.manage_centrally,
            "no switch means not centrally managed"
        );
    }

    #[test]
    fn commented_rows_and_switch_are_not_live() {
        let text = r#"<Project>
  <!-- <ManagePackageVersionsCentrally>true</ManagePackageVersionsCentrally> -->
  <ItemGroup>
    <PackageVersion Include="Serilog" Version="3.1.1" />
    <!-- <PackageVersion Include="Serilog" Version="2.0.0" /> -->
  </ItemGroup>
</Project>"#;
        let props = parse_central_props(text);
        assert!(!props.manage_centrally, "a commented switch is not live");
        assert_eq!(props.versions.len(), 1);
        assert_eq!(
            props.version_of("Serilog").map(|row| row.version.as_str()),
            Some("3.1.1"),
            "the commented row never wins"
        );
        let span = props.versions.first().map(|row| row.version_span);
        let start = span.and_then(|span| usize::try_from(span.start).ok());
        let end = span.and_then(|span| usize::try_from(span.end).ok());
        let sliced = start.zip(end).and_then(|(start, end)| text.get(start..end));
        assert_eq!(sliced, Some("3.1.1"), "span still indexes the original");
    }

    #[test]
    fn a_group_conditioned_row_is_unmodeled() {
        let text = r#"<Project><ItemGroup>
    <PackageVersion Include="Lib" Version="3.1.1" />
  </ItemGroup>
  <ItemGroup Condition="'$(TargetFramework)' == 'net8.0'">
    <PackageVersion Include="Lib" Version="2.0.0" />
  </ItemGroup></Project>"#;
        let props = parse_central_props(text);
        assert_eq!(
            props.version_of("Lib").map(|row| row.version.as_str()),
            Some("3.1.1"),
            "a row inside a conditioned ItemGroup never wins"
        );
        assert_eq!(props.conditioned_rows, vec!["Lib".to_owned()]);
    }

    #[test]
    fn the_lookup_is_case_insensitive() {
        let props = parse_central_props(PROPS);
        assert_eq!(
            props.version_of("serilog").map(|row| row.version.as_str()),
            Some("3.1.1"),
            "NuGet package identities are case-insensitive"
        );
    }

    #[test]
    fn global_rows_are_parsed_with_their_version_spans() {
        let text = r#"<Project>
  <ItemGroup>
    <GlobalPackageReference Include="StyleCop.Analyzers" Version="1.2.0" />
    <!-- <GlobalPackageReference Include="Dead.Analyzer" Version="9.9.9" /> -->
  </ItemGroup>
</Project>"#;
        let props = parse_central_props(text);
        assert_eq!(props.globals.len(), 1, "the commented global row is dead");
        let row = props.globals.first().expect("one global row");
        assert_eq!(row.include, "StyleCop.Analyzers");
        assert_eq!(row.version, "1.2.0");
        let start = usize::try_from(row.version_span.start).unwrap_or_default();
        let end = usize::try_from(row.version_span.end).unwrap_or_default();
        assert_eq!(text.get(start..end), Some("1.2.0"));
        assert!(
            props.versions.is_empty(),
            "a global row is not a PackageVersion row"
        );
    }
}
