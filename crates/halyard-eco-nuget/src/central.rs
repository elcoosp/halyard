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
    // Same-file literal property resolution: a row whose `Version` is
    // the exact `$(Prop)` expression of an unconditioned literal
    // property in this file resolves to that property's value, and the
    // property's value span becomes the edit site (rewriting it updates
    // every row that references it).
    let definitions = property_definitions(&masked);
    for row in props.versions.iter_mut().chain(props.globals.iter_mut()) {
        if let Some(name) = exact_property_ref(&row.version)
            && let Some((value, span)) = definitions
                .iter()
                .rev()
                .find(|(property, _)| property.eq_ignore_ascii_case(&name))
                .and_then(|(_, literal)| literal.clone())
        {
            row.version = value;
            row.version_span = span;
        }
    }
    props
}

/// The definitions of every property the file declares, in document
/// order: a plain literal carries its value text and span; a
/// conditioned, chained or non-literal definition carries `None` (the
/// property is then unresolved, never guessed). A `<PropertyGroup>`
/// inside a `<Target>` is not an evaluation-time property and is
/// ignored.
fn property_definitions(masked: &str) -> Vec<(String, Option<(String, Span)>)> {
    let mut definitions = Vec::new();
    let mut consumed = 0usize;
    while let Some(relative) = masked
        .get(consumed..)
        .and_then(|rest| rest.find("<PropertyGroup"))
    {
        let open = consumed + relative;
        let Some(tag_end) = find_tag_end(masked, open) else {
            break;
        };
        let open_tag = masked.get(open..=tag_end).unwrap_or_default();
        let after_open = tag_end + 1;
        if open_tag.trim_end().ends_with("/>") {
            consumed = after_open;
            continue;
        }
        let close = masked
            .get(after_open..)
            .and_then(|s| s.find("</PropertyGroup>"))
            .map_or(masked.len(), |relative| after_open + relative);
        let in_target = inside_element(masked, open, "Target");
        let conditioned = attribute(open_tag, open, "Condition").is_some()
            || inside_element(masked, open, "When")
            || inside_element(masked, open, "Otherwise");
        if !in_target {
            collect_properties(masked, after_open, close, conditioned, &mut definitions);
        }
        let next = close + "</PropertyGroup>".len();
        consumed = next;
    }
    definitions
}

/// True when `at` sits inside an unclosed `<name …>` element (the
/// nearest opening tag before `at` has no matching close before it).
fn inside_element(text: &str, at: usize, name: &str) -> bool {
    let Some(before) = text.get(..at) else {
        return false;
    };
    let open = format!("<{name}");
    let close = format!("</{name}>");
    // The nearest open with a real element-name boundary (a
    // `<TargetFrameworks>` element is not a `<Target>`).
    let mut search_end = before.len();
    let mut open_at = None;
    while let Some(index) = before
        .get(..search_end)
        .and_then(|s| s.rfind(open.as_str()))
    {
        let boundary = before
            .get(index + open.len()..)
            .and_then(|rest| rest.chars().next());
        if matches!(boundary, Some(c) if c.is_ascii_whitespace() || c == '>' || c == '/') {
            open_at = Some(index);
            break;
        }
        search_end = index;
    }
    let Some(open_at) = open_at else {
        return false;
    };
    match before.rfind(close.as_str()) {
        Some(close_at) if close_at > open_at => return false,
        _ => {}
    }
    let Some(tag_end) = find_tag_end(before, open_at) else {
        return false;
    };
    let open_tag = before.get(open_at..=tag_end).unwrap_or_default();
    !open_tag.trim_end().ends_with("/>")
}

