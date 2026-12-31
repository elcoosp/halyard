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
    /// Rows consumed unmodeled (a conditioned row is never rewritten).
    pub conditioned_rows: Vec<String>,
}

impl CentralProps {
    /// The last row for `name` — the one `MSBuild`'s last-wins evaluation
    /// keeps.
    pub fn version_of(&self, name: &str) -> Option<&CentralVersion> {
        self.versions.iter().rev().find(|row| row.include == name)
    }
}

/// Parses a `Directory.Packages.props` text at the subset CPM uses.
pub fn parse_central_props(text: &str) -> CentralProps {
    let mut props = CentralProps {
        manage_centrally: switch_is_true(text, "ManagePackageVersionsCentrally"),
        ..CentralProps::default()
    };
    let mut rest = text;
    let mut consumed = 0usize;
    while let Some(start) = rest.find("<PackageVersion") {
        let Some(end) = rest.get(start..).and_then(|s| s.find('>')) else {
            break;
        };
        let tag = rest.get(start..start + end).unwrap_or_default();
        let base = consumed + start;
        let include = attribute(tag, base, "Include");
        let version = attribute(tag, base, "Version");
        match (include, version) {
            (Some((include, _)), Some((version, span))) if !tag.contains("Condition") => {
                props.versions.push(CentralVersion {
                    include,
                    version,
                    version_span: span,
                });
            }
            (Some((include, _)), _) => props.conditioned_rows.push(include),
            _ => {}
        }
        consumed = base + end;
        rest = rest.get(start + end..).unwrap_or_default();
    }
    props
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
}