/// Collects the `<Name>value</Name>` definitions of one group body
/// (`start..end` in `masked`); a conditioned group registers each name
/// as unresolved (`None`) so a later/earlier literal cannot leak
/// through.
fn collect_properties(
    masked: &str,
    start: usize,
    end: usize,
    conditioned: bool,
    out: &mut Vec<(String, Option<(String, Span)>)>,
) {
    let mut consumed = start;
    while let Some(relative) = masked.get(consumed..end).and_then(|rest| rest.find('<')) {
        let open = consumed + relative;
        let Some(tag_end) = find_tag_end(masked.get(..end).unwrap_or(masked), open) else {
            break;
        };
        let open_tag = masked.get(open + 1..tag_end).unwrap_or_default();
        let after_open = tag_end + 1;
        if open_tag.starts_with('/')
            || open_tag.starts_with('!')
            || open_tag.starts_with('?')
            || open_tag.ends_with('/')
            || open_tag.is_empty()
        {
            consumed = after_open;
            continue;
        }
        let (element, has_attributes) = match open_tag.split_once(char::is_whitespace) {
            Some((element, rest)) => (element.trim(), !rest.trim().is_empty()),
            None => (open_tag, false),
        };
        let value_start = after_open;
        let close_tag = format!("</{element}>");
        let Some(value_end) = masked
            .get(value_start..end)
            .and_then(|s| s.find(close_tag.as_str()))
            .map(|relative| value_start + relative)
        else {
            consumed = value_start;
            continue;
        };
        let raw = masked.get(value_start..value_end).unwrap_or_default();
        let trimmed = raw.trim();
        let literal = if conditioned
            || has_attributes
            || trimmed.is_empty()
            || trimmed.contains('<')
            || trimmed.contains("$(")
            || trimmed.contains('&')
            || trimmed.chars().any(char::is_whitespace)
        {
            None
        } else {
            let leading = raw.len() - raw.trim_start().len();
            let value_at = value_start + leading;
            let span = Span {
                start: u32::try_from(value_at).unwrap_or(u32::MAX),
                end: u32::try_from(value_at + trimmed.len()).unwrap_or(u32::MAX),
            };
            Some((trimmed.to_owned(), span))
        };
        out.push((element.to_owned(), literal));
        consumed = value_end + close_tag.len();
    }
}

/// The index of the `>` closing the tag that starts at `from`,
/// respecting quoted attribute values (a `>` inside a quote is data).
fn find_tag_end(text: &str, from: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut index = from;
    let mut quote: Option<u8> = None;
    while let Some(&byte) = bytes.get(index) {
        if let Some(active) = quote {
            if byte == active {
                quote = None;
            }
        } else if byte == b'"' || byte == b'\'' {
            quote = Some(byte);
        } else if byte == b'>' {
            return Some(index);
        }
        index += 1;
    }
    None
}

/// The property name of an exact `$(Name)` `MSBuild` expression, `None`
/// for any other spelling (compound expressions stay unresolved).
fn exact_property_ref(value: &str) -> Option<String> {
    let name = value.trim().strip_prefix("$(")?.strip_suffix(')')?;
    let valid = !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.');
    valid.then(|| name.to_owned())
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
        let conditioned_row = attribute(tag, base, "Condition").is_some();
        match (include, version) {
            (Some((include, _)), Some((version, span))) if !conditioned_row && !inherited => {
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
    let Some(tag_end) = find_tag_end(before, open_at) else {
        return false;
    };
    let open_tag = before.get(open_at..=tag_end).unwrap_or_default();
    attribute(open_tag, open_at, "Condition").is_some()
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
    let bytes = tag.as_bytes();
    let mut index = 0usize;
    // Skip the `<` and the element name.
    while let Some(&byte) = bytes.get(index) {
        if byte.is_ascii_whitespace() || byte == b'>' || byte == b'/' {
            break;
        }
        index += 1;
    }
    while let Some(&byte) = bytes.get(index) {
        if byte.is_ascii_whitespace() {
            index += 1;
            continue;
        }
        if byte == b'>' || byte == b'/' {
            return None;
        }
        let name_start = index;
        while let Some(&byte) = bytes.get(index) {
            if byte.is_ascii_whitespace() || byte == b'=' || byte == b'>' || byte == b'/' {
                break;
            }
            index += 1;
        }
        let attr_name = tag.get(name_start..index).unwrap_or_default();
        while let Some(&byte) = bytes.get(index) {
            if byte.is_ascii_whitespace() {
                index += 1;
            } else {
                break;
            }
        }
        if bytes.get(index) != Some(&b'=') {
            continue;
        }
        index += 1;
        while let Some(&byte) = bytes.get(index) {
            if byte.is_ascii_whitespace() {
                index += 1;
            } else {
                break;
            }
        }
        let Some(&quote @ (b'"' | b'\'')) = bytes.get(index) else {
            return None;
        };
        index += 1;
        let value_start = index;
        while let Some(&byte) = bytes.get(index) {
            if byte == quote {
                break;
            }
            index += 1;
        }
        let value = tag.get(value_start..index).unwrap_or_default();
        if attr_name == name {
            let trimmed = value.trim();
            let leading = value.len() - value.trim_start().len();
            let start = tag_start + value_start + leading;
            let span = Span {
                start: u32::try_from(start).unwrap_or(u32::MAX),
                end: u32::try_from(start + trimmed.len()).unwrap_or(u32::MAX),
            };
            return Some((trimmed.to_owned(), span));
        }
        index += 1;
    }
    None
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

    #[test]
    fn a_same_file_property_resolves_a_central_row() {
        let text = r#"<Project>
  <PropertyGroup>
    <MicrosoftBuildPackageVersion>17.14.28</MicrosoftBuildPackageVersion>
  </PropertyGroup>
  <ItemGroup>
    <PackageVersion Include="Microsoft.Build" Version="$(MicrosoftBuildPackageVersion)" />
    <PackageVersion Include="Newtonsoft.Json" Version="13.0.3" />
  </ItemGroup>
</Project>"#;
        let props = parse_central_props(text);
        let row = props
            .version_of("Microsoft.Build")
            .expect("the resolved row");
        assert_eq!(row.version, "17.14.28", "the property literal resolves");
        let start = usize::try_from(row.version_span.start).unwrap_or_default();
        let end = usize::try_from(row.version_span.end).unwrap_or_default();
        assert_eq!(
            text.get(start..end),
            Some("17.14.28"),
            "the edit site is the property's value span"
        );
        assert_eq!(
            props
                .version_of("Newtonsoft.Json")
                .map(|row| row.version.as_str()),
            Some("13.0.3")
        );
    }

    #[test]
    fn an_unresolved_or_conditioned_property_stays_raw() {
        let text = r#"<Project>
  <PropertyGroup Condition="'$(Configuration)' == 'Debug'">
    <ConditionedVersion>1.0.0</ConditionedVersion>
  </PropertyGroup>
  <PropertyGroup>
    <Alias>$(Elsewhere.Version)</Alias>
  </PropertyGroup>
  <ItemGroup>
    <PackageVersion Include="A" Version="$(ConditionedVersion)" />
    <PackageVersion Include="B" Version="$(Alias)" />
    <PackageVersion Include="C" Version="$(Missing)" />
  </ItemGroup>
</Project>"#;
        let props = parse_central_props(text);
        assert_eq!(
            props.version_of("A").map(|row| row.version.as_str()),
            Some("$(ConditionedVersion)"),
            "a conditioned property is never a literal"
        );
        assert_eq!(
            props.version_of("B").map(|row| row.version.as_str()),
            Some("$(Alias)"),
            "a property value that is itself an expression is not literal"
        );
        assert_eq!(
            props.version_of("C").map(|row| row.version.as_str()),
            Some("$(Missing)")
        );
    }

    fn row_version(props: &CentralProps, name: &str) -> Option<String> {
        props.version_of(name).map(|row| row.version.clone())
    }

    #[test]
    fn conditioned_or_oddly_shaped_property_groups_never_resolve() {
        let self_closing = r#"<Project>
  <PropertyGroup />
  <PropertyGroup Condition="'$(Configuration)' == 'Release'">
    <V>1.0.0</V>
  </PropertyGroup>
  <ItemGroup><PackageVersion Include="A" Version="$(V)" /></ItemGroup>
</Project>"#;
        assert_eq!(
            row_version(&parse_central_props(self_closing), "A"),
            Some("$(V)".to_owned()),
            "a self-closing group never captures the next group's body"
        );

        let choose = r#"<Project>
  <Choose>
    <When Condition="'$(Configuration)' == 'Release'">
      <PropertyGroup><V>9.9.9</V></PropertyGroup>
    </When>
  </Choose>
  <ItemGroup><PackageVersion Include="A" Version="$(V)" /></ItemGroup>
</Project>"#;
        assert_eq!(
            row_version(&parse_central_props(choose), "A"),
            Some("$(V)".to_owned()),
            "a Choose/When property is conditioned"
        );

        let quoted_gt = r#"<Project>
  <PropertyGroup Label="a>b" Condition="'$(Configuration)' == 'Release'">
    <V>2.0.0</V>
  </PropertyGroup>
  <ItemGroup><PackageVersion Include="A" Version="$(V)" /></ItemGroup>
</Project>"#;
        assert_eq!(
            row_version(&parse_central_props(quoted_gt), "A"),
            Some("$(V)".to_owned()),
            "a '>' inside an attribute value never hides the Condition"
        );
    }

    #[test]
    fn a_later_non_literal_definition_keeps_the_property_unresolved() {
        let text = r#"<Project>
  <PropertyGroup>
    <V>1.0.0</V>
  </PropertyGroup>
  <PropertyGroup>
    <V>$(Other)</V>
  </PropertyGroup>
  <ItemGroup><PackageVersion Include="A" Version="$(V)" /></ItemGroup>
</Project>"#;
        assert_eq!(
            row_version(&parse_central_props(text), "A"),
            Some("$(V)".to_owned()),
            "MSBuild's last definition is not literal"
        );

        let conditioned_override = r#"<Project>
  <PropertyGroup><V>1.0.0</V></PropertyGroup>
  <PropertyGroup Condition="'$(Configuration)' == 'Release'"><V>2.0.0</V></PropertyGroup>
  <ItemGroup><PackageVersion Include="A" Version="$(V)" /></ItemGroup>
</Project>"#;
        assert_eq!(
            row_version(&parse_central_props(conditioned_override), "A"),
            Some("$(V)".to_owned()),
            "a conditioned override makes the value indeterminate"
        );
    }

    #[test]
    fn a_condition_attribute_is_detected_robustly() {
        let gt = r#"<Project>
  <ItemGroup Condition="'$(MSBuildVersion)' > '16.0'">
    <PackageVersion Include="A" Version="1.0.0" />
  </ItemGroup>
</Project>"#;
        assert_eq!(row_version(&parse_central_props(gt), "A"), None);

        let single = r#"<Project>
  <ItemGroup>
    <PackageVersion Include="A" Version="1.0.0" Condition='$(X) == true' />
  </ItemGroup>
</Project>"#;
        assert_eq!(row_version(&parse_central_props(single), "A"), None);

        let spaced = r#"<Project>
  <ItemGroup>
    <PackageVersion Include="A" Version="1.0.0" Condition = "false" />
  </ItemGroup>
</Project>"#;
        assert_eq!(row_version(&parse_central_props(spaced), "A"), None);

        let label_gt = r#"<Project>
  <ItemGroup Label="a>b" Condition="'$(X)' == 'true'">
    <PackageVersion Include="A" Version="1.0.0" />
  </ItemGroup>
</Project>"#;
        assert_eq!(row_version(&parse_central_props(label_gt), "A"), None);

        let conditioned_include = r#"<Project>
  <ItemGroup>
    <PackageVersion Include="ConditionHelpers" Version="1.0.0" />
  </ItemGroup>
</Project>"#;
        assert_eq!(
            row_version(
                &parse_central_props(conditioned_include),
                "ConditionHelpers"
            ),
            Some("1.0.0".to_owned()),
            "a name containing 'Condition' is not a condition"
        );
    }

    #[test]
    fn a_target_scoped_property_and_entities_stay_unresolved() {
        let target = r#"<Project>
  <Target Name="Build">
    <PropertyGroup><V>2.0.0</V></PropertyGroup>
  </Target>
  <PropertyGroup><V>1.0.0</V></PropertyGroup>
  <ItemGroup><PackageVersion Include="A" Version="$(V)" /></ItemGroup>
</Project>"#;
        assert_eq!(
            row_version(&parse_central_props(target), "A"),
            Some("1.0.0".to_owned()),
            "a target-scoped property is not an evaluation-time definition"
        );

        let entity = r#"<Project>
  <PropertyGroup><V>1.0.0&amp;beta</V></PropertyGroup>
  <ItemGroup><PackageVersion Include="A" Version="$(V)" /></ItemGroup>
</Project>"#;
        assert_eq!(
            row_version(&parse_central_props(entity), "A"),
            Some("$(V)".to_owned()),
            "an entity-carrying value is not a plain literal"
        );
    }

    #[test]
    fn a_target_framework_property_never_hides_a_later_property_group() {
        let text = r#"<Project>
  <PropertyGroup>
    <TargetFrameworks>net8.0;net9.0</TargetFrameworks>
  </PropertyGroup>
  <PropertyGroup>
    <V>1.0.0</V>
  </PropertyGroup>
  <ItemGroup><PackageVersion Include="A" Version="$(V)" /></ItemGroup>
</Project>"#;
        assert_eq!(
            row_version(&parse_central_props(text), "A"),
            Some("1.0.0".to_owned()),
            "a TargetFrameworks row is not a Target block"
        );

        let conditional_inner = r#"<Project>
  <PropertyGroup>
    <V>1.0.0</V>
    <V Condition="'$(Configuration)' == 'Release'">2.0.0</V>
  </PropertyGroup>
  <ItemGroup><PackageVersion Include="A" Version="$(V)" /></ItemGroup>
</Project>"#;
        assert_eq!(
            row_version(&parse_central_props(conditional_inner), "A"),
            Some("$(V)".to_owned()),
            "a conditional inner redefinition makes the value indeterminate"
        );
    }
}
